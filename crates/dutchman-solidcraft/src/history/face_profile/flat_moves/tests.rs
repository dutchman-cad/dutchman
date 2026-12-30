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
    for (distance, faces, reason) in [
        // Through the outside of the block, which stays.
        (6.0, ["in right", "in front"], ORDER),
        // The block turns inside out.
        (-25.0, ["right", "front"], ORDER),
        // Into the pocket.
        (-5.0, ["right", "front"], ORDER),
        // Onto the pocket's wall exactly.
        (-4.0, ["right", "front"], ORDER),
        // No face changes its plane, or hardly.
        (6.0, ["back", "front"], SLIDES),
        (0.0005, ["right", "front"], SMALL),
    ] {
        let refused = mapped(&body, &translate(ALONG_X, distance, &faces), |_| {}).unwrap_err();
        assert_eq!(refused, reason, "{distance} {faces:?}");
    }
}

#[test]
fn every_other_move_is_refused_for_its_own_reason() {
    let body = pocketed(20.0, 4.0, 16.0);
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
    assert_eq!(mapped(&body, &pair, older).unwrap_err(), NEWER);
    // A newer target would not help this one.
    let through = translate(ALONG_X, 6.0, &["in right", "in front"]);
    assert_eq!(mapped(&body, &through, older).unwrap_err(), ORDER);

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
    for (face, kind, reason) in [
        ("front", "cylinder", NOT_FLAT),
        ("top", "cylinder", CORNERS),
        ("floor", "sphere", REACH),
        ("floor", "torus", REACH),
        ("floor", "nurbs", REACH),
    ] {
        let mut round = body.clone();
        for row in round["face_geometry"].as_array_mut().unwrap() {
            if row["face"] == face {
                row["surface"]["kind"] = json!(kind);
            }
        }
        assert_eq!(mapped(&round, &pair, |_| {}).unwrap_err(), reason, "{face}");
    }
    let mut unknown = body;
    unknown["face_geometry"].as_array_mut().unwrap().pop();
    assert_eq!(mapped(&unknown, &pair, |_| {}).unwrap_err(), UNREAD);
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
            SHARED.to_owned(),
        )
    };
    // Without owners, all of it may be one body.
    assert_eq!(found(&both).unwrap_err(), ORDER);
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

    // A face with edges that could not be read may be in the way, unless it is on another body.
    let hidden = |body: Option<&str>| {
        let mut state = both.clone();
        state["unsampled_faces"] = json!([{"face": "hidden", "surface": {"kind": "nurbs"}}]);
        if let Some(body) = body {
            let owners = state["face_owners"].as_array_mut().unwrap();
            owners.push(json!({"face": "hidden", "body": body}));
        }
        state
    };
    assert_eq!(found(&hidden(Some("two"))).unwrap().len(), 1);
    assert_eq!(found(&hidden(Some("one"))).unwrap_err(), UNREAD);
    assert_eq!(found(&hidden(None)).unwrap_err(), UNREAD);
    // A face of the body that no list has.
    let mut missing = hidden(Some("one"));
    missing["unsampled_faces"] = json!([]);
    assert_eq!(found(&missing).unwrap_err(), UNREAD);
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
    let after = pocketed(26.0, 10.0, 22.0);
    assert!(end.is_in(&picked, &after, None));
    assert!(!end.is_in(&picked, &pocketed(26.0, 10.0, 21.0), None));
    assert!(!end.is_in(&picked, &pocketed(20.0, 4.0, 16.0), None));
    assert!(!end.is_in(&picked, &json!({}), None));

    // The stored face has a hole that ours has not.
    let mut more = after.clone();
    let mut hole = more["edge_geometry"][0].clone();
    hole["edge"] = json!("hole");
    hole["faces"] = json!(["right"]);
    more["edge_geometry"].as_array_mut().unwrap().push(hole);
    assert!(!end.is_in(&picked, &more, None));

    // Only the body that moved counts, when its owner is known there.
    let mut owned = after.clone();
    let on = |body: &str| -> Value {
        let faces = after["faces"].as_array().unwrap().iter();
        faces
            .map(|face| json!({"face": face, "body": body}))
            .collect()
    };
    owned["face_owners"] = on("one");
    assert!(end.is_in(&picked, &owned, Some("one")));
    let mut other = on("two");
    other[0]["body"] = json!("one");
    owned["face_owners"] = other;
    assert!(!end.is_in(&picked, &owned, Some("one")));
}

/// A solid with flat faces, each given by its corners in order around it.
fn faceted(corners: &[V3], faces: &[(&str, &[usize])]) -> Value {
    let mut beside: BTreeMap<(usize, usize), Vec<&str>> = BTreeMap::new();
    for (name, ring) in faces {
        for (k, &from) in ring.iter().enumerate() {
            let to = ring[(k + 1) % ring.len()];
            let key = (from.min(to), from.max(to));
            beside.entry(key).or_default().push(*name);
        }
    }
    let edges = beside
        .iter()
        .map(|((from, to), faces)| {
            let (a, b) = (corners[*from], corners[*to]);
            json!({"edge": format!("{from}-{to}"), "faces": faces, "start": point(a),
                "end": point(b), "interior": point(scale(add(a, b), 0.5))})
        })
        .collect();
    let geometry = faces
        .iter()
        .map(|(name, _)| json!({"face": name, "surface": {"kind": "plane"}}))
        .collect();
    state(vec![(edges, geometry)])
}

/// A prism 10 mm deep along y. Wall `w<k>` runs from corner k of `outline` (x, z) to the next.
fn prism(outline: &[(f64, f64)]) -> Value {
    let n = outline.len();
    let corners: Vec<V3> = [0.0, 10.0]
        .into_iter()
        .flat_map(|y| outline.iter().map(move |(x, z)| [*x, y, *z]))
        .collect();
    let names: Vec<String> = (0..n).map(|k| format!("w{k}")).collect();
    let walls: Vec<[usize; 4]> = (0..n)
        .map(|k| [k, (k + 1) % n, (k + 1) % n + n, k + n])
        .collect();
    let (front, back): (Vec<usize>, Vec<usize>) = ((0..n).collect(), (n..2 * n).collect());
    let mut faces: Vec<(&str, &[usize])> =
        vec![("front", front.as_slice()), ("back", back.as_slice())];
    for (name, wall) in names.iter().zip(&walls) {
        faces.push((name.as_str(), wall.as_slice()));
    }
    faceted(&corners, &faces)
}

fn followed(before: &Value, faces: &[&str], by: V3) -> Result<(usize, Solid, Vec<usize>), String> {
    let (solid, picked) = Solid::read(before, faces)?;
    let (points, end) = solid.moved(&picked, by)?;
    Ok((points.len(), end, picked))
}

#[test]
fn a_slanted_wall_moves_along_its_neighbors() {
    let before = prism(&[(0.0, 0.0), (24.0, 0.0), (20.0, 10.0), (0.0, 10.0)]);
    let (count, end, picked) = followed(&before, &["w1", "front"], [3.0, 0.0, 0.0]).unwrap();
    assert_eq!(count, 1);
    let after = prism(&[(0.0, 0.0), (27.0, 0.0), (23.0, 10.0), (0.0, 10.0)]);
    assert!(end.is_in(&picked, &after, None));
    // Straight up, the wall's plane shifts as if it had moved 4 mm along x.
    let (_, end, picked) = followed(&before, &["w1", "front"], [0.0, 0.0, 10.0]).unwrap();
    let after = prism(&[(0.0, 0.0), (28.0, 0.0), (24.0, 10.0), (0.0, 10.0)]);
    assert!(end.is_in(&picked, &after, None));
    // The top edge would shrink away.
    assert_eq!(
        followed(&before, &["w1", "front"], [-21.0, 0.0, 0.0]).unwrap_err(),
        ORDER
    );
}

#[test]
fn a_wall_beside_a_reflex_corner_stops_before_the_next_one() {
    let stepped = |x: f64| {
        prism(&[
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, 5.0),
            (x, 5.0),
            (x, 10.0),
            (0.0, 10.0),
        ])
    };
    let before = stepped(10.0);
    for x in [16.0, 4.0] {
        let (count, end, picked) = followed(&before, &["w2", "w3"], [x - 10.0, 0.0, 0.0]).unwrap();
        assert_eq!(count, 1);
        assert!(end.is_in(&picked, &stepped(x), None));
    }
    for by in [12.0, -12.0] {
        assert_eq!(
            followed(&before, &["w2", "w3"], [by, 0.0, 0.0]).unwrap_err(),
            ORDER
        );
    }
}

#[test]
fn a_corner_of_four_faces_is_not_followed() {
    let pyramid = faceted(
        &[
            [0.0; 3],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
            [5.0, 5.0, 5.0],
        ],
        &[
            ("base", &[0, 1, 2, 3]),
            ("a", &[0, 1, 4]),
            ("b", &[1, 2, 4]),
            ("c", &[2, 3, 4]),
            ("d", &[3, 0, 4]),
        ],
    );
    assert_eq!(
        followed(&pyramid, &["b", "base"], [1.0, 0.0, 0.0]).unwrap_err(),
        CORNERS
    );
}

/// Half a rim around the x axis through y = z = 5, on the side of `sign`.
fn half_rim(name: &str, faces: &[&str], x: f64, radius: f64, sign: f64) -> Value {
    json!({"edge": name, "faces": faces, "start": point([x, 5.0 - radius, 5.0]),
        "end": point([x, 5.0 + radius, 5.0]), "interior": point([x, 5.0, 5.0 + sign * radius]),
        "tangent": point([0.0, 1.0, 0.0])})
}

#[test]
fn a_cone_shows_how_far_it_reaches_or_is_refused() {
    // Beside a block that ends at x = 20: a cone with a split rim at x = 40, whose tip nobody
    // states, and the same one cut off by a second rim.
    let with = |rims: &[(f64, f64)]| {
        let mut body = state(vec![sheets(
            [0.0; 3],
            [20.0, 10.0, 10.0],
            [["left", "right"], ["front", "back"], ["bottom", "top"]],
        )]);
        let mut add = |key: &str, row: Value| body[key].as_array_mut().unwrap().push(row);
        add("faces", json!("cone"));
        add(
            "face_geometry",
            json!({"face": "cone", "surface": {"kind": "cone"}}),
        );
        for (k, (x, radius)) in rims.iter().enumerate() {
            let cap = format!("cap{k}");
            add("faces", json!(cap));
            add(
                "face_geometry",
                json!({"face": cap, "surface": {"kind": "plane"}}),
            );
            for sign in [1.0, -1.0] {
                let name = format!("rim{k}{sign}");
                add(
                    "edge_geometry",
                    half_rim(&name, &["cone", &cap], *x, *radius, sign),
                );
            }
        }
        body
    };
    let moved = |body: &Value| followed(body, &["right", "front"], [6.0, 0.0, 0.0]).map(|f| f.0);
    assert_eq!(moved(&with(&[(40.0, 4.0)])).unwrap_err(), REACH);
    assert_eq!(moved(&with(&[(40.0, 4.0), (30.0, 2.0)])), Ok(1));

    // Half of each rim: the cone may go on to its tip, at x = 24.
    let mut half = with(&[(40.0, 4.0), (32.0, 2.0)]);
    half["edge_geometry"]
        .as_array_mut()
        .unwrap()
        .retain(|row| !row["edge"].as_str().unwrap().ends_with("-1"));
    assert_eq!(moved(&half).unwrap_err(), ORDER);
}

#[test]
fn connected_faces_that_are_not_all_flat_say_so() {
    let mut round = pocketed(20.0, 4.0, 16.0);
    for row in round["edge_geometry"].as_array_mut().unwrap() {
        // The top of the right face bulges, so that face isn't flat.
        if row["edge"] == "top/right" || row["edge"] == "right/top" {
            let mut middle = v3(row.get("interior")).unwrap();
            middle[0] += 1.0;
            row["interior"] = point(middle);
            row["tangent"] = point([0.0, 1.0, 0.0]);
        }
    }
    let pair = translate(ALONG_X, 6.0, &["right", "front"]);
    assert_eq!(mapped(&round, &pair, |_| {}).unwrap_err(), NOT_FLAT);

    // Flat faces would not help an older target alone, wherever the reason comes from.
    let newer = ", and flat faces need SolidCraft 0.69 or newer";
    let with = |face: &str| {
        let mut body = pocketed(20.0, 4.0, 16.0);
        for row in body["face_geometry"].as_array_mut().unwrap() {
            if row["face"] == face {
                row["surface"]["kind"] = json!("cylinder");
            }
        }
        body
    };
    for (body, reason) in [
        (&round, NOT_FLAT),
        (&with("front"), NOT_FLAT),
        (&with("top"), CORNERS),
    ] {
        for target in [
            crate::SolidCraftVersion::V0_52_0,
            crate::SolidCraftVersion::V0_68_0,
        ] {
            let refused = mapped(body, &pair, |ctx| ctx.target_version = target).unwrap_err();
            assert_eq!(refused, format!("{reason}{newer}"));
        }
    }

    // No several faces can be rotated, flat or not.
    let mut turn = pair.clone();
    turn["motion"] = json!({"kind": "rotate", "axis_origin": point([0.0; 3]),
        "axis_dir": point(ALONG_X), "angle": 0.1});
    assert_eq!(
        mapped(&round, &turn, |_| {}).unwrap_err(),
        "rotating several faces is not supported yet"
    );
}
