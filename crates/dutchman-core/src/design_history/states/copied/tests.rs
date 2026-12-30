#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;
use serde_json::json;

/// The six faces of the space from `low` to `high` that a cut left, on `body`.
fn pocket(low: [f64; 3], high: [f64; 3], body: &str) -> Vec<Patch> {
    let mut faces = Vec::new();
    for axis in 0..3 {
        for (end, side) in [(low, 1.0), (high, -1.0)] {
            let mut normal = [0.0; 3];
            normal[axis] = side;
            let corners = (0..8_usize)
                .map(|n| {
                    [0, 1, 2].map(|of| {
                        if (n >> of) & 1 == 0 {
                            low[of]
                        } else {
                            high[of]
                        }
                    })
                })
                .filter(|at| at[axis] == end[axis])
                .collect();
            faces.push(Patch {
                surface: Carrier::Plane(normal, end[axis] * side),
                side: Side::Out(normal),
                body: body.to_owned(),
                corners,
                rim: Vec::new(),
            });
        }
    }
    faces
}

fn unit(x: f64) -> Vec<Patch> {
    pocket([x, 0.0, 0.0], [x + 1.0, 1.0, 1.0], "block")
}

/// A pattern of one pocket that adds `new` faces, each with whether it is an old one with
/// another outline, and loses `gone`.
fn copied(new: Vec<(Patch, bool)>, gone: Vec<Patch>) -> Copied {
    let named = new.into_iter().enumerate();
    Copied {
        makers: vec!["cut".to_owned()],
        made: vec![unit(0.0)],
        changed: Changed {
            added: named.map(|(n, face)| (format!("f{n:03}"), face)).collect(),
            gone,
        },
    }
}

fn whole(faces: Vec<Patch>) -> Vec<(Patch, bool)> {
    faces.into_iter().map(|face| (face, false)).collect()
}

fn steps(count: u32) -> Vec<Motion> {
    (1..=count)
        .map(|n| Motion::translation([3.0 * f64::from(n), 0.0, 0.0]))
        .collect()
}

#[test]
fn whole_copies_that_trim_and_swallow_other_faces_are_shown() {
    let mut new = whole(unit(3.0));
    new.extend(whole(unit(6.0)));
    let exact = copied(new.clone(), Vec::new());
    assert_eq!(exact.shown(&steps(2)), Ok(()));
    // A hole that breaks through a wall of the copy gives that wall more corners.
    new[0].0.corners.push([3.0, 0.5, 0.5]);
    // The wall that the copies cross, and a hole inside the second copy.
    let wall = pocket([-9.0, -9.0, -9.0], [9.0, 9.0, 1.0], "block").remove(5);
    new.push((wall, true));
    let hole = pocket([6.2, 0.2, 0.0], [6.4, 0.4, 0.5], "block");
    assert_eq!(copied(new, hole).shown(&steps(2)), Ok(()));
}

#[test]
fn a_near_miss_is_not_a_copy() {
    let missing = |new: Vec<(Patch, bool)>| {
        assert_eq!(copied(new, Vec::new()).shown(&steps(1)), Err(MISSING));
    };
    missing(whole(unit(3.001)));
    // A copy that ends early, as one that runs off the body.
    missing(whole(pocket([3.0, 0.0, 0.0], [3.9, 1.0, 1.0], "block")));
    let mut short = whole(unit(3.0));
    short[2].0.corners.pop();
    missing(short);
    // A boss has its material on the other side.
    let mut boss = whole(unit(3.0));
    for (face, _) in &mut boss {
        if let Side::Out(out) = &mut face.side {
            *out = out.map(|v| -v);
        }
    }
    missing(boss);
    let mut fewer = whole(unit(3.0));
    fewer.pop();
    missing(fewer.clone());
    // One old face with a new outline does not stand in for the copy that is not there.
    let old = pocket([-9.0, -9.0, -9.0], [9.0, 9.0, 9.0], "block").remove(0);
    fewer.push((old, true));
    missing(fewer);
    // One new face is one copy, not two.
    let one = copied(whole(unit(3.0)), Vec::new());
    assert_eq!(one.shown(&steps(2)), Err(MISSING));
    assert_eq!(one.shown(&[]), Err(NO_COPIES));
    // The copy of a face of one body is on that body.
    missing(whole(pocket([3.0, 0.0, 0.0], [4.0, 1.0, 1.0], "lid")));
}

#[test]
fn more_than_is_compared_says_so() {
    let many = |corners: usize, copies: u32| {
        let mut pattern = copied(whole(unit(3.0)), Vec::new());
        pattern.made[0][0].corners = vec![[0.0; 3]; corners];
        pattern.shown(&steps(copies))
    };
    assert_eq!(many(4, 700), Err(TOO_MANY));
    assert_eq!(many(CORNERS, 1), Err(TOO_MANY));
    assert_eq!(many(4, 400), Err(MISSING));
}

#[test]
fn a_round_edge_reaches_past_its_corners() {
    let curve = json!({"kind": "solved", "value": {"kind": "circle",
        "center": {"x": 1.0, "y": 0.0, "z": 5.0}, "axis": {"x": 0.0, "y": 0.0, "z": 1.0},
        "ref_direction": {"x": 1.0, "y": 0.0, "z": 0.0}, "radius": 2.0}});
    let edge = |to: f64| json!({"carrier": {"curve": "c", "param_range": [0.0, to]}});
    let whole = round(&curve, &edge(std::f64::consts::TAU));
    let mut wall = unit(0.0).remove(0);
    wall.corners = vec![[3.0, 0.0, 5.0]];
    wall.rim = whole;
    let (low, high) = space(&[wall]);
    assert!(near(low, [-1.0, -2.0, 5.0], 1e-9) && near(high, [3.0, 2.0, 5.0], 1e-9));
    // A quarter turn stays in its quarter.
    let quarter = round(&curve, &edge(std::f64::consts::FRAC_PI_2));
    assert!(quarter
        .iter()
        .all(|[x, y, _]| *x >= 1.0 - 1e-9 && *y >= 0.0));
    let line = json!({"kind": "solved", "value": {"kind": "line"}});
    assert!(round(&line, &edge(1.0)).is_empty());
}

#[test]
fn a_change_that_no_copy_explains_is_refused() {
    let mut more = whole(unit(3.0));
    more.push((unit(20.0).remove(0), false));
    assert_eq!(copied(more, Vec::new()).shown(&steps(1)), Err(EXTRA));
    // Half inside the copy is not inside it.
    for low in [3.5, 20.0] {
        let hole = pocket([low, 0.2, 0.0], [low + 1.0, 0.4, 0.5], "block");
        let pattern = copied(whole(unit(3.0)), hole);
        assert_eq!(pattern.shown(&steps(1)), Err(GONE));
    }
}

#[test]
fn an_old_face_keeps_its_surface_side_and_body() {
    let face = unit(0.0).remove(0);
    let mut other = face.clone();
    other.corners.pop();
    assert!(other.recuts(&face) && !other.reaches(&face));
    other.body = "lid".to_owned();
    assert!(!other.recuts(&face));
    let mut turned = face.clone();
    turned.side = Side::Out([-1.0, 0.0, 0.0]);
    assert!(!turned.recuts(&face));
    let round = |against: bool| Patch {
        surface: Carrier::Cylinder([0.0, 0.0, 1.0], [0.0; 3], 2.0),
        side: Side::Against(against),
        ..face.clone()
    };
    assert!(round(true).recuts(&round(true)) && !round(true).recuts(&round(false)));
}
