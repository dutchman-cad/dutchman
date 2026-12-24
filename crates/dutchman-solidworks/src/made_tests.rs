//! Text tests for steps written as plain steps.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::generate;
use super::more_tests::{generated, origin, sketch, step};

fn refusal(rows: &[Value]) -> String {
    generate::macro_text(rows, &BTreeMap::new()).unwrap_err()
}

fn cube(id: u64, name: &str, corner: [f64; 3], size: [&str; 3], body: &str) -> Value {
    step(
        id,
        name,
        "box",
        json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2],
            "centred": true, "operation": "new_body", "body_names": [body]}),
    )
}

fn block() -> Value {
    cube(1, "Block", [0.0, 0.0, 5.0], ["40", "30", "10"], "Body1")
}

fn rectangle(id: u64, name: &str, plane: Value, [u, v]: [f64; 2], [w, h]: [f64; 2]) -> Value {
    sketch(
        id,
        name,
        plane,
        json!([{"pos": [u, v]}, {"pos": [u + w, v]}, {"pos": [u + w, v + h]}, {"pos": [u, v + h]}]),
        json!([
            {"type": "line", "id": "l1", "a": 0, "b": 1},
            {"type": "line", "id": "l2", "a": 1, "b": 2},
            {"type": "line", "id": "l3", "a": 2, "b": 3},
            {"type": "line", "id": "l4", "a": 3, "b": 0}
        ]),
    )
}

fn sheet() -> Vec<Value> {
    let rule = json!({"thickness": "1 mm", "bend_radius": "Thickness"});
    vec![
        rectangle(1, "Flat", origin("XY"), [0.0, 0.0], [40.0, 30.0]),
        step(
            2,
            "Base",
            "sheet_base",
            json!({"sketch": 1, "profiles": {"type": "all"}, "rule": "Proof",
                "body_names": ["Body1"], "sheet_rule": rule}),
        ),
        step(
            3,
            "Up",
            "sheet_flange",
            json!({"edges": [[40.0, 15.0, 1.0]], "height": "20", "angle": "90",
                "position": "inside", "sheet_rule": rule}),
        ),
    ]
}

#[test]
fn sheet_metal_is_built_as_noted_plain_solids() {
    let rows = sheet();
    let (_, notes) = generate::macro_text(&rows, &BTreeMap::new()).unwrap();
    for name in ["Base", "Up"] {
        assert!(
            notes
                .iter()
                .any(|(step, note)| step.starts_with(name) && note.contains("plain solid")),
            "{notes:?}"
        );
    }
    generated(&rows);
    let mut unknown = sheet();
    unknown[1].as_object_mut().unwrap().remove("sheet_rule");
    assert!(refusal(&unknown).contains("rule could not be read"));
    let mut corner = sheet();
    corner[2]["edges"] = json!([[40.0, 15.0, 1.0], [20.0, 30.0, 1.0]]);
    assert!(refusal(&corner).contains("meet at a corner"));
    let mut off = sheet();
    off[2]["edges"] = json!([[20.0, 15.0, 1.0]]);
    assert!(refusal(&off).contains("not a side of the base"));
}

#[test]
fn a_boss_is_a_post_with_its_hole() {
    let boss = |extra: Value| {
        let mut boss = step(
            2,
            "Post",
            "boss",
            json!({"position": [0.0, 0.0, 10.0], "diameter": "8", "height": "10",
                "hole_diameter": "3", "hole_depth": "8"}),
        );
        for (key, value) in extra.as_object().unwrap() {
            boss[key] = value.clone();
        }
        vec![block(), boss]
    };
    generated(&boss(json!({})));
    assert!(refusal(&boss(json!({"draft": "2 deg"}))).contains("draft"));
    assert!(refusal(&boss(json!({"hole_diameter": "9"}))).contains("wider or deeper"));
}

#[test]
fn a_pocket_floor_takes_dogbones() {
    let plane = json!({"type": "offset", "base": origin("XY"), "distance": "10"});
    let rows = [
        block(),
        rectangle(2, "Pocket", plane, [-10.0, -6.0], [20.0, 12.0]),
        step(
            3,
            "Cut",
            "extrude",
            json!({"sketch": 2, "operation": "cut", "profiles": {"type": "all"},
                "extent": {"direction": "negative", "distance": "4"}}),
        ),
        step(
            4,
            "Relief",
            "dogbone",
            json!({"faces": [[0.0, 0.0, 6.0]], "diameter": "4"}),
        ),
    ];
    generated(&rows);
    let mut top = rows.clone();
    top[3]["faces"] = json!([[15.0, 0.0, 10.0]]);
    assert!(refusal(&top).contains("rectangular pocket"));
    let mut wide = rows;
    wide[3]["diameter"] = json!("7");
    assert!(refusal(&wide).contains("too large"));
}

#[test]
fn straight_frame_members_are_their_sections_extruded() {
    let path = sketch(
        1,
        "Spine",
        origin("XY"),
        json!([{"pos": [0.0, 0.0]}, {"pos": [100.0, 0.0]}, {"pos": [0.0, 30.0]},
            {"pos": [50.0, 30.0]}]),
        json!([{"type": "line", "id": "l1", "a": 0, "b": 1},
            {"type": "line", "id": "l2", "a": 2, "b": 3}]),
    );
    let member = |id: u64, name: &str, line: &str, profile: Value| {
        step(
            id,
            name,
            "frame_member",
            json!({"path_sketch": 1, "lines": [line], "names": {line: name},
                "profile": {"source": "library", "profile": profile}}),
        )
    };
    let bar = member(
        2,
        "Bar",
        "l1",
        json!({"kind": "round_bar", "diameter": "10"}),
    );
    let tube = member(
        3,
        "Tube",
        "l2",
        json!({"kind": "rect_tube", "width": "20", "height": "20", "wall": "2"}),
    );
    generated(&[path.clone(), bar, tube]);
    let beam = member(2, "Beam", "l1", json!({"kind": "i_beam"}));
    assert!(refusal(&[path, beam]).contains("this profile"));
}

#[test]
fn an_offset_tool_is_a_larger_one_and_removed_bodies_are_deleted() {
    let tool = step(
        2,
        "Tool",
        "cylinder",
        json!({"base": [0.0, 0.0, -10.0], "radius": "3", "height": "30",
            "operation": "new_body", "body_names": ["Body2"]}),
    );
    let clear = step(
        3,
        "Clear",
        "combine",
        json!({"target": "Body1", "tools": ["Body2"], "operation": "cut", "offset": "1"}),
    );
    let script = generated(&[block(), tool.clone(), clear.clone()]);
    assert!(script.contains("Body2 grown"), "{script}");
    assert_eq!(script.matches("    DropBody Source\n").count(), 1);
    // A tool changed since it was made cannot be grown exactly.
    let turned = step(
        4,
        "Turn",
        "move",
        json!({"bodies": ["Body2"], "translate": ["1", "0", "0"]}),
    );
    let mut late = clear;
    late["id"] = json!(5);
    assert!(refusal(&[block(), tool, turned, late]).contains("offset these tools"));
}

#[test]
fn a_boundary_fill_cuts_a_copy_of_its_tool() {
    let fill = |cell: [f64; 3], level: &str| {
        step(
            2,
            "Fill",
            "boundary_fill",
            json!({"tools": ["Body1"], "cells": [cell], "operation": "new_body",
                "remove_tools": true, "body_names": ["Body5"],
                "planes": [{"type": "offset", "base": origin("XY"), "distance": level}]}),
        )
    };
    let script = generated(&[block(), fill([0.0, 0.0, 2.0], "4")]);
    assert_eq!(script.matches("    MakeCombine 15902, ").count(), 1);
    assert_eq!(script.matches("    DropBody Source\n").count(), 1);
    assert!(refusal(&[block(), fill([0.0, 0.0, 2.0], "12")]).contains("miss their tool"));
    assert!(refusal(&[block(), fill([0.0, 0.0, 20.0], "4")]).contains("outside their tool"));
}

#[test]
fn a_parting_draft_of_a_box_is_two_drafted_halves() {
    let draft = step(
        2,
        "Parting",
        "parting_draft",
        json!({"angle": "5", "method": "shrink", "normal": [0.0, 0.0, 1.0],
            "plane": {"type": "offset", "base": origin("XY"), "distance": "5"}}),
    );
    let script = generated(&[block(), draft.clone()]);
    assert_eq!(script.matches("    DropBody Source\n").count(), 1);
    let hole = step(
        3,
        "Hole",
        "cylinder",
        json!({"base": [0.0, 0.0, 0.0], "radius": "3", "height": "10", "operation": "cut"}),
    );
    let mut late = draft;
    late["id"] = json!(4);
    assert!(refusal(&[block(), hole, late]).contains("unchanged box"));
}

#[test]
fn corner_chamfers_and_healed_chamfers_follow_from_the_box() {
    let corner = |vertex: [f64; 3]| {
        step(
            2,
            "Corner",
            "vertex_chamfer",
            json!({"vertices": [vertex], "distance": "2", "distance2": "3", "distance3": "4"}),
        )
    };
    generated(&[block(), corner([20.0, 15.0, 10.0])]);
    assert!(refusal(&[block(), corner([0.0, 15.0, 10.0])]).contains("unchanged box"));

    let bevel = step(
        2,
        "Bevel",
        "chamfer",
        json!({"edges": [[20.0, 15.0, 5.0], [-20.0, 15.0, 5.0]], "distance": "3"}),
    );
    let heal = |face: [f64; 3]| {
        step(
            3,
            "Heal",
            "delete_face",
            json!({"faces": [face], "grow": true}),
        )
    };
    generated(&[block(), bevel.clone(), heal([18.5, 13.5, 5.0])]);
    let elsewhere = refusal(&[block(), bevel, heal([0.0, 0.0, 10.0])]);
    assert!(elsewhere.contains("chamfered edge"), "{elsewhere}");
}

#[test]
fn a_thin_line_is_a_wall_and_a_moved_face_a_replaced_one() {
    let line = sketch(
        1,
        "Line",
        origin("XY"),
        json!([{"pos": [40.0, 0.0]}, {"pos": [70.0, 0.0]}]),
        json!([{"type": "line", "id": "l1", "a": 0, "b": 1}]),
    );
    let fence = |side: &str| {
        step(
            2,
            "Fence",
            "extrude",
            json!({"sketch": 1, "operation": "new_body",
                "extent": {"direction": "positive", "distance": "8"},
                "thin": {"curves": ["l1"], "thickness": "2", "side": side}}),
        )
    };
    generated(&[line.clone(), fence("center")]);
    assert!(refusal(&[line, fence("inside")]).contains("one side of a line"));

    let lift = step(
        2,
        "Lift",
        "transform_face",
        json!({"face": [0.0, 0.0, 10.0], "translate": ["0", "0", "2"],
            "rotate_axis": [0.0, 0.0, 1.0]}),
    );
    assert!(generated(&[block(), lift]).contains("ReplaceFace(Title"));
}

#[test]
fn inward_sides_of_a_loop_say_what_the_loop_does() {
    let outline = rectangle(1, "Tile", origin("XY"), [0.0, 0.0], [10.0, 10.0]);
    let tile = |side: &str| {
        step(
            2,
            "Raise",
            "extrude",
            json!({"sketch": 1, "operation": "new_body",
                "extent": {"direction": "positive", "distance": "4"},
                "profiles": {"type": "curves", "loops": [["l1", "l2", "l3", "l4"]],
                    "sides": [[{"curve": "l1", "side": side}]]}}),
        )
    };
    generated(&[outline.clone(), tile("left")]);
    assert!(!refusal(&[outline, tile("right")]).is_empty());
}

#[test]
fn a_corner_two_boxes_share_needs_the_body_named() {
    let beside = cube(5, "Beside", [25.0, 0.0, 5.0], ["10", "30", "10"], "Second");
    let mut corner = step(
        6,
        "Corner",
        "vertex_chamfer",
        json!({"vertices": [[20.0, 15.0, 10.0]], "distance": "2"}),
    );
    let rows = |corner: &Value| [block(), beside.clone(), corner.clone()];
    assert!(refusal(&rows(&corner)).contains("two bodies meet"));
    corner["body"] = json!("Second");
    generated(&rows(&corner));
}
