//! Pads and pockets built from FreeCAD carbon copies, on the synthetic documents of
//! `dutchman-core/tests/fixtures/freecad-carbon-copy`.
#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::f64::consts::PI;
use std::io::{Cursor, Read, Write as _};
use std::path::{Path, PathBuf};

use dutchman_core::{Check, Format, Mode, Report, Writer};
use dutchman_solidcraft::{SolidCraftWriter, Verification, CLI_ENV};
use serde_json::{json, Value};

/// Each document with FreeCAD's volume, a 60 x 40 x 30 mm plate with the copies' pad and pocket.
fn documents() -> [(&'static str, f64); 4] {
    let plate = 60.0 * 40.0 * 30.0;
    let rectangles = plate + 20.0 * 12.0 * 5.0 - 10.0 * 5.0 * 4.0;
    [
        ("parallel", rectangles),
        ("rotated", rectangles),
        (
            "construction",
            plate + PI * 6.0 * 6.0 * 5.0 - PI * 1.5 * 1.5 * 4.0,
        ),
        ("closed", rectangles),
    ]
}

fn converted(name: &str, verification: Verification) -> (Vec<u8>, Value, Report) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/freecad-carbon-copy")
        .join(format!("{name}.FCStd"));
    let mut report = Report::default();
    let model = dutchman_core::read(Format::FreeCadDocument, &path, &mut report).unwrap();
    let mut bytes = Vec::new();
    SolidCraftWriter::new()
        .verification(verification)
        .write(&model, &mut bytes, &mut report)
        .unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let document = serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
    (bytes, document, report)
}

fn sketch<'a>(document: &'a Value, name: &str) -> &'a Value {
    let features = document["features"].as_array().unwrap();
    let feature = features.iter().find(|f| f["name"] == name).unwrap();
    &feature["sketch"]
}

/// The parameter that drives the one dimension of `sketch` with this type and value.
fn driver(sketch: &Value, kind: &str, value: f64) -> String {
    let found: Vec<&Value> = sketch["constraints"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["type"] == kind)
        .filter(|c| {
            c["value"]
                .as_f64()
                .is_some_and(|held| (held - value).abs() < 1e-9)
        })
        .collect();
    assert_eq!(found.len(), 1, "{kind} {value}: {sketch}");
    found[0]["param"].as_str().unwrap().to_owned()
}

fn expression(document: &Value, parameter: &str) -> String {
    let parameters = document["params"].as_array().unwrap();
    let row = parameters.iter().find(|p| p["name"] == parameter).unwrap();
    row["expr"].as_str().unwrap().to_owned()
}

#[test]
fn copied_sketches_keep_their_lines_constraints_and_shared_dimensions() {
    let _integration_test = crate::parallel_test();
    for (name, _) in documents() {
        let (_, document, report) = converted(name, Verification::Off);
        for (copy, source, sizes) in [
            ("BossCopy", "Boss", [20.0, 12.0, 8.0, 6.0]),
            ("SlotCopy", "Slot", [10.0, 5.0, 12.0, 7.0]),
        ] {
            let (copy, source) = (sketch(&document, copy), sketch(&document, source));
            for (value, kind) in
                sizes
                    .into_iter()
                    .zip(["distance_x", "distance_y", "distance_x", "distance_y"])
            {
                assert_eq!(
                    expression(&document, &driver(copy, kind, value)),
                    driver(source, kind, value),
                    "{name}: {report:?}"
                );
            }
            let curves = copy["curves"].as_array().unwrap();
            let lines: Vec<bool> = curves
                .iter()
                .filter(|c| c["type"] == "line")
                .map(|c| c["construction"].as_bool().unwrap())
                .collect();
            assert_eq!(lines, [name == "construction"; 4], "{name}");
            let circles: Vec<&Value> = curves.iter().filter(|c| c["type"] == "circle").collect();
            assert_eq!(circles.len(), usize::from(name == "construction"), "{name}");
            assert!(circles.iter().all(|c| c["construction"] == false), "{name}");
        }
        let kept: Vec<_> = report
            .losses()
            .iter()
            .filter(|loss| loss.detail.contains("kept as its value"))
            .collect();
        assert!(kept.is_empty(), "{name}: {kept:?}");
    }
}

/// The design's body volume in SolidCraft, with no feature failing.
fn volume(cli: &Path, design: &[u8]) -> f64 {
    let dir = tempfile::tempdir().unwrap();
    let (input, output) = (dir.path().join("copy.sc"), dir.path().join("eval.json"));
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
    let bodies = result["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{result}");
    bodies[0]["volume_mm3"].as_f64().unwrap()
}

/// The least x of the sketch `name`'s points, the origin aside, after SolidCraft sets `parameter`
/// and rebuilds `design`.
fn left_edge(cli: &Path, design: &[u8], parameter: &str, name: &str) -> f64 {
    let dir = tempfile::tempdir().unwrap();
    let (input, output) = (dir.path().join("in.sc"), dir.path().join("out.sc"));
    std::fs::write(&input, design).unwrap();
    let status = std::process::Command::new(cli)
        .arg("run")
        .arg("--in")
        .arg(&input)
        .arg("--save")
        .arg(&output)
        .args(["--quiet", "--param", parameter])
        .status()
        .unwrap();
    assert!(status.success());
    let mut archive = zip::ZipArchive::new(Cursor::new(std::fs::read(output).unwrap())).unwrap();
    let document: Value =
        serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
    sketch(&document, name)["points"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|point| point["id"] != "origin")
        .map(|point| point["pos"][0].as_f64().unwrap())
        .fold(f64::INFINITY, f64::min)
}

fn with_parameter(design: &[u8], name: &str, expr: &str) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(Cursor::new(design)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let path = entry.name().unwrap().into_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if path == "document.json" {
            let mut document: Value = serde_json::from_slice(&data).unwrap();
            for parameter in document["params"].as_array_mut().unwrap() {
                if parameter["name"] == name {
                    parameter["expr"] = json!(expr);
                }
            }
            data = serde_json::to_vec(&document).unwrap();
        }
        out.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap().into_inner()
}

#[test]
fn solidcraft_rebuilds_the_copies_at_freecads_volume_and_follows_their_source() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = std::env::var_os(CLI_ENV).map(PathBuf::from) else {
        eprintln!("skipped: set {CLI_ENV} to replay histories in SolidCraft");
        return;
    };
    for (name, expected) in documents() {
        let (design, document, report) = converted(name, Verification::With(cli.clone()));
        let outcome = report.outcome().unwrap();
        assert_eq!(outcome.mode, Mode::History, "{name}: {report:?}");
        assert_eq!(outcome.check, Check::Verified, "{name}: {report:?}");
        let close = |found: f64, expected: f64| {
            assert!(
                (found - expected).abs() / expected < dutchman_solidcraft::VOLUME_TOLERANCE,
                "{name}: {found}, expected {expected}"
            );
        };
        close(volume(&cli, &design), expected);
        // An unnamed dimension of the source, 8 mm from the origin to its corner, moves the
        // copy with it.
        let offset = driver(sketch(&document, "Boss"), "distance_x", 8.0);
        let moved = left_edge(&cli, &design, &format!("{offset}=12 mm"), "BossCopy");
        assert!((moved - 12.0).abs() < 1e-4, "{name}: {moved}");
        if name != "construction" {
            // The source sketch 4 mm wider: so are the copy and the 12 x 5 mm pad it makes.
            let width = driver(sketch(&document, "Boss"), "distance_x", 20.0);
            let wider = with_parameter(&design, &width, "24 mm");
            close(volume(&cli, &wider), expected + 4.0 * 12.0 * 5.0);
        }
    }
}
