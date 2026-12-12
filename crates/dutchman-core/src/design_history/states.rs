//! The bodies the stored states of the design layer hold that the final geometry does not: the
//! body a feature made and a later feature consumed, and the earlier state of a body a later
//! feature changed.
//!
//! The design layer states each stored state as an evaluation of a position of the history: the
//! model after a member, or at the start of a container. The bodies a feature's input state
//! holds and its own state does not are the bodies it consumed; the bodies its own state holds
//! and its input state does not are the bodies it made. A body the final geometry does not hold,
//! or holds with other faces, exists only in these states, so a conversion that wants it reads
//! the state again through [`topology`].

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::evaluation::Evaluation;
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::names::{GenerationRole, NameKind, TopoName};
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

/// A body only a stored state of the history holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateBody {
    /// The body's id in the state that holds it.
    pub id: String,
    /// The body's name, when the state gives it one.
    pub name: Option<String>,
    /// The evaluation that holds the state.
    pub evaluation: String,
    /// The body of the final geometry this is an earlier state of, when the final geometry holds
    /// a body of the same id with other faces.
    pub state_of: Option<String>,
}

/// Where a feature stands: its scope, the position before it and the position after it.
struct Place<'a> {
    scope: &'a DesignScope,
    before: Position,
    after: Position,
}

/// The members of `container` in order, nested containers flattened, as `(feature, the position
/// before it, the position after it)`.
fn walk(
    containers: &BTreeMap<&str, &Container>,
    id: &ContainerId,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<(FeatureId, Position, Position)>,
) {
    if !seen.insert(id.as_str().to_owned()) {
        return;
    }
    let Some(container) = containers.get(id.as_str()) else {
        return;
    };
    let members: Vec<&Member> = match container {
        Container::Ordered { members, .. } => members.iter().collect(),
        // No order is stated in a container of another kind, so no position before a member of
        // it is.
        Container::Unordered { .. } | Container::Unstated { .. } => return,
    };
    let mut before = Position::Start(id.clone());
    for member in members {
        let after = Position::After(member.clone());
        match member {
            Member::Feature(feature) => out.push((feature.clone(), before.clone(), after.clone())),
            Member::Container(inner) => walk(containers, inner, seen, out),
        }
        before = after;
    }
}

/// Timeline positions shared by all output lookups in one projection.
pub(super) struct OutputIndex<'a> {
    places: BTreeMap<String, Place<'a>>,
    named: BTreeMap<&'a str, Vec<String>>,
}

impl<'a> OutputIndex<'a> {
    pub(super) fn new(ir: &'a CadIr) -> Self {
        let containers: BTreeMap<&str, &Container> = ir
            .design
            .containers
            .iter()
            .map(|container| (container.id().as_str(), container))
            .collect();
        let mut places = BTreeMap::new();
        for scope in &ir.design.scopes {
            let mut order = Vec::new();
            let mut seen = BTreeSet::new();
            for root in &scope.roots {
                walk(&containers, root, &mut seen, &mut order);
            }
            for (id, before, after) in order {
                // The scan returned the first occurrence, including across scopes.
                places.entry(id.as_str().to_owned()).or_insert(Place {
                    scope,
                    before,
                    after,
                });
            }
        }
        let bodies: BTreeSet<&str> = ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.as_str())
            .collect();
        let mut named: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for (entity, entry) in ir.design.names.entries() {
            if let (
                EntityRef::Body(body),
                Some(TopoName::Generated {
                    kind: NameKind::Body,
                    feature,
                    role: Some(GenerationRole::Body),
                    ..
                }),
            ) = (entity, &entry.name)
            {
                if bodies.contains(body.as_str()) {
                    named
                        .entry(feature.as_str())
                        .or_default()
                        .push(body.as_str().to_owned());
                }
            }
        }
        Self { places, named }
    }

    pub(super) fn final_outputs(&self, ir: &CadIr, feature: &str) -> Vec<String> {
        final_outputs_at(ir, self.places.get(feature))
    }

    pub(super) fn named_outputs(&self, feature: &str) -> Vec<String> {
        self.named.get(feature).cloned().unwrap_or_default()
    }
}

fn place<'a>(ir: &'a CadIr, feature: &str) -> Option<Place<'a>> {
    let containers: BTreeMap<&str, &Container> = ir
        .design
        .containers
        .iter()
        .map(|container| (container.id().as_str(), container))
        .collect();
    for scope in &ir.design.scopes {
        let mut order = Vec::new();
        let mut seen = BTreeSet::new();
        for root in &scope.roots {
            walk(&containers, root, &mut seen, &mut order);
        }
        if let Some((_, before, after)) =
            order.into_iter().find(|(id, _, _)| id.as_str() == feature)
        {
            return Some(Place {
                scope,
                before,
                after,
            });
        }
    }
    None
}

/// The evaluation of the state of `scope` at `position`, when the design layer stores one.
fn evaluation<'a>(
    ir: &'a CadIr,
    scope: &DesignScope,
    position: &Position,
) -> Option<&'a Evaluation> {
    let of = Evaluated::State(position.clone());
    ir.design.evaluations.iter().find(|evaluation| {
        evaluation.scope == scope.definition
            && evaluation.configuration == scope.active_configuration
            && evaluation.content.is_some()
            && evaluation.of == of
    })
}

/// The bodies of the state of `scope` at `position`, with their names, when it is stored and
/// resolves.
fn bodies(
    ir: &CadIr,
    scope: &DesignScope,
    position: &Position,
) -> Option<(String, BTreeMap<String, Option<String>>, Topology)> {
    let evaluation = evaluation(ir, scope, position)?;
    let state = ir
        .resolved_evaluation_state(&evaluation.id, &ResourceLimits::default())
        .ok()?;
    let records = state.records().clone();
    let named = records
        .bodies
        .iter()
        .map(|body| (body.id.as_str().to_owned(), body.name.clone()))
        .collect();
    Some((evaluation.id.as_str().to_owned(), named, records))
}

/// The ids of the faces of `body` in `topology`.
fn faces(topology: &Topology, body: &str) -> BTreeSet<String> {
    let regions: BTreeSet<&str> = topology
        .regions
        .iter()
        .filter(|region| region.body.as_str() == body)
        .map(|region| region.id.as_str())
        .collect();
    let shells: BTreeSet<&str> = topology
        .shells
        .iter()
        .filter(|shell| regions.contains(shell.region.as_str()))
        .map(|shell| shell.id.as_str())
        .collect();
    topology
        .faces
        .iter()
        .filter(|face| shells.contains(face.shell.as_str()))
        .map(|face| face.id.as_str().to_owned())
        .collect()
}

/// The bodies the state after `feature` holds that the state before it does not, and the final
/// geometry does not hold either (or holds with other faces): the bodies the feature made that
/// only the history keeps. Empty when the design layer stores no state on either side of it.
pub fn made_by(ir: &CadIr, feature: &str) -> Vec<StateBody> {
    let Some(place) = place(ir, feature) else {
        return Vec::new();
    };
    let Some((evaluation, after, records)) = bodies(ir, place.scope, &place.after) else {
        return Vec::new();
    };
    let before = bodies(ir, place.scope, &place.before)
        .map(|(_, bodies, _)| bodies)
        .unwrap_or_default();
    let mut found = Vec::new();
    for (id, name) in after {
        if before.contains_key(&id) {
            continue;
        }
        let state_of = if ir.geometry.bodies.iter().any(|body| body.id.as_str() == id) {
            // The final geometry holds this body: the state is only of use when a later feature
            // has changed it.
            if faces(&ir.geometry, &id) == faces(&records, &id) {
                continue;
            }
            Some(id.clone())
        } else {
            None
        };
        found.push(StateBody {
            id,
            name,
            evaluation: evaluation.clone(),
            state_of,
        });
    }
    found
}

/// Final bodies first appearing in the stored state after this feature. These are
/// ordinary output bindings, rather than historical bodies requiring an import.
#[cfg(test)]
pub(super) fn final_outputs(ir: &CadIr, feature: &str) -> Vec<String> {
    final_outputs_at(ir, place(ir, feature).as_ref())
}

fn final_outputs_at(ir: &CadIr, place: Option<&Place<'_>>) -> Vec<String> {
    let Some(place) = place else {
        return Vec::new();
    };
    let Some((_, after, records)) = bodies(ir, place.scope, &place.after) else {
        return Vec::new();
    };
    let before = bodies(ir, place.scope, &place.before)
        .map(|(_, bodies, _)| bodies)
        .unwrap_or_default();
    after
        .into_keys()
        .filter(|id| {
            !before.contains_key(id)
                && ir.geometry.bodies.iter().any(|body| body.id.as_str() == id)
                && faces(&ir.geometry, id) == faces(&records, id)
        })
        .collect()
}

/// Final bodies the design layer's name table states `feature` generated as a body. A source
/// with no stored states binds its parts through these names.
#[cfg(test)]
pub(super) fn named_outputs(ir: &CadIr, feature: &str) -> Vec<String> {
    ir.design
        .names
        .entries()
        .iter()
        .filter_map(|(entity, entry)| match (entity, &entry.name) {
            (
                EntityRef::Body(body),
                Some(TopoName::Generated {
                    kind: NameKind::Body,
                    feature: producer,
                    role: Some(GenerationRole::Body),
                    ..
                }),
            ) if producer.as_str() == feature => Some(body.as_str()),
            _ => None,
        })
        .filter(|id| {
            ir.geometry
                .bodies
                .iter()
                .any(|body| body.id.as_str() == *id)
        })
        .map(str::to_owned)
        .collect()
}

/// The bodies the state before `feature` holds that the state after it does not: the bodies the
/// feature consumed. Empty when the design layer stores no state on either side of it.
pub fn consumed_by(ir: &CadIr, feature: &str) -> Vec<StateBody> {
    let Some(place) = place(ir, feature) else {
        return Vec::new();
    };
    let Some((_, after, _)) = bodies(ir, place.scope, &place.after) else {
        return Vec::new();
    };
    let Some((evaluation, before, _)) = bodies(ir, place.scope, &place.before) else {
        return Vec::new();
    };
    before
        .into_iter()
        .filter(|(id, _)| !after.contains_key(id))
        .map(|(id, name)| StateBody {
            id,
            name,
            evaluation: evaluation.clone(),
            state_of: None,
        })
        .collect()
}

/// The records of the stored state that holds `body`.
pub fn topology(ir: &CadIr, body: &StateBody) -> Option<Topology> {
    let id = ir
        .design
        .evaluations
        .iter()
        .find(|evaluation| evaluation.id.as_str() == body.evaluation)?
        .id
        .clone();
    ir.resolved_evaluation_state(&id, &ResourceLimits::default())
        .ok()
        .map(|state| state.records().clone())
}

/// The most edges of a stored input state the projection samples.
const SAMPLED_EDGES: usize = 2_000;

/// The input topology of `feature` as the history mappers read it: the faces and edges of the
/// state stored just before it, with each edge sampled and the faces beside it named. A face
/// that borders an edge the projection cannot sample (a carrier other than a line or a circle)
/// is left out, so a pick of it is refused rather than read from a partial boundary. `None`
/// when the design layer stores no state before the feature, or the state holds several bodies.
pub(crate) fn input_topology(ir: &CadIr, feature: &str) -> Option<Value> {
    let place = place(ir, feature)?;
    let evaluation = evaluation(ir, place.scope, &place.before)?;
    let state = ir
        .resolved_evaluation_state(&evaluation.id, &ResourceLimits::default())
        .ok()?;
    // A state of several bodies (an assembly's scope) or past the sampling bound is never
    // sampled, so decide that on the typed records before copying them to JSON: the copy of a
    // whole assembly's geometry for each blend ran a large assembly out of memory.
    if state.records().bodies.len() != 1 || state.records().faces.len() > SAMPLED_EDGES {
        return None;
    }
    if state.names().len() > SAMPLED_EDGES {
        return None;
    }
    let entity_names: Vec<_> = state
        .names()
        .iter()
        .filter_map(|(entity, entry)| Some(json!({"entity": entity, "name": entry.name.as_ref()?})))
        .collect();
    let records = state.records().clone();
    let rows = serde_json::to_value(&records).ok()?;
    let by_id = |arena: &str| -> BTreeMap<&str, &Value> {
        rows.get(arena)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|row| Some((row.get("id")?.as_str()?, row)))
            .collect()
    };
    let (bodies, faces, loops, coedges, surfaces) = (
        by_id("bodies"),
        by_id("faces"),
        by_id("loops"),
        by_id("coedges"),
        by_id("surfaces"),
    );
    let mut bodies = bodies.keys();
    let (Some(body), None) = (bodies.next().copied(), bodies.next()) else {
        return None;
    };
    if faces.len() > SAMPLED_EDGES {
        return None;
    }
    let text = |row: &Value, key: &str| row.get(key).and_then(Value::as_str).map(str::to_owned);
    // The faces each edge borders.
    let mut edge_faces: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (&face, row) in &faces {
        let loop_ids: Vec<&Value> = match row.get("loops") {
            Some(set) if set.get("kind").and_then(Value::as_str) == Some("classified") => {
                let mut ids = vec![set.get("outer")?];
                ids.extend(set.get("inner")?.as_array()?);
                ids
            }
            Some(set) => set.get("loops")?.as_array()?.iter().collect(),
            None => return None,
        };
        for id in loop_ids {
            let ring = loops.get(id.as_str()?)?;
            for coedge in ring.pointer("/boundary/coedges")?.as_array()? {
                let edge = text(coedges.get(coedge.as_str()?)?, "edge")?;
                edge_faces.entry(edge).or_default().push(face);
            }
        }
    }
    if edge_faces.len() > SAMPLED_EDGES {
        return None;
    }
    let mut sampled = Vec::new();
    let mut unsampled: BTreeSet<&str> = BTreeSet::new();
    let mut geometry_ir = CadIr::empty();
    geometry_ir.geometry = records;
    for (edge, beside) in &edge_faces {
        match crate::input_edges::sample(&geometry_ir, edge, body) {
            Some(mut sample) => {
                if let Some(fields) = sample.as_object_mut() {
                    fields.insert("faces".to_owned(), json!(beside));
                }
                sampled.push(sample);
            }
            None => unsampled.extend(beside.iter().copied()),
        }
    }
    let mut kept = Vec::new();
    let mut face_geometry = Vec::new();
    let mut owners = Vec::new();
    for (&face, row) in &faces {
        if unsampled.contains(face) {
            continue;
        }
        let Some(surface) = text(row, "surface")
            .and_then(|id| surfaces.get(id.as_str()).copied())
            .and_then(|surface| surface.pointer("/geometry/value"))
        else {
            continue;
        };
        let reversed = match row.get("sense").and_then(Value::as_str) {
            Some("forward") => false,
            Some("reversed") => true,
            _ => continue,
        };
        kept.push(face);
        face_geometry.push(json!({"face": face, "surface": surface, "reversed": reversed}));
        owners.push(json!({"face": face, "body": body}));
    }
    let edges: Vec<&str> = edge_faces.keys().map(String::as_str).collect();
    Some(json!({
        "id": format!("{feature}:design-input"), "input_of": feature, "bodies": [body],
        "faces": kept, "edges": edges, "edge_geometry": sampled, "entity_names": entity_names,
        "face_geometry": face_geometry, "face_owners": owners,
        "body_writers": [], "vertices": [],
    }))
}

#[cfg(test)]
mod tests;
