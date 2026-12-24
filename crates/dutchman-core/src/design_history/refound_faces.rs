//! Picked faces whose identity the input state does not hold, found again by their surface.
//!
//! A step that splits or merges a face gives it another identity, and a later pick can still
//! state the one from before. The pick also states the surface of its face. When exactly as many
//! input faces lie on that surface as picks of the step state it, those are the picked faces.
//! More faces than picks leave the choice open, so the step is refused and the reason names two
//! of them.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::native_picks;
use super::Plan;

const MAX_PICKS: usize = 256;

/// `selection` with every such pick resolved to its input face. `None` when there is none to
/// settle, which leaves the selection to its reader.
pub(super) fn settle(
    selection: Option<&Value>,
    feature: &str,
    plan: &Plan,
) -> Result<Option<Value>, String> {
    let Some(selection) = selection else {
        return Ok(None);
    };
    if selection.get("at") != Some(&json!({"kind": "input"}))
        || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
    {
        return Ok(None);
    }
    let Some(picks) = selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .filter(|picks| picks.len() <= MAX_PICKS)
    else {
        return Ok(None);
    };
    let mut states = plan
        .input_topologies
        .iter()
        .filter(|state| super::implicit_input_of(state, feature));
    let (Some(state), None) = (states.next(), states.next()) else {
        return Ok(None);
    };
    let state = plan.whole(state);
    let Some(found) = find(picks, &state)? else {
        return Ok(None);
    };
    let mut settled = selection.clone();
    let rows = settled
        .pointer_mut("/picks/value")
        .and_then(Value::as_array_mut);
    for (row, face) in rows.into_iter().flatten().zip(found) {
        if let (Some(face), Some(fields)) = (face, row.as_object_mut()) {
            fields.insert(
                "resolved".to_owned(),
                json!([{"kind": "face", "value": face}]),
            );
        }
    }
    Ok(Some(settled))
}

/// The input face of each pick that has to be found again, by the place of the pick.
fn find(picks: &[Value], state: &Value) -> Result<Option<Vec<Option<String>>>, String> {
    // The faces the other picks take, which are no choice for these.
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let mut lost: Vec<(usize, Vec<&str>)> = Vec::new();
    for (at, pick) in picks.iter().enumerate() {
        match native_picks::resolve_members(pick, state, Some("face"), true) {
            Some(faces) => taken.extend(
                faces
                    .iter()
                    .filter_map(|face| face.get("value")?.as_str().map(str::to_owned)),
            ),
            None => {
                // A pick that says less than its surface is its reader's to refuse.
                let Some(faces) = native_picks::faces_on(pick, state) else {
                    return Ok(None);
                };
                lost.push((at, faces));
            }
        }
    }
    if lost.is_empty() {
        return Ok(None);
    }
    let mut found: Vec<Option<String>> = vec![None; picks.len()];
    for (at, faces) in &lost {
        let free: Vec<&str> = faces
            .iter()
            .copied()
            .filter(|face| !taken.contains(*face))
            .collect();
        let alike: Vec<usize> = lost
            .iter()
            .filter(|(_, other)| other == faces)
            .map(|(at, _)| *at)
            .collect();
        // One record of the source stated twice is one face, and then the count says nothing.
        let repeated = alike.iter().enumerate().any(|(n, first)| {
            alike
                .iter()
                .skip(n.saturating_add(1))
                .any(|second| picks.get(*first) == picks.get(*second))
        });
        if free.len() == alike.len() && !repeated {
            // The faces of one step go together, so which pick is which face is all one.
            let place = alike.iter().position(|other| other == at);
            let face = place.and_then(|place| free.get(place));
            if let (Some(face), Some(slot)) = (face, found.get_mut(*at)) {
                *slot = Some((*face).to_owned());
                continue;
            }
        }
        return match free.as_slice() {
            [first, second, ..] => Err(format!(
                "one of its face picks states only a surface, and more than one face of the body \
                 before this step lies on it, such as {} and {}; which one it takes is not known",
                short(first),
                short(second)
            )),
            _ => Ok(None),
        };
    }
    Ok(Some(found))
}

/// The end of a face identity: the part that tells it from the others of its body.
fn short(face: &str) -> &str {
    face.rsplit('/').next().unwrap_or(face)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    fn plane(x: f64, z: f64, up: f64) -> Value {
        json!({"kind": "plane", "origin": {"x": x, "y": 0.0, "z": z},
            "normal": {"x": 0.0, "y": 0.0, "z": up}})
    }

    /// A floor, and a top at 7 mm in two pieces.
    fn state() -> Value {
        json!({"id": "input", "input_of": "delete", "faces": ["b/floor", "b/left", "b/right"],
            "face_geometry": [
                {"face": "b/floor", "surface": plane(0.0, 0.0, 1.0), "reversed": true},
                {"face": "b/left", "surface": plane(0.0, 7.0, 1.0), "reversed": false},
                {"face": "b/right", "surface": plane(0.0, 7.0, 1.0), "reversed": false}]})
    }

    /// A pick by the identity of another state, with the surface of its face.
    fn stale(record: u32, surface: Value) -> Value {
        json!({"target": {"kind": "native", "value": {}},
            "native": {"codec": "synthetic", "value": {"kind": "integers", "value": [record]}},
            "resolved": [{"kind": "face", "value": "b/earlier"}],
            "witness": {"curves": [], "surface": surface}})
    }

    /// A pick the state holds.
    fn native(face: &str) -> Value {
        json!({"target": {"kind": "native", "value": {}},
            "native": {"codec": "synthetic", "value": {"kind": "integers", "value": [99]}},
            "resolved": [{"kind": "face", "value": face}]})
    }

    fn some(faces: &[Option<&str>]) -> Option<Vec<Option<String>>> {
        Some(faces.iter().map(|face| face.map(str::to_owned)).collect())
    }

    #[test]
    fn the_one_face_on_the_stated_plane_is_the_picked_one() {
        // The source may state another point of the plane, and its other side.
        let pick = stale(1, plane(40.0, 0.0, -1.0));
        assert_eq!(find(&[pick], &state()).unwrap(), some(&[Some("b/floor")]));
    }

    #[test]
    fn a_plane_with_two_faces_names_both() {
        let reason = find(&[stale(1, plane(3.0, 7.0, 1.0))], &state()).unwrap_err();
        assert!(reason.contains("left and right"), "{reason}");
    }

    #[test]
    fn as_many_picks_as_faces_take_them_all() {
        let pick = |record| stale(record, plane(3.0, 7.0, 1.0));
        assert_eq!(
            find(&[pick(1), pick(2)], &state()).unwrap(),
            some(&[Some("b/left"), Some("b/right")])
        );
        // The same record twice is one face.
        assert!(find(&[pick(1), pick(1)], &state()).is_err());
    }

    #[test]
    fn a_face_another_pick_takes_is_no_choice() {
        let lost = stale(1, plane(3.0, 7.0, 1.0));
        assert_eq!(
            find(&[native("b/left"), lost], &state()).unwrap(),
            some(&[None, Some("b/right")])
        );
    }

    #[test]
    fn nothing_is_settled_where_the_state_says_too_little() {
        let lost = stale(1, plane(3.0, 0.0, 1.0));
        // Every pick already names its face.
        assert_eq!(find(&[native("b/left")], &state()).unwrap(), None);
        // No face lies there.
        let away = stale(1, plane(0.0, 3.0, 1.0));
        assert_eq!(find(&[away], &state()).unwrap(), None);
        // A face that could not be read lies there too.
        let mut unread = state();
        unread["unsampled_faces"] = json!([{"face": "b/open", "surface": plane(9.0, 0.0, 1.0)}]);
        assert_eq!(find(&[lost.clone()], &unread).unwrap(), None);
        // The pick states no surface.
        let mut bare = lost;
        bare["witness"] = Value::Null;
        assert_eq!(find(&[bare], &state()).unwrap(), None);
    }
}
