//! A point inside a part of a sphere that one loop of three or more arcs bounds: the corner
//! where rounds meet.
//!
//! The point lies from the center toward the middles of the arcs. The loop is laid out flat as
//! seen from the point opposite it, which keeps the inside of the loop inside, and has to go
//! around the point. The direction of the loop has to show that the face is on that side of it,
//! not the rest of the sphere.

use serde_json::Value;

use super::super::{inside, loops, number, signed_angle, Edge};
use super::{add, cross, dot, norm, scale, sub, unit, v3, Run, NEAR, V3};

/// How many pieces an arc is laid out in.
const STEPS: u32 = 64;
/// The least distance, in millimeters, of the point from the arcs, as for a flat face.
const CLEAR: f64 = 1e-3;
/// How near, of 2, the loop may come to the point opposite the picked one.
const OPPOSITE: f64 = 1e-2;

pub(super) fn point(face: &Value, runs: &[Run]) -> Option<V3> {
    let surface = face.get("surface")?;
    let center = v3(surface.get("center"))?;
    let signed = number(surface.get("radius"))?;
    let radius = signed.abs();
    let near = NEAR * radius.max(1.0);
    if runs.len() < 3
        || radius <= near
        || runs
            .iter()
            .flat_map(|run| run.at)
            .any(|p| (norm(sub(p, center)) - radius).abs() > near)
    {
        return None;
    }
    let edges = runs
        .iter()
        .map(|run| run.round().filter(|edge| matches!(edge, Edge::Arc { .. })))
        .collect::<Option<Vec<Edge>>>()?;
    // A second loop would be a hole.
    let rings = loops(&edges).ok()?;
    let [ring] = rings.as_slice() else {
        return None;
    };
    // Whether the face's own loop runs the way `ring` is listed, the same for every arc.
    let mut along = None;
    for (index, ahead) in ring {
        let run = runs.get(*index)?;
        run.travel()?;
        let same = run.along? == *ahead;
        if *along.get_or_insert(same) != same {
            return None;
        }
    }
    let toward = unit(
        runs.iter()
            .map(|run| sub(run.at[1], center))
            .fold([0.0; 3], add),
    )?;
    let pick = add(center, scale(toward, radius));

    let helper = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .into_iter()
        .min_by(|a, b| dot(*a, toward).abs().total_cmp(&dot(*b, toward).abs()))?;
    let x = unit(cross(helper, toward))?;
    let y = cross(toward, x);
    let mut flat = Vec::new();
    for (index, ahead) in ring {
        let Edge::Arc {
            start,
            mid,
            end,
            center: middle,
            radius: size,
            axis,
        } = edges.get(*index)?
        else {
            return None;
        };
        let [a, b, c] = [start, mid, end].map(|p| sub(*p, *middle));
        let sweep = signed_angle(a, b, *axis) + signed_angle(b, c, *axis);
        if sweep <= 0.0 {
            return None;
        }
        // No point of the arc is farther than this from one of the points laid out.
        let reach = size * sweep / f64::from(STEPS) / 2.0;
        for step in 0..STEPS {
            let part = f64::from(step) / f64::from(STEPS);
            let t = sweep * if *ahead { part } else { 1.0 - part };
            let p = add(
                *middle,
                add(scale(a, t.cos()), scale(cross(*axis, a), t.sin())),
            );
            if norm(sub(p, pick)) - reach <= CLEAR {
                return None;
            }
            let spoke = scale(sub(p, center), 1.0 / radius);
            let depth = 1.0 + dot(spoke, toward);
            if depth <= OPPOSITE {
                return None;
            }
            flat.push([dot(spoke, x) / depth, dot(spoke, y) / depth]);
        }
    }
    if !inside(&flat, [0.0; 2]) {
        return None;
    }
    let twice: f64 = flat
        .iter()
        .zip(flat.iter().cycle().skip(1))
        .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
        .sum();
    // From outside the sphere, the face's loop runs counterclockwise where the face looks out.
    let counterclockwise = (twice > 0.0) == along?;
    let outward = (signed > 0.0) != face.get("reversed")?.as_bool()?;
    (counterclockwise == outward).then_some(pick)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use dutchman_core::design_history::states::FaceEdges;
    use serde_json::json;

    use super::*;
    use crate::history::face_profile::round;

    fn xyz([x, y, z]: V3) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    /// The arc of the sphere of radius 2 about the origin from `start` to `end`, about `center`.
    fn arc(name: &str, start: V3, end: V3, center: V3) -> Value {
        let (a, b) = (sub(start, center), sub(end, center));
        let mid = add(center, scale(unit(add(a, b)).unwrap(), norm(a)));
        json!({"edge": name, "faces": ["ball"], "curve_kind": "circle", "start": xyz(start),
            "interior": xyz(mid), "end": xyz(end), "tangent": xyz(unit(sub(end, start)).unwrap())})
    }

    const X: V3 = [2.0, 0.0, 0.0];
    const Y: V3 = [0.0, 2.0, 0.0];
    const Z: V3 = [0.0, 0.0, 2.0];
    const O: V3 = [0.0; 3];

    /// An eighth of the sphere: three quarter circles, listed around it.
    fn eighth() -> Vec<Value> {
        vec![arc("xy", X, Y, O), arc("yz", Y, Z, O), arc("zx", Z, X, O)]
    }

    fn state(edges: Vec<Value>) -> Value {
        json!({"face_geometry": [{"face": "ball", "reversed": false, "surface": {
                "kind": "sphere", "center": xyz(O), "axis": xyz([0.0, 0.0, 1.0]),
                "ref_direction": xyz([1.0, 0.0, 0.0]), "radius": 2.0}}],
            "edge_geometry": edges})
    }

    fn picked(state: &Value, along: bool) -> Option<V3> {
        let bounds: FaceEdges = state["edge_geometry"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| (row["edge"].as_str().unwrap().to_owned(), Some(along)))
            .collect();
        round::point(state, "ball", &bounds)
    }

    fn assert_near(got: Option<V3>, want: V3) {
        let got = got.unwrap();
        assert!(norm(sub(got, want)) < 1e-9, "{got:?} {want:?}");
    }

    #[test]
    fn a_corner_of_three_arcs_is_picked_at_its_middle() {
        // As far along X as along Y and Z: 2 / sqrt(3) each.
        let third = 2.0 / 3.0_f64.sqrt();
        assert_near(picked(&state(eighth()), true), [third; 3]);
        // The hollow corner of a pocket looks toward the center, so its loop turns around.
        let mut hollow = state(eighth());
        hollow["face_geometry"][0]["reversed"] = json!(true);
        assert_near(picked(&hollow, false), [third; 3]);
        assert!(picked(&hollow, true).is_none());
    }

    #[test]
    fn four_arcs_of_smaller_circles_bound_a_part_too() {
        // The part around Z between the planes x, y = 1 and -1: its corners are at height
        // sqrt(2), and each arc's circle has its center 1 mm from the sphere's.
        let h = 2.0_f64.sqrt();
        let [a, b, c, d] = [
            [1.0, -1.0, h],
            [1.0, 1.0, h],
            [-1.0, 1.0, h],
            [-1.0, -1.0, h],
        ];
        let patch = state(vec![
            arc("ab", a, b, [1.0, 0.0, 0.0]),
            arc("bc", b, c, [0.0, 1.0, 0.0]),
            arc("cd", c, d, [-1.0, 0.0, 0.0]),
            arc("da", d, a, [0.0, -1.0, 0.0]),
        ]);
        assert_near(picked(&patch, true), Z);
    }

    #[test]
    fn the_rest_of_the_sphere_is_refused() {
        assert!(picked(&state(eighth()), false).is_none());
    }

    #[test]
    fn a_hole_is_refused() {
        // A small triangle of arcs of great circles around the middle of the eighth.
        let on = |p: V3| scale(unit(p).unwrap(), 2.0);
        let (a, b, c) = (
            on([3.0, 2.0, 2.0]),
            on([2.0, 3.0, 2.0]),
            on([2.0, 2.0, 3.0]),
        );
        let mut edges = eighth();
        edges.extend([arc("ba", b, a, O), arc("cb", c, b, O), arc("ac", a, c, O)]);
        assert!(picked(&state(edges), true).is_none());
    }

    #[test]
    fn an_edge_that_is_no_arc_and_a_loop_of_two_are_refused() {
        let mut edges = eighth();
        edges[1]["curve_kind"] = json!("nurbs");
        assert!(picked(&state(edges), true).is_none());
        // Two half circles from Z to its opposite bound a quarter of the sphere.
        let half = |name: &str, start: V3, mid: V3, end: V3| {
            json!({"edge": name, "faces": ["ball"], "curve_kind": "circle", "start": xyz(start),
                "interior": xyz(mid), "end": xyz(end),
                "tangent": xyz(unit(sub(end, start)).unwrap())})
        };
        let down = [0.0, 0.0, -2.0];
        let lune = state(vec![half("x", Z, X, down), half("y", down, Y, Z)]);
        assert!(picked(&lune, true).is_none());
    }

    #[test]
    fn an_edge_the_face_uses_twice_is_refused() {
        let ball = state(eighth());
        let mut bounds: FaceEdges = ["xy", "yz", "zx"]
            .map(|edge| (edge.to_owned(), Some(true)))
            .into();
        bounds.insert("yz".to_owned(), None);
        assert!(round::point(&ball, "ball", &bounds).is_none());
    }
}
