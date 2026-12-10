use super::*;
use crate::ir_read::Fallback;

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

fn baseline(doc: &Value, law: &str, left: bool) -> Vec<Helix> {
    vec![Helix {
        feature: doc["design"]["features"][1].clone(),
        definition: json!({"op":"new_body","construction":{
        "profile":{"kind":"sketch","value":"test:model:sketch#s"},"axis_origin":{"x":0.0,"y":0.0,"z":0.0},
        "axis_direction":{"x":0.0,"y":0.0,"z":1.0},"law":law,"pitch":5.0,"travel":{"kind":"axial","height":20.0},
        "turns":4.0,"cone_angle":0.0,"left_handed":left,"reversed":false}}),
    }]
}

#[test]
fn all_laws_and_hands_keep_ordered_rows_with_and_without_legacy() {
    for (law, legacy) in [
        ("pitch_height", "pitch_height_angle"),
        ("pitch_turns", "pitch_turns_angle"),
        ("height_turns", "height_turns_angle"),
    ] {
        for hand in ["left", "right"] {
            let mut doc = document(law, hand);
            let values = &mut doc["design"]["features"][1]["definition"]["operation"]["value"]
                ["helix"]["shape"]["value"]["law"]["value"];
            if law == "pitch_turns" {
                values.as_object_mut().unwrap().remove("height");
            }
            if law == "height_turns" {
                values.as_object_mut().unwrap().remove("pitch");
            }
            if law != "pitch_height" {
                values["turns"] = json!({"kind":"literal","value":4.0});
            }
            let expected = baseline(&doc, legacy, hand == "left");
            for legacy_present in [true, false] {
                if legacy_present {
                    doc["model"] =
                        json!({"features":expected.iter().map(|r| &r.feature).collect::<Vec<_>>()});
                } else {
                    doc.as_object_mut().unwrap().remove("model");
                }
                let result = read(&ReadView::from_test_document(doc.clone()), "part", |_| {
                    expected.clone()
                });
                assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
                assert_eq!(result.rows, expected);
            }
        }
    }
}

#[test]
fn unresolved_section_and_missing_state_fall_back_atomically() {
    for missing_state in [false, true] {
        let mut doc = document("pitch_height", "right");
        let expected = baseline(&doc, "pitch_height_angle", false);
        if missing_state {
            doc["design"]["evaluations"] = json!([]);
        } else {
            doc["design"]["features"][1]["definition"]["operation"]["value"]["section"]["picks"]
                ["value"] = json!([]);
        }
        let result = read(&ReadView::from_test_document(doc), "part", |_| {
            expected.clone()
        });
        assert_eq!(result.source, Source::Legacy);
        assert_eq!(result.rows, expected);
        assert!(matches!(result.fallback, Some(Fallback::Incomplete(_))));
    }
}

#[test]
fn duplicate_ids_scope_collisions_and_cycles_are_refused() {
    for case in 0..3 {
        let mut doc = document("pitch_height", "right");
        match case {
            0 => {
                let row = doc["design"]["features"][1].clone();
                doc["design"]["features"].as_array_mut().unwrap().push(row);
            }
            1 => {
                let row = doc["design"]["scopes"][0].clone();
                doc["design"]["scopes"].as_array_mut().unwrap().push(row);
            }
            _ => {
                doc["design"]["containers"][0]["value"]["members"] =
                    json!([{"kind":"container","value":"root"}])
            }
        }
        let result = read(&ReadView::from_test_document(doc), "part", |_| vec![]);
        assert_eq!(result.source, Source::Legacy);
        assert!(result.fallback.is_some());
    }
}

#[test]
fn unsupported_options_stale_states_and_parameter_bindings_keep_the_reason() {
    for case in 0..6 {
        let mut doc = document("pitch_height", "right");
        let expected = baseline(&doc, "pitch_height_angle", false);
        let operation = &mut doc["design"]["features"][1]["definition"]["operation"]["value"];
        match case {
            0 => {
                operation["helix"]["shape"]["value"]["law"]["value"]["pitch"] =
                    json!({"kind":"parameter","value":"test:model:parameter#p"})
            }
            1 => {
                operation["helix"]["shape"]["value"]["taper"] =
                    json!({"kind":"angle","value":{"kind":"literal","value":0.1}})
            }
            2 => operation["helix"]["hand"] = Value::Null,
            3 => doc["design"]["evaluations"][1]["status"] = json!("stale"),
            4 => doc["design"]["sketches"][0]["owner"] = json!("later"),
            _ => {
                operation["section"]["picks"]["value"][0]["context"] =
                    json!({"kind":"occurrence","value":[]})
            }
        }
        let result = read(&ReadView::from_test_document(doc), "part", |_| {
            expected.clone()
        });
        assert_eq!(result.source, Source::Legacy);
        assert_eq!(result.rows, expected);
        assert!(
            matches!(result.fallback, Some(Fallback::Incomplete(ref reason)) if !reason.is_empty())
        );
    }
}

#[test]
fn excessive_nested_constructions_decline_before_deserialization() {
    let mut doc = document("pitch_height", "right");
    let mut nested = Value::Null;
    for _ in 0..70 {
        nested = json!({"nested":nested});
    }
    doc["design"]["features"][1]["nested"] = nested;
    let result = read(&ReadView::from_test_document(doc), "part", |_| vec![]);
    assert_eq!(result.source, Source::Legacy);
    assert!(matches!(result.fallback, Some(Fallback::Incomplete(_))));
}
