//! The example module says what a step does, and also what it leaves out.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
#[allow(dead_code)] // Its `main` isn't called here.
#[path = "../examples/dutchman-readable.rs"]
mod readable;

use std::ffi::OsString;
use std::fs;

use common::Folder;
use readable::Readable;
use serde_json::{json, Value};

/// The text and the reply for a design folder.
fn written(folder: &Folder) -> (String, Value) {
    let out = Folder::new();
    let file = out.0.join("a.txt");
    let args: [OsString; 5] = [
        "write".into(),
        folder.0.clone().into_os_string(),
        "--out".into(),
        file.clone().into_os_string(),
        "--json".into(),
    ];
    let mut printed = Vec::new();
    let worked = dutchman_module::run(&Readable, &args, &mut printed);
    let reply: Value = serde_json::from_slice(&printed).unwrap();
    assert!(worked, "{reply}");
    (fs::read_to_string(file).unwrap(), reply)
}

fn one_step(operation: Value) -> (String, Value) {
    let history = common::history(json!([common::step("s1", operation)]));
    written(&Folder::with(&history))
}

fn mm(value: f64) -> Value {
    json!({"value": value, "unit": "mm"})
}

fn degrees(value: f64) -> Value {
    json!({"value": value.to_radians(), "unit": "rad"})
}

fn assert_says(text: &str, words: &[&str]) {
    for one in words {
        assert!(text.contains(one), "{one:?} is not in:\n{text}");
    }
}

#[test]
fn a_hole_is_described_with_its_head_its_bottom_and_its_bodies() {
    let (text, reply) = one_step(json!({
        "kind": "hole", "places": [{"at": [1, 2, 3], "direction": [0, 0, -1]}],
        "start_faces": [{"of": "face", "known": "described", "reason": "made up",
            "face": {"point": [7, 8, 9]}}],
        "diameter": mm(4.0), "end": {"kind": "distance", "distance": mm(12.0)},
        "head": {"kind": "counterbore", "diameter": mm(8.0), "depth": mm(3.0)},
        "bottom": {"kind": "cone", "angle": degrees(118.0), "depth_includes_cone": false},
        "effect": {"result": "cut", "bodies": {"stated": "listed", "ids": ["b1", "b2"]}}
    }));
    assert_says(
        &text,
        &[
            "1 holes, 4 mm, 12 mm deep",
            "a counterbore 8 mm wide and 3 mm deep",
            "a cone at its bottom of 118° below the depth",
            "starting on the face at (7, 8, 9) (made up)",
            "on the bodies b1, b2",
            "at (1, 2, 3) along (0, 0, -1)",
        ],
    );
    assert_eq!(reply["steps"][0]["outcome"], "mapped");
    // The text is never the whole history, and a note says what is missing.
    assert_eq!(reply["history"], "partly");
    assert_eq!(reply["notes"][0]["severity"], "Dropped");
}

#[test]
fn a_fillet_is_described_with_each_radius_and_the_edges_it_runs_on_to() {
    let (text, _) = one_step(json!({"kind": "variable_fillet", "sets": [{
        "edges": [{"of": "edge", "known": "no", "reason": "made up"}],
        "along_tangent_edges": true,
        "size": {"kind": "variable", "between": "smooth",
            "start": {"kind": "vertex", "at": [5, 0, 0]},
            "stations": [
                {"at": {"along": "chain", "fraction": 0}, "radius": mm(1.0)},
                {"at": {"along": "chain", "fraction": 1}, "radius": mm(2.5)}]}}]}));
    assert_says(
        &text,
        &[
            "a radius that changes (smooth) from (5, 0, 0)",
            "1 mm at 0 of the chain, 2.5 mm at 1 of the chain",
            "every edge that continues them smoothly",
            "edge we don't know the place of (made up)",
        ],
    );
}

#[test]
fn bodies_nobody_could_read_are_in_the_text() {
    let (text, _) = one_step(json!({
        "kind": "revolve", "profile": {"kind": "faces", "faces": []},
        "axis": {"through": [0, 0, 0], "direction": [0, 0, 1]},
        "first": {"kind": "angle", "angle": degrees(90.0)},
        "effect": {"result": "cut", "bodies": {"stated": "check_future_kind"}}
    }));
    assert_says(
        &text,
        &[
            "cut by turning 90°",
            "on bodies that could not be read",
            "from a face that is not stated",
        ],
    );
}

#[test]
fn a_step_with_a_new_part_is_dropped() {
    let (text, reply) = one_step(json!({
        "kind": "revolve", "profile": {"kind": "faces", "faces": []},
        "axis": {"through": [0, 0, 0], "direction": [0, 0, 1]},
        "first": {"kind": "check_future_kind"}, "effect": {"result": "cut"}
    }));
    assert_says(&text, &["not read.", "check_future_kind"]);
    assert_eq!(reply["steps"][0]["outcome"], "dropped");
    assert_eq!(reply["history"], "none");
}

#[test]
fn an_assembly_has_its_joints_and_says_what_is_missing() {
    let mut part = common::part("p1", "part");
    part["state"] = json!("unread");
    part["folder"] = Value::Null;
    part["reason"] = json!("It is odd.");
    let mut turned = common::at("i2", "p1", [4.0, 0.0, 0.0]);
    turned["placement"]["x_axis"] = json!([0, 1, 0]);
    turned["placement"]["y_axis"] = json!([-1, 0, 0]);
    let mut document = common::assembly(
        json!([part]),
        json!([common::at("i1", "p1", [0.0, 0.0, 0.0]), turned]),
    );
    document["held"] = json!([["i1"]]);
    document["held_in_source"] = json!(3);
    document["joints"] = json!("in_joint_list");
    document["joints_in_source"] = json!(2);
    let frame = json!({"origin": [4, 0, 0], "axis": [0, 0, 1], "second_direction": [1, 0, 0]});
    document["joint_list"] = json!([
        {"id": "j1", "source_id": null, "name": "Hinge", "type": "pin_slot", "suppressed": true,
         "locked": null, "state": "described", "position": null,
         "first": {"instance": [], "frame": frame}, "second": {"instance": ["i2"]}},
        {"id": "j2", "source_id": null, "name": null, "type": null, "suppressed": null,
         "locked": null, "state": "unread", "reason": "It is odd too."}
    ]);
    let folder = Folder::new();
    common::put_assembly(&folder, ".", &document);
    let (text, reply) = written(&folder);
    assert_says(
        &text,
        &[
            "i1 at (0, 0, 0), part not read: It is odd.",
            "i2 at (4, 0, 0), with its axes along (0, 1, 0), (-1, 0, 0), and (0, 0, 1)",
            "i1 is held where it is.",
            "2 more are held, not known which.",
            "Hinge: pin slot from the assembly at (4, 0, 0) along (0, 0, 1) to i2 (suppressed)",
            "j2: unknown, not read: It is odd too.",
        ],
    );
    let notes = reply["notes"].as_array().unwrap();
    assert!(notes.iter().any(|note| note["message"]
        .as_str()
        .unwrap()
        .contains("inside the parts")));
}
