use std::f64::consts::{FRAC_1_SQRT_2, TAU};

use serde_json::{json, Value};

use super::super::{carrier_edges, halfway, historical, prove, prove_carriers, tests::proof};
use super::{Miss, Rim, V3};
use crate::history::Context;
use crate::verify::{ReplayedBodies, ReplayedEdge};

fn xyz([x, y, z]: V3) -> Value {
    json!({"x": x, "y": y, "z": z})
}

/// A point of the oval all these tests use, 10 by 6 mm and tilted out of its plane.
fn oval(turn: f64) -> V3 {
    [5.0 * turn.cos(), 3.0 * turn.sin(), turn.cos()]
}

/// The oval as a closed quadratic NURBS curve whose seam is at `oval(0)`.
fn stored() -> Value {
    let corners = [
        (1.0, 0.0),
        (1.0, 1.0),
        (0.0, 1.0),
        (-1.0, 1.0),
        (-1.0, 0.0),
        (-1.0, -1.0),
        (0.0, -1.0),
        (1.0, -1.0),
        (1.0, 0.0),
    ];
    let points: Vec<Value> = corners
        .into_iter()
        .enumerate()
        .map(|(i, (x, y))| {
            json!({"point": xyz([5.0 * x, 3.0 * y, x]),
                "weight": if i % 2 == 0 { 1.0 } else { FRAC_1_SQRT_2 }})
        })
        .collect();
    json!({"kind": "nurbs", "degree": 2, "periodic": false,
        "knots": [0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0],
        "poles": {"kind": "rational", "points": points}})
}

/// The rebuilt edge along the oval from the turn `from` to the turn `to`, either way around.
fn piece(from: f64, to: f64) -> ReplayedEdge {
    let along = |count: usize| -> Vec<V3> {
        (0..=count)
            .map(|i| oval(from + (to - from) * i as f64 / count as f64))
            .collect()
    };
    let (mid, length) = halfway(&along(40_000)).unwrap();
    ReplayedEdge {
        start: oval(from),
        end: oval(to),
        mid,
        length,
        name: String::new(),
        index: None,
        circle: None,
        trace: along(256),
    }
}

/// `edge` moved by `by` along z.
fn raised(mut edge: ReplayedEdge, by: f64) -> ReplayedEdge {
    for point in [&mut edge.start, &mut edge.end, &mut edge.mid]
        .into_iter()
        .chain(&mut edge.trace)
    {
        point[2] += by;
    }
    edge
}

fn part(edges: Vec<ReplayedEdge>) -> ReplayedBodies {
    vec![("Part".to_owned(), edges)]
}

fn rim() -> Rim {
    let path: Vec<V3> = (0..=40_000)
        .map(|i| oval(TAU * f64::from(i) / 40_000.0))
        .collect();
    Rim::new(&path).unwrap()
}

#[test]
fn a_closed_edge_is_found_wherever_its_seam_is_and_whichever_way_it_runs() {
    let rim = rim();
    for from in [0.0, 1.0, 4.0] {
        for edge in [piece(from, from + TAU), piece(from, from - TAU)] {
            assert_eq!(rim.prove(&part(vec![edge])), Ok(vec![(0, 0)]), "{from}");
        }
    }
    // Beside other edges of the body.
    let mut line = piece(0.0, 1.0);
    line.length = 1.0;
    line.end = [5.0, 0.0, 9.0];
    line.mid = [5.0, 0.0, 5.0];
    line.trace.clear();
    let edges = vec![line, piece(2.0, 2.0 + TAU)];
    assert_eq!(rim.prove(&part(edges)), Ok(vec![(0, 1)]));
}

#[test]
fn a_split_rim_counts_only_where_its_pieces_cover_it_exactly_once() {
    let rim = rim();
    // Uneven pieces, one of them against the other's direction.
    let split = vec![piece(1.0, 3.5), piece(1.0 + TAU, 3.5)];
    assert_eq!(rim.prove(&part(split)), Ok(vec![(0, 0), (0, 1)]));
    // A piece across the stored seam.
    let across = vec![piece(1.0, 5.0), piece(5.0, 1.0 + TAU)];
    assert_eq!(rim.prove(&part(across)).map(|found| found.len()), Ok(2));
    // A part left out, on its own or between two pieces.
    for edges in [
        vec![piece(1.0, 3.5)],
        vec![piece(1.0, 3.5), piece(3.6, 1.0 + TAU)],
    ] {
        assert_eq!(rim.prove(&part(edges)), Err(Miss::Partial));
    }
    // A part covered twice.
    let twice = vec![piece(1.0, 3.5), piece(3.5, 1.0 + TAU), piece(1.0, 3.5)];
    assert_eq!(rim.prove(&part(twice)), Err(Miss::Many));
    let whole = vec![piece(0.0, TAU), piece(1.0, 3.5)];
    assert_eq!(rim.prove(&part(whole)), Err(Miss::Many));
    // The two halves on two bodies are no single edge of either.
    let apart = vec![
        ("Part".to_owned(), vec![piece(1.0, 3.5)]),
        ("Other".to_owned(), vec![piece(3.5, 1.0 + TAU)]),
    ];
    assert_eq!(rim.prove(&apart), Err(Miss::Many));
}

#[test]
fn a_near_copy_is_taken_only_within_the_tolerance_of_an_approximate_witness() {
    let rim = rim();
    let whole = || piece(1.0, 1.0 + TAU);
    assert_eq!(
        rim.prove(&part(vec![raised(whole(), 5e-4)])),
        Ok(vec![(0, 0)])
    );
    assert_eq!(
        rim.prove(&part(vec![raised(whole(), 2e-3)])),
        Err(Miss::None)
    );
}

#[test]
fn two_equal_rims_are_refused() {
    let rim = rim();
    let edge = || piece(1.0, 1.0 + TAU);
    let one_body = part(vec![edge(), piece(2.0, 2.0 - TAU)]);
    assert_eq!(rim.prove(&one_body), Err(Miss::Many));
    let two_bodies = vec![
        ("Part".to_owned(), vec![edge()]),
        ("Copy".to_owned(), vec![edge()]),
    ];
    assert_eq!(rim.prove(&two_bodies), Err(Miss::Many));
}

#[test]
fn matching_points_with_another_length_are_refused() {
    let rim = rim();
    for off in [-0.01, 0.01] {
        let mut edge = piece(1.0, 1.0 + TAU);
        edge.length += off;
        assert_eq!(rim.prove(&part(vec![edge])), Err(Miss::None), "{off}");
    }
}

#[test]
fn a_matching_length_with_other_points_is_refused() {
    let rim = rim();
    // It leaves the stored curve between its reported ends and middle.
    let mut edge = piece(1.0, 1.0 + TAU);
    edge.trace[60][2] += 0.1;
    assert_eq!(rim.prove(&part(vec![edge])), Err(Miss::None));
    // It turns back on the way.
    let mut edge = piece(1.0, 1.0 + TAU);
    edge.trace.swap(60, 90);
    assert_eq!(rim.prove(&part(vec![edge])), Err(Miss::None));
    // Its points leave out most of the way around.
    let mut edge = piece(1.0, 1.0 + TAU);
    edge.trace.drain(60..200);
    assert_eq!(rim.prove(&part(vec![edge])), Err(Miss::None));
}

#[test]
fn an_edge_that_cannot_be_followed_is_never_passed_over() {
    let rim = rim();
    let mut edge = piece(1.0, 1.0 + TAU);
    edge.trace.clear();
    let bodies = part(vec![piece(0.0, TAU), edge]);
    assert_eq!(rim.prove(&bodies), Err(Miss::Untraced));
}

#[test]
fn points_that_stop_short_of_the_ends_are_completed_with_them() {
    let rim = rim();
    let mut edge = piece(1.0, 1.0 + TAU);
    edge.trace.remove(256);
    edge.trace.remove(0);
    assert_eq!(rim.prove(&part(vec![edge])), Ok(vec![(0, 0)]));
}

#[test]
fn an_open_or_vanishing_path_is_no_rim() {
    assert!(Rim::new(&[]).is_none());
    assert!(Rim::new(&[[0.0; 3], [5.0, 0.0, 0.0], [5.0, 5.0, 0.0], [0.0, 5.0, 0.0]]).is_none());
    let tiny = [[0.0; 3], [0.01, 0.0, 0.0], [0.0, 0.01, 0.0], [0.0; 3]];
    assert!(Rim::new(&tiny).is_none());
}

#[test]
fn a_closed_spline_witness_picks_the_rebuilt_rim() {
    let model = json!({});
    let mut ctx = Context::testing(&model);
    let selection = |ends: Value| {
        json!({"kind": "carrier_edge", "value": {"edges": [
            {"curve": stored(), "ends": ends}]}})
    };
    // Its edge starts away from the curve's own seam.
    let at = xyz(oval(2.0));
    let closed = selection(json!([at, at]));
    let carriers = carrier_edges(&closed, &ctx).unwrap();
    let edge = piece(1.0, 1.0 + TAU);
    let picked = prove_carriers(&carriers, &part(vec![edge.clone()])).unwrap();
    assert_eq!(picked[0].points, vec![edge.mid]);
    let halves = vec![piece(1.0, 4.0), piece(4.0, 1.0 + TAU)];
    let mids: Vec<V3> = halves.iter().map(|edge| edge.mid).collect();
    let picked = prove_carriers(&carriers, &part(halves)).unwrap();
    assert_eq!(picked[0].points, mids);
    let mut pending = proof(Vec::new());
    pending.carriers = carriers.clone();
    assert!(pending.follows(&edge));
    assert!(!pending.follows(&raised(edge.clone(), 1.0)));
    let why = prove_carriers(&carriers, &part(vec![raised(edge, 1.0)])).unwrap_err();
    assert!(why.contains("no rebuilt edge"), "{why}");

    // Two different ends state only a part of it, and one off the curve is another edge's.
    for (ends, reason) in [
        (json!([at, xyz(oval(3.0))]), "two different ends"),
        (Value::Null, "two different ends"),
        (
            json!([xyz([0.0; 3]), xyz([0.0; 3])]),
            "carrier is incomplete",
        ),
    ] {
        let why = carrier_edges(&selection(ends), &ctx).unwrap_err();
        assert!(why.contains(reason), "{why}");
    }
    ctx.target_version = crate::SolidCraftVersion::V0_60_0;
    let why = carrier_edges(&closed, &ctx).unwrap_err();
    assert!(why.contains("need SolidCraft 0.69 or newer"), "{why}");
}

/// A flat ellipse with semiaxes 5 and 3, and the rebuilt edge around it.
fn flat() -> (Value, ReplayedEdge) {
    let mut edge = piece(1.0, 1.0 + TAU);
    for point in [&mut edge.start, &mut edge.end, &mut edge.mid]
        .into_iter()
        .chain(&mut edge.trace)
    {
        point[2] = 0.0;
    }
    let around: Vec<V3> = (0..=40_000)
        .map(|i| 1.0 + TAU * f64::from(i) / 40_000.0)
        .map(|turn| [5.0 * turn.cos(), 3.0 * turn.sin(), 0.0])
        .collect();
    (edge.mid, edge.length) = halfway(&around).unwrap();
    let curve = json!({"kind": "ellipse", "center": xyz([0.0; 3]),
        "axis": xyz([0.0, 0.0, 1.0]), "major_direction": xyz([1.0, 0.0, 0.0]),
        "major_radius": 5.0, "minor_radius": 3.0});
    (curve, edge)
}

#[test]
fn a_whole_ellipse_is_followed_as_a_closed_spline_is() {
    let (curve, edge) = flat();
    let seam = xyz([0.0, 3.0, 0.0]);
    let start = xyz([5.0, 0.0, 0.0]);
    let model = json!({"feature_input_topologies": [{"id": "st", "input_of": "f",
        "edges": ["e"], "bodies": [], "faces": [], "vertices": [],
        "edge_geometry": [{"edge": "e", "start": start, "end": start,
            "interior": xyz([-5.0, 0.0, 0.0]), "tangent": xyz([0.0, -1.0, 0.0]), "faces": [],
            "carrier": {"curve": curve, "range": [0.0, TAU]}}]}]});
    let mut ctx = Context::testing(&model);
    let stated = json!({"kind": "carrier_edge", "value": {"edges": [
        {"curve": curve, "ends": [seam, seam]}]}});
    let bodies = part(vec![edge.clone()]);
    let mut other = edge.clone();
    // An edge with the same reported ends, middle and length that runs around a circle.
    for (index, point) in other.trace.iter_mut().enumerate() {
        let turn = 1.0 + TAU * index as f64 / 256.0;
        *point = [5.0 * turn.cos(), 5.0 * turn.sin(), 0.0];
    }
    let circle = part(vec![other]);

    let carriers = carrier_edges(&stated, &ctx).unwrap();
    let picked = prove_carriers(&carriers, &bodies).unwrap();
    assert_eq!(picked[0].points, vec![edge.mid]);
    assert!(prove_carriers(&carriers, &circle).is_err());

    let selection = json!({"value": {"state": "st", "edges": ["e"]}});
    let read = |ctx: &Context| historical(&json!({"id": "f"}), &selection, ctx);
    let pending = proof(read(&ctx).unwrap().0);
    let picked = prove(&pending, &bodies, &[]).unwrap();
    assert_eq!(picked[0].points, vec![edge.mid]);
    assert!(prove(&pending, &circle, &[]).is_err());

    ctx.target_version = crate::SolidCraftVersion::V0_60_0;
    let why = carrier_edges(&stated, &ctx).unwrap_err();
    assert!(why.contains("need SolidCraft 0.69 or newer"), "{why}");
    let why = read(&ctx).unwrap_err();
    assert!(why.contains("other than proven circles"), "{why}");
}

#[test]
fn a_closed_spline_edge_of_the_stored_input_picks_the_rebuilt_rim() {
    let seam = xyz(oval(0.0));
    let model = json!({"feature_input_topologies": [{"id": "st", "input_of": "f",
        "edges": ["e"], "bodies": [], "faces": [], "vertices": [],
        "edge_geometry": [{"edge": "e", "start": seam, "end": seam,
            "interior": xyz([-5.0, 0.0, -1.0]), "tangent": xyz([0.0, -1.0, 0.0]), "faces": [],
            "carrier": {"curve": stored(), "range": [0.0, 1.0]}}]}]});
    let mut ctx = Context::testing(&model);
    let selection = json!({"value": {"state": "st", "edges": ["e"]}});
    let read = |ctx: &Context| historical(&json!({"id": "f"}), &selection, ctx);
    let (inputs, _) = read(&ctx).unwrap();
    let mut pending = proof(inputs);
    let edge = piece(1.0, 1.0 + TAU);
    assert!(pending.follows(&edge));
    let bodies = part(vec![edge.clone()]);
    let picked = prove(&pending, &bodies, &[]).unwrap();
    assert_eq!(picked[0].points, vec![edge.mid]);
    let why = prove(&pending, &part(vec![edge.clone(), edge]), &[]).unwrap_err();
    assert!(why.contains("more than one rebuilt edge"), "{why}");
    // Its faces are not proven square, so a 45-degree chamfer stays refused.
    pending.angle_chamfer = true;
    assert_eq!(
        prove(&pending, &bodies, &[]).unwrap_err(),
        super::super::SQUARE
    );
    ctx.target_version = crate::SolidCraftVersion::V0_60_0;
    let why = read(&ctx).unwrap_err();
    assert!(why.contains("need SolidCraft 0.69 or newer"), "{why}");
}
