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
fn projects_source_operands_and_refuses_unknown_settings() {
    let doc = document();
    let row = operand(&doc).unwrap();
    assert!(row.is_object());
    let mut doc = doc;
    doc["design"]["features"][2]["definition"]["operation"]["value"]["source_settings"] =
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
    doc["design"]["sketch_entities"] = json!([crate::design_history::tests::typed_region_carrier(
        "test:design:sketch#1",
        "test:design:sketch-entity#1",
        "circle",
        json!({"center":{"u":0.,"v":0.},"radius":5.})
    )]);
    let region = json!({"kind":"profile","at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch_region","value":{"sketch":"test:design:sketch#1","region":{"outer":[{"entity":"test:design:sketch-entity#1"}],"holes":[]}}}}]}});
    doc["design"]["features"][2]["definition"]["operation"]["value"]["sections"][0]["form"] =
        region;
    let row = operand(&doc).unwrap();
    assert_eq!(
        row["sections"][0]["value"],
        json!({"kind":"sketch_regions","value":{"sketch":"test:design:sketch#1","regions":[{"kind":"loops","outer":0,"holes":[]}]}})
    );
    doc["design"]["sketches"][0]["owner"] = json!("loft");
    assert!(operand(&doc).unwrap_err().contains("not available before"));
}
