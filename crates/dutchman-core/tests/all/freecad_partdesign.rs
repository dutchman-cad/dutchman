//! FreeCAD PartDesign steps, each in a small document of its own with one pocket after it.
#![cfg(feature = "freecad")]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::path::{Path, PathBuf};

use dutchman_core::{ir_wire, read, Format, Report};
use serde_json::Value;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/freecad-partdesign")
}

fn steps(list: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(fixtures().join("steps.json")).unwrap();
    let steps: Value = serde_json::from_str(&text).unwrap();
    let steps = steps[list].as_array().unwrap().clone();
    assert!(!steps.is_empty());
    steps
}

/// The feature rows of one document, in timeline order.
fn features(document: &str) -> Vec<Value> {
    let path = fixtures().join(document);
    let model = read(Format::FreeCadDocument, &path, &mut Report::default())
        .unwrap_or_else(|why| panic!("{document}: {why}"));
    let wire = ir_wire::to_value(&model.ir).unwrap();
    wire["model"]["features"].as_array().unwrap().clone()
}

fn named<'a>(features: &'a [Value], name: &str) -> &'a Value {
    features
        .iter()
        .find(|feature| feature["name"] == name)
        .unwrap_or_else(|| panic!("no feature named {name}"))
}

/// The definition of one step of a document that reads completely.
fn definition(document: &str, name: &str) -> Value {
    named(&features(document), name)["definition"].clone()
}

#[test]
fn every_step_and_the_pocket_after_it_are_read() {
    for step in steps("rebuilt") {
        let document = step["document"].as_str().unwrap();
        let features = features(document);
        for feature in &features {
            assert_ne!(
                feature["definition"]["kind"], "native",
                "{document}: {feature}"
            );
        }
        named(&features, step["step"].as_str().unwrap());
        assert_eq!(
            named(&features, "Hole")["definition"]["kind"],
            "extrude",
            "{document}"
        );
    }
}

#[test]
fn a_step_that_is_not_supported_says_why() {
    for step in steps("refused") {
        let document = step["document"].as_str().unwrap();
        let features = features(document);
        let refused = named(&features, step["step"].as_str().unwrap());
        assert_eq!(refused["definition"]["kind"], "native", "{document}");
        let reason = refused["definition"]["value"]["projection_reason"]
            .as_str()
            .unwrap();
        assert!(
            reason.contains(step["reason"].as_str().unwrap()),
            "{document}: {reason}"
        );
    }
}

#[test]
fn limits_name_the_face_a_pad_ends_at() {
    for (document, name, kind) in [
        ("pad_up_to_first.FCStd", "Bar", "through_next"),
        ("pad_up_to_last.FCStd", "Bar", "through_last"),
        ("pocket_up_to_first.FCStd", "Cut", "through_next"),
    ] {
        let extrude = definition(document, name);
        assert_eq!(
            extrude["value"]["extent"]["side"]["termination"]["kind"], kind,
            "{document}"
        );
    }
}

#[test]
fn a_chain_of_hidden_bodies_is_consumed_link_by_link() {
    let features = features("boolean_chain_hidden.FCStd");
    for name in ["InnerCombine", "Combine"] {
        let combine = &named(&features, name)["definition"];
        assert_eq!(combine["kind"], "combine", "{name}: {combine}");
        assert!(
            !combine["value"]["keep_tools"].as_bool().unwrap_or(false),
            "{name}"
        );
    }
}

#[test]
fn a_boolean_runs_after_the_body_it_uses() {
    for (document, op) in [
        ("boolean_fuse.FCStd", "join"),
        ("boolean_cut.FCStd", "cut"),
        ("boolean_cut_hidden.FCStd", "cut"),
        ("boolean_common.FCStd", "intersect"),
    ] {
        let features = features(document);
        let at = |name: &str| {
            features
                .iter()
                .position(|feature| feature["name"] == name)
                .unwrap()
        };
        assert!(at("ToolPad") < at("Combine"), "{document}");
        assert!(at("Combine") < at("Hole"), "{document}");
        let combine = &features[at("Combine")];
        assert_eq!(combine["definition"]["kind"], "combine");
        assert_eq!(combine["definition"]["value"]["op"], op);
        // A used Body the document hides is consumed; one it shows stays.
        assert_eq!(
            combine["definition"]["value"]["keep_tools"]
                .as_bool()
                .unwrap_or(false),
            !document.ends_with("_hidden.FCStd"),
            "{document}"
        );
        let body = |name: &str| &features[at(name)]["source_properties"]["body_container"];
        assert_eq!(body("Combine"), body("Plate"));
        assert_ne!(body("Combine"), body("ToolPad"));
    }
}
