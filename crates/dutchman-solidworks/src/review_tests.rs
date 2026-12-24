//! Rows as SolidCraft saves them, with all their keys, from synthetic designs: what the
//! macro must refuse, what it must accept, and what its history macros report.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeMap;

use dutchman_core::Report;
use dutchman_solidcraft::saved::{Finished, StepMeasure};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::more_tests::{
    block, circle, finished, generated, mapped, origin, related, sketch, step,
};
use super::{generate, SolidWorksWriter};

/// A 40 x 30 x 10 mm box, centered on the XY origin and standing on it.
fn saved_block() -> Value {
    json!({"body_names": ["Body1"], "centred": true, "corner": [0.0, 0.0, 5.0], "height": "10",
        "id": 1, "length": "40", "name": "Block", "operation": "new_body",
        "param_names": ["d1", "d2", "d3"], "suppressed": false, "type": "box", "width": "30"})
}

fn saved_circles(radii: &[f64]) -> Value {
    let curves: Vec<Value> = radii
        .iter()
        .enumerate()
        .map(|(number, r)| {
            json!({"c": 0, "construction": false, "id": format!("c{}", number + 1), "r": r,
                "type": "circle"})
        })
        .collect();
    sketch(
        2,
        "Ring",
        origin("XY"),
        json!([{"fixed": true, "id": "origin", "pos": [0.0, 0.0]}]),
        Value::Array(curves),
    )
}

fn saved_pull(operation: &str, extent: Value) -> Value {
    json!({"body_names": ["Body1"], "extent": extent, "id": 3, "name": "Pull",
        "name_kept_by": [], "operation": operation, "param_names": ["d4"],
        "profiles": {"type": "all"}, "sketch": 2, "suppressed": false, "type": "extrude"})
}

fn blind() -> Value {
    json!({"convention": "total_distance", "direction": "positive", "distance": "8"})
}

fn refusal(rows: &[Value]) -> String {
    generate::macro_text("Part", rows, &BTreeMap::new()).unwrap_err()
}

fn count(script: &str, start: &str) -> usize {
    script
        .lines()
        .filter(|line| line.trim_start().starts_with(start))
        .count()
}

#[test]
fn extrude_settings_that_change_the_shape_are_refused_by_name() {
    for (key, value) in [
        (
            "thin",
            json!({"curves": ["c1"], "side": "inside", "thickness": "1", "whole_curves": true}),
        ),
        ("targets", json!(["Body1"])),
        ("target_features", json!([1])),
    ] {
        let mut pull = saved_pull("new_body", blind());
        pull[key] = value;
        let error = refusal(&[saved_circles(&[10.0]), pull]);
        assert!(error.contains(key), "{key}: {error}");
        assert!(error.contains("not supported yet"), "{error}");
    }
}

#[test]
fn all_fills_an_inner_loop_and_drawn_material_keeps_it() {
    let rows = |profiles: &str| {
        let mut pull = saved_pull("new_body", blind());
        pull["profiles"] = json!({"type": profiles});
        vec![saved_circles(&[10.0, 5.0]), pull]
    };
    // Both circles of the design's sketch, and for "all" a copy holding the outer one.
    assert_eq!(count(&generated(&rows("all")), "AddCircle "), 3);
    assert_eq!(count(&generated(&rows("drawn_material")), "AddCircle "), 2);
}

#[test]
fn through_all_takes_its_side_from_the_saved_distance() {
    let script = |direction: &str, distance: &str, by_direction: bool| {
        let extent = json!({"convention": "total_distance", "direction": direction,
            "distance": distance, "through_all": true, "through_all_to_corner": true,
            "through_all_by_direction": by_direction});
        generated(&[
            saved_block(),
            saved_circles(&[5.0]),
            saved_pull("cut", extent),
        ])
    };
    let against = script("negative", "1", false);
    assert_ne!(against, script("positive", "1", false));
    assert_eq!(
        script("negative", "-1", false),
        script("positive", "1", false)
    );
    assert_eq!(script("positive", "-1", false), against);
    assert_eq!(script("negative", "-1", true), against);
}

fn saved_edge_blend(kind: &str, fields: Value) -> Value {
    let mut row = step(2, "Round", kind, fields);
    row["edges"] = json!([[20.0, 15.0, 5.0], [-20.0, 15.0, 5.0]]);
    row["edge_names"] = json!(["F1:+x|F1:+y", "F1:+y|F1:-x"]);
    row["edge_refs"] = json!([{"dir": [0.0, 0.0, 1.0], "max": [20.0, 15.0, 10.0],
        "min": [-20.0, -15.0, 0.0]}]);
    row["param_names"] = json!(["d4"]);
    row["suppressed"] = json!(false);
    row
}

#[test]
fn saved_blends_are_accepted_and_tangent_chain_is_honored() {
    let fillet = saved_edge_blend(
        "fillet",
        json!({"radius": "3", "overflow": "keep_edges", "turn": "auto"}),
    );
    let script = generated(&[saved_block(), fillet]);
    assert!(script.contains("MakeFillet Title, 0.003, 195"));
    assert!(script.contains("Empty, Empty, Empty, Empty, Empty, Empty, Empty)"));

    let chamfer = |propagate: bool| {
        let row = saved_edge_blend(
            "chamfer",
            json!({"distance": "3", "measure": "exact", "tangent_chain": propagate}),
        );
        generated(&[saved_block(), row])
    };
    assert!(chamfer(true).contains("MakeChamfer Title, 0.003, 4"));
    assert!(chamfer(false).contains("MakeChamfer Title, 0.003, 0"));

    let swept = saved_edge_blend("fillet", json!({"radius": "3", "turn": "swept"}));
    assert!(refusal(&[saved_block(), swept]).contains("turn"));
    let per_edge = saved_edge_blend("fillet", json!({"radius": "2", "edge_radii": ["2", "4"]}));
    assert!(refusal(&[saved_block(), per_edge]).contains("edge_radii"));
}

fn saved_shell(tangent_chain: bool) -> Value {
    json!({"direction": "outside", "face_names": ["F1:+z"], "faces": [[0.0, 0.0, 10.0]],
        "id": 2, "name": "Hollow", "param_names": ["d4"], "suppressed": false,
        "thickness": "2", "type": "shell", "tangent_chain": tangent_chain})
}

#[test]
fn a_shell_that_opens_tangent_faces_is_refused() {
    assert!(generated(&[saved_block(), saved_shell(false)]).contains("MakeShell Title, 0.002"));
    assert!(refusal(&[saved_block(), saved_shell(true)]).contains("tangent_chain"));
}

fn saved_hole(kind: Value, depth: Option<&str>) -> Value {
    let mut row = json!({"diameter": "4", "direction": [-0.0, 0.0, -1.0],
        "face_names": ["F1:+z"], "hole": kind, "id": 2, "name": "Bore", "name_kept_by": [],
        "param_names": ["d4"], "position": [0.0, 0.0, 10.0], "suppressed": false,
        "type": "hole"});
    if let Some(depth) = depth {
        row["depth"] = json!(depth);
    }
    row
}

#[test]
fn a_hole_stops_where_its_start_is_off_every_face() {
    let script = generated(&[saved_block(), saved_hole(json!({"type": "simple"}), None)]);
    let check = script.find("RequireFace 0, 0, 0.01\n").unwrap();
    assert!(script.contains("Fail \"a hole does not start on a face of the part\""));
    assert!(check < script.rfind("CutEnds(").unwrap());
}

#[test]
fn countersink_and_drill_point_angles_are_angles() {
    let countersink = json!({"cs_angle": "90 deg", "cs_diameter": "10", "type": "countersink"});
    let drilled = json!({"tip_angle": "118 deg", "type": "drilled"});
    for row in [
        saved_hole(countersink, None),
        saved_hole(drilled, Some("6")),
    ] {
        assert!(generated(&[saved_block(), row]).contains("Revolve(Made("));
    }
}

#[test]
fn a_pattern_reads_its_axis_back() {
    let pin = json!({"axis": [0.0, 0.0, 1.0], "base": [10.0, 0.0, 10.0], "height": "6", "id": 2,
        "name": "Pin", "operation": "join", "param_names": ["d4", "d5"], "radius": "2",
        "suppressed": false, "type": "cylinder"});
    let ring = json!({"blend_copies_together": true, "features": [2], "id": 3, "name": "Ring",
        "param_names": ["d6", "d7"], "pattern": {"angle": "360 deg", "axis": [0.0, 0.0, 1.0],
        "count": "5", "origin": [0.0, 0.0, 0.0], "type": "circular"}, "suppressed": false,
        "type": "pattern"});
    let mirror = json!({"combine": true, "features": [2], "id": 4, "name": "Twin",
        "plane": {"name": "YZ", "type": "origin"}, "suppressed": false, "type": "mirror"});
    let script = generated(&[saved_block(), pin, ring, mirror]);
    assert!(script.contains("GetRefAxisParams()"));
    assert!(script.contains("Flip Xor AxisBackwards(1)"));
    assert!(script.contains("MakeMirror Title"));
}

#[test]
fn saved_combines_drafts_and_world_axes_are_accepted() {
    let tool = json!({"body_names": ["Tool"], "centred": true, "corner": [30.0, 0.0, 5.0],
        "height": "10", "id": 2, "length": "40", "name": "Other", "operation": "new_body",
        "param_names": ["d4"], "requested_body_names": ["Tool"], "suppressed": false,
        "type": "box", "width": "30"});
    let merge = json!({"id": 3, "keep_tools": false, "name": "Merge", "name_kept_by": [],
        "operation": "join", "suppressed": false, "target": "Body1", "tools": ["Tool"],
        "type": "combine"});
    assert!(generated(&[saved_block(), tool, merge]).contains("MakeCombine 15903"));

    let lean = json!({"angle": "5", "face_names": ["F1:+x"], "faces": [[20.0, 0.0, 5.0]],
        "id": 2, "name": "Lean", "neutral": {"name": "XY", "type": "origin"},
        "param_names": ["d4"], "pull": [0.0, 0.0, 1.0], "suppressed": false, "type": "draft"});
    assert!(generated(&[saved_block(), lean]).contains("MakeDraft Title, 5,"));

    let section = sketch(
        1,
        "Section",
        origin("XZ"),
        json!([{"pos": [5.0, 0.0]}, {"pos": [9.0, 0.0]}, {"pos": [9.0, 4.0]}, {"pos": [5.0, 4.0]}]),
        json!([
            {"type": "line", "id": "l1", "a": 0, "b": 1},
            {"type": "line", "id": "l2", "a": 1, "b": 2},
            {"type": "line", "id": "l3", "a": 2, "b": 3},
            {"type": "line", "id": "l4", "a": 3, "b": 0}
        ]),
    );
    let turn = json!({"angle": "360", "axis": {"axis": "Z", "type": "world"},
        "body_names": ["Body1"], "convention": "sketch_normal", "id": 2,
        "join_profile_arcs": true, "join_profile_curves": true, "name": "Turn",
        "operation": "new_body", "param_names": ["d1"], "profiles": {"type": "all"},
        "sketch": 1, "suppressed": false, "type": "revolve"});
    assert!(generated(&[section, turn]).contains("Revolve(Made(0), Axes(0), Title, 0, 360"));
}

#[test]
fn a_refused_or_moving_relation_is_taken_back_and_counted() {
    let script = related().0;
    for head in ["Private Sub Relate(", "Private Sub SizeSketch("] {
        let start = script.find(head).unwrap();
        let body = &script[start..];
        let body = &body[..body.find("\nEnd Sub").unwrap()];
        for part in ["Moved()", "Part.EditUndo2 1", "Dropped = Dropped + 1"] {
            assert!(body.contains(part), "{head}: {part}");
        }
        assert!(!body.contains("Fail "), "{head}");
    }
    // A macro without sketch constraints has none of this.
    assert_eq!(count(&generated(&[saved_block()]), "StartRelations"), 0);
}

/// The history macro of `rows`, checked against `finished`.
fn rebuilt(name: &str, rows: Vec<Value>, finished: &Finished) -> String {
    let mut out = Vec::new();
    SolidWorksWriter::new()
        .write_history(
            name,
            &mapped(rows),
            &[],
            Some(finished),
            &mut out,
            &mut Report::default(),
        )
        .unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn a_macro_without_a_finished_shape_writes_the_rebuild_result_too() {
    let rows = [block(20.0, 10.0, "4 mm")];
    let (script, _) = generate::macro_text("Part", &rows, &BTreeMap::new()).unwrap();
    let file = "Open swApp.GetCurrentMacroPathName() & \"-result.json\" For Output";
    assert_eq!(count(&script, file), 1);
    assert_eq!(count(&script, "DesignName = \"Part\""), 1);
    assert_eq!(count(&script, "StepRow 0, \"1\""), 1);
    assert_eq!(count(&script, "Const SCRIPT_ID As String"), 1);
    // It writes the file at both ends, and never without a part to measure.
    assert_eq!(count(&script, "WriteResult False"), 2);
    assert!(script.contains(
        "    If Not Part Is Nothing Then\n        FinishPart\n        WriteResult False\n    End If\n"
    ));
    // A template that is missing stops with a message, not with a run-time error.
    assert!(script.contains("Sub main()\n    On Error GoTo Stopped\n    StartPart\n"));
    // Nothing to import or to compare with.
    for absent in [
        "ImportFinished",
        "EXPECTED_",
        "StepCheck",
        "Conclude",
        "StepFile",
    ] {
        assert!(!script.contains(absent), "{absent}");
    }
}

#[test]
fn a_history_macro_writes_the_rebuild_result() {
    let script = rebuilt("Part", vec![block(20.0, 10.0, "4 mm")], &finished());
    assert!(script.contains("dutchman.rebuild-result/1"));
    assert!(script.contains("& \"-result.json\" For Output"));
    assert_eq!(count(&script, "StepRow 0, \"1\""), 1);
    for field in [
        "script_id",
        "finished_shape",
        "center_mm",
        "bodies",
        "faces",
    ] {
        assert!(script.contains(field), "{field}");
    }
    let (with_id, without): (Vec<&str>, Vec<&str>) = script
        .split_inclusive('\n')
        .partition(|line| line.contains("DUTCHMAN_SCRIPT_ID"));
    let id: String = Sha256::digest(without.concat().as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(with_id.len(), 1);
    assert!(with_id[0].contains(&id));
}

#[test]
fn the_partial_bodies_go_only_after_the_step_file_has_loaded() {
    let script = rebuilt("Part", vec![block(20.0, 10.0, "4 mm")], &finished());
    let loaded = script.find("Part.CreateFeatureFromBody3(Body").unwrap();
    let dropped = script.find("DropBodies Partly\n").unwrap();
    assert!(loaded < dropped);
    assert!(script.contains("Conclude True, Imported"));
}

#[test]
fn each_measured_step_is_checked() {
    let mut measured = finished();
    measured.steps = vec![StepMeasure {
        id: 1,
        name: "Block".to_owned(),
        bodies: 1,
        volume_mm3: 800.0,
        bbox_mm: [[0.0, 0.0, 0.0], [20.0, 10.0, 4.0]],
    }];
    let script = rebuilt("Part", vec![block(20.0, 10.0, "4 mm")], &measured);
    let check = script
        .find("    StepCheck 1, 800, 0, 0, 0, 20, 10, 4\n")
        .unwrap();
    assert!(script.find("    Feature2\n").unwrap() < check);
    assert!(check < script.find("    Rebuilt = 1\n").unwrap());
    assert!(script.contains("Const VOLUME_TOLERANCE As Double = 0.000001\n"));
    assert!(script.contains("Const BOX_TOLERANCE_MM As Double = 0.001\n"));
    // Without measures of its own, a step is not checked.
    let script = rebuilt("Part", vec![block(20.0, 10.0, "4 mm")], &finished());
    assert_eq!(count(&script, "StepCheck "), 0);
}

#[test]
fn a_long_history_is_split_into_procedures() {
    let rows: Vec<Value> = std::iter::once(block(20.0, 10.0, "4 mm"))
        .chain((2..=300).map(|id| circle(id, &format!("S{id}"), origin("XY"), [1.0, 1.0], 1.0)))
        .collect();
    let script = rebuilt("Long", rows, &finished());
    assert!(script.contains("\n    RunSteps1\n    RunSteps2\n"));
    assert!(script.contains("\nPrivate Sub StepRowsPart2()\n"));
    let mut lines = 0;
    for line in script.lines() {
        lines = if matches!(line, "End Sub" | "End Function") {
            0
        } else {
            lines + 1
        };
        assert!(lines < 600, "a procedure is too long");
    }
}

#[test]
fn hostile_names_stay_plain_text() {
    let hostile = "a\"\r\nEnd Sub\r\nShell \"cmd\" ' \u{202e}";
    let mut base = block(20.0, 10.0, "4 mm");
    base["name"] = json!(hostile);
    base["body_names"] = json!([hostile]);
    let rows = vec![base, step(2, &format!("{hostile}2"), "loft", json!({}))];
    let script = rebuilt(hostile, rows, &finished());
    for line in script.lines() {
        let line = line.trim_start();
        assert!(!line.starts_with("Shell "), "{line}");
        assert!(!line.starts_with("cmd"), "{line}");
    }
    assert!(script.is_ascii());
    // One file written, the result, and one read, the finished shape.
    assert_eq!(count(&script, "Open "), 1);
    assert_eq!(script.matches("LoadFile4(").count(), 1);
    for call in ["CreateObject", "Kill ", "Declare "] {
        assert!(!script.contains(call), "{call}");
    }
}
