//! FreeCAD Part workbench documents made by `fixtures/freecad_part.py`: each tree of objects
//! becomes one history whose steps name bodies an earlier step made.
#![cfg(feature = "freecad")]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeSet;
use std::path::Path;

use dutchman_core::{Format, Report};
use serde_json::{json, Value};

/// The document view of a fixture, with the losses of its decode.
fn read(file: &str) -> (Value, Report) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(file);
    let mut report = Report::default();
    let model = dutchman_core::read(Format::FreeCadDocument, &path, &mut report).unwrap();
    (dutchman_core::ir_wire::to_value(&model.ir).unwrap(), report)
}

fn features(document: &Value) -> Vec<&Value> {
    let mut rows: Vec<&Value> = document["model"]["features"]
        .as_array()
        .unwrap()
        .iter()
        .collect();
    rows.sort_by_key(|row| row["ordinal"].as_u64().unwrap());
    rows
}

fn names<'a>(rows: &[&'a Value]) -> Vec<&'a str> {
    rows.iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect()
}

fn operation(row: &Value) -> &Value {
    &row["definition"]["value"]
}

fn named<'a>(rows: &[&'a Value], name: &str) -> &'a Value {
    rows.iter()
        .copied()
        .find(|row| row["name"] == name)
        .unwrap()
}

/// Every step is mapped, and the steps that make bodies account for every converted body.
fn assert_complete(file: &str, document: &Value, rows: &[&Value]) {
    for row in rows {
        assert_ne!(operation(row)["kind"], "native", "{file}: {row}");
    }
    let made: BTreeSet<&str> = rows
        .iter()
        .flat_map(|row| row["outputs"].as_array().unwrap())
        .filter_map(Value::as_str)
        .collect();
    for body in document["geometry"]["bodies"].as_array().unwrap() {
        let id = body["id"].as_str().unwrap();
        assert!(made.contains(id), "{file}: no step makes {id}");
    }
}

#[test]
fn part_trees_become_histories_in_the_order_their_objects_need() {
    for (file, order) in [
        (
            "part-cut-of-fuse.FCStd",
            &["Box", "Cylinder", "Fusion", "Tool", "Cut"][..],
        ),
        ("part-extrude.FCStd", &["Sketch", "Extrude"][..]),
        (
            "part-nested.FCStd",
            &["A", "B", "C", "D", "Fuse", "Cut", "Common"][..],
        ),
        (
            "part-reuse.FCStd",
            &["A", "B", "A copy", "Common", "Common placement", "Cut"][..],
        ),
        (
            "part-solids.FCStd",
            &[
                "Box",
                "Sketch",
                "Revolve",
                "Sphere",
                "Tilted",
                "Tilted placement",
                "Compound",
                "Torus",
                "Torus placement",
                "Fusion",
                "Fusion placement",
            ][..],
        ),
    ] {
        let (document, report) = read(file);
        let rows = features(&document);
        assert_eq!(names(&rows), order, "{file}: {:?}", report.losses());
        assert_complete(file, &document, &rows);
    }
}

#[test]
fn part_sizes_stay_on_the_steps_the_file_states_them_on() {
    let (document, _) = read("part-cut-of-fuse.FCStd");
    let rows = features(&document);
    let plate = named(&rows, "Box");
    assert_eq!(operation(plate)["kind"], "block");
    assert_eq!(
        operation(plate)["value"]["dimensions"],
        json!([30.0, 20.0, 10.0])
    );
    assert_eq!(
        plate["source_properties"]["bound_parameter"],
        "Height, Length, Width"
    );
    let cut = &operation(named(&rows, "Cut"))["value"];
    assert_eq!(cut["op"], "cut");
    assert_eq!(cut["operands"]["target"]["value"], plate["outputs"]);
    assert_eq!(
        cut["operands"]["tools"]["value"]["bodies"][0]["feature"],
        named(&rows, "Tool")["id"]
    );

    let (document, _) = read("part-extrude.FCStd");
    let rows = features(&document);
    let extrude = &operation(named(&rows, "Extrude"))["value"];
    assert_eq!(extrude["op"], "new_body");
    assert!(extrude["extent"].to_string().contains("9.0"), "{extrude}");
}

#[test]
fn a_refused_part_object_stops_after_the_objects_it_does_not_touch() {
    let (document, _) = read("part-refused.FCStd");
    let rows = features(&document);
    assert_eq!(names(&rows), ["Slab", "Tool", "Cut", "Block", "Fillet"]);
    let native: Vec<&str> = rows
        .iter()
        .filter(|row| operation(row)["kind"] == "native")
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(native, ["Fillet"]);
}

/// The projection's own notes on a fixture, beside its rows.
fn projected(file: &str) -> (Vec<Value>, Report) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(file);
    let model =
        dutchman_core::read(Format::FreeCadDocument, &path, &mut Report::default()).unwrap();
    let mut report = Report::default();
    let (rows, _) = dutchman_core::design_history::project(&model.ir, &mut report).unwrap();
    (rows["features"].as_array().unwrap().clone(), report)
}

fn native_names(rows: &[Value]) -> Vec<&str> {
    rows.iter()
        .filter(|row| operation(row)["kind"] == "native")
        .map(|row| row["name"].as_str().unwrap())
        .collect()
}

#[test]
fn a_shown_part_object_that_failed_in_freecad_keeps_its_row() {
    let (rows, report) = projected("part-failed.FCStd");
    let rows: Vec<&Value> = rows.iter().collect();
    assert_eq!(names(&rows), ["A", "B", "Cut", "C", "Fillet"]);
    let fillet = named(&rows, "Fillet");
    assert_eq!(operation(fillet)["kind"], "native");
    assert!(
        report
            .losses()
            .iter()
            .any(|loss| loss.subject == "Fillet" && loss.detail.contains("holds no shape")),
        "{:?}",
        report.losses()
    );
    assert!(!report
        .losses()
        .iter()
        .any(|loss| loss.detail.contains("no shown object uses it")));
}

#[test]
fn a_part_compound_of_overlapping_objects_is_marked() {
    use dutchman_core::design_history::{CODE_JOINED_COMPOUND, UNPROVEN_JOIN};

    let marked = |rows: &[Value]| -> Vec<String> {
        rows.iter()
            .filter(|row| row["source_properties"][UNPROVEN_JOIN] == "true")
            .map(|row| row["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let (rows, report) = projected("part-overlap.FCStd");
    assert_eq!(marked(&rows), ["Compound"]);
    assert!(report.losses().iter().any(
        |loss| loss.code.as_deref() == Some(CODE_JOINED_COMPOUND) && loss.subject == "Compound"
    ));
    // The compound of `part-solids` holds two boxes with room between them.
    let (rows, report) = projected("part-solids.FCStd");
    assert!(marked(&rows).is_empty(), "{rows:?}");
    assert!(!report
        .losses()
        .iter()
        .any(|loss| loss.code.as_deref() == Some(CODE_JOINED_COMPOUND)));
}

#[test]
fn a_skewed_part_cylinder_is_not_written_straight() {
    let (rows, report) = projected("part-skew.FCStd");
    assert_eq!(native_names(&rows), ["Skewed", "Cut"]);
    assert!(
        report
            .losses()
            .iter()
            .any(|loss| loss.subject == "Skewed" && loss.detail.contains("skewed")),
        "{:?}",
        report.losses()
    );
}

#[test]
fn part_objects_inside_a_placed_part_are_not_arranged_as_a_tree() {
    // The container places its objects, which the tree does not follow.
    let (document, _) = read("part-placed.FCStd");
    for row in document["model"]["features"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let id = row["id"].as_str().unwrap();
        assert!(
            !id.contains("/placement/") && !id.contains("/copy/"),
            "{row}"
        );
    }
}
