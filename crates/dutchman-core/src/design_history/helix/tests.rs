use super::*;
fn position(id: &str, side: &str) -> Value {
    json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}})
}
fn document(law: &str, hand: &str) -> Value {
    let delta = json!({"records":{},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
    json!({"design":{
        "scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[{"kind":"feature","value":"sketch-owner"},{"kind":"feature","value":"coil"}]}}],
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

#[test]
fn standalone_helix_names_missing_operands_and_never_becomes_a_solid() {
    let binder = Binder::new(&Value::Null);
    let mut curve_op = json!({"definition":{"kind":"helix","value":{}}});
    assert!(validate_curve(&curve_op, &binder)
        .unwrap_err()
        .contains("placement.resolved"));
    curve_op["definition"]["value"]["placement"] = document("pitch_height", "right")["design"]
        ["features"][1]["definition"]["operation"]["value"]["helix"]["placement"]
        .clone();
    assert!(validate_curve(&curve_op, &binder)
        .unwrap_err()
        .contains("start"));
    curve_op["definition"]["value"]["start"] = json!({"kind":"radius","radius":{"kind":"radius","value":{"kind":"literal","value":9.0}},"angle":{"kind":"literal","value":0.0}});
    assert!(validate_curve(&curve_op, &binder)
        .unwrap_err()
        .contains("law values"));
    curve_op["definition"]["value"]["shape"] = json!({"kind":"helix","value":{"law":{"kind":"pitch_turns","value":{"pitch":{"kind":"literal","value":3.0}}}}});
    assert!(validate_curve(&curve_op, &binder)
        .unwrap_err()
        .contains("turns is missing"));
    curve_op["definition"]["value"]["shape"]["value"]["law"]["value"]["turns"] =
        json!({"kind":"literal","value":2.0});
    assert!(validate_curve(&curve_op, &binder).is_ok());
    assert_eq!(curve(&curve_op).unwrap().0["kind"], "tree_node");
}

#[test]
fn a_helix_path_and_sweep_share_the_existing_coil_projection() {
    use super::super::tests::{feature_id, sketch_id, square_sketch};
    let mut doc = document("pitch_height", "right");
    let mut helix =
        doc["design"]["features"][1]["definition"]["operation"]["value"]["helix"].clone();
    helix["start"] = json!({"kind":"radius","radius":{"kind":"diameter","value":{"kind":"literal","value":16.0}},"angle":{"kind":"literal","value":std::f64::consts::FRAC_PI_2}});
    let (sketch, entities) = square_sketch(1, 1);
    doc["design"]["sketches"] = json!([sketch]);
    doc["design"]["sketch_entities"] = json!(entities);
    doc["design"]["features"] = json!([
        {"id":feature_id(1),"definition":{"operation":{"kind":"sketch","value":sketch_id(1)}}},
        {"id":feature_id(2),"definition":{"operation":{"kind":"curve","value":{"definition":{"kind":"helix","value":helix}}}}},
        {"id":feature_id(3),"definition":{"operation":{"kind":"sweep","value":{}}}}
    ]);
    doc["design"]["containers"][0]["value"]["members"] = json!([
        {"kind":"feature","value":feature_id(1)},
        {"kind":"feature","value":feature_id(2)},
        {"kind":"feature","value":feature_id(3)}]);
    let design = &doc["design"];
    let plan = Plan::new(design).unwrap();
    let sketches = Sketches::new(design);
    let binder = Binder::new(design);
    let mut operation = json!({"section":{"kind":"profile","at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch","value":sketch_id(1)}}]}},
        "path":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"feature_result","value":feature_id(2)}}]}},
        "output":{"body":{"kind":"solid"},"boolean":{"kind":"new_body"}},
        "controls":{},"guides":[],"limits":{},"native_options":{},"source_settings":{}});
    for boolean in [
        json!({"kind":"new_body"}),
        json!({"kind":"apply","op":{"kind":"cut"}}),
    ] {
        operation["output"]["boolean"] = boolean;
        let (row, dependencies) = sweep(&operation, &feature_id(3), &plan, &sketches, &binder)
            .unwrap()
            .unwrap();
        assert_eq!(row["kind"], "helical_sweep");
        assert_eq!(row["value"]["construction"]["pitch"], 5.0);
        assert_eq!(row["value"]["construction"]["turns"], 4.0);
        assert!(dependencies.contains(&feature_id(2)));
        assert!(
            row["value"]["construction"]["require_axis_plane"]["x"]
                .as_f64()
                .unwrap()
                .abs()
                < 1e-12
        );
        assert_eq!(row["value"]["construction"]["require_axis_plane"]["y"], 8.0);
    }
    operation["controls"]["twist"] = json!({"kind":"angle","value":{"kind":"literal","value":1.0}});
    assert!(sweep(&operation, &feature_id(3), &plan, &sketches, &binder)
        .unwrap()
        .unwrap_err()
        .contains("twist"));
    operation["controls"] = json!({});
    let profile = operation["section"].clone();
    operation["section"] = json!({"kind":"generated","shape":{"kind":"circle","value":{"diameter":{"kind":"literal","value":2.0}}}});
    assert!(sweep(&operation, &feature_id(3), &plan, &sketches, &binder)
        .unwrap()
        .unwrap_err()
        .contains("not a sketch profile"));
    operation["section"] = profile;
    operation["path"]["at"] = json!({"kind":"current"});
    assert!(sweep(&operation, &feature_id(3), &plan, &sketches, &binder).is_none());
}

#[test]
fn an_unused_unresolved_helix_is_reference_geometry() {
    let (row, dependencies) = curve(&json!({"definition":{"kind":"helix","value":{}}})).unwrap();
    assert_eq!(row["kind"], "tree_node");
    assert!(dependencies.is_empty());
}

#[test]
fn codec_start_radius_and_diameter_keep_the_angle_and_reject_missing_values() {
    use cadmpeg_ir::design::ops::swept::HelixStart;
    let binder = Binder::new(&Value::Null);
    for (tag, size) in [("radius", 8.0), ("diameter", 16.0)] {
        let start = json!({"kind":"radius","radius":{"kind":tag,"value":{"kind":"literal","value":size}},
            "angle":{"kind":"literal","value":std::f64::consts::FRAC_PI_2}});
        let _: HelixStart = serde_json::from_value(start.clone()).unwrap();
        let helix = json!({"start":start});
        assert_eq!(
            start_values(&helix, &binder).unwrap(),
            (8.0, std::f64::consts::FRAC_PI_2)
        );
        let mut missing = helix.clone();
        missing["start"].as_object_mut().unwrap().remove("radius");
        assert!(start_values(&missing, &binder)
            .unwrap_err()
            .contains("radius is missing"));
        missing = helix.clone();
        missing["start"].as_object_mut().unwrap().remove("angle");
        assert!(start_values(&missing, &binder)
            .unwrap_err()
            .contains("angle is missing"));
    }
}
