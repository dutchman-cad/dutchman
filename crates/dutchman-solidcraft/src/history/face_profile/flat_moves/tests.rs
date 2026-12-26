#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::needless_range_loop
)]

use super::super::super::move_face;
use super::*;
use serde_json::json;

const ALONG_X: V3 = [1.0, 0.0, 0.0];

fn point(p: V3) -> Value {
    json!({"x": p[0], "y": p[1], "z": p[2]})
}

/// The edges and flat faces of a box between `low` and `high`, whose faces across x, y and z are
/// named by `names`, the lower one first.
fn sheets(low: V3, high: V3, names: [[&str; 2]; 3]) -> (Vec<Value>, Vec<Value>) {
    let ends = [low, high];
    let mut edges = Vec::new();
    let mut faces = Vec::new();
    for axis in 0..3 {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        for i in 0..2 {
            let mut normal = [0.0; 3];
            normal[axis] = 1.0;
            faces.push(json!({"face": names[axis][i], "surface":
                {"kind": "plane", "origin": point(ends[i]), "normal": point(normal)}}));
            for j in 0..2 {
                let (mut a, mut b) = (low, high);
                a[u] = ends[i][u];
                b[u] = ends[i][u];
                a[v] = ends[j][v];
                b[v] = ends[j][v];
                let beside = [names[u][i], names[v][j]];
                edges.push(
                    json!({"edge": beside.join("/"), "faces": beside, "start": point(a),
                    "end": point(b), "interior": point(scale(add(a, b), 0.5))}),
                );
            }
        }
    }
    (edges, faces)
}

fn state(parts: Vec<(Vec<Value>, Vec<Value>)>) -> Value {
    let (mut edges, mut geometry) = (Vec::new(), Vec::new());
    for (more, faces) in parts {
        edges.extend(more);
        for face in faces {
            if !geometry
                .iter()
                .any(|known: &Value| known["face"] == face["face"])
            {
                geometry.push(face);
            }
        }
    }
    let faces: Vec<&Value> = geometry.iter().map(|row| &row["face"]).collect();
    json!({"id": "s", "input_of": "move", "bodies": ["one"], "faces": faces,
        "edge_geometry": edges, "face_geometry": geometry})
}

/// A block from x = 0 to `right`, 10 mm wide and high, with a pocket from its top that runs from
/// x = `from` to `to`.
fn pocketed(right: f64, from: f64, to: f64) -> Value {
    state(vec![
        sheets(
            [0.0; 3],
            [right, 10.0, 10.0],
            [["left", "right"], ["front", "back"], ["bottom", "top"]],
        ),
        sheets(
            [from, 2.0, 4.0],
            [to, 8.0, 10.0],
            [
                ["in left", "in right"],
                ["in front", "in back"],
                ["floor", "top"],
            ],
        ),
    ])
}

fn translate(direction: V3, distance: f64, faces: &[&str]) -> Value {
    json!({"motion": {"kind": "translate", "direction": point(direction), "distance": distance},
        "faces": {"kind": "historical", "value": {"state": "s", "faces": faces}}})
}

/// The steps written for `definition`, in order, and the extra feature each face proof is for.
fn mapped(
    state: &Value,
    definition: &Value,
    change: impl FnOnce(&mut Context),
) -> Result<(Vec<Value>, Vec<Option<usize>>), String> {
    let model = json!({"feature_input_topologies": [state]});
    let mut ctx = Context::testing(&model);
    ctx.target_version = crate::SolidCraftVersion::V0_69_0;
    ctx.named_bodies.push(("one".into(), "Body 1".into()));
    change(&mut ctx);
    let last = move_face::map(&json!({"id": "move"}), definition, &mut ctx, &[]);
    if last.is_err() {
        assert!(ctx.extra.is_empty() && ctx.blends.is_empty());
    }
    let last = last?;
    let mut steps = std::mem::take(&mut ctx.extra);
    steps.push(last);
    Ok((
        steps,
        ctx.blends.iter().map(|pending| pending.extra).collect(),
    ))
}

fn picks(steps: &[Value], axis: usize) -> Vec<f64> {
    steps
        .iter()
        .map(|step| (step["face"][axis].as_f64().unwrap() * 1e6).round() / 1e6)
        .collect()
}

/// The walls of the pocket and the outside of the block around it, without its left face.
const AROUND: [&str; 7] = [
    "in right", "right", "in left", "front", "back", "in front", "in back",
];

#[test]
fn connected_faces_move_one_step_each_and_sliding_ones_take_none() {
    let (steps, proofs) = mapped(
        &pocketed(20.0, 4.0, 16.0),
        &translate(ALONG_X, 6.0, &AROUND),
        |_| {},
    )
    .unwrap();
    // The pocket's right wall is picked first, but would run through the outside of the block.
    assert_eq!(picks(&steps, 0), [20.0, 16.0, 4.0]);
    for step in &steps {
        assert_eq!(step["type"], "transform_face");
        assert_eq!(step["body"], "Body 1");
        assert_eq!(step["translate"], json!(["6 mm", "0 mm", "0 mm"]));
    }
    // All seven are proven on the body before the first step.
    assert_eq!(proofs, [Some(0); 7]);
}

#[test]
fn the_order_follows_the_direction_of_the_move() {
    let (steps, _) = mapped(
        &pocketed(20.0, 4.0, 16.0),
        &translate(ALONG_X, -6.0, &["right", "in right", "front"]),
        |_| {},
    )
    .unwrap();
    assert_eq!(picks(&steps, 0), [16.0, 20.0]);
}

#[test]
fn one_face_that_moves_among_sliding_ones_is_one_step() {
    let (steps, proofs) = mapped(
        &pocketed(20.0, 4.0, 16.0),
        &translate(ALONG_X, 6.0, &["front", "right"]),
        |_| {},
    )
    .unwrap();
    assert_eq!(picks(&steps, 0), [20.0]);
    assert_eq!(proofs, [None; 2]);
}

#[test]
fn a_later_step_picks_its_face_where_the_earlier_ones_left_it() {
    let block = state(vec![sheets(
        [0.0; 3],
        [20.0, 10.0, 10.0],
        [["left", "right"], ["front", "back"], ["bottom", "top"]],
    )]);
    let by: V3 = [-15.0, 2.0, 0.0];
    let (steps, _) = mapped(
        &block,
        &translate(unit(by).unwrap(), norm(by), &["right", "back"]),
        |_| {},
    )
    .unwrap();
    assert_eq!(picks(&steps, 0)[0], 20.0);
    assert_eq!(picks(&steps, 1)[1], 10.0);
    // The back face ends at x = 5 by then.
    assert!((0.0..5.0).contains(&picks(&steps, 0)[1]));
}

#[test]
fn moves_that_no_order_makes_safe_stay_refused() {
    let body = pocketed(20.0, 4.0, 16.0);
    for (distance, faces) in [
        // Through the outside of the block, which stays.
        (6.0, ["in right", "in front"]),
        // The block turns inside out.
        (-25.0, ["right", "front"]),
        // Into the pocket.
        (-5.0, ["right", "front"]),
        // Onto the pocket's wall exactly.
        (-4.0, ["right", "front"]),
        // No face changes its plane.
        (6.0, ["back", "front"]),
    ] {
        let refused = mapped(&body, &translate(ALONG_X, distance, &faces), |_| {}).unwrap_err();
        assert!(
            refused.contains("share an edge") || refused == SEVERAL,
            "{distance} {faces:?}: {refused}"
        );
    }
}

#[test]
fn everything_else_keeps_its_refusal() {
    let body = pocketed(20.0, 4.0, 16.0);
    let shared = "its selected faces share an edge, or an edge is sampled twice";
    let pair = translate(ALONG_X, 6.0, &["right", "front"]);
    assert!(mapped(&body, &pair, |_| {}).is_ok());

    let mut turn = pair.clone();
    turn["motion"] = json!({"kind": "rotate", "axis_origin": point([0.0; 3]),
        "axis_dir": point(ALONG_X), "angle": 0.1});
    assert_eq!(
        mapped(&body, &turn, |_| {}).unwrap_err(),
        "rotating several faces is not supported yet"
    );

    let older = |ctx: &mut Context| ctx.target_version = crate::SolidCraftVersion::V0_68_0;
    assert_eq!(mapped(&body, &pair, older).unwrap_err(), shared);

    assert!(mapped(&body, &pair, |ctx| ctx.named_bodies.clear())
        .unwrap_err()
        .contains("not a unique earlier named body"));

    let mut two = body.clone();
    two["bodies"] = json!(["one", "two"]);
    two["face_owners"] = json!([{"face": "right", "body": "one"},
        {"face": "front", "body": "two"}]);
    assert!(mapped(&two, &pair, |_| {})
        .unwrap_err()
        .contains("belong to several bodies"));

    // A picked face, or one beside it, that isn't flat, and one with an unknown reach anywhere.
    for (face, kind) in [
        ("front", "cylinder"),
        ("top", "cylinder"),
        ("floor", "sphere"),
    ] {
        let mut round = body.clone();
        for row in round["face_geometry"].as_array_mut().unwrap() {
            if row["face"] == face {
                row["surface"]["kind"] = json!(kind);
            }
        }
        assert_eq!(mapped(&round, &pair, |_| {}).unwrap_err(), shared, "{face}");
    }
    let mut unknown = body;
    unknown["face_geometry"].as_array_mut().unwrap().pop();
    assert_eq!(mapped(&unknown, &pair, |_| {}).unwrap_err(), shared);
}

#[test]
fn only_the_body_that_moves_is_in_the_way() {
    let block = || {
        sheets(
            [0.0; 3],
            [20.0, 10.0, 10.0],
            [["left", "right"], ["front", "back"], ["bottom", "top"]],
        )
    };
    let names = [["a", "b"], ["c", "d"], ["e", "f"]];
    let mut both = state(vec![
        block(),
        sheets([22.0, 3.0, 3.0], [24.0, 7.0, 7.0], names),
    ]);
    let found = |state: &Value| {
        let model = json!({"feature_input_topologies": [state]});
        let value = json!({"state": "s", "faces": ["right", "front"]});
        steps(
            &json!({"id": "move"}),
            &value,
            &Context::testing(&model),
            [6.0, 0.0, 0.0],
        )
    };
    // Without owners, all of it may be one body.
    assert!(found(&both).is_none());
    let owners: Vec<Value> = both["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|face| {
            let other = names.iter().flatten().any(|name| face == name);
            json!({"face": face, "body": if other { "two" } else { "one" }})
        })
        .collect();
    both["face_owners"] = json!(owners);
    assert_eq!(found(&both).unwrap().len(), 1);
}

#[test]
fn a_face_whose_neighbor_lies_in_the_same_plane_is_not_followed() {
    let flat = |z: f64| Some(([0.0, 0.0, z], [0.0, 0.0, 1.0]));
    let solid = Solid {
        corners: vec![[0.0; 3], ALONG_X],
        sides: vec![Side {
            ends: [0, 1],
            round: None,
            faces: [0, 1].into(),
        }],
        faces: vec![flat(0.0), flat(0.0)],
    };
    assert!(solid.neighbors(0).is_none());
}

#[test]
fn the_moved_edges_have_to_be_in_the_shape_stored_after_the_step() {
    let (solid, picked) = Solid::read(&pocketed(20.0, 4.0, 16.0), &AROUND).unwrap();
    let (points, end) = solid.moved(&picked, [6.0, 0.0, 0.0]).unwrap();
    assert_eq!(points.len(), 3);
    assert!(end.is_in(&picked, &pocketed(26.0, 10.0, 22.0)));
    assert!(!end.is_in(&picked, &pocketed(26.0, 10.0, 21.0)));
    assert!(!end.is_in(&picked, &pocketed(20.0, 4.0, 16.0)));
    assert!(!end.is_in(&picked, &json!({})));
}
