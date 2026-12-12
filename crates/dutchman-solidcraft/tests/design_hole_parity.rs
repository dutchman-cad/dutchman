//! Cross-crate hole proof through the internal test feature.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
use dutchman_core::design_port::{read_holes, ReadView, Source};
use dutchman_core::{ir_wire, FeatureOutcome, Loss, Model, Report};
use serde_json::{json, Value};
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
    let rows = json!({"features":mapped.features.as_ref().unwrap(),"sketches":mapped.sketches,
        "parameters":mapped.parameter_values});
    (rows, mapped.outcomes, report.losses().to_vec())
}

#[test]
fn spatial_hole_rows_match_legacy_without_legacy_design_inputs() {
    for tapped in [false, true] {
        for blind in [false, true] {
            for head in [
                json!({"kind":"plain"}),
                json!({"kind":"counterbore","value":{"diameter":{"kind":"literal","value":8},"depth":{"kind":"literal","value":2}}}),
                json!({"kind":"countersink","value":{"diameter":{"kind":"literal","value":8},"angle":{"kind":"literal","value":1.57}}}),
            ] {
                let point = json!({"x":2,"y":3,"z":0});
                let direction = json!({"x":0,"y":0,"z":-1});
                let construction = |value: Value| json!({"inputs":[],"after":[],"resolved_in":{},"resolved":value});
                let mut design = json!({"scopes":[{"definition":"part","roots":["root"]}],
                "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"synthetic:model:feature#1"}],"rollback":{"kind":"end"}}}],
                "features":[{"id":"synthetic:model:feature#1","name":"Hole","definition":{"operation":{"kind":"hole","value":{
                    "positions":{"kind":"placed","value":[construction(point.clone())]},
                    "direction":construction(direction.clone()),
                    "shape":{"kind":"bore","diameter":{"kind":"literal","value":5},"head":head},
                    "extent":{"kind":"through_all"},"series":[],"native_options":{},"source_settings":{}
                }}}}]});
                let definition = &mut design["features"][0]["definition"]["operation"]["value"];
                if blind {
                    definition["extent"] =
                        json!({"kind":"amount","value":{"kind":"literal","value":6}});
                    definition["shape"]["bottom"] = json!({"kind":"flat"});
                }
                if tapped {
                    definition["thread"] = json!({"standard":{"standard":"ISO","size":{"kind":"literal","value":"M6x1"},"class":"6H"},
                "pitch":{"kind":"literal","value":1},"hand":"left","modeled":{"kind":"literal","value":false},
                "length":{"kind":"blind","value":{"kind":"literal","value":4}}});
                }
                let delta = json!({"records":{},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
                let position = |side| json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":"synthetic:model:feature#1"}}});
                design["evaluations"] = json!([
                    {"id":"before","scope":"part","status":"current","of":position("before"),"content":{"base":{"kind":"empty"},"delta":delta}},
                    {"id":"after","scope":"part","status":"current","of":position("after"),"content":{"base":{"kind":"evaluation","value":"before"},"delta":delta}}
                ]);
                for mutation in ["missing", "stale", "duplicate"] {
                    let mut incomplete = design.clone();
                    match mutation {
                        "missing" => incomplete["evaluations"] = json!([]),
                        "stale" => incomplete["evaluations"][0]["status"] = json!("stale"),
                        _ => {
                            let row = incomplete["features"][0].clone();
                            incomplete["features"].as_array_mut().unwrap().push(row);
                        }
                    }
                    let result = read_holes(
                        &ReadView::from_test_document(json!({"design":incomplete})),
                        "part",
                        |_| vec![],
                    );
                    assert_eq!(result.source, Source::Legacy, "{mutation}");
                    assert!(result.fallback.is_some());
                }
                let read = read_holes(
                    &ReadView::from_test_document(json!({"design":design})),
                    "part",
                    |_| panic!("design-only read fell back"),
                );
                assert_eq!(read.source, Source::Design);
                let row = &read.rows[0];
                assert_eq!(row.feature, design["features"][0]);
                let mut wire =
                    ir_wire::to_value(&cadmpeg_ir::examples::unit_cube().unwrap()).unwrap();
                let mut form = json!({"kind":"simple"});
                if head["kind"] != "plain" {
                    form["kind"] = head["kind"].clone();
                    for key in ["diameter", "depth", "angle"] {
                        if let Some(v) = head["value"].get(key) {
                            form[key] = v["value"].clone();
                        }
                    }
                }
                let mut legacy = json!({"kind":"hole","value":{"placements":[{"kind":"directed","position":point,"direction":direction}],
            "direction":direction,"shape":{"diameter":5,"construction":{"kind":"form","value":{"kind":form}}},"extent":{"kind":"through_all"}}});
                if blind {
                    legacy["value"]["extent"] = json!({"kind":"blind","length":6});
                    legacy["value"]["bottom"] = json!({"kind":"flat"});
                }
                if tapped {
                    legacy["value"]["shape"]["construction"]["value"]["specification"] = json!({
                "kind":"threaded","standard":"ISO","designation":"M6x1","class":"6H","modeled":false,
                "cosmetic":true,"hand":"left","pitch":1,"depth":{"kind":"blind","depth":4}});
                }
                let feature = json!({"id":"synthetic:model:feature#1","ordinal":0,"name":"Hole","dependencies":[],"outputs":[],"source_properties":{},"source_content":[],
            "definition":{"kind":"operation","value":legacy}});
                wire["model"]["features"] = json!([feature]);
                assert_eq!(row.feature["id"], wire["model"]["features"][0]["id"]);
                assert_eq!(row.feature["name"], wire["model"]["features"][0]["name"]);
                let baseline = mapped(wire.clone());
                assert!(
                    baseline.0["features"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|row| row["type"] == "hole"),
                    "the parity proof must map a hole: {:?}",
                    baseline.1
                );
                wire["model"]["features"][0]["definition"]["value"] = row.operation.clone();
                assert_eq!(mapped(wire), baseline);
            }
        }
    }
}

#[test]
fn missing_scope_keeps_the_complete_legacy_refusal() {
    use dutchman_core::design_port::Hole;
    let legacy = vec![Hole {
        feature: json!({"name":"Hole","suppressed":true}),
        operation: json!({"kind":"hole","value":{"extent":{"kind":"unresolved"}}}),
    }];
    let result = read_holes(&ReadView::from_test_document(json!({})), "part", |_| {
        legacy.clone()
    });
    assert_eq!(result.source, Source::Legacy);
    assert_eq!(result.rows, legacy);
    assert!(result.fallback.is_some());
}
