use super::*;

/// The termination of the plane `z = height + slope * x`.
fn plane(height: f64, slope: f64) -> Value {
    let length = slope.hypot(1.0);
    json!({"termination": {"kind": "to_plane", "plane": {
        "origin": {"x": 0.0, "y": 0.0, "z": height},
        "normal": {"x": -slope / length, "y": 0.0, "z": 1.0 / length},
        "u_axis": {"x": 1.0 / length, "y": 0.0, "z": slope / length}}}})
}

/// The origin of the plane of `side`, as SolidCraft takes a point.
fn origin(side: &Value) -> Value {
    json!(v3(side.pointer("/termination/plane/origin")))
}

fn base(forward: bool) -> Base {
    Base {
        normal: [0.0, 0.0, 1.0],
        forward,
        unfit: None,
    }
}

fn square() -> Option<Vec<V3>> {
    Some(vec![
        [2.0, 2.0, 0.0],
        [6.0, 2.0, 0.0],
        [6.0, 6.0, 0.0],
        [2.0, 6.0, 0.0],
    ])
}

fn mapped(extent_row: &Value, base: &Base) -> Result<Option<Map<String, Value>>, String> {
    ends(Some(extent_row), base, crate::SolidCraftVersion::V0_69_0)?
        .map(|ends| ends.extent(&square().unwrap_or_default()))
        .transpose()
}

fn between(first: Value, second: Value) -> Value {
    json!({"kind": "two_sided", "first": first, "second": second})
}

#[test]
fn two_slanted_planes_become_from_and_to_object_in_either_order() {
    for (first, second) in [
        (plane(9.0, -0.25), plane(1.0, 0.25)),
        (plane(1.0, 0.25), plane(9.0, -0.25)),
    ] {
        let out = mapped(&between(first.clone(), second.clone()), &base(true))
            .unwrap()
            .unwrap();
        assert_eq!(out["to"], origin(&first));
        assert_eq!(out["from"], origin(&second));
        assert_eq!(out["to_ref"]["type"], "plane");
        assert_eq!(out["from_ref"]["plane"]["type"], "custom");
    }
}

#[test]
fn planes_that_meet_at_the_profile_edge_are_kept_and_crossing_ones_are_refused() {
    // The planes meet at x = 2, the edge of the profile.
    let touching = between(plane(0.5, 0.75), plane(1.0, 0.5));
    assert!(mapped(&touching, &base(true)).unwrap().is_some());
    // These meet at x = 4, in the middle of it.
    let crossing = between(plane(0.0, 0.75), plane(1.0, 0.5));
    let why = mapped(&crossing, &base(true)).unwrap_err();
    assert!(why.contains("cross over the profile"), "{why}");
}

#[test]
fn one_slanted_plane_must_lie_along_the_extrude_side() {
    let extent = json!({"kind": "one_sided", "side": plane(5.0, 0.25)});
    let out = mapped(&extent, &base(true)).unwrap().unwrap();
    assert_eq!(out["direction"], "positive");
    assert!(!out.contains_key("from_ref"));
    let why = mapped(&extent, &base(false)).unwrap_err();
    assert!(why.contains("not along"), "{why}");
}

#[test]
fn parallel_planes_are_left_to_the_ordinary_mapping() {
    let extent = between(plane(5.0, 0.0), plane(1.0, 0.0));
    assert!(mapped(&extent, &base(true)).unwrap().is_none());
}

#[test]
fn only_a_slanted_plane_needs_an_axis_on_it() {
    let without_axis = |height: f64, slope: f64| {
        let mut side = plane(height, slope);
        side["termination"]["plane"]["u_axis"] = Value::Null;
        side
    };
    let one = |side: Value| json!({"kind": "one_sided", "side": side});
    assert_eq!(mapped(&one(without_axis(5.0, 0.0)), &base(true)), Ok(None));
    let level = between(without_axis(5.0, 0.0), without_axis(1.0, 0.0));
    assert_eq!(mapped(&level, &base(true)), Ok(None));
    for slanted in [
        one(without_axis(9.0, -0.25)),
        between(without_axis(5.0, 0.0), without_axis(9.0, -0.25)),
    ] {
        assert_eq!(
            mapped(&slanted, &base(true)),
            Err("its terminating plane axes are malformed".to_owned())
        );
    }
}

#[test]
fn an_arc_is_held_by_the_square_around_its_circle() {
    let rows = [
        json!({"geometry": {"kind": "arc", "center": {"u": 1.0, "v": 2.0}, "radius": 3.0,
            "start_angle": 0.0, "end_angle": 1.0}}),
        json!({"geometry": {"kind": "point", "position": {"u": 50.0, "v": 50.0}}}),
    ];
    let frame = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let points = outline(frame, &rows).unwrap();
    assert_eq!(points.len(), 4);
    assert!(points.contains(&[-2.0, -1.0, 0.0]) && points.contains(&[4.0, 5.0, 0.0]));
    let unknown = [json!({"geometry": {"kind": "parabola"}})];
    assert!(outline(frame, &unknown).is_none());
}

#[test]
fn an_offset_from_a_slanted_plane_is_refused_and_not_dropped() {
    let mut side = plane(5.0, 0.25);
    side["termination"]["offset"] = json!(0.0);
    let extent = json!({"kind": "one_sided", "side": side.clone()});
    assert!(mapped(&extent, &base(true)).unwrap().is_some());
    side["termination"]["offset"] = json!(2.0);
    let extent = json!({"kind": "one_sided", "side": side.clone()});
    let why = mapped(&extent, &base(true)).unwrap_err();
    assert!(why.contains("offset from an end plane"), "{why}");
    let extent = between(plane(9.0, -0.25), side);
    let why = mapped(&extent, &base(true)).unwrap_err();
    assert!(why.contains("offset from an end plane"), "{why}");
}
