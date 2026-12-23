use super::*;

fn selection(target: impl Into<Value>) -> Value {
    let target: Value = target.into();
    json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":target}]}})
}
fn position(id: &str, side: &str) -> Value {
    json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}})
}
fn document() -> Value {
    let mut section = selection(json!({"kind":"sketch","value":"test:model:sketch#s"}));
    section["kind"] = json!("profile");
    let delta = json!({"records":{},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
    json!({"design":{
        "scopes":[{"definition":"part","roots":["t"]}],
        "containers":[{"kind":"ordered","value":{"id":"t","members":[
            {"kind":"feature","value":"sk"},{"kind":"feature","value":"sw"}]}}],
        "features":[{"id":"sw","name":"Sweep","suppressed":false,
            "definition":{"operation":{"kind":"sweep","value":{
                "section":section,"path":selection(json!({"kind":"sketch","value":"test:model:sketch#s"})),"controls":{},"guides":[],
                "limits":{},"output":{"body":{"kind":"solid"},"boolean":{"kind":"new_body"}},
                "native_options":{},"source_settings":{}}}}}, {"id":"sk"}],
        "sketches":[{"id":"test:model:sketch#s","owner":"sk"}],
        "evaluations":[
            {"id":"in","scope":"part","status":"current","of":position("sw","before"),"content":{"base":{"kind":"empty"},"delta":delta}},
            {"id":"out","scope":"part","status":"current","of":position("sw","after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":delta}}]
    }})
}

fn operand(doc: &Value) -> Result<Value, String> {
    let design = &doc["design"];
    let sketches_rows: Vec<Value> = super::super::json::rows(design, "sketches")
        .cloned()
        .collect();
    let sketches = index(&sketches_rows)?;
    let entities = BTreeMap::new();
    let positions = BTreeMap::from([("sk", 0), ("sw", 1)]);
    let curves = BTreeSet::new();
    let selections = Selections {
        curves: &curves,
        sketches: &sketches,
        entities: &entities,
        positions: &positions,
        consumer: "sw",
        topologies: &[],
    };
    let op = &design["features"][0]["definition"]["operation"]["value"];
    normalize(
        op,
        &selections,
        &super::super::parameters::Binder::new(design),
    )
}
#[test]
fn projects_source_operands_and_refuses_unknown_options() {
    let doc = document();
    let row = operand(&doc).unwrap();
    assert!(row.is_object());
    let mut doc = doc;
    doc["design"]["features"][0]["definition"]["operation"]["value"]["path"] =
        json!({"at":{"kind":"input"},"picks":{"kind":"unresolved"}});
    assert!(operand(&doc).is_err());
}

#[test]
fn native_edge_picks_require_unique_members_of_the_captured_input() {
    let sketches = BTreeMap::new();
    let entities = BTreeMap::new();
    let positions = BTreeMap::new();
    let states = vec![
        json!({"id":"test:design:evaluation#input","input_of":"sweep",
        "edges":["test:brep:edge#rail"]}),
    ];
    let curves = BTreeSet::new();
    let reader = Selections {
        curves: &curves,
        sketches: &sketches,
        entities: &entities,
        positions: &positions,
        consumer: "sweep",
        topologies: &states,
    };
    let mut selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"native","value":{}},"resolved":[{"kind":"edge","value":"test:brep:edge#rail"}]
    }]}});
    let _: cadmpeg_ir::design::selection::SetSelection =
        serde_json::from_value(selection.clone()).unwrap();
    // A state another selection of the sweep pins is not a second input.
    let mut with_pin = states.to_vec();
    with_pin.push(
        json!({"id":"test:design:evaluation#pin","input_of":"sweep","selection_at":{"kind":"pinned"},
        "edges":["test:brep:edge#rail"]}),
    );
    let pinned_reader = Selections {
        curves: &curves,
        sketches: &sketches,
        entities: &entities,
        positions: &positions,
        consumer: "sweep",
        topologies: &with_pin,
    };
    assert_eq!(
        pinned_reader.read(&selection, "path").unwrap()["value"]["state"],
        "test:design:evaluation#input"
    );
    let path = reader.read(&selection, "path").unwrap();
    assert_eq!(path["kind"], "historical_edges");
    assert_eq!(path["value"]["edges"], json!(["test:brep:edge#rail"]));
    selection["picks"]["value"][0]["resolved"][0]["value"] = json!("test:brep:edge#other");
    assert!(reader
        .read(&selection, "path")
        .unwrap_err()
        .contains("not in its historical input topology"));
    selection["picks"]["value"][0]["resolved"] = json!([]);
    assert!(reader.read(&selection, "path").is_err());
}

#[test]
fn native_path_picks_name_the_unresolved_selection() {
    let mut doc = document();
    doc["design"]["features"][0]["definition"]["operation"]["value"]["path"] =
        selection(json!({"kind":"native","value":{}}));
    let reason = operand(&doc).unwrap_err();
    assert!(reason.contains("native selection records"), "{reason}");
    assert!(reason.contains("select resolved sketch curves"), "{reason}");
}

#[test]
fn supported_sweep_defaults_are_admitted_and_unknown_options_still_refuse() {
    for arena in ["native_options", "source_settings"] {
        for (key, value) in [
            ("dutchman:path_tangent", json!(false)),
            ("dutchman:linearize", json!(false)),
            ("dutchman:extra_sections", json!(false)),
            ("dutchman:transformation", json!("constant")),
        ] {
            let mut operation = json!({"native_options":{},"source_settings":{}});
            operation
                .get_mut(arena)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert(
                    key.to_owned(),
                    json!({"kind":if value.is_boolean() {"bool"} else {"text"},
                    "value":{"kind":"literal","value":value}}),
                );
            assert!(!native_options(&operation).unwrap());
        }
        let mut operation = json!({"native_options":{},"source_settings":{}});
        operation
            .get_mut(arena)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert(
                "synthetic:unknown".to_owned(),
                json!({"kind":"bool","value":{"kind":"literal","value":false}}),
            );
        assert!(native_options(&operation)
            .unwrap_err()
            .contains("not supported yet"));
    }
}

#[test]
fn explicit_sweep_targets_are_preserved_or_refused() {
    for operation in ["join", "cut", "intersect"] {
        let mut doc = document();
        doc["design"]["features"][0]["definition"]["operation"]["value"]["output"]["boolean"] = json!({"kind":"apply","op":{"kind":operation},"targets":{
                "kind":"selected","at":{"kind":"input"},"picks":{"kind":"named","value":[
                    {"target":{"kind":"body","value":"body-a"}},
                    {"target":{"kind":"body","value":"body-a"}}]}}});
        assert_eq!(
            operand(&doc).unwrap()["targets"],
            json!({"kind":"bodies","value":["body-a"]})
        );
        let targets = &mut doc["design"]["features"][0]["definition"]["operation"]["value"]
            ["output"]["boolean"]["targets"];
        *targets = json!({"kind":"all"});
        assert!(operand(&doc).unwrap().get("targets").is_none());
        doc["design"]["features"][0]["definition"]["operation"]["value"]["output"]["boolean"]
            ["targets"] =
            json!({"kind":"selected","at":{"kind":"input"},"picks":{"kind":"unread"}});
        assert_eq!(
            operand(&doc).unwrap_err(),
            "its sweep target members are not read yet"
        );
    }
}

#[test]
fn sweep_target_refusals_identify_the_typed_form() {
    for (anchor, reason) in [
        (
            json!({"kind":"pinned","value":{"kind":"start","value":"container"}}),
            "its sweep targets at a pinned position are not supported yet",
        ),
        (
            json!({"kind":"current"}),
            "its sweep targets at the current state are not supported yet",
        ),
        (
            json!({"kind":"native","value":"state"}),
            "its sweep targets at a native state are not supported yet",
        ),
    ] {
        let mut value = selection(json!({"kind":"body","value":"body-a"}));
        value["kind"] = json!("selected");
        value["at"] = anchor;
        assert_eq!(targets(&value).unwrap_err(), reason);
    }
    let mut value = selection(json!({"kind":"body","value":"body-a"}));
    value["kind"] = json!("selected");
    value["picks"] = json!({"kind":"rule","terms":[],"excluded":[]});
    assert_eq!(
        targets(&value).unwrap_err(),
        "its sweep target selection rule is not supported yet"
    );
    value["picks"] = json!({"kind":"named","value":[{"target":{"kind":"native"}}]});
    assert_eq!(
        targets(&value).unwrap_err(),
        "its sweep target pick is not an explicit body"
    );
    value["picks"] = json!({"kind":"named","value":[{"target":{"kind":"body","value":"body-a"},"resolved":[{"kind":"body","value":"body-b"}]}]});
    assert_eq!(
        targets(&value).unwrap_err(),
        "its sweep target pick qualifiers are not supported yet"
    );
    value["native"] = json!({});
    assert_eq!(
        targets(&value).unwrap_err(),
        "its sweep targets with a native selection record are not supported yet"
    );
}

#[test]
fn explicit_sweep_targets_keep_source_order() {
    let picks: Vec<_> = (0..1024)
        .rev()
        .map(|i| {
            json!({"target":{"kind":"entity","value":{"kind":"generated","value":{
            "kind":"body","feature":format!("synthetic:design:feature#{:04}", 1023 - i)}}},
            "resolved":[{"kind":"body","value":format!("synthetic:design:body#{i:04}")}]})
        })
        .collect();
    let selection = json!({"kind":"selected","at":{"kind":"input"},
        "picks":{"kind":"named","value":picks}});
    let mut typed_selection = selection.clone();
    typed_selection.as_object_mut().unwrap().remove("kind");
    let typed: cadmpeg_ir::design::selection::SetSelection = {
        typed_selection["picks"]["value"]
            .as_array_mut()
            .unwrap()
            .sort_by_key(|pick| pick["target"].to_string());
        serde_json::from_value(typed_selection).unwrap()
    };
    // Read the serialized CADIR form, as production does after decoding a file.
    let mut selection = serde_json::to_value(typed).unwrap();
    let body_selection = selection.clone();
    selection["kind"] = json!("selected");
    let projected = targets(&selection).unwrap().unwrap();
    let expected: Vec<_> = (0..1024)
        .rev()
        .map(|i| format!("synthetic:design:body#{i:04}"))
        .collect();
    assert_eq!(projected["value"], json!(expected));
    assert_eq!(
        super::super::body::selection(Some(&body_selection)).unwrap(),
        expected
    );
    let pick = &mut selection["picks"]["value"][0];
    pick["resolved"] = json!([]);
    assert!(targets(&selection).is_err());
    selection["picks"]["value"][0]["resolved"] = json!([
        {"kind":"face","value":"synthetic:design:face#0"}]);
    assert!(targets(&selection).is_err());
}

#[test]
fn a_sketch_curve_path_pick_may_carry_its_native_name_and_cache() {
    let sketch = json!({"id":"test:model:sketch#s","owner":"sk"});
    let sketches = BTreeMap::from([("test:model:sketch#s", &sketch)]);
    let entity = json!({"id":"test:model:entity#c","sketch":"test:model:sketch#s"});
    let entities = BTreeMap::from([("test:model:entity#c", &entity)]);
    let positions = BTreeMap::from([("sk", 0), ("sw", 1)]);
    let reader = Selections {
        curves: &BTreeSet::new(),
        sketches: &sketches,
        entities: &entities,
        positions: &positions,
        consumer: "sw",
        topologies: &[],
    };
    let target = json!({"kind":"sketch_entity","value":"test:model:entity#c"});
    let with = |extra: Value| {
        let mut pick = json!({"target":target});
        pick.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        reader.read(
            &json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[pick]}}),
            "path",
        )
    };
    let row =
        with(json!({"native":{"kind":"name","value":"n"},"resolved":[target.clone()]})).unwrap();
    assert_eq!(row["kind"], "sketch_curves");
    assert_eq!(row["value"]["curves"], json!(["test:model:entity#c"]));
    let why = with(json!({"context":{"kind":"occurrence","value":[]}})).unwrap_err();
    assert!(why.contains("occurrence or orientation"), "{why}");
    assert_eq!(
        with(json!({"witness":{"curves":[]}})).unwrap(),
        with(json!({})).unwrap()
    );
    for field in ["domain", "resolution", "other"] {
        let mut extra = json!({"native":{"kind":"name","value":"n"}});
        extra[field] = json!({});
        let why = with(extra).unwrap_err();
        assert!(why.contains("occurrence or orientation"), "{field}: {why}");
    }
}

#[test]
fn several_faces_option_is_left_to_the_profile() {
    for allow in [true, false] {
        let operation = json!({"source_settings":{},"native_options":{
            "fcstd:AllowMultiFace":{"kind":"bool","value":{"kind":"literal","value":allow}}}});
        assert!(native_options(&operation).unwrap());
    }
}

#[test]
fn a_path_across_sketches_keeps_each_curve_with_its_sketch() {
    let rows = [
        json!({"id":"s1","owner":"f1"}),
        json!({"id":"s2","owner":"f2"}),
    ];
    let curves = [
        json!({"id":"e1","sketch":"s1"}),
        json!({"id":"e2","sketch":"s2"}),
    ];
    let sketches = index(&rows).unwrap();
    let entities = index(&curves).unwrap();
    let mut positions = BTreeMap::from([("f1", 0), ("f2", 1), ("sweep", 2)]);
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
        {"target":{"kind":"sketch_entity","value":"e1"}},
        {"target":{"kind":"sketch_entity","value":"e2"}}]}});
    let read = |positions: &BTreeMap<&str, usize>, what: &str| {
        Selections {
            curves: &BTreeSet::new(),
            sketches: &sketches,
            entities: &entities,
            positions,
            consumer: "sweep",
            topologies: &[],
        }
        .read(&selection, what)
    };
    assert_eq!(
        read(&positions, "path").unwrap(),
        json!({"kind":"sketch_chain","value":[
            {"sketch":"s1","curve":"e1"},{"sketch":"s2","curve":"e2"}]})
    );
    assert!(read(&positions, "guide rail")
        .unwrap_err()
        .contains("spans several sketches"));
    positions.insert("f1", 3);
    assert!(read(&positions, "path")
        .unwrap_err()
        .contains("not available at input"));
}

#[test]
fn a_sweep_stored_as_a_join_with_no_body_before_it_makes_the_first_one() {
    let mut doc = document();
    doc["design"]["features"][1] = json!({"id":"sk","definition":{"operation":{"kind":"sketch"}}});
    doc["design"]["containers"] = json!([{"kind":"ordered","value":{"id":"t","kind":"timeline",
        "members":[{"kind":"feature","value":"sk"},{"kind":"feature","value":"sw"}]}}]);
    doc["design"].as_object_mut().unwrap().remove("evaluations");
    let operation = &mut doc["design"]["features"][0]["definition"]["operation"]["value"];
    operation["section"] = json!({"kind":"generated","shape":{"kind":"circle",
        "value":{"diameter":{"kind":"literal","value":2.0}}}});
    operation["output"]["boolean"] = json!({"kind":"apply","op":{"kind":"join"},
        "targets":{"kind":"selected","at":{"kind":"input"},"picks":{"kind":"unread"}}});
    let design = &doc["design"];
    let (row, _) = super::project(
        &design["features"][0]["definition"]["operation"]["value"],
        "sw",
        &Plan::new(design).unwrap(),
        &Sketches::new(design),
        &super::super::parameters::Binder::new(&Value::Null),
    )
    .unwrap();
    assert_eq!(row["value"]["shape"]["op"], "new_body");
}

#[test]
fn recorded_dependencies_are_no_sweep_option() {
    let ids = json!({"onshape:dependency_feature_ids":{"kind":"list","value":[]},
        "onshape:dependency_operation_ids":{"kind":"list","value":[]}});
    assert!(native_options(&json!({"native_options":{},"source_settings":ids})).is_ok());
    assert!(native_options(&json!({"native_options":ids,"source_settings":{}})).is_err());
    let other = json!({"onshape:synthetic":{"kind":"list","value":[]}});
    assert!(native_options(&json!({"native_options":{},"source_settings":other})).is_err());
}

#[test]
fn only_one_outline_counts_as_one_face() {
    let circle = |id: &str, u: f64, radius: f64| {
        json!({"id":id,"sketch":"s","definition":{"kind":"free","value":{"kind":"circle","value":{
            "center":{"u":u,"v":0.0},"radius":radius}}}})
    };
    #[allow(clippy::let_and_return)]
    let one = |entities: Vec<Value>| {
        let design = json!({"sketches":[{"id":"s"}],"sketch_entities":entities});
        let sketches = Sketches::new(&design);
        let proved = sketches.one_face(&json!({"kind":"sketch","value":"s"}));
        proved
    };
    assert!(one(vec![circle("a", 0.0, 2.0)]));
    assert!(one(vec![circle("a", 0.0, 2.0), circle("b", 0.0, 1.0)]));
    assert!(!one(vec![circle("a", 0.0, 2.0), circle("b", 10.0, 1.0)]));
    assert!(!one(Vec::new()));
}

/// A plain number a parameter of the design holds, by the parameter's name.
fn plain_parameter(name: &str, value: f64) -> Value {
    json!({"id":format!("test:design:parameter#{name}"), "name":name,
        "kind":{"kind":"quantity","value":{"length":0,"mass":0,"angle":0,"time":0}},
        "value":{"kind":"number","value":value}})
}

fn bound_to(name: &str) -> Value {
    json!({"kind":"parameter","value":format!("test:design:parameter#{name}")})
}

#[test]
fn a_path_extent_stated_by_parameters_is_read_and_reported_as_fixed() {
    let mut doc = document();
    doc["design"]["parameters"] =
        json!([plain_parameter("ahead", 1.0), plain_parameter("back", 0.0)]);
    let extent = json!({"along":bound_to("ahead"),"against":bound_to("back")});
    let value = "/design/features/0/definition/operation/value";
    doc.pointer_mut(value).unwrap()["extent"] = extent;
    let row = operand(&doc).unwrap();
    assert_eq!(
        row["path_extent"],
        json!({"along_fraction":1.0,"against_fraction":0.0})
    );
    let operation = |doc: &Value| doc["design"]["features"][0]["definition"]["operation"].clone();
    assert!(binds_extent(&operation(&doc)));
    // A partial extent keeps its value, which the writer refuses.
    doc["design"]["parameters"][0]["value"]["value"] = json!(0.5);
    assert_eq!(operand(&doc).unwrap()["path_extent"]["along_fraction"], 0.5);
    doc.pointer_mut(value).unwrap()["extent"] =
        json!({"along":{"kind":"literal","value":1.0},"against":{"kind":"literal","value":0.0}});
    assert!(!binds_extent(&operation(&doc)));
    // A parameter without a value is named.
    doc["design"]["parameters"][0]
        .as_object_mut()
        .unwrap()
        .remove("value");
    doc.pointer_mut(value).unwrap()["extent"] = json!({"along":bound_to("ahead")});
    assert!(operand(&doc).unwrap_err().contains("ahead"));
}

#[test]
fn a_twist_or_scale_bound_to_a_parameter_is_refused_by_name() {
    for (controls, what) in [
        (
            json!({"twist":{"kind":"angle","value":bound_to("turn")}}),
            "twist",
        ),
        (
            json!({"scaling":{"kind":"taper","value":bound_to("turn")}}),
            "taper",
        ),
        (
            json!({"scaling":{"kind":"law","value":{"kind":"linear","value":{
                "start":{"kind":"literal","value":1.0},"end":bound_to("turn")}}}}),
            "end scale",
        ),
    ] {
        let mut doc = document();
        doc["design"]["parameters"] = json!([plain_parameter("turn", 0.0)]);
        doc["design"]["features"][0]["definition"]["operation"]["value"]["controls"] = controls;
        assert_eq!(
            operand(&doc).unwrap_err(),
            format!("its {what} is bound to a parameter, which is not projected yet")
        );
    }
}

#[test]
fn a_round_section_names_the_parameter_of_its_diameter() {
    let mut design = document()["design"].clone();
    let mut size = plain_parameter("bore", 6.0);
    size["kind"]["value"]["length"] = json!(1);
    design["parameters"] = json!([size]);
    let binder = super::super::parameters::Binder::new(&design);
    let section = |diameter: Value| {
        let operation = json!({"section":{"kind":"generated","shape":{"kind":"circle",
            "value":{"diameter":diameter}}}});
        generated_section(&operation, &binder).unwrap()["value"].clone()
    };
    assert_eq!(
        section(bound_to("bore")),
        json!({"kind":"circle","diameter":6.0,"diameter_parameter":"test:design:parameter#bore"})
    );
    assert_eq!(
        section(json!({"kind":"literal","value":6.0})),
        json!({"kind":"circle","diameter":6.0})
    );
}

#[test]
fn a_sweep_reports_that_its_bound_extent_stays_fixed() {
    use super::super::tests::{feature_id, sketch_id, square_sketch, whole_sketch};
    let (first, mut entities) = square_sketch(1, 1);
    let (second, more) = square_sketch(2, 2);
    entities.extend(more);
    let mut section = whole_sketch(1);
    section["kind"] = json!("profile");
    let sketch = |n| {
        json!({"id":feature_id(n),"name":format!("Sketch{n}"),"suppressed":{"kind":"literal","value":false},
            "definition":{"operation":{"kind":"sketch","value":sketch_id(n)}}})
    };
    let mut design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[
            {"kind":"feature","value":feature_id(1)},{"kind":"feature","value":feature_id(2)},
            {"kind":"feature","value":feature_id(3)}]}}],
        "features":[sketch(1),sketch(2),{"id":feature_id(3),"name":"Sweep","suppressed":{"kind":"literal","value":false},
            "definition":{"operation":{"kind":"sweep","value":{"section":section,
                "path":whole_sketch(2),"controls":{},"guides":[],"limits":{},
                "extent":{"along":bound_to("ahead")},
                "output":{"body":{"kind":"solid"},"boolean":{"kind":"new_body"}},
                "native_options":{},"source_settings":{}}}}}],
        "sketches":[first,second],"sketch_entities":entities,
        "parameters":[plain_parameter("ahead",1.0)]});
    let fixed = |design: &Value| {
        let mut out = super::super::Rows::default();
        let mut report = crate::Report::default();
        Plan::new(design).unwrap().feature(
            &feature_id(3),
            &Sketches::new(design),
            &super::super::parameters::Binder::new(design),
            &mut out,
            &mut report,
        );
        assert_eq!(out.unprojected, 0, "{report:?}");
        let named = out.features[0]["source_properties"]["bound_parameter"].clone();
        let noted = report.losses().iter().any(|loss| {
            loss.code.as_deref() == Some("design-history/sweep-extent-fixed")
                && loss.severity == crate::Severity::Degraded
                && loss.subject == "Sweep"
        });
        (named, noted)
    };
    assert_eq!(fixed(&design), (json!("ahead"), true));
    design["features"][2]["definition"]["operation"]["value"]["extent"] =
        json!({"along":{"kind":"literal","value":1.0}});
    assert_eq!(fixed(&design), (Value::Null, false));
}
