//! Cross-crate proof using the real core reader behind its test-only feature.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
use dutchman_core::design_port::{read_patterns, ReadView, Source};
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
    let rows = json!({"features":mapped.features,"sketches":mapped.sketches,
        "parameters":mapped.parameter_values});
    (rows, mapped.outcomes, report.losses().to_vec())
}

fn base_document() -> Value {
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
                "f" => Some("synthetic:model:feature#0"),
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

fn run() -> Value {
    json!({"spacing":{"kind":"pitch","value":{"count":{"kind":"literal","value":3},"pitch":{"kind":"literal","value":2.0}}},"increments":[]})
}
fn input(layout: Value, pattern: Value, skipped: bool) -> (Value, Value) {
    let mut wire = base_document();
    let path_sketches = wire["design"]["sketches"].clone();
    let path_entities = wire["design"]["sketch_entities"].clone();
    wire["model"]["sketch_constraints"] = json!([]);
    let id = "synthetic:model:feature#1";
    let row = json!({"id":id,"ordinal":0,"name":"Copies","suppressed":false,"dependencies":[],"outputs":[],"source_properties":{},"source_content":[],"definition":{"kind":"operation","value":{"kind":"pattern","value":{"seeds":[{"kind":"feature","value":"synthetic:model:feature#0"}],"pattern":pattern}}}});
    wire["model"]["features"].as_array_mut().unwrap().push(row);
    wire["design"] = json!({"scopes":[{"definition":"part","roots":["root"]}],"containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"synthetic:model:feature#0"},{"kind":"feature","value":id}]}}],"features":[{"id":"synthetic:model:feature#0","definition":{"operation":{"kind":"datum"}}},{"id":id,"name":"Copies","suppressed":{"kind":"literal","value":false},"definition":{"operation":{"kind":"pattern","value":{"seeds":{"kind":"features","features":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"feature_result","value":"synthetic:model:feature#0"}}]}}},"layout":layout,"instances":{"kind":"implicit","value":if skipped {json!([{"index":[1],"change":{"kind":"skipped"}}])} else {json!([])}},"native_options":{},"source_settings":{}}}}}]});
    wire["design"]["sketches"] = path_sketches;
    wire["design"]["sketch_entities"] = path_entities;
    (wire, json!(id))
}
#[test]
fn design_only_and_dual_layer_rows_and_refusals_match_legacy() {
    for (layout, pattern) in [
        (
            json!({"kind":"linear","value":{"first":{"direction":{"resolved":{"x":1.0,"y":0.0,"z":0.0}},"run":run()}}}),
            json!({"kind":"linear","direction":{"x":1.0,"y":0.0,"z":0.0},"spacing":2.0,"count":3,"omitted_instances":[],"symmetric":false}),
        ),
        (
            json!({"kind":"mirror","value":{"plane":{"resolved":{"origin":{"x":0.0,"y":0.0,"z":0.0},"normal":{"x":0.0,"y":0.0,"z":1.0}}}}}),
            json!({"kind":"mirror","plane_origin":{"x":0.0,"y":0.0,"z":0.0},"plane_normal":{"x":0.0,"y":0.0,"z":1.0}}),
        ),
        (
            json!({"kind":"circular","value":{"axis":{"resolved":{"origin":{"x":0.0,"y":0.0,"z":0.0},"direction":{"x":0.0,"y":0.0,"z":1.0}}},"angular":run()}}),
            json!({"kind":"circular_angles","axis_origin":{"x":0.0,"y":0.0,"z":0.0},"axis_dir":{"x":0.0,"y":0.0,"z":1.0},"angles":[0.0,2.0,4.0]}),
        ),
        (
            json!({"kind":"path","value":{"path":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch","value":"synthetic:model:sketch#1"}}]}},"run":run()}}),
            json!({"kind":"curve_driven","path":{"kind":"sketch","value":"synthetic:model:sketch#1"},"count":3,"spacing":2.0}),
        ),
    ] {
        let (baseline, _) = input(layout, pattern, false);
        let expected = mapped(baseline.clone());
        assert!(
            expected.0["features"]["Ok"]
                .as_array()
                .unwrap_or_else(|| panic!("history did not map: {expected:?}"))
                .iter()
                .any(|row| matches!(row["type"].as_str(), Some("pattern" | "mirror"))),
            "{expected:?}"
        );
        for omit in [false, true] {
            let mut wire = baseline.clone();
            if omit {
                wire.as_object_mut().unwrap().remove("model");
            }
            let view = ReadView::from_test_document(wire);
            let result = read_patterns(&view, "part", |_| panic!("design must be complete"));
            assert_eq!(result.source, Source::Design);
            assert_eq!(result.rows.len(), 1);
            assert_eq!(
                result.rows[0].operation,
                baseline["model"]["features"][1]["definition"]["value"]
            );
            let mut projected = baseline.clone();
            projected["model"]["features"][1]["definition"]["value"] =
                result.rows[0].operation.clone();
            assert_eq!(mapped(projected), expected);
        }
    }
}

#[test]
fn skipped_instance_refusal_matches_legacy() {
    let layout = json!({"kind":"linear","value":{"first":{"direction":{"resolved":{"x":1.0,"y":0.0,"z":0.0}},"run":run()}}});
    let pattern = json!({"kind":"linear","direction":{"x":1.0,"y":0.0,"z":0.0},"spacing":2.0,"count":3,"omitted_instances":[[1,0]],"symmetric":false});
    let (baseline, _) = input(layout, pattern, true);
    let expected = mapped(baseline.clone());
    assert!(
        expected.0["features"]["Err"].is_string(),
        "not refused: {expected:?}"
    );
    let mut design_only = baseline.clone();
    design_only.as_object_mut().unwrap().remove("model");
    let result = read_patterns(&ReadView::from_test_document(design_only), "part", |_| {
        panic!("no fallback")
    });
    assert_eq!(result.source, Source::Design);
    let mut projected = baseline;
    assert_eq!(
        result.rows[0].operation,
        projected["model"]["features"][1]["definition"]["value"]
    );
    projected["model"]["features"][1]["definition"]["value"] = result.rows[0].operation.clone();
    assert_eq!(mapped(projected), expected);
}

#[test]
fn body_and_face_seed_refusals_match_legacy_with_current_states() {
    for (arena, entity) in [("bodies", "body"), ("faces", "face")] {
        let layout = json!({"kind":"linear","value":{"first":{"direction":{"resolved":{"x":1.0,"y":0.0,"z":0.0}},"run":run()}}});
        let pattern = json!({"kind":"linear","direction":{"x":1.0,"y":0.0,"z":0.0},"spacing":2.0,"count":3,"omitted_instances":[],"symmetric":false});
        let (mut baseline, id) = input(layout, pattern, false);
        let picked = format!("synthetic:model:{entity}#99");
        baseline["model"]["features"][1]["definition"]["value"]["value"]["seeds"] =
            json!([{"kind":arena,"value":{"kind":arena,"value":[picked]}}]);
        let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":entity,"value":picked},"resolved":[{"kind":entity,"value":picked}]}]}});
        baseline["design"]["features"][1]["definition"]["operation"]["value"]["seeds"] =
            if arena == "faces" {
                json!({"kind":arena,"value":selection})
            } else {
                json!({"kind":arena,"bodies":selection})
            };
        let mut records = json!({});
        records[arena] = json!([{"id":picked}]);
        let delta = json!({"records":records,"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
        let position = |side| json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}});
        baseline["design"]["evaluations"] = json!([
            {"id":"in","scope":"part","status":"current","of":position("before"),"content":{"base":{"kind":"empty"},"delta":delta}},
            {"id":"out","scope":"part","status":"current","of":position("after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":delta}}
        ]);
        let expected = mapped(baseline.clone());
        assert!(
            expected.0["features"]["Err"].is_string(),
            "not refused: {expected:?}"
        );
        let mut design_only = baseline.clone();
        design_only.as_object_mut().unwrap().remove("model");
        let result = read_patterns(&ReadView::from_test_document(design_only), "part", |_| {
            panic!("no fallback")
        });
        assert_eq!(result.source, Source::Design);
        let mut projected = baseline;
        assert_eq!(
            result.rows[0].operation,
            projected["model"]["features"][1]["definition"]["value"]
        );
        projected["model"]["features"][1]["definition"]["value"] = result.rows[0].operation.clone();
        assert_eq!(mapped(projected), expected);
    }
}
