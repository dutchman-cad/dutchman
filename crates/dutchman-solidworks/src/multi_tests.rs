//! Text tests for parts with several bodies, the last comparison, and domes.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::generate;
use super::more_tests::{block, generated, step};

fn refusal(rows: &[Value]) -> String {
    generate::macro_text(rows, &BTreeMap::new()).unwrap_err()
}

/// A box that is a body of its own, under `body`.
fn body(id: u64, body: &str) -> Value {
    let mut row = block(20.0, 10.0, "4 mm");
    row["id"] = json!(id);
    row["name"] = json!(format!("Block {id}"));
    row["body_names"] = json!([body]);
    row
}

fn pin(id: u64, operation: &str, limit: (&str, Value)) -> Value {
    let mut row = step(
        id,
        "Pin",
        "cylinder",
        json!({"base": [3.0, 5.0, 4.0], "radius": "2 mm", "height": "3 mm",
            "operation": operation}),
    );
    row[limit.0] = limit.1;
    row
}

#[test]
fn a_second_body_takes_its_saved_name_and_is_not_merged() {
    let script = generated(&[body(1, "Left"), body(2, "Right")]);
    assert!(script.contains("Extrude(Made(2), Title, 0.004, False, False)"));
    assert!(script.contains("    Title = \"Left\"\n    NameBody Made(1), Title\n"));
    assert!(script.contains("    Title = \"Right\"\n    NameBody Made(3), Title\n"));
    // One body needs no name.
    assert!(!generated(&[body(1, "Left")]).contains("NameBody"));
}

#[test]
fn a_step_that_names_bodies_changes_only_those() {
    for key in ["targets", "participants"] {
        let rows = [
            body(1, "Left"),
            body(2, "Right"),
            pin(3, "cut", (key, json!(["Right"]))),
        ];
        let script = generated(&rows);
        let limited =
            "    HoldNames\n    ScopeCount = 0\n    Title = \"Right\"\n    AddScope Title\n";
        assert!(script.contains(limited), "{key}");
        assert!(script.contains("    SelectScope\n"), "{key}");
        assert!(
            script.contains("True, ScopeCount = 0, False, False, False, 0, 0, False)"),
            "{key}"
        );
        assert!(script.contains("    KeepNames Nothing, Order\n"), "{key}");
    }
    let unknown = pin(2, "cut", ("targets", json!(["Other"])));
    assert!(refusal(&[body(1, "Left"), unknown]).contains("cannot name"));
    // Every body is what SolidWorks reaches anyway.
    let all = pin(3, "cut", ("participants", json!(["*"])));
    let script = generated(&[body(1, "Left"), body(2, "Right"), all]);
    assert!(!script.contains("SelectScope") && !script.contains("KeepNames"));
}

#[test]
fn a_join_keeps_the_oldest_name_and_must_join_something() {
    let rows = [
        body(1, "Left"),
        body(2, "Right"),
        pin(3, "join", ("targets", json!(["Left", "Right"]))),
    ];
    let script = generated(&rows);
    assert!(script.contains("    KeepNames Made(5), Order\n"));
    assert!(script.contains("If Count > HeldCount Then Fail \"this step joins nothing"));
    assert!(script.contains("    Order = Order & Title & vbLf\n"));
}

#[test]
fn an_intersecting_step_keeps_what_it_shares_with_the_body_it_names() {
    let rows = [
        body(1, "Left"),
        body(2, "Right"),
        pin(3, "intersect", ("targets", json!(["Left"]))),
    ];
    let script = generated(&rows);
    assert!(script.contains("    Title = \"Left\"\n    KeepCommonWith Title, Made(5)\n"));
    assert!(!script.contains("    KeepCommon\n"));
    let both = pin(3, "intersect", ("targets", json!(["Left", "Right"])));
    let error = refusal(&[body(1, "Left"), body(2, "Right"), both]);
    assert!(error.contains("several named bodies"), "{error}");
}

#[test]
fn a_repeat_of_a_limited_step_is_refused() {
    let pattern = step(
        4,
        "Row",
        "pattern",
        json!({"features": [3], "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0],
            "count1": "2", "spacing1": "5 mm"}}),
    );
    let rows = [
        body(1, "Left"),
        body(2, "Right"),
        pin(3, "cut", ("targets", json!(["Left"]))),
        pattern,
    ];
    assert!(refusal(&rows).contains("limited to some bodies"));
}

#[test]
fn a_dome_is_drawn_from_its_face_as_the_macro_runs() {
    let dome = |fields: Value| step(2, "Cap", "dome", fields);
    let round = dome(json!({"face": [3.0, 5.0, 4.0], "height": "6 mm"}));
    let script = generated(&[block(20.0, 10.0, "4 mm"), round]);
    assert!(script.contains("= MakeDome(Title, 0.003, 0.005, 0.004, 0.006, False)\n"));
    assert!(script.contains("CreateEllipticalArc"));
    let ball = dome(json!({"face": [3.0, 5.0, 4.0], "height": "2 mm", "shape": "spherical"}));
    let script = generated(&[block(20.0, 10.0, "4 mm"), ball]);
    assert!(script.contains("0.002, True)\n"));
    let cut = dome(json!({"face": [3.0, 5.0, 4.0], "height": "2 mm", "reverse": true}));
    assert!(refusal(&[block(20.0, 10.0, "4 mm"), cut]).contains("cut into their body"));
}

#[test]
fn a_rib_says_why_it_is_not_written() {
    let rib = step(2, "Web", "rib", json!({"curves": ["l1"], "thickness": "3"}));
    let error = refusal(&[block(20.0, 10.0, "4 mm"), rib]);
    assert!(error.contains("depends on the faces it meets"), "{error}");
}
