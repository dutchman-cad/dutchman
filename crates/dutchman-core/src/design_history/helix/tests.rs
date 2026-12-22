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
fn cylindrical_taper_and_all_laws_keep_hand() {
    for law in ["pitch_height", "pitch_turns", "height_turns"] {
        let mut doc = document(law, "left");
        let shape = &mut doc["design"]["features"][1]["definition"]["operation"]["value"]["helix"]
            ["shape"]["value"];
        if law != "pitch_height" {
            shape["law"]["value"]["turns"] = json!({"kind":"literal","value":4.0});
            shape["law"]["value"]
                .as_object_mut()
                .unwrap()
                .remove(if law == "pitch_turns" {
                    "height"
                } else {
                    "pitch"
                });
        }
        shape["taper"] = json!({"kind":"angle","value":{"kind":"literal","value":0.0}});
        let row = operand(&doc).unwrap();
        assert_eq!(row["construction"]["cone_angle"], 0.0);
        assert_eq!(row["construction"]["left_handed"], true);
        assert_eq!(row["construction"]["pitch"], 5.0);
    }
}

#[test]
fn taper_parameter_is_reported_as_bound() {
    let mut doc = document("pitch_height", "right");
    doc["design"]["parameters"] = json!([{
        "id":"test:design:parameter#angle", "name":"cone",
        "kind":{"kind":"quantity","value":{"length":0,"mass":0,"angle":1,"time":0}},
        "value":{"kind":"number","value":0.0}
    }]);
    doc["design"]["features"][1]["definition"]["operation"]["value"]["helix"]["shape"]["value"]
        ["taper"] =
        json!({"kind":"angle","value":{"kind":"parameter","value":"test:design:parameter#angle"}});
    let design = &doc["design"];
    let binder = Binder::new(design);
    let sketches = BTreeMap::from([("test:model:sketch#s", &design["sketches"][0])]);
    let earlier = BTreeMap::from([("sketch-owner", &design["features"][0])]);
    normalize(
        &design["features"][1]["definition"]["operation"]["value"],
        &sketches,
        &earlier,
        &binder,
        None,
    )
    .unwrap();
    assert_eq!(binder.take(), ["cone"]);
}

#[test]
fn taper_is_refused_and_spiral_has_radial_travel() {
    for (taper, reason) in [
        (
            json!({"kind":"angle","value":{"kind":"literal","value":0.2}}),
            "non-zero",
        ),
        (json!({"kind":"angle","value":{"kind":"unread"}}), "unread"),
        (
            json!({"kind":"growth","value":{"kind":"literal","value":0.0}}),
            "kind growth",
        ),
    ] {
        let mut doc = document("pitch_height", "right");
        doc["design"]["features"][1]["definition"]["operation"]["value"]["helix"]["shape"]
            ["value"]["taper"] = taper;
        assert!(operand(&doc).unwrap_err().contains(reason));
    }
    let mut doc = document("pitch_height", "right");
    doc["design"]["features"][1]["definition"]["operation"]["value"]["helix"]["shape"] = json!({"kind":"spiral","value":{"law":{"kind":"pitch_turns","value":{
            "pitch":{"kind":"literal","value":5.0},"turns":{"kind":"literal","value":4.0}}}}});
    assert_eq!(
        operand(&doc).unwrap()["construction"]["travel"]["kind"],
        "radial"
    );
}

#[test]
fn flat_end_requires_off_and_zero() {
    let mut doc = document("pitch_height", "right");
    let path = "/design/features/1/definition/operation/value/native_options";
    *doc.pointer_mut(path).unwrap() =
        json!({"inventor:flat_end":{"kind":"bool","value":{"kind":"literal","value":false}}});
    assert!(operand(&doc).is_ok());
    doc.pointer_mut(path).unwrap()["inventor:flat_end"]["value"]["value"] = json!(true);
    assert!(operand(&doc).unwrap_err().contains("flat_end"));
    for key in [
        "flat_start_angle",
        "flat_end_angle",
        "start_transition_angle",
        "end_transition_angle",
    ] {
        *doc.pointer_mut(path).unwrap() =
            json!({key:{"kind":"angle","value":{"kind":"literal","value":0.0}}});
        assert!(operand(&doc).is_ok());
        doc.pointer_mut(path).unwrap()[key]["value"]["value"] = json!(0.1);
        assert!(operand(&doc).unwrap_err().contains(key));
    }
}

#[test]
fn first_solid_join_needs_no_earlier_body_and_a_readable_prefix() {
    let doc = document("pitch_height", "right");
    let output = json!({"body":{"kind":"solid"},"boolean":{"kind":"apply","op":{"kind":"join"},
        "targets":{"kind":"selected","at":{"kind":"input"},"picks":{"kind":"unread"}}}});
    let mut plan = Plan::new(&doc["design"]).unwrap();
    // Without a stored input state, the timeline alone proves that no body comes before.
    plan.input_topologies.clear();
    assert_eq!(
        super::super::ops::scoped_op(&output, "coil", &plan).unwrap(),
        "new_body"
    );
    for operation in ["extrude", "unread", "import"] {
        let mut plan = Plan::new(&doc["design"]).unwrap();
        plan.input_topologies.clear();
        plan.features.insert(
            "sketch-owner".into(),
            json!({"definition":{"operation":{"kind":operation}}}),
        );
        assert!(super::super::ops::scoped_op(&output, "coil", &plan).is_err());
    }
    plan.input_topologies = vec![json!({"input_of":"coil","bodies":[]})];
    assert_eq!(
        super::super::ops::scoped_op(&output, "coil", &plan).unwrap(),
        "new_body"
    );
    plan.input_topologies[0]["bodies"] = json!(["body"]);
    assert_eq!(
        super::super::ops::scoped_op(&output, "coil", &plan).unwrap(),
        "join"
    );
    plan.input_topologies[0]["bodies"] = json!(["body", "other"]);
    assert!(super::super::ops::scoped_op(&output, "coil", &plan).is_err());
    plan.input_topologies[0]["bodies"] = json!([]);
    for operation in ["extrude", "unread", "import"] {
        plan.features.insert(
            "sketch-owner".into(),
            json!({"definition":{"operation":{"kind":operation}}}),
        );
        assert!(super::super::ops::scoped_op(&output, "coil", &plan).is_err());
    }
    for op in ["cut", "intersect"] {
        let mut output = output.clone();
        output["boolean"]["op"]["kind"] = json!(op);
        assert!(super::super::ops::scoped_op(&output, "coil", &plan).is_err());
    }
}
