use serde_json::{json, Value};

use super::{toward, Solid, V3};

fn xyz([x, y, z]: V3) -> Value {
    json!({"x": x, "y": y, "z": z})
}

/// A flat face through `origin` whose outline runs through `corners`. The first edge is an arc
/// of the circle `arc`, where one is given.
fn flat(origin: V3, normal: V3, corners: &[V3], arc: Option<(V3, f64)>) -> Value {
    let count = corners.len();
    let keys: Vec<String> = (0..count).map(|k| k.to_string()).collect();
    let curve = |k: usize| match arc {
        Some((center, radius)) if k == 0 => {
            json!({"kind": "circle", "center": xyz(center), "radius": radius})
        }
        _ => json!({"kind": "line"}),
    };
    json!({
        "faces": [{"id": "f", "surface": "s", "loops": {"kind": "unspecified", "loops": ["l"]}}],
        "surfaces": [{"id": "s", "geometry": {"kind": "solved", "value":
            {"kind": "plane", "origin": xyz(origin), "normal": xyz(normal)}}}],
        "loops": [{"id": "l", "boundary": {"kind": "ring", "coedges": keys}}],
        "coedges": keys.iter().map(|k| json!({"id": k, "edge": k, "sense": "forward"})).collect::<Vec<_>>(),
        "edges": keys.iter().enumerate().map(|(k, key)| json!({"id": key, "carrier": {"curve": key},
            "ends": {"start": key, "end": keys[(k + 1) % count]}})).collect::<Vec<_>>(),
        "curves": (0..count).map(|k| json!({"id": keys[k],
            "geometry": {"kind": "solved", "value": curve(k)}})).collect::<Vec<_>>(),
        "vertices": keys.iter().map(|k| json!({"id": k, "point": k})).collect::<Vec<_>>(),
        "points": (0..count).map(|k| json!({"id": keys[k], "position": xyz(corners[k])})).collect::<Vec<_>>(),
    })
}

/// Whether a rib along x at y = 0 is proven to fill the side y < 0 of a solid with one face.
fn fills_down(solid: &Value) -> bool {
    along(&[[0.0; 3], [10.0, 0.0, 0.0]], solid)
}

fn along(points: &[V3], solid: &Value) -> bool {
    toward(
        points,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        [0.0, -1.0, 0.0],
        &Solid::new(solid),
    )
    .is_ok()
}

const UP: V3 = [0.0, 1.0, 0.0];

/// A square of side 20 around the rib's middle at height `y`, moved by `x`.
fn square(x: f64, y: f64) -> [V3; 4] {
    [
        [x - 5.0, y, -10.0],
        [x + 15.0, y, -10.0],
        [x + 15.0, y, 10.0],
        [x - 5.0, y, 10.0],
    ]
}

#[test]
fn material_on_the_other_side_of_the_whole_rib_leaves_its_side_unproven() {
    assert!(fills_down(&flat(
        [0.0, -5.0, 0.0],
        UP,
        &square(0.0, -5.0),
        None
    )));
    assert!(!fills_down(&flat(
        [0.0, 5.0, 0.0],
        UP,
        &square(0.0, 5.0),
        None
    )));
    // A face above only a part of the rib leaves the rest of it clear.
    assert!(fills_down(&flat(
        [0.0, 5.0, 0.0],
        UP,
        &square(10.0, 5.0),
        None
    )));
}

/// The rays are spread along the whole chain, not along each line: a short line beside the face
/// is no proof, because SolidCraft may try no ray there.
#[test]
fn a_short_clear_line_does_not_prove_the_side() {
    let above = |x: f64| flat([0.0, 5.0, 0.0], UP, &square(x, 5.0), None);
    let chain = |x: f64| [[0.0; 3], [x, 0.0, 0.0], [10.0, 0.0, 0.0]];
    // The face ends at x = 9.5, where the second line starts.
    assert!(!along(&chain(9.5), &above(-5.5)));
    // It ends at x = 6: the last 4 mm of 10 are clear, in one line or in two.
    assert!(along(&chain(6.0), &above(-9.0)));
    assert!(along(&chain(8.0), &above(-9.0)));
}

#[test]
fn a_face_with_a_round_edge_covers_its_full_circle_at_most() {
    let arc = |x: f64| Some(([x, 5.0, -10.0], 10.0));
    let beside = flat([0.0, 5.0, 0.0], UP, &square(100.0, 5.0), arc(105.0));
    assert!(fills_down(&beside));
    let above = flat([0.0, 5.0, 0.0], UP, &square(0.0, 5.0), arc(5.0));
    assert!(!fills_down(&above));
}

#[test]
fn a_face_of_an_unknown_shape_or_no_face_leaves_the_side_unproven() {
    let mut solid = flat([0.0, 5.0, 0.0], UP, &square(100.0, 5.0), None);
    solid["surfaces"][0]["geometry"]["value"]["kind"] = json!("nurbs");
    assert!(!fills_down(&solid));
    assert!(!fills_down(&json!({"faces": []})));
}
