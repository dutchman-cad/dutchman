//! What a FreeCAD sketch's external geometry refers to, read from documents made by
//! `fixtures/freecad-external-geometry/external_geometry.py`.
#![cfg(feature = "freecad")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
use std::path::Path;

use dutchman_core::{read, Format, Report};
use serde_json::{json, Value};

/// The sketch entity rows of `name` with an `external` field, and the report.
fn external(name: &str) -> (Vec<Value>, Report) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/freecad-external-geometry")
        .join(name);
    let mut report = Report::default();
    let model = read(Format::FreeCadDocument, &path, &mut report).unwrap();
    let wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    let rows = wire["model"]["sketch_entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row.get("external").is_some())
        .cloned()
        .collect();
    (rows, report)
}

fn near(point: &Value, at: [f64; 3]) -> bool {
    ["x", "y", "z"]
        .iter()
        .zip(at)
        .all(|(key, at)| (point[*key].as_f64().unwrap() - at).abs() < 1e-6)
}

#[test]
fn projected_edges_name_the_stored_edge_they_come_from() {
    let (rows, _) = external("edge.FCStd");
    assert_eq!(rows.len(), 2, "{rows:?}");
    let sides = [
        ([40.0, 0.0, 10.0], [40.0, 30.0, 10.0]),
        ([0.0, 30.0, 10.0], [40.0, 30.0, 10.0]),
    ];
    for (row, (a, b)) in rows.iter().zip(sides) {
        let external = &row["external"];
        assert_eq!(external["link"], "current");
        assert!(external["name"].as_str().unwrap().starts_with("Pad.Edge"));
        assert_eq!(external["edge"]["curve_kind"], "line");
        let (start, end) = (&external["edge"]["start"], &external["edge"]["end"]);
        assert!(
            (near(start, a) && near(end, b)) || (near(start, b) && near(end, a)),
            "{external}"
        );
    }
}

#[test]
fn a_projected_circle_carries_its_circle_and_its_center() {
    let (rows, _) = external("circle.FCStd");
    let curve = rows
        .iter()
        .find(|row| row["geometry"]["kind"] == "circle")
        .unwrap();
    let circle = &curve["external"]["edge"]["carrier"]["curve"];
    assert_eq!(circle["kind"], "circle");
    assert!(near(&circle["center"], [12.0, 9.0, 6.0]), "{circle}");
    let center = rows
        .iter()
        .find(|row| row["geometry"]["kind"] == "point")
        .unwrap();
    assert_eq!(
        center["external"],
        json!({"of": curve["id"], "role": "center"})
    );
    assert_eq!(center["construction"], true);
}

#[test]
fn a_projected_corner_carries_its_position() {
    let (rows, _) = external("vertex.FCStd");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(near(&rows[0]["external"]["vertex"], [40.0, 30.0, 10.0]));
}

#[test]
fn a_defining_edge_is_profile_geometry_with_a_source() {
    let (rows, _) = external("defining.FCStd");
    let edge = rows
        .iter()
        .find(|row| row["geometry"]["kind"] == "line")
        .unwrap();
    assert_eq!(edge["construction"], false);
    assert_eq!(edge["external"]["edge"]["curve_kind"], "line");
}

#[test]
fn a_broken_reference_says_so_and_names_no_source() {
    let (rows, _) = external("broken.FCStd");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["external"], json!({"link": "broken"}));
}

#[test]
fn references_the_writer_reports_are_not_reported_as_left_out() {
    for name in ["edge.FCStd", "circle.FCStd", "vertex.FCStd", "broken.FCStd"] {
        let (_, report) = external(name);
        assert!(
            report
                .losses()
                .iter()
                .all(|loss| loss.code.as_deref() != Some("freecad/sketch-reference")),
            "{name}: {:?}",
            report.losses()
        );
    }
}

#[test]
fn a_part_of_an_assembly_keeps_what_its_sketch_projects_from() {
    fn rows(model: &dutchman_core::Model, out: &mut Vec<Value>) {
        if let Some(assembly) = &model.assembly {
            assembly.parts.iter().for_each(|part| rows(part, out));
            return;
        }
        let wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
        out.extend(
            wire["model"]["sketch_entities"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|row| row.get("external").is_some())
                .cloned(),
        );
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/freecad-external-geometry/placed.FCStd");
    let mut report = Report::default();
    let model = read(Format::FreeCadDocument, &path, &mut report).unwrap();
    assert!(model.assembly.is_some());
    let mut found = Vec::new();
    rows(&model, &mut found);
    assert!(!found.is_empty());
    assert!(
        found
            .iter()
            .all(|row| row["external"]["edge"]["curve_kind"] == "line"),
        "{found:?}"
    );
}
