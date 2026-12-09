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
    "features":[{"id":"f","name":"Boolean","definition":{"operation":{"kind":"combine","value":{"target":selection("a"),"tools":selection("b"),"op":{"kind":"cut"},"tools_after":"kept","native_options":{},"source_settings":{}}}}}],
    "evaluations":[
        {"id":"in","scope":"part","status":"current","of":position("before"),"content":{"base":{"kind":"empty"},"delta":delta}},
        {"id":"out","scope":"part","status":"current","of":position("after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":delta}}
    ]}})
}
#[test]
#[ignore = "body picks need a body pick target, which the pinned cadmpeg design layer does not have yet; the reader falls back to the legacy split until the pin moves"]
fn boolean_reads_input_bodies_and_keeps_tools_without_legacy() {
    for op in ["join", "cut", "intersect"] {
        for keep in [false, true] {
            let mut wire = document();
            wire["design"]["evaluations"][1]["content"]["delta"]["records"]["bodies"][0]["name"] =
                json!("Later target");
            wire["design"]["features"][0]["definition"]["operation"]["value"]["op"] =
                json!({"kind":op});
            wire["design"]["features"][0]["definition"]["operation"]["value"]["tools_after"] =
                json!(if keep { "kept" } else { "consumed" });
            let result = read_splits(&ReadView::from_test_document(wire), "part", |_| vec![]);
            assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
            assert_eq!(result.rows[0].bodies.len(), 2);
            assert_eq!(result.rows[0].bodies[0]["name"], "Target");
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
        input_records: Default::default(),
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
                wire["design"]["features"][0]["definition"]["operation"] =
                    split_operation(selection("a"), sketch_selection(), false)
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
#[ignore = "body picks need a body pick target, which the pinned cadmpeg design layer does not have yet; the reader falls back to the legacy split until the pin moves"]
fn normalized_boolean_rows_preserve_mapper_refusals() {
    use dutchman_core::{ir_wire, Model, Report};
    fn mapped(
        operation: Value,
        seeded: bool,
    ) -> (
        Result<Vec<Value>, String>,
        Vec<dutchman_core::FeatureOutcome>,
        Vec<dutchman_core::Loss>,
    ) {
        let mut wire = ir_wire::to_value(&cadmpeg_ir::examples::unit_cube().unwrap()).unwrap();
        wire["model"]["features"] = json!([{"id":"synthetic:model:feature#1","ordinal":0,"name":"Boolean","dependencies":[],"outputs":[],"source_properties":{},"source_content":[],"definition":{"kind":"operation","value":operation}}]);
        if seeded {
            let original = wire["geometry"]["bodies"][0]["id"]
                .as_str()
                .unwrap()
                .to_owned();
            let geometry = wire["geometry"].clone();
            // Two independent copies of the public synthetic cube topology.
            for arena in [
                "points", "vertices", "curves", "edges", "coedges", "loops", "surfaces", "faces",
                "shells", "regions", "bodies",
            ] {
                let first = serde_json::to_string(&geometry[arena])
                    .unwrap()
                    .replace(&original, &body_id("a"));
                let second = serde_json::to_string(&geometry[arena])
                    .unwrap()
                    .replace("synthetic:cube:", "synthetic:tool:")
                    .replace(
                        &original.replace("synthetic:cube:", "synthetic:tool:"),
                        &body_id("b"),
                    );
                let mut rows: Vec<Value> = serde_json::from_str(&first).unwrap();
                rows.extend(serde_json::from_str::<Vec<Value>>(&second).unwrap());
                wire["geometry"][arena] = json!(rows);
            }
            let boolean = wire["model"]["features"][0].clone();
            let seed = |ordinal: u64, body: &str| json!({"id":format!("synthetic:model:feature#{}", ordinal + 2),"ordinal":ordinal,"name":format!("Ball {ordinal}"),"suppressed":false,"outputs":[body_id(body)],"definition":{"kind":"operation","value":{"kind":"sphere","value":{"center":{"x":ordinal as f64 * 3.0,"y":0.0,"z":0.0},"radius":5.0,"op":"new_body"}}},"dependencies":[],"source_properties":{},"source_content":[]});
            wire["model"]["features"] = json!([seed(0, "a"), seed(1, "b"), boolean]);
            wire["model"]["features"][2]["ordinal"] = json!(2);
        }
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
    for op in ["join", "cut", "intersect"] {
        for keep in [false, true] {
            let mut wire = document();
            wire["design"]["features"][0]["definition"]["operation"]["value"]["op"] =
                json!({"kind":op});
            wire["design"]["features"][0]["definition"]["operation"]["value"]["tools_after"] =
                json!(if keep { "kept" } else { "consumed" });
            let read = read_splits(&ReadView::from_test_document(wire), "part", |_| vec![]);
            assert_eq!(read.source, Source::Design, "{:?}", read.fallback);
            let legacy = json!({"kind":"combine","value":{"op":op,"keep_tools":keep,"operands":{"target":{"kind":"bodies","value":[body_id("a")]},"tools":{"kind":"bodies","value":[body_id("b")]}}}});
            for seeded in [false, true] {
                let expected = mapped(legacy.clone(), seeded);
                assert!(!expected.1.is_empty());
                if seeded {
                    assert!(expected
                        .0
                        .as_ref()
                        .unwrap()
                        .iter()
                        .any(|row| row["type"] == "combine"));
                }
                assert_eq!(mapped(read.rows[0].operation.clone(), seeded), expected);
            }
        }
    }
    let mut wire = document();
    wire["design"]["features"][0]["definition"]["operation"] =
        split_operation(selection("a"), selection("b"), false);
    let read = read_splits(&ReadView::from_test_document(wire), "part", |_| vec![]);
    assert_eq!(read.source, Source::Design, "{:?}", read.fallback);
    let legacy = json!({"kind":"split_body","value":{"targets":{"kind":"bodies","value":[body_id("a")]},"tool":{"kind":"body","value":{"kind":"bodies","value":[body_id("b")]}}}});
    for seeded in [false, true] {
        assert_eq!(
            mapped(read.rows[0].operation.clone(), seeded),
            mapped(legacy.clone(), seeded)
        );
    }
}

#[test]
#[ignore = "body picks need a body pick target, which the pinned cadmpeg design layer does not have yet; the reader falls back to the legacy split until the pin moves"]
fn body_split_tools_are_translated_without_using_final_bodies() {
    let mut wire = document();
    wire["design"]["features"][0]["definition"]["operation"] =
        split_operation(selection("a"), selection("b"), false);
    let read = read_splits(&ReadView::from_test_document(wire), "part", |_| vec![]);
    assert_eq!(read.source, Source::Design, "{:?}", read.fallback);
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
        let target =
            &mut wire["design"]["features"][0]["definition"]["operation"]["value"]["target"];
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
        input_records: Default::default(),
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

#[test]
#[ignore = "body picks need a body pick target, which the pinned cadmpeg design layer does not have yet; the reader falls back to the legacy split until the pin moves"]
fn face_tools_and_face_targets_use_only_the_input_state() {
    for face_target in [false, true] {
        let mut wire = document();
        let face = "synthetic:model:face#1";
        for evaluation in wire["design"]["evaluations"].as_array_mut().unwrap() {
            evaluation["content"]["delta"]["records"]["faces"] = json!([{"id":face}]);
        }
        let faces = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"face","value":face}}]}});
        let operation = split_operation(
            if face_target {
                faces.clone()
            } else {
                selection("a")
            },
            faces,
            face_target,
        );
        wire["design"]["features"][0]["definition"]["operation"] = operation;
        let read = read_splits(
            &ReadView::from_test_document(wire.clone()),
            "part",
            |_| vec![],
        );
        assert_eq!(read.source, Source::Design, "{:?}", read.fallback);
        assert_eq!(read.rows[0].input_records["faces"][0]["id"], face);
        assert_eq!(
            read.rows[0].operation["value"]["tool"]["value"]["value"]["faces"],
            json!([face])
        );
        // A result-only face must never satisfy an input selection.
        wire["design"]["evaluations"][0]["content"]["delta"]["records"]["faces"] = json!([]);
        let read = read_splits(&ReadView::from_test_document(wire), "part", |_| vec![]);
        assert_eq!(read.source, Source::Legacy);
        assert!(read.fallback.is_some());
    }
}

#[test]
fn operation_and_tool_options_never_disappear() {
    for mutation in ["operand", "destination", "keep", "method", "tool"] {
        let mut wire = document();
        let value = &mut wire["design"]["features"][0]["definition"]["operation"]["value"];
        match mutation {
            "operand" => value["target"]["unknown"] = json!(true),
            "destination" => value["new_component"] = json!("elsewhere"),
            "keep" => value["tools_after"] = json!("true"),
            "method" => value["method"] = json!({}),
            _ => {
                wire["design"]["features"][0]["definition"]["operation"] = {
                    let mut op = split_operation(selection("a"), selection("b"), false);
                    op["value"]["mode"]["tools"]["unknown"] = json!(true);
                    op
                };
            }
        }
        let read = read_splits(&ReadView::from_test_document(wire), "part", |_| vec![]);
        assert_eq!(read.source, Source::Legacy, "{mutation}");
        assert!(read.fallback.is_some());
    }
}

#[test]
#[ignore = "body picks need a body pick target, which the pinned cadmpeg design layer does not have yet; the reader falls back to the legacy split until the pin moves"]
fn sketches_require_a_complete_earlier_owner() {
    let mut wire = document();
    wire["design"]["features"].as_array_mut().unwrap().insert(
        0,
        json!({"id":"owner","definition":{"operation":{"kind":"sketch","value":"synthetic:model:sketch#1"}}}),
    );
    wire["design"]["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .insert(0, json!({"kind":"feature","value":"owner"}));
    wire["design"]["sketches"] = json!([{"id":"synthetic:model:sketch#1","owner":"owner","name":"Tool sketch","plane":{"kind":"placed","resolved":{"origin":[0,0,0],"x_axis":[1,0,0],"z_axis":[0,0,1]}}}]);
    wire["design"]["features"][1]["definition"]["operation"] =
        split_operation(selection("a"), sketch_selection(), false);
    let read = read_splits(
        &ReadView::from_test_document(wire.clone()),
        "part",
        |_| vec![],
    );
    assert_eq!(read.source, Source::Design, "{:?}", read.fallback);
    assert_eq!(
        read.rows[0].operation["value"]["tool"],
        json!({"kind":"sketch","value":"synthetic:model:sketch#1"})
    );
    wire["design"]["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .reverse();
    let read = read_splits(&ReadView::from_test_document(wire), "part", |_| vec![]);
    assert_eq!(read.source, Source::Legacy);
    assert!(read.fallback.is_some());
}

#[test]
fn legacy_operand_shape_reports_the_design_wire_mismatch() {
    let mut wire = document();
    wire["design"]["features"][0]["definition"]["operation"] = json!({"kind":"combine","value":{"operands":{"target":selection("a"),"tools":selection("b")},"op":"cut","keep_tools":true}});
    let error = serde_json::from_value::<cadmpeg_ir::design::feature::FeatureOperation>(
        wire["design"]["features"][0]["definition"]["operation"].clone(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("keep_tools"), "{error}");
    let read = read_splits(&ReadView::from_test_document(wire), "part", |_| vec![]);
    assert_eq!(read.source, Source::Legacy);
    assert!(format!("{:?}", read.fallback).contains("keep_tools"));
}

fn sketch_selection() -> Value {
    json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch","value":"synthetic:model:sketch#1"}}]}})
}
fn split_operation(targets: Value, tools: Value, extend: bool) -> Value {
    json!({"kind":"split","value":{"mode":{"kind":"by_tools","targets":targets,"tools":{"kind":"geometry","tools":tools,"extend":{"kind":if extend {"extended"} else {"off"}}},"method":{"kind":"intersect"}},"native_options":{},"source_settings":{}}})
}

#[test]
fn body_picks_fall_back_to_the_legacy_split_at_this_pin() {
    let result = read_splits(
        &ReadView::from_test_document(document()),
        "part",
        |_| vec![],
    );
    assert_eq!(result.source, Source::Legacy, "{:?}", result.fallback);
    let reason = format!("{:?}", result.fallback);
    assert!(reason.contains("not completely readable"), "{reason}");
}
