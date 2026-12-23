#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::json;

use super::*;

/// A stored body of flat or curved faces. Each face is its surface kind, the origin and normal
/// of its plane, and its corners in order; faces that share two corners share that edge.
fn stored(faces: &[(&str, V3, &[V3])]) -> Value {
    let at = |p: V3| json!({"x": p[0], "y": p[1], "z": p[2]});
    let mut model = json!({"bodies": [{"id": "b", "name": "B"}], "faces": [], "surfaces": [],
        "loops": [], "coedges": [], "edges": [], "vertices": [], "points": [], "curves":
        [{"id": "line", "geometry": {"kind": "solved", "value": {"kind": "line"}}}]});
    let mut corners: Vec<V3> = Vec::new();
    let mut edges: Vec<(usize, usize)> = Vec::new();
    let mut push = |arena: &str, row: Value| model[arena].as_array_mut().unwrap().push(row);
    for (f, (kind, normal, outline)) in faces.iter().enumerate() {
        let mut coedges = Vec::new();
        let ids: Vec<usize> = outline
            .iter()
            .map(|p| {
                corners
                    .iter()
                    .position(|known| known == p)
                    .unwrap_or_else(|| {
                        let id = corners.len();
                        corners.push(*p);
                        push(
                            "points",
                            json!({"id": format!("p{id}"), "position": at(*p)}),
                        );
                        push(
                            "vertices",
                            json!({"id": format!("v{id}"), "point": format!("p{id}")}),
                        );
                        id
                    })
            })
            .collect();
        for (n, (&a, &b)) in ids.iter().zip(ids.iter().cycle().skip(1)).enumerate() {
            let key = (a.min(b), a.max(b));
            let edge = edges
                .iter()
                .position(|known| *known == key)
                .unwrap_or_else(|| {
                    let id = edges.len();
                    edges.push(key);
                    push(
                        "edges",
                        json!({"id": format!("e{id}"), "carrier": {"curve": "line"},
                    "ends": {"start": format!("v{}", key.0), "end": format!("v{}", key.1)}}),
                    );
                    id
                });
            let id = format!("c{f}.{n}");
            push("coedges", json!({"id": id, "edge": format!("e{edge}")}));
            coedges.push(id);
        }
        push(
            "loops",
            json!({"id": format!("l{f}"), "boundary": {"kind": "ring", "coedges": coedges}}),
        );
        push(
            "surfaces",
            json!({"id": format!("s{f}"), "geometry": {"kind": "solved",
            "value": {"kind": kind, "origin": at(outline[0]), "normal": at(*normal)}}}),
        );
        push(
            "faces",
            json!({"id": format!("f{f}"), "surface": format!("s{f}"),
            "loops": {"kind": "classified", "outer": format!("l{f}"), "inner": []}}),
        );
    }
    model
}

const UP: V3 = [0.0, 0.0, 1.0];
const FRONT: V3 = [0.0, -1.0, 0.0];

/// A flat rectangle at height `z` from `x0` to `x1`, 10 deep.
fn top(x0: f64, x1: f64, z: f64) -> [V3; 4] {
    [[x0, 0.0, z], [x1, 0.0, z], [x1, 10.0, z], [x0, 10.0, z]]
}

/// A front wall from `x0` to `x1`, from the ground to `z`.
fn wall(x0: f64, x1: f64, z: f64) -> [V3; 4] {
    [[x0, 0.0, 0.0], [x1, 0.0, 0.0], [x1, 0.0, z], [x0, 0.0, z]]
}

/// The point found for a split at x = 4.
fn split_at_four(model: &Value) -> Result<V3, String> {
    point([4.0, 0.0, 0.0], [1.0, 0.0, 0.0], &Context::testing(model))
}

#[test]
fn the_one_face_divided_along_the_plane_is_found() {
    let (left, right) = (top(0.0, 4.0, 5.0), top(4.0, 20.0, 5.0));
    let front = [
        [0.0; 3],
        [20.0, 0.0, 0.0],
        [20.0, 0.0, 5.0],
        [4.0, 0.0, 5.0],
        [0.0, 0.0, 5.0],
    ];
    let model = stored(&[
        ("plane", UP, &left),
        ("plane", UP, &right),
        ("plane", FRONT, &front),
    ]);
    let [x, y, z] = split_at_four(&model).unwrap();
    // Inside the face as it was before the split, and off the line that divides it.
    assert!(x > 0.0 && x < 20.0 && (x - 4.0).abs() > 1e-3, "{x}");
    assert!(y > 0.0 && y < 10.0, "{y}");
    assert!((z - 5.0).abs() < 1e-9, "{z}");
}

#[test]
fn a_shape_that_does_not_show_one_divided_face_is_refused() {
    let (left, right) = (top(0.0, 4.0, 5.0), top(4.0, 20.0, 5.0));
    let whole = top(0.0, 20.0, 5.0);
    let refused = |faces: &[(&str, V3, &[V3])], reason: &str| {
        let why = split_at_four(&stored(faces)).unwrap_err();
        assert!(why.contains(reason), "{why}");
        assert!(why.contains("not supported yet"), "{why}");
    };
    // No face is divided, or one is divided somewhere else.
    refused(&[("plane", UP, &whole)], "no flat face divided");
    let (near, far) = (top(0.0, 6.0, 5.0), top(6.0, 20.0, 5.0));
    refused(
        &[("plane", UP, &near), ("plane", UP, &far)],
        "no flat face divided",
    );
    // A step in the shape at the plane is not a divided face.
    let wall_up = [
        [4.0, 0.0, 5.0],
        [4.0, 10.0, 5.0],
        [4.0, 10.0, 9.0],
        [4.0, 0.0, 9.0],
    ];
    refused(
        &[("plane", UP, &left), ("plane", [-1.0, 0.0, 0.0], &wall_up)],
        "no flat face divided",
    );
    // Two faces are divided, so the index could mean either.
    let (front, back) = (wall(0.0, 4.0, 5.0), wall(4.0, 20.0, 5.0));
    refused(
        &[
            ("plane", UP, &left),
            ("plane", UP, &right),
            ("plane", FRONT, &front),
            ("plane", FRONT, &back),
        ],
        "more than one face",
    );
    // A curved face can be the one that was split.
    refused(
        &[
            ("plane", UP, &left),
            ("plane", UP, &right),
            ("cylinder", FRONT, &front),
            ("cylinder", FRONT, &back),
        ],
        "curved face",
    );
    // A piece on both sides of the plane was not made by it.
    let across: [V3; 6] = [
        [0.0, 0.0, 5.0],
        [4.0, 0.0, 5.0],
        [4.0, 5.0, 5.0],
        [8.0, 5.0, 5.0],
        [8.0, 10.0, 5.0],
        [0.0, 10.0, 5.0],
    ];
    let rest: [V3; 4] = [
        [4.0, 0.0, 5.0],
        [8.0, 0.0, 5.0],
        [8.0, 5.0, 5.0],
        [4.0, 5.0, 5.0],
    ];
    refused(
        &[("plane", UP, &across), ("plane", UP, &rest)],
        "reaches across",
    );
}

#[test]
fn a_shape_that_is_not_fully_read_or_not_one_body_is_refused() {
    let (left, right) = (top(0.0, 4.0, 5.0), top(4.0, 20.0, 5.0));
    let model = stored(&[("plane", UP, &left), ("plane", UP, &right)]);
    assert!(split_at_four(&model).is_ok());
    let mut partial = model.clone();
    partial["faces"][1]["loops"] = json!({"kind": "partial_unspecified", "loops": ["l1"]});
    assert!(split_at_four(&partial)
        .unwrap_err()
        .contains("not fully read"));
    let mut two = model.clone();
    two["bodies"] = json!([{"id": "b"}, {"id": "c"}]);
    assert!(split_at_four(&two)
        .unwrap_err()
        .contains("more than one body"));
}

#[test]
fn a_split_of_an_unread_face_is_written_on_the_one_body() {
    let (left, right) = (top(0.0, 4.0, 5.0), top(4.0, 20.0, 5.0));
    let model = stored(&[("plane", UP, &left), ("plane", UP, &right)]);
    let split = |last: bool| {
        let mut ctx = Context::testing(&model);
        ctx.named_bodies.push(("b".into(), "B".into()));
        let at = |x: f64, y: f64| json!({"x": x, "y": y, "z": 0.0});
        let definition = json!({"pieces": "all",
            "method": {"kind": "surface_intersection", "extend": true},
            "targets": {"kind": "unread", "value": {"last": last}},
            "tool": {"kind": "plane", "value": {"frame": {"origin": at(4.0, 0.0),
                "normal": at(1.0, 0.0), "u_axis": at(0.0, 1.0)}}}});
        let source = json!({"id": "split", "name": "Split1"});
        crate::history::modify::split_face(&source, &definition, &mut ctx, &[])
    };
    let out = split(true).unwrap();
    assert_eq!(out["type"], "split_face");
    assert_eq!(out["body"], "B");
    assert_eq!(out["faces"].as_array().unwrap().len(), 1);
    assert_eq!(out["faces"][0][2], 5.0);
    assert!(split(false).unwrap_err().contains("a later step"));
}
