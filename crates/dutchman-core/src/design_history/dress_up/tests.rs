use super::*;
use crate::ir_read::Fallback;
fn doc(family: &str) -> Value {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let geometry = serde_json::to_value(&cube.geometry).unwrap();
    let face = geometry["faces"][0]["id"].as_str().unwrap();
    let pick = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"face","value":face}}]}});
    let operands = if family == "draft" {
        json!({"faces":pick,"angle":{"kind":"literal","value":0.1},"outward":{"kind":"literal","value":false},"anchor":{"kind":"neutral_plane","plane":pick}})
    } else if family == "move_face" {
        json!({"faces":pick,"motion":{"kind":"offset","distance":{"kind":"literal","value":2.0}}})
    } else {
        json!({"removed_faces":pick,"thickness":{"kind":"literal","value":2.0},"outward":{"kind":"literal","value":false}})
    };
    let evaluations: Vec<_> = ["before", "after"].into_iter().map(|side| json!({"id":side,"scope":"part","status":"current","of":{"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":"f"}}},"content":{"base":{"kind":"empty"},"delta":{"records":geometry,"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}})).collect();
    json!({"design":{"scopes":[{"definition":"part","roots":["root"]}],"containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"f"}],"rollback":{"kind":"end"}}}],"features":[{"id":"f","definition":{"operation":{"kind":family,"value":operands}}}],"evaluations":evaluations}})
}
#[test]
fn design_only_draft_and_shell_keep_envelope_and_input_versions() {
    for family in ["draft", "shell", "move_face"] {
        let document = doc(family);
        let view = ReadView::from_test_document(document.clone());
        let read = read(&view, "part", family, |_| vec![]);
        assert_eq!(read.source, Source::Design, "{:?}", read.fallback);
        assert_eq!(read.rows.len(), 1);
        assert_eq!(read.rows[0].feature, document["design"]["features"][0]);
        assert!(!read.rows[0].input["faces"].is_empty());
        assert!(!read.rows[0].topology["edge_geometry"]
            .as_array()
            .unwrap()
            .is_empty());
    }
}
#[test]
fn incomplete_state_and_scope_keep_the_entire_legacy_result() {
    for family in ["draft", "shell", "move_face"] {
        for damage in ["state", "duplicate", "unresolved", "native", "scope"] {
            let mut document = doc(family);
            match damage {
                "state" => document["design"]["evaluations"] = json!([]),
                "duplicate" => {
                    let feature = document["design"]["features"][0].clone();
                    document["design"]["features"]
                        .as_array_mut()
                        .unwrap()
                        .push(feature);
                }
                "scope" => {
                    let scope = document["design"]["scopes"][0].clone();
                    document["design"]["scopes"]
                        .as_array_mut()
                        .unwrap()
                        .push(scope);
                }
                other => {
                    document["design"]["features"][0]["definition"]["operation"] =
                        json!({"kind":other})
                }
            }
            let legacy = vec![DressUp {
                feature: json!({"id":"legacy"}),
                operation: Value::Null,
                topology: Value::Null,
                input: BTreeMap::new(),
            }];
            let view = ReadView::from_test_document(document);
            let result = read(&view, "part", family, |_| legacy.clone());
            assert_eq!(result.source, Source::Legacy, "{family}/{damage}");
            assert_eq!(result.rows, legacy);
            assert!(matches!(
                result.fallback,
                Some(Fallback::Incomplete(_) | Fallback::AmbiguousScope)
            ));
        }
    }
}
#[test]
fn selection_rejects_wrong_state_duplicates_instances_and_missing_faces() {
    let records = BTreeMap::from([(
        "faces".into(),
        BTreeMap::from([("face".into(), json!({"id":"face"}))]),
    )]);
    for pick in [
        json!({"target":{"kind":"face","value":"missing"}}),
        json!({"target":{"kind":"face","value":"face"},"instance":"other"}),
    ] {
        let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[pick]}});
        assert!(selection_ids(&selection, "face", &records, "f").is_err());
    }
}

#[test]
fn a_readable_prefix_never_survives_an_incomplete_later_feature() {
    let mut document = doc("shell");
    document["design"]["features"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"later","definition":{"operation":{"kind":"unresolved"}}}));
    document["design"]["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"feature","value":"later"}));
    let view = ReadView::from_test_document(document);
    let result = read_shells(&view, "part", |_| vec![]);
    assert_eq!(result.source, Source::Legacy);
    assert!(result.rows.is_empty());
    assert!(format!("{:?}", result.fallback).contains("operands are not resolved"));
}

#[test]
fn stale_states_and_incomplete_boundaries_fall_back_for_each_family() {
    for family in ["draft", "shell", "move_face"] {
        for damage in ["stale", "boundary", "wrong_state", "repeated_pick"] {
            let mut document = doc(family);
            match damage {
                "stale" => document["design"]["evaluations"][0]["status"] = json!("stale"),
                "boundary" => {
                    document["design"]["evaluations"][0]["content"]["delta"]["records"]["coedges"] =
                        json!([])
                }
                other => {
                    let key = if family == "shell" {
                        "removed_faces"
                    } else {
                        "faces"
                    };
                    let selection = &mut document["design"]["features"][0]["definition"]
                        ["operation"]["value"][key];
                    if other == "wrong_state" {
                        selection["at"] = json!({"kind":"result"});
                    } else {
                        let pick = selection["picks"]["value"][0].clone();
                        selection["picks"]["value"]
                            .as_array_mut()
                            .unwrap()
                            .push(pick);
                    }
                }
            }
            let legacy = vec![DressUp {
                feature: json!({"id":"legacy"}),
                operation: Value::Null,
                topology: Value::Null,
                input: BTreeMap::new(),
            }];
            let result = read(
                &ReadView::from_test_document(document),
                "part",
                family,
                |_| legacy.clone(),
            );
            assert_eq!(result.source, Source::Legacy, "{family}/{damage}");
            assert_eq!(result.rows, legacy);
            assert!(result.fallback.is_some());
        }
    }
}
