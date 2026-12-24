#![allow(clippy::indexing_slicing)]

use serde_json::{json, Value};

use super::{pack_poles, same_surface, whole, Parts, ARENA};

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

/// A flat spline surface whose last pole lies at `height`.
fn spline(height: f64) -> Value {
    let pole = |x: f64, y: f64, z: f64| json!({"point": {"x": x, "y": y, "z": z}, "weight": 1.0});
    json!({"kind": "nurbs", "u_degree": 1, "v_degree": 1,
        "u_knots": [0.0, 0.0, 1.0, 1.0], "v_knots": [0.0, 0.0, 1.0, 1.0],
        "poles": {"kind": "rational", "rows": [
            [pole(0.0, 0.0, 0.0), pole(0.0, 0.1, 0.0)],
            [pole(1.0, 0.0, 0.0), pole(1.0, 0.1, height)]]}})
}

#[test]
fn packed_poles_keep_every_number() {
    let full = spline(1.0 / 3.0);
    let mut packed = full.clone();
    pack_poles(&mut packed);
    let text = packed["poles"].as_str().unwrap();
    assert_eq!(serde_json::from_str::<Value>(text).unwrap(), full["poles"]);
    let mut others = packed.clone();
    others["poles"] = full["poles"].clone();
    assert_eq!(others, full);
    // Packing again changes nothing.
    let once = packed.clone();
    pack_poles(&mut packed);
    assert_eq!(packed, once);
}

#[test]
fn a_packed_surface_equals_the_same_surface_and_no_other() {
    let pack = |surface: &Value| {
        let mut packed = surface.clone();
        pack_poles(&mut packed);
        packed
    };
    let nested = |surface: Value| json!({"kind": "offset", "cache": surface, "sides": [1, 2]});
    let near = f64::from_bits(1.0_f64.to_bits() + 1);
    for (held, stated) in [
        (spline(1.0), spline(1.0)),
        (spline(0.0), spline(-0.0)),
        (nested(spline(1.0)), nested(spline(1.0))),
    ] {
        assert_eq!(held, stated);
        assert!(same_surface(&pack(&held), &stated));
        assert!(same_surface(&stated, &pack(&held)));
        assert!(same_surface(&pack(&held), &pack(&stated)));
    }
    let mut knots = spline(1.0);
    knots["u_knots"][3] = json!(2.0);
    for other in [
        spline(near),
        knots,
        nested(spline(1.0)),
        json!({"kind": "nurbs"}),
    ] {
        assert!(!same_surface(&pack(&spline(1.0)), &other));
        assert!(!same_surface(&other, &pack(&spline(1.0))));
        assert!(!same_surface(&pack(&spline(1.0)), &pack(&other)));
    }
    // A plane has no poles and stays as it is.
    let plane = json!({"kind": "plane", "origin": {"x": 0.0, "y": 0.0, "z": 0.0}});
    assert_eq!(pack(&plane), plane);
}

#[test]
fn faces_that_could_not_be_sampled_are_held_once_for_all_rows() {
    let full = |step: usize| {
        let mut full = row(step, 2, 0);
        full["unsampled_faces"] = json!([{"face": "blend", "surface": spline(1.0)}]);
        full
    };
    let mut parts = Parts::default();
    let mut rows: Vec<Value> = (1..=5).map(full).collect();
    for shared in &mut rows {
        parts.share(shared);
    }
    // One surface for each of the five heights of the moved face, the other face, the two
    // owners and the blend.
    assert_eq!(parts.len(), 5 + 1 + 2 + 1);
    let model = json!({ ARENA: parts.into_entries() });
    for (step, shared) in (1..).zip(&rows) {
        assert_eq!(*whole(&model, shared), full(step));
    }
}
