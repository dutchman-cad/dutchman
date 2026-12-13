use super::*;
fn position(id: &str, side: &str) -> Value {
    json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}})
}
fn document() -> Value {
    let pick = |id| json!({"kind":"profile","at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch","value":id}}]}});
    let delta = json!({"records":{},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
    json!({"design":{
        "scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","members":[
            {"kind":"feature","value":"a"},{"kind":"feature","value":"b"},
            {"kind":"feature","value":"loft"}]}}],
        "features":[{"id":"a","definition":{"operation":{"kind":"sketch"}}},
            {"id":"b","definition":{"operation":{"kind":"sketch"}}},
            {"id":"loft","name":"Transition","suppressed":false,"definition":{"operation":{"kind":"loft","value":{
                "sections":[{"form":pick("test:design:sketch#2")},{"form":pick("test:design:sketch#1")}],
                "cross":[],"guides":[],"shape":{},"output":{"body":{"kind":"solid"},"boolean":{"kind":"new_body"}},
                "native_options":{},"source_settings":{}}}}}],
        "sketches":[{"id":"test:design:sketch#1","owner":"a"},{"id":"test:design:sketch#2","owner":"b"}],
        "evaluations":[{"id":"in","scope":"part","status":"current","of":position("loft","before"),"content":{"base":{"kind":"empty"},"delta":delta}},
            {"id":"out","scope":"part","status":"current","of":position("loft","after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":delta}}]
    }})
}

fn operand(doc: &Value) -> Result<Value, String> {
    let design = &doc["design"];
    let sketches_rows: Vec<Value> = super::super::json::rows(design, "sketches")
        .cloned()
        .collect();
    let sketches = index(&sketches_rows)?;
    let entities = BTreeMap::new();
    let positions = BTreeMap::from([("a", 0), ("b", 1), ("loft", 2)]);
    let projected = Sketches::new(design);
    let selections = Selections {
        faces: &|_| Err("this document has no input topology".to_owned()),
        projected: &projected,
        sketches: &sketches,
        entities: &entities,
        positions: &positions,
        consumer: 2,
    };
    let op = &design["features"][2]["definition"]["operation"]["value"];
    normalize(op, &selections)
}
#[test]
fn projects_source_operands_and_refuses_unknown_options() {
    let doc = document();
    let row = operand(&doc).unwrap();
    assert!(row.is_object());
    let mut doc = doc;
    doc["design"]["features"][2]["definition"]["operation"]["value"]["native_options"] =
        json!({"unknown":true});
    assert!(operand(&doc).is_err());
}

#[test]
fn unread_topological_edge_rails_keep_the_named_refusal() {
    let mut doc = document();
    let path =
        json!({"at":{"kind":"input"},"picks":{"kind":"unread"},"native":["topological-edge rail"]});
    let _: cadmpeg_ir::design::selection::OrderedSelection =
        serde_json::from_value(path.clone()).unwrap();
    doc["design"]["features"][2]["definition"]["operation"]["value"]["guides"] =
        json!([{"path":path}]);
    assert_eq!(
        operand(&doc).unwrap_err(),
        "a guide rail of topological edges is not mapped yet"
    );
}

#[test]
fn selected_section_regions_survive_projection_and_keep_timeline_checks() {
    let mut doc = document();
    let region = json!({"kind":"profile","at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch_region","value":{"sketch":"test:design:sketch#1","region":{"outer":[{"entity":"test:design:entity#1"}],"holes":[]}}}}]}});
    doc["design"]["features"][2]["definition"]["operation"]["value"]["sections"][0]["form"] =
        region;
    let row = operand(&doc).unwrap();
    assert_eq!(
        row["sections"][0]["value"],
        json!({"kind":"sketch_profiles","value":{"sketch":"test:design:sketch#1","profiles":[0]}})
    );
    doc["design"]["sketches"][0]["owner"] = json!("loft");
    assert!(operand(&doc).unwrap_err().contains("not available before"));
}

#[test]
fn section_regions_retain_inner_loops_and_whole_sketches_keep_their_identity() {
    let mut doc = document();
    let original = operand(&doc).unwrap();
    assert_eq!(
        original["sections"][0]["value"],
        json!({"kind":"sketch","value":"test:design:sketch#2"})
    );
    doc["design"]["features"][2]["definition"]["operation"]["value"]["sections"][0]["form"] = json!({"kind":"profile","at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"sketch_region","value":{"sketch":"test:design:sketch#1",
            "region":{"outer":[{"entity":"outer"}],"holes":[[{"entity":"inner"}]]}}}}]}});
    let row = operand(&doc).unwrap();
    assert_eq!(
        row["sections"][0]["value"],
        json!({"kind":"sketch_regions","value":{
        "sketch":"test:design:sketch#1","regions":[{"kind":"loops","outer":0,"holes":[1]}]}})
    );
}

#[test]
fn face_sections_require_input_membership_and_preserve_the_checkpoint() {
    let doc = document();
    let mut plan = Plan::new(&doc["design"]).unwrap();
    plan.input_topologies = vec![json!({"id":"checkpoint","input_of":"loft","faces":["cap"]})];
    let projected = Sketches::new(&doc["design"]);
    let sketches = BTreeMap::new();
    let entities = BTreeMap::new();
    let positions = BTreeMap::new();
    let faces = |selection: &Value| super::super::body::historical(Some(selection), "loft", &plan);
    let selections = Selections {
        faces: &faces,
        projected: &projected,
        sketches: &sketches,
        entities: &entities,
        positions: &positions,
        consumer: 2,
    };
    let mut pick = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"face","value":"cap"}}]}});
    let section = selections.selection(&pick, false).unwrap();
    assert_eq!(section["kind"], "historical_faces");
    assert_eq!(section["value"]["state"], "checkpoint");
    assert_eq!(section["value"]["faces"], json!(["cap"]));
    pick["picks"]["value"][0]["target"]["value"] = json!("missing");
    assert!(selections
        .selection(&pick, false)
        .unwrap_err()
        .contains("input topology"));
    // Producer targets use the newer base's resolved topology identities.
    pick["picks"]["value"][0] = json!({
        "target":{"kind":"entity","value":{"kind":"generated","value":{
            "kind":"face","feature":"test:design:feature#1","index":0}}},
        "resolved":[{"kind":"face","value":"cap"}]
    });
    assert_eq!(selections.selection(&pick, false).unwrap(), section);
    pick["picks"]["value"][0]["resolved"][0]["value"] = json!("missing");
    assert!(selections
        .selection(&pick, false)
        .unwrap_err()
        .contains("input topology"));
    pick["at"]["kind"] = json!("output");
    assert!(selections.selection(&pick, false).is_err());
}

#[test]
fn opaque_native_sections_and_mixed_region_sketches_remain_refused() {
    let mut doc = document();
    let form = &mut doc["design"]["features"][2]["definition"]["operation"]["value"]["sections"][0]
        ["form"];
    *form = json!({"kind":"profile","at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"native","value":{"codec":"synthetic","value":{"kind":"text","value":"profile-name"}}}}]}});
    assert!(operand(&doc).is_err());
    let region = |sketch| {
        json!({"target":{"kind":"sketch_region","value":{"sketch":sketch,
        "region":{"outer":[{"entity":"boundary"}],"holes":[]}}}})
    };
    doc["design"]["features"][2]["definition"]["operation"]["value"]["sections"][0]["form"] = json!({"kind":"profile","at":{"kind":"input"},"picks":{"kind":"named","value":[
            region("test:design:sketch#1"), region("test:design:sketch#2")]}});
    assert!(operand(&doc).unwrap_err().contains("crosses sketches"));
}
