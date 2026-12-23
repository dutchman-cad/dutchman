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
