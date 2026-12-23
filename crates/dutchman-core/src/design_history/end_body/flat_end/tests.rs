use serde_json::json;

use super::super::carrier;
use super::*;

/// A face at height `z` over `x0..x1` and `0..10`.
fn step(x0: f64, x1: f64, z: f64) -> EndFace {
    EndFace {
        id: format!("f{x0}"),
        carrier: carrier(
            &json!({"kind": "plane", "origin": {"x": x0, "y": 0.0, "z": z},
            "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
            "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0}}),
        ),
        corners: Some(vec![
            [x0, 0.0, z],
            [x1, 0.0, z],
            [x1, 10.0, z],
            [x0, 10.0, z],
        ]),
    }
}

/// Three steps side by side at different heights.
fn steps() -> [EndFace; 3] {
    [
        step(0.0, 10.0, 5.0),
        step(10.0, 20.0, 7.0),
        step(20.0, 30.0, 9.0),
    ]
}

/// The square profile over `x0..x1` and `2..8`, swept from the sketch plane z = 0.
fn square(x0: f64, x1: f64, toward: f64) -> Sweep {
    Sweep {
        origin: [0.0; 3],
        u: [1.0, 0.0, 0.0],
        v: [0.0, 1.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        region: hull(vec![[x0, 2.0], [x1, 2.0], [x1, 8.0], [x0, 8.0]]),
        from: 0.0,
        toward,
    }
}

#[test]
fn one_face_of_three_under_the_profile_gives_its_plane() {
    let plane = met(&steps(), &square(12.0, 18.0, 1.0)).unwrap();
    assert_eq!(plane.origin, [10.0, 0.0, 7.0]);
}

#[test]
fn two_faces_under_the_profile_are_refused() {
    let why = met(&steps(), &square(8.0, 12.0, 1.0)).unwrap_err();
    assert!(why.contains("more than one of its faces"), "{why}");
}

#[test]
fn a_face_that_the_profile_touches_only_on_its_edge_is_not_met() {
    let plane = met(&steps(), &square(10.0, 20.0, 1.0)).unwrap();
    assert_eq!(plane.origin, [10.0, 0.0, 7.0]);
}

#[test]
fn a_face_behind_the_extrusion_is_refused() {
    let why = met(&steps(), &square(12.0, 18.0, -1.0)).unwrap_err();
    assert!(why.contains("not wholly ahead"), "{why}");
    let below = [step(10.0, 20.0, -7.0)];
    let plane = met(&below, &square(12.0, 18.0, -1.0)).unwrap();
    assert_eq!(plane.origin, [10.0, 0.0, -7.0]);
}

#[test]
fn a_profile_past_the_only_face_it_meets_is_refused() {
    let why = met(&steps(), &square(25.0, 35.0, 1.0)).unwrap_err();
    assert!(why.contains("wholly within"), "{why}");
    let why = met(&steps(), &square(40.0, 45.0, 1.0)).unwrap_err();
    assert!(why.contains("over none"), "{why}");
}

#[test]
fn a_face_without_straight_corners_is_refused() {
    let mut faces = steps();
    faces[2].corners = None;
    let why = met(&faces, &square(12.0, 18.0, 1.0)).unwrap_err();
    assert!(why.contains("straight edges"), "{why}");
}

#[test]
fn an_open_chain_bounds_no_region() {
    let line = |a: [f64; 2], b: [f64; 2]| json!({"kind": "line", "start": {"u": a[0], "v": a[1]}, "end": {"u": b[0], "v": b[1]}});
    let mut curves = vec![line([0.0, 0.0], [4.0, 0.0]), line([4.0, 0.0], [0.0, 3.0])];
    assert_eq!(bounds(curves.iter()), None);
    curves.push(line([0.0, 3.0], [0.0, 0.0]));
    assert_eq!(
        bounds(curves.iter()).map(|points| hull(points).len()),
        Some(3)
    );
}
