use super::*;

fn selection(kind: &str, id: &str) -> Value {
    json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":kind,"value":id}}]}})
}
fn document() -> Value {
    json!({"design":{
        "sketches":[{"id":"s","owner":"r"}],
        "sketch_entities":[{"id":"axis","sketch":"s","definition":{"kind":"free","value":{"kind":"line"}}}],
        "scopes":[ {"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"r"}],"rollback":{"kind":"end"}}}],
        "features":[{"id":"r","name":"Turn","suppressed":{"kind":"literal","value":false},"definition":{"operation":{"kind":"revolve","value":{
            "profile":selection("sketch","s"),
            "axis":{"inputs":[],"after":[],"resolved_in":{},"resolved":{"origin":{"x":0,"y":0,"z":0},"direction":{"x":0,"y":1,"z":0}}},
            "span":{"kind":"between","start":{"kind":"at_origin"},"end":{"kind":"amount","value":{"kind":"literal","value":std::f64::consts::TAU}}},
            "output":{"body":{"kind":"solid"},"boolean":{"kind":"new_body"}},"native_options":{},"source_settings":{}}}}}]}})
}

#[test]
fn design_only_full_turn_preserves_envelope_and_operands() {
    let wire = document();
    let result = read(&ReadView::from_test_document(wire.clone()), "part", |_| {
        panic!("fallback")
    });
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(result.rows.len(), 1);
    assert_eq!(result.rows[0].feature, wire["design"]["features"][0]);
    assert_eq!(result.rows[0].operation["value"]["op"], "new_body");
    assert_eq!(
        result.rows[0].operation["value"]["construction"]["value"]["extent"],
        json!({"kind":"one_sided","termination":{"kind":"angle","angle":std::f64::consts::TAU}})
    );
}

#[test]
fn axis_sources_preserve_normalized_picks_and_placements() {
    for source in ["sketch_entity", "edge", "feature"] {
        let mut wire = document();
        let input = selection(source, "axis");
        wire["design"]["features"][0]["definition"]["operation"]["value"]["axis"]["inputs"] =
            json!([input.clone()]);
        let result = read(&ReadView::from_test_document(wire), "part", |_| vec![]);
        assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
        assert_eq!(result.rows[0].axis_inputs, vec![input]);
        let axis = &result.rows[0].operation["value"]["construction"]["value"]["axis"];
        assert_eq!(axis["direction"], json!({"x":0.0,"y":1.0,"z":0.0}));
        assert_eq!(axis.get("reference").is_some(), source == "sketch_entity");
    }
}

#[test]
fn extents_and_booleans_keep_mapper_refusal_operands() {
    let amount = |v| json!({"kind":"amount","value":{"kind":"literal","value":v}});
    for (span, expected) in [
        (
            json!({"kind":"between","start":{"kind":"at_origin"},"end":amount(1.0)}),
            json!({"kind":"one_sided","termination":{"kind":"angle","angle":1.0}}),
        ),
        (
            json!({"kind":"between","start":amount(1.0),"end":amount(2.0)}),
            json!({"kind":"two_sided","first":{"kind":"angle","angle":2.0},"second":{"kind":"angle","angle":1.0}}),
        ),
        (
            json!({"kind":"symmetric","measure":"per_side","amount":{"kind":"literal","value":1.0}}),
            json!({"kind":"symmetric","termination":{"kind":"angle","angle":2.0}}),
        ),
    ] {
        for op in ["join", "cut", "intersect"] {
            let mut wire = document();
            let value = &mut wire["design"]["features"][0]["definition"]["operation"]["value"];
            value["span"] = span.clone();
            value["output"]["boolean"] = json!({"kind":"apply","op":{"kind":op}});
            let result = read(&ReadView::from_test_document(wire), "part", |_| vec![]);
            assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
            assert_eq!(
                result.rows[0].operation["value"]["construction"]["value"]["extent"],
                expected
            );
            assert_eq!(result.rows[0].operation["value"]["op"], op);
        }
    }
}

#[test]
fn incomplete_axis_falls_back_atomically_with_reason() {
    let mut wire = document();
    wire["design"]["features"][0]["definition"]["operation"]["value"]["axis"]
        .as_object_mut()
        .unwrap()
        .remove("resolved");
    let baseline = vec![Revolve {
        feature: json!({"id":"refused"}),
        operation: json!({"reason":"its revolve axis is not resolved"}),
        profile: Value::Null,
        axis_inputs: vec![],
    }];
    let result = read(&ReadView::from_test_document(wire), "part", |_| {
        baseline.clone()
    });
    assert_eq!(result.source, Source::Legacy);
    assert_eq!(result.rows, baseline);
    assert!(format!("{:?}", result.fallback).contains("axis is not resolved"));
}

#[test]
fn duplicate_ids_unresolved_rules_and_thin_options_do_not_publish_prefixes() {
    for mutation in ["duplicate", "rule", "thin", "scope", "zero"] {
        let mut wire = document();
        match mutation {
            "duplicate" => {
                let row = wire["design"]["features"][0].clone();
                wire["design"]["features"].as_array_mut().unwrap().push(row);
            }
            "rule" => {
                wire["design"]["features"][0]["definition"]["operation"]["value"]["profile"]
                    ["picks"] = json!({"kind":"rule","value":{}})
            }
            "thin" => {
                wire["design"]["features"][0]["definition"]["operation"]["value"]["output"]
                    ["body"] = json!({"kind":"thin"})
            }
            "scope" => {
                let row = wire["design"]["scopes"][0].clone();
                wire["design"]["scopes"].as_array_mut().unwrap().push(row);
            }
            _ => {
                wire["design"]["features"][0]["definition"]["operation"]["value"]["axis"]
                    ["resolved"]["direction"] = json!({"x":0,"y":0,"z":0})
            }
        }
        let result = read(&ReadView::from_test_document(wire), "part", |_| vec![]);
        assert_eq!(result.source, Source::Legacy, "{mutation}");
        assert!(result.fallback.is_some());
    }
}

#[test]
fn cached_rules_keep_the_same_normalized_mapper_operands() {
    let wire = document();
    let expected = read(
        &ReadView::from_test_document(wire.clone()),
        "part",
        |_| vec![],
    );
    let mut cached = wire;
    let profile =
        &mut cached["design"]["features"][0]["definition"]["operation"]["value"]["profile"];
    let picks = profile["picks"]["value"].clone();
    profile["picks"] = json!({"kind":"rule","value":{"resolved":picks}});
    let result = read(&ReadView::from_test_document(cached), "part", |_| vec![]);
    assert_eq!(result.source, Source::Design);
    assert_eq!(result.rows[0].operation, expected.rows[0].operation);
}

#[test]
fn depth_and_record_caps_decline_without_using_partial_results() {
    let mut wire = document();
    let mut deep = Value::Null;
    for _ in 0..70 {
        deep = json!([deep]);
    }
    wire["design"]["features"][0]["source_settings"] = deep;
    let read = read(&ReadView::from_test_document(wire), "part", |_| vec![]);
    assert_eq!(read.source, Source::Legacy);
    assert!(read.fallback.is_some());
}
