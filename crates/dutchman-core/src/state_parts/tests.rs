#![allow(clippy::indexing_slicing)]

use serde_json::{json, Value};

use super::{whole, Parts, ARENA};

/// The state before a step of a body of `faces` faces, where face `changed` has moved.
fn row(step: usize, faces: usize, changed: usize) -> Value {
    let height = |face: usize| if face == changed { step } else { 0 };
    json!({"id": format!("state:{step}"), "input_of": format!("step:{step}"), "bodies": ["body"],
        "faces": (0..faces).map(|face| format!("face:{face}")).collect::<Vec<_>>(),
        "face_geometry": (0..faces).map(|face| json!({"face": format!("face:{face}"),
            "surface": {"kind": "plane", "height": height(face)}})).collect::<Vec<_>>(),
        "face_owners": (0..faces).map(|face| json!({"face": format!("face:{face}"), "body": "body"}))
            .collect::<Vec<_>>(),
        "edge_geometry": [], "entity_names": []})
}

#[test]
fn stored_entries_grow_with_the_changes_and_rows_read_back_whole() {
    const FACES: usize = 50;
    const STEPS: usize = 40;
    let mut parts = Parts::default();
    let mut rows = Vec::new();
    for step in 1..=STEPS {
        let mut shared = row(step, FACES, 3);
        parts.share(&mut shared);
        assert_eq!(parts.whole(&shared).into_owned(), row(step, FACES, 3));
        rows.push(shared);
    }
    // Every face and its owner once, and one more surface for each later change.
    assert_eq!(parts.len(), 2 * FACES + STEPS - 1);
    let model = json!({ ARENA: parts.into_entries() });
    for (step, shared) in (1..).zip(&rows) {
        assert_eq!(*whole(&model, shared), row(step, FACES, 3));
    }
}

#[test]
fn a_nested_shell_result_is_shared_and_read_back() {
    let mut full = row(1, 3, 0);
    full["shell_result"] = row(2, 3, 1);
    let mut shared = full.clone();
    let mut parts = Parts::default();
    parts.share(&mut shared);
    assert_ne!(shared, full);
    assert_eq!(*parts.whole(&shared), full);
}
