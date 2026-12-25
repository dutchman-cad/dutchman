//! Objects a FreeCAD document shows that came over without the shape they show.
//!
//! An array or a link stores no shape of its own, only the object it shows and where. When its
//! copies can't be read, the design holds an empty part or nothing at all for it, and nothing
//! else says so. An object counts here only when the file shows it, the object it stands for
//! has a shape, and no part of the design is made from it.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::products::Storage;
use cadmpeg_ir::CadIr;
use serde_json::Value;

use crate::{MissingCopies, MissingGeometry, Report, Severity, Stage};

/// A shown object without the shape it shows.
struct Unshown {
    /// Its label, with its internal name when another one has the same label.
    name: String,
    missing: MissingCopies,
    /// The component definitions it belongs to; see [`MissingGeometry::held_in`].
    held_in: Vec<String>,
}

/// Whether the document of `ir` can hold such an object at all.
pub(super) fn possible(ir: &CadIr) -> bool {
    let Some(native) = ir.native.namespace("fcstd") else {
        return false;
    };
    let states = |arena: &str, field: &str, text: &str| {
        native
            .arenas()
            .get(arena)
            .into_iter()
            .flatten()
            .any(|row| row.field(field).as_ref().and_then(Value::as_str) == Some(text))
    };
    states("objects", "type_name", "App::Link") || states("properties", "name", "PlacementList")
}

/// Records every such object of a document in `report`, each by its name. With `within`, a
/// linked object by name or id, only what that object holds is looked at.
pub(super) fn record(
    ir: &CadIr,
    document: &Value,
    within: Option<&str>,
    file: Option<&str>,
    report: &mut Report,
) {
    for Unshown {
        name,
        missing,
        held_in,
    } in find(ir, document, within)
    {
        let record = MissingGeometry {
            name: match file {
                Some(file) => format!("{file}: {name}"),
                None => name.clone(),
            },
            unprefixed: file.map(|_| name),
            missing_copies: Some(missing),
            held_in,
            ..MissingGeometry::default()
        };
        report.push_coded_at(
            Stage::Decode,
            Severity::Dropped,
            &record.name,
            crate::report::SHAPE_MISSING,
            record.message(),
        );
        report.record_missing_geometry(record);
    }
}

/// The objects by name, in the order of the document.
fn find(ir: &CadIr, document: &Value, within: Option<&str>) -> Vec<Unshown> {
    let objects = Objects::of(document);
    let placed = Placed::of(ir);
    let hidden = objects.hidden(document);
    let inside = within.map(|name| objects.held_by(name));
    let found: Vec<(&str, MissingCopies)> = objects
        .order
        .iter()
        .copied()
        .filter(|id| !hidden.contains(id))
        .filter(|id| inside.as_ref().is_none_or(|inside| inside.contains(id)))
        .filter_map(|id| Some((id, objects.copies(id)?)))
        .filter(|(id, _)| !placed.has_shape(id))
        .filter(|(id, _)| objects.shows_a_shape(id, &placed, &mut BTreeSet::new()))
        .collect();
    let mut labels: BTreeMap<&str, usize> = BTreeMap::new();
    for (id, _) in &found {
        *labels.entry(objects.label(id)).or_default() += 1;
    }
    let components = Components::of(ir);
    found
        .into_iter()
        .map(|(id, missing)| {
            let label = objects.label(id);
            // Two objects can share a label. The internal name tells them apart.
            let name = if labels.get(label).copied().unwrap_or(0) > 1 {
                format!("{label} ({})", objects.name(id))
            } else {
                label.to_owned()
            };
            Unshown {
                name,
                missing,
                held_in: components.holding(id, &objects),
            }
        })
        .collect()
}

/// The component definitions that each object of a document became.
struct Components<'a>(BTreeMap<&'a str, BTreeSet<&'a str>>);

impl<'a> Components<'a> {
    fn of(ir: &'a CadIr) -> Self {
        let mut of: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for definition in &ir.model.product_definitions {
            if let Some(object) = &definition.native_ref {
                of.entry(object.as_str())
                    .or_default()
                    .insert(definition.id.as_str());
            }
        }
        for occurrence in &ir.model.occurrences {
            if let Some(object) = &occurrence.native_ref {
                of.entry(object.as_str())
                    .or_default()
                    .insert(occurrence.prototype.as_str());
            }
        }
        Self(of)
    }

    /// The definitions of object `id`, or of the nearest objects that hold it when it became
    /// none itself. Empty when nothing that holds it is a component.
    fn holding(&self, id: &str, objects: &Objects<'_>) -> Vec<String> {
        let mut found = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut queue = vec![id];
        while let Some(id) = queue.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(definitions) = self.0.get(id) {
                found.extend(definitions.iter().map(|id| (*id).to_owned()));
                continue;
            }
            queue.extend(
                objects
                    .order
                    .iter()
                    .copied()
                    .filter(|holder| objects.members(holder).contains(&id)),
            );
        }
        found.into_iter().collect()
    }
}

/// The decoded objects of a document and their properties.
struct Objects<'a> {
    order: Vec<&'a str>,
    rows: BTreeMap<&'a str, &'a Value>,
    properties: BTreeMap<&'a str, Vec<&'a Value>>,
}

impl<'a> Objects<'a> {
    fn of(document: &'a Value) -> Self {
        let rows = |arena: &str| {
            document
                .pointer(&format!("/native/fcstd/{arena}"))
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice)
        };
        let order: Vec<&str> = rows("objects")
            .iter()
            .filter_map(|row| row.get("id")?.as_str())
            .collect();
        let mut properties: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
        for property in rows("properties") {
            if let Some(owner) = property.get("owner").and_then(Value::as_str) {
                properties.entry(owner).or_default().push(property);
            }
        }
        Self {
            rows: rows("objects")
                .iter()
                .filter_map(|row| Some((row.get("id")?.as_str()?, row)))
                .collect(),
            order,
            properties,
        }
    }

    fn property(&self, id: &str, name: &str) -> Option<&'a Value> {
        self.properties
            .get(id)?
            .iter()
            .copied()
            .find(|property| property.get("name").and_then(Value::as_str) == Some(name))
    }

    /// The value of the first element of property `name`.
    fn value(&self, id: &str, name: &str) -> Option<&'a str> {
        self.property(id, name)?
            .get("values")?
            .as_array()?
            .iter()
            .find_map(|value| value.pointer("/attributes/value")?.as_str())
    }

    /// The objects of this document that property `name` links.
    fn linked(&self, id: &str, name: &str) -> Vec<&'a str> {
        self.property(id, name)
            .and_then(|property| property.get("links")?.as_array())
            .into_iter()
            .flatten()
            .filter(|link| link.get("document").is_none_or(Value::is_null))
            .filter_map(|link| link.get("object")?.as_str())
            .filter(|object| self.rows.contains_key(object))
            .collect()
    }

    /// The objects that `id` holds: a group's, and a link group's, which lists them apart.
    fn members(&self, id: &str) -> Vec<&'a str> {
        let mut members = self.linked(id, "Group");
        if self.type_name(id) == "App::LinkGroup" {
            members.extend(self.linked(id, "ElementList"));
        }
        members
    }

    /// The members a link group lists as shown or hidden, each with whether it is shown. Such a
    /// member's own visibility does not count. The list has a bit for each member, and the last
    /// one written is the first member's.
    fn listed_members(&self, id: &str) -> Vec<(&'a str, bool)> {
        if self.type_name(id) != "App::LinkGroup" {
            return Vec::new();
        }
        let shown = self.value(id, "VisibilityList").unwrap_or_default();
        self.linked(id, "ElementList")
            .into_iter()
            .zip(shown.bytes().rev().map(|bit| bit != b'0'))
            .collect()
    }

    fn type_name(&self, id: &str) -> &'a str {
        self.rows
            .get(id)
            .and_then(|row| row.get("type_name")?.as_str())
            .unwrap_or_default()
    }

    fn name(&self, id: &'a str) -> &'a str {
        self.rows
            .get(id)
            .and_then(|row| row.get("name")?.as_str())
            .unwrap_or(id)
    }

    fn label(&self, id: &'a str) -> &'a str {
        self.value(id, "Label")
            .filter(|label| !label.trim().is_empty())
            .unwrap_or_else(|| self.name(id))
    }

    /// Whether the file stores a shape for the object itself.
    fn stores_a_shape(&self, id: &str) -> bool {
        self.property(id, "Shape")
            .and_then(|property| property.get("side_entries")?.as_array())
            .is_some_and(|entries| !entries.is_empty())
    }

    /// The object that `id` shows instead of a shape of its own.
    fn target(&self, id: &str) -> Option<&'a str> {
        if self.stores_a_shape(id) {
            return None;
        }
        let property = if self.type_name(id) == "App::Link" {
            "LinkedObject"
        } else {
            // An array that links its base keeps the place of each copy.
            self.property(id, "PlacementList")?;
            "Base"
        };
        self.linked(id, property).first().copied()
    }

    /// What the object shows: `None` when it shows no other object, or no copy of one.
    fn copies(&self, id: &str) -> Option<MissingCopies> {
        self.target(id)?;
        let link = self.type_name(id) == "App::Link";
        let count = self
            .value(id, if link { "ElementCount" } else { "Count" })
            .and_then(|count| count.trim().parse::<u64>().ok());
        // A link without elements shows its object once.
        match (link, count) {
            (true, None | Some(0)) => Some(MissingCopies {
                array: false,
                count: Some(1),
            }),
            (false, Some(0)) => None,
            (_, count) => Some(MissingCopies { array: true, count }),
        }
    }

    /// Whether anything can be seen of the object where another one shows it.
    fn shows_a_shape(
        &self,
        id: &'a str,
        placed: &Placed<'_>,
        seen: &mut BTreeSet<&'a str>,
    ) -> bool {
        if !seen.insert(id) {
            return false;
        }
        if placed.has_shape(id) {
            return true;
        }
        if let Some(target) = self.target(id) {
            return self.copies(id).is_some() && self.shows_a_shape(target, placed, seen);
        }
        // A shape without a definition of its own still is one. A sketch is no part.
        let kind = self.type_name(id);
        if self.stores_a_shape(id)
            && !kind.starts_with("Sketcher::")
            && !kind.starts_with("Part::Part2DObject")
        {
            return true;
        }
        let listed: BTreeMap<&str, bool> = self.listed_members(id).into_iter().collect();
        self.members(id).into_iter().any(|member| {
            listed
                .get(member)
                .copied()
                .unwrap_or_else(|| self.value(member, "Visibility") != Some("false"))
                && self.shows_a_shape(member, placed, seen)
        })
    }

    /// The objects the file hides, by themselves or through a container that holds them.
    fn hidden(&self, document: &'a Value) -> BTreeSet<&'a str> {
        let mut hidden = BTreeSet::new();
        // Each link group that lists an object, and whether it shows it.
        let mut listed: BTreeMap<&str, Vec<(&str, bool)>> = BTreeMap::new();
        for group in self.order.iter().copied() {
            for (member, shown) in self.listed_members(group) {
                listed.entry(member).or_default().push((group, shown));
            }
        }
        let mut queue: Vec<&str> = crate::hidden::hidden_objects(document)
            .into_iter()
            .collect();
        queue.extend(listed.keys());
        while let Some(id) = queue.pop() {
            // One shown group that shows it is enough. It comes back here when that group turns
            // out to be hidden.
            let seen = listed.get(id).is_some_and(|groups| {
                groups
                    .iter()
                    .any(|(group, shown)| *shown && !hidden.contains(group))
            });
            if !seen && hidden.insert(id) {
                queue.extend(self.members(id));
            }
        }
        hidden
    }

    /// The object called `name` and everything it holds or shows.
    fn held_by(&self, name: &str) -> BTreeSet<&'a str> {
        let mut held = BTreeSet::new();
        let mut queue: Vec<&str> = self
            .order
            .iter()
            .copied()
            .filter(|id| *id == name || self.name(id) == name)
            .collect();
        while let Some(id) = queue.pop() {
            if held.insert(id) {
                queue.extend(self.members(id));
                queue.extend(self.target(id));
            }
        }
        held
    }
}

/// The objects of a document that the design has a shape for.
struct Placed<'a>(BTreeSet<&'a str>);

impl<'a> Placed<'a> {
    fn of(ir: &'a CadIr) -> Self {
        let model = &ir.model;
        let prototypes: BTreeMap<&str, &str> = model
            .occurrences
            .iter()
            .map(|occurrence| (occurrence.id.as_str(), occurrence.prototype.as_str()))
            .collect();
        // Bodies that a hidden object holds are no longer in the geometry, but their definition
        // still names them. A design that is not in this file is reported as one.
        let mut full: BTreeSet<&str> = model
            .product_definitions
            .iter()
            .filter(|definition| {
                !definition.bodies.is_empty() || matches!(definition.storage, Storage::External(_))
            })
            .map(|definition| definition.id.as_str())
            .collect();
        let known: BTreeSet<&str> = model
            .product_definitions
            .iter()
            .map(|definition| definition.id.as_str())
            .collect();
        let mut holders: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for definition in &model.product_definitions {
            for occurrence in &definition.occurrences {
                if let Some(prototype) = prototypes.get(occurrence.as_str()) {
                    holders
                        .entry(prototype)
                        .or_default()
                        .push(definition.id.as_str());
                }
            }
        }
        full.extend(
            holders
                .keys()
                .filter(|prototype| !known.contains(*prototype)),
        );
        let mut queue: Vec<&str> = full.iter().copied().collect();
        while let Some(id) = queue.pop() {
            for holder in holders.get(id).into_iter().flatten() {
                if full.insert(holder) {
                    queue.push(holder);
                }
            }
        }
        let mut objects: BTreeSet<&str> = model
            .product_definitions
            .iter()
            .filter(|definition| full.contains(definition.id.as_str()))
            .filter_map(|definition| Some(definition.native_ref.as_ref()?.as_str()))
            .collect();
        objects.extend(
            model
                .occurrences
                .iter()
                .filter(|occurrence| {
                    let prototype = occurrence.prototype.as_str();
                    full.contains(prototype) || !known.contains(prototype)
                })
                .filter_map(|occurrence| Some(occurrence.native_ref.as_ref()?.as_str())),
        );
        Self(objects)
    }

    fn has_shape(&self, object: &str) -> bool {
        self.0.contains(object)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::*;
    use crate::{Format, Model};

    fn object(name: &str, kind: &str) -> Value {
        json!({"id": format!("fcstd:native:object#{name}"), "name": name, "type_name": kind})
    }

    fn property(owner: &str, name: &str, kind: &str) -> Value {
        json!({
            "id": format!("fcstd:native:property#{owner}:{name}"),
            "owner": format!("fcstd:native:object#{owner}"),
            "name": name, "type_name": kind, "values": [], "links": [], "side_entries": []
        })
    }

    fn value(owner: &str, name: &str, kind: &str, tag: &str, value: &str) -> Value {
        let mut row = property(owner, name, kind);
        row["values"] = json!([{"tag": tag, "attributes": {"value": value}}]);
        row
    }

    fn links(owner: &str, name: &str, targets: &[&str]) -> Value {
        let mut row = property(owner, name, "App::PropertyLinkList");
        row["links"] = targets
            .iter()
            .map(|target| json!({"object": format!("fcstd:native:object#{target}")}))
            .collect();
        row
    }

    fn shown(owner: &str, visible: bool) -> Value {
        value(
            owner,
            "Visibility",
            "App::PropertyBool",
            "Bool",
            if visible { "true" } else { "false" },
        )
    }

    /// The properties of an array of `count` copies of `base`.
    fn array(name: &str, base: &str, count: u64) -> Vec<Value> {
        let mut places = property(name, "PlacementList", "App::PropertyPlacementList");
        places["side_entries"] = json!([format!("{name}.PlacementList")]);
        vec![
            links(name, "Base", &[base]),
            value(
                name,
                "Count",
                "App::PropertyInteger",
                "Integer",
                &count.to_string(),
            ),
            places,
            shown(name, true),
        ]
    }

    /// A document whose hidden Body `Bolt` has the one shape. `parts` are the objects that came
    /// over as components, each with whether it places `Bolt`.
    fn document(
        objects: &[(&str, &str)],
        properties: Vec<Value>,
        parts: &[(&str, bool)],
    ) -> (Model, Value) {
        let mut model = crate::read(
            Format::InventorPart,
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/synthetic_cube.ipt"),
            &mut Report::default(),
        )
        .unwrap();
        let body = model.ir.geometry.bodies[0].id.as_str().to_owned();
        let mut wire = crate::ir_wire::to_value(&model.ir).unwrap();
        let mut definitions = vec![json!({
            "id": "test:unshown:product_definition#Bolt", "kind": "part",
            "source_name": "Bolt", "native_ref": "fcstd:native:object#Bolt",
            "bom_properties": {}, "bodies": [body]
        })];
        let mut occurrences = Vec::new();
        for (index, (name, full)) in parts.iter().enumerate() {
            let definition = format!("test:unshown:product_definition#{name}");
            let own = format!("test:unshown:occurrence#{name}");
            let native = format!("fcstd:native:object#{name}");
            definitions.push(json!({
                "id": definition, "kind": "part", "source_name": name, "native_ref": native,
                "bom_properties": {}, "bodies": []
            }));
            let place = |id: &str, definition: &str, parent: Value| {
                json!({
                    "id": id, "prototype": {"kind": "local", "definition": definition},
                    "parent": parent, "ordinal": index, "native_ref": native,
                    "transform": [[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0]],
                    "scale": [1.0, 1.0, 1.0]
                })
            };
            occurrences.push(place(&own, &definition, json!({"kind": "root"})));
            if *full {
                occurrences.push(place(
                    &format!("{own}-copy"),
                    "test:unshown:product_definition#Bolt",
                    json!({"kind": "occurrence", "occurrence": own}),
                ));
            }
        }
        wire["model"]["product_definitions"] = json!(definitions);
        wire["model"]["occurrences"] = json!(occurrences);
        *model.ir = crate::test_products::read(&wire);
        let mut rows = vec![object("Bolt", "PartDesign::Body")];
        rows.extend(objects.iter().map(|(name, kind)| object(name, kind)));
        let mut all = vec![shown("Bolt", false)];
        all.extend(properties);
        let document = json!({"native": {"fcstd": {"objects": rows, "properties": all}}});
        (model, document)
    }

    const ARRAY: &str = "Part::FeaturePython";

    fn names(found: &[Unshown]) -> Vec<(&str, Option<u64>)> {
        found
            .iter()
            .map(|unshown| (unshown.name.as_str(), unshown.missing.count))
            .collect()
    }

    fn held_in(found: &[Unshown]) -> Vec<Vec<&str>> {
        found
            .iter()
            .map(|unshown| unshown.held_in.iter().map(String::as_str).collect())
            .collect()
    }

    #[test]
    fn a_shown_array_without_its_copies_is_missing_inside_a_part() {
        let mut properties = array("Bolts", "Bolt", 27);
        properties.push(value(
            "Bolts",
            "Label",
            "App::PropertyString",
            "String",
            "M6 bolts",
        ));
        properties.push(links("Frame", "Group", &["Bolts"]));
        let objects = [("Frame", "App::Part"), ("Bolts", ARRAY)];
        let (model, wire) = document(&objects, properties.clone(), &[("Bolts", false)]);
        let mut report = Report::default();
        record(&model.ir, &wire, None, None, &mut report);
        let said = "the shape of \"M6 bolts\" is missing: it is an array of 27 copies, and \
                    arrays like this are not supported yet.";
        assert_eq!(report.incomplete_message().as_deref(), Some(said));
        assert_eq!(report.losses().len(), 1);
        assert_eq!(
            report.losses()[0].code.as_deref(),
            Some(crate::report::SHAPE_MISSING)
        );
        // The empty part opens as written, which withdraws nothing.
        report.record_missing_geometry(MissingGeometry {
            name: "M6 bolts".to_owned(),
            ..MissingGeometry::default()
        });
        assert_eq!(report.incomplete_message().as_deref(), Some(said));

        let (model, wire) = document(&objects, properties, &[("Bolts", true)]);
        assert!(find(&model.ir, &wire, None).is_empty());
    }

    #[test]
    fn a_shown_array_at_the_top_level_is_missing_though_no_part_stands_for_it() {
        let mut properties = array("Array030", "Bolt", 6);
        properties.extend(array("Array031", "Bolt", 4));
        let (model, wire) = document(&[("Array030", ARRAY), ("Array031", ARRAY)], properties, &[]);
        let found = find(&model.ir, &wire, None);
        assert_eq!(
            names(&found),
            [("Array030", Some(6)), ("Array031", Some(4))]
        );
    }

    #[test]
    fn two_missing_arrays_with_one_label_are_both_named() {
        let mut properties = array("Array", "Bolt", 2);
        properties.extend(array("Array001", "Bolt", 2));
        for name in ["Array", "Array001"] {
            properties.push(value(
                name,
                "Label",
                "App::PropertyString",
                "String",
                "Bolts",
            ));
        }
        let (model, wire) = document(&[("Array", ARRAY), ("Array001", ARRAY)], properties, &[]);
        let mut report = Report::default();
        record(&model.ir, &wire, None, None, &mut report);
        let named: Vec<&str> = report
            .missing_geometry()
            .map(|missing| missing.name.as_str())
            .collect();
        assert_eq!(named, ["Bolts (Array)", "Bolts (Array001)"]);
    }

    #[test]
    fn hidden_arrays_are_not_missing() {
        // One is hidden itself, one by the group that holds it.
        let mut properties = array("Own", "Bolt", 3);
        properties.pop();
        properties.push(shown("Own", false));
        properties.extend(array("Held", "Bolt", 3));
        properties.push(links("Set", "Group", &["Held"]));
        properties.push(shown("Set", false));
        let (model, wire) = document(
            &[("Own", ARRAY), ("Held", ARRAY), ("Set", "App::Part")],
            properties,
            &[("Own", false), ("Held", false)],
        );
        assert!(find(&model.ir, &wire, None).is_empty());
    }

    #[test]
    fn an_array_or_a_group_that_is_empty_in_the_source_is_not_missing() {
        // No copies, no base, a base without a shape, and a group that holds nothing.
        let mut properties = array("None", "Bolt", 0);
        properties.extend(array("Loose", "Bolt", 2));
        properties
            .iter_mut()
            .filter(|row| row["id"] == "fcstd:native:property#Loose:Base")
            .for_each(|row| row["links"] = json!([]));
        properties.extend(array("OfNothing", "Empty", 2));
        properties.push(links("Empty", "Group", &[]));
        let (model, wire) = document(
            &[
                ("None", ARRAY),
                ("Loose", ARRAY),
                ("OfNothing", ARRAY),
                ("Empty", "App::Part"),
            ],
            properties,
            &[("None", false), ("Empty", false)],
        );
        assert!(find(&model.ir, &wire, None).is_empty());
    }

    #[test]
    fn a_link_without_the_shape_it_shows_is_missing() {
        let properties = vec![
            links("Link", "LinkedObject", &["Bolt"]),
            shown("Link", true),
        ];
        let objects = [("Link", "App::Link")];
        let (model, wire) = document(&objects, properties.clone(), &[]);
        let found = find(&model.ir, &wire, None);
        assert_eq!(names(&found), [("Link", Some(1))]);
        assert!(!found[0].missing.array);
        let (model, wire) = document(&objects, properties, &[("Link", true)]);
        assert!(find(&model.ir, &wire, None).is_empty());
    }

    #[test]
    fn an_array_of_an_array_is_missing_and_a_linked_part_answers_only_for_what_it_holds() {
        let mut properties = array("Pair", "Bolt", 2);
        properties.pop();
        properties.push(shown("Pair", false));
        properties.extend(array("Rows", "Pair", 4));
        properties.extend(array("Other", "Bolt", 5));
        properties.push(links("Frame", "Group", &["Rows"]));
        let (model, wire) = document(
            &[
                ("Pair", ARRAY),
                ("Rows", ARRAY),
                ("Other", ARRAY),
                ("Frame", "App::Part"),
            ],
            properties,
            &[],
        );
        let found = find(&model.ir, &wire, None);
        assert_eq!(names(&found), [("Rows", Some(4)), ("Other", Some(5))]);
        let found = find(&model.ir, &wire, Some("Frame"));
        assert_eq!(names(&found), [("Rows", Some(4))]);
    }

    #[test]
    fn a_link_group_hides_what_it_holds_whole_or_one_by_one() {
        let group = |visible: bool, bits: &str, own: bool| {
            let mut properties = vec![
                links("Set", "ElementList", &["First", "Second"]),
                shown("Set", visible),
                value(
                    "Set",
                    "VisibilityList",
                    "App::PropertyBoolList",
                    "BoolList",
                    bits,
                ),
            ];
            for name in ["First", "Second"] {
                properties.push(links(name, "LinkedObject", &["Bolt"]));
                properties.push(shown(name, own));
            }
            let objects = [
                ("Set", "App::LinkGroup"),
                ("First", "App::Link"),
                ("Second", "App::Link"),
            ];
            let (model, wire) = document(&objects, properties, &[]);
            find(&model.ir, &wire, None)
        };
        assert_eq!(
            names(&group(true, "11", true)),
            [("First", Some(1)), ("Second", Some(1))]
        );
        assert_eq!(names(&group(true, "10", true)), [("Second", Some(1))]);
        assert!(group(false, "11", true).is_empty());
        // FreeCAD shows a member its group lists as shown, whatever the member itself says.
        assert_eq!(names(&group(true, "10", false)), [("Second", Some(1))]);
    }

    #[test]
    fn an_object_in_two_link_groups_is_shown_when_one_of_them_shows_it() {
        let groups = |[first, second]: [(bool, &str); 2]| {
            let mut properties = vec![
                links("Link", "LinkedObject", &["Bolt"]),
                shown("Link", false),
            ];
            for (name, (visible, bits)) in [("First", first), ("Second", second)] {
                properties.push(links(name, "ElementList", &["Link"]));
                properties.push(shown(name, visible));
                properties.push(value(
                    name,
                    "VisibilityList",
                    "App::PropertyBoolList",
                    "BoolList",
                    bits,
                ));
            }
            let objects = [
                ("First", "App::LinkGroup"),
                ("Second", "App::LinkGroup"),
                ("Link", "App::Link"),
            ];
            let (model, wire) = document(&objects, properties, &[]);
            find(&model.ir, &wire, None).len()
        };
        for (one, other, missing) in [
            ((true, "1"), (true, "0"), 1),
            ((true, "1"), (false, "1"), 1),
            ((true, "0"), (true, "0"), 0),
            ((false, "1"), (true, "0"), 0),
            ((false, "1"), (false, "1"), 0),
        ] {
            assert_eq!(groups([one, other]), missing, "{one:?} {other:?}");
            assert_eq!(groups([other, one]), missing, "{other:?} {one:?}");
        }
    }

    #[test]
    fn a_missing_array_belongs_to_the_nearest_component_that_holds_it() {
        let mut properties = array("Own", "Bolt", 2);
        properties.extend(array("Held", "Bolt", 3));
        properties.extend(array("Loose", "Bolt", 4));
        properties.push(links("Folder", "Group", &["Held"]));
        properties.push(links("Frame", "Group", &["Own", "Folder"]));
        let (model, wire) = document(
            &[
                ("Frame", "App::Part"),
                ("Folder", "App::DocumentObjectGroup"),
                ("Own", ARRAY),
                ("Held", ARRAY),
                ("Loose", ARRAY),
            ],
            properties,
            &[("Frame", false), ("Own", false)],
        );
        let found = find(&model.ir, &wire, None);
        assert_eq!(
            names(&found),
            [("Own", Some(2)), ("Held", Some(3)), ("Loose", Some(4))]
        );
        assert_eq!(
            held_in(&found),
            [
                vec!["test:unshown:product_definition#Own"],
                vec!["test:unshown:product_definition#Frame"],
                vec![]
            ]
        );
    }
}
