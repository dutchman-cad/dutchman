#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::f64::consts::PI;

use super::*;

const R: f64 = 9.0;

fn wall() -> Value {
    json!({"kind": "cylinder", "origin": xyz([0.0; 3]), "axis": xyz([0.0, 0.0, 1.0]),
        "ref_direction": xyz([0.0, -1.0, 0.0]), "radius": R})
}

fn line(from: V, to: V) -> Bare {
    Bare {
        ends: Some((from, to)),
        curve: json!({"kind": "line", "origin": xyz(from), "direction": xyz(sub(to, from))}),
    }
}

fn arc(ends: Option<(V, V)>, z: f64) -> Bare {
    Bare {
        ends,
        curve: json!({"kind": "circle", "center": xyz([0.0, 0.0, z]),
            "axis": xyz([0.0, 0.0, 1.0]), "radius": R}),
    }
}

/// The boundary of the wall from the angle `a` on to the angle `b`, seen from outside the wall.
fn ring(a: f64, b: f64) -> Vec<Side> {
    let at = |angle: f64, z: f64| [R * angle.cos(), R * angle.sin(), z];
    vec![
        (arc(Some((at(a, 0.0), at(b, 0.0))), 0.0), false),
        (line(at(b, 26.0), at(b, 0.0)), true),
        (arc(Some((at(a, 26.0), at(b, 26.0))), 26.0), true),
        (line(at(a, 26.0), at(a, 0.0)), false),
    ]
}

/// The same boundary the other way round, as a wall around a hole has it.
fn turned(ring: Vec<Side>) -> Vec<Side> {
    let turn = |(edge, back): Side| (edge, !back);
    ring.into_iter().rev().map(turn).collect()
}

fn start_and_turn(patch: &Value) -> (V, f64) {
    assert_eq!(
        (patch["low"].as_f64(), patch["high"].as_f64()),
        (Some(0.0), Some(26.0))
    );
    (
        vector(&patch["from"]).unwrap(),
        patch["turn"].as_f64().unwrap(),
    )
}

#[test]
fn the_sides_settle_which_half_the_face_covers() {
    let upper = of(&wall(), false, &[ring(0.0, PI)]).unwrap();
    let (from, turn) = start_and_turn(&upper);
    assert!(length(sub(from, [1.0, 0.0, 0.0])) < 1e-9 && (turn - PI).abs() < 1e-9);
    // The ends of the rims are the same for the other half.
    let lower = of(&wall(), false, &[ring(PI, 2.0 * PI)]).unwrap();
    let (from, turn) = start_and_turn(&lower);
    assert!(length(sub(from, [-1.0, 0.0, 0.0])) < 1e-9 && (turn - PI).abs() < 1e-9);
    // Around a hole the outside of the body is inside the cylinder.
    assert_eq!(of(&wall(), true, &[turned(ring(0.0, PI))]), Some(upper));
}

#[test]
fn the_long_way_round_is_kept() {
    let patch = of(&wall(), false, &[ring(0.5, 5.0)]).unwrap();
    let (from, turn) = start_and_turn(&patch);
    assert!(length(sub(from, [0.5_f64.cos(), 0.5_f64.sin(), 0.0])) < 1e-9);
    assert!((turn - 4.5).abs() < 1e-9);
}

#[test]
fn two_whole_circles_bound_a_whole_cylinder() {
    let rims = [vec![(arc(None, 26.0), false)], vec![(arc(None, 0.0), true)]];
    let (_, turn) = start_and_turn(&of(&wall(), false, &rims).unwrap());
    assert_eq!(turn, TAU);
}

#[test]
fn any_other_boundary_is_not_read() {
    let refused = |rings: &[Vec<Side>]| assert_eq!(of(&wall(), false, rings), None);
    refused(&[]);
    refused(&[vec![(arc(None, 0.0), false)]]);
    let good = ring(0.0, PI);
    refused(&[good.iter().take(3).cloned().collect()]);
    // Edges that don't follow each other, a rim of another size, and one without ends.
    let mut broken = good.clone();
    broken[1].1 = false;
    refused(&[broken]);
    let mut wide = good.clone();
    wide[0].0.curve["radius"] = json!(R + 1.0);
    refused(&[wide]);
    let mut endless = good.clone();
    endless[2].0.ends = None;
    refused(&[endless]);
    // A hole in the wall, and a flat face.
    refused(&[good.clone(), vec![(arc(None, 0.0), false)]]);
    assert_eq!(of(&json!({"kind": "plane"}), false, &[good]), None);
}
