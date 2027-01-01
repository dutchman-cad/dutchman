//! The types read every example, keep what is unknown, and refuse what is broken.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::fs;

use dutchman_module::assembly::{Assembly, JointType, PartKind};
use dutchman_module::geometry::walk;
use dutchman_module::history::{History, Operation, Profile};
use dutchman_module::manifest::Manifest;
use dutchman_module::{Error, Field};
use serde_json::{json, Value};

/// The path of every object in a document that has a `kind`.
fn with_kind(value: &Value, at: String, found: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            if fields.contains_key("kind") {
                found.push(at.clone());
            }
            for (name, inner) in fields {
                with_kind(inner, format!("{at}/{name}"), found);
            }
        }
        Value::Array(rows) => {
            for (number, inner) in rows.iter().enumerate() {
                with_kind(inner, format!("{at}/{number}"), found);
            }
        }
        _ => {}
    }
}

fn add_field_everywhere(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.values_mut().for_each(add_field_everywhere);
            fields.insert("x_future".to_owned(), json!({"kind": 1}));
        }
        Value::Array(rows) => rows.iter_mut().for_each(add_field_everywhere),
        _ => {}
    }
}

fn read(history: &Value) -> Result<History, Error> {
    History::from_json(history.to_string().as_bytes())
}

#[test]
fn every_example_history_reads_and_has_only_known_kinds() {
    for path in common::example_files("history.json") {
        let bytes = fs::read(&path).unwrap();
        let history = History::from_json(&bytes).unwrap_or_else(|err| panic!("{path:?}: {err}"));
        // `Unknown` prints like this wherever it is.
        let printed = format!("{history:?}");
        assert!(
            !printed.contains("Unknown("),
            "{path:?} has an unknown kind"
        );
        let raw: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(history.steps.len(), raw["steps"].as_array().unwrap().len());
        assert_eq!(history.notes.len(), raw["notes"].as_array().unwrap().len());
    }
}

#[test]
fn every_example_manifest_and_assembly_reads() {
    for path in common::example_files("manifest.json") {
        let manifest: Manifest = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(manifest.schema, "dutchman.handover/1", "{path:?}");
    }
    let path = &common::example_files("assembly.json")[0];
    let assembly = Assembly::from_json(&fs::read(path).unwrap()).unwrap();
    assert_eq!(assembly.parts[0].kind, PartKind::Part);
    assert_eq!(assembly.parts[0].history_withheld, Field::Null);
    assert_eq!(assembly.parts[1].history_withheld, Field::Missing);
    let lost = assembly.instance("left-out-1").unwrap();
    assert_eq!(lost.file, Field::Value("cover.ipt".to_owned()));
    assert_eq!(
        assembly.instance("instance-1").unwrap().file,
        Field::Missing
    );
    let [hinge, gears] = &assembly.joint_list[..] else {
        panic!("two joints")
    };
    assert_eq!(hinge.joint_type, Some(JointType::Revolute));
    assert_eq!(hinge.position.value().unwrap().turn, Some(0.0));
    assert_eq!(
        (&gears.joint_type, &gears.position),
        (&None, &Field::Missing)
    );
}

#[test]
fn every_boundary_of_the_examples_can_be_walked() {
    let mut rings = 0;
    for path in common::example_files("history.json") {
        let history = History::from_json(&fs::read(&path).unwrap()).unwrap();
        for step in &history.steps {
            let profile: &Profile = match &step.operation {
                Operation::Extrude(extrude) => &extrude.profile,
                Operation::Revolve(revolve) => &revolve.profile,
                _ => continue,
            };
            let sketch = history.sketch(profile.sketch().unwrap()).unwrap();
            for ring in profile.rings().unwrap() {
                let walked = walk(sketch, ring.pieces)
                    .unwrap_or_else(|err| panic!("{path:?}, {}: {err}", step.name));
                assert_eq!(walked.len(), ring.pieces.len());
                rings += 1;
            }
        }
    }
    assert!(rings > 0);
}

#[test]
fn a_new_field_in_every_object_changes_nothing() {
    for path in common::example_files("history.json") {
        let mut raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let before = read(&raw).unwrap();
        add_field_everywhere(&mut raw);
        assert_eq!(read(&raw).unwrap(), before, "{path:?}");
    }
    for path in common::example_files("assembly.json") {
        let mut raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let before = Assembly::from_json(raw.to_string().as_bytes()).unwrap();
        add_field_everywhere(&mut raw);
        let after = Assembly::from_json(raw.to_string().as_bytes()).unwrap();
        assert_eq!(after, before);
    }
}

#[test]
fn an_unknown_kind_anywhere_keeps_its_raw_json() {
    for path in common::example_files("history.json") {
        let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let mut places = Vec::new();
        with_kind(&raw, String::new(), &mut places);
        for place in places {
            let mut newer = raw.clone();
            newer.pointer_mut(&place).unwrap()["kind"] = json!("check_future_kind");
            let history = read(&newer).unwrap_or_else(|err| panic!("{path:?} at {place}: {err}"));
            assert!(
                format!("{history:?}").contains("check_future_kind"),
                "{place}"
            );
        }
    }
    let odd = json!({"kind": "check_future_kind", "deep": {"list": [1, null]}});
    let history = read(&common::history(json!([common::step("s", odd.clone())]))).unwrap();
    let Operation::Unknown(unknown) = &history.steps[0].operation else {
        panic!("a known kind")
    };
    assert_eq!(
        (unknown.kind.as_str(), &unknown.raw),
        ("check_future_kind", &odd)
    );
    assert!(history.steps[0].operation.unread_reason().is_some());
}

/// The reason each of these steps can't be rebuilt.
fn unread_reason(operation: Value) -> Option<String> {
    let history = read(&common::history(json!([common::step("s", operation)]))).unwrap();
    history.steps[0].operation.unread_reason()
}

#[test]
fn a_step_with_an_unknown_part_can_not_be_rebuilt() {
    let new = json!({"kind": "check_future_kind"});
    let mm = |value: f64| json!({"value": value, "unit": "mm"});
    let areas = json!({"kind": "areas", "sketch": "k", "areas": []});
    let extrude = json!({
        "kind": "extrude", "profile": areas, "direction": [0, 0, 1],
        "start": {"kind": "profile"}, "first": {"kind": "through_all"},
        "second": {"kind": "distance", "distance": mm(4.0)}, "effect": {"result": "new_body"}
    });
    let mut thin = extrude.clone();
    thin["kind"] = json!("thin_extrude");
    thin["wall"] = json!({
        "thickness": {"kind": "both_sides", "total": mm(2.0)}, "ends": {"kind": "merged"},
        "corners": null
    });
    let hole = json!({
        "kind": "hole", "places": [], "diameter": mm(3.0), "end": {"kind": "through_all"},
        "effect": {"result": "cut"}
    });
    let fillet = json!({"kind": "variable_fillet", "sets": [{
        "edges": [], "along_tangent_edges": false, "size": {"kind": "variable", "stations": [],
            "between": "linear", "start": {"kind": "first_edge_start"}}}]});
    let arm = json!({"from": 0, "to": 2, "count": {"value": 3},
        "spacing": {"kind": "pitch", "pitch": mm(5.0)}});
    let pattern = json!({
        "kind": "pattern", "repeats": {"kind": "steps", "steps": ["a"]}, "result": "new_bodies",
        "count_includes_original": true, "layout": {"kind": "stages", "stages": [
            {"kind": "linear_arms", "runs": [{"direction": [1, 0, 0], "arms": [arm]}]}]}
    });
    let together = json!({"kind": "sweeps_together", "sweeps": [extrude, extrude]});
    let cases: [(&Value, &[&str]); 6] = [
        (&extrude, &["/profile", "/start", "/first", "/second"]),
        (&thin, &["/first", "/wall/thickness", "/wall/ends", "/wall/corners"]),
        (&hole, &["/end", "/head", "/bottom"]),
        (&fillet, &["/sets/0/size", "/sets/0/size/start"]),
        (
            &pattern,
            &[
                "/repeats",
                "/layout",
                "/layout/stages/0",
                "/layout/stages/0/runs/0/arms/0/spacing",
            ],
        ),
        (&together, &["/sweeps/1", "/sweeps/1/first"]),
    ];
    for (known, places) in cases {
        assert_eq!(unread_reason(known.clone()), None, "{known}");
        for place in places {
            let mut newer = known.clone();
            match newer.pointer_mut(place) {
                Some(part) => *part = new.clone(),
                // The step has no such part yet.
                None => newer[&place[1..]] = new.clone(),
            }
            let why = unread_reason(newer).unwrap_or_else(|| panic!("{place} was not found"));
            assert!(why.contains("check_future_kind"), "{place}: {why}");
        }
    }
}

#[test]
fn unknown_bodies_and_picks_leave_a_step_described() {
    let fillet = json!({"kind": "fillet", "sets": [{
        "edges": [{"of": "edge", "known": "described", "reason": "made up",
            "edge": {"curve": {"kind": "check_future_kind"}}}],
        "along_tangent_edges": true,
        "size": {"kind": "radius", "radius": {"value": 1, "unit": "mm"}}}]});
    assert_eq!(unread_reason(fillet), None);
    let delete = json!({"kind": "delete_bodies", "removes": "selected",
        "bodies": {"stated": "check_future_kind"}});
    assert_eq!(unread_reason(delete), None);
}

#[test]
fn unknown_kinds_are_kept_inside_an_assembly_too() {
    let mut part = common::part("part-1", "check_future_kind");
    part["state"] = json!("check_future_state");
    let raw = common::assembly(json!([part]), json!([]));
    let assembly = Assembly::from_json(raw.to_string().as_bytes()).unwrap();
    assert_eq!(assembly.parts[0].kind.kind(), "check_future_kind");
    assert_eq!(assembly.parts[0].state.as_str(), "check_future_state");
}

#[test]
fn sweeps_inside_sweeps_stay_raw() {
    let inner = json!({"kind": "sweeps_together", "sweeps": []});
    let outer = json!({"kind": "sweeps_together", "sweeps": [inner]});
    let history = read(&common::history(json!([common::step("s", outer)]))).unwrap();
    let Operation::SweepsTogether(together) = &history.steps[0].operation else {
        panic!("another kind")
    };
    assert!(matches!(together.sweeps[0], Operation::Unknown(_)));
}

#[test]
fn a_field_that_has_to_be_stated_is_never_taken_for_null() {
    let mut step = common::step("s", json!({"kind": "stored_shape"}));
    assert_eq!(
        read(&common::history(json!([step.clone()]))).unwrap().steps[0].suppressed,
        None
    );
    step.as_object_mut().unwrap().remove("suppressed");
    let error = read(&common::history(json!([step]))).unwrap_err();
    assert!(error.to_string().contains("suppressed"), "{error}");
}

#[test]
fn broken_documents_get_a_message_and_no_panic() {
    let whole =
        fs::read(common::examples().join("freecad-pad-pocket-fillet/history.json")).unwrap();
    let whole = whole.trim_ascii_end();
    // Cut at many places, also in the middle of a character or a number.
    for end in (0..whole.len()).step_by(97) {
        assert!(History::from_json(&whole[..end]).is_err());
    }
    for text in [
        "",
        "null",
        "[]",
        "{}",
        "7",
        "\"text\"",
        "\u{0}",
        "{\"schema\": 1}",
    ] {
        assert!(History::from_json(text.as_bytes()).is_err(), "{text:?}");
        assert!(Assembly::from_json(text.as_bytes()).is_err(), "{text:?}");
    }
    assert!(History::from_json(&[0xff, 0xfe, 0x00]).is_err());
    let deep = "[".repeat(100_000);
    assert!(History::from_json(deep.as_bytes()).is_err());

    let mut inches = common::history(json!([]));
    inches["units"]["length"] = json!("in");
    assert!(read(&inches).unwrap_err().to_string().contains("mm"));
    let mut newer = common::history(json!([]));
    newer["schema"] = json!("dutchman.history/2");
    let message = read(&newer).unwrap_err().to_string();
    assert!(message.contains("dutchman.history/2") && message.contains("Update"));
}

#[test]
fn a_kind_with_wrong_fields_says_which() {
    let bad = json!({"kind": "sphere", "center": [0, 0], "radius": 3, "effect": {}});
    let message = read(&common::history(json!([common::step("s", bad)])))
        .unwrap_err()
        .to_string();
    assert!(message.contains("sphere"), "{message}");
}
