#![allow(clippy::indexing_slicing)]

use serde_json::{json, Value};

use super::{texts, whole, Parts, ARENA};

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
    let model = json!({ ARENA: parts.into_entries() });
    let mut found = Vec::new();
    texts(&model, &shared, &["bodies"], &mut found);
    full["bodies"] = json!([]);
    let mut expected = Vec::new();
    crate::assembly::strings(&full, &mut expected);
    assert_eq!(found, expected);
    assert!(found.contains(&"plane"));
}

#[test]
fn entries_are_numbered_as_the_rows_name_them() {
    let full: Vec<Value> = (1..=4)
        .map(|step| {
            let mut full = row(step, 5, step);
            full["shell_result"] = row(step + 10, 5, 0);
            full
        })
        .collect();
    let shared = |order: &[usize]| {
        let mut parts = Parts::default();
        let mut rows = vec![Value::Null; full.len()];
        for at in order {
            rows[*at].clone_from(&full[*at]);
            parts.share(&mut rows[*at]);
        }
        (parts, rows)
    };
    let (expected, rows_in_turn) = shared(&[0, 1, 2, 3]);
    let (mut parts, mut rows) = shared(&[2, 0, 3, 1]);
    assert_ne!(rows, rows_in_turn);
    parts.follow(rows.iter_mut());
    assert_eq!(rows, rows_in_turn);
    // An entry shared later is found under its new number.
    let mut again = full[3].clone();
    parts.share(&mut again);
    assert_eq!(again, rows[3]);
    assert_eq!(parts.into_entries(), expected.into_entries());
}
