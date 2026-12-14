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
    )
}
#[test]
fn projects_source_operands_and_refuses_unknown_options() {
    let doc = document("pitch_height", "left");
    let row = operand(&doc).unwrap();
    assert!(row.is_object());
    let mut doc = doc;
    doc["design"]["features"][1]["definition"]["operation"]["value"]["native_options"] =
        json!({"unknown":true});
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
    )
    .unwrap();
    assert_eq!(row["construction"]["pitch"], 5.0);
    assert_eq!(binder.take(), ["pitch"]);
}

#[test]
fn standalone_helix_names_missing_operands_and_never_becomes_a_solid() {
    let binder = Binder::new(&Value::Null);
    let mut curve_op = json!({"definition":{"kind":"helix","value":{}}});
    assert!(curve(&curve_op, &binder)
        .unwrap_err()
        .contains("placement.resolved"));
    curve_op["definition"]["value"]["placement"] = document("pitch_height", "right")["design"]
        ["features"][1]["definition"]["operation"]["value"]["helix"]["placement"]
        .clone();
    assert!(curve(&curve_op, &binder).unwrap_err().contains("radius"));
    curve_op["definition"]["value"]["radius"] = json!({"kind":"literal","value":9.0});
    assert!(curve(&curve_op, &binder)
        .unwrap_err()
        .contains("law values"));
    curve_op["definition"]["value"]["shape"] = json!({"kind":"helix","value":{"law":{"kind":"pitch_turns","value":{"pitch":{"kind":"literal","value":3.0}}}}});
    assert!(curve(&curve_op, &binder)
        .unwrap_err()
        .contains("turns is missing"));
    curve_op["definition"]["value"]["shape"]["value"]["law"]["value"]["turns"] =
        json!({"kind":"literal","value":2.0});
    assert!(curve(&curve_op, &binder)
        .unwrap_err()
        .contains("standalone helix curves are not supported yet"));
}
