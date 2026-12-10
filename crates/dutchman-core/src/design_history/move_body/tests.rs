use super::*;
fn position(id: &str, side: &str) -> Value {
    if side == "before" {
        json!({"kind":"state","value":{"kind":"start","value":"root"}})
    } else {
        super::position(id)
    }
}
fn document() -> Value {
    let delta = json!({"records":{"bodies":[{"id":"synthetic:model:body#1"}]},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
    json!({"design":{
        "scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"f"}]}}],
        "features":[{"id":"f","name":"Move","definition":{"operation":{"kind":"transform_bodies","value":{
            "bodies":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"entity","value":{"kind":"generated","value":{"kind":"body","feature":"synthetic:model:feature#1"}}},"resolved":[{"kind":"body","value":"synthetic:model:body#1"}]}]}},
            "mode":{"kind":"move"},"native_options":{},"source_settings":{},
            "transformation":{"steps":[{"kind":"components","value":{"frame":{"inputs":[],"after":[],"resolved_in":{},"resolved":{"origin":{"x":0.0,"y":0.0,"z":0.0},"x_axis":{"x":1.0,"y":0.0,"z":0.0},"y_axis":{"x":0.0,"y":1.0,"z":0.0},"z_axis":{"x":0.0,"y":0.0,"z":1.0}}},"delta":[{"kind":"literal","value":3.0},{"kind":"literal","value":0.0},{"kind":"literal","value":0.0}]}}]}
        }}}}],
        "evaluations":[
            {"id":"in","scope":"part","status":"current","of":position("f","before"),"content":{"base":{"kind":"empty"},"delta":delta}},
            {"id":"out","scope":"part","status":"current","of":position("f","after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":{"records":{},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}}]
    }})
}
#[test]
fn design_only_reads_selected_input_and_result() {
    let view = ReadView::from_test_document(document());
    let result = read(&view, "part", |_| panic!("unexpected fallback"));
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(
        result.rows[0].operation["value"]["translation"],
        xyz([3.0, 0.0, 0.0])
    );
    assert_eq!(result.rows[0].outputs, vec!["synthetic:model:body#1"]);
}
#[test]
fn incomplete_scopes_keep_only_legacy_and_reason() {
    for case in 0..8 {
        let mut wire = document();
        match case {
            0 => wire["design"]["evaluations"][0]["status"] = json!("stale"),
            1 => {
                wire["design"]["evaluations"][0]["content"]["base"] =
                    json!({"kind":"evaluation","value":"out"})
            }
            2 => {
                wire["design"]["features"][0]["definition"]["operation"]["value"]["mode"] =
                    Value::Null
            }
            3 => wire["design"]["features"][0]["unstated"] = json!(["mode"]),
            4 => wire["design"]["evaluations"] = json!([]),
            5 => {
                let f = wire["design"]["features"][0].clone();
                wire["design"]["features"].as_array_mut().unwrap().push(f);
            }
            6 => {
                let s = wire["design"]["scopes"][0].clone();
                wire["design"]["scopes"].as_array_mut().unwrap().push(s);
            }
            _ => {
                wire["design"]["features"][0]["definition"]["operation"]["value"]["bodies"]["at"] =
                    json!({"kind":"result"})
            }
        }
        let sentinel = MoveBody {
            feature: json!("legacy"),
            operation: Value::Null,
            outputs: vec![],
        };
        let result = read(&ReadView::from_test_document(wire), "part", |_| {
            vec![sentinel.clone()]
        });
        assert_eq!(result.source, Source::Legacy, "case {case}");
        assert!(result.fallback.is_some());
        assert_eq!(result.rows, vec![sentinel]);
    }
}
#[test]
fn motion_kinds_preserve_pivot_and_refuse_unread_steps() {
    let construction = |p: Value| json!({"inputs":[],"after":[],"resolved_in":{},"resolved":p});
    let translation=motion(&json!({"steps":[{"kind":"point_to_point","value":{"from":construction(json!([1.0,2.0,3.0])),"to":construction(json!([4.0,1.0,3.0]))}}]})).unwrap();
    assert_eq!(translation.0, [3.0, -1.0, 0.0]);
    for kind in ["scale", "native", "constrained", "frame_to_frame", "fixed"] {
        assert!(motion(&json!({"steps":[{"kind":kind,"value":{}}]}))
            .unwrap_err()
            .contains(kind));
    }
    let rotation=motion(&json!({"steps":[{"kind":"rotate","value":{"axis":construction(json!({"origin":[2.0,1.0,0.0],"direction":[0.0,0.0,1.0]})),"angle":{"kind":"literal","value":1.0}}}]})).unwrap();
    assert_eq!(rotation.1.unwrap()["origin"], xyz([2.0, 1.0, 0.0]));
}
#[test]
fn a_failed_second_feature_discards_the_successful_prefix() {
    let mut wire = document();
    wire["design"]["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"feature","value":"later"}));
    wire["design"]["features"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"later","definition":{"operation":{"kind":"unresolved"}}}));
    let result = read(&ReadView::from_test_document(wire), "part", |_| vec![]);
    assert_eq!(result.source, Source::Legacy);
    assert!(result.rows.is_empty());
    assert!(format!("{:?}", result.fallback).contains("not resolved"));
}
#[test]
fn document_value_depth_and_record_counts_are_bounded() {
    let mut wire = document();
    let mut nested = Value::Null;
    for _ in 0..70 {
        nested = json!([nested]);
    }
    wire["design"]["features"][0]["extra"] = nested;
    let result = read(&ReadView::from_test_document(wire), "part", |_| vec![]);
    assert_eq!(result.source, Source::Legacy);
    let mut wire = document();
    wire["design"]["features"] = json!(vec![json!({"id":"f"}); 100_001]);
    let result = read(&ReadView::from_test_document(wire), "part", |_| vec![]);
    assert!(format!("{:?}", result.fallback).contains("too many"));
}
#[test]
fn missing_optional_facts_and_unsupported_transforms_fall_back_by_name() {
    for (key, value, reason) in [
        (
            "mode",
            json!({"kind":"copy","count":{"kind":"literal","value":1}}),
            "divisions",
        ),
        (
            "transformation",
            json!({"steps":[{"kind":"components","value":{"delta":[{"kind":"literal","value":0.0},{"kind":"literal","value":0.0},{"kind":"literal","value":0.0}]}}]}),
            "construction",
        ),
        (
            "transformation",
            json!({"steps":[{"kind":"native","value":"synthetic motion"}]}),
            "native",
        ),
    ] {
        let mut wire = document();
        wire["design"]["features"][0]["definition"]["operation"]["value"][key] = value;
        let result = read(&ReadView::from_test_document(wire), "part", |_| vec![]);
        assert_eq!(result.source, Source::Legacy);
        assert!(
            format!("{:?}", result.fallback).contains(reason),
            "{:?}",
            result.fallback
        );
    }
}
#[test]
fn input_body_identity_is_not_inferred_from_the_final_result() {
    let mut wire = document();
    wire["design"]["evaluations"][0]["content"]["delta"]["records"] = json!({});
    wire["design"]["evaluations"][1]["content"]["delta"]["records"] =
        json!({"bodies":[{"id":"synthetic:model:body#1"}]});
    let result = read(&ReadView::from_test_document(wire), "part", |_| vec![]);
    assert_eq!(result.source, Source::Legacy);
    assert!(format!("{:?}", result.fallback).contains("input state"));
}

#[test]
fn incomplete_copy_results_fall_back_instead_of_inventing_output_identities() {
    for missing_source in [false, true] {
        let mut wire = document();
        let count = if missing_source { 1 } else { 2 };
        wire["design"]["features"][0]["definition"]["operation"]["value"]["mode"] = json!({"kind":"copy","count":{"kind":"literal","value":count},"divisions":{"kind":"literal","value":1}});
        wire["design"]["evaluations"][1]["content"]["delta"]["records"] =
            json!({"bodies":[{"id":"copy"}]});
        if missing_source {
            wire["design"]["evaluations"][1]["content"]["delta"]["removed"] =
                json!([{"kind":"body","value":"synthetic:model:body#1"}]);
        }
        let result = read(&ReadView::from_test_document(wire), "part", |_| vec![]);
        assert_eq!(result.source, Source::Legacy);
        let reason = format!("{:?}", result.fallback);
        assert!(reason.contains(if missing_source {
            "does not survive"
        } else {
            "not complete"
        }));
    }
}

#[test]
fn input_positions_follow_direct_membership_and_container_starts() {
    for nested in [false, true] {
        let mut wire = document();
        if nested {
            wire["design"]["containers"][0]["value"]["members"] =
                json!([{"kind":"container","value":"child"}]);
            wire["design"]["containers"].as_array_mut().unwrap().push(json!({"kind":"ordered","value":{"id":"child","members":[{"kind":"feature","value":"f"}]}}));
            wire["design"]["evaluations"][0]["of"] =
                json!({"kind":"state","value":{"kind":"start","value":"child"}});
        } else {
            wire["design"]["containers"][0]["value"]["members"] = json!([
                {"kind":"feature","value":"earlier"},
                {"kind":"feature","value":"f"}
            ]);
            wire["design"]["features"].as_array_mut().unwrap().push(
                json!({"id":"earlier","definition":{"operation":{"kind":"datum","value":{}}}}),
            );
            wire["design"]["evaluations"][0]["of"] = position("earlier", "after");
        }
        let result = read(&ReadView::from_test_document(wire), "part", |_| vec![]);
        assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
        assert_eq!(result.rows.len(), 1);
    }
}
