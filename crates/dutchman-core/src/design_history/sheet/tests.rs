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
    // A radius of 0 the flange states itself is no reason to use its rule's.
    let mut sharp = value.clone();
    sharp["kind"]["value"]["bend"] = json!({"radius_side":"inside"});
    sharp["native_options"]["f3d:bend_radius"] =
        json!({"kind":"length","value":{"kind":"parameter","value":"test:design:parameter#1"}});
    let refused = project(
        &sharp,
        &feature_id(2),
        &plan,
        &Sketches::new(&d),
        &Binder::new(&Value::Null),
    );
    assert!(refused.unwrap_err().contains("sharp bend"));
    // The flip has no typed field: without it, the wall would start at the wrong sheet face.
    let mut flipped = value.clone();
    flipped["native_options"]["f3d:flange_flipped"] =
        json!({"kind":"bool","value":{"kind":"literal","value":true}});
    let refused = project(
        &flipped,
        &feature_id(2),
        &plan,
        &Sketches::new(&d),
        &Binder::new(&Value::Null),
    );
    assert!(refused.unwrap_err().contains("flipped"));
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
    rule(&data, &mut operands, &plan, &Binder::new(&d)).unwrap();
    assert_eq!(operands["neutral_factor"], 0.4);
    // The operation's own radius is used in place of the rule's.
    let mut own = json!({"thickness":2.0,"bend_radius":5.0});
    rule(&data, &mut own, &plan, &Binder::new(&d)).unwrap();
    assert_eq!(own["bend_radius"], 5.0);
    assert_eq!(own["neutral_factor"], 0.4);
    operands["thickness"] = json!(3.0);
    assert!(rule(&data, &mut operands, &plan, &Binder::new(&d))
        .unwrap_err()
        .contains("conflicts"));
    assert!(rule(
        &json!({"rule":"test:design:sheet-metal-rule#missing"}),
        &mut json!({}),
        &plan,
        &Binder::new(&d)
    )
    .unwrap_err()
    .contains("not resolved"));
    d["sheet_metal_rules"][0]["allowance"]["kind"] = json!("bend_table");
    assert!(rule(
        &data,
        &mut json!({}),
        &Plan::new(&d).unwrap(),
        &Binder::new(&d)
    )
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
    // The refusal names the one selected edge ("does not belong").
    assert!(project_row(&value)
        .unwrap_err()
        .contains("does not belong to its input body"));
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
fn sheet_rule_resolves_bound_dimensions_and_names_missing_values() {
    for resolved in [true, false] {
        let mut d = design();
        d["parameters"] = json!([{"id":"size","name":"Thickness",
            "kind":{"kind":"quantity","value":{"length":1,"mass":0,"angle":0,"time":0}},
            "unit":[{"symbol":"mm","power":1}],"definition":{"kind":"driven"}}]);
        if resolved {
            d["parameters"][0]["value"] = json!({"kind":"number","value":2.0});
        }
        let binder = Binder::new(&d);
        let plan = Plan::new(&d).unwrap();
        let mut row = json!({});
        let result = rule(
            &json!({"rule":{"thickness":{"kind":"parameter","value":"size"}}}),
            &mut row,
            &plan,
            &binder,
        );
        if resolved {
            result.unwrap();
            assert_eq!(row["thickness"], 2.0);
            assert_eq!(binder.take(), ["Thickness"]);
        } else {
            let why = result.unwrap_err();
            assert!(
                why.contains("Thickness") && why.contains("resolved value"),
                "{why}"
            );
        }
    }
}

#[test]
fn wall_thickness_uses_the_parameter_cache() {
    let mut d = design();
    d["parameters"] = json!([{"id":"size","name":"Thickness",
        "kind":{"kind":"quantity","value":{"length":1,"mass":0,"angle":0,"time":0}},
        "definition":{"kind":"driven"},"value":{"kind":"number","value":1.5}}]);
    let binder = Binder::new(&d);
    let value = sheet(
        "wall",
        json!({"profile":selection(json!({"kind":"sketch","value":sketch_id(1)})),
        "thickness":{"kind":"parameter","value":"size"},"side":"along"}),
    );
    let (row, _) = project(
        &value,
        &feature_id(2),
        &Plan::new(&d).unwrap(),
        &Sketches::new(&d),
        &binder,
    )
    .unwrap();
    assert_eq!(row["value"]["thickness"], 1.5);
    assert_eq!(binder.take(), ["Thickness"]);
}

#[test]
fn seam_and_remnant_options_are_not_silently_dropped() {
    for key in ["inventor:seam_gap", "inventor:minimum_remnant"] {
        let mut value = sheet("flat_pattern", json!({}));
        value["native_options"][key] =
            json!({"kind":"length","value":{"kind":"parameter","value":"size"}});
        let why = run(value).unwrap_err();
        assert!(
            why.contains(key) && why.contains("not supported yet"),
            "{why}"
        );
    }
}

#[test]
fn source_settings_require_checked_constructions_and_preserve_typed_refusals() {
    let mut value = sheet(
        "wall",
        json!({"profile":selection(json!({"kind":"sketch","value":sketch_id(1)})),
        "thickness":{"kind":"literal","value":1.25},"side":"against"}),
    );
    value["source_settings"] =
        json!({"test:setting":{"kind":"text","value":{"kind":"literal","value":"private-value"}}});
    let row = run(value.clone()).unwrap().0;
    assert_eq!(row["value"]["unread_sheet_options"], true);
    assert_eq!(row["value"]["unread_source_settings_count"], 1);
    assert_eq!(row["value"]["thickness"], 1.25);
    assert_eq!(row["value"]["side"], "reverse");
    value["kind"]["value"]["side"] = json!("unresolved");
    assert!(run(value.clone()).unwrap_err().contains("side"));
    value["kind"] = json!({"kind":"flat_pattern","value":{}});
    assert!(run(value).unwrap_err().contains("source_settings"));
}

#[test]
fn referenced_source_settings_do_not_hide_typed_rule_operands() {
    let mut d = design();
    d["sheet_metal_rules"] = json!([{
        "id":"test:design:sheet-metal-rule#1", "scope":"part",
        "thickness":{"kind":"literal","value":2.0},
        "bend":{"radius":{"kind":"literal","value":2.0},"radius_side":"inside"},
        "allowance":{"kind":"k_factor","value":{"kind":"literal","value":0.4}},
        "native_options":{},"source_settings":{"test:setting":{"kind":"bool","value":{"kind":"literal","value":true}}}
    }]);
    let data = json!({"rule":"test:design:sheet-metal-rule#1"});
    let mut operands = json!({});
    rule(
        &data,
        &mut operands,
        &Plan::new(&d).unwrap(),
        &Binder::new(&d),
    )
    .unwrap();
    assert_eq!(operands["thickness"], 2.0);
    assert_eq!(operands["bend_radius"], 2.0);
    assert_eq!(operands["neutral_factor"], 0.4);
    let value = sheet("wall", data.clone());
    assert_eq!(unread_source_settings(&value, &Plan::new(&d).unwrap()), 1);
    for (field, replacement, reason) in [
        (
            "bend",
            json!({"radius":{"kind":"literal","value":2.0},"radius_side":"outside"}),
            "radius side",
        ),
        ("allowance", json!({"kind":"table"}), "allowance"),
        ("relief", json!({"kind":"native"}), "relief"),
    ] {
        let mut refused = d.clone();
        refused["sheet_metal_rules"][0][field] = replacement;
        assert!(rule(
            &data,
            &mut json!({}),
            &Plan::new(&refused).unwrap(),
            &Binder::new(&refused)
        )
        .unwrap_err()
        .contains(reason));
    }
    assert!(rule(
        &data,
        &mut json!({"thickness":3.0}),
        &Plan::new(&d).unwrap(),
        &Binder::new(&d)
    )
    .unwrap_err()
    .contains("thickness conflicts"));
}

/// An attached plate's or bend's edge as Inventor's decoder states it: a native selector with
/// the ends, interior point and tangent the source measured, resolved to nothing.
fn measured_edge(
    selector: i64,
    [start, end]: [[f64; 3]; 2],
    point: [f64; 3],
    tangent: [f64; 3],
) -> Value {
    let xyz = super::super::json::xyz;
    json!({"target":{"kind":"native","value":{}},
        "native":{"codec":"inventor","value":{"kind":"integers","value":[selector]}},
        "witness":{"point":xyz(point),"direction":xyz(tangent),
            "endpoints":[xyz(start), xyz(end)],"curves":[]}})
}

fn measured_pick(selector: i64, start: [f64; 3], end: [f64; 3]) -> Value {
    let along: [f64; 3] = std::array::from_fn(|i| end[i] - start[i]);
    let length = along.iter().map(|v| v * v).sum::<f64>().sqrt();
    measured_edge(
        selector,
        [start, end],
        std::array::from_fn(|i| (start[i] + end[i]) / 2.0),
        along.map(|v| v / length),
    )
}

fn length(value: f64) -> Value {
    json!({"kind":"literal","value":value})
}

const ATTACHMENT: &str = "inventor:pmdc:selection#attachment";

/// An Inventor plate or bend with every native option its decoder repeats the operands in,
/// read back from the pinned decoder's own type, as a converted file is.
fn inventor_sheet(kind: &str, picks: &[Value]) -> Value {
    let attachment = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":picks},
        "native":[ATTACHMENT]});
    let option = |value: f64| json!({"kind":"length","value":length(value)});
    let text = |value: &str| json!({"kind":"text","value":{"kind":"literal","value":value}});
    let edges = json!({"kind":"ordered_selection","value":attachment});
    let value = if kind == "attached_plate" {
        let (_, entities) = square_sketch(1, 1);
        let outer: Vec<_> = entities.iter().map(|e| json!({"entity":e["id"]})).collect();
        let mut value = sheet(
            kind,
            json!({"profile":selection(json!({"kind":"sketch_region","value":{"sketch":sketch_id(1),
                    "region":{"outer":outer,"holes":[]}}})),
                "thickness":length(1.0),"side":"along","attachment":attachment}),
        );
        value["native_options"] = json!({"inventor:attachment_edges":edges});
        value
    } else {
        let mut value = sheet(
            kind,
            json!({"plate":feature_id(1),"attachment":attachment,"inside_radius":length(2.0),
                "relief":{"form":"style_default","width":length(1.0),"depth":length(0.5),
                    "minimum_remnant":length(0.25),"seam_gap":length(0.125)},
                "transition_form":"style_default","transition_radius":length(0.0)}),
        );
        value["native_options"] = json!({"inventor:attachment_edges":edges,
            "inventor:relief_width":option(1.0),"inventor:relief_depth":option(0.5),
            "inventor:minimum_remnant":option(0.25),"inventor:seam_gap":option(0.125),
            "inventor:transition_radius":option(0.0),
            "inventor:paired_plate":text(&feature_id(1)),"inventor:attachment":text(ATTACHMENT)});
        value
    };
    let typed: cadmpeg_ir::design::ops::sheet_metal::SheetMetal =
        serde_json::from_value(value).unwrap();
    serde_json::to_value(typed).unwrap()
}

#[test]
fn inventor_plates_and_bends_bind_the_edges_the_source_measured() {
    let picks = [
        measured_pick(12, [0.0, 0.0, 1.0], [10.0, 0.0, 1.0]),
        measured_pick(7, [0.0, 10.0, 1.0], [10.0, 10.0, 1.0]),
    ];
    for (kind, row_kind) in [
        ("attached_plate", "sheet_metal_attached_plate"),
        ("attached_bend", "sheet_metal_bend"),
    ] {
        let value = inventor_sheet(kind, &picks);
        let (row, _) = run(value.clone()).unwrap();
        assert_eq!(row["kind"], row_kind);
        // The flange carries all of the plate, but not the bend's relief and gap lengths.
        assert_eq!(
            row["value"].get("unread_sheet_options"),
            (kind == "attached_bend").then_some(&json!(true))
        );

        let operation = json!({"kind":"sheet_metal","value":value});
        let state = attachment_input(&operation, &feature_id(2)).unwrap();
        assert_eq!(row["value"]["attachment"]["value"]["state"], state["id"]);
        assert_eq!(row["value"]["attachment"]["value"]["edges"], state["edges"]);
        assert_eq!(state["input_of"], feature_id(2));
        let geometry = state["edge_geometry"].as_array().unwrap();
        assert_eq!(geometry.len(), 2);
        // The picks keep their stored order, which is not the selector order.
        assert_eq!(geometry[0]["interior"], json!({"x":5.0,"y":0.0,"z":1.0}));
        assert_eq!(geometry[1]["interior"], json!({"x":5.0,"y":10.0,"z":1.0}));
        assert_eq!(geometry[1]["start"], json!({"x":0.0,"y":10.0,"z":1.0}));
        assert_eq!(geometry[1]["end"], json!({"x":10.0,"y":10.0,"z":1.0}));
        assert_eq!(geometry[1]["tangent"], json!({"x":1.0,"y":0.0,"z":0.0}));
    }
    // A sketch's loops are numbered from the regions its own design's features state, so the
    // plate has to be one of them, as it is in a file.
    let plate = inventor_sheet("attached_plate", &picks);
    let mut d = design();
    d["features"][1]["definition"]["operation"] =
        json!({"kind":"sheet_metal","value":plate.clone()});
    let (row, dependencies) = project(
        &plate,
        &feature_id(2),
        &Plan::new(&d).unwrap(),
        &Sketches::new(&d),
        &Binder::new(&Value::Null),
    )
    .unwrap();
    assert_eq!(
        row["value"]["profile"],
        json!({"kind":"sketch_profiles","value":{"sketch":sketch_id(1),"profiles":[0]}})
    );
    assert_eq!(dependencies, [feature_id(1)]);
}

/// The written flange has no field for the bend's relief, gap, and transition lengths. If the
/// decoder stops repeating them as options, the bend must still ask for a matching replay.
#[test]
fn a_bend_is_noticed_as_partly_written_without_its_repeated_options() {
    let picks = [measured_pick(12, [0.0, 0.0, 1.0], [10.0, 0.0, 1.0])];
    let whole = inventor_sheet("attached_bend", &picks);
    let lengths = [
        "inventor:relief_width",
        "inventor:relief_depth",
        "inventor:minimum_remnant",
        "inventor:seam_gap",
        "inventor:transition_radius",
    ];
    let mut without_lengths = whole.clone();
    for key in lengths {
        let options = without_lengths["native_options"].as_object_mut().unwrap();
        assert!(options.remove(key).is_some(), "{key}");
    }
    let mut without_options = whole.clone();
    without_options["native_options"] = json!({});
    for bend in [whole, without_lengths, without_options] {
        assert!(bend["kind"]["value"]["relief"]["width"].is_object());
        let (row, _) = run(bend).unwrap();
        assert_eq!(row["value"]["unread_sheet_options"], true);
    }
}

#[test]
fn sheet_options_that_do_more_than_repeat_an_operand_are_refused() {
    let picks = [measured_pick(12, [0.0, 0.0, 1.0], [10.0, 0.0, 1.0])];
    let text = |value: &str| json!({"kind":"text","value":{"kind":"literal","value":value}});
    for (key, option) in [
        (
            "inventor:seam_gap",
            json!({"kind":"length","value":length(9.0)}),
        ),
        (
            "inventor:relief_width",
            json!({"kind":"real","value":length(1.0)}),
        ),
        ("inventor:paired_plate", text(&feature_id(7))),
        (
            "inventor:paired_plate",
            json!({"kind":"text","value":{"kind":"parameter","value":feature_id(1)}}),
        ),
        ("inventor:attachment", text("inventor:pmdc:selection#other")),
        (
            "inventor:unknown",
            json!({"kind":"length","value":length(1.0)}),
        ),
    ] {
        let mut value = inventor_sheet("attached_bend", &picks);
        value["native_options"][key] = option;
        let why = run(value).unwrap_err();
        assert!(why.contains(&format!("({key})")), "{why}");
    }
    let mut value = inventor_sheet("attached_plate", &picks);
    value["native_options"]["inventor:attachment_edges"]["value"]["picks"]["value"][0]["native"]
        ["value"]["value"] = json!([13]);
    assert!(run(value)
        .unwrap_err()
        .contains("inventor:attachment_edges"));
}

#[test]
fn attached_edges_without_complete_straight_geometry_are_refused() {
    let whole = measured_pick(12, [0.0, 0.0, 1.0], [10.0, 0.0, 1.0]);
    for field in ["point", "direction", "endpoints"] {
        let mut pick = measured_pick(13, [0.0, 10.0, 1.0], [10.0, 10.0, 1.0]);
        pick["witness"].as_object_mut().unwrap().remove(field);
        let value = inventor_sheet("attached_plate", &[whole.clone(), pick]);
        let operation = json!({"kind":"sheet_metal","value":value});
        assert!(attachment_input(&operation, &feature_id(2)).is_none());
        let why = run(value).unwrap_err();
        assert!(
            why.contains("no complete stored geometry"),
            "{field}: {why}"
        );
    }
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let quarter = [[10.0, 0.0, 1.0], [0.0, 10.0, 1.0]];
    for edge in [
        // A quarter arc: its tangent runs along the chord halfway round, its midpoint doesn't.
        measured_edge(
            3,
            quarter,
            [10.0 * half, 10.0 * half, 1.0],
            [-half, half, 0.0],
        ),
        // An S curve can cross its chord, but not along it.
        measured_edge(3, quarter, [5.0, 5.0, 1.0], [0.0, 1.0, 0.0]),
        // A closed edge has no chord.
        measured_edge(
            3,
            [[10.0, 0.0, 1.0]; 2],
            [-10.0, 0.0, 1.0],
            [0.0, -1.0, 0.0],
        ),
    ] {
        let why = run(inventor_sheet("attached_bend", &[edge])).unwrap_err();
        assert!(why.contains("curved edge"), "{why}");
    }
    let five: Vec<_> = (0..5)
        .map(|i| measured_pick(i, [0.0, i as f64, 1.0], [10.0, i as f64, 1.0]))
        .collect();
    assert!(run(inventor_sheet("attached_plate", &five))
        .unwrap_err()
        .contains("more than four edges"));
}

#[test]
fn an_attached_edge_in_another_context_is_refused() {
    let mut value = inventor_sheet(
        "attached_bend",
        &[measured_pick(12, [0.0, 0.0, 1.0], [10.0, 0.0, 1.0])],
    );
    let elsewhere = json!({"kind":"definition","value":"test:other"});
    for path in [
        "/kind/value/attachment/picks/value/0",
        "/native_options/inventor:attachment_edges/value/picks/value/0",
    ] {
        value.pointer_mut(path).unwrap()["context"] = elsewhere.clone();
    }
    assert!(run(value).unwrap_err().contains("context"));
}
