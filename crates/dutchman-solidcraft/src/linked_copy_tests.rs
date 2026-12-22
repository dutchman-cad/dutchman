//! Parts whose first body comes from a linked file: a synthetic cube copied from another
//! synthetic cube, with a join after it. The evaluator reports the cube for every design, so
//! only the label of a check tells a rebuilt part from the stored one.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use std::sync::Arc;

use dutchman_core::{LinkedBody, LinkedCopy};

use super::*;
use crate::testing::design::{
    blind, extrude, feature, feature_id, native, sketch_id, square_sketch, with_design,
};

/// Where the rebuilt part's measures differ from the stored one's.
#[derive(Debug)]
struct Host {
    volume: f64,
}

impl SolidCraftEvaluator for Host {
    fn evaluate(&self, _: &[u8], _: Duration, label: &str) -> Result<Value, String> {
        let volume = if label == "history" {
            self.volume
        } else {
            1000.0
        };
        Ok(json!({
            "bodies": [{"volume_mm3": volume, "area_mm2": 600.0, "faces": 6,
                "bbox": {"min": [0, 0, 0], "max": [10, 10, 10]}}],
            "timeline": [],
            "total": {"faces": 6}
        }))
    }

    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("no commands in this test".to_owned())
    }
}

fn cube(name: &str) -> Model {
    Model {
        ir: cadmpeg_ir::examples::unit_cube().unwrap(),
        fidelity: None,
        name: name.to_owned(),
        source_file: None,
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        linked_copies: Default::default(),
        merge_bodies: false,
        openscad: None,
    }
}

/// The body of a linked file, with no placement stated.
fn linked() -> LinkedCopy {
    let source = cube("Linked file");
    let body = source.ir.geometry.bodies[0].id.as_str().to_owned();
    LinkedCopy::Found(LinkedBody {
        source: Arc::new(source),
        body,
        transform: Default::default(),
        placement_stated: false,
    })
}

/// A part that copies a body, then joins a block to it; `later` steps follow.
fn part(copy: LinkedCopy, later: Vec<Value>) -> Model {
    let mut features = vec![
        feature(
            1,
            "Part Copy 1",
            json!({"kind": "stored", "value": {"tessellations": [], "origin": {"kind": "linked"},
                "native_options": {}, "source_settings": {}}}),
        ),
        feature(
            2,
            "Sketch 1",
            json!({"kind": "sketch", "value": sketch_id(1)}),
        ),
        feature(
            3,
            "Protrusion 1",
            extrude(
                1,
                Some(blind(10.0)),
                json!({"kind": "apply", "op": {"kind": "join"}}),
            ),
        ),
    ];
    features.extend(later);
    let mut model = with_design(
        cube("part"),
        features,
        vec![square_sketch(1, 2, 10.0)],
        vec![],
    );
    model.linked_copies.insert(feature_id(1), copy);
    model
}

fn writer(volume: f64) -> SolidCraftWriter {
    SolidCraftWriter::new().evaluator(Arc::new(Host { volume }))
}

/// The feature types of the written timeline, and the report.
fn convert(model: &Model, writer: &SolidCraftWriter) -> (Vec<String>, Report) {
    let mut bytes = Vec::new();
    let mut report = Report::default();
    writer.write(model, &mut bytes, &mut report).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let document: Value =
        serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
    let kinds = document["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|feature| feature["type"].as_str().unwrap().to_owned())
        .collect();
    (kinds, report)
}

fn noted(report: &Report) -> Option<&str> {
    report
        .losses()
        .iter()
        .find(|loss| loss.code.as_deref() == Some("history/linked-body"))
        .map(|loss| loss.detail.as_str())
}

/// Checks that the copy stayed blocked with no step rebuilt, and returns why.
fn refused(model: &Model, writer: &SolidCraftWriter) -> String {
    let (kinds, report) = convert(model, writer);
    assert!(!kinds.iter().any(|kind| kind == "extrude"), "{kinds:?}");
    assert_eq!(noted(&report), None);
    let copy = &report.outcome().unwrap().features[0];
    assert_eq!(copy.status, FeatureStatus::Blocked, "{report:?}");
    copy.reason.clone().unwrap()
}

#[test]
fn a_matching_linked_body_keeps_the_later_steps_editable() {
    let (kinds, report) = convert(&part(linked(), vec![]), &writer(1000.0));
    assert_eq!(kinds, ["import", "sketch", "extrude"], "{report:?}");
    let outcome = report.outcome().unwrap();
    assert_eq!(outcome.mode, Mode::History, "{report:?}");
    assert_eq!(outcome.check, Check::Verified, "{report:?}");
    let note = noted(&report).unwrap();
    assert!(note.contains("came from the linked file"), "{note}");
    assert!(note.contains("does not say where"), "{note}");
    assert!(note.contains("are not followed"), "{note}");
}

#[test]
fn a_linked_file_that_changed_since_the_copy_is_not_used() {
    let why = refused(&part(linked(), vec![]), &writer(900.0));
    assert!(why.contains("may have changed since the copy"), "{why}");
}

#[test]
fn a_missing_linked_file_says_so_on_the_copy() {
    let missing = "the file its body was copied from was not found beside this file";
    let copy = LinkedCopy::Unavailable(missing.to_owned());
    assert_eq!(refused(&part(copy, vec![]), &writer(1000.0)), missing);
}

#[test]
fn a_later_step_that_does_not_map_leaves_the_linked_body_unused() {
    let model = part(linked(), vec![native(4, "Step 4", "operation")]);
    let why = refused(&model, &writer(1000.0));
    assert!(why.contains("only when the whole part rebuilds"), "{why}");
}

#[test]
fn an_unchecked_linked_body_is_not_used() {
    let writer = writer(1000.0).verification(Verification::Off);
    let why = refused(&part(linked(), vec![]), &writer);
    assert!(why.contains("could not check"), "{why}");
}

#[test]
fn several_copies_need_every_linked_file() {
    let mut model = part(linked(), vec![]);
    model.linked_copies.insert(
        feature_id(9),
        LinkedCopy::Unavailable("not found".to_owned()),
    );
    let why = refused(&model, &writer(1000.0));
    assert!(why.contains("from several files"), "{why}");
}

#[test]
fn a_part_in_an_assembly_starts_from_its_linked_body_too() {
    let step = step::restate(&cube("part"), &mut Report::default()).unwrap();
    let model = part(linked(), vec![]);
    let prepared = assembly::prepare_history(&writer(1000.0), &model, &step, &[], None).unwrap();
    assert_eq!(prepared.checked, Some(verify::Outcome::Matches));
    let history = prepared.mapping.result.unwrap();
    assert!(history.stop.is_none());
    assert_eq!(history.features[0]["type"], "import");
    assert!(noted(&prepared.report).is_some());

    let prepared = assembly::prepare_history(&writer(900.0), &model, &step, &[], None).unwrap();
    assert!(prepared.mapping.features[0]
        .reason
        .as_deref()
        .unwrap()
        .contains("may have changed since the copy"));
    assert_eq!(noted(&prepared.report), None);
}
