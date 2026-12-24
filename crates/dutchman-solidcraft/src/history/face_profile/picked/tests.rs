#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;
use crate::verify::{ReplayedCircle, ReplayedCylinder};

/// A rectangle at z = 10 by its low and high corner.
type Rect = [f64; 4];

fn sides([x0, y0, x1, y1]: Rect) -> [(V3, V3); 4] {
    let at = |x: f64, y: f64| [x, y, 10.0];
    let corners = [at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)];
    std::array::from_fn(|k| (corners[k], corners[(k + 1) % 4]))
}

/// The stored face with this outline and these holes.
fn stored(outer: Rect, holes: &[Rect]) -> Picked {
    let edges = std::iter::once(&outer)
        .chain(holes)
        .flat_map(|rect| sides(*rect))
        .map(|(start, end)| Edge::Line { start, end })
        .collect();
    let face = Boundary {
        source_id: None,
        edges,
        area: 0.0,
    };
    Picked {
        point: point_in(&face, true, true).unwrap(),
        proof: proof(face),
    }
}

/// Bodies, each with its name and its rebuilt faces at z = 10.
fn rebuilt(bodies: &[(&str, &[(&str, Rect)])]) -> Replay {
    let mut out = Replay::default();
    for (body, faces) in bodies {
        let (mut edges, mut rows) = (Vec::new(), Vec::new());
        for (name, rect) in *faces {
            for (k, (start, end)) in sides(*rect).into_iter().enumerate() {
                edges.push(ReplayedEdge {
                    start,
                    end,
                    mid: scale(add(start, end), 0.5),
                    length: norm(sub(end, start)),
                    name: format!("{name}|{name}-side{k}"),
                    index: None,
                    circle: None,
                });
            }
            let [x0, y0, x1, y1] = *rect;
            rows.push(ReplayedFace {
                name: (*name).to_owned(),
                area: (x1 - x0) * (y1 - y0),
                normal: Some([0.0, 0.0, 1.0]),
                cylinder: None,
                point: [x0, y0, 10.0],
            });
        }
        out.bodies.push(((*body).to_owned(), edges));
        out.faces.push(rows);
    }
    out
}

const WHOLE: Rect = [0.0, 0.0, 10.0, 10.0];
const LEFT: Rect = [0.0, 0.0, 4.0, 10.0];
const RIGHT: Rect = [4.0, 0.0, 10.0, 10.0];

#[test]
fn a_face_rebuilt_as_it_was_keeps_its_point() {
    let replay = rebuilt(&[("Block", &[("top", WHOLE)]), ("Other", &[("far", LEFT)])]);
    assert_eq!(settle(&[stored(WHOLE, &[])], &replay), Ok(None));
}

#[test]
fn a_face_two_bodies_have_is_refused_with_both_names() {
    let replay = rebuilt(&[("Low", &[("top", WHOLE)]), ("High", &[("base", WHOLE)])]);
    let reason = settle(&[stored(WHOLE, &[])], &replay).unwrap_err();
    assert!(
        reason.contains("\"top\" of body \"Low\" and \"base\" of body \"High\""),
        "{reason}"
    );
}

#[test]
fn a_face_rebuilt_in_pieces_is_refused_with_two_of_them() {
    let replay = rebuilt(&[("Block", &[("a", LEFT), ("b", RIGHT)])]);
    let reason = settle(&[stored(WHOLE, &[])], &replay).unwrap_err();
    assert!(
        reason.contains("several pieces") && reason.contains("\"a\"") && reason.contains("\"b\""),
        "{reason}"
    );
}

#[test]
fn faces_rebuilt_as_one_are_deleted_by_one_point() {
    let replay = rebuilt(&[("Block", &[("top", WHOLE)])]);
    let picked = [stored(LEFT, &[]), stored(RIGHT, &[])];
    assert_eq!(settle(&picked, &replay), Ok(Some(vec![picked[0].point])));
    // Without the other part, the step would delete a face the source kept.
    let reason = settle(&picked[..1], &replay).unwrap_err();
    assert!(reason.contains("part of a larger one, \"top\""), "{reason}");
}

#[test]
fn a_face_inside_two_larger_ones_is_refused_with_both_names() {
    let wide = [0.0, 0.0, 20.0, 10.0];
    let replay = rebuilt(&[("Low", &[("top", WHOLE)]), ("High", &[("base", wide)])]);
    let reason = settle(&[stored(LEFT, &[])], &replay).unwrap_err();
    assert!(
        reason.contains("\"top\"") && reason.contains("\"base\""),
        "{reason}"
    );
}

#[test]
fn faces_that_fill_a_hole_are_no_pieces_of_the_face_around_it() {
    let plugs = [
        ("a", [4.0, 4.0, 5.0, 6.0]),
        ("b", [5.0, 4.0, 6.0, 6.0]),
    ];
    let face = stored(WHOLE, &[[4.0, 4.0, 6.0, 6.0]]);
    assert_eq!(settle(&[face], &rebuilt(&[("Block", &plugs)])), Ok(None));
}

#[test]
fn a_face_that_is_not_found_keeps_its_point() {
    let face = || stored(WHOLE, &[]);
    assert_eq!(settle(&[face()], &rebuilt(&[])), Ok(None));
    // One part of it alone proves neither a match nor a choice.
    let one = rebuilt(&[("Block", &[("a", LEFT)])]);
    assert_eq!(settle(&[face()], &one), Ok(None));
    // Two faces on another plane are no pieces of it.
    let mut lower = rebuilt(&[("Block", &[("a", LEFT), ("b", RIGHT)])]);
    for face in &mut lower.faces[0] {
        face.point[2] = 9.0;
    }
    assert_eq!(settle(&[face()], &lower), Ok(None));
}

/// A round wall of radius 2 from z = 0 to 8.
fn wall() -> (Picked, Vec<ReplayedEdge>, ReplayedFace) {
    let axis = [0.0, 0.0, 1.0];
    let rims = [0.0, 8.0];
    let face = Boundary {
        source_id: None,
        edges: rims
            .iter()
            .map(|z| Edge::Circle {
                start: [2.0, 0.0, *z],
                mid: [-2.0, 0.0, *z],
                center: [0.0, 0.0, *z],
                radius: 2.0,
                axis,
            })
            .collect(),
        area: 0.0,
    };
    let edges = rims
        .iter()
        .map(|z| ReplayedEdge {
            start: [2.0, 0.0, *z],
            end: [2.0, 0.0, *z],
            mid: [-2.0, 0.0, *z],
            length: TAU * 2.0,
            name: format!("wall|cap{z}"),
            index: None,
            circle: Some(ReplayedCircle {
                center: [0.0, 0.0, *z],
                axis,
                radius: 2.0,
                length: TAU * 2.0,
                whole: true,
            }),
        })
        .collect();
    let rebuilt = ReplayedFace {
        name: "wall".to_owned(),
        area: TAU * 2.0 * 8.0,
        normal: None,
        cylinder: Some(ReplayedCylinder {
            origin: [0.0; 3],
            axis,
            radius: 2.0,
        }),
        point: [2.0, 0.0, 0.0],
    };
    let picked = Picked {
        point: [-2.0, 0.0, 4.0],
        proof: proof(face),
    };
    assert!(picked.proof.is_some());
    (picked, edges, rebuilt)
}

#[test]
fn a_whole_cylinder_is_looked_for_too() {
    let (picked, edges, face) = wall();
    let picked = [picked];
    let mut replay = Replay {
        bodies: vec![("Pin".to_owned(), edges.clone())],
        faces: vec![vec![face.clone()]],
    };
    assert_eq!(settle(&picked, &replay), Ok(None));
    // A sleeve around the pin has the same wall.
    replay.bodies.push(("Sleeve".to_owned(), edges));
    replay.faces.push(vec![face]);
    let reason = settle(&picked, &replay).unwrap_err();
    assert!(
        reason.contains("\"Pin\"") && reason.contains("\"Sleeve\""),
        "{reason}"
    );
}
