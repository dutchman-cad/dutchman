//! Internal cross-crate scope transaction proof; no production reader switch.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
use dutchman_core::design_port::{read_splits, ReadView, Source, Split};
use serde_json::{json, Value};
fn selection(id: &str) -> Value { json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"body","value":id}}]}}) }
fn position(side: &str) -> Value { json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":"f"}}}) }
fn document() -> Value {
    let delta = json!({"records":{"bodies":[{"id":"a","name":"Target"},{"id":"b","name":"Tool"}]},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
    json!({"design":{
        "scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"f"}]}}],
        "features":[{"id":"f","name":"Boolean","definition":{"operation":{"kind":"combine","value":{"operands":{"target":selection("a"),"tools":selection("b")},"op":"cut","keep_tools":true}}}}],
        "evaluations":[
            {"id":"in","scope":"part","status":"current","of":position("before"),"content":{"base":{"kind":"empty"},"delta":delta}},
            {"id":"out","scope":"part","status":"current","of":position("after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":delta}}
        ]}})
}
#[test]
fn boolean_reads_input_bodies_and_keeps_tools_without_legacy() {
    for op in ["join", "cut", "intersect"] {
        for keep in [false, true] {
            let mut wire = document();
            wire["design"]["features"][0]["definition"]["operation"]["value"]["op"] = json!(op);
            wire["design"]["features"][0]["definition"]["operation"]["value"]["keep_tools"] = json!(keep);
            let result = read_splits(&ReadView::from_test_document(wire), "part", |_| panic!("fallback"));
            assert_eq!(result.source, Source::Design);
            assert_eq!(result.rows[0].bodies.len(), 2);
            assert_eq!(result.rows[0].operation["value"]["keep_tools"], keep);
            assert_eq!(result.rows[0].operation["value"]["operands"]["target"], json!({"kind":"bodies","value":["a"]}));
        }
    }
}
#[test]
fn incomplete_scope_returns_only_legacy_rows_with_reason() {
    let sentinel = Split { feature: json!({"id":"legacy"}), operation: Value::Null, bodies: vec![] };
    for mutation in ["missing_state", "duplicate", "unresolved", "split_tool"] {
        let mut wire = document();
        match mutation {
            "missing_state" => wire["design"]["evaluations"] = json!([]),
            "duplicate" => { let f = wire["design"]["features"][0].clone(); wire["design"]["features"].as_array_mut().unwrap().push(f); },
            "unresolved" => wire["design"]["features"][0]["definition"]["operation"] = json!({"kind":"unresolved"}),
            _ => wire["design"]["features"][0]["definition"]["operation"] = json!({"kind":"split_body","value":{"targets":selection("a"),"tool":{"kind":"sketch","value":"s"}}}),
        }
        let result = read_splits(&ReadView::from_test_document(wire), "part", |_| vec![sentinel.clone()]);
        assert_eq!(result.source, Source::Legacy);
        assert_eq!(result.rows, vec![sentinel.clone()]);
        assert!(result.fallback.is_some());
    }
}

#[test]
fn normalized_boolean_rows_preserve_mapper_refusals() {
    use dutchman_core::{ir_wire, Model, Report};
    fn mapped(operation: Value) -> Value {
        let mut wire = ir_wire::to_value(&cadmpeg_ir::examples::unit_cube().unwrap()).unwrap();
        wire["model"]["features"] = json!([{"id":"synthetic:model:feature#1","ordinal":0,"name":"Boolean","dependencies":[],"outputs":[],"source_properties":{},"source_content":[],"definition":{"kind":"operation","value":operation}}]);
        let model = Model { ir: ir_wire::from_value(wire).unwrap(), fidelity: None, name: "Boolean proof".into(), source_file: None, source_step: None, configuration_geometry: Default::default(), merge_bodies: false, openscad: None, assembly: None };
        let mut report = Report::default();
        let history = dutchman_solidcraft::mapped_history(&model, &mut report);
        json!({"features":history.features,"outcomes":history.outcomes,"losses":report.losses()})
    }
    let mut wire = document();
    // Qualify identities for the real legacy parser, retaining generic dimensions.
    fn qualify(v: &mut Value) {
        match v {
            Value::String(v) if v == "a" => *v = "synthetic:model:body#1".into(),
            Value::String(v) if v == "b" => *v = "synthetic:model:body#2".into(),
            Value::Array(v) => v.iter_mut().for_each(qualify),
            Value::Object(v) => v.values_mut().for_each(qualify),
            _ => (),
        }
    }
    qualify(&mut wire);
    let read = read_splits(&ReadView::from_test_document(wire), "part", |_| panic!("fallback"));
    assert_eq!(read.source, Source::Design);
    let legacy = json!({"kind":"combine","value":{"op":"cut","keep_tools":true,"operands":{"target":{"kind":"bodies","value":["synthetic:model:body#1"]},"tools":{"kind":"bodies","value":["synthetic:model:body#2"]}}}});
    let expected = mapped(legacy);
    assert!(!expected["outcomes"].as_array().unwrap().is_empty());
    assert_eq!(mapped(read.rows[0].operation.clone()), expected);
}
