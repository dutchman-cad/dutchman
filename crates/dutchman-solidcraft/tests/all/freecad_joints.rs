//! FreeCAD Assembly joints as SolidCraft writes and moves them, from the synthetic documents
//! in `dutchman-core/tests/fixtures/freecad-assembly-joints`.
//!
//! The tests that move parts run when `SOLIDCRAFT_CLI` names a SolidCraft CLI.
// Tests run their programs directly.
#![allow(clippy::disallowed_methods)]
// Test helpers outside `#[test]` functions are not covered by clippy.toml's test allowances.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use dutchman_core::placement::{compose, inverse, Placement3x4, IDENTITY};
use dutchman_core::{read, Format, Report, Writer};
use dutchman_solidcraft::{SolidCraftWriter, Verification, CLI_ENV};
use serde_json::{json, Value};
use zip::ZipArchive;

/// One converted document; `None` in a build that reads no FreeCAD documents.
fn converted(name: &str) -> Option<(Vec<u8>, Value, Report)> {
    if !Format::FreeCadDocument.can_convert() {
        return None;
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/freecad-assembly-joints")
        .join(format!("{name}.FCStd"));
    let mut report = Report::default();
    let model = read(Format::FreeCadDocument, &path, &mut report).unwrap();
    let mut bytes = Vec::new();
    SolidCraftWriter::new()
        .verification(Verification::Off)
        .write(&model, &mut bytes, &mut report)
        .unwrap();
    let doc = document(&bytes);
    Some((bytes, doc, report))
}

fn document(bytes: &[u8]) -> Value {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap()
}

fn joints<'a>(doc: &'a Value, kind: &str) -> Vec<&'a Value> {
    doc["assembly"]["joints"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|joint| joint["kind"] == kind)
        .collect()
}

/// Where each placed FreeCAD object is in the design, by its name. Each is placed once.
fn worlds(doc: &Value) -> BTreeMap<String, Placement3x4> {
    let rows = doc["occurrences"].as_array().unwrap();
    let own = |row: &Value| {
        // Written column by column.
        let cells = &row["transform"];
        let cell = |r: usize, c: usize| {
            cells[c * 4 + r]
                .as_f64()
                .or_else(|| cells[c][r].as_f64())
                .unwrap()
        };
        let mut out = IDENTITY;
        for (r, line) in out.iter_mut().enumerate() {
            for (c, value) in line.iter_mut().enumerate() {
                *value = cell(r, c);
            }
        }
        out
    };
    rows.iter()
        .map(|row| {
            let mut world = own(row);
            let mut parent = row["parent"].as_u64().unwrap();
            while parent != 0 {
                let holder = rows
                    .iter()
                    .find(|row| row["component"].as_u64() == Some(parent))
                    .unwrap();
                world = compose(&own(holder), &world);
                parent = holder["parent"].as_u64().unwrap();
            }
            let name = row["name"].as_str().unwrap();
            (name.rsplit('#').next().unwrap().to_owned(), world)
        })
        .collect()
}

/// How far each object moves, seen from where it was, when SolidCraft drives a joint: degrees
/// for an angle, millimeters for a distance.
fn driven(
    cli: &Path,
    design: &[u8],
    joint: &str,
    values: &Value,
) -> BTreeMap<String, Placement3x4> {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("design.solidcraft");
    let moved = dir.path().join("moved.solidcraft");
    let script = dir.path().join("drive.json");
    std::fs::write(&input, design).unwrap();
    let steps = json!([{"command": "joint.drive", "params": {"joint": joint, "values": values}}]);
    std::fs::write(&script, steps.to_string()).unwrap();
    let status = std::process::Command::new(cli)
        .arg("run")
        .arg(&script)
        .arg("--in")
        .arg(&input)
        .arg("--save")
        .arg(&moved)
        .status()
        .unwrap();
    assert!(status.success(), "{joint}");
    let before = worlds(&document(design));
    let after = worlds(&document(&std::fs::read(&moved).unwrap()));
    before
        .into_iter()
        .map(|(name, before)| {
            let change = compose(&inverse(&before), &after[&name]);
            (name, change)
        })
        .collect()
}

fn cli() -> Option<PathBuf> {
    let cli = std::env::var_os(CLI_ENV).map(PathBuf::from);
    if cli.is_none() {
        eprintln!("skipped: set {CLI_ENV} to drive the joints in SolidCraft");
    }
    cli
}

/// The turn about z, in degrees, of a part that turns about its own z axis.
fn turn(change: &Placement3x4) -> f64 {
    change[1][0].atan2(change[0][0]).to_degrees()
}

fn moved(change: &Placement3x4) -> [f64; 3] {
    [change[0][3], change[1][3], change[2][3]]
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

fn still(change: &Placement3x4) -> bool {
    change
        .iter()
        .flatten()
        .zip(IDENTITY.iter().flatten())
        .all(|(a, b)| close(*a, *b))
}

#[test]
fn each_freecad_joint_is_written_as_the_solidcraft_joint_that_moves_the_same_way() {
    let _integration_test = crate::parallel_test();
    for (name, kind, free) in [
        ("revolute", "revolute", 1),
        ("slider", "slider", 1),
        ("cylindrical", "cylindrical", 2),
        ("ball", "ball", 3),
        ("parallel", "parallel", 4),
        ("perpendicular", "perpendicular", 5),
        ("angle", "angle", 5),
        ("distance-faces", "planar", 3),
        ("distance-corner-face", "point_on_plane", 5),
        ("distance-corners", "ball", 3),
    ] {
        let Some((_, doc, report)) = converted(name) else {
            return;
        };
        let written = joints(&doc, kind);
        assert_eq!(written.len(), 1, "{name}: {report:?}");
        assert_eq!(written[0]["values"].as_array().unwrap().len(), free);
        assert_eq!(written[0]["limits"].as_array().unwrap().len(), free);
        assert_ne!(written[0]["suppressed"], true, "{name}");
        // The grounded part, and nothing else, is held to the design.
        assert_eq!(joints(&doc, "rigid").len(), 1, "{name}");
        assert!(doc["assembly"].get("links").is_none(), "{name}");
    }
    let Some((_, doc, _)) = converted("angle") else {
        return;
    };
    let angle = joints(&doc, "angle")[0]["angle"].as_f64().unwrap();
    assert!(close(angle.to_degrees(), 40.0));
    let Some((_, doc, _)) = converted("cylindrical") else {
        return;
    };
    let limits = &joints(&doc, "cylindrical")[0]["limits"];
    assert!(close(limits[0][1].as_f64().unwrap().to_degrees(), 60.0));
    assert!(close(limits[1][0].as_f64().unwrap(), -10.0));
}

#[test]
fn coupled_freecad_joints_are_written_as_motion_links() {
    let _integration_test = crate::parallel_test();
    for name in ["gears", "gears-reversed", "belt", "rack-pinion", "screw"] {
        let Some((_, doc, report)) = converted(name) else {
            return;
        };
        let links = doc["assembly"]["links"].as_array().unwrap();
        assert_eq!(links.len(), 1, "{name}: {report:?}");
        for side in ["a", "b"] {
            assert!(
                doc["assembly"]["joints"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|joint| joint["id"] == links[0][side] && joint["kind"] != "rigid"),
                "{name}"
            );
        }
        // The coupling itself is a link, not a joint: two moving joints and the grounded part.
        assert_eq!(doc["assembly"]["joints"].as_array().unwrap().len(), 3);
    }
}

#[test]
fn solidcraft_moves_a_hinge_and_a_rail_within_the_limits_the_document_states() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = cli() else { return };
    // `make.py` puts the hinge at 30°, between -45° and 60°, and the rail at 6 mm, between
    // -10 and 25 mm. Seen from the arm, each axis is the one its connector states: 20° about y.
    let axis = [20f64.to_radians().sin(), 0.0, 20f64.to_radians().cos()];
    let Some((hinge, _, _)) = converted("revolute") else {
        return;
    };
    for (to, by) in [(30.0, 0.0), (50.0, 20.0), (90.0, 30.0), (-90.0, -75.0f64)] {
        let change = driven(&cli, &hinge, "Revolute 1", &json!([to]));
        assert!(still(&change["Base"]));
        let arm = &change["Arm"];
        let trace = arm[0][0] + arm[1][1] + arm[2][2];
        assert!(close(trace, 1.0 + 2.0 * by.to_radians().cos()), "{to}");
        let about = [
            arm[2][1] - arm[1][2],
            arm[0][2] - arm[2][0],
            arm[1][0] - arm[0][1],
        ];
        for (about, axis) in about.iter().zip(axis) {
            assert!(close(*about, 2.0 * by.to_radians().sin() * axis), "{to}");
        }
    }
    let Some((rail, _, _)) = converted("slider") else {
        return;
    };
    for (to, by) in [(6.0, 0.0), (20.0, 14.0), (40.0, 19.0), (-40.0, -16.0)] {
        let change = driven(&cli, &rail, "Slider 1", &json!([to]));
        assert!(still(&change["Base"]));
        for (moved, axis) in moved(&change["Arm"]).iter().zip(axis) {
            assert!(close(*moved, by * axis), "{to}");
        }
    }
}

#[test]
fn solidcraft_moves_coupled_parts_together_as_freecad_does() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = cli() else { return };
    // The first wheel goes from 10° to 40°. Its radius is half the second's.
    for (name, second) in [("gears", -15.0), ("gears-reversed", 15.0), ("belt", 15.0)] {
        let Some((design, _, _)) = converted(name) else {
            return;
        };
        let change = driven(&cli, &design, "Revolute 1", &json!([40.0]));
        assert!(close(turn(&change["Wheel1"]), 30.0), "{name}");
        assert!(close(turn(&change["Wheel2"]), second), "{name}");
    }
    // A sixth of a turn moves the rack by a sixth of the way around an 8 mm wheel; a whole
    // turn moves the screw back by its 3 mm pitch.
    for (name, to, slide) in [
        ("rack-pinion", 75.0, 8.0 * 60f64.to_radians()),
        ("screw", 375.0, -3.0),
    ] {
        let Some((design, _, _)) = converted(name) else {
            return;
        };
        let change = driven(&cli, &design, "Revolute 1", &json!([to]));
        assert!(close(moved(&change["Sliding"])[2], slide), "{name}");
    }
}

#[test]
fn solidcraft_moves_a_sub_assembly_with_the_part_it_grounds() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = cli() else { return };
    let Some((design, _, _)) = converted("sub-assembly") else {
        return;
    };
    // The rail goes from 8 to 20 mm.
    let change = driven(&cli, &design, "Slider 1", &json!([20.0]));
    assert!(still(&change["Base"]));
    for part in ["Inner", "Frame"] {
        assert!(close(moved(&change[part])[2], 12.0), "{part}: {change:?}");
    }
    let leaf = moved(&change["Leaf"]);
    assert!(close(leaf.iter().map(|c| c * c).sum::<f64>().sqrt(), 12.0));
    // The hinge inside it goes from 35° to 60°, and only the leaf moves.
    let change = driven(&cli, &design, "Revolute 1", &json!([60.0]));
    for part in ["Base", "Inner", "Frame"] {
        assert!(still(&change[part]), "{part}");
    }
    assert!(!still(&change["Leaf"]));
}

#[test]
fn solidcraft_moves_only_the_part_inside_a_flexible_sub_assembly() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = cli() else { return };
    let Some((design, _, _)) = converted("flexible") else {
        return;
    };
    // The rail goes from 8 to 20 mm, and takes the frame and the leaf on it, not the
    // sub-assembly they are in.
    let change = driven(&cli, &design, "Slider 1", &json!([20.0]));
    for still_there in ["Base", "Sub", "Frame", "Leaf"] {
        assert!(still(&change[still_there]), "{still_there}");
    }
    for part in ["Frame001", "Leaf001"] {
        let by = moved(&change[part]);
        let far = by.iter().map(|c| c * c).sum::<f64>().sqrt();
        assert!(close(far, 12.0), "{part}: {change:?}");
    }
}
