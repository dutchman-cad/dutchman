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
        corners: None,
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

/// A design with one sheet body of the given faces, and the plan of one offset step of `rows`.
fn built_from(sheet: &[Value], rows: &[Value], distance: f64) -> BTreeMap<String, Value> {
    let copy = [copy(rows, distance)];
    let body: Vec<EndFace> = sheet
        .iter()
        .enumerate()
        .map(|(index, row)| face(&format!("f{index}"), row.clone()))
        .collect();
    offset_rows(&[("o", &copy[0])], &[("b", true, body)])
}

#[test]
fn an_offset_that_makes_one_stored_sheet_is_built_with_its_side() {
    let built = built_from(&[round(0.0, 7.0)], &[round(0.0, 10.0)], -3.0);
    assert_eq!(
        built.get("o"),
        Some(&json!({"body": "b", "hidden": true, "distance": -3.0,
                "faces": [{"face": "f0", "source": round(0.0, 10.0)}]}))
    );
}

#[test]
fn an_offset_that_no_stored_sheet_shows_is_not_built() {
    assert!(built_from(&[round(0.0, 7.0)], &[round(0.0, 10.0)], 2.0).is_empty());
}

#[test]
fn a_copy_of_a_construction_surface_is_not_built() {
    let second = [copy(&[round(0.0, 10.0)], 3.0)];
    let sheets = [
        ("source", false, vec![face("s", round(0.0, 10.0))]),
        ("made", false, vec![face("m", round(0.0, 13.0))]),
    ];
    assert!(offset_rows(&[("o", &second[0])], &sheets).is_empty());
}

#[test]
fn two_offsets_that_claim_one_sheet_are_not_built() {
    let copies = [
        copy(&[round(0.0, 10.0)], 3.0),
        copy(&[round(0.0, 15.0)], -2.0),
    ];
    let sheets = [("b", false, vec![face("f", round(0.0, 13.0))])];
    let rows = offset_rows(&[("o", &copies[0]), ("p", &copies[1])], &sheets);
    assert!(rows.is_empty(), "{rows:?}");
}

#[test]
fn the_farthest_place_of_a_curved_end_body_is_refused() {
    let offset = || {
        let body = [face("f", round(0.0, 13.0))];
        end_of(&body, &[copy(&[round(0.0, 10.0)], 3.0)]).unwrap()
    };
    let why = rebuilt(offset(), Some(true)).unwrap_err();
    assert!(why.contains("farthest place"), "{why}");
    let (limit, note) = rebuilt(offset(), Some(false)).unwrap();
    assert_eq!(note, None);
    assert_eq!(limit["value"]["far"], false);
    assert!(rebuilt(offset(), None).unwrap().0["value"]
        .get("far")
        .is_none());
}

#[test]
fn a_flat_end_body_is_met_at_one_place() {
    let flat = || {
        let body = [face("f", level(5.0, DOWN))];
        end_of(&body, &[copy(&[level(2.0, UP)], 3.0)]).unwrap()
    };
    let unstated = rebuilt(flat(), None).unwrap();
    for far in [false, true] {
        assert_eq!(rebuilt(flat(), Some(far)).unwrap(), unstated);
    }
}
