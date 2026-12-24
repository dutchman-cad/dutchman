use super::*;

/// The profile plane of every case: 2 mm above the model origin, facing up.
const FRAME: Option<([f64; 3], [f64; 3])> = Some(([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]));

/// A plane 7 mm above the model origin. Its own normal points down, which must not matter.
fn plane() -> Value {
    json!({"origin":{"x":4.0,"y":5.0,"z":7.0},"normal":{"x":0.0,"y":0.0,"z":-1.0},
        "u_axis":{"x":1.0,"y":0.0,"z":0.0}})
}

fn design(order: [&str; 2]) -> Value {
    json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[
            {"kind":"feature","value":order[0]}, {"kind":"feature","value":order[1]}]}}],
        "features":[{"id":"datum","definition":{"operation":{"kind":"datum","value":{
            "element":{"kind":"plane","value":{"inputs":[],"after":[],"resolved_in":{},"resolved":{
                "origin":{"x":4.0,"y":5.0,"z":7.0},"normal":{"x":0.0,"y":0.0,"z":1.0},
                "x_axis":{"x":1.0,"y":0.0,"z":0.0}}}},
            "native_options":{},"source_settings":{}}}}},
            {"id":"block","definition":{"operation":{"kind":"extrude","value":{}}}}]})
}

fn on_datum() -> Value {
    json!({"at":{"kind":"input"},"picks":{"kind":"named",
        "value":[{"target":{"kind":"datum","value":{"feature":"datum"}}}]}})
}

#[test]
fn an_offset_from_a_start_plane_runs_along_the_stated_direction() {
    for (offset, reversed, height) in [
        (3.0, false, 10.0),
        (-3.0, false, 4.0),
        (3.0, true, 4.0),
        (-3.0, true, 10.0),
    ] {
        let moved = moved(&plane(), offset, FRAME, Some(reversed)).unwrap();
        assert_eq!(moved["origin"], json!({"x":4.0,"y":5.0,"z":height}));
        assert_eq!(moved["normal"], plane()["normal"]);
    }
}

#[test]
fn an_offset_without_a_known_direction_is_refused() {
    for (frame, reversed) in [(None, Some(false)), (FRAME, None)] {
        assert!(moved(&plane(), 3.0, frame, reversed)
            .unwrap_err()
            .contains("cannot be placed"));
        // Without an offset the plane needs no direction.
        assert_eq!(moved(&plane(), 0.0, frame, reversed).unwrap(), plane());
    }
    assert!(moved(&json!({}), 3.0, FRAME, Some(false)).is_err());
    assert!(moved(&plane(), f64::MAX, Some(([0.0; 3], [0.0; 3])), Some(false)).is_err());
}

#[test]
fn an_extrude_starts_at_an_earlier_datum_plane() {
    let design = design(["datum", "block"]);
    let plan = Plan::new(&design).unwrap();
    let start = origin(Some(&on_datum()), "block", &plan).unwrap();
    let plane = plane_of(&start).unwrap();
    assert_eq!(vector(&plane["origin"]), Some([4.0, 5.0, 7.0]));
    let operation = json!({"origin":{"kind":"faces","value":{"faces":on_datum()}}});
    assert!(link_note(&operation, "block", &plan)
        .unwrap()
        .contains("construction plane"));
}

#[test]
fn a_datum_plane_after_the_extrude_is_no_start() {
    let design = design(["block", "datum"]);
    let plan = Plan::new(&design).unwrap();
    assert!(origin(Some(&on_datum()), "block", &plan)
        .unwrap_err()
        .contains("does not come before"));
}

#[test]
fn the_opposite_of_a_dimension_keeps_its_parameter() {
    let bound = |kind: &str| json!({"kind":kind,"value":"lift"});
    assert_eq!(opposite(&bound("parameter"), 3.0), bound("negated"));
    assert_eq!(opposite(&bound("negated"), 3.0), bound("parameter"));
    let literal = |value: f64| json!({"kind":"literal","value":value});
    assert_eq!(opposite(&literal(-3.0), 3.0), literal(3.0));
}

#[test]
fn a_start_on_the_sketch_plane_has_no_link_to_report() {
    let design = design(["datum", "block"]);
    let plan = Plan::new(&design).unwrap();
    for origin in [
        json!({"kind":"profile_plane"}),
        json!({"kind":"offset","value":{"kind":"literal","value":3.0}}),
    ] {
        assert!(link_note(&json!({"origin":origin}), "block", &plan).is_none());
    }
}

fn to_vertex() -> Value {
    json!({"kind":"between","start":{"kind":"at_origin"},"end":{"kind":"to_point"}})
}

#[test]
fn a_vertex_is_measured_from_the_height_of_the_start() {
    // The profile plane is at 2 mm, with a normal that is not of unit length.
    let point = |start: Value| start_point(&start, &to_vertex(), [1.0, 1.0, 2.0], [0.0, 0.0, 4.0]);
    for (start, height) in [
        (json!({"kind":"profile_plane"}), 2.0),
        (json!({"kind":"offset_profile_plane","offset":3.0}), 5.0),
        (json!({"kind":"offset_profile_plane","offset":-3.0}), -1.0),
        (json!({"kind":"from_plane","plane":plane()}), 7.0),
    ] {
        assert_eq!(point(start).unwrap(), [1.0, 1.0, height]);
    }
}

#[test]
fn a_vertex_end_needs_a_start_at_one_known_height() {
    let mut slanted = plane();
    slanted["normal"] = json!({"x":0.6,"y":0.0,"z":0.8});
    for start in [
        json!({"kind":"from_plane","plane":slanted}),
        json!({"kind":"from_face","face":{"kind":"unresolved"},"offset":0.0}),
        json!({"kind":"offset_profile_plane"}),
    ] {
        assert!(start_point(&start, &to_vertex(), [0.0; 3], [0.0, 0.0, 1.0])
            .unwrap_err()
            .contains("ends at a vertex"));
    }
}

#[test]
fn a_symmetric_vertex_end_keeps_to_the_sketch_plane() {
    let span = json!({"kind":"symmetric","limit":{"kind":"to_point"}});
    let point = |start: Value| start_point(&start, &span, [0.0; 3], [0.0, 0.0, 1.0]);
    assert_eq!(point(json!({"kind":"profile_plane"})).unwrap(), [0.0; 3]);
    assert!(point(json!({"kind":"offset_profile_plane","offset":3.0}))
        .unwrap_err()
        .contains("both sides"));
}
