//! The package a reading module hands back has the fields Dutchman reads.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use dutchman_module::package::{ArcRun, Area, Model, Overlay, Package, PlacedPart};
use serde_json::{json, Value};

fn board() -> Package {
    let mut package = Package::new("Board");
    package.models.push(Model::step("board", "board.step"));
    package.parts.push(PlacedPart::new("Board", "board"));
    let mut copper = Overlay::new("Copper top", "copper", "Board", 1.6);
    copper
        .areas
        .push(Area::new(vec![[0.0, 0.0], [5.0, 0.0], [5.0, 5.0]]));
    package.overlays.push(copper);
    package
}

#[test]
fn a_package_has_the_documented_fields_and_no_empty_ones() {
    let text = board().to_json().unwrap();
    let raw: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        raw,
        json!({
            "schema": "dutchman.parts/1", "name": "Board", "units": "mm",
            "models": [{"id": "board", "file": "board.step"}],
            "parts": [{"name": "Board", "model": "board", "notes": [],
                "transform": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]}],
            "overlays": [{"name": "Copper top", "kind": "copper", "part": "Board", "z": 1.6,
                "areas": [{"outer": [[0.0, 0.0], [5.0, 0.0], [5.0, 5.0]], "holes": []}]}],
            "notes": []
        })
    );
}

const HALF: ArcRun = ArcRun {
    from: 0,
    to: 2,
    center: [2.5, 0.0],
    radius: 2.5,
    ccw: true,
};

#[test]
fn arcs_are_written_and_checked() {
    let mut package = board();
    let area = &mut package.overlays[0].areas[0];
    area.holes = vec![vec![[1.0, 0.5], [2.0, 1.0], [2.0, 0.5]]];
    area.outer_arcs = vec![HALF];
    area.holes_arcs = vec![vec![]];
    let raw: Value = serde_json::from_str(&package.to_json().unwrap()).unwrap();
    let area = &raw["overlays"][0]["areas"][0];
    assert_eq!(
        area["outer_arcs"],
        json!([{"from": 0, "to": 2, "center": [2.5, 0.0], "radius": 2.5, "ccw": true}])
    );
    assert_eq!(area["holes_arcs"], json!([[]]));

    let broken: [(&str, fn(&mut Area)); 6] = [
        ("its boundary has 3 points", |area| area.outer_arcs[0].to = 3),
        ("a radius over 0", |area| area.outer_arcs[0].radius = 0.0),
        ("a radius over 0", |area| {
            area.outer_arcs[0].radius = f64::NAN
        }),
        ("a radius over 0", |area| {
            area.outer_arcs[0].center[1] = f64::INFINITY
        }),
        ("2 lists for 1 holes", |area| area.holes_arcs.push(vec![])),
        ("its boundary has 3 points", |area| {
            area.holes_arcs[0].push(ArcRun { from: 7, ..HALF })
        }),
    ];
    for (says, change) in broken {
        let mut package = package.clone();
        change(&mut package.overlays[0].areas[0]);
        let message = package.to_json().unwrap_err().to_string();
        assert!(message.contains(says), "{message}");
        assert!(message.contains("Copper top"), "{message}");
    }
}

#[test]
fn what_dutchman_would_refuse_is_an_error_here() {
    let broken: [(&str, fn(&mut Package)); 9] = [
        ("two models", |package| {
            package.models.push(Model::step("board", "b.step"))
        }),
        ("inside the package", |package| {
            package.models[0].file = "/b.step".to_owned()
        }),
        ("no model", |package| {
            package.parts[0].model = "lid".to_owned()
        }),
        ("not a number", |package| {
            package.parts[0].transform[0][3] = f64::NAN
        }),
        ("#1f7a3d", |package| {
            package.parts[0].color = Some("green".to_owned())
        }),
        ("from 0 to 1", |package| {
            package.parts[0].metallic = Some(2.0)
        }),
        ("no part", |package| {
            package.overlays[0].part = "Lid".to_owned()
        }),
        ("not a number", |package| {
            package.overlays[0].areas[0].outer[0][0] = f64::INFINITY
        }),
        ("1 mm thick", |package| {
            package.overlays[0].thickness = Some(1.6)
        }),
    ];
    for (says, change) in broken {
        let mut package = board();
        change(&mut package);
        let message = package.to_json().unwrap_err().to_string();
        assert!(message.contains(says), "{message}");
    }
}
