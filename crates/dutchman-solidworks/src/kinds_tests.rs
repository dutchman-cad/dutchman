//! Text tests for the later step kinds, on rows in the form synthetic designs save them.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeMap;

use dutchman_core::Report;
use serde_json::{json, Value};

use super::more_tests::{block, circle, finished, generated, mapped, origin, sketch, step};
use super::{generate, SolidWorksWriter};

fn refusal(rows: &[Value]) -> String {
    generate::macro_text(rows, &BTreeMap::new()).unwrap_err()
}

fn pull(id: u64, sketch: u64, operation: &str, distance: &str) -> Value {
    step(
        id,
        "Pull",
        "extrude",
        json!({"sketch": sketch, "operation": operation, "profiles": {"type": "all"},
            "extent": {"direction": "positive", "distance": distance}}),
    )
}

#[test]
fn a_construction_plane_is_made_and_sketched_on() {
    let plane = step(
        1,
        "Raised",
        "construction_plane",
        json!({"plane": {"type": "offset", "base": origin("XY"), "distance": "8"}}),
    );
    let on_it = circle(
        2,
        "Outline",
        json!({"type": "construction", "feature": 1}),
        [1.0, 1.0],
        2.0,
    );
    let script = generated(&[plane, on_it, pull(3, 2, "new_body", "4")]);
    assert!(script.contains("Set Made(0) = MakePlane(Title, 0, 0, 0.008,"));
    assert!(script.contains("    OpenSketchOnPlane Made(0), 0, 0, 0.008,"));
    assert!(!script.contains("    OpenSketchAt "));
    let unknown = circle(
        2,
        "Outline",
        json!({"type": "construction", "feature": 9}),
        [1.0, 1.0],
        2.0,
    );
    assert!(refusal(&[unknown]).contains("construction planes"));
}

#[test]
fn an_extrusion_from_a_face_starts_on_that_face() {
    let mut raise = pull(3, 2, "join", "6");
    raise["extent"]["from"] = json!([0.0, 0.0, 10.0]);
    let rows = [
        block(20.0, 10.0, "10"),
        circle(2, "Boss", origin("XY"), [8.0, 4.0], 5.0),
        raise,
    ];
    let script = generated(&rows);
    assert!(script.contains("    RequireStart 0, 0, 0.01, 0, 0, 1\n"));
    assert!(script.contains("Private Sub RequireStart("));
}

#[test]
fn ellipses_and_splines_are_drawn() {
    let ellipse = sketch(
        1,
        "Oval",
        origin("XY"),
        json!([{"pos": [0.0, 0.0]}, {"pos": [12.0, 0.0]}]),
        json!([{"type": "ellipse", "id": "e1", "c": 0, "m": 1, "r": 7.0}]),
    );
    let script = generated(&[ellipse, pull(2, 1, "new_body", "5")]);
    assert!(script.contains("    AddEllipse 0, 0, 0.012, 0, 0, 0.007, False\n"));
    let spline = sketch(
        1,
        "Wave",
        origin("XY"),
        json!([{"pos": [10.0, 0.0]}, {"pos": [0.0, 8.0]}, {"pos": [-10.0, 0.0]},
            {"pos": [0.0, -8.0]}]),
        json!([{"type": "spline", "id": "s1", "degree": 3, "periodic": true,
            "pts": [0, 1, 2, 3, 0]}]),
    );
    let script = generated(&[spline.clone(), pull(2, 1, "new_body", "5")]);
    // Closed through four points: four spans, each its own equation curve.
    assert_eq!(script.matches("    StartPoles 3\n").count(), 4);
    assert_eq!(script.matches("    AddBezier False, ").count(), 4);
    assert!(script.contains("    Pole 0, 0.01, 0, 1\n"));
    assert!(script.contains("CreateEquationSpline2("));
    let mut handled = spline;
    handled["sketch"]["curves"][0]["handles"] = json!([1, 2, 3, 0]);
    let script = generated(&[handled, pull(2, 1, "new_body", "5")]);
    assert_eq!(script.matches("    AddBezier False, ").count(), 4);
}

fn curve_sketch(points: Value, curve: Value) -> String {
    let drawn = sketch(1, "Curve", origin("XY"), points, json!([curve]));
    generated(&[drawn])
}

#[test]
fn a_spline_through_points_is_the_natural_cubic() {
    // Equal chords: the controls are thirds of the way, worked out by hand.
    let script = curve_sketch(
        json!([{"pos": [0.0, 0.0]}, {"pos": [10.0, 10.0]}, {"pos": [20.0, 0.0]}]),
        json!({"type": "spline", "id": "s1", "degree": 3, "pts": [0, 1, 2]}),
    );
    assert!(script.contains("    Pole 1, 0.003333333333, 0.005, 1\n"));
    assert!(script.contains("    Pole 2, 0.006666666667, 0.01, 1\n"));
    assert!(script.contains("    Pole 3, 0.01, 0.01, 1\n"));
}

#[test]
fn control_splines_are_cut_into_their_spans() {
    let points = json!([{"pos": [0.0, 0.0]}, {"pos": [0.0, 6.0]}, {"pos": [8.0, 6.0]},
        {"pos": [8.0, 0.0]}]);
    let curve = |degree: u64, periodic: bool| {
        json!({"type": "spline", "id": "s1", "control": true, "degree": degree,
            "periodic": periodic, "pts": [0, 1, 2, 3]})
    };
    // Degree two over four points: two spans that meet halfway between the middle points.
    let script = curve_sketch(points.clone(), curve(2, false));
    assert_eq!(script.matches("    StartPoles 2\n").count(), 2);
    assert!(script.contains("    Pole 2, 0.004, 0.006, 1\n"));
    assert!(script.contains("    Pole 0, 0.004, 0.006, 1\n"));
    let closed = curve_sketch(points.clone(), curve(3, true));
    assert_eq!(closed.matches("    StartPoles 3\n").count(), 4);
    let own = curve_sketch(
        points,
        json!({"type": "spline", "id": "s1", "control": true, "degree": 3, "pts": [0, 1, 2, 3],
            "nurbs": {"knots": [0, 0, 0, 0, 5, 5, 5, 5], "weights": [1, 2, 2, 1]}}),
    );
    assert!(own.contains("    Pole 1, 0, 0.006, 2\n"));
}

#[test]
fn a_conic_is_the_rational_curve_itself() {
    // A quarter circle of radius 10: its length is five pi.
    let script = curve_sketch(
        json!([{"pos": [10.0, 0.0]}, {"pos": [10.0, 10.0]}, {"pos": [0.0, 10.0]}]),
        json!({"type": "conic", "id": "k1", "a": 0, "apex": 1, "b": 2,
            "rho": std::f64::consts::SQRT_2 - 1.0}),
    );
    assert!(script.contains("    Pole 1, 0.01, 0.01, 0.707106781187\n"));
    assert!(script.contains("    AddBezier False, 0.015707963268\n"));
}

/// A chamfer or fillet of one vertical edge of a 40 x 30 x 10 mm box.
fn blend(kind: &str, fields: Value) -> Vec<Value> {
    let mut row = step(2, "Edge", kind, fields);
    row["edges"] = json!([[20.0, 15.0, 5.0]]);
    vec![block(40.0, 30.0, "10"), row]
}

#[test]
fn chamfers_of_two_sizes_choose_their_face() {
    let two = generated(&blend(
        "chamfer",
        json!({"distance": "2", "distance2": "5"}),
    ));
    assert!(two
        .contains("    MakeUnevenChamfer Title, 0.02, 0.015, 0.005, 2, 0.002, 0.005, False, 4\n"));
    // Without the finished shape, faces that face up alike stop the macro.
    assert!(two.contains("cannot be told without the finished shape"));
    let angle = generated(&blend(
        "chamfer",
        json!({"distance": "3", "angle": "30", "flip": true, "tangent_chain": false}),
    ));
    assert!(angle.contains(
        "    MakeUnevenChamfer Title, 0.02, 0.015, 0.005, 1, 0.003, 0.523598775598, True, 0\n"
    ));
}

#[test]
fn a_variable_fillet_is_refused_by_name() {
    let style = json!({"type": "variable", "radius2": "9", "start": [20.0, 15.0, 0.0]});
    let reason = refusal(&blend("fillet", json!({"radius": "1", "style": style})));
    assert!(
        reason.contains("variable fillets are not supported yet"),
        "{reason}"
    );
}

#[test]
fn sweeps_take_the_profile_and_the_path() {
    let path = sketch(
        2,
        "Path",
        origin("XZ"),
        json!([{"pos": [0.0, 0.0]}, {"pos": [0.0, -25.0]}]),
        json!([{"type": "line", "id": "l1", "a": 0, "b": 1}]),
    );
    let run = step(
        3,
        "Run",
        "sweep",
        json!({"sketch": 1, "path_sketch": 2, "path": ["l1"], "operation": "new_body",
            "profiles": {"type": "all"}, "whole_curves": true}),
    );
    let section = circle(1, "Section", origin("XY"), [0.0, 0.0], 4.0);
    let script = generated(&[section.clone(), path.clone(), run.clone()]);
    assert!(script.contains("    Set Made(2) = SweepBoss(Made(0), Made(1), Title, False)\n"));
    let mut cut = run;
    cut["operation"] = json!("cut");
    assert!(refusal(&[section, path, cut]).contains("sweeps that cut"));
}

#[test]
fn a_loft_picks_its_sections_in_order() {
    let low = circle(1, "Low", origin("XY"), [0.0, 0.0], 10.0);
    let high = circle(
        2,
        "High",
        json!({"type": "offset", "base": origin("XY"), "distance": "12"}),
        [0.0, 0.0],
        5.0,
    );
    let blend = step(
        3,
        "Blend",
        "loft",
        json!({"operation": "new_body", "sections": [
            {"sketch": 1, "profiles": {"type": "all"}},
            {"sketch": 2, "profiles": {"type": "all"}}]}),
    );
    let script = generated(&[low, high, blend]);
    let first = script.find("    PickSection Made(0)\n").unwrap();
    assert!(first < script.find("    PickSection Made(1)\n").unwrap());
    assert!(script.contains("    Set Made(2) = LoftBoss(Title, False)\n"));
}

/// A 40 x 30 x 10 mm box and a step that refers to it by name.
fn moved(fields: Value) -> String {
    generated(&[block(40.0, 30.0, "10"), step(2, "Shift", "move", fields)])
}

#[test]
fn moves_turn_first_and_then_shift() {
    let shifted = moved(json!({"bodies": ["Body1"], "translate": ["15", "5", "2"]}));
    assert!(shifted
        .contains("    MoveBody Source, Named, 0.015, 0.005, 0.002, 0, 0, 0, 0, 0, 0, False\n"));
    let both = moved(json!({"bodies": ["Body1"], "translate": ["15", "0", "0"],
        "rotate_axis": [0.0, 0.0, 1.0], "angle": "90", "copy": true}));
    let turn = "    MoveBody Source, Named, 0, 0, 0, 0, 0, 0, 0, 0, 1.570796326795, True\n";
    let turned = both.find(turn).unwrap();
    assert!(turned < both.find("    MoveBody Named, Named, 0.015,").unwrap());
    let tilted = json!({"bodies": ["Body1"], "translate": ["0", "0", "0"],
        "rotate_axis": [0.6, 0.8, 0.0], "angle": "30"});
    assert!(
        refusal(&[block(40.0, 30.0, "10"), step(2, "Shift", "move", tilted)])
            .contains("off X, Y, and Z")
    );
}

#[test]
fn bodies_are_mirrored_and_patterned_whole() {
    let mirror = step(
        2,
        "Twin",
        "mirror",
        json!({"bodies": ["Body1"], "features": [], "plane": origin("YZ")}),
    );
    let script = generated(&[block(10.0, 8.0, "6"), mirror]);
    assert!(script.contains("    SelectBody Title, 256, True\n"));
    assert!(script.contains("    MakeBodyMirror Title, False\n"));
    let row = step(
        2,
        "Row",
        "pattern",
        json!({"bodies": ["Body1"], "features": [], "pattern": {"type": "rectangular",
            "dir1": [1.0, 0.0, 0.0], "count1": "3", "spacing1": "20"}}),
    );
    let script = generated(&[block(10.0, 10.0, "10"), row]);
    assert!(script.contains("    SelectBody Title, 256, True\n"));
    assert!(script.contains("    MakeLinearPattern Title, 3, 0.02, False, 1, 0, False\n"));
}

#[test]
fn skipped_copies_and_straight_paths_become_linear_patterns() {
    let pin = circle(2, "Pin", origin("XY"), [-14.0, 5.0], 2.0);
    let raise = pull(3, 2, "join", "16");
    let skipped = step(
        4,
        "Row",
        "pattern",
        json!({"features": [3], "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0],
            "count1": "4", "spacing1": "8", "skip": [[[0, 1, 0]]]}}),
    );
    let rows = [block(40.0, 30.0, "10"), pin.clone(), raise.clone(), skipped];
    let script = generated(&rows);
    assert!(script.contains("    MakeLinearPattern Title, 2, 0.016, False, 1, 0, False\n"));
    assert!(script.contains("    MakeLinearPattern Title, 2, 0.024, False, 1, 0, False\n"));
    let rail = sketch(
        4,
        "Rail",
        origin("XY"),
        json!([{"pos": [-12.0, 6.0]}, {"pos": [12.0, 6.0]}]),
        json!([{"type": "line", "id": "l1", "a": 0, "b": 1}]),
    );
    let along = step(
        5,
        "Row",
        "pattern",
        json!({"features": [3], "pattern": {"type": "path", "path_sketch": 4, "path": ["l1"],
            "count": "3", "spacing": "24", "extent": true}}),
    );
    let script = generated(&[block(40.0, 30.0, "10"), pin, raise, rail, along]);
    assert!(script.contains("    MakeLinearPattern Title, 3, 0.012, False, 1, 0, False\n"));
}

#[test]
fn faces_are_split_and_offset() {
    let plane = json!({"type": "custom", "plane": {"origin": [7.0, 0.0, 0.0],
        "x_dir": [0.0, 1.0, 0.0], "y_dir": [0.0, 0.0, 1.0]}});
    let mark = step(
        2,
        "Mark",
        "split_face",
        json!({"faces": [[0.0, 0.0, 10.0]], "plane": plane}),
    );
    let script = generated(&[block(40.0, 30.0, "10"), mark]);
    assert!(script.contains("    SplitFaceAt Title, 0, 0, 0.01, 0.007, 0, 0, 1, 0, 0\n"));
    let raise = |distance: &str| {
        let row = step(
            2,
            "Raise",
            "offset_face",
            json!({"faces": [[0.0, 0.0, 10.0]], "distance": distance}),
        );
        generated(&[block(40.0, 30.0, "10"), row])
    };
    assert!(raise("3").contains("Extrude(FaceOutline(0, 0, 0.01), Title, 0.003, False, True)"));
    assert!(raise("-3").contains("Cut(FaceOutline(0, 0, 0.01), Title, 0.003, True)"));
}

#[test]
fn an_intersecting_step_keeps_the_common_volume() {
    let rows = [
        block(40.0, 30.0, "10"),
        circle(2, "Disc", origin("XY"), [0.0, 0.0], 12.0),
        pull(3, 2, "intersect", "10"),
    ];
    let script = generated(&rows);
    assert!(script.contains("    KeepCommon\n"));
    assert!(refusal(&rows[1..]).contains("before a solid"));
}

#[test]
fn a_thin_circle_is_a_ring_and_a_split_makes_two_pieces() {
    let mut pipe = pull(2, 1, "new_body", "8");
    pipe["thin"] =
        json!({"curves": ["c1"], "side": "inside", "thickness": "1", "whole_curves": true});
    let ring = sketch(
        1,
        "Ring",
        origin("XY"),
        json!([{"pos": [0.0, 0.0]}]),
        json!([{"type": "circle", "id": "c1", "c": 0, "r": 10.0}]),
    );
    let script = generated(&[ring, pipe]);
    assert!(script.contains("0.009"), "{script}");
    let halve = step(
        2,
        "Halve",
        "split",
        json!({"body": "Body1", "plane": origin("YZ")}),
    );
    let script = generated(&[block(40.0, 30.0, "10"), halve]);
    assert!(script.contains("    MoveBody Source, Named, 0, 0, 0, 0, 0, 0, 0, 0, 0, True\n"));
    assert_eq!(script.matches("    MakeCombine 15901, ").count(), 2);
}

#[test]
fn a_coil_is_a_sweep_along_a_helix() {
    for section in ["circular", "square"] {
        let coil = step(
            1,
            "Spring",
            "coil",
            json!({"base": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0], "diameter": "30",
                "pitch": "8", "turns": "3", "section": section, "section_size": "3",
                "operation": "new_body"}),
        );
        let script = generated(&[coil]);
        assert!(
            script.contains("SweepBoss(Made(1), Helix(Made(0), 0.008, 3), Title, False)"),
            "{script}"
        );
        assert!(script.contains("    RequireWire 0, 0.0165, 0.002\n"));
    }
}

#[test]
fn only_a_cosmetic_thread_is_passed_over() {
    let thread = |modeled: bool| {
        let row = step(
            2,
            "Cut",
            "thread",
            json!({"designation": "M10x1.5", "face": [5.0, 0.0, 10.0], "modeled": modeled}),
        );
        vec![block(40.0, 30.0, "10"), row]
    };
    assert!(generate::macro_text(&thread(false), &BTreeMap::new()).is_ok());
    assert!(refusal(&thread(true)).contains("modeled threads"));
}

#[test]
fn a_turn_saved_as_a_number_is_still_made() {
    let turned = moved(json!({"bodies": ["Body1"], "translate": ["0", "0", "0"],
        "rotate_axis": [0.0, 0.0, 1.0], "angle": 90}));
    assert!(turned
        .contains("    MoveBody Source, Named, 0, 0, 0, 0, 0, 0, 0, 0, 1.570796326795, False\n"));
}

#[test]
fn a_step_that_stops_the_history_leaves_no_helper_behind() {
    let plane = json!({"type": "offset", "base": origin("XY"), "distance": "8"});
    let unwritten = sketch(
        2,
        "Oval",
        plane,
        json!([{"pos": [0.0, 0.0]}, {"pos": [12.0, 0.0]}]),
        json!([{"type": "ellipse", "id": "e1", "c": 0, "m": 1, "r": 7.0},
            {"type": "conic", "id": "k1"}]),
    );
    let mut out = Vec::new();
    SolidWorksWriter::new()
        .write_history(
            "Part",
            &mapped(vec![block(40.0, 30.0, "10"), unwritten]),
            &[],
            Some(&finished()),
            &mut out,
            &mut Report::default(),
        )
        .unwrap();
    let script = String::from_utf8(out).unwrap();
    assert!(!script.contains("EllipseSeg"));
    assert_eq!(super::vba_tests::check(&script), Vec::<String>::new());
}

#[test]
fn a_combine_with_long_names_declares_where_it_reads() {
    // Spelled out, each of these names is several kilobytes.
    let names: Vec<String> = (0..12)
        .map(|n| format!("{}{n}", "\u{e9}".repeat(300)))
        .collect();
    let body = |id: u64, name: &str| {
        let mut row = block(40.0, 30.0, "10");
        row["id"] = json!(id);
        row["name"] = json!(format!("Block {id}"));
        row["body_names"] = json!([name]);
        row
    };
    let mut rows = vec![body(1, "Body1")];
    rows.extend((2..).zip(&names).map(|(id, name)| body(id, name)));
    rows.push(step(
        20,
        "Merge",
        "combine",
        json!({"target": "Body1", "tools": names, "operation": "join"}),
    ));
    let script = generated(&rows);
    assert!(script.contains("Private Sub Feature27Part1()\n    Dim Title As String\n"));
}

#[test]
fn many_long_splines_are_drawn_in_procedures_vba_takes() {
    let points: Vec<Value> = (0..190_u32)
        .map(|n| json!({"pos": [1000.125 + f64::from(n), 2000.375 + f64::from(n % 7)]}))
        .collect();
    let through: Vec<u64> = (0..190).collect();
    let curves: Vec<Value> = (0..6)
        .map(|n| json!({"type": "spline", "id": format!("s{n}"), "degree": 3, "pts": through}))
        .collect();
    let tilted = json!({"type": "offset", "base": origin("XY"), "distance": "8"});
    let script = generated(&[sketch(
        1,
        "Waves",
        tilted,
        Value::Array(points),
        Value::Array(curves),
    )]);
    assert!(script.contains("Private Sub Feature1Part2()"));
}

#[test]
fn a_sweep_path_from_another_sketch_is_refused() {
    let section = circle(1, "Section", origin("XY"), [0.0, 0.0], 4.0);
    let path = sketch(
        2,
        "Path",
        origin("XZ"),
        json!([{"pos": [0.0, 0.0]}, {"pos": [0.0, -25.0]}]),
        json!([{"type": "line", "id": "l1", "a": 0, "b": 1}]),
    );
    let run = step(
        3,
        "Run",
        "sweep",
        json!({"sketch": 1, "path_sketch": 2, "path": ["l1", {"sketch": 1, "curve": "c1"}],
            "operation": "new_body"}),
    );
    assert!(refusal(&[section, path, run]).contains("several sketches"));
}

#[test]
fn a_skipping_pattern_keeps_no_setting_to_itself() {
    let skipped = step(
        4,
        "Row",
        "pattern",
        json!({"features": [3], "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0],
            "count1": "4", "spacing1": "24", "extent": true, "skip": [[[0, 1, 0]]]}}),
    );
    let rows = [
        block(40.0, 30.0, "10"),
        circle(2, "Pin", origin("XY"), [-14.0, 5.0], 2.0),
        pull(3, 2, "join", "16"),
        skipped,
    ];
    assert!(refusal(&rows).contains("the setting extent"));
}

/// The pattern of a pin, laid out by `fields` along X.
fn row_of_pins(fields: Value) -> Vec<Value> {
    let mut pattern = json!({"type": "rectangular", "dir1": [1.0, 0.0, 0.0]});
    for (key, value) in fields.as_object().unwrap() {
        pattern[key] = value.clone();
    }
    vec![
        block(80.0, 30.0, "10"),
        circle(2, "Pin", origin("XY"), [-14.0, 5.0], 2.0),
        pull(3, 2, "join", "16"),
        step(
            4,
            "Row",
            "pattern",
            json!({"features": [3], "pattern": pattern}),
        ),
    ]
}

fn patterns(script: &str) -> Vec<&str> {
    script
        .lines()
        .filter(|line| line.starts_with("    MakeLinearPattern Title"))
        .collect()
}

#[test]
fn a_list_of_spacings_puts_each_copy_at_its_own_distance() {
    // Gaps of 8 and 14 taken in turn: copies at 8, 22, and 30.
    let script = generated(&row_of_pins(
        json!({"distance1": "count_list", "count1": "4",
        "spacing1": "8 mm", "spacing_list1": ["8", "14"]}),
    ));
    assert_eq!(
        patterns(&script),
        ["0.008", "0.022", "0.03"]
            .map(|far| format!("    MakeLinearPattern Title, 2, {far}, False, 1, 0, False"))
    );
    // Centered, the copies take turns ahead and behind.
    let centered = generated(&row_of_pins(json!({"alignment": "center", "count1": "3",
        "spacing1": "12"})));
    assert_eq!(
        patterns(&centered),
        [
            "    MakeLinearPattern Title, 2, 0.012, False, 1, 0, False",
            "    MakeLinearPattern Title, 2, 0.012, True, 1, 0, False"
        ]
    );
}

#[test]
fn evenly_spaced_layouts_stay_one_pattern() {
    let extent = generated(&row_of_pins(
        json!({"distance1": "count_extent", "count1": "4",
        "spacing1": "15 mm", "extent1": "45"}),
    ));
    assert_eq!(
        patterns(&extent),
        ["    MakeLinearPattern Title, 4, 0.015, False, 1, 0, False"]
    );
    let back = generated(&row_of_pins(json!({"reversed": true, "count1": "4",
        "spacing1": "15"})));
    assert_eq!(
        patterns(&back),
        ["    MakeLinearPattern Title, 4, 0.015, True, 1, 0, False"]
    );
    let end = row_of_pins(json!({"distance1": "spacing_extent", "spacing1": "10",
        "extent1": "25", "copy_at_end1": true}));
    assert!(refusal(&end).contains("copy at the end"));
}

#[test]
fn radii_for_each_edge_of_a_variable_fillet_are_refused() {
    let style = json!({"type": "variable", "radius2": "9", "start": [20.0, 15.0, 0.0]});
    let mut row = step(
        2,
        "Edge",
        "fillet",
        json!({"radius": "1", "style": style, "edge_radii": ["2", "4"]}),
    );
    row["edges"] = json!([[20.0, 15.0, 5.0], [-20.0, 15.0, 5.0]]);
    assert!(refusal(&[block(40.0, 30.0, "10"), row]).contains("variable fillets"));
}

#[test]
fn a_pattern_cannot_pick_a_cosmetic_thread() {
    let thread = step(
        2,
        "Cut",
        "thread",
        json!({"designation": "M10x1.5", "face": [5.0, 0.0, 10.0], "modeled": false}),
    );
    let row = step(
        3,
        "Row",
        "pattern",
        json!({"features": [2], "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0],
            "count1": "3", "spacing1": "8"}}),
    );
    assert!(refusal(&[block(40.0, 30.0, "10"), thread, row]).contains("make no feature"));
}

#[test]
fn a_split_keeps_the_saved_name_of_its_second_piece() {
    let halve = step(
        2,
        "Halve",
        "split",
        json!({"body": "Body1", "plane": origin("YZ"), "body_names": ["Left half"]}),
    );
    let script = generated(&[block(40.0, 30.0, "10"), halve]);
    assert!(script.contains("    Named = \"Left half\"\n"));
}

#[test]
fn a_later_step_of_the_same_name_gets_its_id() {
    let mut second = block(10.0, 10.0, "4");
    second["id"] = json!(2);
    second["name"] = json!("block");
    second["operation"] = json!("join");
    let rows = [block(20.0, 10.0, "4"), second];
    let script = generated(&rows);
    // SolidWorks compares names without case.
    assert!(script.contains("    Title = \"block (2)\"\n"));
    let mut out = Vec::new();
    let mut report = Report::default();
    SolidWorksWriter::new()
        .write_history(
            "Twins",
            &mapped(rows.to_vec()),
            &[],
            Some(&finished()),
            &mut out,
            &mut report,
        )
        .unwrap();
    let script = String::from_utf8(out).unwrap();
    // The result file lists the saved names.
    assert!(script.contains("    StepTitle = \"block\"\n    StepRow 1, \"2\"\n"));
}

#[test]
fn a_macro_without_a_finished_shape_says_that_nothing_was_compared() {
    let script = generated(&[block(20.0, 10.0, "4")]);
    assert!(script.contains("    TellResult\n"));
    assert!(script.contains("Nothing was compared"));
    assert!(script.contains("    On Error GoTo Stopped\n"));
}

fn imported(fields: Value) -> Value {
    let mut row = step(1, "Base", "import", fields);
    row["body_names"] = json!(["Base"]);
    row
}

#[test]
fn an_imported_body_is_kept_and_built_on() {
    let text = "ISO-10303-21;\nsynthetic\n";
    let mut boss = block(5.0, 5.0, "4");
    boss["id"] = json!(2);
    boss["name"] = json!("Boss");
    boss["operation"] = json!("join");
    let rows = vec![imported(json!({"step": text})), boss];
    let writer = SolidWorksWriter::new();
    let mut out = Vec::new();
    writer
        .write_history(
            "Kept",
            &mapped(rows),
            &[],
            None,
            &mut out,
            &mut Report::default(),
        )
        .unwrap();
    let script = String::from_utf8(out.clone()).unwrap();
    assert_eq!(super::vba_tests::check(&script), Vec::<String>::new());
    assert!(script.contains("    Set Made(0) = ImportBody(Path, Title)\n"));
    assert!(script.contains("    Feature2\n"));
    let files = dutchman_core::Writer::companion_files(&writer, &out).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].1, text.as_bytes());

    let stored = imported(json!({"step": "", "step_blob": "blobs/synthetic.step"}));
    assert!(refusal(&[stored]).contains("could not be read"));
    let moved = imported(json!({"step": text, "components": [{"transform":
        [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [5, 0, 0, 1]]}]}));
    assert!(refusal(&[moved]).contains("placed elsewhere"));
}

#[test]
fn a_scale_is_made_about_the_origin_and_moved_back() {
    let mut row = step(
        2,
        "Stretch",
        "scale",
        json!({"bodies": ["Body1"], "factor": "1", "factors": ["2", "1", "0.5"],
            "origin": [40.0, 0.0, 0.0]}),
    );
    let mut body = block(20.0, 10.0, "4");
    body["body_names"] = json!(["Body1"]);
    let script = generated(&[body.clone(), row.clone()]);
    assert!(script.contains("    ScaleBody Source, 2, 1, 0.5, -0.04, 0, 0\n"));
    row["bodies"] = json!(["Other"]);
    assert!(refusal(&[body, row]).contains("cannot name"));
}

#[test]
fn a_cone_is_its_half_section_turned() {
    let cone = step(
        1,
        "Cone",
        "cone",
        json!({"base": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0], "radius": "8",
            "top_radius": "4", "height": "12", "operation": "new_body"}),
    );
    let script = generated(&[cone]);
    assert!(script.contains("Revolve(Made(0), Axes(0), Title, 0, 360, False,"));
}

fn wedge(top_z_max: &str) -> Value {
    step(
        1,
        "Wedge",
        "wedge",
        json!({"corner": [0.0, 0.0, 0.0], "length": "20", "width": "10", "height": "8",
            "top_x_min": "5", "top_x_max": "15", "top_z_min": "0", "top_z_max": top_z_max,
            "operation": "new_body"}),
    )
}

#[test]
fn a_wedge_is_one_prism_or_what_two_have_in_common() {
    let one = generated(&[wedge("8")]);
    assert!(one.contains("Extrude(Made(0), Title, 0.008,"));
    assert!(!one.contains("MakeCombine"));
    let both = generated(&[wedge("6")]);
    assert!(both.contains("    MakeCombine 15901, BodyNamed(Target)\n"));
}

fn path() -> Value {
    sketch(
        1,
        "Run",
        origin("XZ"),
        json!([{"pos": [30.0, 0.0]}, {"pos": [30.0, -20.0]}, {"pos": [40.0, -20.0]},
            {"pos": [40.0, -30.0]}]),
        json!([{"type": "line", "id": "l1", "a": 0, "b": 1},
            {"type": "arc", "id": "a1", "c": 2, "a": 1, "b": 3}]),
    )
}

#[test]
fn a_pipe_is_a_ring_swept_along_its_path() {
    let pipe = step(
        2,
        "Tube",
        "pipe",
        json!({"path_sketch": 1, "path": ["l1", "a1"], "diameter": "6", "wall": "1",
            "operation": "new_body"}),
    );
    let script = generated(&[path(), pipe.clone()]);
    assert!(script.contains("SweepBoss(Made("));
    assert!(script.contains("AddCircle"));
    // Two lines at a right angle make a corner.
    let bent = sketch(
        1,
        "Run",
        origin("XZ"),
        json!([{"pos": [30.0, 0.0]}, {"pos": [30.0, -20.0]}, {"pos": [40.0, -20.0]}]),
        json!([{"type": "line", "id": "l1", "a": 0, "b": 1},
            {"type": "line", "id": "a1", "a": 1, "b": 2}]),
    );
    let corner = refusal(&[bent, pipe.clone()]);
    assert!(corner.contains("a path with a corner"), "{corner}");
    let mut wide = pipe;
    wide["diameter"] = json!("30");
    wide["wall"] = Value::Null;
    assert!(refusal(&[path(), wide]).contains("wider than a bend"));
}

#[test]
fn midplanes_and_planes_at_an_angle_are_made_from_their_frames() {
    let plane = |id: u64, name: &str, plane: Value| {
        step(id, name, "construction_plane", json!({"plane": plane}))
    };
    let upper = plane(
        1,
        "Upper",
        json!({"type": "offset", "base": origin("XY"), "distance": "20"}),
    );
    let middle = plane(
        2,
        "Middle",
        json!({"type": "midplane", "a": origin("XY"),
            "b": {"type": "construction", "feature": 1}}),
    );
    let tilted = plane(
        3,
        "Tilted",
        json!({"type": "at_angle", "base": origin("XY"), "angle": "30",
            "axis_origin": [0.0, 0.0, 0.0], "axis_dir": [1.0, 0.0, 0.0]}),
    );
    let script = generated(&[block(10.0, 10.0, "10"), upper.clone(), middle, tilted]);
    assert!(script.contains("MakePlane(Title, 0, 0, 0.01, 0.01, 0, 0.01, 0, 0.01, 0.01)"));
    assert!(script.contains("MakePlane(Title, 0, 0, 0, 0.01, 0, 0, 0, 0.008660254038, 0.005)"));
    let crossing = plane(
        4,
        "Between",
        json!({"type": "midplane", "a": origin("XY"), "b": origin("XZ")}),
    );
    let message = refusal(&[block(10.0, 10.0, "10"), upper, crossing]);
    assert!(message.contains("planes that meet"), "{message}");
}

#[test]
fn a_hole_keeps_its_distances_from_edges_and_says_its_thread_is_left_out() {
    let hole = |extra: Value| {
        let mut fields = json!({"diameter": "5", "direction": [0.0, 0.0, -1.0],
            "position": [-12.0, -8.0, 10.0], "hole": {"type": "simple"}, "thread": "M6x1",
            "references": [{"distance": "8", "edge": [-20.0, 0.0, 10.0]},
                {"distance": "7", "edge": [0.0, -15.0, 10.0]}]});
        for (key, value) in extra.as_object().unwrap() {
            fields[key] = value.clone();
        }
        step(2, "Placed", "hole", fields)
    };
    let rows = [block(40.0, 30.0, "10"), hole(json!({}))];
    let (script, notes) = generate::macro_text(&rows, &BTreeMap::new()).unwrap();
    assert!(notes
        .iter()
        .any(|(_, note)| note.contains("the thread M6x1")));
    assert!(script.contains("    RequireDistance -0.02, 0, 0.01, -0.012, -0.008, 0.01, 0.008\n"));
    assert!(script.contains("    RequireDistance 0, -0.015, 0.01, -0.012, -0.008, 0.01, 0.007\n"));
    let modeled = [block(40.0, 30.0, "10"), hole(json!({"modeled": true}))];
    assert!(refusal(&modeled).contains("modeled"));
}

#[test]
fn an_extrusion_to_the_next_face_takes_that_end_condition() {
    let post = |extent: Value| {
        step(
            3,
            "Post up",
            "extrude",
            json!({"sketch": 2, "operation": "join", "profiles": {"type": "all"},
                "extent": extent}),
        )
    };
    let rows = |extent: Value| {
        [
            block(40.0, 30.0, "10"),
            circle(2, "Pin", origin("XY"), [-14.0, 5.0], 2.0),
            post(extent),
        ]
    };
    let script = generated(&rows(json!({"direction": "positive", "distance": "0",
        "to_next": true})));
    assert!(script.contains("ExtrudeEnds(Made(2), Title, 11, 0, -1, 0, False, True)"));
    let both = rows(
        json!({"direction": "symmetric", "distance": "0", "to_next": true,
        "convention": "total_distance"}),
    );
    assert!(refusal(&both).contains("next face"));
}

/// A profile on XY and a straight path 40 mm up from its origin.
fn upright(profile: Value) -> [Value; 2] {
    let path = sketch(
        2,
        "Up",
        origin("XZ"),
        json!([{"pos": [0.0, 0.0]}, {"pos": [0.0, -40.0]}]),
        json!([{"type": "line", "id": "l1", "a": 0, "b": 1}]),
    );
    [profile, path]
}

fn swept(profile: Value, extra: Value) -> Vec<Value> {
    let mut fields = json!({"sketch": 1, "path_sketch": 2, "path": ["l1"],
        "operation": "new_body"});
    for (key, value) in extra.as_object().unwrap() {
        fields[key] = value.clone();
    }
    let [profile, path] = upright(profile);
    vec![profile, path, step(3, "Run", "sweep", fields)]
}

#[test]
fn a_scaled_sweep_of_a_circle_is_the_loft_to_the_scaled_circle() {
    let disc = circle(1, "Disc", origin("XY"), [0.0, 0.0], 6.0);
    let script = generated(&swept(disc.clone(), json!({"scale": "0.5"})));
    assert!(script.contains("LoftBoss(Title, False)"), "{script}");
    assert!(script.contains("0.003"));
    assert!(!script.contains("SweepBoss(Made"));
    let aside = circle(1, "Disc", origin("XY"), [2.0, 0.0], 6.0);
    assert!(refusal(&swept(aside, json!({"scale": "0.5"}))).contains("this scale"));
}

#[test]
fn a_twisted_sweep_looks_for_a_corner_where_the_right_hand_puts_it() {
    let square = sketch(
        1,
        "Square",
        origin("XY"),
        json!([{"pos": [-5.0, -5.0]}, {"pos": [5.0, -5.0]}, {"pos": [5.0, 5.0]},
            {"pos": [-5.0, 5.0]}]),
        json!([{"type": "line", "id": "a", "a": 0, "b": 1}, {"type": "line", "id": "b", "a": 1, "b": 2},
            {"type": "line", "id": "c", "a": 2, "b": 3}, {"type": "line", "id": "d", "a": 3, "b": 0}]),
    );
    let script = generated(&swept(square, json!({"twist": "90"})));
    assert!(
        script.contains("TwistBoss(Made(0), Made(1), Title, 1.570796"),
        "{script}"
    );
    // 7 degrees of the 90 is 3.11 mm up the 40 mm path.
    assert!(script.contains(", 0.003111111111)"), "{script}");
    let round = circle(1, "Disc", origin("XY"), [0.0, 0.0], 6.0);
    assert!(refusal(&swept(round, json!({"twist": "90"}))).contains("this twist"));
}

#[test]
fn rails_and_centerlines_that_change_nothing_leave_the_plain_loft() {
    let raised = json!({"type": "offset", "base": origin("XY"), "distance": "12"});
    let spine = |top: f64| {
        sketch(
            3,
            "East",
            origin("XZ"),
            json!([{"pos": [10.0, 0.0]}, {"pos": [top, -12.0]}]),
            json!([{"type": "line", "id": "l1", "a": 0, "b": 1}]),
        )
    };
    let cone = |top: f64| {
        [
            circle(1, "Low", origin("XY"), [0.0, 0.0], 10.0),
            circle(2, "High", raised.clone(), [0.0, 0.0], 5.0),
            spine(top),
            step(
                4,
                "Cone",
                "loft",
                json!({"sections": [{"sketch": 1}, {"sketch": 2}],
                    "rails": [{"sketch": 3, "curves": ["l1"]}], "operation": "new_body"}),
            ),
        ]
    };
    assert!(generated(&cone(5.0)).contains("LoftBoss(Title, False)"));
    assert!(refusal(&cone(8.0)).contains("rails that shape them"));
}

#[test]
fn a_loft_ends_on_a_point_of_its_own() {
    let tip = sketch(
        2,
        "Tip",
        json!({"type": "offset", "base": origin("XY"), "distance": "15"}),
        json!([{"pos": [0.0, 0.0], "id": "origin"}, {"pos": [1.0, 2.0], "id": "p1"}]),
        json!([]),
    );
    let loft = step(
        3,
        "Pyramid",
        "loft",
        json!({"sections": [{"sketch": 1}, {"sketch": 2, "point": "p1"}],
            "operation": "new_body"}),
    );
    let base = circle(1, "Base", origin("XY"), [0.0, 0.0], 10.0);
    let script = generated(&[base, tip, loft]);
    assert!(
        script.contains("    AddDotAt 0.001, 0.002, 0.015\n"),
        "{script}"
    );
    assert!(script.contains("    PickTip 0.001, 0.002, 0.015\n"));
}

#[test]
fn an_emboss_on_a_flat_face_runs_out_of_it_or_into_it() {
    let raised = json!({"type": "offset", "base": origin("XY"), "distance": "10"});
    let emboss = |plane: Value, deboss: bool| {
        [
            block(40.0, 30.0, "10"),
            circle(2, "Dimple", plane, [10.0, 5.0], 3.0),
            step(
                3,
                "Sunk",
                "emboss",
                json!({"sketch": 2, "depth": "1.5", "deboss": deboss,
                    "face": {"at": [0.0, 0.0, 10.0], "body": "Body1"},
                    "profiles": {"type": "all"}}),
            ),
        ]
    };
    let script = generated(&emboss(raised.clone(), true));
    assert!(
        script.contains("    RequireFlat 0, 0, 0.01, 0, 0, 1\n"),
        "{script}"
    );
    assert!(script.contains("    RequireOnFace 0.013, 0.005, 0.01\n"));
    assert!(script.contains("Xor (FaceSide > 0)"));
    assert!(generated(&emboss(raised, false)).contains("Xor (FaceSide < 0)"));
    assert!(refusal(&emboss(origin("XY"), false)).contains("off their face"));
}

#[test]
fn a_replaced_face_moves_to_its_parallel_plane() {
    let row = step(
        2,
        "Replace",
        "replace_face",
        json!({"faces": [[0.0, 0.0, 10.0]], "target": {"type": "custom", "plane": {
            "origin": [0.0, 0.0, 14.0], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]}}}),
    );
    let script = generated(&[block(10.0, 10.0, "10"), row]);
    assert!(
        script.contains("ReplaceFace(Title, 0, 0, 0.01, 0, 0, 0.014, 0, 0, 1)"),
        "{script}"
    );
}

#[test]
fn a_thickened_surface_of_a_line_is_a_block() {
    let line = sketch(
        1,
        "Line",
        origin("XY"),
        json!([{"pos": [0.0, 0.0]}, {"pos": [30.0, 0.0]}]),
        json!([{"type": "line", "id": "l1", "a": 0, "b": 1}]),
    );
    let surface = step(
        2,
        "Sheet",
        "surface_extrude",
        json!({"sketch": 1, "curves": ["l1"], "body_names": ["Body1"],
            "extent": {"direction": "positive", "distance": "10"}}),
    );
    let wall = step(
        3,
        "Wall",
        "thicken",
        json!({"bodies": ["Body1"], "body_names": ["Body2"], "thickness": "2",
            "symmetric": false, "operation": "new_body"}),
    );
    let script = generated(&[line.clone(), surface.clone(), wall]);
    // The wall lies on the side of the line that X crossed with Z points to.
    assert!(script.contains("-0.002"), "{script}");
    assert!(script.contains("Extrude("));
    assert!(refusal(&[line, surface]).contains("surface_extrude"));
}
