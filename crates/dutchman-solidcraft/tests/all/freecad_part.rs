//! Whole conversions of the FreeCAD Part workbench documents that
//! `dutchman-core/tests/fixtures/freecad_part.py` makes, against FreeCAD's volumes.

#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use dutchman_core::{Format, Mode, Model, Report, Writer};
use dutchman_solidcraft::{SolidCraftVersion, SolidCraftWriter, Verification, CLI_ENV};
use serde_json::{json, Value};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

fn read(file: &str) -> Model {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures")
        .join(file);
    dutchman_core::read(Format::FreeCadDocument, &path, &mut Report::default()).unwrap()
}

fn write(model: &Model, writer: &SolidCraftWriter) -> (Vec<u8>, Report) {
    let mut bytes = Vec::new();
    let mut report = Report::default();
    writer.write(model, &mut bytes, &mut report).unwrap();
    (bytes, report)
}

fn unchecked() -> SolidCraftWriter {
    SolidCraftWriter::new()
        .verification(Verification::Off)
        .target_version(Some(SolidCraftVersion::V0_60_0))
}

fn document(design: &[u8]) -> Value {
    let mut archive = ZipArchive::new(Cursor::new(design)).unwrap();
    serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap()
}

/// `design` with its document replaced.
fn edited(design: &[u8], document: &Value) -> Vec<u8> {
    let mut archive = ZipArchive::new(Cursor::new(design)).unwrap();
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "document.json" {
            bytes = document.to_string().into_bytes();
        }
        out.start_file(name, SimpleFileOptions::default()).unwrap();
        out.write_all(&bytes).unwrap();
    }
    out.finish().unwrap().into_inner()
}

fn history_line(report: &Report) -> String {
    report
        .losses()
        .iter()
        .filter(|loss| loss.subject == "history")
        .map(|loss| loss.detail.clone())
        .collect::<Vec<_>>()
        .join("; ")
}

/// The converted steps: every feature but the original kept beside them.
fn steps(document: &Value) -> Vec<&Value> {
    document["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|feature| feature["type"] != "import")
        .collect()
}

fn step<'a>(document: &'a Value, name: &str) -> &'a Value {
    steps(document)
        .into_iter()
        .find(|feature| feature["name"] == name)
        .unwrap()
}

fn solidcraft() -> Option<PathBuf> {
    let cli = std::env::var_os(CLI_ENV).map(PathBuf::from);
    if cli.is_none() {
        eprintln!("skipped: set {CLI_ENV} to replay histories in SolidCraft");
    }
    cli
}

/// SolidCraft's body volumes for a design whose every step replays.
fn volumes(cli: &Path, design: &[u8]) -> Vec<f64> {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("design.solidcraft");
    let output = dir.path().join("eval.json");
    std::fs::write(&input, design).unwrap();
    let status = std::process::Command::new(cli)
        .arg("eval")
        .arg(&input)
        .arg("--json-out")
        .arg(&output)
        .status()
        .unwrap();
    assert!(status.success());
    let result: Value = serde_json::from_slice(&std::fs::read(output).unwrap()).unwrap();
    for entry in result["timeline"].as_array().unwrap() {
        assert!(entry["error"].is_null(), "{entry}");
    }
    result["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|body| body["volume_mm3"].as_f64().unwrap())
        .collect()
}

#[test]
fn part_booleans_become_editable_steps() {
    let _integration_test = crate::parallel_test();
    for (file, count) in [
        ("part-cut-of-fuse.FCStd", 5),
        ("part-nested.FCStd", 7),
        ("part-reuse.FCStd", 6),
    ] {
        let (design, report) = write(&read(file), &unchecked());
        let line = history_line(&report);
        assert!(
            line.starts_with(&format!("{count} of {count} features rebuilt")),
            "{file}: {line}; {:?}",
            report.losses()
        );
        assert_eq!(steps(&document(&design)).len(), count, "{file}");
    }

    let (design, _) = write(&read("part-cut-of-fuse.FCStd"), &unchecked());
    let document = document(&design);
    let plate = step(&document, "Box");
    assert_eq!(plate["length"], "30 mm");
    assert_eq!(plate["operation"], "new_body");
    // The box's body is the one both Booleans change.
    for (name, operation, tool) in [("Fusion", "join", "Cylinder"), ("Cut", "cut", "Tool")] {
        let combine = step(&document, name);
        assert_eq!(combine["type"], "combine");
        assert_eq!(combine["operation"], operation);
        assert_eq!(combine["target"], plate["body_names"][0]);
        assert_eq!(combine["tools"], step(&document, tool)["body_names"]);
        assert_eq!(combine["keep_tools"], false);
    }
}

#[test]
fn a_part_object_used_twice_is_copied_before_it_changes() {
    let _integration_test = crate::parallel_test();
    let (design, _) = write(&read("part-reuse.FCStd"), &unchecked());
    let document = document(&design);
    let copy = step(&document, "A copy");
    assert_eq!(copy["type"], "move");
    assert_eq!(copy["copy"], true);
    assert_eq!(copy["bodies"], step(&document, "A")["body_names"]);
    let common = step(&document, "Common");
    assert_eq!(common["target"], copy["body_names"][0]);
    assert_eq!(common["keep_tools"], true);
    let placement = step(&document, "Common placement");
    assert_eq!(placement["copy"], false);
    assert_eq!(placement["bodies"], copy["body_names"]);
    assert_eq!(placement["translate"], json!(["40 mm", "0 mm", "0 mm"]));
}

#[test]
fn an_overlapping_compound_is_not_joined_without_a_check() {
    let _integration_test = crate::parallel_test();
    let (design, report) = write(&read("part-overlap.FCStd"), &unchecked());
    assert_eq!(report.outcome().unwrap().mode, Mode::PartialHistory);
    let line = history_line(&report);
    assert!(line.contains("not shown to be apart"), "{line}");
    assert!(steps(&document(&design))
        .iter()
        .all(|feature| feature["type"] != "combine"));
    // Objects with room between them need no check for their join.
    let (_, report) = write(&read("part-solids.FCStd"), &unchecked());
    assert_eq!(report.outcome().unwrap().mode, Mode::History);
}

#[test]
fn a_skewed_cylinder_and_a_failed_fillet_stop_the_history_with_their_reason() {
    let _integration_test = crate::parallel_test();
    for (file, reason) in [
        ("part-skew.FCStd", "skewed"),
        ("part-failed.FCStd", "holds no shape"),
    ] {
        let (_, report) = write(&read(file), &unchecked());
        assert!(
            report
                .losses()
                .iter()
                .any(|loss| loss.detail.contains(reason)),
            "{file}: {:?}",
            report.losses()
        );
        assert_ne!(report.outcome().unwrap().mode, Mode::History, "{file}");
    }
}

#[test]
fn part_documents_replay_with_their_own_volumes() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = solidcraft() else { return };
    // The volumes FreeCAD 26.3.0 gives, as its script prints them.
    for (file, expected) in [
        ("part-cut-of-fuse.FCStd", &[6961.327351998476][..]),
        ("part-extrude.FCStd", &[3201.530995059227][..]),
        ("part-nested.FCStd", &[5696.81421051076][..]),
        ("part-reuse.FCStd", &[1000.0, 3000.0][..]),
        ("part-solids.FCStd", &[5481.496237344635][..]),
    ] {
        let writer = SolidCraftWriter::new().verification(Verification::With(cli.clone()));
        let (design, report) = write(&read(file), &writer);
        let line = history_line(&report);
        assert_eq!(
            report.outcome().unwrap().mode,
            Mode::History,
            "{file}: {line}"
        );
        assert!(
            line.contains("verified against the original"),
            "{file}: {line}"
        );
        let mut found = volumes(&cli, &design);
        found.sort_by(f64::total_cmp);
        assert_eq!(found.len(), expected.len(), "{file}: {found:?}");
        for (found, expected) in found.iter().zip(expected) {
            assert!(
                (found - expected).abs() / expected < 1e-6,
                "{file}: {found} is not {expected}"
            );
        }
    }
}

#[test]
fn editing_a_part_size_rebuilds_what_uses_it() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = solidcraft() else { return };
    let (design, _) = write(&read("part-cut-of-fuse.FCStd"), &unchecked());
    let mut document = document(&design);
    for feature in document["features"].as_array_mut().unwrap() {
        if feature["name"] == "Box" {
            assert_eq!(feature["length"], "30 mm");
            feature["length"] = json!("40 mm");
        }
    }
    // The longer box holds the whole foot of the cylinder: only its top 8 mm add to it.
    let expected = 8000.0 + std::f64::consts::PI * (36.0 * 8.0 - 9.0 * 18.0);
    let found = volumes(&cli, &edited(&design, &document));
    assert_eq!(found.len(), 1);
    assert!((found[0] - expected).abs() < 1e-3, "{found:?}");
}
