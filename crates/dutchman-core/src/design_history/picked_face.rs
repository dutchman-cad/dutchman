//! The picked face among several input faces on one surface.
//!
//! A pick can state only a surface and the point where it was made. When several faces of the
//! input lie on that surface, the picked one is the face whose stored boundary holds the point.
use serde_json::{json, Value};

use super::json::{kind, vector};
use super::stored_solid::{norm, sub, Face};

/// Points this close, in millimeters, are not told apart.
const NEAR: f64 = 1e-5;
const MAX_PICKS: usize = 256;
const MAX_FACES: usize = 10_000;

/// `selection` with each pick that states a surface and a point resolved to the one face of
/// `state` that holds the point. `None` when there is no such pick, or one is not settled.
pub(super) fn settle(selection: &Value, state: &Value) -> Option<Value> {
    let mut settled = selection.clone();
    let picks = settled
        .pointer_mut("/picks/value")?
        .as_array_mut()
        .filter(|picks| picks.len() <= MAX_PICKS)?;
    let mut any = false;
    for pick in picks {
        let Some((surface, point)) = pointed(pick) else {
            continue;
        };
        let face = holder(state, &surface, point)?;
        pick.as_object_mut()?.insert(
            "resolved".to_owned(),
            json!([{"kind": "face", "value": face}]),
        );
        any = true;
    }
    any.then_some(settled)
}

/// The surface and the point of a native pick that names no face itself.
fn pointed(pick: &Value) -> Option<(Value, [f64; 3])> {
    let empty = |value: &Value| value.is_null() || value.as_array().is_some_and(Vec::is_empty);
    if pick.get("target").and_then(kind) != Some("native")
        || !pick.as_object()?.iter().all(|(key, value)| {
            matches!(key.as_str(), "target" | "native" | "witness") || empty(value)
        })
    {
        return None;
    }
    let witness = pick.get("witness")?;
    if !witness
        .as_object()?
        .iter()
        .all(|(key, value)| matches!(key.as_str(), "surface" | "point") || empty(value))
    {
        return None;
    }
    let surface = witness.get("surface").filter(|value| value.is_object())?;
    let point = vector(witness.get("point")?)?;
    // The origin of the surface only places it: it is no picked point.
    let origin = vector(surface.get("origin")?)?;
    (norm(sub(point, origin)) > NEAR).then(|| (surface.clone(), point))
}

/// The one face on `surface` that holds `point`. Every other face that may lie on the surface
/// must be proven not to hold it.
fn holder<'a>(state: &'a Value, surface: &Value, point: [f64; 3]) -> Option<&'a str> {
    if super::native_picks::unsampled_face_on(state, surface)
        || !crate::state_parts::holds_every_face(state)
    {
        return None;
    }
    let witness = json!({ "surface": surface });
    let mut found = None;
    for row in state
        .get("face_geometry")?
        .as_array()
        .filter(|rows| rows.len() <= MAX_FACES)?
    {
        let other = row.get("surface")?;
        if kind(other) != kind(surface) {
            continue;
        }
        let agrees = super::native_picks::face_agrees(&witness, other);
        if agrees == Some(false) {
            continue;
        }
        let id = row.get("face")?.as_str()?;
        if Face::sampled(state, id)?.touches(point, NEAR)? {
            if found.is_some() || agrees != Some(true) {
                return None;
            }
            found = Some(id);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    fn xyz([x, y, z]: [f64; 3]) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    fn plane() -> Value {
        json!({"kind": "plane", "origin": xyz([0.0; 3]), "normal": xyz([0.0, 0.0, 1.0]),
            "u_axis": xyz([1.0, 0.0, 0.0])})
    }

    /// The sides of the square from `(low, 0)` with sides of 10.
    fn square(face: &str, low: f64) -> Vec<Value> {
        let corners = [
            [low, 0.0, 0.0],
            [low + 10.0, 0.0, 0.0],
            [low + 10.0, 10.0, 0.0],
            [low, 10.0, 0.0],
        ];
        (0..4)
            .map(|k| {
                json!({"edge": format!("{face}{k}"), "curve_kind": "line", "faces": [face],
                    "start": xyz(corners[k]), "end": xyz(corners[(k + 1) % 4])})
            })
            .collect()
    }

    /// Two squares in one plane, side by side with a gap, the first with a round hole.
    fn state() -> Value {
        let mut edges = square("a", 0.0);
        edges.extend(square("b", 20.0));
        let rim = xyz([7.0, 5.0, 0.0]);
        edges.push(
            json!({"edge": "hole", "curve_kind": "circle", "faces": ["a"],
            "start": rim, "end": rim, "carrier": {"range": [0.0, std::f64::consts::TAU],
                "curve": {"kind": "circle", "center": xyz([5.0, 5.0, 0.0]),
                    "axis": xyz([0.0, 0.0, 1.0]), "ref_direction": xyz([1.0, 0.0, 0.0]),
                    "radius": 2.0}}}),
        );
        json!({"id": "input", "input_of": "consumer", "faces": ["a", "b"],
            "edge_geometry": edges, "face_geometry": [
                {"face": "a", "surface": plane(), "reversed": false},
                {"face": "b", "surface": plane(), "reversed": false}]})
    }

    fn selection(witness: Value) -> Value {
        json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [
            {"target": {"kind": "native", "value": {}}, "witness": witness}]}})
    }

    fn picked(state: &Value, point: [f64; 3]) -> Option<String> {
        let selection = selection(json!({"curves": [], "surface": plane(), "point": xyz(point)}));
        let settled = settle(&selection, state)?;
        let row =
            super::super::extent::input_faces(&settled, "consumer", std::slice::from_ref(state))
                .unwrap();
        Some(row["value"]["faces"][0].as_str()?.to_owned())
    }

    #[test]
    fn the_point_of_a_pick_tells_which_face_on_the_surface_it_is() {
        let state = state();
        assert_eq!(picked(&state, [1.0, 2.0, 0.0]).as_deref(), Some("a"));
        assert_eq!(picked(&state, [23.0, 4.0, 0.0]).as_deref(), Some("b"));
    }

    #[test]
    fn a_point_in_no_face_or_in_two_settles_nothing() {
        let mut state = state();
        // The gap between the faces, the hole, and a place off the plane.
        for point in [[15.0, 5.0, 0.0], [5.0, 5.5, 0.0], [1.0, 2.0, 3.0]] {
            assert_eq!(picked(&state, point), None, "{point:?}");
        }
        // The faces of two bodies that touch there both hold the point.
        state["face_geometry"][1]["face"] = json!("c");
        state["faces"] = json!(["a", "c"]);
        let edges = state["edge_geometry"].as_array_mut().unwrap();
        edges.extend(square("c", 0.0));
        assert_eq!(picked(&state, [1.0, 2.0, 0.0]), None);
    }

    #[test]
    fn a_pick_without_a_point_of_its_own_or_with_an_unread_face_settles_nothing() {
        let mut state = state();
        assert!(settle(&selection(json!({"surface": plane()})), &state).is_none());
        // The origin of the plane lies on the corner of the first face only.
        assert_eq!(picked(&state, [0.0; 3]), None);
        // An outline that is not read could hold the point as well.
        let edges = state["edge_geometry"].as_array_mut().unwrap();
        edges.last_mut().unwrap()["faces"] = json!(["b"]);
        edges.last_mut().unwrap()["carrier"] = Value::Null;
        assert_eq!(picked(&state, [1.0, 2.0, 0.0]), None);
    }
}
