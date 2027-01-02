#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;

fn xyz(p: V3) -> Value {
    json!({"x": p[0], "y": p[1], "z": p[2]})
}

fn line(edge: &str, start: V3, end: V3, faces: &[&str]) -> Value {
    json!({"edge": edge, "faces": faces, "start": xyz(start), "end": xyz(end),
        "interior": xyz(scale(add(start, end), 0.5)),
        "tangent": xyz(unit(sub(end, start)).unwrap())})
}

/// A full circle about Z, from its point along X.
fn ring(edge: &str, center: V3, radius: f64, faces: &[&str]) -> Value {
    let start = add(center, [radius, 0.0, 0.0]);
    json!({"edge": edge, "faces": faces, "start": xyz(start), "end": xyz(start),
        "interior": xyz(sub(center, [radius, 0.0, 0.0])),
        "tangent": {"x": 0.0, "y": -1.0, "z": 0.0}})
}

/// The four edges of a flat rectangle at `z`, each beside a face of its own named after `face`.
fn rectangle(face: &str, [x, y]: [f64; 2], [to_x, to_y]: [f64; 2], z: f64) -> Vec<Value> {
    let corners = [[x, y, z], [to_x, y, z], [to_x, to_y, z], [x, to_y, z]];
    (0..4)
        .map(|k| {
            let name = format!("{face}{k}");
            line(&name, corners[k], corners[(k + 1) % 4], &[face, &name])
        })
        .collect()
}

/// The input of the step `move`: its edges, and the surface of each face it can pick.
fn input(edges: Vec<Value>, faces: &[(&str, &str)]) -> Value {
    let ids: Vec<&str> = faces.iter().map(|(face, _)| *face).collect();
    let surfaces: Vec<Value> = faces
        .iter()
        .map(|(face, kind)| {
            json!({"face": face, "surface": {"kind": kind,
            "origin": xyz([0.0; 3]), "axis": xyz([0.0, 0.0, 1.0])}})
        })
        .collect();
    json!({"feature_input_topologies": [{"id": "input", "input_of": "move", "faces": ids,
        "edge_geometry": edges, "face_geometry": surfaces}]})
}

fn picks(faces: &[&str]) -> Value {
    json!({"state": "input", "faces": faces})
}

fn offset_on(
    model: &Value,
    faces: &[&str],
    edges: Option<&[&str]>,
    target: &str,
) -> Result<Offset, String> {
    let mut ctx = Context::testing(model);
    ctx.target_version = target.parse().unwrap();
    let edges_of = |_: &str| {
        edges.map(|edges| {
            edges
                .iter()
                .map(|edge| (*edge).to_owned())
                .collect::<BTreeSet<String>>()
        })
    };
    offset(&json!({"id": "move"}), &picks(faces), &edges_of, &ctx)
}

/// A shift of `faces`; the file lists every edge of a face that `model` has a row for.
fn shifted(model: &Value, faces: &[&str]) -> Result<Vec<Shifted>, String> {
    let mut ctx = Context::testing(model);
    ctx.target_version = "0.69.0".parse().unwrap();
    let edges_of = |face: &str| {
        let rows = model["feature_input_topologies"][0]["edge_geometry"].as_array()?;
        Some(
            rows.iter()
                .filter(|row| row["faces"].as_array().unwrap().contains(&json!(face)))
                .map(|row| row["edge"].as_str().unwrap().to_owned())
                .collect::<BTreeSet<String>>(),
        )
    };
    separate(&json!({"id": "move"}), &picks(faces), &edges_of, &ctx)
}

fn near(got: V3, want: V3) {
    assert!(norm(sub(got, want)) < 1e-9, "{got:?} instead of {want:?}");
}

/// A plate 10 mm thick, by the wall of a hole of radius 4 about Z and by the two ends of the
/// plate at x = -20 and x = 20.
fn plate() -> Value {
    let mut edges = vec![
        ring("low", [0.0; 3], 4.0, &["wall", "bottom"]),
        ring("high", [0.0, 0.0, 10.0], 4.0, &["wall", "top"]),
    ];
    for (face, x) in [("left", -20.0), ("right", 20.0)] {
        let corners = [
            [x, -10.0, 0.0],
            [x, 10.0, 0.0],
            [x, 10.0, 10.0],
            [x, -10.0, 10.0],
        ];
        for (k, beside) in ["bottom", "back", "top", "front"].into_iter().enumerate() {
            let edge = format!("{face}{k}");
            edges.push(line(
                &edge,
                corners[k],
                corners[(k + 1) % 4],
                &[face, beside],
            ));
        }
    }
    input(
        edges,
        &[("wall", "cylinder"), ("left", "plane"), ("right", "plane")],
    )
}

#[test]
fn an_offset_takes_a_hole_wall_and_both_ends_of_a_plate_together() {
    let found = offset_on(&plate(), &["left", "wall", "right"], None, "0.69.0").unwrap();
    let [left, wall, right] = found.points.as_slice() else {
        panic!("{found:?}");
    };
    assert_eq!((left[0], right[0]), (-20.0, 20.0));
    // Half way up the wall, opposite the point its circles start at.
    near(*wall, [-4.0, 0.0, 5.0]);
    assert!(found.compared);
    let [proof] = found.proofs.as_slice() else {
        panic!("{found:?}");
    };
    // The whole wall: 2 pi * 4 * 10 mm^2.
    assert!((proof.faces[0].area - 80.0 * std::f64::consts::PI).abs() < 1e-9);
}

#[test]
fn an_offset_of_flat_faces_alone_needs_nothing_new() {
    for target in ["0.45.0", "0.69.0"] {
        let found = offset_on(&plate(), &["left", "right"], None, target).unwrap();
        assert_eq!(found.points.len(), 2);
        assert!(!found.compared && found.proofs.is_empty());
    }
}

#[test]
fn an_older_target_keeps_the_refusal_of_a_round_face() {
    let reason = offset_on(&plate(), &["wall"], None, "0.68.0").unwrap_err();
    assert_eq!(reason, NOT_PLANAR);
}

#[test]
fn an_older_target_still_says_when_a_round_face_has_no_known_boundary() {
    let mut model = plate();
    model["feature_input_topologies"][0]["edge_geometry"] = json!([]);
    let reason = offset_on(&model, &["wall"], None, "0.68.0").unwrap_err();
    assert_eq!(reason, NO_EDGE_GEOMETRY);
}

#[test]
fn a_wall_between_two_equal_circles_needs_no_stated_surface() {
    let mut model = plate();
    model["feature_input_topologies"][0]["face_geometry"] = json!([]);
    let found = offset_on(&model, &["wall"], None, "0.69.0").unwrap();
    near(found.points[0], [-4.0, 0.0, 5.0]);
    assert!(found.compared && found.proofs.len() == 1);
    assert_eq!(
        offset_on(&model, &["wall"], None, "0.68.0").unwrap_err(),
        NOT_PLANAR
    );
    // Two circles of different sizes can bound a cone, a dome, or a free-form face.
    let narrow = ring("high", [0.0, 0.0, 10.0], 3.0, &["wall", "top"]);
    model["feature_input_topologies"][0]["edge_geometry"][1] = narrow;
    assert_eq!(
        offset_on(&model, &["wall"], Some(&["low", "high"]), "0.69.0").unwrap_err(),
        NOT_PLANAR
    );
}

#[test]
fn a_free_form_face_with_a_flat_boundary_needs_its_result_compared() {
    let model = input(
        rectangle("patch", [0.0, 0.0], [10.0, 10.0], 5.0),
        &[("patch", "nurbs")],
    );
    for (target, compared) in [("0.68.0", false), ("0.69.0", true)] {
        let found = offset_on(&model, &["patch"], None, target).unwrap();
        assert_eq!((found.points.len(), found.compared), (1, compared));
        assert!(found.proofs.is_empty());
    }
}

#[test]
fn a_face_without_a_stated_surface_needs_its_result_compared() {
    let patch = |kind: &str| {
        input(
            rectangle("patch", [0.0, 0.0], [10.0, 10.0], 5.0),
            &[("patch", kind)],
        )
    };
    let mut silent = patch("plane");
    silent["feature_input_topologies"][0]["face_geometry"] = json!([]);
    for (model, compared) in [
        (patch("plane"), false),
        (patch("unknown"), true),
        (silent, true),
    ] {
        let found = offset_on(&model, &["patch"], None, "0.69.0").unwrap();
        assert_eq!((found.points.len(), found.compared), (1, compared));
        assert!(found.proofs.is_empty());
    }
    // One such face among flat ones is enough.
    let mut model = plate();
    model["feature_input_topologies"][0]["face_geometry"]
        .as_array_mut()
        .unwrap()
        .retain(|row| row["face"] != "right");
    let found = offset_on(&model, &["left", "right"], None, "0.69.0").unwrap();
    assert_eq!((found.points.len(), found.compared), (2, true));
}

/// A quarter of a cone about Z, from radius 8 at z = 0 to radius 6 at z = 10.
fn quarter_cone() -> Value {
    let at = |radius: f64, degrees: f64, z: f64| {
        let turn = degrees.to_radians();
        [radius * turn.cos(), radius * turn.sin(), z]
    };
    let arc = |edge: &str, radius: f64, z: f64| {
        let along = std::f64::consts::FRAC_1_SQRT_2;
        json!({"edge": edge, "faces": ["band", edge], "start": xyz(at(radius, 0.0, z)),
            "interior": xyz(at(radius, 45.0, z)), "end": xyz(at(radius, 90.0, z)),
            "tangent": xyz([-along, along, 0.0])})
    };
    let edges = vec![
        arc("low", 8.0, 0.0),
        arc("high", 6.0, 10.0),
        line("a", at(8.0, 0.0, 0.0), at(6.0, 0.0, 10.0), &["band", "a"]),
        line("b", at(8.0, 90.0, 0.0), at(6.0, 90.0, 10.0), &["band", "b"]),
    ];
    input(edges, &[("band", "cone")])
}

#[test]
fn an_offset_takes_a_band_of_a_cone_whose_edges_are_all_known() {
    let around = ["low", "high", "a", "b"];
    let found = offset_on(&quarter_cone(), &["band"], Some(&around), "0.69.0").unwrap();
    // Half way up, where the radius is 7, at the middle of the quarter turn.
    let side = 7.0 * std::f64::consts::FRAC_1_SQRT_2;
    near(found.points[0], [side, side, 5.0]);
    // SolidCraft's replay doesn't say what a cone is, so only the result can confirm it.
    assert!(found.compared && found.proofs.is_empty());

    let unlisted = offset_on(&quarter_cone(), &["band"], None, "0.69.0").unwrap_err();
    assert!(
        unlisted.contains("doesn't list every edge around it"),
        "{unlisted}"
    );
    let holed = ["low", "high", "a", "b", "hole"];
    let holed = offset_on(&quarter_cone(), &["band"], Some(&holed), "0.69.0").unwrap_err();
    assert!(holed.contains("isn't one band"), "{holed}");
}

#[test]
fn an_offset_of_a_dome_a_ring_or_a_free_form_face_is_refused_by_its_shape() {
    // One circle bounds a dome, and the middle of the circle is not on it.
    let dome = |kind: &str| {
        input(
            vec![ring("rim", [0.0; 3], 5.0, &["dome", "side"])],
            &[("dome", kind)],
        )
    };
    for (kind, shape) in [("sphere", "part of a sphere"), ("torus", "part of a torus")] {
        let reason = offset_on(&dome(kind), &["dome"], None, "0.69.0").unwrap_err();
        assert!(
            reason.starts_with(NOT_PLANAR) && reason.contains(shape),
            "{reason}"
        );
    }
    let corners = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 1.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 1.0],
    ];
    let mut edges: Vec<Value> = (0..4)
        .map(|k| {
            let name = format!("s{k}");
            line(&name, corners[k], corners[(k + 1) % 4], &["saddle", &name])
        })
        .collect();
    edges.extend(rectangle("flat", [20.0, 0.0], [30.0, 10.0], 0.0));
    let saddle = input(edges, &[("flat", "plane"), ("saddle", "nurbs")]);
    let reason = offset_on(&saddle, &["flat", "saddle"], None, "0.69.0").unwrap_err();
    assert!(
        reason.contains("picked face 2 of 2 is a free-form face"),
        "{reason}"
    );
}

/// The tops of blocks, each with four sides of its own.
fn tops(blocks: &[(&str, [f64; 2], [f64; 2], f64)]) -> Value {
    let edges = blocks
        .iter()
        .flat_map(|(face, low, high, z)| rectangle(face, *low, *high, *z))
        .collect();
    let faces: Vec<(&str, &str)> = blocks.iter().map(|block| (block.0, "plane")).collect();
    input(edges, &faces)
}

#[test]
fn faces_with_no_edge_corner_or_neighbor_in_common_are_separate() {
    let model = tops(&[
        ("a", [0.0, 0.0], [10.0, 10.0], 10.0),
        ("b", [20.0, 0.0], [30.0, 10.0], 10.0),
    ]);
    let found = shifted(&model, &["a", "b"]).unwrap();
    assert_eq!(found[0].one, picks(&["a"]));
    assert_eq!(found[1].one, picks(&["b"]));
    let (a, b) = (found[0].point, found[1].point);
    assert!(a[0] > 0.0 && a[0] < 10.0 && b[0] > 20.0 && b[0] < 30.0);
    assert!((a[2] - 10.0).abs() < 1e-9 && (b[2] - 10.0).abs() < 1e-9);
}

#[test]
fn neighboring_faces_are_refused_with_the_two_that_touch() {
    let refused = |model: &Value, faces: &[&str], expected: &str| {
        let reason = shifted(model, faces).unwrap_err();
        assert!(reason.contains(expected), "{reason}");
    };
    // A top and the side below its first edge.
    let mut edges = rectangle("far", [50.0, 0.0], [60.0, 10.0], 10.0);
    edges.extend(rectangle("top", [0.0, 0.0], [10.0, 10.0], 10.0));
    let corners = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 0.0, 10.0]];
    edges.push(line("low", corners[0], corners[1], &["top0", "bottom"]));
    edges.push(line("up", corners[1], corners[2], &["top0", "top1"]));
    edges.push(line(
        "down",
        [0.0, 0.0, 10.0],
        corners[0],
        &["top0", "top3"],
    ));
    let block = input(
        edges,
        &[("far", "plane"), ("top", "plane"), ("top0", "plane")],
    );
    refused(
        &block,
        &["far", "top", "top0"],
        "picked faces 2 and 3 of 3 share an edge",
    );
    // The two ends of one plate don't touch, but both border its other faces.
    refused(
        &plate(),
        &["left", "right"],
        "picked faces 1 and 2 of 2 border the same face",
    );
    // Two bodies name their common edge or corner apart.
    let beside = tops(&[
        ("a", [0.0, 0.0], [10.0, 10.0], 10.0),
        ("b", [10.0, 0.0], [20.0, 10.0], 10.0),
    ]);
    refused(&beside, &["a", "b"], "share an edge");
    let corner = tops(&[
        ("a", [0.0, 0.0], [10.0, 10.0], 10.0),
        ("b", [10.0, 10.0], [20.0, 20.0], 10.0),
    ]);
    refused(&corner, &["a", "b"], "meet at a corner");
    refused(&corner, &["a", "a"], "picked more than once");
}

#[test]
fn an_edge_without_a_stated_neighbor_leaves_faces_unproven() {
    let mut model = tops(&[
        ("a", [0.0, 0.0], [10.0, 10.0], 10.0),
        ("b", [20.0, 0.0], [30.0, 10.0], 10.0),
    ]);
    model["feature_input_topologies"][0]["edge_geometry"][5]["faces"] = json!(["b"]);
    let reason = shifted(&model, &["a", "b"]).unwrap_err();
    assert!(
        reason.contains("doesn't say which face is beside an edge of picked face 2 of 2"),
        "{reason}"
    );
}

#[test]
fn a_whole_cylinder_may_state_its_seam_but_not_a_circle_without_a_neighbor() {
    let posts = |seam_only: bool| {
        let mut edges = Vec::new();
        for (face, x) in [("a", 0.0), ("b", 20.0)] {
            for z in [0.0, 10.0] {
                let edge = format!("{face}{z}");
                let faces: &[&str] = if seam_only { &[face, &edge] } else { &[face] };
                edges.push(ring(&edge, [x, 0.0, z], 3.0, faces));
            }
            edges.push(line(
                &format!("{face}seam"),
                [x + 3.0, 0.0, 0.0],
                [x + 3.0, 0.0, 10.0],
                &[face],
            ));
        }
        input(edges, &[("a", "cylinder"), ("b", "cylinder")])
    };
    let found = shifted(&posts(true), &["a", "b"]).unwrap();
    near(found[0].point, [-3.0, 0.0, 5.0]);
    near(found[1].point, [17.0, 0.0, 5.0]);
    assert!(shifted(&posts(false), &["a", "b"])
        .unwrap_err()
        .contains("doesn't say which face"));
}

#[test]
fn a_shift_takes_a_whole_cone_but_not_a_part_of_one() {
    // From radius 5 at the bottom to radius 3 at the top, 10 mm higher.
    let whole = input(
        vec![
            ring("low", [0.0; 3], 5.0, &["wall", "bottom"]),
            ring("high", [0.0, 0.0, 10.0], 3.0, &["wall", "top"]),
        ],
        &[("wall", "cone")],
    );
    let found = shifted(&whole, &["wall"]).unwrap();
    let [face] = found.as_slice() else {
        panic!("{found:?}");
    };
    assert!(face.cone);
    // Half way up, where the radius is 4.
    assert!((face.point[0].hypot(face.point[1]) - 4.0).abs() < 1e-9);
    assert!((face.point[2] - 5.0).abs() < 1e-9);
    let part = shifted(&quarter_cone(), &["band"]).unwrap_err();
    assert!(
        part.contains("the picked face cannot be moved yet")
            && part.contains("doesn't go all the way around"),
        "{part}"
    );
}
