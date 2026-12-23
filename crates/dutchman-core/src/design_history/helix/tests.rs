use super::*;
fn position(id: &str, side: &str) -> Value {
    json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}})
}
fn document(law: &str, hand: &str) -> Value {
    let delta = json!({"records":{},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
    json!({"design":{
        "scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"sketch-owner"},{"kind":"feature","value":"coil"}]}}],
        "sketches":[{"id":"test:model:sketch#s","owner":"sketch-owner"}],
        "features":[{"id":"sketch-owner","definition":{"operation":{"kind":"sketch"}}},
            {"id":"coil","name":"Helix","suppressed":false,"definition":{"operation":{"kind":"helical_sweep","value":{
                "section":{"kind":"profile","at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch","value":"test:model:sketch#s"}}]}},
                "helix":{"placement":{"inputs":[],"after":[],"resolved_in":{},"resolved":{"origin":{"x":0.0,"y":0.0,"z":0.0},"x_axis":{"x":1.0,"y":0.0,"z":0.0},"y_axis":{"x":0.0,"y":1.0,"z":0.0},"z_axis":{"x":0.0,"y":0.0,"z":1.0}}},
                    "shape":{"kind":"helix","value":{"law":{"kind":law,"value":{"pitch":{"kind":"literal","value":5.0},"height":{"kind":"literal","value":20.0}}}}},
                    "hand":{"kind":"literal","value":hand}},
                "output":{"boolean":{"kind":"new_body"}},"native_options":{},"source_settings":{}}}}}],
        "evaluations":[{"id":"in","scope":"part","status":"current","of":position("coil","before"),"content":{"base":{"kind":"empty"},"delta":delta}},
            {"id":"out","scope":"part","status":"current","of":position("coil","after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":delta}}]}})
}

fn operand(doc: &Value) -> Result<Value, String> {
    let design = &doc["design"];
    let sketches_rows: Vec<Value> = super::super::json::rows(design, "sketches")
        .cloned()
        .collect();
    let sketches = sketches_rows
        .iter()
        .filter_map(|r| Some((text(r, "id")?, r)))
        .collect();
    let earlier = BTreeMap::from([("sketch-owner", &design["features"][0])]);
    normalize(
        &design["features"][1]["definition"]["operation"]["value"],
        &sketches,
        &earlier,
        &Binder::new(design),
        None,
    )
}
#[test]
fn projects_source_operands_and_leaves_an_option_map_unread() {
    let doc = document("pitch_height", "left");
    let row = operand(&doc).unwrap();
    assert!(row.is_object());
    let mut doc = doc;
    doc["design"]["features"][1]["definition"]["operation"]["value"]["native_options"] =
        json!({"synthetic:unknown":{"kind":"bool","value":{"kind":"literal","value":true}}});
    let with_options = operand(&doc).unwrap();
    assert_eq!(with_options, row);
}

#[test]
fn recorded_dependencies_do_not_stop_a_helix() {
    let mut doc = document("pitch_height", "left");
    let plain = operand(&doc).unwrap();
    doc["design"]["features"][1]["definition"]["operation"]["value"]["source_settings"] =
        json!({"onshape:dependency_feature_ids":{"kind":"list","value":[]}});
    assert_eq!(operand(&doc).unwrap(), plain);
}

#[test]
fn source_settings_and_malformed_option_maps_stay_refused() {
    let mut doc = document("pitch_height", "left");
    let operation = &mut doc["design"]["features"][1]["definition"]["operation"]["value"];
    operation["source_settings"] =
        json!({"synthetic:unknown":{"kind":"bool","value":{"kind":"literal","value":true}}});
    assert_eq!(
        operand(&doc).unwrap_err(),
        "helix source_settings are not supported yet"
    );
    let mut doc = document("pitch_height", "left");
    doc["design"]["features"][1]["definition"]["operation"]["value"]["native_options"] = json!([]);
    assert!(operand(&doc).is_err());
}

#[test]
fn parameter_laws_keep_the_binding_as_well_as_the_resolved_number() {
    let mut doc = document("pitch_height", "right");
    doc["design"]["parameters"] = json!([{
        "id":"test:design:parameter#1", "name":"pitch",
        "kind":{"kind":"quantity","value":{"length":1,"mass":0,"angle":0,"time":0}},
        "unit":[{"symbol":"mm","power":1}],
        "value":{"kind":"number","value":5.0}
    }]);
    doc["design"]["features"][1]["definition"]["operation"]["value"]["helix"]["shape"]["value"]
        ["law"]["value"]["pitch"] = json!({"kind":"parameter","value":"test:design:parameter#1"});
    let design = &doc["design"];
    let sketches = BTreeMap::from([("test:model:sketch#s", &design["sketches"][0])]);
    let earlier = BTreeMap::from([("sketch-owner", &design["features"][0])]);
    let binder = Binder::new(design);
    let row = normalize(
        &design["features"][1]["definition"]["operation"]["value"],
        &sketches,
        &earlier,
        &binder,
        None,
    )
    .unwrap();
    assert_eq!(row["construction"]["pitch"], 5.0);
    assert_eq!(binder.take(), ["pitch"]);
}

#[test]
fn complete_region_and_entity_picks_share_the_profile_resolver() {
    let sketch = "test:model:sketch#s";
    let entity = "test:model:sketch-entity#circle";
    let mut doc = document("pitch_height", "right");
    doc["design"]["sketch_entities"] = json!([crate::design_history::tests::typed_region_carrier(
        sketch,
        entity,
        "circle",
        json!({"center":{"u":0.,"v":0.},"radius":3.}),
    )]);
    let region = json!({"kind":"sketch_region","value":{"sketch":sketch,
        "region":{"outer":[{"entity":entity}],"holes":[]}}});
    for target in [region, json!({"kind":"sketch_entity","value":entity})] {
        let selection =
            json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":target}]}});
        let sketches = Sketches::new(&doc["design"]);
        let selection = sketches.profile_selection(&selection, sketch).unwrap();
        let selected = sketches.selected(&selection, sketch);
        sketches
            .require_complete_profile(&selected, sketch)
            .unwrap();
    }
}

#[test]
fn incomplete_trimmed_duplicate_and_unresolved_loops_stay_refused() {
    let sketch = "test:model:sketch#s";
    let design = json!({"sketch_entities":[
        crate::design_history::tests::typed_region_carrier(sketch,
            "test:model:sketch-entity#a", "circle",
            json!({"center":{"u":0.,"v":0.},"radius":3.})),
        crate::design_history::tests::typed_region_carrier(sketch,
            "test:model:sketch-entity#b", "circle",
            json!({"center":{"u":10.,"v":0.},"radius":2.}))
    ]});
    let sketches = Sketches::new(&design);
    for regions in [
        json!([{"kind":"loops","outer":0,"holes":[]}]),
        json!([{"kind":"loops","outer":0,"holes":[0]}]),
        json!([{"kind":"loops","outer":null,"holes":[1]}]),
        json!([{"kind":"trimmed","outer_boundary":[],"hole_boundaries":[]}]),
        json!([{"kind":"unresolved","reason":"ambiguous boundary"}]),
    ] {
        assert!(sketches
            .require_complete_profile(
                &json!({"kind":"sketch_regions","value":{"sketch":sketch,"regions":regions}}),
                sketch,
            )
            .is_err());
    }
    sketches
        .require_complete_profile(
            &json!({"kind":"sketch_regions","value":{
        "sketch":sketch,"regions":[{"kind":"loops","outer":0,"holes":[1]}]}}),
            sketch,
        )
        .unwrap();
}

#[test]
fn unsupported_target_kinds_have_distinct_reasons() {
    for target in [
        json!({"kind":"native","value":{}}),
        json!({"kind":"feature","value":"test:model:feature#source"}),
        json!({"kind":"feature_result","value":"test:model:feature#source"}),
        json!({"kind":"sketch_frame","value":{"sketch":"test:model:sketch#s","entity":"origin"}}),
    ] {
        let mut doc = document("pitch_height", "right");
        doc["design"]["features"][1]["definition"]["operation"]["value"]["section"]["picks"]
            ["value"][0]["target"] = target.clone();
        let reason = operand(&doc).unwrap_err();
        assert!(
            reason.contains(target["kind"].as_str().unwrap()),
            "{reason}"
        );
    }
}

#[test]
fn resolved_region_keeps_earlier_sketch_and_suppression_guards() {
    let mut doc = document("pitch_height", "right");
    doc["design"]["features"][1]["definition"]["operation"]["value"]["section"]["picks"]["value"]
        [0]["target"] = json!({"kind":"sketch_region","value":{"sketch":"test:model:sketch#s",
            "region":{"outer":[],"holes":[]}}});
    let design = &doc["design"];
    let sketches = BTreeMap::from([("test:model:sketch#s", &design["sketches"][0])]);
    let operation = &design["features"][1]["definition"]["operation"]["value"];
    let earlier = BTreeMap::from([("sketch-owner", &design["features"][0])]);
    let binder = Binder::new(design);
    assert!(normalize(
        operation,
        &sketches,
        &earlier,
        &binder,
        Some("test:model:sketch#s")
    )
    .is_ok());
    assert!(normalize(
        operation,
        &sketches,
        &BTreeMap::new(),
        &binder,
        Some("test:model:sketch#s")
    )
    .is_err());
    let suppressed = json!({"suppressed":true});
    let earlier = BTreeMap::from([("sketch-owner", &suppressed)]);
    assert_eq!(
        normalize(
            operation,
            &sketches,
            &earlier,
            &binder,
            Some("test:model:sketch#s")
        )
        .unwrap_err(),
        "its helix profile is suppressed"
    );
}

/// The axis of the synthetic helix: off the origin and tilted. `RADIAL` is square to it.
const BASE: [f64; 3] = [10.0, -5.0, 2.0];
const AXIS: [f64; 3] = [0.0, 0.6, 0.8];
const RADIAL: [f64; 3] = [1.0, 0.0, 0.0];
const RADIUS: f64 = 6.0;

fn along(radial: f64, axial: f64) -> [f64; 3] {
    std::array::from_fn(|i| BASE[i] + radial * RADIAL[i] + axial * AXIS[i])
}

fn point(v: [f64; 3]) -> Value {
    json!({"x": v[0], "y": v[1], "z": v[2]})
}

fn helix_definition(law: &Value, hand: &str, start: [f64; 3]) -> Value {
    json!({
        "placement": {"inputs": [], "after": [], "resolved_in": {}, "resolved": {
            "origin": point(BASE), "x_axis": point(RADIAL),
            "y_axis": point([0.0, 0.8, -0.6]), "z_axis": point(AXIS)}},
        "start": {"kind": "point", "inputs": [], "after": [], "resolved_in": {},
            "resolved": point(start)},
        "shape": {"kind": "helix", "value": {"law": law}},
        "hand": {"kind": "literal", "value": hand}})
}

fn law(kind: &str, first: (&str, f64), second: (&str, f64)) -> Value {
    json!({"kind": kind, "value": {
        first.0: {"kind": "literal", "value": first.1},
        second.0: {"kind": "literal", "value": second.1}}})
}

/// A sketch holding a circle at `centre` (radial, axial) in a plane through the axis, the helix
/// curve, and the sweep of the circle along it.
fn history(helix: &Value, centre: [f64; 2]) -> (Vec<Value>, Vec<String>) {
    use crate::design_history::tests::{
        design_only, feature, feature_id, sketch_id, typed_region_carrier, whole_sketch,
    };
    let mut section = whole_sketch(1);
    section["kind"] = json!("profile");
    let sketch = json!({"id": sketch_id(1), "owner": feature_id(1), "name": "Profile",
        "plane": {"kind": "placed", "inputs": [], "after": [], "resolved_in": {}, "resolved": {
            "origin": point(BASE), "x_axis": point(RADIAL), "y_axis": point(AXIS),
            "z_axis": point([0.0, -0.8, 0.6])}},
        "solve": {"status": "current"}, "loops": [], "native_options": {}, "source_settings": {}});
    let circle = typed_region_carrier(
        &sketch_id(1),
        "test:design:sketch-entity#10",
        "circle",
        json!({"center": {"u": centre[0], "v": centre[1]}, "radius": 1.0}),
    );
    let ir = design_only(
        vec![
            feature(
                1,
                "Profile",
                json!({"kind": "sketch", "value": sketch_id(1)}),
            ),
            feature(
                2,
                "Path",
                json!({"kind": "curve", "value": {
                    "definition": {"kind": "helix", "value": helix},
                    "native_options": {}, "source_settings": {}}}),
            ),
            feature(
                3,
                "Thread",
                json!({"kind": "helical_sweep", "value": {
                    "section": section, "helix": helix,
                    "output": {"body": {"kind": "solid"}, "boolean": {"kind": "new_body"}},
                    "native_options": {}, "source_settings": {}}}),
            ),
        ],
        vec![(sketch, vec![circle])],
        None,
    );
    let mut report = crate::Report::default();
    let (rows, _) = super::super::project(&ir, &mut report).unwrap();
    let codes = report
        .losses()
        .iter()
        .filter_map(|loss| loss.code.clone())
        .collect();
    (rows["features"].as_array().unwrap().clone(), codes)
}

fn operation_of(row: &Value) -> &Value {
    &row["definition"]["value"]
}

#[test]
fn a_helix_curve_is_left_out_and_the_sweep_along_it_keeps_place_and_hand() {
    let laws = [
        law("pitch_turns", ("pitch", 7.0), ("turns", 3.0)),
        law("pitch_height", ("pitch", 7.0), ("height", 21.0)),
        law("height_turns", ("height", 21.0), ("turns", 3.0)),
    ];
    for (stated, (hand, left)) in laws
        .iter()
        .flat_map(|law| [("right", false), ("left", true)].map(|hand| (law, hand)))
    {
        let helix = helix_definition(stated, hand, along(RADIUS, 0.0));
        let (rows, codes) = history(&helix, [RADIUS, 0.0]);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(codes.contains(&"design-history/helix-curve-not-kept".to_owned()));
        let sweep = operation_of(&rows[1]);
        assert_eq!(sweep["kind"], "helical_sweep", "{sweep}");
        let construction = &sweep["value"]["construction"];
        assert_eq!(construction["axis_origin"], point(BASE));
        assert_eq!(construction["axis_direction"], point(AXIS));
        assert_eq!(construction["left_handed"], left);
        assert_eq!(construction["reversed"], false);
        assert_eq!(construction["pitch"], 7.0);
        assert_eq!(construction["turns"], 3.0);
        assert_eq!(construction["travel"]["height"], 21.0);
    }
}

#[test]
fn a_start_away_from_the_profile_is_refused() {
    let stated = law("pitch_turns", ("pitch", 7.0), ("turns", 3.0));
    let off_plane: [f64; 3] = [BASE[0], BASE[1] + 3.2, BASE[2] - 2.4];
    for (start, centre) in [
        // The point lies off the profile's plane.
        (off_plane, [RADIUS, 0.0]),
        // The profile is at a later turn, at the end, and across the axis.
        (along(RADIUS, 0.0), [RADIUS, 5.0]),
        (along(RADIUS, 0.0), [RADIUS, 21.0]),
        (along(RADIUS, 0.0), [-RADIUS, 0.0]),
    ] {
        let helix = helix_definition(&stated, "right", start);
        let (rows, _) = history(&helix, centre);
        let sweep = operation_of(&rows[1]);
        assert_eq!(sweep["kind"], "native", "{sweep}");
        let reason = sweep["value"]["projection_reason"].as_str().unwrap();
        assert!(reason.contains("start point"), "{reason}");
    }
}

/// A start on the placement's x axis turned by `angle` radians, at `size` as `form`.
fn start_by(form: &str, size: f64, angle: Option<f64>) -> Value {
    let mut start = json!({"kind": "radius",
        "radius": {"kind": form, "value": {"kind": "literal", "value": size}}});
    if let Some(angle) = angle {
        start["angle"] = json!({"kind": "literal", "value": angle});
    }
    start
}

#[test]
fn a_stated_start_angle_places_the_start_for_both_hands() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let stated = law("pitch_height", ("pitch", 7.0), ("height", 21.0));
    for (hand, left) in [("right", false), ("left", true)] {
        // The profile lies on the x axis at zero angle, and across the axis half a turn on.
        for (start, centre) in [
            (start_by("radius", RADIUS, Some(0.0)), RADIUS),
            (start_by("diameter", 2.0 * RADIUS, Some(PI)), -RADIUS),
        ] {
            let mut helix = helix_definition(&stated, hand, along(RADIUS, 0.0));
            helix["start"] = start;
            let (rows, _) = history(&helix, [centre, 0.0]);
            let sweep = operation_of(&rows[1]);
            assert_eq!(sweep["kind"], "helical_sweep", "{sweep}");
            assert_eq!(sweep["value"]["construction"]["left_handed"], left);
        }
        // A quarter turn puts the start off the profile's plane, half a turn across the axis.
        for angle in [FRAC_PI_2, PI] {
            let mut helix = helix_definition(&stated, hand, along(RADIUS, 0.0));
            helix["start"] = start_by("radius", RADIUS, Some(angle));
            let (rows, _) = history(&helix, [RADIUS, 0.0]);
            let sweep = operation_of(&rows[1]);
            assert_eq!(sweep["kind"], "native", "{sweep}");
            let reason = sweep["value"]["projection_reason"].as_str().unwrap();
            assert!(reason.contains("does not lie at its profile"), "{reason}");
        }
    }
}

#[test]
fn a_quarter_turn_start_follows_the_right_hand_rule() {
    let stated = law("pitch_turns", ("pitch", 7.0), ("turns", 3.0));
    let mut helix = helix_definition(&stated, "right", along(RADIUS, 0.0));
    helix["start"] = start_by("radius", RADIUS, Some(std::f64::consts::FRAC_PI_2));
    let design = json!({});
    let point = start_point(&helix, &Binder::new(&design)).unwrap();
    // AXIS x RADIAL = (0, 0.8, -0.6), six millimetres from BASE.
    for (got, want) in point.into_iter().zip([10.0, -0.2, -1.6]) {
        assert!((got - want).abs() < 1e-12, "{point:?}");
    }
}

#[test]
fn a_start_that_leaves_the_angle_open_is_refused() {
    let stated = law("pitch_turns", ("pitch", 7.0), ("turns", 3.0));
    let design = json!({});
    for (start, named) in [
        (start_by("radius", RADIUS, None), "states no start angle"),
        (json!({"kind": "circle"}), "is a circle"),
        (
            json!({"kind": "point", "resolved_in": {}}),
            "not a resolved point",
        ),
    ] {
        let mut helix = helix_definition(&stated, "right", along(RADIUS, 0.0));
        helix["start"] = start;
        let reason = start_point(&helix, &Binder::new(&design)).unwrap_err();
        assert!(reason.contains(named), "{reason}");
    }
}

#[test]
fn a_profile_at_the_end_of_a_short_helix_is_refused() {
    // A third of a turn rises 2 mm, less than half the pitch, so the end is near the start.
    let stated = law("pitch_height", ("pitch", 6.0), ("height", 2.0));
    let helix = helix_definition(&stated, "right", along(RADIUS, 0.0));
    let (rows, _) = history(&helix, [RADIUS, 2.0]);
    let sweep = operation_of(&rows[1]);
    assert_eq!(sweep["kind"], "native", "{sweep}");
    let reason = sweep["value"]["projection_reason"].as_str().unwrap();
    assert!(reason.contains("start point"), "{reason}");
}

#[test]
fn a_helix_without_a_hand_is_refused() {
    let mut doc = document("pitch_height", "right");
    doc["design"]["features"][1]["definition"]["operation"]["value"]["helix"]
        .as_object_mut()
        .unwrap()
        .remove("hand");
    let reason = operand(&doc).unwrap_err();
    assert!(reason.contains("left_handed"), "{reason}");
}
