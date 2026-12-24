use super::super::extrude_selected;
use super::*;

/// The profile plane of every case: 2 mm above the model origin, facing up.
const FRAME: Option<([f64; 3], [f64; 3])> = Some(([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]));

fn tilted_plane(z: f64, normal: [f64; 3]) -> Value {
    json!({"kind":"to_plane","value":{"inputs":[],"after":[],"resolved_in":{},"resolved":{
        "origin":{"x":7.0,"y":-4.0,"z":z},
        "normal":{"x":normal[0],"y":normal[1],"z":normal[2]},
        "x_axis":{"x":1.0,"y":0.0,"z":0.0}}}})
}

/// A plane at height `z` in the model. Its own normal points down, which must not matter.
fn plane(z: f64) -> Value {
    tilted_plane(z, [0.0, 0.0, -1.0])
}

fn point(z: f64) -> Value {
    json!({"kind":"to_point","value":{"inputs":[{
        "role":{"subject":"whole","relation":{"kind":"coincident"}},
        "reference":{"kind":"picks","value":{"at":{"kind":"input"},
            "picks":{"kind":"named","value":[{"target":{"kind":"native"},
                "witness":{"point":{"x":3.0,"y":5.0,"z":z},"curves":[]}}]}}}
    }],"after":[],"resolved_in":{}}})
}

fn amount(value: f64) -> Value {
    json!({"kind":"amount","value":{"kind":"literal","value":value}})
}

fn between(start: Value, end: Value) -> Value {
    json!({"kind":"between","start":start,"end":end})
}

fn extrusion(span: Value) -> Value {
    json!({"origin":{"kind":"profile_plane"},"span":span})
}

fn no_face(_: &Value) -> Result<Value, String> {
    Err("not a face".into())
}

fn fix(operation: &Value, reversed: bool) -> Result<Option<Fixed>, String> {
    let design = json!({});
    fix_ends(
        operation,
        FRAME,
        Some(reversed),
        &Binder::new(&design),
        no_face,
    )
}

fn refusal(span: Value, reversed: bool) -> String {
    match fix(&extrusion(span), reversed) {
        Ok(_) => panic!("the span was not refused"),
        Err(why) => why,
    }
}

fn blind(length: f64) -> Value {
    json!({"termination":{"kind":"blind","length":length}})
}

/// The extent of a fixed span, and whether the sweep turns against the stated direction.
fn extent(span: Value, reversed: bool) -> (Value, bool) {
    let fixed = fix(&extrusion(span), reversed).unwrap().unwrap();
    assert_eq!(fixed.operation["origin"], json!({"kind":"profile_plane"}));
    let design = json!({});
    extrude_selected(&fixed.operation["span"], &Binder::new(&design), no_face).unwrap()
}

#[test]
fn both_ends_on_one_side_become_the_slab_between_them() {
    // The profile is at 2 mm. Ends at 5 and 10 mm are 3 and 8 mm ahead of it, and ends at
    // -6 and -1 mm are 8 and 3 mm behind it. Each slab is 5 mm thick.
    let ahead = json!({"kind":"two_sided","first":blind(8.0),"second":blind(-3.0)});
    for (start, end) in [
        (plane(5.0), plane(10.0)),
        (plane(5.0), point(10.0)),
        (point(5.0), plane(10.0)),
        (point(5.0), point(10.0)),
        (amount(-3.0), plane(10.0)),
        (amount(-3.0), point(10.0)),
    ] {
        assert_eq!(extent(between(start, end), false), (ahead.clone(), false));
    }
    let behind = json!({"kind":"two_sided","first":blind(8.0),"second":blind(-3.0)});
    for (start, end) in [
        (plane(-6.0), plane(-1.0)),
        (point(-6.0), plane(-1.0)),
        (amount(8.0), plane(-1.0)),
        (amount(8.0), point(-1.0)),
        (plane(-6.0), amount(-3.0)),
    ] {
        assert_eq!(extent(between(start, end), false), (behind.clone(), true));
    }
    // Against the normal, the same places are ahead of the sketch.
    assert_eq!(
        extent(between(plane(-1.0), plane(-6.0)), true),
        (ahead, false)
    );
}

#[test]
fn an_end_on_the_sketch_plane_leaves_one_side() {
    let (row, against) = extent(between(plane(2.0), amount(8.0)), false);
    assert_eq!(row, json!({"kind":"one_sided","side":blind(8.0)}));
    assert!(!against);
    let (row, against) = extent(between(amount(8.0), point(2.0)), false);
    assert_eq!(row, json!({"kind":"one_sided","side":blind(8.0)}));
    assert!(against);
    // The other plane stays a plane end, as in any one-sided extrusion.
    let fixed = fix(&extrusion(between(plane(2.0), plane(10.0))), false)
        .unwrap()
        .unwrap();
    assert_eq!(
        fixed.operation["span"],
        between(json!({"kind":"at_origin"}), plane(10.0))
    );
    assert!(fixed.plane && !fixed.vertex);
}

#[test]
fn an_open_end_starts_at_the_stored_position() {
    let face = json!({"kind":"to_geometry","value":{"target":{"face":"synthetic"}}});
    let origin = json!({"kind":"at_origin"});
    for open in [
        json!({"kind":"through_all"}),
        json!({"kind":"next"}),
        face.clone(),
    ] {
        for (start, end, offset, span) in [
            (
                plane(5.0),
                open.clone(),
                3.0,
                between(origin.clone(), open.clone()),
            ),
            (
                open.clone(),
                point(-1.0),
                -3.0,
                between(open.clone(), origin.clone()),
            ),
        ] {
            let fixed = fix(&extrusion(between(start, end)), false)
                .unwrap()
                .unwrap();
            assert_eq!(fixed.operation["span"], span);
            assert_eq!(
                fixed.operation["origin"],
                json!({"kind":"offset","value":{"kind":"literal","value":offset}})
            );
        }
    }
    // On the sketch plane there is nothing to offset.
    let fixed = fix(&extrusion(between(plane(2.0), face.clone())), false)
        .unwrap()
        .unwrap();
    assert_eq!(fixed.operation, extrusion(between(origin, face)));
}

#[test]
fn ends_on_opposite_sides_keep_the_ordinary_projection() {
    let all = json!({"kind":"through_all"});
    let origin = json!({"kind":"at_origin"});
    for span in [
        between(plane(-1.0), plane(10.0)),
        between(point(-1.0), plane(10.0)),
        between(amount(4.0), plane(10.0)),
        between(plane(-1.0), all.clone()),
        between(all, point(10.0)),
        between(origin.clone(), plane(10.0)),
        between(origin.clone(), plane(-1.0)),
        between(plane(-1.0), origin),
        between(amount(4.0), amount(-1.0)),
    ] {
        assert!(fix(&extrusion(span), false).unwrap().is_none());
    }
}

#[test]
fn a_stated_amount_keeps_its_parameter() {
    let design = json!({"parameters":[{"id":"depth-id","name":"depth",
        "kind":{"kind":"quantity","value":{"length":1,"mass":0,"angle":0,"time":0}},
        "value":{"kind":"number","value":8.0}}]});
    let binder = Binder::new(&design);
    let bound = json!({"kind":"amount","value":{"kind":"parameter","value":"depth-id"}});
    for (end, against) in [(plane(2.0), 0.0), (plane(-1.0), -3.0)] {
        let operation = extrusion(between(bound.clone(), end));
        let fixed = fix_ends(&operation, FRAME, Some(false), &binder, no_face)
            .unwrap()
            .unwrap();
        assert_eq!(fixed.operation["span"]["start"], bound);
        binder.take();
        let (row, turned) = extrude_selected(&fixed.operation["span"], &binder, no_face).unwrap();
        assert!(turned);
        let first = if against == 0.0 { "side" } else { "first" };
        assert_eq!(row[first], blind(8.0));
        assert_eq!(binder.take(), vec!["depth"]);
    }
}

#[test]
fn spans_without_a_usable_length_say_why() {
    for (start, end) in [
        (plane(5.0), plane(5.0)),
        (plane(2.0), point(2.0)),
        (amount(-3.0), plane(5.0)),
    ] {
        let why = refusal(between(start, end), false);
        assert!(why.contains("has no length"), "{why}");
    }
    let why = refusal(between(plane(5.0), plane(-1.0)), false);
    assert!(why.contains("its end is behind it"), "{why}");
}

#[test]
fn tilted_planes_other_starts_and_tapers_are_left_alone() {
    let span = between(tilted_plane(5.0, [0.0, 0.6, 0.8]), plane(10.0));
    assert!(fix(&extrusion(span), false).unwrap().is_none());
    let mut offset = extrusion(between(plane(5.0), plane(10.0)));
    offset["origin"] = amount(1.0);
    offset["origin"]["kind"] = json!("offset");
    assert!(fix(&offset, false).unwrap().is_none());
    let mut tapered = extrusion(between(plane(5.0), plane(10.0)));
    tapered["draft"] = json!({"neutral":"origin"});
    assert!(fix(&tapered, false).unwrap().is_none());
    let mut configured = between(plane(5.0), plane(10.0));
    configured["start"]["value"]["resolved_in"] = json!({"test:design:configuration#1":
        configured["start"]["value"]["resolved"]});
    assert!(fix(&extrusion(configured), false).unwrap().is_none());
}

#[test]
fn a_symmetric_plane_limit_is_the_length_of_each_side() {
    // 6 mm ahead or behind: 12 mm in all.
    for (z, reversed) in [(8.0, false), (8.0, true), (-4.0, false), (-4.0, true)] {
        let span = json!({"kind":"symmetric","limit":plane(z)});
        assert_eq!(
            extent(span, reversed),
            (json!({"kind":"symmetric","side":blind(12.0)}), false)
        );
    }
}

#[test]
fn symmetric_plane_limits_that_give_no_length_are_refused() {
    let symmetric = |limit: Value| json!({"kind":"symmetric","limit":limit});
    let mut total = symmetric(plane(8.0));
    total["measure"] = json!("total");
    let mut unplaced = symmetric(plane(8.0));
    unplaced["limit"]["value"]
        .as_object_mut()
        .unwrap()
        .remove("resolved");
    for (span, words) in [
        (symmetric(plane(2.0)), "lies on the sketch plane"),
        (
            symmetric(tilted_plane(8.0, [0.0, 0.6, 0.8])),
            "not parallel to its sketch",
        ),
        (total, "not stated as the end of one side"),
        (unplaced, "no stored position"),
    ] {
        let why = refusal(span, false);
        assert!(why.contains(words), "{why}");
    }
    let mut tapered = extrusion(symmetric(plane(8.0)));
    tapered["draft"] = json!({"neutral":"origin"});
    assert!(fix(&tapered, false).is_err_and(|why| why.contains("taper")));
}

#[test]
fn a_symmetric_span_through_all_runs_through_all_on_both_sides() {
    let (row, against) = extent(
        json!({"kind":"symmetric","limit":{"kind":"through_all"}}),
        false,
    );
    assert_eq!(
        row,
        json!({"kind":"symmetric","side":{"termination":{"kind":"through_all"}}})
    );
    assert!(!against);
}

#[test]
fn an_offset_start_before_an_open_end_moves_the_start() {
    // A negative amount at the start lies ahead of the sketch, on the side of the open end.
    let origin = json!({"kind":"at_origin"});
    let face = json!({"kind":"to_geometry","value":{"target":{"face":"synthetic"}}});
    for open in [json!({"kind":"through_all"}), face] {
        for (start, end, offset, span) in [
            (
                amount(-3.0),
                open.clone(),
                3.0,
                between(origin.clone(), open.clone()),
            ),
            (
                open.clone(),
                amount(-3.0),
                -3.0,
                between(open.clone(), origin.clone()),
            ),
        ] {
            for reversed in [false, true] {
                let operation = extrusion(between(start.clone(), end.clone()));
                let fixed = fix(&operation, reversed).unwrap().unwrap();
                assert_eq!(fixed.operation["span"], span);
                assert_eq!(
                    fixed.operation["origin"],
                    json!({"kind":"offset","value":{"kind":"literal","value":offset}})
                );
                assert!(!fixed.plane && !fixed.vertex);
            }
        }
        // An amount on the other side of the sketch stays a second side.
        let both = extrusion(between(amount(3.0), open.clone()));
        assert!(fix(&both, false).unwrap().is_none());
        // A taper keeps its size at the sketch, so its start is left alone.
        let mut tapered = extrusion(between(amount(-3.0), open));
        tapered["draft"] = json!({"neutral":"origin"});
        assert!(fix(&tapered, false).unwrap().is_none());
    }
}

#[test]
fn an_offset_start_before_an_open_end_keeps_its_parameter() {
    let design = json!({"parameters":[{"id":"lift-id","name":"lift",
        "kind":{"kind":"quantity","value":{"length":1,"mass":0,"angle":0,"time":0}},
        "value":{"kind":"number","value":3.0}}]});
    let binder = Binder::new(&design);
    let operation = extrusion(between(
        json!({"kind":"amount","value":{"kind":"negated","value":"lift-id"}}),
        json!({"kind":"through_all"}),
    ));
    let fixed = fix_ends(&operation, FRAME, Some(false), &binder, no_face)
        .unwrap()
        .unwrap();
    assert_eq!(
        fixed.operation["origin"],
        json!({"kind":"offset","value":{"kind":"parameter","value":"lift-id"}})
    );
}
