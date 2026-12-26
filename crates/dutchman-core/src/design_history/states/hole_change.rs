//! What the stored states right before and after a hole prove about the body it changes.
//!
//! A state that leaves bodies out cannot name the hole's body by a change alone: a body it
//! doesn't hold could have changed too. The faces that are new on the one changed body, and the
//! final faces of the bodies left out, let the hole's own projection decide.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::topology::{Body, BodyKind};
use cadmpeg_ir::transform::Transform;
use serde_json::Value;

use super::{body_records, faces, input_evaluation, StateIndex};

/// The one stored body that changed across a hole whose states leave other bodies out.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::design_history) struct HoleChange {
    pub body: String,
    /// The surfaces of its new faces; null for a surface that is not solved.
    pub new_faces: Vec<Value>,
    /// The surfaces of the final faces of the bodies that the states leave out.
    pub omitted_faces: Vec<Value>,
}

/// Why the states name no changed body.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::design_history) enum NoChange {
    /// The states can't be compared; another proof can still settle the body.
    Unknown(String),
    /// The states speak against one body that is certain.
    Refused(String),
}

/// The bodies of saved free edges. They hold no face, so no hole can drill them.
pub(super) fn wires(records: &Topology) -> BTreeSet<String> {
    records
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Wire)
        .map(|body| body.id.as_str())
        .filter(|id| faces(records, id).is_empty())
        .map(str::to_owned)
        .collect()
}

/// The edges that the source saves on their own: those a wire body without any face holds, and no
/// other body. An edge can still border a face, when the records say so.
pub(super) fn saved_edges(records: &Topology) -> BTreeSet<&str> {
    let wires: BTreeSet<&str> = records
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Wire)
        .map(|body| body.id.as_str())
        .collect();
    if wires.is_empty() {
        return BTreeSet::new();
    }
    let owners: BTreeMap<&str, &str> = records
        .regions
        .iter()
        .map(|region| (region.id.as_str(), region.body.as_str()))
        .collect();
    let with_faces: BTreeSet<&str> = records
        .faces
        .iter()
        .map(|face| face.shell.as_str())
        .collect();
    let owner = |region: &str| owners.get(region).copied();
    let faced: BTreeSet<&str> = records
        .shells
        .iter()
        // A shell can also say that a part of it is not stated, which may be a face.
        .filter(|shell| shell.unstated.is_some() || with_faces.contains(shell.id.as_str()))
        .filter_map(|shell| owner(shell.region.as_str()))
        .collect();
    let (mut saved, mut others) = (BTreeSet::new(), BTreeSet::new());
    for shell in &records.shells {
        let alone = owner(shell.region.as_str())
            .is_some_and(|body| wires.contains(body) && !faced.contains(body));
        let edges = shell.wire_edges().map(|edge| edge.as_str());
        if alone {
            saved.extend(edges);
        } else {
            others.extend(edges);
        }
    }
    saved.retain(|edge| !others.contains(edge));
    saved
}

/// Whether the surfaces of `body` are stated where the model has them.
fn unmoved(body: &Body) -> bool {
    body.transform
        .is_none_or(|placed| placed == Transform::identity())
}

fn surfaces(topology: &Topology, ids: &BTreeSet<String>) -> Vec<Value> {
    let carriers: BTreeMap<&str, &SurfaceGeometry> = topology
        .surfaces
        .iter()
        .map(|surface| (surface.id.as_str(), &surface.geometry))
        .collect();
    topology
        .faces
        .iter()
        .filter(|face| ids.contains(face.id.as_str()))
        .map(|face| match carriers.get(face.surface.as_str()) {
            Some(SurfaceGeometry::Solved(solved)) => {
                serde_json::to_value(solved).unwrap_or(Value::Null)
            }
            _ => Value::Null,
        })
        .collect()
}

impl StateIndex<'_> {
    /// The bodies of saved free edges in the state that `feature` reads as its input.
    pub(in crate::design_history) fn input_wires(&self, feature: &str) -> BTreeSet<String> {
        input_evaluation(self, feature, None)
            .and_then(|evaluation| self.resolve(evaluation))
            .map(|state| wires(state.state.records()))
            .unwrap_or_default()
    }

    /// The one stored body that changed across `feature`, where a state beside it leaves
    /// bodies out.
    pub(in crate::design_history) fn hole_change(
        &self,
        feature: &str,
    ) -> Result<HoleChange, NoChange> {
        let refused = |reason: &str| NoChange::Refused(reason.to_owned());
        let place =
            self.outputs.places.get(feature).ok_or_else(|| {
                NoChange::Unknown("its place in the timeline is not known".into())
            })?;
        let input = self
            .sole_current_state(place.scope, &place.before, "input")
            .map_err(NoChange::Unknown)?;
        let output = self
            .sole_current_state(place.scope, &place.after, "output")
            .map_err(NoChange::Unknown)?;
        let (before, after) = (input.state.records(), output.state.records());
        type Bodies = BTreeMap<String, BTreeMap<String, Value>>;
        let compared = |records: &Topology| -> Result<Bodies, NoChange> {
            let wires = wires(records);
            let mut bodies = body_records(records).ok_or_else(|| {
                NoChange::Unknown("its input and output states can't be compared".into())
            })?;
            bodies.retain(|id, _| !wires.contains(id));
            Ok(bodies)
        };
        let (old, new) = (compared(before)?, compared(after)?);
        if !old.keys().eq(new.keys()) {
            return Err(refused("a body appeared or vanished across the hole"));
        }
        let mut changed = old
            .iter()
            .filter(|(id, records)| new.get(*id) != Some(*records))
            .map(|(id, _)| id);
        let body = changed.next().ok_or_else(|| {
            refused("no stored body changed across the hole, and its states leave other bodies out")
        })?;
        if changed.next().is_some() {
            return Err(refused(
                "several bodies changed across the hole; multiple hole targets are not supported yet",
            ));
        }
        let placed_as_stated = |records: &Topology| {
            records
                .bodies
                .iter()
                .filter(|held| held.id.as_str() == body)
                .all(unmoved)
        };
        if !placed_as_stated(before) || !placed_as_stated(after) {
            return Err(refused(
                "the one stored body that changed is moved from where its faces are stated",
            ));
        }
        let earlier = faces(before, body);
        let made = faces(after, body)
            .into_iter()
            .filter(|face| !earlier.contains(face))
            .collect();
        let mut left_out = BTreeSet::new();
        for records in [before, after] {
            left_out.extend(
                self.omitted
                    .left_out(place.scope.definition.as_str(), records)
                    .ok_or_else(|| {
                        refused("its states leave out bodies that the file doesn't name, and the hole could change one of them too")
                    })?,
            );
        }
        let last = &self.ir.geometry;
        let mut omitted_faces = Vec::new();
        for id in left_out {
            if !last
                .bodies
                .iter()
                .any(|held| held.id.as_str() == id && unmoved(held))
            {
                return Err(refused("its states leave out a body whose final faces can't be compared with the hole, and the hole could change that body too"));
            }
            omitted_faces.extend(surfaces(last, &faces(last, id)));
        }
        Ok(HoleChange {
            body: body.clone(),
            new_faces: surfaces(after, &made),
            omitted_faces,
        })
    }
}
