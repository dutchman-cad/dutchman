//! Revolve reader parity through the test-only core boundary.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
use dutchman_core::design_port::{read_revolves, ReadView, Source};
use dutchman_core::{ir_wire, FeatureOutcome, Loss, Model, Report};
use serde_json::{json, Value};
fn document() -> Value {
    let mut wire = ir_wire::to_value(&cadmpeg_ir::examples::unit_cube().unwrap()).unwrap();
    wire["model"]["features"] = json!([{"id":"f","ordinal":0,"name":"Sketch","dependencies":[],"outputs":[],"source_properties":{},"source_content":[],"definition":{"kind":"operation","value":{"kind":"sketch","value":{"sketch":{"kind":"planar","sketch":"s"}}}}}]);
    wire["model"]["sketches"] = json!([{"id":"s","name":"Sketch","placement":{"kind":"resolved","frame":{"origin":{"x":0,"y":0,"z":0},"normal":{"x":0,"y":0,"z":1},"u_axis":{"x":1,"y":0,"z":0}}},"profiles":[]}]);
    wire["model"]["sketch_entities"] = json!([
        {"id":"a","sketch":"s","construction":false,"endpoint_refs":[],"geometry":{"kind":"line","start":{"u":0,"v":0},"end":{"u":4,"v":0}}},
        {"id":"b","sketch":"s","construction":false,"endpoint_refs":[],"geometry":{"kind":"circle","center":{"u":0,"v":0},"radius":2}}
    ]);
    // Horizontal circle: a deliberately unmappable neutral relation, to prove loss rows.
    wire["model"]["sketch_constraints"] = json!([
        {"id":"c0","name":"Level","sketch":"s","definition":{"kind":"horizontal","entity":"a"}},
        {"id":"c1","name":"Circle level","sketch":"s","definition":{"kind":"horizontal","entity":"b"}}
    ]);
    wire["design"] = json!({
        "scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"f"}],"rollback":{"kind":"end"}}}],
        "features":[{"id":"f"}],
        "sketches":[{"id":"s","owner":"f","plane":{"kind":"placed","resolved":{"origin":[0,0,0],"x_axis":[1,0,0],"z_axis":[0,0,1]}}}],
        "sketch_entities":[
            {"id":"a","sketch":"s","construction":false,"roles":[],"definition":{"kind":"free","value":{"kind":"line","value":{"start":{"u":0,"v":0},"end":{"u":4,"v":0}}}}},
            {"id":"b","sketch":"s","construction":false,"roles":[],"definition":{"kind":"free","value":{"kind":"circle","value":{"center":{"u":0,"v":0},"radius":2}}}}
        ],
        "sketch_constraints":[
            {"id":"c0","name":"Level","sketch":"s","relation":{"kind":"horizontal","value":{"a":{"kind":"entity","value":"a"}}}},
            {"id":"c1","name":"Circle level","sketch":"s","relation":{"kind":"horizontal","value":{"a":{"kind":"entity","value":"b"}}}}
        ]
    });
    qualify(&mut wire);
    wire
}
fn qualify(value: &mut Value) {
    match value {
        Value::String(id) => {
            let qualified = match id.as_str() {
                "f" => Some("synthetic:model:feature#1"),
                "s" => Some("synthetic:model:sketch#1"),
                "a" => Some("synthetic:model:sketch-entity#1"),
                "b" => Some("synthetic:model:sketch-entity#2"),
                "c0" => Some("synthetic:model:sketch-constraint#1"),
                "c1" => Some("synthetic:model:sketch-constraint#2"),
                _ => None,
            };
            if let Some(qualified) = qualified {
                *id = qualified.into();
            }
        }
        Value::Array(values) => values.iter_mut().for_each(qualify),
        Value::Object(values) => values.values_mut().for_each(qualify),
        _ => (),
    }
}
fn mapped(mut wire: Value) -> (Value, Vec<FeatureOutcome>, Vec<Loss>) {
    // The proof applies only the internal reader's rows. Do not invoke production projection.
    wire["design"] =
        ir_wire::to_value(&cadmpeg_ir::examples::unit_cube().unwrap()).unwrap()["design"].clone();
    let model = Model {
        ir: ir_wire::from_value(wire).unwrap(),
        fidelity: None,
        name: "Sketch proof".into(),
        source_file: None,
        source_step: None,
        configuration_geometry: Default::default(),
        merge_bodies: false,
        openscad: None,
        assembly: None,
    };
    let mut report = Report::default();
    let mapped = dutchman_solidcraft::mapped_history(&model, &mut report);
    let rows = json!({"features":mapped.features,"sketches":mapped.sketches,
        "parameters":mapped.parameter_values});
    (rows, mapped.outcomes, report.losses().to_vec())
}

#[test]
fn revolve_rows_and_refusals_match_the_legacy_mapper() {
    for source in ["sketch_entity", "edge", "feature"] {
        for extent in [
            json!({"kind":"symmetric","termination":{"kind":"angle","angle":2.0}}),
            json!({"kind":"one_sided","termination":{"kind":"angle","angle":std::f64::consts::TAU}}),
            json!({"kind":"one_sided","termination":{"kind":"angle","angle":1.0}}),
            json!({"kind":"two_sided","first":{"kind":"angle","angle":2.0},"second":{"kind":"angle","angle":1.0}}),
        ] {
            let mut wire = document();
            let sketch = "synthetic:model:sketch#1";
            let axis =
                json!({"origin":{"x":0.0,"y":0.0,"z":0.0},"direction":{"x":0.0,"y":1.0,"z":0.0}});
            let legacy = json!({"kind":"revolve","value":{"op":"new_body","construction":{"kind":"resolved","value":{"profile":{"kind":"sketch","value":sketch},"axis":axis,"extent":extent,"solid":true}}}});
            let row = json!({"id":"synthetic:model:feature#2","ordinal":1,"name":"Turn","suppressed":false,"dependencies":[],"outputs":[],"source_properties":{},"source_content":[],"definition":{"kind":"operation","value":legacy}});
            wire["model"]["features"].as_array_mut().unwrap().push(row);
            wire["design"]["containers"][0]["value"]["members"]
                .as_array_mut()
                .unwrap()
                .push(json!({"kind":"feature","value":"synthetic:model:feature#2"}));
            let end = |v| json!({"kind":"amount","value":{"kind":"literal","value":v}});
            let span = if extent["kind"] == "symmetric" {
                json!({"kind":"symmetric","measure":"total","amount":{"kind":"literal","value":2.0}})
            } else if extent["kind"] == "two_sided" {
                json!({"kind":"between","start":end(1.0),"end":end(2.0)})
            } else {
                json!({"kind":"between","start":{"kind":"at_origin"},"end":end(extent["termination"]["angle"].as_f64().unwrap())})
            };
            wire["design"]["features"][0]["definition"] =
                json!({"operation":{"kind":"sketch","value":sketch}});
            wire["design"]["features"].as_array_mut().unwrap().push(json!({"id":"synthetic:model:feature#2","name":"Turn","definition":{"operation":{"kind":"revolve","value":{
            "profile":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch","value":sketch}}]}},
            "axis":{"inputs":[],"resolved_in":{},"resolved":axis},"span":span,
            "output":{"body":{"kind":"solid"},"boolean":{"kind":"new_body"}}}}}}));
            let axis_id = "synthetic:model:sketch-entity#3";
            if source == "sketch_entity" {
                wire["model"]["sketch_entities"].as_array_mut().unwrap().push(json!({"id":axis_id,"sketch":sketch,"construction":true,"endpoint_refs":[],"geometry":{"kind":"line","start":{"u":0.0,"v":0.0},"end":{"u":0.0,"v":1.0}}}));
                wire["design"]["sketch_entities"].as_array_mut().unwrap().push(json!({"id":axis_id,"sketch":sketch,"construction":true,"roles":[],"definition":{"kind":"free","value":{"kind":"line","value":{"start":{"u":0.0,"v":0.0},"end":{"u":0.0,"v":1.0}}}}}));
                wire["model"]["features"][1]["definition"]["value"]["value"]["construction"]
                    ["value"]["axis"]["reference"] =
                    json!({"kind":"sketch_curves","value":{"sketch":sketch,"curves":[axis_id]}});
            }
            wire["design"]["features"][1]["definition"]["operation"]["value"]["axis"]["inputs"] = json!([{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":source,"value":axis_id}}]}}]);
            let legacy = wire["model"]["features"][1]["definition"]["value"].clone();
            let expected = mapped(wire.clone());
            for design_only in [false, true] {
                let mut input = wire.clone();
                if design_only {
                    input.as_object_mut().unwrap().remove("model");
                }
                let read = read_revolves(&ReadView::from_test_document(input), "part", |_| {
                    panic!("unexpected fallback")
                });
                assert_eq!(read.source, Source::Design, "{:?}", read.fallback);
                assert_eq!(read.rows.len(), 1);
                assert_eq!(read.rows[0].operation, legacy);
                let mut actual = wire.clone();
                actual["model"]["features"][1]["definition"]["value"] =
                    read.rows[0].operation.clone();
                assert_eq!(mapped(actual), expected);
            }
        }
    }
}
