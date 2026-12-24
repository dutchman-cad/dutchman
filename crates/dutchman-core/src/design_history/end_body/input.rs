//! The surface body an extrusion ends at, as it stood right before the extrusion.
//!
//! The finished model holds the body as the design leaves it, and a later step may have moved it.

use std::collections::BTreeSet;

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::super::json::{kind, payload, text};
use super::super::ops::stated;
use super::super::states::{add_entities, StateIndex};
use super::super::{suppressed, Plan};
use super::{sheet_faces, EndFace};

const ELSEWHERE: &str = "it ends at a surface body of another component that is not proven to stand at the same place, which is not supported yet";
const PART_OF_BODY: &str = "it ends at only a part of a surface body, which is not supported yet";

/// The faces of the sheet body `body` that `feature` ends at, with `limit` as the end that picks
/// it. They come from the stored state right before the feature, or from the finished model when
/// no later step may have moved or changed the body. `None` when the finished model does not
/// hold the body.
pub(super) fn faces(
    ir: &CadIr,
    plan: &Plan<'_>,
    states: &StateIndex<'_>,
    feature: &str,
    limit: &Value,
    body: &str,
) -> Option<Result<Vec<EndFace>, String>> {
    let finished = match sheet_faces(&ir.geometry, body)? {
        Ok(faces) => faces,
        Err(reason) => return Some(Err(reason.to_owned())),
    };
    // What an Onshape file converts to stays as it is.
    if feature.starts_with("onshape:") {
        return Some(Ok(finished));
    }
    let pick = payload(limit).pointer("/target/picks/value/0");
    let states_any = |key: &str| pick.and_then(|pick| pick.get(key)).is_some_and(stated);
    if states_any("domain") {
        return Some(Err(PART_OF_BODY.to_owned()));
    }
    if !same_place(ir, plan.component(feature), body, states_any("context")) {
        return Some(Err(ELSEWHERE.to_owned()));
    }
    if let Some(held) = states
        .input_state(feature)
        .and_then(|state| sheet_faces(state.records(), body))
    {
        return Some(held.map_err(str::to_owned));
    }
    // The body right after the feature being the finished one leaves nothing to a later step.
    if !states.stands_as_final(feature, &[body]) {
        if let Some(step) = later_change(&ir.geometry, plan, feature, body) {
            return Some(Err(format!(
                "it ends at a surface body that the later step \"{step}\" may move or change, and the file stores no complete, current body state right before this extrusion, so where it ends is not supported yet"
            )));
        }
    }
    Some(Ok(finished))
}

/// Whether the coordinates of `body` are those of the component `own`: its own body, or one of
/// a component that no occurrence places elsewhere. `in_context` says that the source picks the
/// body through another component.
fn same_place(ir: &CadIr, own: Option<&str>, body: &str, in_context: bool) -> bool {
    let holders: Vec<&str> = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.bodies.iter().any(|held| held.as_str() == body))
        .map(|definition| definition.id.as_str())
        .collect();
    if !in_context && (holders.is_empty() || own.is_some_and(|own| holders.contains(&own))) {
        return true;
    }
    let ([holder], Some(own)) = (holders.as_slice(), own) else {
        return false;
    };
    let place = placed_by(ir, holder);
    place.is_some() && place == placed_by(ir, own)
}

/// The occurrences that move `definition` within the whole design, the innermost first. `None`
/// when several occurrences place it, or one of the definitions around it.
fn placed_by<'a>(ir: &'a CadIr, definition: &'a str) -> Option<Vec<&'a str>> {
    let mut moved = Vec::new();
    let mut seen = BTreeSet::new();
    let mut at = definition;
    while seen.insert(at) {
        let mut uses = ir
            .model
            .occurrences
            .iter()
            .filter(|occurrence| occurrence.prototype.as_str() == at);
        let Some(occurrence) = uses.next() else {
            return Some(moved);
        };
        if uses.next().is_some() {
            return None;
        }
        if occurrence.transform != Some(Transform::identity()) {
            moved.push(occurrence.id.as_str());
        }
        let owner = ir
            .model
            .product_definitions
            .iter()
            .find(|owner| owner.occurrences.contains(&occurrence.id));
        let Some(owner) = owner else {
            return Some(moved);
        };
        at = owner.id.as_str();
    }
    None
}

/// The name of the first step after `feature` that may move or change `body`.
fn later_change<'p>(
    finished: &Topology,
    plan: &'p Plan<'_>,
    feature: &str,
    body: &str,
) -> Option<&'p str> {
    let position = plan.positions.get(feature)?;
    let mut own = BTreeSet::from([body.to_owned()]);
    add_entities(finished, body, &mut own);
    let others: BTreeSet<&str> = finished
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .chain(finished.faces.iter().map(|face| face.id.as_str()))
        .chain(finished.edges.iter().map(|edge| edge.id.as_str()))
        .filter(|id| !own.contains(*id))
        .collect();
    let mut later: Vec<(&usize, &str)> = plan
        .positions
        .iter()
        .filter(|(id, at)| *at > position && !plan.order.rolled_back.contains(*id))
        .map(|(id, at)| (at, id.as_str()))
        .collect();
    later.sort_unstable();
    later.into_iter().find_map(|(_, id)| {
        let Some(row) = plan.features.get(id).copied() else {
            return Some(id);
        };
        may_change(row, &others).then(|| text(row, "name").unwrap_or(id))
    })
}

/// Whether the step `row` may move or change a body that was there before it, when `others` are
/// the bodies, faces and edges of the other bodies.
fn may_change(row: &Value, others: &BTreeSet<&str>) -> bool {
    if matches!(suppressed(row), Ok(Some(true))) {
        return false;
    }
    let Some(operation) = row.pointer("/definition/operation") else {
        return true;
    };
    let value = payload(operation);
    let reaches = |pointer: &str| {
        value
            .pointer(pointer)
            .is_none_or(|selection| !picks_only(selection, others))
    };
    match kind(operation) {
        Some("sketch" | "spatial_sketch" | "spreadsheet" | "datum" | "extract" | "stored") => false,
        Some("native") => {
            text(value, "kind").and_then(|name| name.rsplit(':').next()) != Some("tree_node")
        }
        Some("offset") => value.get("result").and_then(kind) != Some("copy"),
        Some("transform_bodies") => {
            value.get("mode").and_then(kind) != Some("copy") && reaches("/bodies")
        }
        Some("delete_bodies") => reaches("/bodies"),
        Some("move_faces" | "delete_faces" | "replace_faces") => reaches("/faces"),
        Some("split") => reaches("/mode/targets"),
        Some("hole") => reaches("/targets"),
        Some("combine") => reaches("/target") || reaches("/tools"),
        Some("fillet" | "chamfer") => {
            value
                .get("sets")
                .and_then(Value::as_array)
                .is_none_or(|sets| {
                    sets.iter().any(|set| {
                        set.get("edges")
                            .is_none_or(|edges| !picks_only(edges, others))
                    })
                })
        }
        // A step that makes a body of its own, or joins, cuts or intersects its targets.
        _ => {
            value.pointer("/output/boolean").and_then(kind) != Some("new_body")
                && reaches("/output/boolean/targets")
        }
    }
}

/// Whether every pick of `selection` is resolved, to nothing but `others`.
fn picks_only(selection: &Value, others: &BTreeSet<&str>) -> bool {
    if selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named") {
        return false;
    }
    selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .is_some_and(|picks| {
            !picks.is_empty()
                && picks.iter().all(|pick| {
                    pick.get("resolved")
                        .and_then(Value::as_array)
                        .is_some_and(|entities| {
                            !entities.is_empty()
                                && entities.iter().all(|entity| {
                                    payload(entity)
                                        .as_str()
                                        .is_some_and(|id| others.contains(id))
                                })
                        })
                })
        })
}
