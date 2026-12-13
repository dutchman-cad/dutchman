#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::super::tests::{feature_id, sketch_id, square_sketch};
use super::*;

fn sheet(kind: &str, value: Value) -> Value {
    json!({"kind":{"kind":kind,"value":value},"native_options":{},"source_settings":{}})
}
fn design() -> Value {
    let (sketch, entities) = square_sketch(1, 1);
    json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[
            {"kind":"feature","value":feature_id(1)}, {"kind":"feature","value":feature_id(2)}]}}],
        "features":[{"id":feature_id(1),"definition":{"operation":{"kind":"sketch","value":sketch_id(1)}}},
            {"id":feature_id(2),"definition":{"operation":{"kind":"sheet_metal","value":sheet("flat_pattern",json!({}))}}}],
        "sketches":[sketch],"sketch_entities":entities})
}
fn run(value: Value) -> Result<(Value, Vec<String>), String> {
    let d = design();
    project(
        &value,
        &feature_id(2),
        &Plan::new(&d).unwrap(),
        &Sketches::new(&d),
        &Binder::new(&Value::Null),
    )
}
fn selection(target: Value) -> Value {
    json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":target}]}})
}
#[test]
fn wall_preserves_thickness_side_and_dependency() {
    let (row, dependencies) = run(sheet(
        "wall",
        json!({"profile":selection(json!({"kind":"sketch","value":sketch_id(1)})),
        "thickness":{"kind":"literal","value":1.25},"side":"against"}),
    ))
    .unwrap();
    assert_eq!(row["kind"], "sheet_metal_base_flange");
    assert_eq!(row["value"]["thickness"], 1.25);
    assert_eq!(row["value"]["side"], "reverse");
    assert_eq!(dependencies, vec![feature_id(1)]);
}
#[test]
fn symmetric_wall_reaches_the_writers_named_refusal() {
    let (row, _) = run(sheet(
        "wall",
        json!({
            "profile":selection(json!({"kind":"sketch","value":sketch_id(1)})),
            "thickness":{"kind":"literal","value":1.25}, "side":"symmetric"
        }),
    ))
    .unwrap();
    assert_eq!(row["value"]["side"], "symmetric");
}
#[test]
fn contour_preserves_entity_order_and_travel() {
    let mut profile =
        selection(json!({"kind":"sketch_entity","value":"test:design:sketch-entity#11"}));
    profile["picks"]["value"]
        .as_array_mut()
        .unwrap()
        .push(json!({"target":{"kind":"sketch_entity","value":"test:design:sketch-entity#10"}}));
    let (row, _) = run(sheet("contour_flange",json!({"profile":profile,
        "extent":{"kind":"between","start":{"kind":"at_origin"},"end":{"kind":"amount","value":{"kind":"literal","value":12.0}}},
        "thickness":{"kind":"one_side","value":{"value":{"kind":"literal","value":2.0},"side":{"kind":"right"}}},
        "bend":{"radius":{"kind":"literal","value":3.0},"radius_side":"inside"},"vertex_bends":[]}))).unwrap();
    assert_eq!(
        row["value"]["construction"]["profile"]["value"]["entities"],
        json!([
            "test:design:sketch-entity#11",
            "test:design:sketch-entity#10"
        ])
    );
    assert_eq!(
        row["value"]["construction"]["direction"],
        json!({"x":0.0,"y":0.0,"z":1.0})
    );
}
#[test]
fn flat_pattern_is_the_existing_noop() {
    assert_eq!(
        run(sheet("flat_pattern", json!({}))).unwrap().0["value"]["kind"],
        "FlatPattern"
    );
}
#[test]
fn unsupported_kinds_keep_the_existing_reasons() {
    for kind in ["unfold", "refold", "break_corner", "closed_corner", "hem"] {
        let reason = run(sheet(kind, json!({}))).unwrap_err();
        assert!(reason.contains(kind));
    }
}
#[test]
fn options_rules_and_fixed_flat_patterns_are_not_silently_dropped() {
    let mut value = sheet("flat_pattern", json!({}));
    value["native_options"] = json!({"synthetic:option":true});
    assert!(run(value).unwrap_err().contains("native_options"));
    // A rule is stated by reference; the projection does not resolve one yet.
    assert!(run(sheet(
        "wall",
        json!({"profile":selection(json!({"kind":"sketch","value":sketch_id(1)})), "rule":"r"})
    ))
    .unwrap_err()
    .contains("rule"));
    assert!(run(sheet(
        "flat_pattern",
        json!({"fixed":selection(json!({"kind":"face","value":"f"}))})
    ))
    .unwrap_err()
    .contains("fixed"));
}
#[test]
fn flange_uses_only_its_own_input_edges() {
    let d = design();
    let mut plan = Plan::new(&d).unwrap();
    plan.input_topologies
        .push(json!({"id":"before","input_of":feature_id(2),"edges":["e"]}));
    let value = sheet(
        "flange",
        json!({"edges":selection(json!({"kind":"edge","value":"e"})),
        "height":{"kind":"distance","value":{"kind":"literal","value":5.0}},
        "angle":{"kind":"literal","value":1.0},"width":{"kind":"full"},
        "bend":{"radius":{"kind":"literal","value":1.0},"radius_side":"inside"},
        "height_datum":"outer_sharp","position":"material_outside",
        "rule":{"thickness":{"kind":"literal","value":1.5},"bend_radius":{"kind":"literal","value":1.0}}}),
    );
    let row = project(
        &value,
        &feature_id(2),
        &plan,
        &Sketches::new(&d),
        &Binder::new(&Value::Null),
    )
    .unwrap()
    .0;
    assert_eq!(row["kind"], "sheet_metal_edge_flange");
    assert_eq!(row["value"]["thickness"], 1.5);
    assert_eq!(row["value"]["bend_radius"], 1.0);
    assert_eq!(row["value"]["edges"]["value"]["state"], "before");
    plan.input_topologies[0]["input_of"] = json!(feature_id(1));
    assert!(project(
        &value,
        &feature_id(2),
        &plan,
        &Sketches::new(&d),
        &Binder::new(&Value::Null)
    )
    .unwrap_err()
    .contains("input state"));
}

#[test]
fn resolved_flange_edges_still_require_historical_membership() {
    let d = design();
    let mut plan = Plan::new(&d).unwrap();
    plan.input_topologies
        .push(json!({"id":"before","input_of":feature_id(2),"edges":["edge"]}));
    let mut value = sheet(
        "flange",
        json!({"edges":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"feature_result","value":feature_id(1)},
        "resolved":[{"kind":"edge","value":"edge"}]}]}},"bend":{"radius_side":"inside"}}),
    );
    let project_row = |value: &Value| {
        project(
            value,
            &feature_id(2),
            &plan,
            &Sketches::new(&d),
            &Binder::new(&Value::Null),
        )
    };
    assert_eq!(
        project_row(&value).unwrap().0["value"]["edges"]["value"]["edges"],
        json!(["edge"])
    );
    value["kind"]["value"]["edges"]["picks"]["value"][0]["resolved"][0]["value"] =
        json!("final-edge");
    assert_eq!(
        project_row(&value).unwrap_err(),
        "its selected flange edge does not belong to its input body"
    );
    value["kind"]["value"]["edges"]["picks"]["value"][0]["resolved"][0]["kind"] = json!("face");
    assert!(project_row(&value).is_err());
}

#[test]
fn wall_rule_preserves_dimensions_and_refuses_unknown_fields() {
    let mut value = sheet(
        "wall",
        json!({"profile":selection(json!({"kind":"sketch","value":sketch_id(1)})),
        "rule":{"thickness":{"kind":"literal","value":1.5},"bend_radius":{"kind":"literal","value":2.5},"k_factor":{"kind":"literal","value":0.42}}}),
    );
    let row = run(value.clone()).unwrap().0;
    assert_eq!(row["value"]["thickness"], 1.5);
    assert_eq!(row["value"]["bend_radius"], 2.5);
    assert_eq!(row["value"]["neutral_factor"], 0.42);
    value["kind"]["value"]["rule"]["relief"] = json!("custom");
    let reason = run(value).unwrap_err();
    assert!(
        reason.contains("rule") && reason.contains("relief"),
        "{reason}"
    );
}

#[test]
fn negative_contour_travel_reverses_the_axis_and_keeps_the_distance() {
    let profile = selection(json!({"kind":"sketch_entity","value":"test:design:sketch-entity#11"}));
    let (row, _) = run(sheet("contour_flange",json!({"profile":profile,
        "extent":{"kind":"between","start":{"kind":"at_origin"},"end":{"kind":"amount","value":{"kind":"literal","value":-12.0}}},
        "thickness":{"kind":"one_side","value":{"value":{"kind":"literal","value":2.0},"side":{"kind":"right"}}},
        "bend":{"radius":{"kind":"literal","value":3.0},"radius_side":"inside"}}))).unwrap();
    assert_eq!(row["value"]["construction"]["direction"]["z"], -1.0);
    assert_eq!(
        row["value"]["construction"]["extent"]["side"]["termination"]["length"],
        12.0
    );
}

#[test]
fn referenced_rule_keeps_neutral_factor_and_checks_conflicts() {
    let mut d = design();
    d["sheet_metal_rules"] = json!([{
        "id":"test:design:sheet-metal-rule#1", "scope":"part",
        "thickness":{"kind":"literal","value":2.0},
        "bend":{"radius":{"kind":"literal","value":2.0},"radius_side":"inside"},
        "allowance":{"kind":"k_factor","value":{"kind":"literal","value":0.4}},
        "native_options":{},"source_settings":{}
    }]);
    let plan = Plan::new(&d).unwrap();
    let data = json!({"rule":"test:design:sheet-metal-rule#1"});
    let mut operands = json!({"thickness":2.0,"bend_radius":2.0});
    rule(&data, &mut operands, &plan).unwrap();
    assert_eq!(operands["neutral_factor"], 0.4);
    operands["thickness"] = json!(3.0);
    assert!(rule(&data, &mut operands, &plan)
        .unwrap_err()
        .contains("conflicts"));
    assert!(rule(
        &json!({"rule":"test:design:sheet-metal-rule#missing"}),
        &mut json!({}),
        &plan
    )
    .unwrap_err()
    .contains("not resolved"));
    d["sheet_metal_rules"][0]["allowance"]["kind"] = json!("bend_table");
    assert!(rule(&data, &mut json!({}), &Plan::new(&d).unwrap())
        .unwrap_err()
        .contains("not supported yet"));
}

#[test]
fn generated_flange_edge_targets_still_require_their_own_input_state() {
    let d = design();
    let mut plan = Plan::new(&d).unwrap();
    plan.input_topologies
        .push(json!({"id":"before","input_of":feature_id(2),"edges":["test:geometry:edge#edge-a","test:geometry:edge#edge-b"]}));
    let picks: Vec<_> = ["test:geometry:edge#edge-a", "test:geometry:edge#edge-b"]
        .iter()
        .enumerate()
        .map(|(index, edge)| {
            json!({
        "target":{"kind":"entity","value":{"kind":"generated","value":{
            "kind":"edge","feature":feature_id(1),"index":index}}},
        "resolved":[{"kind":"edge","value":edge}]})
        })
        .collect();
    let mut value = sheet(
        "flange",
        json!({"edges":{"at":{"kind":"input"},
        "picks":{"kind":"named","value":picks}},"bend":{"radius_side":"inside"}}),
    );
    let _: cadmpeg_ir::design::ops::sheet_metal::SheetMetal =
        serde_json::from_value(value.clone()).unwrap();
    let project_row = |value: &Value| {
        project(
            value,
            &feature_id(2),
            &plan,
            &Sketches::new(&d),
            &Binder::new(&Value::Null),
        )
    };
    assert_eq!(
        project_row(&value).unwrap().0["value"]["edges"]["value"]["edges"],
        json!(["test:geometry:edge#edge-a", "test:geometry:edge#edge-b"])
    );
    value["kind"]["value"]["edges"]["picks"]["value"][1]["resolved"][0]["value"] =
        json!("test:geometry:edge#final-edge");
    assert!(project_row(&value).unwrap_err().contains("do not belong"));
    value["kind"]["value"]["edges"]["picks"]["value"][1]["resolved"][0]["value"] =
        json!("test:geometry:edge#edge-a");
    assert!(project_row(&value).unwrap_err().contains("repeated"));
    value["kind"]["value"]["edges"]["picks"]["value"][1]["target"]["value"]["value"]["kind"] =
        json!("face");
    assert!(project_row(&value)
        .unwrap_err()
        .contains("whole named input edges"));
}

#[test]
fn attached_bends_preserve_the_explicit_plate_pair_and_own_input_edges() {
    let d = design();
    let mut plan = Plan::new(&d).unwrap();
    plan.input_topologies
        .push(json!({"id":"bend-input","input_of":feature_id(2),"edges":["test:geometry:edge#attachment"]}));
    for plate in [feature_id(1), feature_id(7)] {
        let value = sheet(
            "attached_bend",
            json!({"plate":plate,
            "attachment":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{
                "target":{"kind":"feature_result","value":plate},
                "resolved":[{"kind":"edge","value":"test:geometry:edge#attachment"}]}]}},
            "inside_radius":{"kind":"literal","value":2.0},
            "relief":{"form":"style_default","width":{"kind":"literal","value":1.0},"depth":{"kind":"literal","value":0.5},"minimum_remnant":{"kind":"literal","value":0.0},"seam_gap":{"kind":"literal","value":0.0}},
            "transition_form":"style_default","transition_radius":{"kind":"literal","value":0.0}}),
        );
        // Exercise the pinned wire type as well as the projection.
        let _: cadmpeg_ir::design::ops::sheet_metal::SheetMetal =
            serde_json::from_value(value.clone()).unwrap();
        let (row, _) = project(
            &value,
            &feature_id(2),
            &plan,
            &Sketches::new(&d),
            &Binder::new(&Value::Null),
        )
        .unwrap();
        assert_eq!(row["kind"], "sheet_metal_bend");
        assert_eq!(row["value"]["plate"], plate);
        assert_eq!(row["value"]["inside_radius"], 2.0);
        assert_eq!(row["value"]["attachment"]["value"]["state"], "bend-input");
        assert_eq!(
            row["value"]["attachment"]["value"]["edges"],
            json!(["test:geometry:edge#attachment"])
        );
        assert_eq!(row["value"]["relief"]["width"], 1.0);
        assert_eq!(row["value"]["transition"]["form"], "style_default");
        assert_eq!(row["value"]["transition"]["radius"], 0.0);
    }
}

#[test]
fn attached_plate_keeps_profile_side_and_sketch_dependency() {
    let d = design();
    let mut plan = Plan::new(&d).unwrap();
    plan.input_topologies
        .push(json!({"id":"plate-input","input_of":feature_id(2),"edges":["test:geometry:edge#attachment"]}));
    let value = sheet(
        "attached_plate",
        json!({
        "profile":selection(json!({"kind":"sketch","value":sketch_id(1)})),
        "thickness":{"kind":"literal","value":1.0}, "side":"along",
        "attachment":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"feature_result","value":feature_id(1)},
            "resolved":[{"kind":"edge","value":"test:geometry:edge#attachment"}]}]}}}),
    );
    let _: cadmpeg_ir::design::ops::sheet_metal::SheetMetal =
        serde_json::from_value(value.clone()).unwrap();
    let (row, dependencies) = project(
        &value,
        &feature_id(2),
        &plan,
        &Sketches::new(&d),
        &Binder::new(&Value::Null),
    )
    .unwrap();
    assert_eq!(row["kind"], "sheet_metal_attached_plate");
    assert_eq!(row["value"]["profile"]["value"], sketch_id(1));
    assert_eq!(row["value"]["side"], "forward");
    assert_eq!(
        row["value"]["attachment"]["value"]["edges"],
        json!(["test:geometry:edge#attachment"])
    );
    assert_eq!(dependencies, vec![feature_id(1)]);
    assert!(run(sheet("bend", json!({})))
        .unwrap_err()
        .contains("plate reference is missing"));
    plan.input_topologies[0]["input_of"] = json!(feature_id(1));
    assert!(project(
        &value,
        &feature_id(2),
        &plan,
        &Sketches::new(&d),
        &Binder::new(&Value::Null)
    )
    .unwrap_err()
    .contains("input state"));
}

#[test]
fn an_explicitly_unchanged_corner_reaches_the_writers_no_op() {
    let source = sheet("unchanged_corner", json!({"bend":feature_id(1)}));
    let _: cadmpeg_ir::design::feature::FeatureOperation =
        serde_json::from_value(json!({"kind":"sheet_metal","value":source})).unwrap();
    let (row, dependencies) = run(source).unwrap();
    assert_eq!(
        row,
        json!({"kind":"sheet_metal_corner","value":{
        "bend":feature_id(1),"effect":"unchanged"}})
    );
    assert!(dependencies.is_empty());
    assert!(run(sheet("unchanged_corner", json!({}))).is_err());
    assert!(run(sheet(
        "unchanged_corner",
        json!({"bend":feature_id(1),"relief":1.0})
    ))
    .is_err());
}

#[test]
fn wall_keeps_a_proven_region_boundary() {
    let mut d = design();
    let region = json!({"outer":(0..4).map(|k| json!({"entity":format!("test:design:sketch-entity#1{k}")})).collect::<Vec<_>>(),"holes":[]});
    let operation = sheet(
        "wall",
        json!({"profile":selection(json!({"kind":"sketch_region","value":{"sketch":sketch_id(1),"region":region}})),"thickness":{"kind":"literal","value":1.0}}),
    );
    d["features"][1]["definition"]["operation"]["value"] = operation.clone();
    let (row, dependencies) = project(
        &operation,
        &feature_id(2),
        &Plan::new(&d).unwrap(),
        &Sketches::new(&d),
        &Binder::new(&Value::Null),
    )
    .unwrap();
    assert_eq!(row["value"]["profile"]["kind"], "sketch_regions");
    assert_eq!(row["value"]["profile"]["value"]["regions"][0]["outer"], 0);
    assert_eq!(dependencies, vec![feature_id(1)]);
}

#[test]
fn wall_refuses_a_region_with_a_missing_carrier() {
    let profile = selection(
        json!({"kind":"sketch_region","value":{"sketch":sketch_id(1),"region":{"outer":[{"entity":"missing"}],"holes":[]}}}),
    );
    assert!(run(sheet("wall", json!({"profile":profile}))).is_err());
}

#[test]
fn contour_accepts_a_whole_open_sketch() {
    let mut d = design();
    d["sketch_entities"].as_array_mut().unwrap().truncate(2);
    let operation = sheet(
        "contour_flange",
        json!({
        "profile":selection(json!({"kind":"sketch","value":sketch_id(1)})),
        "extent":{"kind":"between","start":{"kind":"at_origin"},"end":{"kind":"amount","value":{"kind":"literal","value":8.0}}},
        "thickness":{"kind":"one_side","value":{"value":{"kind":"literal","value":1.0},"side":{"kind":"left"}}},
        "bend":{"radius":{"kind":"literal","value":2.0},"radius_side":"inside"}}),
    );
    let (row, deps) = project(
        &operation,
        &feature_id(2),
        &Plan::new(&d).unwrap(),
        &Sketches::new(&d),
        &Binder::new(&Value::Null),
    )
    .unwrap();
    assert_eq!(
        row["value"]["construction"]["profile"]["value"]["entities"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(deps, vec![feature_id(1)]);
}

#[test]
fn a_stored_states_own_sketch_can_feed_a_later_sheet() {
    let mut d = design();
    d["features"][0]["definition"]["operation"] = json!({"kind":"stored","value":{}});
    let operation = sheet(
        "wall",
        json!({"profile":selection(json!({"kind":"sketch","value":sketch_id(1)}))}),
    );
    d["features"][1]["definition"]["operation"]["value"] = operation.clone();
    let plan = Plan::new(&d).unwrap();
    let (_, deps) = project(
        &operation,
        &feature_id(2),
        &plan,
        &Sketches::new(&d),
        &Binder::new(&Value::Null),
    )
    .unwrap();
    assert_eq!(deps.len(), 1);
    assert_ne!(deps[0], feature_id(2));
}

#[test]
fn a_projected_curve_needs_its_own_solved_geometry() {
    let mut d = design();
    d["sketch_entities"][0]["definition"] = json!({"kind":"defined","value":{"form":{"kind":"projection"},"solved":{"kind":"line","value":{"start":{"u":0.0,"v":0.0},"end":{"u":10.0,"v":0.0}}}}});
    let operation = sheet(
        "wall",
        json!({"profile":selection(json!({"kind":"sketch","value":sketch_id(1)}))}),
    );
    assert!(project(
        &operation,
        &feature_id(2),
        &Plan::new(&d).unwrap(),
        &Sketches::new(&d),
        &Binder::new(&Value::Null)
    )
    .is_ok());
}
