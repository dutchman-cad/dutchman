//! Where a FreeCAD sketch's projected (external) geometry comes from.
//!
//! cadmpeg states each external geometry as a projection of a native pick such as `Edge7` of
//! the feature `Pad`, next to the curve FreeCAD saved for it. The pick is not resolved to a
//! record. The document's element map gives the persistent name of `Edge7`, and the feature's
//! stored result lists the same name beside the edge it belongs to, so the edge is found by
//! joining the two statements. Nothing is matched by position or by order here, and a pick the
//! two do not join on one entity keeps the reason instead of a source.
//!
//! The sketch entity rows gain an `external` field for the writer:
//!
//! - on the projected entity: `link` (`current`, `locked`, or `broken`), the pick's `name`, and
//!   either `edge` (a sampled edge), `vertex` (a point), or `reason`;
//! - on a point the reader made for one of its ends or its center: `of` and `role`.

use std::collections::BTreeMap;

use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::native::NativeNamespace;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::json::{kind, payload, rows, text};
use super::states::StateIndex;

/// The entity setting that names the link property an external geometry is stored in.
pub(crate) const LINK_PROPERTY: &str = "fcstd:external_link_property";

/// Adds `external` to the rows of `built` that a FreeCAD sketch projects from elsewhere.
pub(super) fn annotate(ir: &CadIr, states: &StateIndex<'_>, design: &Value, built: &mut [Value]) {
    let Some(native) = super::slice_native::records(ir) else {
        return;
    };
    let entities: BTreeMap<&str, &Value> = rows(design, "sketch_entities")
        .filter_map(|entity| Some((text(entity, "id")?, entity)))
        .collect();
    if !entities.values().any(|entity| derivation(entity).is_some()) {
        return;
    }
    let features: BTreeMap<&str, &Value> = rows(design, "features")
        .filter_map(|feature| Some((text(feature, "id")?, feature)))
        .collect();
    let mut sources = Sources {
        native,
        states,
        features,
        producers: BTreeMap::new(),
    };
    for row in built {
        let Some(entity) = text(row, "id").and_then(|id| entities.get(id)) else {
            continue;
        };
        let mut construction = None;
        let external = match derivation(entity) {
            Some(derivation) => sources.external(derivation),
            None => match role(entity, &entities) {
                Some(external) => {
                    // A point made for an end or a center is a reference as its curve is.
                    construction = text(&external, "of")
                        .and_then(|curve| entities.get(curve))
                        .and_then(|curve| curve.get("construction"))
                        .and_then(Value::as_bool);
                    external
                }
                None => continue,
            },
        };
        if let Some(fields) = row.as_object_mut() {
            fields.insert("external".to_owned(), external);
            if let Some(construction) = construction {
                fields.insert("construction".to_owned(), json!(construction));
            }
        }
    }
}

/// The features the picks of a projected entity are elements of.
pub(super) fn picked_features(entity: &Value) -> Vec<String> {
    picks(entity)
        .filter_map(|pick| {
            let owner = pick.pointer("/target/value/within")?;
            (kind(owner) == Some("feature"))
                .then(|| payload(owner).as_str())
                .flatten()
                .map(str::to_owned)
        })
        .collect()
}

/// The named picks a projected entity was made from.
pub(crate) fn picks(entity: &Value) -> impl Iterator<Item = &Value> {
    derivation(entity)
        .and_then(|derivation| derivation.pointer("/source/picks"))
        .filter(|picks| kind(picks) == Some("named"))
        .and_then(|picks| payload(picks).as_array())
        .into_iter()
        .flatten()
}

/// The derivation of an entity projected from outside its sketch.
fn derivation(entity: &Value) -> Option<&Value> {
    let definition = entity.get("definition")?;
    let form = payload(definition).get("form")?;
    (kind(definition) == Some("defined")
        && kind(form) == Some("derived")
        && payload(form).get("mode").and_then(kind) == Some("project"))
    .then(|| payload(form))
}

/// The projected entity a point is an end or the center of; the first, where edges meet.
fn role(entity: &Value, entities: &BTreeMap<&str, &Value>) -> Option<Value> {
    rows(entity, "roles").find_map(|role| {
        let of = text(role, "of")?;
        derivation(entities.get(of)?)?;
        let name = role.get("role").and_then(kind)?;
        matches!(name, "start" | "end" | "center").then(|| json!({"of": of, "role": name}))
    })
}

/// The stored result of a feature, with the two halves of its name table.
struct Producer {
    /// A document that holds only the result's geometry.
    ir: CadIr,
    /// The edges and vertices of the result by persistent name.
    named: BTreeMap<String, Vec<EntityRef>>,
    /// The persistent names by index name (`Edge`, then the number after it).
    indexed: BTreeMap<String, Vec<Vec<String>>>,
}

struct Sources<'a, 'ir> {
    native: &'a NativeNamespace,
    states: &'a StateIndex<'ir>,
    features: BTreeMap<&'a str, &'a Value>,
    producers: BTreeMap<String, Result<Producer, String>>,
}

impl Sources<'_, '_> {
    fn external(&mut self, derivation: &Value) -> Value {
        let link = text(derivation, "link");
        let picks = derivation.pointer("/source/picks").unwrap_or(&Value::Null);
        let pick = match (kind(picks), payload(picks).as_array().map(Vec::as_slice)) {
            (Some("named"), Some([pick])) => Some(pick),
            _ => None,
        };
        let element = pick
            .and_then(|pick| pick.pointer("/native/value"))
            .filter(|name| kind(name) == Some("text"))
            .and_then(|name| payload(name).as_str());
        let feature = pick
            .and_then(|pick| pick.pointer("/target/value/within"))
            .filter(|owner| kind(owner) == Some("feature"))
            .and_then(|owner| payload(owner).as_str());
        let mut external = json!({"link": link});
        let Some(fields) = external.as_object_mut() else {
            return external;
        };
        let owner = feature.map(|id| {
            self.features
                .get(id)
                .copied()
                .and_then(|feature| text(feature, "name"))
                .unwrap_or(id)
        });
        match (owner, element) {
            (Some(owner), Some(element)) => {
                fields.insert("name".to_owned(), json!(format!("{owner}.{element}")));
            }
            (None, Some(element)) => {
                fields.insert("name".to_owned(), json!(element));
            }
            _ => {}
        }
        // A broken or locked reference follows nothing, whatever it once named.
        if link != Some("current") {
            return external;
        }
        let found = match (feature, element) {
            (Some(feature), Some(element)) => self.element(feature, element),
            _ => Err("it does not name an edge or a corner of one earlier feature".to_owned()),
        };
        match found {
            Ok((key, source)) => fields.insert(key.to_owned(), source),
            Err(reason) => fields.insert("reason".to_owned(), json!(reason)),
        };
        external
    }

    /// The edge or vertex `element` (such as `Edge7`) of the result of `feature`.
    fn element(&mut self, feature: &str, element: &str) -> Result<(&'static str, Value), String> {
        let unnamed = || format!("the file does not say which stored edge or corner {element} is");
        let split = element
            .find(|c: char| c.is_ascii_digit())
            .ok_or_else(unnamed)?;
        let (group, number) = element.split_at(split);
        if !matches!(group, "Edge" | "Vertex") {
            return Err(format!("{element} is not an edge or a corner"));
        }
        let number: usize = number.parse().map_err(|_| unnamed())?;
        if !self.producers.contains_key(feature) {
            let producer = self.producer(feature);
            self.producers.insert(feature.to_owned(), producer);
        }
        let producer = match self.producers.get(feature) {
            Some(Ok(producer)) => producer,
            Some(Err(reason)) => return Err(reason.clone()),
            None => return Err(unnamed()),
        };
        let mut found: Vec<&EntityRef> = Vec::new();
        for name in producer
            .indexed
            .get(group)
            .and_then(|names| names.get(number))
            .into_iter()
            .flatten()
        {
            for entity in producer.named.get(name).into_iter().flatten() {
                let kind = match entity {
                    EntityRef::Edge(_) => "Edge",
                    EntityRef::Vertex(_) => "Vertex",
                    _ => continue,
                };
                if kind == group && !found.contains(&entity) {
                    found.push(entity);
                }
            }
        }
        let [entity] = found.as_slice() else {
            return Err(unnamed());
        };
        match entity {
            EntityRef::Edge(id) => producer
                .edge(id.as_str())
                .map(|edge| ("edge", edge))
                .ok_or_else(|| format!("the stored curve of {element} could not be measured")),
            EntityRef::Vertex(id) => producer
                .vertex(id.as_str())
                .map(|point| ("vertex", point))
                .ok_or_else(|| format!("the stored position of {element} could not be measured")),
            _ => Err(unnamed()),
        }
    }

    fn producer(&self, feature: &str) -> Result<Producer, String> {
        let unstored = || "the file keeps no result of the feature it refers to".to_owned();
        let state = self.states.after_feature(feature).ok_or_else(unstored)?;
        let mut named: BTreeMap<String, Vec<EntityRef>> = BTreeMap::new();
        for (entity, name) in state.names() {
            let Some(native) = name.native.as_ref() else {
                continue;
            };
            if let NativeNameValue::Text(name) = &native.value {
                named
                    .entry(name.as_str().to_owned())
                    .or_default()
                    .push(entity.clone());
            }
        }
        let indexed = self
            .features
            .get(feature)
            .and_then(|feature| text(feature, "native_ref"))
            .and_then(|object| indexed_names(self.native, object))
            .ok_or("the file keeps no names for the edges of the feature it refers to")?;
        let mut ir = CadIr::empty();
        ir.geometry = state.records().clone();
        // An edge is measured in its body's placement, so the bodies must agree on one.
        let mut placements = ir.geometry.bodies.iter().map(|body| body.transform);
        let first = placements.next().ok_or_else(unstored)?;
        if placements.any(|placement| placement != first) {
            return Err("the feature it refers to made several bodies in different places".into());
        }
        Ok(Producer { ir, named, indexed })
    }
}

impl Producer {
    fn edge(&self, id: &str) -> Option<Value> {
        let body = self.ir.geometry.bodies.first()?;
        crate::input_edges::sample(&self.ir, id, body.id.as_str())
    }

    fn vertex(&self, id: &str) -> Option<Value> {
        let geometry = &self.ir.geometry;
        let vertex = geometry.vertices.iter().find(|v| v.id.as_str() == id)?;
        let point = geometry.points.iter().find(|p| p.id == vertex.point)?;
        let transform = geometry
            .bodies
            .first()?
            .transform
            .unwrap_or_else(cadmpeg_ir::transform::Transform::identity);
        serde_json::to_value(transform.apply_point(point.position().get())?).ok()
    }
}

/// The persistent names of each element of `object`'s shape, by group and index, as the
/// document's element map lists them.
fn indexed_names(
    native: &NativeNamespace,
    object: &str,
) -> Option<BTreeMap<String, Vec<Vec<String>>>> {
    let is = |record: &cadmpeg_ir::native::NativeRecord, field: &str, wanted: &str| {
        record.field(field).as_ref().and_then(Value::as_str) == Some(wanted)
    };
    let property = native
        .arenas()
        .get("properties")?
        .iter()
        .find(|property| is(property, "owner", object) && is(property, "name", "Shape"))?;
    let map = native
        .arenas()
        .get("element_maps")?
        .iter()
        .find(|map| is(map, "property", property.id()))?;
    let root = map.field("map_id")?;
    let maps = map.field("maps")?;
    let mut roots = maps
        .as_array()?
        .iter()
        .filter(|map| map.get("map_id") == Some(&root));
    let own = roots.next()?;
    if roots.next().is_some() {
        return None;
    }
    let mut indexed = BTreeMap::new();
    for group in rows(own, "groups") {
        // A group with children takes part of its numbering from another map.
        if rows(group, "children").next().is_some() {
            continue;
        }
        let names = rows(group, "names")
            .map(|names| {
                names
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|name| text(name, "resolved").map(str::to_owned))
                    .collect()
            })
            .collect();
        indexed.insert(text(group, "indexed_name")?.to_owned(), names);
    }
    Some(indexed)
}
