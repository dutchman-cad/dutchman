use super::*;

/// The plane through `z` on the Z axis that faces `normal`.
fn level(z: f64, normal: [f64; 3]) -> Flat {
    Flat {
        origin: [0.0, 0.0, z],
        normal,
        x_axis: [1.0, 0.0, 0.0],
    }
}

const UP: [f64; 3] = [0.0, 0.0, 1.0];

fn copy(z: f64, distance: f64) -> OffsetCopy {
    OffsetCopy {
        faces: vec![Some(level(z, UP))],
        distance,
    }
}

#[test]
fn a_flat_body_ends_at_its_own_plane_when_one_offset_makes_it() {
    // A face at z = 2 moved 3 mm lies at z = 5 or at z = -1.
    for z in [5.0, -1.0] {
        let plane = plane_of(&[Some(level(z, [0.0, 0.0, -1.0]))], &[copy(2.0, 3.0)]).unwrap();
        assert_eq!(plane.origin, [0.0, 0.0, z]);
    }
}

#[test]
fn a_flat_body_that_no_offset_makes_is_refused() {
    let body = [Some(level(6.0, UP))];
    let why = plane_of(&body, &[copy(2.0, 3.0)]).unwrap_err();
    assert!(why.contains("no feature before it"), "{why}");
    let why = plane_of(&body, &[]).unwrap_err();
    assert!(why.contains("no feature before it"), "{why}");
}

#[test]
fn a_body_that_two_offsets_could_make_is_refused() {
    let why = plane_of(&[Some(level(5.0, UP))], &[copy(2.0, 3.0), copy(7.0, 2.0)]).unwrap_err();
    assert!(why.contains("more than one offset"), "{why}");
}

#[test]
fn a_curved_or_stepped_body_is_refused() {
    let why = plane_of(&[Some(level(5.0, UP)), None], &[copy(2.0, 3.0)]).unwrap_err();
    assert!(why.contains("curved faces"), "{why}");
    let why = plane_of(
        &[Some(level(5.0, UP)), Some(level(6.0, UP))],
        &[copy(2.0, 3.0)],
    )
    .unwrap_err();
    assert!(why.contains("several planes"), "{why}");
}

#[test]
fn only_a_whole_body_pick_is_read_as_a_body_end() {
    let pick = |resolved: Value| {
        json!({"kind": "to_geometry", "value": {"target": {"at": {"kind": "current"},
            "picks": {"kind": "named", "value": [{"resolved": resolved}]}}}})
    };
    let body = pick(json!([{"kind": "body", "value": "b"}]));
    assert_eq!(picked_body(&body), Some("b"));
    assert_eq!(
        picked_body(&pick(json!([{"kind": "face", "value": "f"}]))),
        None
    );
}
