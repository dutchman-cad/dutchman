//! Full history outcomes through the off-by-default design-reader seam.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
use dutchman_core::design_port::{read_move_bodies, ReadView, Source};
use dutchman_core::{ir_wire, FeatureOutcome, FeatureStatus, Loss, Model, Report};
use serde_json::{json, Value};
fn mapped(wire: Value) -> (Value, Vec<FeatureOutcome>, Vec<Loss>) {
    let model = Model {
        ir: ir_wire::from_value(wire).unwrap(),
        fidelity: None,
        name: "Move proof".into(),
        source_file: None,
        source_step: None,
        configuration_geometry: Default::default(),
        merge_bodies: false,
        openscad: None,
        assembly: None,
    };
    let mut report = Report::default();
    let mapped = dutchman_solidcraft::mapped_history(&model, &mut report);
    (
        json!({"features":mapped.features,"sketches":mapped.sketches,"parameters":mapped.parameter_values}),
        mapped.outcomes,
        report.losses().to_vec(),
    )
}
#[test]
fn ordered_history_outcomes_and_losses_match_with_and_without_legacy_rows() {
    let mut baseline = ir_wire::to_value(&cadmpeg_ir::examples::unit_cube().unwrap()).unwrap();
    let body = baseline["geometry"]["bodies"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let id = "synthetic:model:feature#1";
    let legacy = json!({"kind":"move_body","value":{"bodies":{"kind":"bodies","value":[body]},"copies":0,"translation":{"x":3.0,"y":0.0,"z":0.0}}});
    baseline["model"]["features"] = json!([{"id":id,"ordinal":0,"name":"Move","dependencies":[],"outputs":[body],"source_properties":{},"source_content":[],"definition":{"kind":"operation","value":legacy}}]);
    let expected = mapped(baseline.clone());
    assert!(!expected.1.is_empty());
    assert!(
        expected.1.iter().any(|row| row.kind == "move_body"
            && row.status == FeatureStatus::Blocked
            && row.reason.as_ref().is_some_and(|reason| !reason.is_empty())),
        "a body with no earlier producer must be refused"
    );
    let delta = json!({"records":{"bodies":[{"id":body}]},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
    let position = |side| {
        if side == "before" {
            json!({"kind":"state","value":{"kind":"start","value":"root"}})
        } else {
            json!({"kind":"state","value":{"kind":"after","value":{"kind":"feature","value":id}}})
        }
    };
    let design = json!({
        "scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":id}]}}],
        "features":[{"id":id,"name":"Move","definition":{"operation":{"kind":"transform_bodies","value":{
            "bodies":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"entity","value":{"kind":"generated","value":{"kind":"body","feature":id}}},"resolved":[{"kind":"body","value":body}]}]}},
            "mode":{"kind":"move"},"native_options":{},"source_settings":{},
            "transformation":{"steps":[{"kind":"translate","value":{"direction":{"inputs":[],"after":[],"resolved_in":{},"resolved":{"x":1.0,"y":0.0,"z":0.0}},"distance":{"kind":"literal","value":3.0}}}]}
        }}}}],
        "evaluations":[
            {"id":"in","scope":"part","status":"current","of":position("before"),"content":{"base":{"kind":"empty"},"delta":delta}},
            {"id":"out","scope":"part","status":"current","of":position("after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":delta}}]
    });
    for omit_legacy in [false, true] {
        let mut input = baseline.clone();
        input["design"] = design.clone();
        if omit_legacy {
            input.as_object_mut().unwrap().remove("model");
        }
        let result = read_move_bodies(&ReadView::from_test_document(input), "part", |_| {
            panic!("fallback masks parity")
        });
        assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
        assert_eq!(result.rows.len(), 1);
        assert_eq!(result.rows[0].operation, legacy);
        assert_eq!(result.rows[0].outputs, vec![body.clone()]);
        let mut projected = baseline.clone();
        projected["model"]["features"][0]["definition"]["value"] = result.rows[0].operation.clone();
        assert_eq!(mapped(projected), expected);
    }
}
