//! Goldens for the steps beyond sketches, extrusions, and full revolves. All rows are
//! synthetic, in the form the history mapper and saved designs give them.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeMap;

use dutchman_core::{Mode, Report, Writer};
use dutchman_solidcraft::saved::{Finished, SavedParameter};
use dutchman_solidcraft::MappedHistory;
use serde_json::{json, Value};

use super::{generate, vba_tests, SolidWorksWriter};

pub(super) fn origin(name: &str) -> Value {
    json!({"type": "origin", "name": name})
}

pub(super) fn sketch(id: u64, name: &str, plane: Value, points: Value, curves: Value) -> Value {
    json!({"type": "sketch", "id": id, "name": name, "plane": plane,
        "sketch": {"points": points, "curves": curves, "constraints": []}})
}

pub(super) fn rectangle(id: u64, name: &str, [x0, y0]: [f64; 2], [x1, y1]: [f64; 2]) -> Value {
    sketch(
        id,
        name,
        origin("XY"),
        json!([{"pos": [x0, y0]}, {"pos": [x1, y0]}, {"pos": [x1, y1]}, {"pos": [x0, y1]}]),
        json!([
            {"type": "line", "id": "c1", "a": 0, "b": 1},
            {"type": "line", "id": "c2", "a": 1, "b": 2},
            {"type": "line", "id": "c3", "a": 2, "b": 3},
            {"type": "line", "id": "c4", "a": 3, "b": 0}
        ]),
    )
}

pub(super) fn circle(id: u64, name: &str, plane: Value, center: [f64; 2], radius: f64) -> Value {
    sketch(
        id,
        name,
        plane,
        json!([{"pos": center}]),
        json!([{"type": "circle", "id": "c1", "c": 0, "r": radius}]),
    )
}

pub(super) fn step(id: u64, name: &str, kind: &str, fields: Value) -> Value {
    let mut row = json!({"id": id, "name": name, "type": kind});
    for (key, value) in fields.as_object().unwrap() {
        row[key] = value.clone();
    }
    row
}

pub(super) fn block(length: f64, width: f64, height: &str) -> Value {
    step(
        1,
        "Block",
        "box",
        json!({"corner": [0.0, 0.0, 0.0], "length": format!("{length} mm"),
            "width": format!("{width} mm"), "height": height, "operation": "new_body"}),
    )
}

/// Volume 800 + 12π + 16π/3 + 3π² mm³.
fn solid_rows() -> Vec<Value> {
    vec![
        block(20.0, 10.0, "4 mm"),
        step(
            2,
            "Pin",
            "cylinder",
            json!({"base": [3.0, 5.0, 4.0], "radius": "2 mm", "height": "3 mm",
                "operation": "join"}),
        ),
        step(
            3,
            "Ball",
            "sphere",
            json!({"center": [17.0, 5.0, 4.0], "radius": "2 mm", "operation": "join"}),
        ),
        step(
            4,
            "Ring",
            "torus",
            json!({"center": [10.0, 5.0, 4.0], "major": "3 mm", "minor": "1 mm",
                "operation": "join"}),
        ),
    ]
}

/// A taper on an offset plane, a selected region from a start offset, and a cut up to a face.
fn end_rows() -> Vec<Value> {
    let rings = sketch(
        4,
        "Rings",
        origin("XY"),
        json!([{"pos": [15.0, 5.0]}]),
        json!([
            {"type": "circle", "id": "c1", "c": 0, "r": 3.0},
            {"type": "circle", "id": "c2", "c": 0, "r": 1.0}
        ]),
    );
    let offset = json!({"type": "offset", "base": origin("XY"), "distance": "4 mm"});
    vec![
        block(20.0, 10.0, "4 mm"),
        circle(2, "Boss sketch", offset, [9.0, 5.0], 2.0),
        step(
            3,
            "Boss",
            "extrude",
            json!({"sketch": 2, "operation": "join",
                "extent": {"distance": "3 mm", "taper": "-10 deg"}}),
        ),
        rings,
        step(
            5,
            "Groove",
            "extrude",
            json!({"sketch": 4, "operation": "cut",
                "profiles": {"type": "curves", "loops": [["c1"]]},
                "extent": {"direction": "negative", "distance": "2 mm", "start_offset": "4 mm"}}),
        ),
        circle(6, "Bore sketch", origin("XY"), [4.0, 5.0], 1.0),
        step(
            7,
            "Bore",
            "extrude",
            json!({"sketch": 6, "operation": "cut", "extent": {"to": [1.0, 1.0, 4.0]}}),
        ),
    ]
}

/// A quarter tube, less the part of a two-sided cut that meets it. Volume 88π/3 mm³.
fn turn_rows() -> Vec<Value> {
    let axis = json!({"type": "line", "origin": [0.0, 0.0, 0.0], "dir": [0.0, 1.0, 0.0]});
    vec![
        rectangle(1, "Wedge sketch", [2.0, 0.0], [6.0, 4.0]),
        step(
            2,
            "Wedge",
            "revolve",
            json!({"sketch": 1, "axis": axis, "angle": "90 deg", "operation": "new_body",
                "convention": "sketch_normal"}),
        ),
        rectangle(3, "Slice sketch", [3.0, 1.0], [5.0, 3.0]),
        step(
            4,
            "Slice",
            "revolve",
            json!({"sketch": 3, "axis": axis, "angle": "30 deg", "angle2": "60 deg",
                "operation": "cut", "convention": "sketch_normal"}),
        ),
    ]
}

fn blend_rows() -> Vec<Value> {
    vec![
        block(20.0, 10.0, "5 mm"),
        step(
            2,
            "Round",
            "fillet",
            json!({"edges": [[0.0, 0.0, 2.5]], "radius": "1 mm"}),
        ),
        step(
            3,
            "Bevel",
            "chamfer",
            json!({"edges": [[20.0, 0.0, 2.5]], "distance": "1 mm"}),
        ),
    ]
}

fn shell_rows() -> Vec<Value> {
    vec![
        block(20.0, 10.0, "5 mm"),
        step(
            2,
            "Hollow",
            "shell",
            json!({"faces": [[10.0, 5.0, 5.0]], "thickness": "1 mm"}),
        ),
    ]
}

fn draft_rows() -> Vec<Value> {
    vec![
        block(20.0, 10.0, "5 mm"),
        step(
            2,
            "Lean",
            "draft",
            json!({"faces": [[20.0, 5.0, 2.5]], "angle": "2 deg", "neutral": origin("XY"),
                "pull": [0.0, 0.0, 1.0]}),
        ),
    ]
}

/// Volume 800 + 16π mm³.
fn combine_rows() -> Vec<Value> {
    vec![
        block(20.0, 10.0, "4 mm"),
        circle(2, "Pin sketch", origin("XY"), [5.0, 5.0], 2.0),
        step(
            3,
            "Pin",
            "extrude",
            json!({"sketch": 2, "operation": "new_body", "extent": {"distance": "8 mm"}}),
        ),
        step(
            4,
            "Join",
            "combine",
            json!({"target": "Body1", "tools": ["Body2"], "operation": "join"}),
        ),
    ]
}

/// A counterbored hole, repeated in a row, about an axis, and across a plane. Volume
/// 4000 - 123.75π mm³.
fn hole_rows() -> Vec<Value> {
    let right = json!({"type": "offset", "base": origin("YZ"), "distance": "20 mm"});
    vec![
        block(40.0, 20.0, "5 mm"),
        step(
            2,
            "Screw",
            "hole",
            json!({"position": [5.0, 5.0, 5.0], "direction": [0.0, 0.0, -1.0],
                "diameter": "3 mm",
                "hole": {"type": "counterbore", "cb_diameter": "6 mm", "cb_depth": "2 mm"}}),
        ),
        step(
            3,
            "Row",
            "pattern",
            json!({"features": ["Screw"], "pattern": {"type": "rectangular",
                "dir1": [1.0, 0.0, 0.0], "count1": "3", "spacing1": "10 mm"}}),
        ),
        step(
            4,
            "Round",
            "pattern",
            json!({"features": ["Screw"], "pattern": {"type": "circular",
                "origin": [5.0, 10.0, 0.0], "axis": [0.0, 0.0, 1.0], "count": "2",
                "angle": "360 deg"}}),
        ),
        step(
            5,
            "Twin",
            "mirror",
            json!({"features": ["Screw"], "plane": right}),
        ),
    ]
}

pub(super) fn mapped(rows: Vec<Value>) -> MappedHistory {
    MappedHistory {
        features: Ok(rows),
        sketches: Vec::new(),
        outcomes: Vec::new(),
        parameter_values: BTreeMap::new(),
    }
}

/// A 20 x 10 mm plate whose width is a parameter and whose depth follows it. Volume 1000 mm³.
pub(super) fn related() -> (String, Report) {
    let mut plate = rectangle(1, "Plate sketch", [0.0, 0.0], [20.0, 10.0]);
    plate["sketch"]["constraints"] = json!([
        {"type": "horizontal", "l": 0},
        {"type": "vertical", "l": 1},
        {"type": "length", "l": 0, "value": 20.0, "param": "W"}
    ]);
    let pad = step(
        2,
        "Plate",
        "extrude",
        json!({"sketch": 1, "operation": "new_body", "extent": {"distance": "W / 4"}}),
    );
    let width = SavedParameter {
        name: "W".to_owned(),
        expression: "20 mm".to_owned(),
        unit: "mm".to_owned(),
        value: Some(20.0),
        model: false,
        comment: String::new(),
    };
    let mut out = Vec::new();
    let mut report = Report::default();
    SolidWorksWriter::new()
        .write_history(
            "Plate",
            &mapped(vec![plate, pad]),
            &[width],
            None,
            &mut out,
            &mut report,
        )
        .unwrap();
    let script = String::from_utf8(out).unwrap();
    assert_eq!(vba_tests::check(&script), Vec::<String>::new());
    (script, report)
}

pub(super) fn finished() -> Finished {
    Finished {
        step: "solid STEP\n".to_owned(),
        volume_mm3: 800.0,
        area_mm2: 640.0,
        bbox_mm: [[0.0, 0.0, 0.0], [20.0, 10.0, 4.0]],
        center_mm: [10.0, 5.0, 2.0],
        bodies: 1,
        faces: 6,
        steps: Vec::new(),
    }
}

/// A block, then a step that is not written.
fn partial(writer: &SolidWorksWriter) -> (String, Report) {
    let rows = vec![block(20.0, 10.0, "4 mm"), step(2, "Web", "loft", json!({}))];
    let mut out = Vec::new();
    let mut report = Report::default();
    writer
        .write_history(
            "Partial",
            &mapped(rows),
            &[],
            Some(&finished()),
            &mut out,
            &mut report,
        )
        .unwrap();
    let script = String::from_utf8(out).unwrap();
    assert_eq!(vba_tests::check(&script), Vec::<String>::new());
    (script, report)
}

pub(super) fn generated(rows: &[Value]) -> String {
    let script = generate::macro_text(rows, &BTreeMap::new()).unwrap().0;
    assert_eq!(vba_tests::check(&script), Vec::<String>::new());
    script
}

#[test]
fn further_steps_match_macro_goldens() {
    let (relations, report) = related();
    assert_eq!(report.outcome().unwrap().mode, Mode::History);
    for (kind, script, golden) in [
        (
            "solids",
            generated(&solid_rows()),
            include_str!("../tests/golden/solids.swb"),
        ),
        (
            "relations",
            relations,
            include_str!("../tests/golden/relations.swb"),
        ),
        (
            "ends",
            generated(&end_rows()),
            include_str!("../tests/golden/ends.swb"),
        ),
        (
            "turns",
            generated(&turn_rows()),
            include_str!("../tests/golden/turns.swb"),
        ),
        (
            "blends",
            generated(&blend_rows()),
            include_str!("../tests/golden/blends.swb"),
        ),
        (
            "shell",
            generated(&shell_rows()),
            include_str!("../tests/golden/shell.swb"),
        ),
        (
            "draft",
            generated(&draft_rows()),
            include_str!("../tests/golden/draft.swb"),
        ),
        (
            "combine",
            generated(&combine_rows()),
            include_str!("../tests/golden/combine.swb"),
        ),
        (
            "holes",
            generated(&hole_rows()),
            include_str!("../tests/golden/holes.swb"),
        ),
        (
            "partial",
            partial(&SolidWorksWriter::new()).0,
            include_str!("../tests/golden/partial.swb"),
        ),
    ] {
        if std::env::var_os("DUTCHMAN_SOLIDWORKS_BLESS").is_some() {
            let path = format!("{}/tests/golden/{kind}.swb", env!("CARGO_MANIFEST_DIR"));
            std::fs::write(path, &script).unwrap();
            continue;
        }
        assert_eq!(script, golden, "{kind}");
    }
}

#[test]
fn a_partial_history_returns_the_finished_shape_beside_the_macro() {
    let writer = SolidWorksWriter::new();
    let (script, report) = partial(&writer);
    assert_eq!(report.outcome().unwrap().mode, Mode::PartialHistory);
    let companions = writer.companion_files(script.as_bytes()).unwrap();
    assert_eq!(companions.len(), 1);
    assert!(companions[0].0.starts_with("Partial-finished-"));
    assert_eq!(companions[0].1, b"solid STEP\n");
    assert!(writer.companion_files(b"another macro").unwrap().is_empty());
}

#[test]
fn an_unreadable_history_imports_the_finished_shape() {
    let mut mapping = mapped(Vec::new());
    mapping.features = Err("a synthetic reason".to_owned());
    let mut out = Vec::new();
    let mut report = Report::default();
    SolidWorksWriter::new()
        .write_history(
            "Import",
            &mapping,
            &[],
            Some(&finished()),
            &mut out,
            &mut report,
        )
        .unwrap();
    assert_eq!(report.outcome().unwrap().mode, Mode::Import);
    assert!(SolidWorksWriter::new()
        .write_history("Import", &mapping, &[], None, &mut out, &mut report)
        .unwrap_err()
        .to_string()
        .contains("not supported yet"));
}

#[test]
fn steps_that_would_rebuild_something_else_are_refused_by_name() {
    let refused = |rows: Vec<Value>| generate::macro_text(&rows, &BTreeMap::new()).unwrap_err();
    for (mut rows, index, key, value) in [
        (blend_rows(), 1, "edges", json!([])),
        (shell_rows(), 1, "direction", json!("both")),
        (draft_rows(), 1, "angle", json!("0 deg")),
        (combine_rows(), 3, "tools", json!(["Body9"])),
        (hole_rows(), 1, "modeled", json!(true)),
        (hole_rows(), 2, "features", json!(["Nothing"])),
        (solid_rows(), 3, "minor", json!("5 mm")),
    ] {
        rows[index][key] = value;
        let error = refused(rows);
        assert!(error.contains("not supported yet"), "{key}: {error}");
    }
}
