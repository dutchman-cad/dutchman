//! The SolidCraft features written for a Creo loft, sweep and mirrored feature.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use dutchman_core::{Model, Report};
use serde_json::{json, Value};

const SCOPE: &str = "test:design:product-definition#1";

/// The synthetic cube carrying the design-only history of `text`.
fn model(text: &str) -> Model {
    let fixture: Value = serde_json::from_str(text).unwrap();
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut wire = dutchman_core::ir_wire::to_value(&ir).unwrap();
    wire["model"]["product_definitions"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":SCOPE,"storage":{"kind":"embedded"},
            "bom_properties":{},"bodies":[],"occurrences":[],"instance_bodies":[]}));
    let members: Vec<Value> = fixture["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|feature| json!({"kind":"feature","value":feature["id"]}))
        .collect();
    let design = &mut wire["design"];
    design["scopes"] = json!([{"definition":SCOPE,"roots":["test:design:container#1"],
        "active_arrangements":[],"occurrences":{},"current":[],"unproduced":[]}]);
    design["containers"] = json!([{"kind":"ordered","value":{"id":"test:design:container#1",
        "kind":"timeline","members":members,"folders":[],"rollback":{"kind":"end"}}}]);
    for key in ["features", "sketches", "sketch_entities"] {
        design[key] = fixture[key].clone();
    }
    Model {
        preview: None,
        ir: dutchman_core::ir_wire::from_str(&wire.to_string())
            .unwrap()
            .into(),
        fidelity: None,
        name: "Source".to_owned(),
        source_file: None,
        source_step: None,
        assembly: None,
        configuration_geometry: Default::default(),
        linked_copies: Default::default(),
        merge_bodies: false,
        openscad: None,
    }
}

fn features(text: &str) -> Vec<Value> {
    let mut report = Report::default();
    let history = crate::mapped_history(&model(text), &mut report);
    history
        .features
        .unwrap_or_else(|why| panic!("{why}: {:?}", history.outcomes))
}

fn types(features: &[Value]) -> Vec<&str> {
    features
        .iter()
        .map(|feature| feature["type"].as_str().unwrap())
        .collect()
}

#[test]
fn a_creo_loft_is_written_through_both_sketches() {
    let features = features(include_str!(
        "../../../dutchman-core/tests/fixtures/creo_steps/loft.json"
    ));
    assert_eq!(types(&features), ["sketch", "sketch", "loft"]);
    assert_eq!(features[2]["sections"].as_array().unwrap().len(), 2);
}

#[test]
fn a_creo_sweep_is_written_along_all_three_curves() {
    let features = features(include_str!(
        "../../../dutchman-core/tests/fixtures/creo_steps/sweep.json"
    ));
    assert_eq!(types(&features), ["sketch", "sketch", "sweep"]);
    assert_eq!(features[2]["path"].as_array().unwrap().len(), 3);
}

#[test]
fn a_creo_mirrored_boss_is_written_as_a_mirror_of_the_boss() {
    let features = features(include_str!(
        "../../../dutchman-core/tests/fixtures/creo_steps/mirror.json"
    ));
    let mirror = features.last().unwrap();
    assert_eq!(mirror["type"], "mirror");
    assert_eq!(mirror["features"].as_array().unwrap().len(), 1);
    assert_eq!(
        types(&features)
            .iter()
            .filter(|kind| **kind == "extrude")
            .count(),
        2
    );
}
