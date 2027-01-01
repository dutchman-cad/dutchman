//! The formulas, on shapes whose points are known without them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

use dutchman_module::geometry::walk;
use dutchman_module::history::{
    Arm, Boundary, Coil, Curve, Edge, LinearRun, Sketch, SketchShape, Spacing, Spline,
};
use dutchman_module::{Axis, Frame};
use serde_json::{json, Value};

fn near<const N: usize>(found: [f64; N], wanted: [f64; N]) {
    for (a, b) in found.iter().zip(wanted) {
        assert!((a - b).abs() < 1e-9, "{found:?} is not {wanted:?}");
    }
}

fn shape(text: Value) -> SketchShape {
    serde_json::from_value(text).unwrap()
}

#[test]
fn flat_curves() {
    let arc = shape(json!({"kind": "arc", "center": [1, 2], "radius": 2, "from": 0, "to": PI}));
    let (start, end) = arc.ends().unwrap();
    near(start, [3.0, 2.0]);
    near(end, [-1.0, 2.0]);
    near(arc.point_at(FRAC_PI_2).unwrap(), [1.0, 4.0]);

    // Turned a quarter, so its major axis runs along y.
    let ellipse = shape(
        json!({"kind": "ellipse", "center": [0, 0], "major_angle": FRAC_PI_2,
        "major_radius": 5, "minor_radius": 2}),
    );
    assert_eq!(ellipse.range(), Some((0.0, TAU)));
    near(ellipse.point_at(0.0).unwrap(), [0.0, 5.0]);
    near(ellipse.point_at(FRAC_PI_2).unwrap(), [-2.0, 0.0]);

    let parabola = shape(
        json!({"kind": "parabola", "vertex": [1, 1], "axis_angle": FRAC_PI_2,
        "focal_length": 0.25, "from": -2, "to": 3}),
    );
    // y = x² from its vertex, and x runs against the parameter.
    near(parabola.point_at(3.0).unwrap(), [-2.0, 10.0]);

    let hyperbola = shape(
        json!({"kind": "hyperbola", "center": [0, 0], "major_angle": 0,
        "major_radius": 3, "minor_radius": 4, "from": -1, "to": 1}),
    );
    near(hyperbola.point_at(0.0).unwrap(), [3.0, 0.0]);
    let [x, y] = hyperbola.point_at(0.7).unwrap();
    assert!(((x / 3.0).powi(2) - (y / 4.0).powi(2) - 1.0).abs() < 1e-9);
}

#[test]
fn a_curve_without_points_gives_none() {
    for text in [
        json!({"kind": "unread", "source_kind": "x"}),
        json!({"kind": "check_future_kind"}),
        // The numbers of these splines don't fit together.
        json!({"kind": "spline", "degree": 0, "knots": [0, 1], "poles": [[0, 0]], "periodic": false}),
        json!({"kind": "spline", "degree": 3, "knots": [0, 1], "poles": [[0, 0]], "periodic": false}),
        json!({"kind": "spline", "degree": 4_000_000_000_u32, "knots": [], "poles": [], "periodic": false}),
        json!({"kind": "spline", "degree": 1, "knots": [0, 0, 1, 1], "poles": [[0, 0], [1, 0]],
            "weights": [1], "periodic": false}),
        json!({"kind": "spline", "degree": 1, "knots": [0, 0, 0, 0], "poles": [[0, 0], [1, 0]],
            "periodic": false}),
        json!({"kind": "parabola", "vertex": [0, 0], "axis_angle": 0, "focal_length": 0,
            "from": 0, "to": 1}),
    ] {
        assert_eq!(shape(text.clone()).point_at(0.5), None, "{text}");
    }
}

#[test]
fn a_weighted_spline_is_an_exact_quarter_circle() {
    let spline = Spline {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        poles: vec![[1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        weights: Some(vec![1.0, FRAC_1_SQRT_2, 1.0]),
        periodic: false,
    };
    for at in [0.0, 0.2, 0.5, 0.9, 1.0] {
        let [x, y] = spline.point_at(at).unwrap();
        assert!((x.hypot(y) - 1.0).abs() < 1e-12, "at {at}");
    }
    near(
        spline.point_at(0.5).unwrap(),
        [FRAC_1_SQRT_2, FRAC_1_SQRT_2],
    );
    near(spline.point_at(1.0 + 1e-9).unwrap(), [0.0, 1.0]);
    assert_eq!(spline.point_at(1.1), None);
    assert_eq!(spline.point_at(f64::NAN), None);
}

#[test]
fn a_spline_with_an_inner_knot_has_two_spans() {
    // Two straight pieces that meet at the pole in the middle.
    let spline = Spline {
        degree: 1,
        knots: vec![0.0, 0.0, 2.0, 3.0, 3.0],
        poles: vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 0.0, 4.0]],
        weights: None,
        periodic: false,
    };
    near(spline.point_at(1.0).unwrap(), [1.0, 0.0, 0.0]);
    near(spline.point_at(2.0).unwrap(), [2.0, 0.0, 0.0]);
    near(spline.point_at(2.5).unwrap(), [2.0, 0.0, 2.0]);
    near(spline.point_at(3.0).unwrap(), [2.0, 0.0, 4.0]);
}

#[test]
fn curves_in_the_model_turn_about_their_axis() {
    let arc: Curve = serde_json::from_value(json!({"kind": "arc", "center": [0, 0, 1],
        "axis": [1, 0, 0], "x_axis": [0, 1, 0], "radius": 2, "from": 0, "to": FRAC_PI_2}))
    .unwrap();
    // x × y = z, so a quarter turn goes from y to z.
    near(arc.point_at(FRAC_PI_2).unwrap(), [0.0, 0.0, 3.0]);
}

fn square() -> (Sketch, Vec<Value>) {
    let corners = [[0, 0], [4, 0], [4, 4], [0, 4]];
    let line = |at: usize| {
        json!({"id": format!("c{at}"), "construction": false, "kind": "line",
            "start": corners[at], "end": corners[(at + 1) % 4]})
    };
    let sketch = json!({"id": "k", "plane": null, "constraints": [],
        "curves": [line(0), line(1), line(2), line(3)]});
    let piece = |at: usize| {
        json!({"curve": format!("c{at}"), "from": 0, "to": 1, "reversed": false,
            "start": corners[at], "end": corners[(at + 1) % 4]})
    };
    let sketch = serde_json::from_value(sketch).unwrap();
    (sketch, vec![piece(0), piece(1), piece(2), piece(3)])
}

fn boundary(pieces: &[Value]) -> Boundary {
    serde_json::from_value(json!(pieces)).unwrap()
}

#[test]
fn a_boundary_is_walked_in_order() {
    let (sketch, pieces) = square();
    let forward = boundary(&pieces);
    let walked = walk(&sketch, &forward).unwrap();
    near(walked[1].start, [4.0, 0.0]);
    near(walked[1].middle, [4.0, 2.0]);

    // The same square the other way round, as a hole runs.
    let mut back: Vec<Value> = pieces.iter().rev().cloned().collect();
    for piece in &mut back {
        let (start, end) = (piece["start"].clone(), piece["end"].clone());
        piece["reversed"] = json!(true);
        piece["start"] = end;
        piece["end"] = start;
    }
    let back = boundary(&back);
    let walked = walk(&sketch, &back).unwrap();
    near(walked[0].start, [0.0, 0.0]);
    near(walked[0].end, [0.0, 4.0]);
}

#[test]
fn a_boundary_that_does_not_fit_is_refused() {
    let (sketch, pieces) = square();
    let fails = |pieces: &[Value]| {
        let pieces = boundary(pieces);
        let message = walk(&sketch, &pieces).unwrap_err().to_string();
        message
    };
    assert!(fails(&[]).contains("no pieces"));
    assert!(fails(&pieces[..3]).contains("where it begins"));
    assert!(fails(&[pieces[0].clone(), pieces[2].clone()]).contains("one before"));
    let change = |field: &str, value: Value| {
        let mut changed = pieces.clone();
        changed[0][field] = value;
        fails(&changed)
    };
    assert!(change("curve", json!("c9")).contains("not in its sketch"));
    assert!(change("from", json!(1)).contains("lower"));
    assert!(change("start", json!([0.1, 0])).contains("ends stated"));
}

#[test]
fn sketch_coordinates_go_to_the_model_and_back() {
    let frame = Frame {
        origin: [1.0, 2.0, 3.0],
        x_axis: [0.0, 1.0, 0.0],
        y_axis: [0.0, 0.0, 1.0],
        normal: [1.0, 0.0, 0.0],
    };
    let point = frame.to_model([5.0, -2.0]);
    near(point, [1.0, 7.0, 1.0]);
    let (flat, height) = frame.to_sketch(point);
    near(flat, [5.0, -2.0]);
    assert!(height.abs() < 1e-12);
}

#[test]
fn turning_is_right_handed() {
    let axis = Axis {
        through: [0.0, 0.0, 0.0],
        direction: [0.0, 0.0, 1.0],
    };
    near(axis.turn([1.0, 0.0, 2.0], FRAC_PI_2), [0.0, 1.0, 2.0]);
}

fn millimeters(value: f64) -> Value {
    json!({"value": value, "unit": "mm"})
}

#[test]
fn the_places_of_copies() {
    let spacing = |text: Value| serde_json::from_value::<Spacing>(text).unwrap();
    let span = spacing(json!({"kind": "span", "span": millimeters(30.0)}));
    assert_eq!(span.offsets(4), Some(vec![0.0, 10.0, 20.0, 30.0]));
    assert_eq!(span.offsets(1), Some(vec![0.0]));
    assert_eq!(span.offsets(0), None);
    assert_eq!(span.offsets(u64::MAX), None);
    let gaps = spacing(json!({"kind": "gaps", "gaps": [millimeters(2.0), millimeters(5.0)]}));
    assert_eq!(gaps.offsets(3), Some(vec![0.0, 2.0, 7.0]));
    assert_eq!(gaps.offsets(4), None);
    assert_eq!(
        spacing(json!({"kind": "check_future_kind"})).offsets(2),
        None
    );

    let arm = |from: i64, to: i64, count: u64, spacing: Value| {
        let text = json!({"from": from, "to": to, "count": {"value": count}, "spacing": spacing});
        serde_json::from_value::<Arm>(text).unwrap().offsets()
    };
    let span = json!({"kind": "span", "span": millimeters(30.0)});
    assert_eq!(
        arm(-1, 2, 4, span.clone()),
        Some(vec![-10.0, 0.0, 10.0, 20.0])
    );
    assert_eq!(arm(0, 0, 1, span.clone()), Some(vec![0.0]));
    assert_eq!(arm(-1, 2, 3, span.clone()), None); // The count doesn't fit.
    assert_eq!(arm(1, 2, 2, span.clone()), None); // Without the original.
    assert_eq!(arm(i64::MIN, i64::MAX, 1, span), None);
    let side = json!({"kind": "span_per_side", "span": millimeters(30.0)});
    assert_eq!(arm(-1, 1, 3, side), Some(vec![-30.0, 0.0, 30.0]));
}

#[test]
fn a_symmetric_run_needs_a_middle_one() {
    let run = |count: u64| {
        let text = json!({"direction": [1, 0, 0], "count": {"value": count}, "symmetric": true,
            "spacing": {"kind": "pitch", "pitch": millimeters(4.0)}});
        serde_json::from_value::<LinearRun>(text).unwrap().offsets()
    };
    assert_eq!(run(5), Some(vec![-8.0, -4.0, 0.0, 4.0, 8.0]));
    assert_eq!(run(4), None);
}

#[test]
fn the_ends_of_an_edge_are_never_guessed() {
    let ends = |text: Value| serde_json::from_value::<Edge>(text).unwrap().ends();
    let line = json!({"kind": "line", "start": [0, 0, 0], "end": [0, 0, 8]});
    assert_eq!(
        ends(json!({"curve": line.clone(), "from": 0.25, "to": 1})),
        Some(([0.0, 0.0, 2.0], [0.0, 0.0, 8.0]))
    );
    assert_eq!(ends(json!({"curve": line, "from": 0})), None);
    let endless = json!({"kind": "infinite_line", "through": [0, 0, 0], "direction": [0, 0, 1]});
    let mut edge = json!({"curve": endless, "from": 0, "to": 5});
    assert_eq!(ends(edge.clone()), None);
    edge["start"] = json!([0, 0, 1]);
    edge["end"] = json!([0, 0, 6]);
    assert_eq!(ends(edge), Some(([0.0, 0.0, 1.0], [0.0, 0.0, 6.0])));
}

#[test]
fn a_left_handed_coil_turns_the_other_way() {
    let coil = |hand: &str| -> Coil {
        serde_json::from_value(json!({
            "axis": {"through": [0, 0, 0], "direction": [0, 0, 1]}, "start_direction": [1, 0, 0],
            "diameter": millimeters(20.0), "pitch": millimeters(4.0), "height": millimeters(8.0),
            "turns": {"value": 2}, "stated": ["pitch", "height"], "hand": hand,
            "section": {"kind": "circle", "diameter": millimeters(1.0)},
            "section_plane": "not_stated", "section_placement": "center",
            "effect": {"result": "new_body"}
        }))
        .unwrap()
    };
    near(
        coil("right").helix_point(FRAC_PI_2).unwrap(),
        [0.0, 10.0, 1.0],
    );
    near(
        coil("left").helix_point(FRAC_PI_2).unwrap(),
        [0.0, -10.0, 1.0],
    );
    assert_eq!(coil("check_future_hand").helix_point(0.0), None);
}
