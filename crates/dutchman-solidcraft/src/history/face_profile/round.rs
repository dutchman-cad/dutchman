//! A point inside a band of a cylinder or a cone whose sides need not be lines or arcs, such as
//! the face a chamfer or a fillet leaves beside an edge it runs into.
//!
//! The band has two circular arcs, or two full circles, about the surface's axis, and two sides
//! that each run from one of them to the other. The point lies halfway between the circles, at
//! the middle angle of the shorter arc. It is refused when a side comes near that angle.

use std::f64::consts::PI;

use serde_json::Value;

use super::{add, cross, dot, norm, scale, sub, unit, v3, NEAR, V3};

/// A circle or an arc of one about the axis.
struct Rim {
    height: f64,
    radius: f64,
    /// The angle of its middle, and how far it reaches to each side of it.
    middle: f64,
    half: f64,
    closed: bool,
}

/// The difference of two angles, between 0 and half a turn.
fn apart(a: f64, b: f64) -> f64 {
    let turn = (a - b).rem_euclid(2.0 * PI);
    turn.min(2.0 * PI - turn)
}

/// A point inside the face `id` of the input state `state`, or `None` when the face is not such a
/// band.
pub(super) fn point(state: &Value, id: &str) -> Option<V3> {
    let surface = state
        .get("face_geometry")?
        .as_array()?
        .iter()
        .find(|row| row.get("face").and_then(Value::as_str) == Some(id))?
        .get("surface")?;
    if !matches!(surface.get("kind")?.as_str()?, "cylinder" | "cone") {
        return None;
    }
    let origin = v3(surface.get("origin"))?;
    let axis = unit(v3(surface.get("axis"))?)?;
    let height = |p: V3| dot(sub(p, origin), axis);
    let radial = |p: V3| sub(sub(p, origin), scale(axis, height(p)));
    let mut edges = Vec::new();
    for row in state.get("edge_geometry")?.as_array()? {
        let on_face = row
            .get("faces")
            .and_then(Value::as_array)
            .is_some_and(|faces| faces.iter().any(|face| face.as_str() == Some(id)));
        if on_face {
            edges.push([
                v3(row.get("start"))?,
                v3(row.get("interior"))?,
                v3(row.get("end"))?,
            ]);
        }
    }
    let size = edges
        .iter()
        .flatten()
        .map(|p| norm(radial(*p)))
        .fold(1.0, f64::max);
    let near = NEAR * size;
    let level = |[start, mid, end]: &[V3; 3]| {
        [start, end].into_iter().all(|p| {
            (height(*p) - height(*mid)).abs() <= near
                && (norm(radial(*p)) - norm(radial(*mid))).abs() <= near
        })
    };
    let (rims, sides): (Vec<_>, Vec<_>) = edges.iter().partition(|edge| level(edge));
    let [first, second] = rims.as_slice() else {
        return None;
    };
    // Angles are measured from the middle of the first arc.
    let u = unit(radial(first[1]))?;
    let w = cross(axis, u);
    let angle = |p: V3| {
        let r = radial(p);
        dot(r, w).atan2(dot(r, u))
    };
    let rim = |[start, mid, end]: &[V3; 3]| {
        let closed = norm(sub(*start, *end)) <= near;
        let middle = angle(*mid);
        let half = if closed {
            PI
        } else {
            apart(angle(*start), middle)
        };
        // The stored interior point of an arc is its middle.
        (closed || (apart(angle(*end), middle) - half).abs() <= 1e-6).then(|| Rim {
            height: height(*mid),
            radius: norm(radial(*mid)),
            middle,
            half,
            closed,
        })
    };
    let (first, second) = (rim(first)?, rim(second)?);
    let rise = second.height - first.height;
    if rise.abs() <= near || first.radius <= near || second.radius <= near {
        return None;
    }
    // Every stored point lies on the one surface the two circles span.
    let radius_at =
        |h: f64| first.radius + (second.radius - first.radius) * (h - first.height) / rise;
    if edges
        .iter()
        .flatten()
        .any(|p| (norm(radial(*p)) - radius_at(height(*p))).abs() > near)
    {
        return None;
    }
    let (narrow, wide) = if first.half <= second.half {
        (&first, &second)
    } else {
        (&second, &first)
    };
    let theta = match sides.as_slice() {
        [] if first.closed && second.closed => narrow.middle,
        // Each side runs from one circle to the other, so no side bounds a hole.
        [one, other]
            if [one, other].into_iter().all(|[start, _, end]| {
                let (a, b) = (height(*start), height(*end));
                [(a, b), (b, a)].into_iter().any(|(a, b)| {
                    (a - first.height).abs() <= near && (b - second.height).abs() <= near
                })
            }) =>
        {
            // Full circles have their seam in the sides: take the angle opposite it.
            let theta = if narrow.closed {
                angle(one[1]) + PI
            } else {
                narrow.middle
            };
            let clear = if narrow.closed {
                PI / 2.0
            } else {
                narrow.half / 2.0
            };
            if one
                .iter()
                .chain(other.iter())
                .any(|p| apart(angle(*p), theta) < clear)
            {
                return None;
            }
            theta
        }
        _ => return None,
    };
    if !wide.closed && apart(theta, wide.middle) > wide.half - narrow.half / 2.0 + 1e-9 {
        return None;
    }
    let h = (first.height + second.height) / 2.0;
    let spoke = add(scale(u, theta.cos()), scale(w, theta.sin()));
    Some(add(
        add(origin, scale(axis, h)),
        scale(spoke, (first.radius + second.radius) / 2.0),
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use serde_json::json;

    use super::*;

    /// A quarter of a cone about Z, radius 3 at height 0 and 2 at height 1, between two straight
    /// sides.
    fn band() -> Value {
        let p = |r: f64, degrees: f64, z: f64| {
            let t = degrees.to_radians();
            json!({"x": r * t.cos(), "y": r * t.sin(), "z": z})
        };
        let edge = |name: &str, a: Value, b: Value, c: Value| json!({"edge": name, "faces": ["band"], "start": a, "interior": b, "end": c});
        json!({"face_geometry": [{"face": "band", "surface": {"kind": "cone",
                "origin": {"x": 0.0, "y": 0.0, "z": 0.0}, "axis": {"x": 0.0, "y": 0.0, "z": 1.0}}}],
            "edge_geometry": [
                edge("low", p(3.0, 0.0, 0.0), p(3.0, 45.0, 0.0), p(3.0, 90.0, 0.0)),
                edge("high", p(2.0, 0.0, 1.0), p(2.0, 45.0, 1.0), p(2.0, 90.0, 1.0)),
                edge("a", p(3.0, 0.0, 0.0), p(2.5, 0.0, 0.5), p(2.0, 0.0, 1.0)),
                edge("b", p(3.0, 90.0, 0.0), p(2.5, 90.0, 0.5), p(2.0, 90.0, 1.0))]})
    }

    #[test]
    fn the_point_is_halfway_up_the_band_at_the_middle_of_its_arcs() {
        let p = point(&band(), "band").unwrap();
        let t = 45.0_f64.to_radians();
        for (got, want) in p.into_iter().zip([2.5 * t.cos(), 2.5 * t.sin(), 0.5]) {
            assert!((got - want).abs() < 1e-9, "{p:?}");
        }
    }

    #[test]
    fn another_surface_a_side_through_the_middle_and_a_missing_side_are_refused() {
        let mut torus = band();
        torus["face_geometry"][0]["surface"]["kind"] = json!("torus");
        assert!(point(&torus, "band").is_none());
        let mut across = band();
        let t = 45.0_f64.to_radians();
        across["edge_geometry"][2]["interior"] =
            json!({"x": 2.5 * t.cos(), "y": 2.5 * t.sin(), "z": 0.5});
        assert!(point(&across, "band").is_none());
        let mut open = band();
        open["edge_geometry"].as_array_mut().unwrap().pop();
        assert!(point(&open, "band").is_none());
    }
}
