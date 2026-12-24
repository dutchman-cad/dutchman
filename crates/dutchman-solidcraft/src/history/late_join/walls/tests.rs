#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

/// A flat rectangle with the corners `at`, in turn, that faces along `normal`.
fn flat(name: &str, normal: [f64; 3], at: [[f64; 3]; 4]) -> (ReplayedFace, Vec<ReplayedEdge>) {
    let edges: Vec<ReplayedEdge> = (0..4)
        .map(|i| {
            let (start, end) = (at[i], at[(i + 1) % 4]);
            ReplayedEdge {
                start,
                end,
                mid: std::array::from_fn(|k| (start[k] + end[k]) * 0.5),
                length: dot(minus(end, start), minus(end, start)).sqrt(),
                name: name.to_owned(),
                index: None,
                circle: None,
                trace: Vec::new(),
            }
        })
        .collect();
    let face = ReplayedFace {
        name: name.to_owned(),
        area: edges[0].length * edges[1].length,
        normal: Some(normal),
        cylinder: None,
        point: at[0],
    };
    (face, edges)
}

/// The six faces of the block from `low` to `high`, named `name` and a number: bottom, top,
/// front, back, left, right.
fn block(name: &str, low: [f64; 3], high: [f64; 3]) -> Vec<(ReplayedFace, Vec<ReplayedEdge>)> {
    let [a, b, c] = low;
    let [x, y, z] = high;
    let faces = [
        (
            [0.0, 0.0, -1.0],
            [[a, b, c], [a, y, c], [x, y, c], [x, b, c]],
        ),
        (
            [0.0, 0.0, 1.0],
            [[a, b, z], [x, b, z], [x, y, z], [a, y, z]],
        ),
        (
            [0.0, -1.0, 0.0],
            [[a, b, c], [x, b, c], [x, b, z], [a, b, z]],
        ),
        (
            [0.0, 1.0, 0.0],
            [[a, y, c], [a, y, z], [x, y, z], [x, y, c]],
        ),
        (
            [-1.0, 0.0, 0.0],
            [[a, b, c], [a, b, z], [a, y, z], [a, y, c]],
        ),
        (
            [1.0, 0.0, 0.0],
            [[x, b, c], [x, y, c], [x, y, z], [x, b, z]],
        ),
    ];
    faces
        .into_iter()
        .enumerate()
        .map(|(i, (normal, at))| flat(&format!("{name}{i}"), normal, at))
        .collect()
}

fn body(faces: Vec<(ReplayedFace, Vec<ReplayedEdge>)>) -> Replay {
    let (faces, edges): (Vec<_>, Vec<_>) = faces.into_iter().unzip();
    Replay {
        bodies: vec![("Body".to_owned(), edges.concat())],
        faces: vec![faces],
    }
}

/// A block 10 long.
fn before() -> Replay {
    body(block("a", [0.0; 3], [10.0, 10.0, 10.0]))
}

/// The block after a join made it `long`.
fn grown(long: f64) -> Replay {
    body(block("b", [0.0; 3], [long, 10.0, 10.0]))
}

#[test]
fn the_finished_body_that_has_every_new_face_proves_the_join() {
    assert_eq!(check(&before(), &grown(15.0), &grown(15.0)), Ok(()));
}

#[test]
fn a_wrong_closing_is_refused() {
    let why = check(&before(), &grown(15.0), &grown(12.0)).unwrap_err();
    assert!(why.contains("does not have 5 of the 5 faces"), "{why}");
}

#[test]
fn a_hole_inside_the_region_is_refused() {
    // The join filled a hole that the finished body still has.
    let hole = flat(
        "h",
        [1.0, 0.0, 0.0],
        [
            [4.0, 4.0, 4.0],
            [4.0, 6.0, 4.0],
            [4.0, 6.0, 6.0],
            [4.0, 4.0, 6.0],
        ],
    );
    let mut holed = block("a", [0.0; 3], [10.0, 10.0, 10.0]);
    holed.push(hole.clone());
    let mut finished = block("b", [0.0; 3], [15.0, 10.0, 10.0]);
    finished.push(hole);
    let why = check(&body(holed), &grown(15.0), &body(finished)).unwrap_err();
    assert!(why.contains("still has a face"), "{why}");
}

#[test]
fn a_face_that_a_later_cut_changed_leaves_the_join_unproven() {
    let mut cut = block("b", [0.0; 3], [15.0, 10.0, 10.0]);
    cut[1] = flat(
        "b1",
        [0.0, 0.0, 1.0],
        [
            [0.0, 0.0, 10.0],
            [14.0, 0.0, 10.0],
            [14.0, 10.0, 10.0],
            [0.0, 10.0, 10.0],
        ],
    );
    let why = check(&before(), &grown(15.0), &body(cut)).unwrap_err();
    assert!(why.contains("does not have 1 of the 5 faces"), "{why}");
}

#[test]
fn a_new_face_that_faces_the_other_way_is_refused() {
    let mut turned = block("b", [0.0; 3], [15.0, 10.0, 10.0]);
    turned[5].0.normal = Some([-1.0, 0.0, 0.0]);
    assert!(check(&before(), &grown(15.0), &body(turned)).is_err());
}

#[test]
fn a_join_that_leaves_a_second_body_is_refused() {
    let mut after = before();
    after.bodies.push(("Other".to_owned(), Vec::new()));
    after.faces.push(Vec::new());
    assert!(check(&before(), &after, &grown(15.0)).is_err());
}
