#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use super::super::sketch::synthesized;
use super::*;

/// The box every body here is cut from: 40 by 20 mm in the sketch plane XY, 10 mm along Z.
const ROOM: Room = ([0.0; 3], [40.0, 20.0, 10.0]);

fn at([u, v]: P2) -> Value {
    json!({"u": u, "v": v})
}

fn entity(id: &str, geometry: Value) -> Value {
    json!({"id": id, "sketch": "s", "construction": false, "geometry": geometry})
}

fn line(id: &str, start: P2, end: P2) -> Value {
    entity(
        id,
        json!({"kind": "line", "start": at(start), "end": at(end)}),
    )
}

/// An arc from the angle `from` to `to`, clockwise when `to` is the smaller one.
fn arc(id: &str, center: P2, radius: f64, from: f64, to: f64) -> Value {
    entity(
        id,
        json!({"kind": "arc", "center": at(center), "radius": radius,
            "start_angle": from, "end_angle": to}),
    )
}

fn circle(id: &str, center: P2, radius: f64) -> Value {
    entity(
        id,
        json!({"kind": "circle", "center": at(center), "radius": radius}),
    )
}

/// A cubic spline.
fn spline(id: &str, knots: &[f64], poles: &[P2]) -> Value {
    let points: Vec<Value> = poles.iter().map(|pole| at(*pole)).collect();
    entity(
        id,
        json!({"kind": "nurbs", "curve": {"degree": 3, "knots": knots, "periodic": false,
            "poles": {"kind": "polynomial", "points": points}}}),
    )
}

const ONE_SPAN: [f64; 8] = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];

fn tool(sketch: &str, curve: &str) -> Value {
    json!({"kind": "sketch_curve", "value": {"sketch": sketch, "curve": curve}})
}

/// The chain that `tools` pick from the sketch "s", whose source has `rows` and which was
/// written from `written` on the XY plane.
fn read_from(rows: &[Value], written: &[Value], tools: &[Value]) -> Result<Chain, String> {
    let model = json!({"sketch_entities": rows});
    let mut ctx = Context::testing(&model);
    let frame = ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let (_, mapped) = synthesized(7, "Sketch", frame, written).unwrap();
    ctx.sketches.insert("s".to_owned(), mapped);
    read(tools, &ctx)
}

/// The chain that all of `rows` join into.
fn chain(rows: &[Value]) -> Result<Chain, String> {
    let tools: Vec<Value> = rows
        .iter()
        .map(|row| tool("s", row["id"].as_str().unwrap()))
        .collect();
    read_from(rows, rows, &tools)
}

/// A stored piece as high as the box, with a corner over and under each point of `outline`, and
/// with the upright flat faces `walls`: a point and a normal in the sketch plane.
fn piece(id: &str, outline: &[P2], walls: &[(P2, P2)]) -> StoredPiece {
    let mut flat_faces = vec![
        ([0.0; 3], [0.0, 0.0, -1.0]),
        ([0.0, 0.0, 10.0], [0.0, 0.0, 1.0]),
    ];
    flat_faces.extend(
        walls
            .iter()
            .map(|([x, y], [nx, ny])| ([*x, *y, 5.0], [*nx, *ny, 0.0])),
    );
    StoredPiece {
        id: id.to_owned(),
        name: None,
        vertices: outline
            .iter()
            .flat_map(|[x, y]| [[*x, *y, 0.0], [*x, *y, 10.0]])
            .collect(),
        flat_faces,
    }
}

/// The two pieces that a cut from (0, 5) to (40, 5) leaves of the box, the lower one first.
fn below_and_above() -> [StoredPiece; 2] {
    [
        piece(
            "below",
            &[[0.0, 0.0], [40.0, 0.0], [40.0, 5.0], [0.0, 5.0]],
            &[],
        ),
        piece(
            "above",
            &[[0.0, 5.0], [40.0, 5.0], [40.0, 20.0], [0.0, 20.0]],
            &[],
        ),
    ]
}

/// An arc over the box: 25 mm around (20, -10), so it crosses both short sides at y = 5, and it
/// is drawn on to (44, -3) and (-4, -3).
fn wide_arc() -> Value {
    let end = 7.0_f64.atan2(24.0);
    arc("arc", [20.0, -10.0], 25.0, end, PI - end)
}

/// A quarter turn of 10 mm from (10, 5), where it runs along X, to (20, 15), where it runs
/// along Y. Both ends are inside the box.
fn quarter() -> Value {
    arc("arc", [10.0, 15.0], 10.0, -FRAC_PI_2, 0.0)
}

/// The box parted by [`quarter`] and its two tangents.
fn quarter_pieces(walls: &[(P2, P2)]) -> [StoredPiece; 2] {
    [
        piece(
            "corner",
            &[
                [0.0, 5.0],
                [10.0, 5.0],
                [20.0, 15.0],
                [20.0, 20.0],
                [0.0, 20.0],
            ],
            walls,
        ),
        piece(
            "rest",
            &[
                [0.0, 0.0],
                [40.0, 0.0],
                [40.0, 20.0],
                [20.0, 20.0],
                [20.0, 15.0],
                [10.0, 5.0],
                [0.0, 5.0],
            ],
            walls,
        ),
    ]
}

/// The planes that continue [`quarter`]: y = 5 and x = 20.
const TANGENTS: [(P2, P2); 2] = [([0.0, 5.0], [0.0, 1.0]), ([20.0, 20.0], [1.0, 0.0])];

#[test]
fn an_arc_drawn_past_the_body_needs_no_comparison() {
    let chain = chain(&[wide_arc()]).unwrap();
    assert!(!chain.closed());
    assert_eq!(chain.sketch, 7);
    assert_eq!(chain.ids, ["a1"]);
    let pieces = below_and_above();
    for extend in [true, false] {
        for (original, y) in [(0, 0.0), (1, 20.0)] {
            let proof = chain.prove(extend, &pieces, original, Some(ROOM)).unwrap();
            assert!(!proof.compare);
            // The corner of the kept piece that is farthest from the arc.
            assert_eq!(proof.keep_at[1], y, "{:?}", proof.keep_at);
            assert!(pieces[original].vertices.contains(&proof.keep_at));
        }
    }
}

#[test]
fn without_a_certain_box_an_arc_is_compared() {
    let chain = chain(&[wide_arc()]).unwrap();
    let pieces = below_and_above();
    // No box, and one that does not hold the pieces.
    for room in [None, Some(([50.0; 3], [60.0; 3]))] {
        assert!(chain.prove(true, &pieces, 0, room).unwrap().compare);
    }
}

#[test]
fn a_line_an_arc_and_a_line_join_in_any_order() {
    // The arc runs clockwise over (20, 15), and the second line is drawn backwards.
    let rows = [
        arc("arc", [20.0, 5.0], 10.0, PI, 0.0),
        line("right", [45.0, 5.0], [30.0, 5.0]),
        line("left", [-5.0, 5.0], [10.0, 5.0]),
    ];
    let chain = chain(&rows).unwrap();
    assert_eq!(chain.ids, ["l1", "a1", "l2"]);
    let joints = [[10.0, 5.0], [30.0, 5.0]];
    let mut pieces = below_and_above();
    for piece in &mut pieces {
        for [x, y] in joints {
            piece.vertices.push([x, y, 0.0]);
        }
    }
    let proof = chain.prove(true, &pieces, 1, Some(ROOM)).unwrap();
    assert!(!proof.compare);
    assert_eq!(proof.keep_at[1], 20.0);
}

#[test]
fn an_extended_line_shows_where_it_goes_on() {
    let rows = [
        line("left", [2.0, 5.0], [10.0, 5.0]),
        arc("arc", [20.0, 5.0], 10.0, PI, 0.0),
        line("right", [30.0, 5.0], [38.0, 5.0]),
    ];
    let chain = chain(&rows).unwrap();
    let pieces = below_and_above();
    // Both pieces have a corner at (0, 5) and at (40, 5), past the drawn ends.
    assert!(!chain.prove(true, &pieces, 0, Some(ROOM)).unwrap().compare);
    // The same cut is not what curves that are not extended make.
    let why = chain.prove(false, &pieces, 0, Some(ROOM)).unwrap_err();
    assert!(why.contains("\"Extend Splitting Tool\" is off"), "{why}");
    // Pieces with corners on the arc only do not show it, so the shapes are compared.
    let round = [
        piece(
            "below",
            &[[0.0, 0.0], [40.0, 0.0], [10.0, 5.0], [30.0, 5.0]],
            &[],
        ),
        piece(
            "above",
            &[[0.0, 20.0], [40.0, 20.0], [10.0, 5.0], [30.0, 5.0]],
            &[],
        ),
    ];
    assert!(chain.prove(true, &round, 0, Some(ROOM)).unwrap().compare);
}

#[test]
fn an_extended_arc_counts_only_where_the_pieces_go_straight_on() {
    let chain = chain(&[quarter()]).unwrap();
    let proof = chain
        .prove(true, &quarter_pieces(&TANGENTS), 0, Some(ROOM))
        .unwrap();
    assert!(proof.compare);
    assert_eq!(proof.keep_at[..2], [0.0, 20.0]);
    // The corners are there, but no flat face, or only one of the two.
    for walls in [&TANGENTS[..0], &TANGENTS[..1]] {
        let why = chain
            .prove(true, &quarter_pieces(walls), 0, Some(ROOM))
            .unwrap_err();
        assert!(why.contains("goes straight on"), "{why}");
    }
}

#[test]
fn an_arc_extended_along_its_circle_is_refused_by_name() {
    // The circle of the quarter turn goes on through (0, 15), and leaves the box at y = 20,
    // 5 mm above its center, so sqrt(100 - 25) = 8.66 mm beside it.
    let top = [10.0 + 75.0_f64.sqrt(), 20.0];
    let pieces = [
        piece("corner", &[[0.0, 15.0], top, [0.0, 20.0]], &[]),
        piece(
            "rest",
            &[[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], top, [0.0, 15.0]],
            &[],
        ),
    ];
    let why = chain(&[quarter()])
        .unwrap()
        .prove(true, &pieces, 0, Some(ROOM))
        .unwrap_err();
    assert!(why.contains("Fusion extends the open end"), "{why}");
}

#[test]
fn a_curve_that_ends_inside_the_body_is_refused_with_the_extension_off() {
    let chain = chain(&[quarter()]).unwrap();
    let whole = piece(
        "body",
        &[[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]],
        &[],
    );
    for pieces in [&[whole][..], &quarter_pieces(&TANGENTS)[..]] {
        let why = chain.prove(false, pieces, 0, Some(ROOM)).unwrap_err();
        assert!(why.contains("do not run through the whole body"), "{why}");
        assert!(why.contains("\"Extend Splitting Tool\" is off"), "{why}");
    }
}

#[test]
fn a_spline_drawn_past_the_body_needs_no_comparison() {
    // x = 60 t - 10 and y = 5 + 48 t (1 - t) (1 - 2 t), so the spline is at (5, 9.5) for
    // t = 1/4 and at (35, 0.5) for t = 3/4.
    let poles = [[-10.0, 5.0], [10.0, 21.0], [30.0, -11.0], [50.0, 5.0]];
    let chain = chain(&[spline("spline", &ONE_SPAN, &poles)]).unwrap();
    assert_eq!(chain.ids, ["s1"]);
    let (left, right) = ([5.0, 9.5], [35.0, 0.5]);
    let pieces = [
        piece("below", &[[5.0, -10.0], [35.0, -10.0], right, left], &[]),
        piece("above", &[left, right, [35.0, 20.0], [5.0, 20.0]], &[]),
    ];
    let room = Some(([5.0, -10.0, 0.0], [35.0, 20.0, 10.0]));
    for extend in [true, false] {
        assert!(!chain.prove(extend, &pieces, 0, room).unwrap().compare);
    }
    // Corners 1 mm beside the spline are not on it.
    let mut beside = pieces.clone();
    for piece in &mut beside {
        for at in &mut piece.vertices {
            if at[0] == 5.0 && at[1] == 9.5 {
                at[1] = 10.5;
            }
        }
    }
    let why = chain.prove(false, &beside, 0, room).unwrap_err();
    assert!(why.contains("one side"), "{why}");
}

#[test]
fn a_spline_in_pieces_is_named_from_one_end_of_the_chain_to_the_other() {
    let poles = [
        [0.0, 0.0],
        [10.0, 10.0],
        [20.0, 10.0],
        [30.0, 10.0],
        [40.0, 0.0],
    ];
    let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 3.0, 3.0, 3.0];
    let chain = chain(&[
        line("line", [60.0, 0.0], [40.0, 0.0]),
        spline("spline", &knots, &poles),
    ])
    .unwrap();
    // The chain starts at the line's free end, so it runs through the spline backwards.
    assert_eq!(chain.ids, ["l1", "s2", "s1"]);
    let [first, last] = chain.ends.unwrap();
    assert!(first.straight && !last.straight);
    assert_eq!((first.at, first.out), ([60.0, 0.0], [1.0, 0.0]));
    let slant = 0.5_f64.sqrt();
    assert!(distance(last.at, [0.0, 0.0]) < 1e-9);
    assert!(distance(last.out, [-slant, -slant]) < 1e-9);
}

#[test]
fn a_circle_cuts_out_a_core() {
    let chain = chain(&[circle("circle", [20.0, 10.0], 5.0)]).unwrap();
    assert!(chain.closed());
    let seam = [25.0, 10.0];
    let pieces = [
        piece("core", &[seam], &[]),
        piece(
            "frame",
            &[[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0], seam],
            &[],
        ),
    ];
    // A closed curve has no ends, so the extension says nothing.
    for extend in [true, false] {
        // The core has no corner off the circle, so its point is inside it, halfway up.
        let core = chain.prove(extend, &pieces, 0, Some(ROOM)).unwrap();
        assert!(core.compare);
        let [x, y, z] = core.keep_at;
        assert!(distance([x, y], [20.0, 10.0]) < 1.0, "{:?}", core.keep_at);
        assert!((z - 5.0).abs() < 1e-9);
        // The rest of the box has corners of its own.
        let frame = chain.prove(extend, &pieces, 1, Some(ROOM)).unwrap();
        assert!(frame.compare);
        assert!([0.0, 40.0].contains(&frame.keep_at[0]));
    }
    // Without flat ends the core may be hollow where the point would lie.
    let mut open = pieces;
    open[0].flat_faces.clear();
    let why = chain.prove(true, &open, 0, Some(ROOM)).unwrap_err();
    assert!(why.contains("no corner beside the cut"), "{why}");
    // The rest of the box keeps the name at a corner of its own, whatever the core is like.
    assert!(chain.prove(true, &open, 1, Some(ROOM)).unwrap().compare);
}

#[test]
fn a_circle_over_the_edge_of_the_body_names_only_the_piece_that_is_certain() {
    // 5 mm around (20, -3): it meets the edge y = 0 at x = 16 and 24, and its center is outside
    // of the box.
    let chain = chain(&[circle("circle", [20.0, -3.0], 5.0)]).unwrap();
    let cuts = [[16.0, 0.0], [24.0, 0.0]];
    let edge = [([0.0, 0.0], [0.0, 1.0])];
    let mut rest = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]];
    rest.extend(cuts);
    let pieces = [piece("bite", &cuts, &edge), piece("rest", &rest, &edge)];
    let why = chain.prove(true, &pieces, 0, Some(ROOM)).unwrap_err();
    assert!(why.contains("no corner beside the cut"), "{why}");
    let proof = chain.prove(true, &pieces, 1, Some(ROOM)).unwrap();
    assert!(proof.compare);
    assert_eq!(proof.keep_at[1], 20.0);
}

#[test]
fn a_loop_that_leaves_the_body_between_two_of_its_joints_is_no_core() {
    // Two half turns make the circle around (20, 0), and they join on the edge y = 0. Only the
    // body's own wall there shows that the lower one is outside.
    let rows = [
        arc("inside", [20.0, 0.0], 5.0, 0.0, PI),
        arc("outside", [20.0, 0.0], 5.0, PI, 2.0 * PI),
    ];
    let chain = chain(&rows).unwrap();
    assert!(chain.closed());
    let joints = [[15.0, 0.0], [25.0, 0.0]];
    let mut rest = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]];
    rest.extend(joints);
    let edge = [([0.0, 0.0], [0.0, 1.0])];
    let pieces = [piece("bite", &joints, &edge), piece("rest", &rest, &edge)];
    let why = chain.prove(true, &pieces, 0, Some(ROOM)).unwrap_err();
    assert!(why.contains("no corner beside the cut"), "{why}");
}

#[test]
fn a_triangle_cuts_out_a_core() {
    let corners = [[10.0, 5.0], [30.0, 5.0], [20.0, 15.0]];
    let [a, b, c] = corners;
    let chain = chain(&[line("a", a, b), line("b", b, c), line("c", c, a)]).unwrap();
    assert!(chain.closed());
    let slant = 0.5_f64.sqrt();
    let walls = [(a, [0.0, -1.0]), (b, [slant, slant]), (c, [-slant, slant])];
    let mut frame = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]];
    frame.extend(corners);
    let mut pieces = [
        piece("core", &corners, &walls),
        piece("frame", &frame, &walls),
    ];
    let proof = chain.prove(true, &pieces, 0, Some(ROOM)).unwrap();
    assert!(proof.compare);
    // Inside means above the base and under both slanted sides.
    let [x, y, z] = proof.keep_at;
    assert!(
        y > 5.0 && y - 5.0 < x - 10.0 && y - 5.0 < 30.0 - x,
        "{x} {y}"
    );
    assert!((z - 5.0).abs() < 1e-9);
    // Without one of the corners it is another shape.
    pieces[0] = piece("core", &corners[..2], &walls[..1]);
    assert!(chain.prove(true, &pieces, 0, Some(ROOM)).is_err());
}

#[test]
fn a_slot_is_one_closed_chain() {
    let rows = [
        line("low", [10.0, 5.0], [30.0, 5.0]),
        line("high", [30.0, 15.0], [10.0, 15.0]),
        arc("right", [30.0, 10.0], 5.0, -FRAC_PI_2, FRAC_PI_2),
        arc("left", [10.0, 10.0], 5.0, FRAC_PI_2, 3.0 * FRAC_PI_2),
    ];
    let chain = chain(&rows).unwrap();
    assert!(chain.closed());
    assert_eq!(chain.ids, ["l1", "a1", "l2", "a2"]);
    let corners = [[10.0, 5.0], [30.0, 5.0], [30.0, 15.0], [10.0, 15.0]];
    let mut frame = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]];
    frame.extend(corners);
    let pieces = [piece("core", &corners, &[]), piece("frame", &frame, &[])];
    let core = chain.prove(true, &pieces, 0, Some(ROOM)).unwrap();
    assert!(core.compare);
    let [x, y, _] = core.keep_at;
    assert!((5.0..35.0).contains(&x) && (5.0..15.0).contains(&y));
}

#[test]
fn curves_that_are_not_one_plain_chain_are_refused_by_name() {
    const APART: &str = "do not join end to end into one chain";
    const CROSS: &str = "cross or touch each other";
    let half = || arc("half", [20.0, 30.0], 5.0, 0.0, PI);
    let cases = [
        // Two separate chains.
        (vec![line("a", [0.0, 0.0], [10.0, 0.0]), half()], APART),
        // A chain beside a closed one.
        (
            vec![
                line("a", [0.0, 0.0], [10.0, 0.0]),
                half(),
                line("b", [15.0, 30.0], [25.0, 30.0]),
            ],
            APART,
        ),
        (
            vec![
                line("a", [0.0, 0.0], [10.0, 0.0]),
                circle("b", [20.0, 30.0], 5.0),
            ],
            APART,
        ),
        // Three curves from one point.
        (
            vec![
                line("a", [0.0, 0.0], [25.0, 30.0]),
                line("b", [40.0, 0.0], [25.0, 30.0]),
                half(),
            ],
            "three or more meet",
        ),
        // The last line goes back over the first one at (15, 0).
        (
            vec![
                line("a", [0.0, 0.0], [20.0, 0.0]),
                line("b", [20.0, 0.0], [20.0, 10.0]),
                line("c", [20.0, 10.0], [10.0, -10.0]),
            ],
            CROSS,
        ),
        // The last line runs back along the arc's chord and past its start.
        (
            vec![
                line("a", [30.0, 30.0], [25.0, 30.0]),
                half(),
                line("b", [15.0, 30.0], [40.0, 30.0]),
            ],
            CROSS,
        ),
        // A spline with a loop: it is twice at x = 10, where t (1 - t) = 1/7.
        (
            vec![spline(
                "a",
                &ONE_SPAN,
                &[[0.0, 0.0], [30.0, 20.0], [-10.0, 20.0], [20.0, 0.0]],
            )],
            CROSS,
        ),
        (
            // A quarter of an ellipse, which SolidCraft draws as a conic.
            vec![entity(
                "a",
                json!({"kind": "ellipse", "center": at([20.0, 10.0]), "major_angle": 0.0,
                    "major_radius": 8.0, "minor_radius": 4.0, "bounds": [0.0, FRAC_PI_2]}),
            )],
            "other than lines, arcs, circles, ellipses, and splines",
        ),
    ];
    for (rows, reason) in cases {
        let why = chain(&rows).unwrap_err();
        assert!(why.contains(reason), "{why} does not say {reason}");
        assert!(why.contains("the final shape is kept"), "{why}");
    }
}

#[test]
fn picks_that_name_no_plain_curve_of_one_sketch_are_refused() {
    let rows = [quarter()];
    for (tools, reason) in [
        (vec![tool("s", "arc"), tool("t", "arc")], "several sketches"),
        (vec![tool("s", "arc"), tool("s", "arc")], "picked twice"),
        (vec![tool("s", "absent")], "not carried by the sketch"),
        (vec![tool("t", "arc")], "not an earlier mapped sketch"),
        (vec![json!({"kind": "sketch_curve"})], "not resolved"),
    ] {
        let why = read_from(&rows, &rows, &tools).unwrap_err();
        assert!(why.contains(reason), "{why} does not say {reason}");
    }
}

#[test]
fn a_sketch_written_with_turned_axes_keeps_the_side_of_its_arc() {
    // The source draws the arc a quarter turn before the written sketch does: (15, -10) is
    // (10, 15) there.
    let tools = [tool("s", "arc")];
    let drawn = arc("arc", [15.0, -10.0], 10.0, -PI, -FRAC_PI_2);
    let chain = read_from(&[drawn], &[quarter()], &tools).unwrap();
    let proof = chain.prove(true, &quarter_pieces(&TANGENTS), 0, Some(ROOM));
    assert!(proof.unwrap().compare);
    // Any other place is not where the sketch has it.
    let moved = arc("arc", [15.0, -11.0], 10.0, -PI, -FRAC_PI_2);
    let why = read_from(&[moved], &[quarter()], &tools).unwrap_err();
    assert!(
        why.contains("not placed where the sketch draws them"),
        "{why}"
    );
}

#[test]
fn pieces_that_are_not_the_two_sides_are_refused() {
    let chain = chain(&[wide_arc()]).unwrap();
    let [below, above] = below_and_above();
    let crossing = piece("above", &[[0.0, 5.0], [0.0, 20.0], [40.0, 0.0]], &[]);
    let away = piece("above", &[[0.0, 20.0], [40.0, 20.0]], &[]);
    for (pieces, reason) in [
        (vec![below.clone()], "there are not two pieces"),
        (
            vec![below.clone(), above.clone(), away.clone()],
            "more than two pieces",
        ),
        (vec![below.clone(), below.clone()], "on the same side"),
        (vec![below.clone(), crossing], "on one side"),
        (vec![below, away], "does not reach"),
    ] {
        let why = chain.prove(true, &pieces, 0, Some(ROOM)).unwrap_err();
        assert!(why.contains(reason), "{why} does not say {reason}");
    }
}

#[test]
fn an_arc_whose_tangents_meet_is_refused() {
    // Open on the right by a quarter turn, so the tangents at its ends cross at (27.07, 10).
    let open = arc("arc", [20.0, 10.0], 5.0, FRAC_PI_4, 7.0 * FRAC_PI_4);
    let why = chain(&[open])
        .unwrap()
        .prove(true, &below_and_above(), 0, Some(ROOM))
        .unwrap_err();
    assert!(why.contains("turn back so far"), "{why}");
}

#[test]
fn a_construction_curve_is_refused() {
    for construction in [false, true] {
        let mut row = quarter();
        row["construction"] = json!(construction);
        let rows = [row];
        let model = json!({"sketch_entities": rows});
        let mut ctx = Context::testing(&model);
        let frame = ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let (feature, mapped) = synthesized(7, "Sketch", frame, &rows).unwrap();
        ctx.sketches.insert("s".to_owned(), mapped);
        let chain = read(&[tool("s", "arc")], &ctx).unwrap();
        let checked = drawn_solid(&chain, &[feature]);
        assert_eq!(checked.is_err(), construction, "{checked:?}");
        assert!(drawn_solid(&chain, &[]).is_err());
    }
}

/// Three quarters of a circle that is open towards the lower left.
fn hook(center: P2, radius: f64) -> Value {
    arc("arc", center, radius, -FRAC_PI_2, PI)
}

#[test]
fn an_arc_that_turns_back_cuts_where_it_is_not_extended() {
    // 7 mm around (3, 3), from (3, -4) to (-4, 3): it cuts the corner (0, 0) off the box, at
    // 3 + sqrt(49 - 9) mm along both edges. The line between its ends, x + y = -1, stays outside.
    let chain = chain(&[hook([3.0, 3.0], 7.0)]).unwrap();
    let cut = 3.0 + 40.0_f64.sqrt();
    let pieces = [
        piece("corner", &[[0.0, 0.0], [cut, 0.0], [0.0, cut]], &[]),
        piece(
            "rest",
            &[
                [cut, 0.0],
                [40.0, 0.0],
                [40.0, 20.0],
                [0.0, 20.0],
                [0.0, cut],
            ],
            &[],
        ),
    ];
    for (original, keep) in [(0, [0.0, 0.0]), (1, [40.0, 20.0])] {
        let proof = chain.prove(false, &pieces, original, Some(ROOM)).unwrap();
        assert!(!proof.compare);
        assert_eq!(proof.keep_at[..2], keep);
    }
    // Extended, its ends run into each other at (-4, -4). Without a box nothing says that the
    // line between them stays outside of the body.
    for (extend, room) in [(true, Some(ROOM)), (false, None)] {
        let why = chain.prove(extend, &pieces, 0, room).unwrap_err();
        assert!(why.contains("turn back so far"), "{why}");
    }
}

#[test]
fn an_arc_that_turns_back_with_the_body_in_its_opening_is_refused() {
    // 7 mm around (5, 5): the line between its ends (5, -2) and (-2, 5), x + y = 3, runs over
    // the corner (0, 0) of the box.
    let chain = chain(&[hook([5.0, 5.0], 7.0)]).unwrap();
    let why = chain
        .prove(false, &below_and_above(), 0, Some(ROOM))
        .unwrap_err();
    assert!(why.contains("turn back so far"), "{why}");
}

#[test]
fn curves_that_are_not_extended_may_point_back_at_the_body() {
    // The first line starts 1 mm under the box and leads away from it, so its way on would run
    // up into the box and meet the chain. The chain cuts along y = 10 and x = 30.
    let corners = [
        [10.0, -1.0],
        [10.0, -5.0],
        [-5.0, -5.0],
        [-5.0, 10.0],
        [30.0, 10.0],
        [30.0, -2.0],
    ];
    let rows: Vec<Value> = corners
        .windows(2)
        .enumerate()
        .map(|(n, ends)| line(&format!("line {n}"), ends[0], ends[1]))
        .collect();
    let chain = chain(&rows).unwrap();
    let pieces = [
        piece(
            "block",
            &[[0.0, 0.0], [30.0, 0.0], [30.0, 10.0], [0.0, 10.0]],
            &[],
        ),
        piece(
            "rest",
            &[
                [30.0, 0.0],
                [40.0, 0.0],
                [40.0, 20.0],
                [0.0, 20.0],
                [0.0, 10.0],
                [30.0, 10.0],
            ],
            &[],
        ),
    ];
    let proof = chain.prove(false, &pieces, 0, Some(ROOM)).unwrap();
    assert!(!proof.compare);
    assert_eq!(proof.keep_at[..2], [0.0, 0.0]);
    let why = chain.prove(true, &pieces, 0, Some(ROOM)).unwrap_err();
    assert!(why.contains("turn back so far"), "{why}");
}

#[test]
fn a_bite_with_every_corner_on_the_cut_only_leaves_the_name_to_the_rest() {
    // 5 mm around (20, 3), from (23, -1) over the top to (17, -1). It meets the edge y = 0 at
    // x = 16 and x = 24.
    let dip = 0.8_f64.acos();
    let open = arc(
        "arc",
        [20.0, 3.0],
        5.0,
        dip - FRAC_PI_2,
        3.0 * FRAC_PI_2 - dip,
    );
    let chain = chain(&[open]).unwrap();
    let cuts = [[16.0, 0.0], [24.0, 0.0]];
    let mut rest = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]];
    rest.extend(cuts);
    let pieces = [piece("bite", &cuts, &[]), piece("rest", &rest, &[])];
    assert!(chain.prove(false, &pieces, 1, Some(ROOM)).unwrap().compare);
    let why = chain.prove(false, &pieces, 0, Some(ROOM)).unwrap_err();
    assert!(why.contains("no corner beside the cut"), "{why}");
}

#[test]
fn an_ellipse_cuts_out_a_core() {
    // Its long axis, 8 mm, leans by the angle of a 3-4-5 triangle, and the short one is 4 mm. The
    // ends of the axes are at (26.4, 14.8) and (17.6, 13.2).
    let lean = 3.0_f64.atan2(4.0);
    let oval = entity(
        "oval",
        json!({"kind": "ellipse", "center": at([20.0, 10.0]), "major_angle": lean,
            "major_radius": 8.0, "minor_radius": 4.0}),
    );
    let chain = chain(&[oval]).unwrap();
    assert!(chain.closed());
    assert_eq!(chain.ids, ["e1"]);
    let bodies = |seam: P2| {
        let frame = [[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0], seam];
        [piece("core", &[seam], &[]), piece("frame", &frame, &[])]
    };
    for seam in [[26.4, 14.8], [17.6, 13.2]] {
        for extend in [true, false] {
            let proof = chain.prove(extend, &bodies(seam), 0, Some(ROOM)).unwrap();
            assert!(proof.compare);
            let [x, y, _] = proof.keep_at;
            assert!(distance([x, y], [20.0, 10.0]) < 1.0, "{:?}", proof.keep_at);
        }
    }
    // The end of the long axis of an ellipse that does not lean is not on this one.
    assert!(chain
        .prove(true, &bodies([28.0, 10.0]), 0, Some(ROOM))
        .is_err());
}

#[test]
fn a_line_cuts_as_its_plane_only_where_it_reaches_past_the_body() {
    let frame = ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let rows = [line("line", [15.0, -1.0], [15.0, 21.0])];
    let (_, mapped) = synthesized(7, "Sketch", frame, &rows).unwrap();
    for (ends, whole) in [
        ([[15.0, -1.0], [15.0, 21.0]], true),
        // Drawn exactly to the edges.
        ([[15.0, 0.0], [15.0, 20.0]], true),
        // One end inside, and both.
        ([[15.0, -1.0], [15.0, 19.0]], false),
        ([[15.0, 1.0], [15.0, 19.0]], false),
        // Before the body: it would have to be extended to cut it.
        ([[15.0, -9.0], [15.0, -1.0]], false),
    ] {
        assert_eq!(cuts_as_plane(&mapped, ends, ROOM), whole, "{ends:?}");
    }
}
