//! Component patterns and mirrored components, from the design layer to the written design.
//!
//! The SolidCraft check runs when `SOLIDCRAFT_CLI` names a SolidCraft CLI.
#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::Cursor;
use std::path::PathBuf;

use dutchman_core::{Model, Report, Writer};
use dutchman_solidcraft::{SolidCraftVersion, SolidCraftWriter, Verification, CLI_ENV};
use serde_json::{json, Value};
use zip::ZipArchive;

const ROOT: &str = "test:model:definition#root";
const PART: &str = "test:model:definition#part";
const TIMELINE: &str = "test:design:container#timeline";
const STEP: &str = "test:design:feature#1";

fn placed(n: usize) -> String {
    format!("test:model:occurrence#{n}")
}

fn xyz(v: [f64; 3]) -> Value {
    json!({"x": v[0], "y": v[1], "z": v[2]})
}

fn at(x: f64, y: f64) -> Value {
    json!([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, 0.0]])
}

fn seeds() -> Value {
    json!({"at": {"kind": "current"}, "picks": {"kind": "named", "value": [
        {"target": {"kind": "component"}, "context": {"kind": "occurrence", "value": [
            {"occurrence": {"kind": "occurrence", "value": placed(0)}}]}}]}})
}

/// The unit cube as a part placed at each of `transforms`, the later ones made by `operation`.
fn assembly(operation: &Value, transforms: &[Value]) -> Model {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut wire = dutchman_core::ir_wire::to_value(&cube).unwrap();
    let bodies: Vec<Value> = wire["geometry"]["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|body| body["id"].clone())
        .collect();
    let occurrences: Vec<Value> = transforms
        .iter()
        .enumerate()
        .map(|(n, transform)| {
            json!({"id": placed(n), "prototype": PART, "transform": transform, "overrides": []})
        })
        .collect();
    let ids: Vec<Value> = occurrences.iter().map(|row| row["id"].clone()).collect();
    wire["model"]["product_definitions"] = json!([
        {"id": PART, "source_name": "Bracket", "storage": {"kind": "embedded"}, "bom_properties": {},
            "bodies": bodies, "occurrences": [], "instance_bodies": []},
        {"id": ROOT, "storage": {"kind": "file", "document": {}}, "bom_properties": {},
            "bodies": [], "occurrences": ids, "instance_bodies": []},
    ]);
    wire["model"]["occurrences"] = json!(occurrences);
    let design = &mut wire["design"];
    design["scopes"] = json!([{"definition": ROOT, "roots": [TIMELINE], "active_arrangements": [],
        "occurrences": {}, "current": [], "unproduced": []}]);
    design["containers"] = json!([{"kind": "ordered", "value": {"id": TIMELINE, "kind": "timeline",
        "members": [{"kind": "feature", "value": STEP}], "folders": [], "rollback": {"kind": "end"}}}]);
    design["features"] =
        json!([{"id": STEP, "name": "Copied", "definition": {"operation": operation}}]);
    let mut model = Model {
        ir: dutchman_core::ir_wire::from_str(&wire.to_string())
            .unwrap()
            .into(),
        fidelity: None,
        name: "copies".to_owned(),
        source_file: Some("copies.FCStd".to_owned()),
        source_step: None,
        configuration_geometry: Default::default(),
        preview: None,
        linked_copies: Default::default(),
        merge_bodies: false,
        openscad: None,
        assembly: None,
    };
    model.assembly = dutchman_core::local_assembly(&model).unwrap();
    model
}

/// A cube at (20, 0) mirrored across x = 5: its mirror image is placed by a reflection.
fn mirrored() -> Model {
    let operation = json!({"kind": "mirror_components", "value": {"seeds": seeds(),
        "plane": {"inputs": [], "after": [], "resolved_in": {}, "resolved": {
            "origin": xyz([5.0, 0.0, 0.0]), "normal": xyz([1.0, 0.0, 0.0]), "x_axis": xyz([0.0, 1.0, 0.0])}},
        "results": [{"occurrence": placed(1)}], "native_options": {}, "source_settings": {}}});
    let mut image = at(-10.0, 0.0);
    image[0][0] = json!(-1.0);
    assembly(&operation, &[at(20.0, 0.0), image])
}

/// A cube repeated three times along Y, 20 mm apart, with its last copy at `last`.
fn repeated(last: f64) -> Model {
    let lit = |value: Value| json!({"kind": "literal", "value": value});
    let operation = json!({"kind": "component_pattern", "value": {"seeds": seeds(),
        "layout": {"kind": "linear", "value": {"first": {
            "direction": {"inputs": [], "after": [], "resolved_in": {}, "resolved": xyz([0.0, 1.0, 0.0])},
            "run": {"spacing": {"kind": "pitch", "value": {"count": lit(json!(3)), "pitch": lit(json!(20.0))}},
                "increments": []}}}},
        "instances": [{"index": [2], "occurrences": [placed(2)]}, {"index": [1], "occurrences": [placed(1)]}],
        "native_options": {}, "source_settings": {}}});
    assembly(&operation, &[at(5.0, 0.0), at(5.0, 20.0), at(5.0, last)])
}

fn written(model: &Model, target: &str) -> (Vec<u8>, Value, Report) {
    let mut report = Report::default();
    dutchman_core::design_history::project(&model.ir, &mut report).unwrap();
    let mut bytes = Vec::new();
    SolidCraftWriter::new()
        .verification(Verification::Off)
        .target_version(Some(target.parse::<SolidCraftVersion>().unwrap()))
        .write(model, &mut bytes, &mut report)
        .unwrap();
    let doc = document(&bytes);
    (bytes, doc, report)
}

fn document(bytes: &[u8]) -> Value {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap()
}

fn says(report: &Report, what: &str) -> bool {
    report
        .losses()
        .iter()
        .any(|loss| loss.subject == "Copied" && loss.detail.contains(what))
}

/// Each occurrence's translation, in the order written, after SolidCraft moves the first by
/// (1, 7, 0) and saves; `None` without a SolidCraft CLI.
fn after_a_move(bytes: &[u8], first: &Value) -> Option<Vec<[f64; 3]>> {
    let cli = std::env::var_os(CLI_ENV).map(PathBuf::from)?;
    let dir = tempfile::tempdir().unwrap();
    let (design, script, saved) = (
        dir.path().join("design.sc"),
        dir.path().join("move.json"),
        dir.path().join("saved.sc"),
    );
    std::fs::write(&design, bytes).unwrap();
    let steps = json!([{"command": "occurrence.move",
        "params": {"occurrence": first, "translate": [1, 7, 0]}}]);
    std::fs::write(&script, steps.to_string()).unwrap();
    let run = std::process::Command::new(cli)
        .arg("run")
        .arg(&script)
        .arg("--in")
        .arg(&design)
        .arg("--save")
        .arg(&saved)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let after = document(&std::fs::read(saved).unwrap());
    Some(translations(&after))
}

fn translations(doc: &Value) -> Vec<[f64; 3]> {
    doc["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| [0, 1, 2].map(|axis| row["transform"][3][axis].as_f64().unwrap()))
        .collect()
}

fn assert_near(found: &[[f64; 3]], expected: &[[f64; 3]]) {
    assert_eq!(found.len(), expected.len());
    for (a, b) in found.iter().flatten().zip(expected.iter().flatten()) {
        assert!((a - b).abs() < 1e-6, "{found:?} {expected:?}");
    }
}

#[test]
fn a_mirrored_component_is_placed_once_and_follows_its_original() {
    let _integration_test = crate::parallel_test();
    let (bytes, doc, report) = written(&mirrored(), "0.60.0");
    let occurrences = doc["occurrences"].as_array().unwrap();
    assert_eq!(occurrences.len(), 2, "one placement for each occurrence");
    assert_ne!(occurrences[0]["component"], occurrences[1]["component"]);
    let mirrors = doc["assembly"]["mirrors"].as_array().unwrap();
    assert_eq!(mirrors.len(), 1);
    assert_eq!(mirrors[0]["source"], occurrences[0]["id"]);
    assert_eq!(mirrors[0]["occurrence"], occurrences[1]["id"]);
    assert_eq!(mirrors[0]["frame"], 0);
    assert!(says(&report, "1 mirrored copy follows"), "{report:?}");
    assert!(!says(&report, "not editable"), "{report:?}");
    if let Some(moved) = after_a_move(&bytes, &occurrences[0]["name"]) {
        assert_near(&moved, &[[21.0, 7.0, 0.0], [-11.0, 7.0, 0.0]]);
    }
}

#[test]
fn a_component_pattern_of_three_is_editable_and_places_no_extra_copy() {
    let _integration_test = crate::parallel_test();
    let (bytes, doc, report) = written(&repeated(40.0), "0.60.0");
    let occurrences = doc["occurrences"].as_array().unwrap();
    assert_eq!(occurrences.len(), 3, "one placement for each occurrence");
    let patterns: Vec<&Value> = doc["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|feature| feature["type"] == "pattern")
        .collect();
    assert_eq!(patterns.len(), 1);
    assert_eq!(
        patterns[0]["occurrences"],
        json!([occurrences[1]["id"], occurrences[2]["id"]])
    );
    assert_eq!(
        patterns[0]["components"],
        json!([occurrences[0]["component"]])
    );
    assert_eq!(patterns[0]["pattern"]["count1"], "3");
    assert!(says(&report, "the component pattern is editable"));
    assert!(!says(&report, "not editable"), "{report:?}");
    if let Some(moved) = after_a_move(&bytes, &occurrences[0]["name"]) {
        assert_near(
            &moved,
            &[[6.0, 7.0, 0.0], [6.0, 27.0, 0.0], [6.0, 47.0, 0.0]],
        );
    }
}

#[test]
fn steps_that_do_not_fit_leave_the_copies_placed() {
    let _integration_test = crate::parallel_test();
    // The last copy is 1 mm away from where the layout puts it.
    let (_, doc, report) = written(&repeated(41.0), "0.60.0");
    assert_near(
        &translations(&doc),
        &[[5.0, 0.0, 0.0], [5.0, 20.0, 0.0], [5.0, 41.0, 0.0]],
    );
    assert!(says(&report, "does not give the placements of its copies"));
    assert!(says(&report, "2 copies are placed"));
    // An older target keeps the placements alone.
    let (_, old, report) = written(&mirrored(), "0.58.0");
    assert_eq!(old["occurrences"].as_array().unwrap().len(), 2);
    assert!(old.get("assembly").is_none());
    assert!(says(&report, "needs SolidCraft 0.60 or newer"));
    for doc in [&doc, &old] {
        assert!(doc["features"]
            .as_array()
            .unwrap()
            .iter()
            .all(|feature| feature["type"] != "pattern"));
    }
}
