//! Assembly structure stored by the Assembly3 and Assembly4 add-ons for FreeCAD.
//!
//! cadmpeg states the parts and links of these files, and every object's properties. It does
//! not state two things as product structure: an Assembly3 container is a Python object that
//! lists its children in a property, so its parts arrive at the top of the document; and both
//! add-ons keep the original of each part, hidden, beside the links that place it. This module
//! puts the listed parts into their containers and places each part once per use. It reads
//! cadmpeg's records only, never the file.
//!
//! Other objects can carry the same properties (a Draft link array lists its elements and
//! which of them it shows), so a container is followed only where the document has the whole
//! shape of an Assembly3 assembly. Otherwise the document converts as stored.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::{BodyId, Identity, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use crate::placement::{compose, inverse, Placement3x4, IDENTITY};
use crate::{Report, Severity};

/// How deep containers may hold each other.
const MAX_DEPTH: usize = 32;
/// How many list entries are followed before a document is refused as malformed.
const MAX_ENTRIES: usize = 100_000;
/// Two placements this close, in every cell, are the same one.
const SAME: f64 = 1e-6;
/// The report code of the add-ons' solver and attachment data.
const CODE: &str = "freecad/assembly-workbench";
/// The part of an attachment's target that names the assembly the part is in.
const PARENT: &str = "Parent Assembly";

/// The properties this module reads, besides the links of an Assembly3 element.
const READ: [&str; 15] = [
    "Group",
    "VisibilityList",
    "Placement",
    "LinkPlacement",
    "LinkedObject",
    "AttachedBy",
    "AttachedTo",
    "AttachmentOffset",
    "AssemblyType",
    "Type",
    "Label",
    "Visibility",
    "Shape",
    "SolverId",
    "Assembly3Version",
];

/// One target of a link property.
struct Target {
    object: String,
    external: bool,
    subelement: bool,
}

struct Property {
    type_name: String,
    links: Vec<Target>,
    /// The attributes of the first stored value.
    value: BTreeMap<String, String>,
}

impl Property {
    fn text(&self) -> Option<&str> {
        self.value
            .get("value")
            .map(String::as_str)
            .filter(|text| !text.is_empty())
    }
}

struct Object {
    name: String,
    type_name: String,
    properties: BTreeMap<String, Property>,
}

/// An object listed by a container, and whether the container shows it.
type Member = (String, bool);

/// A FreeCAD document's objects, as cadmpeg records them.
#[derive(Default)]
struct Document {
    objects: BTreeMap<String, Object>,
    /// The objects in document order.
    order: Vec<String>,
    /// The containers recognized as an Assembly3 assembly or one of its lists.
    recognized: BTreeSet<String>,
    /// The objects in a folder the document hides.
    in_hidden_folder: BTreeSet<String>,
    /// The Assembly3 elements.
    elements: BTreeSet<String>,
    /// The objects that list each object in their `Group`, by their place in `order`.
    holders: BTreeMap<String, BTreeSet<usize>>,
    /// What each object's `Group` lists, by holder and name.
    held_names: BTreeMap<(String, String), String>,
}

/// Whether this module reads a property with this name and type.
fn is_read(name: &str, type_name: &str) -> bool {
    READ.contains(&name) || type_name == "App::PropertyXLink"
}

impl Document {
    fn new<'v>(
        objects: impl Iterator<Item = &'v Value>,
        properties: impl Iterator<Item = &'v Value>,
    ) -> Document {
        let mut document = Document::default();
        for row in objects {
            let field = |name: &str| row.get(name).and_then(Value::as_str).unwrap_or_default();
            let id = field("id").to_owned();
            document.objects.insert(
                id.clone(),
                Object {
                    name: field("name").to_owned(),
                    type_name: field("type_name").to_owned(),
                    properties: BTreeMap::new(),
                },
            );
            document.order.push(id);
        }
        for row in properties {
            let field = |name: &str| row.get(name).and_then(Value::as_str).unwrap_or_default();
            let (name, type_name) = (field("name"), field("type_name"));
            if !is_read(name, type_name) {
                continue;
            }
            let Some(object) = document.objects.get_mut(field("owner")) else {
                continue;
            };
            let links = listed(row.get("links"))
                .iter()
                .filter_map(|link| {
                    let object = link.get("object")?.as_str()?;
                    (!object.is_empty()).then(|| Target {
                        object: object.to_owned(),
                        external: link.get("document").is_some_and(|value| !value.is_null()),
                        subelement: !listed(link.get("subelements")).is_empty(),
                    })
                })
                .collect();
            let value = listed(row.get("values"))
                .first()
                .and_then(|value| value.get("attributes"))
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                .collect();
            object.properties.insert(
                name.to_owned(),
                Property {
                    type_name: type_name.to_owned(),
                    links,
                    value,
                },
            );
        }
        for (index, holder) in document.order.iter().enumerate() {
            let group = document
                .objects
                .get(holder)
                .and_then(|row| row.properties.get("Group"));
            for link in group.into_iter().flat_map(|list| &list.links) {
                document
                    .holders
                    .entry(link.object.clone())
                    .or_default()
                    .insert(index);
                let name = document
                    .objects
                    .get(&link.object)
                    .map_or(link.object.as_str(), |row| row.name.as_str());
                document
                    .held_names
                    .entry((holder.clone(), name.to_owned()))
                    .or_insert_with(|| link.object.clone());
            }
        }
        document.elements = document
            .objects
            .iter()
            .filter(|(_, row)| {
                row.type_name.ends_with("::FeaturePython")
                    && row.properties.values().any(|property| {
                        property.type_name == "App::PropertyXLink"
                            && property.links.iter().any(|link| link.subelement)
                    })
            })
            .map(|(id, _)| id.clone())
            .collect();
        document.recognized = document.recognize();
        document.in_hidden_folder = document
            .objects
            .iter()
            .filter(|(id, row)| {
                row.type_name == "App::DocumentObjectGroup" && document.switched_off(id)
            })
            .filter_map(|(_, row)| row.properties.get("Group"))
            .flat_map(|list| list.links.iter().map(|link| link.object.clone()))
            .collect();
        document
    }

    /// The document's records, when an object has one of the properties `names`.
    fn with(ir: &CadIr, names: &[&str]) -> Option<Document> {
        let native = ir.native.namespace("fcstd")?;
        let rows = |name: &str| native.arenas().get(name).into_iter().flatten();
        // Read whole records only when a name says there is something to read.
        let marked = rows("properties").any(|row| {
            row.field("name")
                .as_ref()
                .and_then(Value::as_str)
                .is_some_and(|name| names.contains(&name))
        });
        if !marked {
            return None;
        }
        let objects: Vec<Value> = rows("objects")
            .filter_map(|row| {
                let mut fields = row.fields().ok()?;
                fields.insert("id".to_owned(), Value::String(row.id().to_owned()));
                Some(Value::Object(fields))
            })
            .collect();
        let properties: Vec<Value> = rows("properties")
            .filter(|row| {
                let text = |name: &str| row.field(name).and_then(|v| v.as_str().map(str::to_owned));
                is_read(
                    text("name").as_deref().unwrap_or_default(),
                    text("type_name").as_deref().unwrap_or_default(),
                )
            })
            .filter_map(|row| Some(Value::Object(row.fields().ok()?)))
            .collect();
        Some(Document::new(objects.iter(), properties.iter()))
    }

    fn is_from_addon(&self) -> bool {
        self.order.iter().any(|id| {
            self.is_container(id)
                || self.property(id, "AssemblyType").is_some()
                || self.property(id, "AttachedBy").is_some()
        })
    }

    fn property(&self, object: &str, name: &str) -> Option<&Property> {
        self.objects.get(object)?.properties.get(name)
    }

    fn name<'a>(&'a self, object: &'a str) -> &'a str {
        self.objects
            .get(object)
            .map_or(object, |object| object.name.as_str())
    }

    /// The property in which `object` lists its children, if it is a Python object that also
    /// stores which of them it shows, as an Assembly3 container does. Having it is not enough
    /// to be one: see [`Document::is_container`].
    fn listing(&self, object: &str) -> Option<&Property> {
        let row = self.objects.get(object)?;
        if !matches!(
            row.type_name.as_str(),
            "Part::FeaturePython" | "App::FeaturePython"
        ) || self
            .property(object, "VisibilityList")
            .is_none_or(|list| list.type_name != "App::PropertyBoolList")
        {
            return None;
        }
        self.property(object, "Group")
            .filter(|list| list.type_name == "App::PropertyLinkList")
    }

    fn has_type(&self, object: &str, type_name: &str) -> bool {
        self.objects
            .get(object)
            .is_some_and(|row| row.type_name == type_name)
    }

    /// What a Python object lists, or nothing.
    fn links(&self, object: &str) -> &[Target] {
        self.listing(object)
            .map_or(&[][..], |list| list.links.as_slice())
    }

    /// Whether `object` has the shape of an Assembly3 assembly: a shape object that lists two
    /// or more containers without a shape (its parts, constraints, and elements), and nothing
    /// else.
    fn is_assembly(&self, object: &str) -> bool {
        let lists = self.links(object);
        self.has_type(object, "Part::FeaturePython")
            && lists.len() >= 2
            && lists.iter().all(|link| {
                !link.external
                    && self.has_type(&link.object, "App::FeaturePython")
                    && self.listing(&link.object).is_some()
            })
    }

    /// Whether `object` states a choice of `Type`, as an Assembly3 constraint does.
    fn has_type_choice(&self, object: &str) -> bool {
        self.property(object, "Type")
            .is_some_and(|kind| kind.type_name == "App::PropertyEnumeration")
    }

    /// The lists of the assemblies, each once however many times it is named.
    fn assembly_lists(&self) -> BTreeSet<&str> {
        self.order
            .iter()
            .filter(|id| self.is_assembly(id))
            .flat_map(|assembly| self.links(assembly))
            .map(|link| link.object.as_str())
            .collect()
    }

    /// The assemblies, their lists, and the constraints in those lists.
    fn recognize(&self) -> BTreeSet<String> {
        let mut out: BTreeSet<String> = self
            .order
            .iter()
            .filter(|id| self.is_assembly(id))
            .cloned()
            .collect();
        for list in self.assembly_lists() {
            out.insert(list.to_owned());
            out.extend(
                self.links(list)
                    .iter()
                    .filter(|link| {
                        self.has_type(&link.object, "App::FeaturePython")
                            && self.has_type_choice(&link.object)
                            && self.listing(&link.object).is_some()
                    })
                    .map(|link| link.object.clone()),
            );
        }
        out
    }

    /// The constraints: what has a choice of `Type` in an assembly's list that holds no part.
    fn constraints(&self) -> BTreeSet<&str> {
        let no_part = |id: &str| {
            self.has_type(id, "App::FeaturePython")
                && self.property(id, "Placement").is_none()
                && self.property(id, "LinkPlacement").is_none()
        };
        self.assembly_lists()
            .into_iter()
            .map(|list| self.links(list))
            .filter(|members| members.iter().all(|link| no_part(&link.object)))
            .flatten()
            .map(|link| link.object.as_str())
            .filter(|id| self.has_type_choice(id))
            .collect()
    }

    fn is_container(&self, object: &str) -> bool {
        self.recognized.contains(object)
    }

    /// The objects that list others as a container does, but that we don't recognize.
    fn unsure(&self) -> impl Iterator<Item = &String> {
        self.order
            .iter()
            .filter(move |id| self.listing(id).is_some() && !self.is_container(id))
    }

    /// Whether `object` is a Python link to a face, edge, or vertex of another object: an
    /// Assembly3 element, which names geometry to constrain and places no part.
    fn is_element(&self, object: &str) -> bool {
        self.elements.contains(object)
    }

    /// Whether `object` only groups others: it lists some and states no placement, so where
    /// a container would put them is not known.
    fn is_group(&self, object: &str) -> bool {
        !self.is_container(object)
            && self.property(object, "Placement").is_none()
            && self.property(object, "LinkPlacement").is_none()
            && self
                .property(object, "Group")
                .is_some_and(|list| !list.links.is_empty())
    }

    fn has_shape(&self, object: &str) -> bool {
        self.property(object, "Shape")
            .is_some_and(|shape| shape.type_name == "Part::PropertyPartShape")
    }

    /// What containers list that has a shape and is not put into them, each with the first
    /// container that lists it. `placed` says which objects the product structure places.
    fn not_put_in(&self, placed: impl Fn(&str) -> bool) -> BTreeMap<&str, &str> {
        let mut out = BTreeMap::new();
        for container in self.order.iter().filter(|id| self.is_container(id)) {
            for link in self.links(container) {
                let object = link.object.as_str();
                if !link.external
                    && !self.is_container(object)
                    && self.has_shape(object)
                    && (self.is_element(object) || !placed(object))
                {
                    out.entry(object).or_insert(container.as_str());
                }
            }
        }
        out
    }

    /// Whether the containers were filled, going by the objects whose definitions hold
    /// something after [`restore`].
    fn applied<'a>(&self, mut holding: impl Iterator<Item = &'a str>) -> bool {
        self.containers().is_ok_and(|containers| {
            containers.is_empty() || holding.any(|object| containers.contains_key(object))
        })
    }

    /// Where `object` is placed in what holds it: `None` when the document states no
    /// placement, an error when it states one that is not a rigid placement.
    fn placement(&self, object: &str) -> Result<Option<Placement3x4>, String> {
        ["LinkPlacement", "Placement"]
            .into_iter()
            .find_map(|name| self.property(object, name))
            .map(|property| {
                matrix(property).ok_or_else(|| {
                    format!("the placement of {} is not readable", self.name(object))
                })
            })
            .transpose()
    }

    /// What `holder` lists in its `Group` under `name`.
    fn held(&self, holder: &str, name: &str) -> Option<&str> {
        self.held_names
            .get(&(holder.to_owned(), name.to_owned()))
            .map(String::as_str)
    }

    /// What `container` places, in order. A container that states no placement of its own only
    /// groups its children, as the parts list of an Assembly3 assembly does, so what it holds
    /// counts as held by the container around it.
    fn members(
        &self,
        container: &str,
        depth: usize,
        entries: &mut usize,
    ) -> Result<Vec<Member>, String> {
        if depth > MAX_DEPTH {
            return Err(self.endless(container));
        }
        let mut out: Vec<Member> = Vec::new();
        let Some(list) = self.listing(container) else {
            return Ok(out);
        };
        // The stored bits run from the last child to the first.
        let bits = self
            .property(container, "VisibilityList")
            .and_then(Property::text)
            .unwrap_or_default();
        for (index, link) in list.links.iter().enumerate() {
            *entries += 1;
            if *entries > MAX_ENTRIES {
                return Err(self.endless(container));
            }
            let bit = bits.len().checked_sub(index + 1);
            let shown = bit.and_then(|at| bits.as_bytes().get(at)) != Some(&b'0');
            if link.external || self.is_element(&link.object) {
                continue;
            }
            if self.is_group(&link.object) {
                return Err(format!(
                    "{} is a group that {} lists, and where that would put what the group holds \
                     is not known",
                    self.name(&link.object),
                    self.name(container)
                ));
            }
            if self.is_container(&link.object) && self.placement(&link.object)?.is_none() {
                for (member, visible) in self.members(&link.object, depth + 1, entries)? {
                    out.push((member, visible && shown));
                }
            } else {
                out.push((link.object.clone(), shown));
            }
        }
        Ok(out)
    }

    /// The members of every container that has a place of its own, or that nothing lists.
    fn containers(&self) -> Result<BTreeMap<String, Vec<Member>>, String> {
        if let Some(object) = self.unsure().next() {
            return Err(format!(
                "{} lists objects but isn't recognized as an Assembly3 assembly or one of its \
                 lists",
                self.name(object)
            ));
        }
        let listed: BTreeSet<&str> = self
            .order
            .iter()
            .flat_map(|id| self.links(id))
            .map(|link| link.object.as_str())
            .collect();
        let mut entries = 0;
        let mut out = BTreeMap::new();
        for id in &self.order {
            if self.is_container(id)
                && (self.placement(id)?.is_some() || !listed.contains(id.as_str()))
            {
                out.insert(id.clone(), self.members(id, 0, &mut entries)?);
            }
        }
        // Lists that hold each other without end are found from any of them.
        for id in out.keys() {
            if !ends(&out, id, 0, &mut entries) {
                return Err(self.endless(id));
            }
        }
        Ok(out)
    }

    fn endless(&self, container: &str) -> String {
        format!(
            "{} holds itself, nests over {MAX_DEPTH} containers, or lists over {MAX_ENTRIES} \
             objects",
            self.name(container)
        )
    }

    /// Whether the object's own visibility is off.
    fn switched_off(&self, object: &str) -> bool {
        self.property(object, "Visibility")
            .and_then(Property::text)
            .is_some_and(|value| matches!(value, "false" | "0"))
    }

    /// Whether the document hides `object`, or the folder it is in.
    fn hidden(&self, object: &str) -> bool {
        self.switched_off(object) || self.in_hidden_folder.contains(object)
    }
}

/// Whether following what `id` holds comes to an end within the limits.
fn ends(
    containers: &BTreeMap<String, Vec<Member>>,
    id: &str,
    depth: usize,
    entries: &mut usize,
) -> bool {
    let Some(members) = containers.get(id) else {
        return true;
    };
    *entries = entries.saturating_add(members.len());
    depth <= MAX_DEPTH
        && *entries <= MAX_ENTRIES
        && members
            .iter()
            .all(|(member, _)| ends(containers, member, depth + 1, entries))
}

fn listed(value: Option<&Value>) -> &[Value] {
    value
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

/// A placement property's position and quaternion as a matrix.
fn matrix(property: &Property) -> Option<Placement3x4> {
    if property.type_name != "App::PropertyPlacement" {
        return None;
    }
    let number = |name: &str| {
        property
            .value
            .get(name)?
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
    };
    let [px, py, pz] = [number("Px")?, number("Py")?, number("Pz")?];
    let [x, y, z, w] = [number("Q0")?, number("Q1")?, number("Q2")?, number("Q3")?];
    let length = (x * x + y * y + z * z + w * w).sqrt();
    if (length - 1.0).abs() > SAME {
        return None;
    }
    let [x, y, z, w] = [x / length, y / length, z / length, w / length];
    Some([
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (x * z + y * w),
            px,
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - x * w),
            py,
        ],
        [
            2.0 * (x * z - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (x * x + y * y),
            pz,
        ],
    ])
}

/// Put the parts an add-on's containers list into those containers, and place each part once
/// per use.
pub(crate) fn restore(ir: &mut CadIr, report: &mut Report) {
    let Some(document) = Document::with(ir, &["VisibilityList", "AttachedBy", "AssemblyType"])
        .filter(Document::is_from_addon)
    else {
        return;
    };
    let nested = document.containers().and_then(|containers| {
        if containers.is_empty() {
            Ok(Vec::new())
        } else {
            nest(ir, &document, &containers, MAX_ENTRIES)
        }
    });
    // Where a container can't be followed, the whole document converts as stored.
    let left = match nested {
        Ok(left) => left,
        Err(reason) => {
            report.push_coded(
                Severity::Degraded,
                "assembly",
                CODE,
                format!(
                    "the add-on's assembly structure is not applied, because {reason}; the \
                     parts convert as stored, without the containers' placements"
                ),
            );
            return;
        }
    };
    for (object, container) in left {
        let name = document.name(&object);
        report.push_coded(
            Severity::Dropped,
            name,
            CODE,
            format!(
                "{name}: listed by {} but not put into it, so it stays where it is stored; not \
                 supported yet",
                document.name(&container)
            ),
        );
    }
    name_external_members(&document, report);
    place_once(ir, &document, report);
    leave_out_folders(ir, &document, report);
}

/// Name what a container lists from another file, which is not put into it.
fn name_external_members(document: &Document, report: &mut Report) {
    let external: BTreeSet<(&str, &str)> = document
        .order
        .iter()
        .filter(|id| document.is_container(id))
        .flat_map(|id| {
            document
                .links(id)
                .iter()
                .filter(|link| link.external)
                .map(move |link| (id.as_str(), link.object.as_str()))
        })
        .collect();
    for (container, object) in external {
        let name = document.name(container);
        report.push_coded(
            Severity::Dropped,
            name,
            CODE,
            format!(
                "{name}: {} is listed from another file and is not put into it; not supported \
                 yet",
                key(object)
            ),
        );
    }
}

/// The root definition's place in the list: what the document holds at its top.
fn root_index(ir: &CadIr) -> Option<usize> {
    ir.model
        .product_definitions
        .iter()
        .position(|row| matches!(row.storage, Storage::File { source: None, .. }))
}

fn is_object(reference: Option<&Identity>, object: &str) -> bool {
    reference.is_some_and(|id| id.as_str() == object)
}

/// An identity's key: what follows its `#`.
fn key(object: &str) -> &str {
    object.rsplit_once('#').map_or(object, |(_, key)| key)
}

fn mint_occurrence(text: String) -> Result<OccurrenceId, String> {
    OccurrenceId::mint(text).map_err(|err| format!("a part has no usable identity: {err}"))
}

/// The product structure while containers are filled. Nothing is written back to the document
/// unless every container could be filled.
struct Structure<'a> {
    document: &'a Document,
    definitions: Vec<ProductDefinition>,
    occurrences: Vec<Occurrence>,
    /// Each object's definition.
    defined: BTreeMap<String, usize>,
    /// Each occurrence's place in `occurrences`, by its identity.
    rows: BTreeMap<OccurrenceId, usize>,
    /// The occurrences of each object.
    of_object: BTreeMap<String, Vec<OccurrenceId>>,
    /// What the root holds, and what has been taken from it.
    top: BTreeSet<OccurrenceId>,
    taken: BTreeSet<OccurrenceId>,
    taken_bodies: BTreeSet<BodyId>,
    /// How many copies were numbered.
    copied: usize,
    /// The most copies a document may ask for.
    limit: usize,
    /// Bodies the root holds, by the object whose shape they are.
    loose: BTreeMap<String, Vec<BodyId>>,
    body_transforms: BTreeMap<BodyId, Option<Transform>>,
    /// Bodies now in the frame of the part that owns them.
    localized: BTreeSet<BodyId>,
}

impl<'a> Structure<'a> {
    fn new(document: &'a Document, limit: usize) -> Structure<'a> {
        Structure {
            document,
            definitions: Vec::new(),
            occurrences: Vec::new(),
            defined: BTreeMap::new(),
            rows: BTreeMap::new(),
            of_object: BTreeMap::new(),
            top: BTreeSet::new(),
            taken: BTreeSet::new(),
            taken_bodies: BTreeSet::new(),
            copied: 0,
            limit,
            loose: BTreeMap::new(),
            body_transforms: BTreeMap::new(),
            localized: BTreeSet::new(),
        }
    }

    /// Refuse before `more` copies are made when they would pass the limit.
    fn room(&self, more: usize, container: &str) -> Result<(), String> {
        if self.copied.saturating_add(more) > self.limit {
            return Err(self.document.endless(container));
        }
        Ok(())
    }

    fn definition_of(&self, object: &str) -> Option<usize> {
        self.defined.get(object).copied()
    }

    /// Whether `object` has bodies in a definition of its own.
    fn has_own_bodies(&self, object: &str) -> bool {
        self.definition_of(object)
            .and_then(|index| self.definitions.get(index))
            .is_some_and(|row| !row.bodies.is_empty() || !row.instance_bodies.is_empty())
    }

    fn add(&mut self, row: Occurrence) {
        if let Some(object) = &row.native_ref {
            self.of_object
                .entry(object.as_str().to_owned())
                .or_default()
                .push(row.id.clone());
        }
        self.rows.insert(row.id.clone(), self.occurrences.len());
        self.occurrences.push(row);
    }

    fn occurrence(&self, id: &OccurrenceId) -> Option<&Occurrence> {
        self.rows
            .get(id)
            .and_then(|index| self.occurrences.get(*index))
    }

    fn ensure_definition(
        &mut self,
        object: &str,
        kind: ProductDefinitionKind,
    ) -> Result<usize, String> {
        if let Some(index) = self.definition_of(object) {
            return Ok(index);
        }
        let id = ProductDefinitionId::mint(format!(
            "fcstd:model:product_definition#{}:definition",
            key(object)
        ))
        .map_err(|err| format!("a part has no usable identity: {err}"))?;
        let mut row = ProductDefinition::new(id, Storage::Embedded);
        row.kind = Some(kind);
        row.source_name = Some(self.document.name(object).to_owned());
        row.label = self
            .document
            .property(object, "Label")
            .and_then(Property::text)
            .map(str::to_owned);
        row.native_ref = Identity::try_from(object).ok();
        self.definitions.push(row);
        let index = self.definitions.len() - 1;
        self.defined.insert(object.to_owned(), index);
        Ok(index)
    }

    /// Place `object` once more, in nothing yet.
    fn place(&mut self, object: &str, at: Option<Transform>) -> Result<OccurrenceId, String> {
        let definition = self
            .definition_of(object)
            .and_then(|index| self.definitions.get(index))
            .ok_or("a part has no definition")?
            .id
            .clone();
        let id = mint_occurrence(format!("fcstd:model:occurrence#{}:container", key(object)))?;
        let mut row = Occurrence::new(id.clone(), definition, at);
        row.name = Some(object.to_owned());
        row.native_ref = Identity::try_from(object).ok();
        self.add(row);
        Ok(id)
    }

    /// Take the placements of `object` off the top of the document.
    fn take_from_root(&mut self, object: &str) -> Vec<OccurrenceId> {
        let mut out = Vec::new();
        for id in self.of_object.get(object).into_iter().flatten() {
            if self.top.remove(id) {
                self.taken.insert(id.clone());
                out.push(id.clone());
            }
        }
        out
    }

    /// Make the bodies of a plain shape its own part, in the shape's own frame.
    fn own_shape(
        &mut self,
        object: &str,
        bodies: Vec<BodyId>,
    ) -> Result<Vec<OccurrenceId>, String> {
        let mut transforms = bodies
            .iter()
            .map(|body| self.body_transforms.get(body).copied().flatten());
        let first = transforms.next().flatten();
        // One location for the whole shape is the object's placement.
        let at = first
            .filter(|at| at.is_proper_rigid())
            .filter(|_| transforms.all(|other| other == first));
        if at.is_some() {
            self.localized.extend(bodies.iter().cloned());
        }
        self.taken_bodies.extend(bodies.iter().cloned());
        let index = self.ensure_definition(object, ProductDefinitionKind::Object)?;
        if let Some(row) = self.definitions.get_mut(index) {
            row.bodies = bodies;
        }
        Ok(vec![self.place(object, Some(at.unwrap_or_default()))?])
    }

    /// The placements of `object` in `container`, the first that lists it.
    fn first_placements(
        &mut self,
        object: &str,
        container: &str,
        containers: &BTreeSet<&str>,
    ) -> Result<Vec<OccurrenceId>, String> {
        let taken = self.take_from_root(object);
        if !taken.is_empty() {
            return Ok(taken);
        }
        // A part or an assembly places it too: it is in both.
        if let Some(elsewhere) = self.of_object.get(object) {
            self.room(elsewhere.len(), container)?;
            let elsewhere = elsewhere.clone();
            return self.copies(&elsewhere, container);
        }
        if containers.contains(object) {
            let at = self.document.placement(object)?.unwrap_or(IDENTITY);
            let at = Transform::affine(at).ok_or("a container's placement is not finite")?;
            self.ensure_definition(object, ProductDefinitionKind::Part)?;
            return Ok(vec![self.place(object, Some(at))?]);
        }
        match self.loose.remove(object) {
            Some(bodies) => self.own_shape(object, bodies),
            // Reference geometry, or anything else that is no part.
            None => Ok(Vec::new()),
        }
    }

    /// The same placements again, for another container that lists the same object.
    fn copies(
        &mut self,
        placements: &[OccurrenceId],
        container: &str,
    ) -> Result<Vec<OccurrenceId>, String> {
        self.room(placements.len(), container)?;
        let mut out = Vec::new();
        for id in placements {
            let Some(mut row) = self.occurrence(id).cloned() else {
                continue;
            };
            // A container may list the same object any number of times: number the copies.
            row.id = loop {
                self.copied += 1;
                let text = format!("{}/{}/{}", id.as_str(), key(container), self.copied);
                let new = mint_occurrence(text)?;
                if !self.rows.contains_key(&new) {
                    break new;
                }
            };
            out.push(row.id.clone());
            self.add(row);
        }
        Ok(out)
    }

    /// Show or hide what a container places. The object's own visibility is about its place
    /// at the top of the document, where the add-on hides it.
    fn show(&mut self, placements: &[OccurrenceId], shown: bool) -> BTreeSet<ProductDefinitionId> {
        let array = placements.len() > 1
            && placements
                .iter()
                .filter_map(|id| self.occurrence(id))
                .any(|row| row.visible != Some(false));
        let mut prototypes = BTreeSet::new();
        for id in placements {
            let Some(row) = self
                .rows
                .get(id)
                .and_then(|index| self.occurrences.get_mut(*index))
            else {
                continue;
            };
            if !shown {
                row.visible = Some(false);
            } else if !array {
                row.visible = None;
            }
            if shown {
                prototypes.insert(row.prototype.clone());
            }
        }
        prototypes
    }
}

/// Give each Assembly3 container the parts it lists.
fn nest(
    ir: &mut CadIr,
    document: &Document,
    containers: &BTreeMap<String, Vec<Member>>,
    limit: usize,
) -> Result<Vec<(String, String)>, String> {
    let Some(root) = root_index(ir) else {
        return Ok(Vec::new());
    };
    let mut loose: BTreeMap<String, Vec<BodyId>> = BTreeMap::new();
    let top: BTreeSet<&BodyId> = ir
        .model
        .product_definitions
        .get(root)
        .into_iter()
        .flat_map(|row| row.bodies.iter())
        .collect();
    for state in ir.design.scopes.iter().flat_map(|scope| &scope.current) {
        let Some(object) = &state.native_ref else {
            continue;
        };
        let bodies = loose.entry(object.as_str().to_owned()).or_default();
        bodies.extend(
            state
                .bodies
                .iter()
                .filter(|body| top.contains(body))
                .cloned(),
        );
    }
    for bodies in loose.values_mut() {
        let mut seen = BTreeSet::new();
        bodies.retain(|body| seen.insert(body.clone()));
    }
    loose.retain(|_, bodies| !bodies.is_empty());
    let mut defined = BTreeMap::new();
    for (index, row) in ir.model.product_definitions.iter().enumerate() {
        if let Some(object) = &row.native_ref {
            defined.entry(object.as_str().to_owned()).or_insert(index);
        }
    }
    let mut structure = Structure::new(document, limit);
    structure.definitions = ir.model.product_definitions.clone();
    structure.defined = defined;
    structure.top = ir
        .model
        .product_definitions
        .get(root)
        .into_iter()
        .flat_map(|row| row.occurrences.iter().cloned())
        .collect();
    structure.loose = loose;
    structure.body_transforms = ir
        .geometry
        .bodies
        .iter()
        .map(|body| (body.id.clone(), body.transform))
        .collect();
    for row in &ir.model.occurrences {
        structure.add(row.clone());
    }
    // Only containers that hold a part: an assembly's constraints and elements hold none.
    let mut holders: BTreeSet<&str> = BTreeSet::new();
    loop {
        let before = holders.len();
        for (container, members) in containers {
            if members.iter().any(|(member, _)| {
                holders.contains(member.as_str())
                    || structure.loose.contains_key(member)
                    || structure.of_object.contains_key(member)
            }) {
                holders.insert(container.as_str());
            }
        }
        if holders.len() == before {
            break;
        }
    }
    // A shape of its own is at the top, or in the definition that a link to it places.
    if let Some(container) = holders
        .iter()
        .find(|id| structure.loose.contains_key(**id) || structure.has_own_bodies(id))
    {
        return Err(format!(
            "{} stores a shape of its own beside its parts, and which one to keep is not known",
            document.name(container)
        ));
    }
    let mut placed: BTreeMap<String, Vec<OccurrenceId>> = BTreeMap::new();
    let mut shown = BTreeSet::new();
    for container in document
        .order
        .iter()
        .filter(|id| holders.contains(id.as_str()))
    {
        let mut held = Vec::new();
        for (member, visible) in containers.get(container).into_iter().flatten() {
            let rows = match placed.get(member) {
                Some(first) => structure.copies(first, container)?,
                None => {
                    let first = structure.first_placements(member, container, &holders)?;
                    placed.insert(member.clone(), first.clone());
                    first
                }
            };
            shown.extend(structure.show(&rows, *visible));
            held.extend(rows);
        }
        let index = structure.ensure_definition(container, ProductDefinitionKind::Part)?;
        if let Some(row) = structure.definitions.get_mut(index) {
            row.occurrences.extend(held);
        }
    }
    // A container nothing lists stands at the top, unless another object already places it.
    for container in &holders {
        let known = placed.contains_key(*container) || structure.of_object.contains_key(*container);
        if known {
            continue;
        }
        let rows = structure.first_placements(container, "", &holders)?;
        if let Some(row) = structure.definitions.get_mut(root) {
            row.occurrences.extend(rows);
        }
    }
    if let Some(row) = structure.definitions.get_mut(root) {
        row.occurrences.retain(|id| !structure.taken.contains(id));
        row.bodies
            .retain(|body| !structure.taken_bodies.contains(body));
    }
    let left: Vec<(String, String)> = document
        .not_put_in(|object| structure.of_object.contains_key(object))
        .into_iter()
        .map(|(object, container)| (object.to_owned(), container.to_owned()))
        .collect();
    let bodies: BTreeSet<BodyId> = structure
        .definitions
        .iter()
        .filter(|row| shown.contains(&row.id))
        .flat_map(|row| row.bodies.iter().cloned())
        .collect();
    for body in &mut ir.geometry.bodies {
        if structure.localized.contains(&body.id) {
            body.transform = None;
        }
        if bodies.contains(&body.id) {
            body.visible = None;
        }
    }
    ir.model.product_definitions = structure.definitions;
    ir.model.occurrences = structure.occurrences;
    ir.model
        .product_definitions
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .occurrences
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    Ok(left)
}

/// Take a hidden original off the top of the document when a link places the same part.
fn place_once(ir: &mut CadIr, document: &Document, report: &mut Report) {
    let Some(root) = root_index(ir) else {
        return;
    };
    let rows: BTreeMap<OccurrenceId, (ProductDefinitionId, Option<String>, bool)> = ir
        .model
        .occurrences
        .iter()
        .map(|row| {
            let object = row.native_ref.as_ref().map(|id| id.as_str().to_owned());
            let hidden = row.visible == Some(false)
                || object.as_deref().is_some_and(|id| document.hidden(id));
            (row.id.clone(), (row.prototype.clone(), object, hidden))
        })
        .collect();
    let definitions: BTreeMap<&ProductDefinitionId, &ProductDefinition> = ir
        .model
        .product_definitions
        .iter()
        .map(|row| (&row.id, row))
        .collect();
    let Some(top) = ir.model.product_definitions.get(root) else {
        return;
    };
    // An original: its own placement, hidden, of a part that is no folder.
    let originals: BTreeMap<OccurrenceId, ProductDefinitionId> = top
        .occurrences
        .iter()
        .filter_map(|id| {
            let (prototype, object, hidden) = rows.get(id)?;
            let own = object.as_deref().is_some_and(|object| {
                definitions
                    .get(prototype)
                    .is_some_and(|row| is_object(row.native_ref.as_ref(), object))
            });
            (own && *hidden).then(|| (id.clone(), prototype.clone()))
        })
        .collect();
    if originals.is_empty() {
        return;
    }
    // What the rest of the document reaches without them.
    let mut reached: BTreeSet<&ProductDefinitionId> = BTreeSet::new();
    let mut queue: Vec<&ProductDefinition> = vec![top];
    while let Some(definition) = queue.pop() {
        for id in &definition.occurrences {
            if originals.contains_key(id) {
                continue;
            }
            if let Some((prototype, _, _)) = rows.get(id) {
                if reached.insert(prototype) {
                    queue.extend(definitions.get(prototype).copied());
                }
            }
        }
    }
    let dropped: BTreeSet<OccurrenceId> = originals
        .iter()
        .filter(|(_, prototype)| reached.contains(prototype))
        .map(|(id, _)| id.clone())
        .collect();
    if dropped.is_empty() {
        return;
    }
    remove(ir, &dropped);
    report.push(
        Severity::Info,
        "assembly",
        format!(
            "{} hidden original part(s) that the assembly's links place are placed through those \
             links, not a second time beside them",
            dropped.len()
        ),
    );
}

/// Folders and settings objects hold no shape and place nothing, so they are no components.
fn leave_out_folders(ir: &mut CadIr, document: &Document, report: &mut Report) {
    let empty: BTreeMap<&str, &str> = ir
        .model
        .product_definitions
        .iter()
        .filter(|row| {
            row.bodies.is_empty() && row.occurrences.is_empty() && row.instance_bodies.is_empty()
        })
        .filter_map(|row| Some((row.id.as_str(), row.native_ref.as_ref()?.as_str())))
        .filter(|(_, object)| {
            document.objects.get(*object).is_some_and(|object| {
                matches!(
                    object.type_name.as_str(),
                    "App::DocumentObjectGroup" | "App::FeaturePython"
                )
            })
        })
        .collect();
    let dropped: BTreeSet<OccurrenceId> = ir
        .model
        .occurrences
        .iter()
        .filter(|row| {
            empty
                .get(row.prototype.as_str())
                .is_some_and(|object| is_object(row.native_ref.as_ref(), object))
        })
        .map(|row| row.id.clone())
        .collect();
    if dropped.is_empty() {
        return;
    }
    remove(ir, &dropped);
    report.push(
        Severity::Info,
        "assembly",
        format!(
            "{} folder(s) and settings object(s) of the assembly hold no shape and are not \
             written as components",
            dropped.len()
        ),
    );
}

fn remove(ir: &mut CadIr, dropped: &BTreeSet<OccurrenceId>) {
    for row in &mut ir.model.product_definitions {
        row.occurrences.retain(|id| !dropped.contains(id));
    }
    ir.model
        .occurrences
        .retain(|row| !dropped.contains(&row.id));
}

/// The objects whose own visibility says nothing about the assembly: an Assembly3 container
/// shows or hides its parts itself, and a hidden original that only links place is shown by
/// those links. `document` is the whole document, after [`restore`].
pub(crate) fn shown_elsewhere(document: &Value) -> BTreeSet<String> {
    let native = document.pointer("/native/fcstd").unwrap_or(&Value::Null);
    let properties = listed(native.get("properties"));
    if !properties.iter().any(|row| {
        row.get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| matches!(name, "VisibilityList" | "AttachedBy" | "AssemblyType"))
    }) {
        return BTreeSet::new();
    }
    let records = Document::new(listed(native.get("objects")).iter(), properties.iter());
    if !records.is_from_addon() {
        return BTreeSet::new();
    }
    exempt(&records, document)
}

/// [`shown_elsewhere`], for records that are already read.
fn exempt(records: &Document, document: &Value) -> BTreeSet<String> {
    // [`restore`] changed nothing where a container can't be followed.
    let Ok(containers) = records.containers() else {
        return BTreeSet::new();
    };
    let text = |row: &Value, name: &str| row.get(name).and_then(Value::as_str).map(str::to_owned);
    let occurrences: BTreeMap<String, String> = listed(document.pointer("/model/occurrences"))
        .iter()
        .filter_map(|row| Some((text(row, "id")?, text(row, "native_ref")?)))
        .collect();
    // The members that a container's definition holds, which shows that nesting happened.
    let mut held: BTreeSet<(String, &str)> = BTreeSet::new();
    for definition in listed(document.pointer("/model/product_definitions")) {
        let Some(container) =
            text(definition, "native_ref").filter(|id| containers.contains_key(id))
        else {
            continue;
        };
        for id in listed(definition.get("occurrences")) {
            if let Some(member) = id.as_str().and_then(|id| occurrences.get(id)) {
                held.insert((container.clone(), member.as_str()));
            }
        }
    }
    if !containers.is_empty() && held.is_empty() {
        return BTreeSet::new();
    }
    let placed: BTreeSet<&str> = occurrences.values().map(String::as_str).collect();
    let mut out: BTreeSet<String> = records
        .order
        .iter()
        .filter_map(|link| linked(records, link))
        .filter(|object| !placed.contains(object))
        .map(str::to_owned)
        .collect();
    out.extend(held.into_iter().map(|(_, member)| member.to_owned()));
    out
}

/// What an attached part is held to.
enum Held {
    /// The assembly the part is in.
    Assembly,
    /// Another part of the same assembly.
    Part(String),
}

/// What `object` is attached to, when both coordinate systems are known and put the part
/// exactly where the document places it.
fn attachment(document: &Document, object: &str) -> Option<Held> {
    let text = |name: &str| document.property(object, name)?.text();
    let by = text("AttachedBy")?.strip_prefix('#')?;
    let (to, frame) = text("AttachedTo")?.split_once('#')?;
    let offset = matrix(document.property(object, "AttachmentOffset")?)?;
    let at = document.placement(object).ok()??;
    let part = linked(document, object)?;
    let own = frame_in(document, part, by)?;
    let holders = document.holders.get(object)?;
    let (held, outer) = if to == PARENT {
        let assembly = holders
            .iter()
            .filter_map(|index| document.order.get(*index))
            .find(|id| document.has_type(id, "App::Part"))?;
        (Held::Assembly, frame_in(document, assembly, frame)?)
    } else {
        // What one of the object's own holders also lists under that name.
        let target = holders
            .iter()
            .filter_map(|index| document.order.get(*index))
            .find_map(|holder| document.held(holder, to))?;
        let target_at = document.placement(target).ok()??;
        let inner = frame_in(document, linked(document, target)?, frame)?;
        (Held::Part(target.to_owned()), compose(&target_at, &inner))
    };
    let expected = compose(&compose(&outer, &offset), &inverse(&own));
    let same = expected
        .iter()
        .flatten()
        .zip(at.iter().flatten())
        .all(|(a, b)| (a - b).abs() <= SAME);
    same.then_some(held)
}

/// The part a link in this document places.
fn linked<'a>(document: &'a Document, link: &str) -> Option<&'a str> {
    let [target] = document.property(link, "LinkedObject")?.links.as_slice() else {
        return None;
    };
    (!target.external && !target.subelement).then_some(target.object.as_str())
}

/// Where the coordinate system named `name` is in the part `holder`.
fn frame_in(document: &Document, holder: &str, name: &str) -> Option<Placement3x4> {
    let frame = document.held(holder, name)?;
    document
        .objects
        .get(frame)
        .filter(|row| row.type_name.ends_with("CoordinateSystem"))?;
    document.placement(frame).ok()?
}

/// A rigid joint row for each attachment that holds its part exactly where it is stored.
/// `placed` lists the placed occurrences, each with what it is placed in.
pub(crate) fn attachment_joints(ir: &CadIr, placed: &[Value], report: &mut Report) -> Vec<Value> {
    let Some(document) = Document::with(ir, &["AttachedBy"]) else {
        return Vec::new();
    };
    let holding = ir
        .model
        .product_definitions
        .iter()
        .filter(|row| !row.occurrences.is_empty())
        .filter_map(|row| Some(row.native_ref.as_ref()?.as_str()));
    // Where the structure was not applied, parts are left as stored: name every attachment.
    let placed = if document.applied(holding) {
        placed
    } else {
        &[]
    };
    joints_for(&document, placed, report)
}

/// [`attachment_joints`], for records that are already read. An attachment that holds is named
/// when its part is not among `placed`, as it then has no joint.
fn joints_for(document: &Document, placed: &[Value], report: &mut Report) -> Vec<Value> {
    fn text<'a>(row: &'a Value, pointer: &str) -> &'a str {
        row.pointer(pointer)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }
    let by_id: BTreeMap<&str, &Value> = placed.iter().map(|row| (text(row, "/id"), row)).collect();
    // The first placement of each object in each occurrence.
    let mut by_place: BTreeMap<(&str, &str), &Value> = BTreeMap::new();
    for row in placed {
        by_place
            .entry((text(row, "/native_ref"), text(row, "/parent/occurrence")))
            .or_insert(row);
    }
    let mut named = named_attachments(report);
    let mut held: BTreeMap<String, Option<Held>> = BTreeMap::new();
    for row in placed {
        let object = text(row, "/native_ref");
        held.entry(object.to_owned())
            .or_insert_with(|| attachment(document, object));
    }
    // A part held to its assembly is fixed in the design only when the assembly is too.
    let fixed = |row: &Value| {
        let mut row = row;
        for _ in 0..=MAX_DEPTH {
            let Some(parent) = by_id.get(text(row, "/parent/occurrence")) else {
                return true;
            };
            if text(parent, "/parent/occurrence").is_empty() {
                return true;
            }
            if !matches!(
                held.get(text(parent, "/native_ref")),
                Some(Some(Held::Assembly))
            ) {
                return false;
            }
            row = *parent;
        }
        false
    };
    let connector = |id: &str, frame: Placement3x4| {
        json!({"frame": frame, "operand": {
            "container": {"kind": "occurrence", "occurrence": id}, "subelements": []}})
    };
    let mut joints = Vec::new();
    for row in placed {
        let (id, object) = (text(row, "/id"), text(row, "/native_ref"));
        let parent = text(row, "/parent/occurrence");
        let joint = match held.get(object) {
            Some(Some(Held::Assembly)) if fixed(row) => Some(json!({
                "kind": "grounded",
                "value": {"connector": connector(id, IDENTITY), "offset_frame": IDENTITY}
            })),
            Some(Some(Held::Part(target))) => {
                by_place.get(&(target.as_str(), parent)).and_then(|other| {
                    // One frame, seen from both parts, so that neither moves.
                    let at = document.placement(object).ok()??;
                    let to = document.placement(target).ok()??;
                    Some(json!({"kind": "pair", "value": {
                    "kind": {"kind": "fixed"},
                    "frame_sense": "aligned",
                    "connectors": [
                        connector(text(other, "/id"), IDENTITY),
                        connector(id, compose(&inverse(&at), &to)),
                    ]}}))
                })
            }
            Some(None) | None => continue,
            Some(Some(Held::Assembly)) => None,
        };
        match joint {
            Some(operands) => joints.push(json!({
                "id": format!("{id}:attachment"),
                "suppressed": false,
                "operands": operands,
            })),
            None => left_out(document, object, &mut named, report),
        }
    }
    for object in &document.order {
        if !held.contains_key(object) && attachment(document, object).is_some() {
            left_out(document, object, &mut named, report);
        }
    }
    joints
}

/// The names of the objects whose attachment the report already names.
fn named_attachments(report: &Report) -> BTreeSet<String> {
    report
        .losses()
        .iter()
        .filter(|loss| {
            loss.code.as_deref() == Some(CODE) && loss.detail.contains(": attachment of ")
        })
        .map(|loss| loss.subject.clone())
        .collect()
}

fn left_out(document: &Document, object: &str, named: &mut BTreeSet<String>, report: &mut Report) {
    let text = |name: &str| {
        document
            .property(object, name)
            .and_then(Property::text)
            .unwrap_or("nothing named")
    };
    let name = document.name(object);
    // Once per object, however many places find that it has no joint.
    if !named.insert(name.to_owned()) {
        return;
    }
    report.push_coded(
        Severity::Dropped,
        name,
        CODE,
        format!(
            "{name}: attachment of {} to {} left out, and the part stays where it is stored; \
             not supported yet",
            text("AttachedBy"),
            text("AttachedTo")
        ),
    );
}

/// Name the solver and attachment data that is not carried, once per object.
pub(crate) fn record(ir: &CadIr, report: &mut Report) {
    let names = [
        "AttachedBy",
        "SolverId",
        "Assembly3Version",
        "VisibilityList",
    ];
    let Some(document) = Document::with(ir, &names) else {
        return;
    };
    name_findings(&document, report);
}

/// [`record`], for records that are already read.
fn name_findings(document: &Document, report: &mut Report) {
    let constraints = document.constraints();
    let mut named = named_attachments(report);
    for object in document.unsure() {
        let name = document.name(object);
        report.push_coded(
            Severity::Degraded,
            name,
            CODE,
            format!(
                "{name}: lists objects as a container does, but isn't recognized as an \
                 Assembly3 assembly or one of its lists, so it converts as stored"
            ),
        );
    }
    for object in &document.order {
        let name = document.name(object);
        let stated = |property: &str| {
            document
                .property(object, property)
                .and_then(Property::text)
                .is_some()
        };
        if stated("AttachedBy") {
            // One that holds is written as a rigid joint, or named where that fails.
            if attachment(document, object).is_none() {
                left_out(document, object, &mut named, report);
            }
        } else if constraints.contains(object.as_str()) {
            report.push_coded(
                Severity::Dropped,
                name,
                CODE,
                format!(
                    "{name}: Assembly3 constraint left out, and its parts stay where they are \
                     stored; not supported yet"
                ),
            );
        } else if stated("SolverId") || stated("Assembly3Version") {
            report.push_coded(
                Severity::Dropped,
                name,
                CODE,
                format!(
                    "{name}: Assembly3 or Assembly4 solver behavior left out, and its parts stay \
                     where they are stored; not supported yet"
                ),
            );
        }
    }
}

#[cfg(test)]
#[path = "freecad_addons_tests.rs"]
mod tests;
