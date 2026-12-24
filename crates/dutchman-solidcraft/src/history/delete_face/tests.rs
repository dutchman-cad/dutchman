#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;

fn xyz([x, y, z]: V3) -> Value {
    json!({"x": x, "y": y, "z": z})
}

/// The input state of a step on two blocks: flat square faces of 10 mm at these x and z, each
/// with its body.
fn model(faces: &[(&str, f64, f64, &str)]) -> Value {
    let mut edges = Vec::new();
    for (face, x, z, _) in faces {
        let corners = [
            [*x, 0.0, *z],
            [x + 10.0, 0.0, *z],
            [x + 10.0, 10.0, *z],
            [*x, 10.0, *z],
        ];
        for k in 0..4 {
            let (a, b): (V3, V3) = (corners[k], corners[(k + 1) % 4]);
            let mid: V3 = std::array::from_fn(|i| (a[i] + b[i]) / 2.0);
            let along: V3 = std::array::from_fn(|i| (b[i] - a[i]) / 10.0);
            edges.push(json!({"edge": format!("{face}:{k}"), "faces": [face],
                "start": xyz(a), "end": xyz(b), "interior": xyz(mid), "tangent": xyz(along)}));
        }
    }
    let ids: Vec<&str> = faces.iter().map(|face| face.0).collect();
    let owners: Vec<Value> = faces
        .iter()
        .map(|(face, _, _, body)| json!({"face": face, "body": body}))
        .collect();
    json!({"feature_input_topologies": [{"id": "input", "input_of": "delete", "faces": ids,
        "bodies": ["body#1", "body#2"], "edge_geometry": edges, "face_owners": owners}]})
}

/// The features the step writes, in their order, and the place each queued check has among the
/// ones before the last.
fn mapped(
    model: &Value,
    faces: &[&str],
    heal: bool,
    target: &str,
) -> (Vec<Value>, Vec<Option<usize>>) {
    let mut ctx = Context::testing(model);
    ctx.target_version = target.parse().unwrap();
    let feature = json!({"id": "delete", "name": "Remove"});
    let definition = json!({"heal": heal, "faces": {"kind": "historical",
        "value": {"state": "input", "faces": faces}}});
    let main = map(&feature, &definition, &mut ctx).unwrap();
    let mut steps = std::mem::take(&mut ctx.extra);
    steps.push(main);
    (steps, ctx.blends.iter().map(|check| check.extra).collect())
}

/// The height of every point of a step.
fn heights(step: &Value) -> Vec<f64> {
    let points = step["faces"].as_array().unwrap();
    points.iter().map(|p| p[2].as_f64().unwrap()).collect()
}

fn blocks() -> Value {
    model(&[
        ("low", 0.0, 3.0, "body#1"),
        ("other", 40.0, 5.0, "body#2"),
        ("high", 0.0, 8.0, "body#1"),
    ])
}

#[test]
fn several_faces_of_one_body_stay_one_step() {
    let (steps, checks) = mapped(&blocks(), &["low", "high"], true, "0.69.0");
    assert_eq!(steps.len(), 1);
    assert_eq!(heights(&steps[0]), [3.0, 8.0]);
    assert_eq!(checks, [None]);
}

#[test]
fn faces_of_two_bodies_become_a_step_for_each() {
    for heal in [true, false] {
        let (steps, checks) = mapped(&blocks(), &["low", "other", "high"], heal, "0.69.0");
        assert_eq!(steps.len(), 2);
        assert_eq!(heights(&steps[0]), [3.0, 8.0]);
        assert_eq!(heights(&steps[1]), [5.0]);
        assert!(steps.iter().all(|step| step["type"] == "delete_face"));
        // A step that leaves the gap open leaves it open on both.
        assert!(steps.iter().all(|step| step["heal"] == json!(heal)));
        assert_ne!(steps[0]["id"], steps[1]["id"]);
        assert_eq!(checks, [Some(0), None]);
    }
}

#[test]
fn faces_without_one_owner_each_stay_together() {
    let mut unowned = blocks();
    unowned["feature_input_topologies"][0]["face_owners"] =
        json!([{"face": "low", "body": "body#1"}]);
    let (steps, _) = mapped(&unowned, &["low", "other"], true, "0.69.0");
    assert_eq!(steps.len(), 1);
    assert_eq!(heights(&steps[0]), [3.0, 5.0]);
}

#[test]
fn an_older_target_keeps_the_step_it_had() {
    let (steps, checks) = mapped(&blocks(), &["low", "other"], true, "0.68.0");
    assert_eq!(steps.len(), 1);
    assert_eq!(heights(&steps[0]), [3.0, 5.0]);
    assert!(checks.is_empty());
}
