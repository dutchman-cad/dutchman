//! FreeCAD sketches with external geometry, converted and rebuilt in SolidCraft.
//!
//! The documents come from `external_geometry.py` beside them, and the volumes are FreeCAD's.
//! Replays run when `SOLIDCRAFT_CLI` names a SolidCraft CLI that can follow projected geometry.

// Test helpers outside `#[test]` functions are not covered by clippy.toml's test allowances.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
// Test processes are not windows a person sees.
#![allow(clippy::disallowed_methods)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;

use dutchman_core::{Check, Format, Mode, Report, Writer};
use dutchman_solidcraft::{
    SolidCraftVersion, SolidCraftWriter, Verification, VersionGate, CLI_ENV,
};
use serde_json::{json, Value};

const HELD: &str = "history/projected-geometry-held";
const BROKEN: &str = "history/projected-geometry-broken";

/// Every document, its volume in FreeCAD, and the name and link kinds of its second sketch.
const CASES: [(&str, f64, &str, &[&str]); 8] = [
    ("edge", 11_717.256_661, "Holes", &["edge", "edge"]),
    ("circle", 4_511.327_051, "Bore", &["edge"]),
    ("vertex", 11_497.345_175, "Hole", &["vertex"]),
    ("edge_changed", 11_657.256_661, "Holes", &["edge", "edge"]),
    ("edge_removed", 11_657.256_661, "Hole", &[]),
    ("defining", 10_200.0, "Step", &["edge"]),
    ("broken", 11_657.256_661, "Hole", &[]),
    ("corner", 10_200.0, "Step", &[]),
];

/// The CLI to rebuild with, when it can follow projected geometry.
fn solidcraft() -> Option<PathBuf> {
    let Some(cli) = std::env::var_os(CLI_ENV).map(PathBuf::from) else {
        eprintln!("skipped: set {CLI_ENV} to rebuild sketches in SolidCraft");
        return None;
    };
    let version = SolidCraftVersion::detected(&Verification::Auto);
    if !VersionGate::SketchProjection.supported(version) {
        eprintln!(
            "skipped: projected sketch geometry needs SolidCraft 0.60 or newer, and {} is {version}",
            cli.display()
        );
        return None;
    }
    Some(cli)
}

fn convert(name: &str, writer: &SolidCraftWriter) -> (Vec<u8>, Report) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/freecad-external-geometry")
        .join(format!("{name}.FCStd"));
    let mut report = Report::default();
    let model = dutchman_core::read(Format::FreeCadDocument, &path, &mut report).unwrap();
    let mut bytes = Vec::new();
    writer.write(&model, &mut bytes, &mut report).unwrap();
    (bytes, report)
}

fn document(bytes: &[u8]) -> Value {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap()
}

fn sketch<'a>(document: &'a Value, name: &str) -> &'a Value {
    let features = document["features"].as_array().unwrap();
    let feature = features
        .iter()
        .find(|feature| feature["name"] == name && feature["type"] == "sketch");
    &feature.unwrap()["sketch"]
}

/// What the report says under `code`.
fn said(report: &Report, code: &str) -> Vec<String> {
    report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some(code))
        .map(|loss| format!("{}: {}", loss.subject, loss.detail))
        .collect()
}

/// `design` after SolidCraft rebuilds it with `parameter` set, and its volume.
fn edited(cli: &Path, design: &[u8], parameter: &str) -> (Value, f64) {
    let dir = tempfile::tempdir().unwrap();
    let (input, output) = (dir.path().join("in.sc"), dir.path().join("out.sc"));
    let measured = dir.path().join("eval.json");
    std::fs::write(&input, design).unwrap();
    let run = Command::new(cli)
        .arg("run")
        .arg("--in")
        .arg(&input)
        .arg("--save")
        .arg(&output)
        .args(["--quiet", "--param", parameter])
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    let eval = Command::new(cli)
        .arg("eval")
        .arg(&output)
        .arg("--json-out")
        .arg(&measured)
        .output()
        .unwrap();
    assert!(eval.status.success(), "{eval:?}");
    let result: Value = serde_json::from_str(&std::fs::read_to_string(measured).unwrap()).unwrap();
    for entry in result["timeline"].as_array().unwrap() {
        assert!(entry["error"].is_null(), "{entry}");
    }
    let volume = result["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|body| body["volume_mm3"].as_f64().unwrap())
        .sum();
    (document(&std::fs::read(output).unwrap()), volume)
}

/// Where the center of the one drawn (not construction) circle of `sketch` is.
fn drawn_center(sketch: &Value) -> [f64; 2] {
    let circles: Vec<&Value> = sketch["curves"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|curve| curve["type"] == "circle" && curve["construction"] == false)
        .collect();
    assert_eq!(circles.len(), 1, "{sketch}");
    let center = usize::try_from(circles[0]["c"].as_u64().unwrap()).unwrap();
    let position = &sketch["points"][center]["pos"];
    [position[0].as_f64().unwrap(), position[1].as_f64().unwrap()]
}

fn close(a: f64, b: f64, by: f64) -> bool {
    (a - b).abs() <= by
}

#[test]
fn without_solidcraft_projected_geometry_is_held_and_named() {
    let _integration_test = crate::parallel_test();
    if !Format::FreeCadDocument.can_convert() {
        return;
    }
    let writer = SolidCraftWriter::new()
        .verification(Verification::Off)
        .target_version(Some(SolidCraftVersion::V0_60_0));
    let (bytes, report) = convert("edge", &writer);
    let document = document(&bytes);
    let sketch = sketch(&document, "Holes");
    let curves = sketch["curves"].as_array().unwrap();
    let points = sketch["points"].as_array().unwrap();
    let drawn = drawn_center(sketch);
    assert!(
        close(drawn[0], 32.0, 1e-9) && close(drawn[1], 23.0, 1e-9),
        "{drawn:?}"
    );
    // Each projected line stands on two points of its own, and every one is fixed.
    let mut ends = Vec::new();
    for line in curves.iter().filter(|curve| curve["type"] == "line") {
        assert_eq!(line["construction"], true);
        ends.extend(["a", "b"].map(|end| usize::try_from(line[end].as_u64().unwrap()).unwrap()));
    }
    ends.sort_unstable();
    ends.dedup();
    assert_eq!(ends.len(), 4, "{sketch}");
    assert!(
        ends.iter().all(|&end| points[end]["fixed"] == true),
        "{sketch}"
    );
    // The hole's own center moves with its dimensions.
    let free = points.iter().filter(|point| point["fixed"] == false);
    assert_eq!(free.count(), 1, "{sketch}");
    if !points.iter().any(|point| point.get("link").is_some()) {
        let held = said(&report, HELD);
        assert_eq!(held.len(), 1, "{held:?}");
        assert!(held[0].starts_with("sketch \"Holes\""), "{held:?}");
        assert!(held[0].contains("Pad.Edge"), "{held:?}");
    }
}

#[test]
fn an_older_solidcraft_gets_held_geometry_and_the_reason() {
    let _integration_test = crate::parallel_test();
    if !Format::FreeCadDocument.can_convert() {
        return;
    }
    let writer = SolidCraftWriter::new()
        .verification(Verification::Off)
        .target_version(Some(SolidCraftVersion::V0_52_0));
    let (bytes, report) = convert("vertex", &writer);
    assert!(sketch(&document(&bytes), "Hole").get("links").is_none());
    let held = said(&report, HELD);
    assert_eq!(held.len(), 1, "{held:?}");
    assert!(
        held[0].contains("needs SolidCraft 0.60 or newer"),
        "{held:?}"
    );
}

#[test]
fn solidcraft_rebuilds_every_case_at_freecads_volume() {
    let _integration_test = crate::parallel_test();
    if !Format::FreeCadDocument.can_convert() {
        return;
    }
    let Some(cli) = solidcraft() else { return };
    for (name, volume, sketch_name, links) in CASES {
        let writer = SolidCraftWriter::new().verification(Verification::With(cli.clone()));
        let (bytes, report) = convert(name, &writer);
        let outcome = report.outcome().unwrap();
        assert_eq!(outcome.mode, Mode::History, "{name}: {report:?}");
        assert_eq!(outcome.check, Check::Verified, "{name}: {report:?}");
        let document = document(&bytes);
        let sketch = sketch(&document, sketch_name);
        let kinds: Vec<&Value> = sketch["links"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|link| &link["source"]["type"])
            .collect();
        assert_eq!(json!(kinds), json!(links), "{name}: {report:?}");
        // The width it already has: a rebuild that changes nothing.
        let parameter = if name == "circle" {
            "Constraint1=16 mm"
        } else {
            "Constraint10=40 mm"
        };
        let (_, rebuilt) = edited(&cli, &bytes, parameter);
        assert!(close(rebuilt, volume, volume * 1e-4), "{name}: {rebuilt}");

        let (held, broken) = (said(&report, HELD), said(&report, BROKEN));
        match name {
            "edge_removed" => {
                assert_eq!((held.len(), broken.len()), (1, 0), "{held:?} {broken:?}");
                assert!(held[0].contains("Pad.Edge7"), "{held:?}");
                assert!(held[0].contains("no edge of the model"), "{held:?}");
            }
            "broken" => {
                assert_eq!((held.len(), broken.len()), (0, 1), "{held:?} {broken:?}");
                assert!(broken[0].starts_with("sketch \"Hole\""), "{broken:?}");
            }
            // The helper line is no edge of the model, so the edge it meets is held with it.
            "corner" => {
                assert_eq!((held.len(), broken.len()), (2, 0), "{held:?} {broken:?}");
                assert!(
                    held.iter().any(|line| line.contains("both are held")),
                    "{held:?}"
                );
            }
            _ => assert_eq!((held.len(), broken.len()), (0, 0), "{held:?} {broken:?}"),
        }
    }
}

#[test]
fn a_dimension_to_projected_geometry_holds_when_the_part_changes() {
    let _integration_test = crate::parallel_test();
    if !Format::FreeCadDocument.can_convert() {
        return;
    }
    let Some(cli) = solidcraft() else { return };
    let writer = SolidCraftWriter::new().verification(Verification::With(cli.clone()));
    // The plate grows from 40 to 55 mm wide. Its hole stays 8 mm from the side (32 to 47), and
    // the other one 9 mm from the corner (31 to 46). The hole placed from the edge that is gone
    // stays 10 mm from where the edge was, when its own height changes from 12 to 15 mm.
    for (name, sketch_name, parameter, center) in [
        ("edge", "Holes", "Constraint10=55 mm", [47.0, 23.0]),
        ("vertex", "Hole", "Constraint10=55 mm", [46.0, 24.0]),
        ("edge_removed", "Hole", "Constraint3=15 mm", [30.0, 15.0]),
    ] {
        let (bytes, _) = convert(name, &writer);
        let (after, _) = edited(&cli, &bytes, parameter);
        let at = drawn_center(sketch(&after, sketch_name));
        assert!(
            close(at[0], center[0], 1e-4) && close(at[1], center[1], 1e-4),
            "{name}: {at:?}"
        );
    }
    // The projected rim grows with the disk.
    let (bytes, _) = convert("circle", &writer);
    let (after, _) = edited(&cli, &bytes, "Constraint1=20 mm");
    let bore = sketch(&after, "Bore");
    let rim = bore["curves"]
        .as_array()
        .unwrap()
        .iter()
        .find(|curve| curve["type"] == "circle" && curve["construction"] == true)
        .unwrap();
    assert!(close(rim["r"].as_f64().unwrap(), 20.0, 1e-4), "{bore}");
    // Both held edges stay, so the profile stays closed: 55 x 30 x 10 less the same 1,800.
    let (bytes, _) = convert("corner", &writer);
    let (_, volume) = edited(&cli, &bytes, "Constraint10=55 mm");
    assert!(close(volume, 14_700.0, 1e-2), "{volume}");
    // The step stays 15 mm wide on the moved side: 55 x 30 x 10 less 15 x 30 x 4.
    let (bytes, _) = convert("defining", &writer);
    let (after, volume) = edited(&cli, &bytes, "Constraint10=55 mm");
    assert!(close(volume, 14_700.0, 1e-2), "{volume}");
    let step = sketch(&after, "Step");
    let furthest = step["points"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|point| point["pos"][0].as_f64())
        .fold(0.0, f64::max);
    assert!(close(furthest, 55.0, 1e-4), "{step}");
}

/// Every projection link anywhere in `value`.
fn projections<'a>(value: &'a Value, out: &mut Vec<&'a Value>) {
    match value {
        Value::Object(fields) => {
            if value["kind"] == "project" {
                out.push(value);
            }
            fields.values().for_each(|value| projections(value, out));
        }
        Value::Array(values) => values.iter().for_each(|value| projections(value, out)),
        _ => {}
    }
}

#[test]
fn a_part_of_an_assembly_follows_or_names_its_projected_geometry() {
    let _integration_test = crate::parallel_test();
    if !Format::FreeCadDocument.can_convert() {
        return;
    }
    let cli = solidcraft();
    let writer = SolidCraftWriter::new()
        .verification(cli.clone().map_or(Verification::Off, Verification::With));
    let writer = if cli.is_some() {
        writer
    } else {
        writer.target_version(Some(SolidCraftVersion::V0_60_0))
    };
    let (bytes, report) = convert("placed", &writer);
    let document = document(&bytes);
    let mut links = Vec::new();
    projections(&document, &mut links);
    // The records a part keeps for its sketch are not reported as left out.
    let omitted = said(&report, "export/native.records-omitted");
    assert!(omitted.is_empty(), "{omitted:?}");
    let held = said(&report, HELD);
    if cli.is_some() {
        assert!(!links.is_empty(), "{report:?}");
        assert!(held.is_empty(), "{held:?}");
    } else if links.is_empty() {
        assert!(
            held.iter().any(|line| line.contains("Pad.Edge")),
            "{held:?}"
        );
    }
}
