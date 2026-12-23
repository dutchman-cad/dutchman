//! FreeCAD PartDesign steps written as SolidCraft history, each from a small document that has
//! one step and one pocket after it.
//!
//! Replaying them needs `SOLIDCRAFT_CLI`, as in `history.rs`.
// Tests run their programs directly.
#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::Write as _;
use std::path::{Path, PathBuf};

use dutchman_core::{Check, FeatureStatus, Format, Mode, Report, Writer};
use dutchman_solidcraft::{SolidCraftVersion, SolidCraftWriter, Verification, CLI_ENV};
use serde_json::Value;

/// How far a rebuilt volume may be from FreeCAD's. FreeCAD's own volume of a whole ellipsoid is
/// off the exact one by about 0.0014 %.
const VOLUME: f64 = 1e-4;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../dutchman-core/tests/fixtures/freecad-partdesign")
}

/// Says what a run left unchecked. Written to the stream itself, which the test harness does
/// not capture, so a passing run shows it too.
fn skipped(what: &str) {
    writeln!(std::io::stderr(), "skipped: {what}").unwrap();
}

/// A writer for the default target that runs no SolidCraft. Without a stated target it would
/// write for whatever release `SOLIDCRAFT_CLI` names, and these steps need 0.60 or newer.
fn writer() -> SolidCraftWriter {
    SolidCraftWriter::new()
        .target_version(Some(SolidCraftVersion::default()))
        .verification(Verification::Off)
}

/// The listed steps, or none when this build does not read FreeCAD documents.
fn steps(list: &str) -> Vec<Value> {
    if !Format::FreeCadDocument.can_convert() {
        skipped("enable dutchman-core/freecad to run the PartDesign regressions");
        return Vec::new();
    }
    let text = std::fs::read_to_string(fixtures().join("steps.json")).unwrap();
    let steps: Value = serde_json::from_str(&text).unwrap();
    let steps = steps[list].as_array().unwrap().clone();
    assert!(!steps.is_empty());
    steps
}

fn write(document: &str, writer: &SolidCraftWriter) -> (Vec<u8>, Report) {
    let mut report = Report::default();
    let path = fixtures().join(document);
    let model = dutchman_core::read(Format::FreeCadDocument, &path, &mut report)
        .unwrap_or_else(|why| panic!("{document}: {why}"));
    let mut design = Vec::new();
    writer.write(&model, &mut design, &mut report).unwrap();
    (design, report)
}

fn status(report: &Report, name: &str) -> (FeatureStatus, Option<String>) {
    report
        .outcome()
        .unwrap()
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .map(|feature| (feature.status, feature.reason.clone()))
        .unwrap_or_else(|| panic!("no feature named {name}"))
}

/// The volumes of the bodies SolidCraft builds from a design.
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
    let result: Value = serde_json::from_str(&std::fs::read_to_string(output).unwrap()).unwrap();
    result["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|body| body["volume_mm3"].as_f64().unwrap())
        .collect()
}

#[test]
fn every_step_and_the_pocket_after_it_stay_editable() {
    let _integration_test = crate::parallel_test();
    let writer = writer();
    for step in steps("rebuilt") {
        let document = step["document"].as_str().unwrap();
        if document.contains("_up_to_") {
            // The face these end at is proven on SolidCraft's own replay, in the test below.
            skipped(&format!("{document} here, it needs {CLI_ENV}"));
            continue;
        }
        let (_, report) = write(document, &writer);
        for name in [step["step"].as_str().unwrap(), "Hole"] {
            let (status, reason) = status(&report, name);
            assert_eq!(
                status,
                FeatureStatus::Mapped,
                "{document}, {name}: {reason:?}"
            );
        }
    }
}

#[test]
fn every_step_rebuilds_with_the_volume_freecad_gives() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = std::env::var_os(CLI_ENV).map(PathBuf::from) else {
        skipped(&format!(
            "SolidCraft is missing (set {CLI_ENV}): no volume and no up-to-face step was checked"
        ));
        return;
    };
    let version = SolidCraftVersion::detected(&Verification::With(cli.clone()));
    if version < "0.60.0".parse().unwrap() {
        skipped(&format!(
            "replaying these steps needs SolidCraft 0.60 or newer, found {version}: no volume \
             and no up-to-face step was checked"
        ));
        return;
    }
    let writer = SolidCraftWriter::new()
        .target_version(Some(version))
        .verification(Verification::With(cli.clone()));
    for step in steps("rebuilt") {
        let document = step["document"].as_str().unwrap();
        let (design, report) = write(document, &writer);
        let outcome = report.outcome().unwrap();
        assert_eq!(outcome.mode, Mode::History, "{document}: {outcome:?}");
        assert_eq!(outcome.check, Check::Verified, "{document}");
        let expected = step["volume"].as_f64().unwrap();
        // A Body that a Boolean uses stays in the design unless the document hides it.
        let bodies = if document.starts_with("boolean_") && !document.ends_with("_hidden.FCStd") {
            2
        } else {
            1
        };
        let found = volumes(&cli, &design);
        assert_eq!(found.len(), bodies, "{document}: {found:?}");
        assert!(
            found
                .iter()
                .any(|volume| (volume - expected).abs() / expected < VOLUME),
            "{document}: {found:?}, FreeCAD {expected}"
        );
    }
}

#[test]
fn an_unsupported_step_stops_the_history_with_its_reason() {
    let _integration_test = crate::parallel_test();
    let writer = writer();
    for step in steps("refused") {
        let document = step["document"].as_str().unwrap();
        let (_, report) = write(document, &writer);
        let name = step["step"].as_str().unwrap();
        assert_eq!(
            status(&report, name).0,
            FeatureStatus::Blocked,
            "{document}"
        );
        assert_ne!(report.outcome().unwrap().mode, Mode::History, "{document}");
        assert!(
            report
                .losses()
                .iter()
                .any(|loss| loss.detail.contains(step["reason"].as_str().unwrap())),
            "{document}"
        );
    }
}
