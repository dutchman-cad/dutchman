//! Starts of an extrusion at a plane, or at a face picked in another step's shape.
//!
//! Only the plane of such a face is known where the extrusion is built, so the extrusion starts
//! on that plane. The source states the offset from it along the extrusion's direction.

use serde_json::{json, Value};

use super::fixed::plane_height;
use super::{datum_plane, ends_at_a_symmetric_vertex, faces, pinned_after, PINNED_PLANE};
use crate::design_history::json::{kind, payload, vector, xyz};
use crate::design_history::Plan;

/// What an extrusion starts on: a datum plane, or what [`faces`] reads.
pub(in crate::design_history) fn origin(
    selection: Option<&Value>,
    feature: &str,
    plan: &Plan,
) -> Result<Value, String> {
    let Some(datum) = selection.and_then(|selection| datum_plane(selection, plan)) else {
        return faces(selection, feature, plan);
    };
    let position = |id: &str| plan.positions.get(id);
    if !selection
        .and_then(|selection| selection.pointer("/picks/value/0/target/value/feature"))
        .and_then(Value::as_str)
        .and_then(position)
        .zip(position(feature))
        .is_some_and(|(before, current)| before < current)
    {
        return Err("the plane it starts at does not come before it".into());
    }
    datum
}

/// The plane an [`origin`] is, when its position is all that is known of it.
pub(in crate::design_history) fn plane_of(origin: &Value) -> Option<&Value> {
    match kind(origin) {
        Some(PINNED_PLANE) => origin.get("plane"),
        Some("datum_plane") => Some(payload(origin)),
        _ => None,
    }
}

/// `plane` moved by `offset` along the extrusion. `frame` is the origin and normal of the
/// profile plane, and `reversed` says whether the source states the direction against it.
pub(in crate::design_history) fn moved(
    plane: &Value,
    offset: f64,
    frame: Option<([f64; 3], [f64; 3])>,
    reversed: Option<bool>,
) -> Result<Value, String> {
    if offset == 0.0 {
        return Ok(plane.clone());
    }
    let (Some((_, normal)), Some(reversed)) = (frame, reversed) else {
        return Err(
            "its direction is not known, so the offset from the plane it starts at cannot be placed"
                .into(),
        );
    };
    let malformed = "the plane it starts at is malformed";
    let [x, y, z] = plane.get("origin").and_then(vector).ok_or(malformed)?;
    let size = normal.iter().map(|n| n * n).sum::<f64>().sqrt();
    let along = if reversed { -offset } else { offset } / size;
    let [a, b, c] = normal;
    let origin = [x + along * a, y + along * b, z + along * c];
    if !origin.iter().all(|value| value.is_finite()) {
        return Err("the offset from the plane it starts at is not usable".into());
    }
    let mut plane = plane.clone();
    plane
        .as_object_mut()
        .ok_or(malformed)?
        .insert("origin".into(), xyz(origin));
    Ok(plane)
}

/// The point of the start plane straight above or below the profile's `origin`, for a projected
/// `start` row. The lengths of `span` count from there.
pub(in crate::design_history) fn start_point(
    start: &Value,
    span: &Value,
    origin: [f64; 3],
    normal: [f64; 3],
) -> Result<[f64; 3], String> {
    if kind(start) == Some("profile_plane") {
        return Ok(origin);
    }
    if ends_at_a_symmetric_vertex(span) {
        return Err(
            "it runs to both sides of a start away from its sketch and ends at a vertex, which \
             is not supported yet"
                .into(),
        );
    }
    let height = match kind(start) {
        Some("offset_profile_plane") => start.get("offset").and_then(Value::as_f64),
        Some("from_plane") => start.get("plane").and_then(|plane| {
            let read = |key: &str| plane.get(key).and_then(vector);
            plane_height((read("origin")?, read("normal")?), origin, normal).ok()
        }),
        _ => None,
    }
    .ok_or(
        "it ends at a vertex, and how far its start lies from its sketch is not known, which is \
         not supported yet",
    )?;
    let size = normal.iter().map(|n| n * n).sum::<f64>().sqrt();
    let [x, y, z] = origin;
    let [a, b, c] = normal.map(|n| height * n / size);
    let point = [x + a, y + b, z + c];
    if !point.iter().all(|value| value.is_finite()) {
        return Err("the position of the plane it starts at is not usable".into());
    }
    Ok(point)
}

/// What to report about a start that keeps only the plane of what the source picked. A face
/// pinned to a later step has its own note.
pub(in crate::design_history) fn link_note(
    operation: &Value,
    feature: &str,
    plan: &Plan,
) -> Option<String> {
    let selection = operation
        .get("origin")
        .filter(|origin| kind(origin) == Some("faces"))
        .and_then(|origin| payload(origin).get("faces"))?;
    if datum_plane(selection, plan).is_some() {
        return Some(
            "it starts at a construction plane, which keeps its position; the link to the plane \
             isn't kept"
                .into(),
        );
    }
    let after = pinned_after(selection).filter(|after| plan.input_after(feature) != Some(*after))?;
    let pinned = plan
        .pinned_faces
        .get(&(feature.to_owned(), after.to_owned()))?;
    (!pinned.later).then(|| {
        "its start face is picked in the shape of an earlier step, so it starts on that face's \
         plane; the link to the face isn't kept"
            .into()
    })
}

/// The dimension with the opposite sign, still bound to its parameter.
pub(super) fn opposite(dimension: &Value, value: f64) -> Value {
    match kind(dimension) {
        Some("parameter") => json!({"kind": "negated", "value": payload(dimension)}),
        Some("negated") => json!({"kind": "parameter", "value": payload(dimension)}),
        _ => json!({"kind": "literal", "value": value}),
    }
}

#[cfg(test)]
mod tests;
