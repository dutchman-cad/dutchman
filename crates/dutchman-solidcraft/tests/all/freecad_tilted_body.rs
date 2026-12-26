//! A FreeCAD PartDesign Body that is turned and moved, rebuilt by SolidCraft.
#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

#[allow(dead_code)]
#[path = "../../../dutchman-core/tests/support/freecad_placed_body.rs"]
mod support;

use std::path::{Path, PathBuf};

use dutchman_core::{read, FeatureStatus, Format, Report, Writer};
use dutchman_solidcraft::{SolidCraftWriter, Verification};
use serde_json::Value;
use support::{tilted, Document, Stand};

const CLI_ENV: &str = "SOLIDCRAFT_CLI";

fn solidcraft() -> Option<PathBuf> {
    let cli = std::env::var_os(CLI_ENV).map(PathBuf::from);
    if cli.is_none() {
        eprintln!("skipped: set {CLI_ENV} to replay histories in SolidCraft");
    }
    cli
}

/// The bodies SolidCraft builds from a design.
fn bodies(cli: &Path, design: &[u8]) -> Vec<Value> {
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
    result["bodies"].as_array().unwrap().clone()
}

fn assert_near(actual: &Value, expected: [f64; 3], what: &str) {
    for (axis, wanted) in expected.into_iter().enumerate() {
        let found = actual[axis].as_f64().unwrap();
        assert!(
            (found - wanted).abs() < 1e-4,
            "{what}: {actual} instead of {expected:?}"
        );
    }
}

#[test]
fn a_turned_and_moved_body_is_rebuilt_where_it_stands() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = solidcraft() else { return };
    let stand = Stand::new([10.0, 20.0, 30.0], tilted());
    let mut document = Document::fixture();
    document.place("Body", "Body.Shape.brp", &stand);
    let dir = tempfile::tempdir().unwrap();
    let path = document.write(dir.path());
    let model = read(Format::FreeCadDocument, &path, &mut Report::default()).unwrap();
    let mut report = Report::default();
    let mut design = Vec::new();
    SolidCraftWriter::new()
        .verification(Verification::With(cli.clone()))
        .write(&model, &mut design, &mut report)
        .unwrap();
    for name in ["Pad", "Pocket"] {
        assert!(
            report.outcome().unwrap().features.iter().any(|feature| {
                feature.name.as_deref() == Some(name) && feature.status == FeatureStatus::Mapped
            }),
            "{name}: {report:?}"
        );
    }

    // 24 x 16 x 10 mm, less a pocket of 3 mm radius, 6 mm deep, in the middle of the top, and
    // less what a fillet of 1 mm radius takes off the upright edge at the origin.
    let block = 24.0 * 16.0 * 10.0;
    let pocket = std::f64::consts::PI * 9.0 * 6.0;
    let quarter = std::f64::consts::PI / 4.0;
    let fillet = (1.0 - quarter) * 10.0;
    // How far from the edge the middle of that sliver lies, along X and along Y.
    let sliver = (0.5 - quarter * (1.0 - 4.0 / (3.0 * std::f64::consts::PI))) / (1.0 - quarter);
    let volume = block - pocket - fillet;
    let middle = |block_at: f64, pocket_at: f64, fillet_at: f64| {
        (block * block_at - pocket * pocket_at - fillet * fillet_at) / volume
    };
    let center = [
        middle(12.0, 12.0, sliver),
        middle(8.0, 8.0, sliver),
        middle(5.0, 7.0, 5.0),
    ];
    let built = bodies(&cli, &design);
    let body = built
        .iter()
        .find(|body| (body["volume_mm3"].as_f64().unwrap() - volume).abs() < 1e-3)
        .unwrap_or_else(|| panic!("no body of {volume} mm3 in {built:?}"));
    assert_near(&body["center_of_mass"], stand.point(center), "center");
    // The corners of the block, turned by hand, reach these bounds.
    let third = 1.0 / 3.0;
    let rounded = 2.0 * (2.0 - 2.0_f64.sqrt());
    assert_near(
        &body["bbox"]["min"],
        [14.0 * third, (50.0 + rounded) * third, 22.0],
        "box minimum",
    );
    assert_near(
        &body["bbox"]["max"],
        [98.0 * third, 140.0 * third, 142.0 * third],
        "box maximum",
    );
}
