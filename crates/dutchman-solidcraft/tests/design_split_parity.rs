//! Internal cross-crate scope transaction proof; no production reader switch.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
use dutchman_core::design_port::{read_splits, ReadView, Source, Split};
use serde_json::{json, Value};
fn selection(id: &str) -> Value {
    let id = body_id(id);
    json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"body","value":id}}]}})
}
fn body_id(id: &str) -> String {
    match id {
        "a" => "synthetic:model:body#1".into(),
        "b" => "synthetic:model:body#2".into(),
        other => other.into(),
    }
}
fn position(side: &str) -> Value {
    json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":"f"}}})
}
fn document() -> Value {
    let delta = json!({"records":{"bodies":[{"id":body_id("a"),"name":"Target"},{"id":body_id("b"),"name":"Tool"}]},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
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
            wire["design"]["features"][0]["definition"]["operation"]["value"]["keep_tools"] =
                json!(keep);
            let result = read_splits(&ReadView::from_test_document(wire), "part", |_| {
                panic!("fallback")
            });
            assert_eq!(result.source, Source::Design);
            assert_eq!(result.rows[0].bodies.len(), 2);
            assert_eq!(result.rows[0].operation["value"]["keep_tools"], keep);
            assert_eq!(
                result.rows[0].operation["value"]["operands"]["target"],
                json!({"kind":"bodies","value":[body_id("a")]})
            );
        }
    }
}
#[test]
fn incomplete_scope_returns_only_legacy_rows_with_reason() {
    let sentinel = Split {
        feature: json!({"id":"legacy"}),
        operation: Value::Null,
        bodies: vec![],
    };
    for mutation in ["missing_state", "duplicate", "unresolved", "split_tool"] {
        let mut wire = document();
        match mutation {
            "missing_state" => wire["design"]["evaluations"] = json!([]),
            "duplicate" => {
                let f = wire["design"]["features"][0].clone();
                wire["design"]["features"].as_array_mut().unwrap().push(f);
            }
            "unresolved" => {
                wire["design"]["features"][0]["definition"]["operation"] =
                    json!({"kind":"unresolved"})
            }
            _ => {
                wire["design"]["features"][0]["definition"]["operation"] = json!({"kind":"split_body","value":{"targets":selection("a"),"tool":{"kind":"sketch","value":"s"}}})
            }
        }
        let result = read_splits(&ReadView::from_test_document(wire), "part", |_| {
            vec![sentinel.clone()]
        });
        assert_eq!(result.source, Source::Legacy);
        assert_eq!(result.rows, vec![sentinel.clone()]);
        assert!(result.fallback.is_some());
    }
}

#[test]
fn normalized_boolean_rows_preserve_mapper_refusals() {
    use dutchman_core::{ir_wire, Model, Report};
    fn mapped(
        operation: Value,
    ) -> (
        Result<Vec<Value>, String>,
        Vec<dutchman_core::FeatureOutcome>,
        Vec<dutchman_core::Loss>,
    ) {
        let mut wire = ir_wire::to_value(&cadmpeg_ir::examples::unit_cube().unwrap()).unwrap();
        wire["model"]["features"] = json!([{"id":"synthetic:model:feature#1","ordinal":0,"name":"Boolean","dependencies":[],"outputs":[],"source_properties":{},"source_content":[],"definition":{"kind":"operation","value":operation}}]);
        let model = Model {
            ir: ir_wire::from_value(wire).unwrap(),
            fidelity: None,
            name: "Boolean proof".into(),
            source_file: None,
            source_step: None,
            configuration_geometry: Default::default(),
            merge_bodies: false,
            openscad: None,
            assembly: None,
        };
        let mut report = Report::default();
        let history = dutchman_solidcraft::mapped_history(&model, &mut report);
        (history.features, history.outcomes, report.losses().to_vec())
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
    let read = read_splits(&ReadView::from_test_document(wire), "part", |_| {
        panic!("fallback")
    });
    assert_eq!(read.source, Source::Design);
    let legacy = json!({"kind":"combine","value":{"op":"cut","keep_tools":true,"operands":{"target":{"kind":"bodies","value":["synthetic:model:body#1"]},"tools":{"kind":"bodies","value":["synthetic:model:body#2"]}}}});
    let expected = mapped(legacy);
    assert!(!expected.1.is_empty());
    assert_eq!(mapped(read.rows[0].operation.clone()), expected);
}

#[test]
fn body_split_tools_are_translated_without_using_final_bodies() {
    let mut wire = document();
    wire["design"]["features"][0]["definition"]["operation"] = json!({"kind":"split_body","value":{"targets":selection("a"),"tool":{"kind":"body","value":selection("b")}}});
    let read = read_splits(&ReadView::from_test_document(wire), "part", |_| {
        panic!("fallback")
    });
    assert_eq!(read.source, Source::Design);
    assert_eq!(read.rows[0].bodies.len(), 2);
    assert_eq!(
        read.rows[0].operation["value"]["tool"],
        json!({"kind":"body","value":{"kind":"bodies","value":[body_id("b")]}})
    );
}

#[test]
fn selection_options_and_repeated_picks_decline_the_entire_scope() {
    for mutation in [
        "repeat",
        "native",
        "result",
        "instance",
        "option",
        "empty",
        "missing_body",
    ] {
        let mut wire = document();
        let target = &mut wire["design"]["features"][0]["definition"]["operation"]["value"]
            ["operands"]["target"];
        match mutation {
            "repeat" => {
                let pick = target["picks"]["value"][0].clone();
                target["picks"]["value"].as_array_mut().unwrap().push(pick);
            }
            "native" => target["native"] = json!({}),
            "result" => target["at"] = json!({"kind":"result"}),
            "instance" => target["picks"]["value"][0]["instance"] = json!([]),
            "option" => target["unknown"] = json!(true),
            "empty" => target["picks"]["value"] = json!([]),
            _ => *target = selection("synthetic:model:body#99"),
        }
        let read = read_splits(&ReadView::from_test_document(wire), "part", |_| vec![]);
        assert_eq!(read.source, Source::Legacy, "{mutation}");
        assert!(read.rows.is_empty());
        assert!(read.fallback.is_some());
    }
}

#[test]
fn a_late_unresolved_operation_discards_a_complete_boolean_prefix() {
    let mut wire = document();
    wire["design"]["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"feature","value":"later"}));
    wire["design"]["features"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"later","definition":{"operation":{"kind":"unresolved"}}}));
    let sentinel = Split {
        feature: json!({"id":"legacy"}),
        operation: Value::Null,
        bodies: vec![],
    };
    let result = read_splits(&ReadView::from_test_document(wire), "part", |_| {
        vec![sentinel.clone()]
    });
    assert_eq!(result.source, Source::Legacy);
    assert_eq!(result.rows, vec![sentinel]);
    assert!(result.fallback.is_some());
}

#[test]
fn deeply_nested_operation_options_fall_back_before_traversal() {
    let mut wire = document();
    let mut nested = Value::Null;
    for _ in 0..70 {
        nested = json!({"next":nested});
    }
    wire["design"]["features"][0]["definition"]["operation"]["value"]["source_settings"] = nested;
    let result = read_splits(&ReadView::from_test_document(wire), "part", |_| vec![]);
    assert_eq!(result.source, Source::Legacy);
    assert!(result.fallback.is_some());
}
