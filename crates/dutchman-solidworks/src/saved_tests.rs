//! Rows as SolidCraft saved them from synthetic designs (`tests/rows`), some with one setting
//! changed to reach a case.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::generate;
use super::more_tests::generated;

fn rows(design: &str) -> Vec<Value> {
    let text = match design {
        "air" => include_str!("../tests/rows/air.json"),
        "emoji" => include_str!("../tests/rows/emoji.json"),
        "hole-counterbore" => include_str!("../tests/rows/hole-counterbore.json"),
        "hole-sketch-points" => include_str!("../tests/rows/hole-sketch-points.json"),
        "loose-corners" => include_str!("../tests/rows/loose-corners.json"),
        "names" => include_str!("../tests/rows/names.json"),
        "other-axis" => include_str!("../tests/rows/other-axis.json"),
        "shared-edge" => include_str!("../tests/rows/shared-edge.json"),
        "sphere-new" => include_str!("../tests/rows/sphere-new.json"),
        "torus-new" => include_str!("../tests/rows/torus-new.json"),
        "up-counterbore" => include_str!("../tests/rows/up-counterbore.json"),
        "up-countersink" => include_str!("../tests/rows/up-countersink.json"),
        "up-drilled" => include_str!("../tests/rows/up-drilled.json"),
        "up-plate" => include_str!("../tests/rows/up-plate.json"),
        other => panic!("no rows for {other}"),
    };
    serde_json::from_str(text).unwrap()
}

/// `design` with `key` of its row `index` set to `value`.
fn with(design: &str, index: usize, key: &str, value: Value) -> Vec<Value> {
    let mut rows = rows(design);
    rows[index][key] = value;
    rows
}

fn refusal(rows: &[Value]) -> String {
    generate::macro_text(rows, &BTreeMap::new()).unwrap_err()
}

fn count(script: &str, start: &str) -> usize {
    script
        .lines()
        .filter(|line| line.trim_start().starts_with(start))
        .count()
}

/// The lines that cut whichever way the starts showed.
fn turned_cuts(script: &str) -> usize {
    script
        .lines()
        .filter(|line| line.contains("Xor (DrillSide < 0)"))
        .count()
}

#[test]
fn sketch_point_holes_take_the_side_the_start_faces_show() {
    // The plate is pulled up from the holes' own sketch, so SolidCraft drills up into it.
    let script = generated(&rows("up-plate"));
    assert!(script.contains("Dim DrillSide As Long\n"));
    let reset = script.find("    DrillSide = 0\n").unwrap();
    let first = script
        .find("    TakeSide -0.01, 0.003, 0, 0, 0, -1\n")
        .unwrap();
    let second = script
        .find("    TakeSide 0.012, -0.006, 0, 0, 0, -1\n")
        .unwrap();
    assert!(reset < first && first < second);
    assert_eq!(turned_cuts(&script), 1);
    for stop in [
        "on both sides of a hole's start, or on neither",
        "the holes of one step would drill opposite ways",
    ] {
        assert!(script.contains(stop), "{stop}");
    }
    // SolidCraft ignores the saved direction of these holes.
    assert_eq!(
        script,
        generated(&with("up-plate", 3, "direction", json!([0.0, 0.0, 1.0])))
    );
    // A sketch on the top face takes the same route.
    let top = generated(&rows("hole-sketch-points"));
    assert!(top.contains("    TakeSide -0.01, 0.003, 0.01, 0, 0, -1\n"));
    assert_eq!(turned_cuts(&top), 1);
}

#[test]
fn each_kind_of_sketch_point_hole_turns_with_its_side() {
    // Straight cuts turn by their direction; revolved profiles by their points' depths.
    let counterbore = generated(&rows("up-counterbore"));
    assert_eq!(turned_cuts(&counterbore), 2);
    assert!(!counterbore.contains("DrillSide * "));
    let countersink = generated(&rows("up-countersink"));
    assert_eq!(turned_cuts(&countersink), 1);
    assert!(countersink.contains("DrillSide * -0.003"));
    let drilled = generated(&rows("up-drilled"));
    assert_eq!(turned_cuts(&drilled), 1);
    assert!(drilled.contains("DrillSide * -0.006"));
}

#[test]
fn a_sketch_point_hole_up_to_a_point_needs_the_side_that_reaches_it() {
    let up = generated(&with("up-plate", 3, "to", json!([-10.0, 3.0, 4.0])));
    assert!(up.contains("If DrillSide <> -1 Then Fail"));
    let down = generated(&with(
        "hole-sketch-points",
        2,
        "to",
        json!([-10.0, 3.0, 4.0]),
    ));
    assert!(down.contains("If DrillSide <> 1 Then Fail"));
}

#[test]
fn a_hole_that_starts_in_the_air_stops_before_it_cuts() {
    // The sketch lies 2 mm above the plate.
    let script = generated(&rows("air"));
    let check = script
        .find("    TakeSide -0.01, 0.003, 0.012, 0, 0, -1\n")
        .unwrap();
    assert!(check < script.rfind("= Cut(").unwrap());
    // A hole placed at a position is checked too.
    let above = with("hole-counterbore", 1, "position", json!([9.0, 6.0, 12.0]));
    assert!(generated(&above).contains("    RequireFace 0.009, 0.006, 0.012\n"));
}

#[test]
fn corners_drawn_apart_still_close_the_outline() {
    let all = generated(&with(
        "loose-corners",
        1,
        "profiles",
        json!({"type": "all"}),
    ));
    let drawn = generated(&rows("loose-corners"));
    // "all" draws a copy that holds the rectangle and not the circle inside it.
    assert_eq!(count(&all, "AddLine ") - count(&drawn, "AddLine "), 4);
    assert_eq!(count(&all, "AddCircle "), count(&drawn, "AddCircle "));
}

#[test]
fn all_regions_of_rectangles_with_a_common_side_take_their_outline() {
    let all = generated(&rows("shared-edge"));
    let drawn = with(
        "shared-edge",
        1,
        "profiles",
        json!({"type": "drawn_material"}),
    );
    assert_eq!(
        count(&all, "AddLine ") - count(&generated(&drawn), "AddLine "),
        6
    );
}

#[test]
fn an_axis_in_another_sketch_is_that_sketchs_line() {
    let line = json!({"type": "line", "origin": [0.0, 0.0, 0.0], "dir": [0.0, 0.0, -10.0]});
    assert_eq!(
        generated(&rows("other-axis")),
        generated(&with("other-axis", 2, "axis", line))
    );
    let missing = json!({"type": "sketch_line", "sketch": 1, "curve": "l9"});
    assert!(refusal(&with("other-axis", 2, "axis", missing)).contains("another sketch"));
}

#[test]
fn settings_that_lowering_would_drop_are_refused_by_name() {
    // A hole cuts only the bodies it names.
    let script = generated(&with(
        "hole-counterbore",
        1,
        "participants",
        json!(["Body1"]),
    ));
    assert_eq!(count(&script, "AddScope Title"), 2);
    let mut drilled = with("hole-counterbore", 1, "participants", json!(["Body1"]));
    drilled[1]["hole"] = json!({"type": "simple"});
    assert_eq!(count(&generated(&drilled), "AddScope Title"), 1);
    let other = with("hole-counterbore", 1, "participants", json!(["Other"]));
    assert!(refusal(&other).contains("cannot name"));
    // A new body has no bodies to be limited to, as in SolidCraft.
    for design in ["hole-counterbore", "sphere-new", "torus-new"] {
        let script = generated(&with(design, 0, "participants", json!(["Body1"])));
        assert!(!script.contains("AddScope"), "{design}");
    }
    let mut cylinder = json!({"id": 1, "name": "Rod", "type": "cylinder", "base": [0.0, 0.0, 0.0],
        "radius": "8", "height": "15", "operation": "new_body"});
    cylinder["references"] = json!([{"distance": "3"}]);
    assert!(refusal(&[cylinder]).contains("references"));
}

#[test]
fn settings_that_leave_the_shape_alone_are_accepted() {
    for (key, value) in [
        ("participants", json!(["*"])),
        ("measure_from", json!("position")),
        ("old_surface_start", json!(true)),
        ("shell_piece_order", json!(true)),
        ("kernel_piece_order", json!(true)),
        ("least_face_piece_order", json!(true)),
        ("plain_face_names", json!(true)),
        ("pattern_names_in_order", json!(true)),
    ] {
        let script = generated(&with("hole-counterbore", 1, key, value));
        assert!(script.contains("RequireFace "), "{key}");
    }
    let mirrored = with("hole-counterbore", 1, "mirror_outward", json!(true));
    assert!(generated(&mirrored).contains("    RequireEntry 0.009, 0.006, 0.01, 0, 0, -1\n"));
}

#[test]
fn spheres_and_tori_keep_their_body_names() {
    let mut ball = rows("sphere-new").remove(0);
    ball["body_names"] = json!(["Ball body"]);
    let mut ring = rows("torus-new").remove(0);
    ring["id"] = json!(2);
    ring["body_names"] = json!(["Ring body"]);
    let merge = json!({"id": 3, "keep_tools": false, "name": "Merge", "operation": "join",
        "target": "Ball body", "tools": ["Ring body"], "type": "combine"});
    let script = generated(&[ball, ring, merge]);
    assert!(script.contains("Title = \"Ball body\""));
    assert!(script.contains("Title = \"Ring body\""));
    assert_eq!(count(&script, "NameBody Made("), 2);
}

#[test]
fn a_made_sketch_does_not_take_a_users_name() {
    let script = generated(&rows("names"));
    assert_eq!(count(&script, "Title = \"Ball sketch\""), 1);
    assert_eq!(count(&script, "Title = \"Ball sketch (2)\""), 1);
}

#[test]
fn long_names_fit_vbas_lines() {
    let script = generated(&rows("emoji"));
    assert!(script.contains("ChrW(55357)"));
    assert!(script.lines().all(|line| line.len() <= 1023));
}

#[test]
fn many_hole_starts_are_checked_in_procedures_of_their_own() {
    let mut rows = rows("hole-sketch-points");
    let ids: Vec<String> = (1..=450).map(|number| format!("p{number}")).collect();
    let mut points = vec![rows[1]["sketch"]["points"][0].clone()];
    points.extend(ids.iter().enumerate().map(|(number, id)| {
        let (column, line) = (number % 30, number / 30);
        json!({"id": id, "fixed": false, "pos": [column as f64 - 15.0, line as f64 - 8.0]})
    }));
    rows[1]["sketch"]["points"] = Value::Array(points);
    rows[2]["points"]["ids"] = json!(ids);
    rows[2]["diameter"] = json!("0.5");
    let script = generated(&rows);
    assert!(script.contains("Part3()\n"));
    assert_eq!(count(&script, "TakeSide "), 450);
    let mut lines = 0;
    for line in script.lines() {
        if line.starts_with("Private Sub HoleStarts") {
            lines = 0;
        }
        lines += usize::from(line.trim_start().starts_with("TakeSide "));
        assert!(lines <= 200);
    }
}

#[test]
fn no_golden_repeats_a_comment_line() {
    let folder = format!("{}/tests/golden", env!("CARGO_MANIFEST_DIR"));
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let script = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = script.lines().collect();
        for pair in lines.windows(2) {
            assert!(
                !pair[0].starts_with('\'') || pair[0] != pair[1],
                "{}: {}",
                path.display(),
                pair[0]
            );
        }
    }
}
