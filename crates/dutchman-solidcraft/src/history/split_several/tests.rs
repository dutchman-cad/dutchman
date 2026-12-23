use std::collections::BTreeMap;

use super::super::sketch::{Curve, Shape};
use super::*;

/// A stored box from `low` to `high`.
fn block(id: &str, low: V3, high: V3) -> StoredPiece {
    let pick = |bit: usize, axis: usize| if bit == 0 { low[axis] } else { high[axis] };
    let mut vertices = Vec::new();
    for corner in 0..8 {
        vertices.push([
            pick(corner & 1, 0),
            pick(corner & 2, 1),
            pick(corner & 4, 2),
        ]);
    }
    let mut flat_faces = Vec::new();
    for axis in 0..3 {
        let mut normal = [0.0; 3];
        normal[axis] = 1.0;
        flat_faces.push((low, normal));
        flat_faces.push((high, normal));
    }
    StoredPiece {
        id: id.to_owned(),
        name: None,
        vertices,
        flat_faces,
    }
}

const X10: Cut = ([10.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
const X20: Cut = ([20.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
const Y10: Cut = ([0.0, 10.0, 0.0], [0.0, 1.0, 0.0]);
const Z10: Cut = ([0.0, 0.0, 10.0], [0.0, 0.0, 1.0]);

/// A 30 mm bar cut at 10 and 20 mm. The middle piece is the split body in the source.
fn bar() -> Vec<StoredPiece> {
    vec![
        block("bar", [10.0, 0.0, 0.0], [20.0, 5.0, 5.0]),
        block("low", [0.0, 0.0, 0.0], [10.0, 5.0, 5.0]),
        block("high", [20.0, 0.0, 0.0], [30.0, 5.0, 5.0]),
    ]
}

fn step(cut: usize, turned: bool, keeps: usize, gives: usize) -> Step {
    Step {
        cut,
        turned,
        keeps,
        gives,
    }
}

#[test]
fn a_later_plane_cuts_only_the_piece_it_runs_through() {
    // Each plane faces the middle piece, which stays the split body.
    assert_eq!(
        steps(&bar(), &[X10, X20], 0).unwrap(),
        [step(0, false, 0, 1), step(1, true, 0, 2)]
    );
    // The order is the source's.
    assert_eq!(
        steps(&bar(), &[X20, X10], 0).unwrap(),
        [step(0, true, 0, 2), step(1, false, 0, 1)]
    );
    // With the low piece as the split body, the second plane cuts what the first split off.
    assert_eq!(
        steps(&bar(), &[X10, X20], 1).unwrap(),
        [step(0, true, 1, 0), step(1, true, 0, 2)]
    );
}

#[test]
fn a_later_plane_that_crosses_an_earlier_one_cuts_every_piece() {
    let pieces = [
        block("a", [0.0, 0.0, 0.0], [10.0, 10.0, 5.0]),
        block("b", [10.0, 0.0, 0.0], [20.0, 10.0, 5.0]),
        block("c", [0.0, 10.0, 0.0], [10.0, 20.0, 5.0]),
        block("d", [10.0, 10.0, 0.0], [20.0, 20.0, 5.0]),
    ];
    assert_eq!(
        steps(&pieces, &[X10, Y10], 0).unwrap(),
        [
            step(0, true, 0, 1),
            step(1, true, 0, 2),
            step(1, true, 1, 3)
        ]
    );
}

#[test]
fn pieces_the_planes_do_not_tell_apart_are_refused() {
    let why = |pieces: &[StoredPiece], cuts: &[Cut]| steps(pieces, cuts, 0).unwrap_err();
    // A piece on both sides of a plane: the plane did not cut it.
    let through = why(&bar(), &[X10, ([15.0, 0.0, 0.0], X10.1)]);
    assert!(through.contains("one side of every"), "{through}");
    // Two pieces between the same planes.
    let twins = why(&bar(), &[X10]);
    assert!(twins.contains("between the same planes"), "{twins}");
    // A plane that has every piece on one side.
    let idle = why(&bar(), &[X10, X20, ([40.0, 0.0, 0.0], X10.1)]);
    assert!(idle.contains("parts none of them"), "{idle}");
    // The whole body.
    let whole = why(&bar()[..1], &[X10]);
    assert!(whole.contains("parts none of them"), "{whole}");
    // Pieces that touch nothing at the plane were not one body that it cut.
    let mut far = bar();
    far[2] = block("high", [21.0, 0.0, 0.0], [31.0, 5.0, 5.0]);
    assert!(steps(&far, &[X10, X20], 0).is_err());
}

#[test]
fn a_plane_that_alone_leaves_three_pieces_is_refused_before_a_later_one() {
    // A U on its base: the level plane alone frees both legs.
    let pieces = [
        block("left base", [0.0, 0.0, 0.0], [10.0, 5.0, 10.0]),
        block("right base", [10.0, 0.0, 0.0], [20.0, 5.0, 10.0]),
        block("left leg", [0.0, 0.0, 10.0], [5.0, 5.0, 20.0]),
        block("right leg", [15.0, 0.0, 10.0], [20.0, 5.0, 20.0]),
    ];
    let why = steps(&pieces, &[Z10, X10], 0).unwrap_err();
    assert!(why.contains("one tool alone"), "{why}");
    // The upright plane first leaves two halves, and the level one cuts each.
    assert_eq!(steps(&pieces, &[X10, Z10], 0).unwrap().len(), 3);
}

#[test]
fn every_piece_is_named_and_bound_to_its_stored_body() {
    let model = json!({});
    let mut ctx = Context::testing(&model);
    ctx.named_bodies.push(("bar".into(), "Bar".into()));
    ctx.named_bodies.push(("other".into(), "Lid".into()));
    let mut pieces = bar();
    pieces[1].name = Some("Foot".into());
    pieces[2].name = Some("Lid".into());
    let source = json!({"id": "split", "name": "Split1"});
    let last = write(&source, "bar", "Bar", &[X10, X20], &pieces, &mut ctx).unwrap();
    let [first] = ctx.extra.as_slice() else {
        panic!("{:?}", ctx.extra);
    };
    for (row, piece, x, facing) in [(first, "Foot", 10.0, 1.0), (&last, "Lid (2)", 20.0, -1.0)] {
        assert_eq!(row["type"], "split");
        assert_eq!(row["body"], "Bar");
        assert_eq!(row["body_names"], json!([piece]));
        let plane = &row["plane"]["plane"];
        assert_eq!(plane["origin"], json!([x, 0.0, 0.0]));
        let axis = |key: &str| [0, 1, 2].map(|i| plane[key][i].as_f64().unwrap());
        assert_eq!(cross(axis("x_dir"), axis("y_dir"))[0], facing);
    }
    let bound = |id: &str, name: &str| (id.to_owned(), name.to_owned());
    assert_eq!(
        ctx.named_bodies,
        [
            bound("other", "Lid"),
            bound("bar", "Bar"),
            bound("low", "Foot"),
            bound("high", "Lid (2)"),
        ]
    );
    assert!(!ctx.unnamed_bodies);
}

#[test]
fn an_older_target_is_named() {
    let model = json!({});
    let mut ctx = Context::testing(&model);
    ctx.target_version = "0.68.0".parse().unwrap();
    let why = map(&json!({"id": "split"}), &json!({}), &mut ctx).unwrap_err();
    assert!(why.contains("needs SolidCraft 0.69 or newer"), "{why}");
}

/// The planes of the sketch lines `drawn` (start, end and kind) on the plane Y = 5, with U along X and V along Z.
fn drawn(drawn: &[(P2, P2, &'static str)]) -> Result<Vec<Cut>, String> {
    let model = json!({});
    let mut ctx = Context::testing(&model);
    let (mut points, mut shapes, mut tools) = (Vec::new(), BTreeMap::new(), Vec::new());
    for (index, (start, end, kind)) in drawn.iter().enumerate() {
        let id = format!("c{index}");
        let first = points.len();
        points.push((format!("p{first}"), *start));
        points.push((format!("p{}", first + 1), *end));
        tools.push(json!({"kind": "sketch_curve", "value": {"sketch": "s", "curve": id}}));
        shapes.insert(
            id,
            Shape::Curve(Curve {
                pieces: Vec::new(),
                index,
                id: format!("l{index}"),
                kind: *kind,
                start: Some(first),
                end: Some(first + 1),
                center: None,
            }),
        );
    }
    ctx.sketches.insert(
        "s".to_owned(),
        Mapped {
            feature: 7,
            normal: [0.0, -1.0, 0.0],
            origin: [0.0, 5.0, 0.0],
            x_dir: [1.0, 0.0, 0.0],
            y_dir: [0.0, 0.0, 1.0],
            points,
            point_displacement: 0.0,
            shapes,
        },
    );
    cuts(&tools, &ctx)
}

#[test]
fn separate_sketch_lines_cut_as_planes_along_the_sketch_normal() {
    let level = |v: f64| ([0.0, v], [8.0, v], "line");
    let found = drawn(&[level(14.0), level(6.0)]).unwrap();
    assert_eq!(found.len(), 2);
    for ((origin, normal), z) in found.iter().zip([14.0, 6.0]) {
        assert_eq!(*origin, [0.0, 5.0, z]);
        assert_eq!(normal[2].abs(), 1.0);
    }
    // Two parts of one straight line are one plane, whether they meet or not.
    for start in [8.0, 11.0] {
        let more = ([start, 14.0], [16.0, 14.0], "line");
        assert_eq!(drawn(&[level(14.0), more]).unwrap().len(), 1);
    }
}

#[test]
fn sketch_curves_that_are_not_separate_lines_are_refused() {
    let base = ([0.0, 0.0], [10.0, 0.0], "line");
    for (other, reason) in [
        // End to end, end on the middle, and across.
        (([10.0, 0.0], [10.0, 5.0], "line"), "meet at an angle"),
        (([5.0, 0.0], [5.0, 5.0], "line"), "meet at an angle"),
        (([5.0, -5.0], [6.0, 5.0], "line"), "meet at an angle"),
        (([0.0, 5.0], [10.0, 5.0], "arc"), "not straight lines"),
        (([4.0, 5.0], [4.0, 5.0], "line"), "no length"),
    ] {
        let why = drawn(&[base, other]).unwrap_err();
        assert!(why.contains(reason), "{why} does not say {reason}");
    }
    // Lines that would meet only when made longer are separate.
    let apart = ([12.0, 1.0], [12.0, 5.0], "line");
    assert_eq!(drawn(&[base, apart]).unwrap().len(), 2);
}
