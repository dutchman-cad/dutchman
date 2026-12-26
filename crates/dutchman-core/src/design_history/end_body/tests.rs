use super::*;

const UP: [f64; 3] = [0.0, 0.0, 1.0];
const DOWN: [f64; 3] = [0.0, 0.0, -1.0];

/// The plane through `z` on the Z axis that faces `normal`.
fn level(z: f64, normal: [f64; 3]) -> Value {
    json!({"kind": "plane", "origin": {"x": 0.0, "y": 0.0, "z": z},
        "normal": {"x": normal[0], "y": normal[1], "z": normal[2]},
        "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0}})
}

/// A cylinder along Y whose axis passes through `x`.
fn round(x: f64, radius: f64) -> Value {
    json!({"kind": "cylinder", "origin": {"x": x, "y": 0.0, "z": 0.0},
        "axis": {"x": 0.0, "y": 1.0, "z": 0.0},
        "ref_direction": {"x": 1.0, "y": 0.0, "z": 0.0}, "radius": radius})
}

fn face(id: &str, row: Value) -> EndFace {
    EndFace {
        id: id.to_owned(),
        carrier: carrier(&json!({"kind": "solved", "value": row})),
    }
}

fn copy(rows: &[Value], distance: f64) -> OffsetCopy {
    OffsetCopy {
        faces: rows.iter().map(carrier).collect(),
        distance,
    }
}

#[test]
fn a_flat_body_ends_at_its_own_plane_when_one_offset_makes_it() {
    // A face at z = 2 moved 3 mm lies at z = 5 or at z = -1.
    for z in [5.0, -1.0] {
        let body = [face("f", level(z, DOWN))];
        let End::Plane(plane) = end_of(&body, &[copy(&[level(2.0, UP)], 3.0)]).unwrap() else {
            panic!("a flat copy ends at its plane");
        };
        assert_eq!(plane.origin, [0.0, 0.0, z]);
    }
}

#[test]
fn a_body_that_no_offset_makes_is_refused() {
    let body = [face("f", level(6.0, UP))];
    let why = end_of(&body, &[copy(&[level(2.0, UP)], 3.0)]).unwrap_err();
    assert!(why.contains("no feature before it"), "{why}");
    let why = end_of(&body, &[]).unwrap_err();
    assert!(why.contains("no feature before it"), "{why}");
    // The same radius about another axis is not an offset.
    let body = [face("f", round(1.0, 13.0))];
    let why = end_of(&body, &[copy(&[round(0.0, 10.0)], 3.0)]).unwrap_err();
    assert!(why.contains("no feature before it"), "{why}");
}

#[test]
fn a_body_that_two_offsets_could_make_is_refused() {
    let body = [face("f", round(0.0, 13.0))];
    let copies = [
        copy(&[round(0.0, 10.0)], 3.0),
        copy(&[round(0.0, 15.0)], 2.0),
    ];
    let why = end_of(&body, &copies).unwrap_err();
    assert!(why.contains("more than one offset"), "{why}");
}

#[test]
fn a_free_form_body_is_refused() {
    let body = [face("f", json!({"kind": "nurbs"}))];
    let why = end_of(&body, &[copy(&[json!({"kind": "nurbs"})], 3.0)]).unwrap_err();
    assert!(why.contains("free-form"), "{why}");
}

#[test]
fn a_curved_copy_ends_at_its_offset_from_the_copied_face() {
    for radius in [13.0, 7.0] {
        let body = [face("f", round(0.0, radius))];
        let End::Offset { faces, distance } =
            end_of(&body, &[copy(&[round(0.0, 10.0)], -3.0)]).unwrap()
        else {
            panic!("a curved copy ends at an offset");
        };
        assert_eq!(distance, 3.0);
        assert_eq!(faces, [("f".to_owned(), round(0.0, 10.0))]);
    }
}

#[test]
fn a_stepped_copy_names_the_source_of_each_face() {
    let body = [face("low", level(5.0, UP)), face("high", level(9.0, UP))];
    let copies = [copy(&[level(6.0, UP), level(2.0, UP)], 3.0)];
    let End::Offset { faces, distance } = end_of(&body, &copies).unwrap() else {
        panic!("faces on two planes end at an offset");
    };
    assert_eq!(distance, 3.0);
    assert_eq!(
        faces,
        [
            ("low".to_owned(), level(2.0, UP)),
            ("high".to_owned(), level(6.0, UP)),
        ]
    );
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

#[test]
fn a_stated_place_goes_with_a_curved_body_and_not_with_a_flat_one() {
    let level_body =
        |ids: &[&str]| -> Vec<EndFace> { ids.iter().map(|id| face(id, level(5.0, UP))).collect() };
    let end =
        |body: &[EndFace], copies: &[OffsetCopy], far| rebuilt(end_of(body, copies).unwrap(), far);
    // One flat face, and two on one plane.
    for (body, source) in [
        (level_body(&["a"]), vec![level(2.0, UP)]),
        (
            level_body(&["a", "b"]),
            vec![level(2.0, UP), level(2.0, UP)],
        ),
    ] {
        let copies = [copy(&source, 3.0)];
        let plain = end(&body, &copies, None);
        assert_eq!(plain["kind"], "to_plane");
        for far in [true, false] {
            assert_eq!(end(&body, &copies, Some(far)), plain);
        }
    }
    let body = [face("f", round(0.0, 13.0))];
    let copies = [copy(&[round(0.0, 10.0)], 3.0)];
    let plain = end(&body, &copies, None);
    assert_eq!(plain["kind"], "to_offset_surface");
    assert!(plain["value"].get("far").is_none());
    for far in [true, false] {
        let mut placed = end(&body, &copies, Some(far));
        let stated = placed["value"].as_object_mut().unwrap().remove("far");
        assert_eq!(stated, Some(json!(far)));
        assert_eq!(placed, plain);
    }
}
