//! A point inside a round face whose boundary is more than the lines and arcs of a cylinder,
//! such as the face a chamfer or a fillet leaves beside an edge it runs into.
//!
//! A band of a cylinder or a cone has two circular arcs, or two full circles, about the surface's
//! axis, and two sides that each run from an end of one to an end of the other; two full circles
//! may instead share one seam. The point lies halfway between the circles, at the middle angle of
//! the shorter arc. It is refused when a side comes near that angle.
//!
//! A band of a torus is the same around its axis ([`torus`]), and a part of a sphere lies inside
//! one loop of arcs ([`sphere`]). Any face is refused when an edge of it has no row.

use std::f64::consts::PI;

use dutchman_core::design_history::states::FaceEdges;
use serde_json::Value;

use super::{add, cross, dot, norm, scale, sub, unit, v3, NEAR, V3};

mod sphere;
mod torus;

/// One edge of the face.
struct Run<'a> {
    row: &'a Value,
    /// Its start, middle, and end.
    at: [V3; 3],
    /// Whether the face's loop runs it the way of its curve, where it uses it once.
    along: Option<bool>,
}

impl Run<'_> {
    /// The direction in which the face's loop passes the middle of the edge. The edge's own
    /// direction must run from its start to its end.
    fn travel(&self) -> Option<V3> {
        let tangent = unit(v3(self.row.get("tangent"))?)?;
        let [start, _, end] = self.at;
        let chord = sub(end, start);
        if norm(chord) > NEAR && dot(chord, tangent) <= 0.0 {
            return None;
        }
        Some(scale(tangent, if self.along? { 1.0 } else { -1.0 }))
    }

    /// The edge as an arc or a full circle, when its curve is a circle.
    fn round(&self) -> Option<super::Edge> {
        if self.row.get("curve_kind")?.as_str()? != "circle" {
            return None;
        }
        super::edge(self.row)
            .ok()
            .filter(|edge| !matches!(edge, super::Edge::Line { .. }))
    }
}

/// The axis of a round surface.
struct Axis {
    origin: V3,
    along: V3,
}

impl Axis {
    fn height(&self, p: V3) -> f64 {
        dot(sub(p, self.origin), self.along)
    }

    /// From the axis to `p`, square to it.
    fn radial(&self, p: V3) -> V3 {
        sub(sub(p, self.origin), scale(self.along, self.height(p)))
    }
}

/// A circle or an arc of one about the axis.
struct Rim {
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

/// A point inside the face `id` of the input state `state`, which `bounds` are all the edges
/// of, or `None` when the face is none of the kinds above.
pub(super) fn point(state: &Value, id: &str, bounds: &FaceEdges) -> Option<V3> {
    let face = state
        .get("face_geometry")?
        .as_array()?
        .iter()
        .find(|row| row.get("face").and_then(Value::as_str) == Some(id))?;
    let mut read = FaceEdges::new();
    let mut runs = Vec::new();
    for row in state.get("edge_geometry")?.as_array()? {
        let on_face = row
            .get("faces")
            .and_then(Value::as_array)
            .is_some_and(|faces| faces.iter().any(|face| face.as_str() == Some(id)));
        if on_face {
            let name = row.get("edge")?.as_str()?;
            let along = *bounds.get(name)?;
            read.insert(name.to_owned(), along);
            runs.push(Run {
                row,
                at: [
                    v3(row.get("start"))?,
                    v3(row.get("interior"))?,
                    v3(row.get("end"))?,
                ],
                along,
            });
        }
    }
    // An edge without a row could bound a hole the point falls in.
    if read.len() != bounds.len() || runs.len() != bounds.len() {
        return None;
    }
    match face.pointer("/surface/kind")?.as_str()? {
        "cylinder" | "cone" => straight(face.get("surface")?, &runs),
        "sphere" => sphere::point(face, &runs),
        "torus" => torus::point(face, &runs),
        _ => None,
    }
}

/// A point inside a band of a cylinder or a cone.
fn straight(surface: &Value, runs: &[Run]) -> Option<V3> {
    let axis = Axis {
        origin: v3(surface.get("origin"))?,
        along: unit(v3(surface.get("axis"))?)?,
    };
    let radius = |p: V3| norm(axis.radial(p));
    let size = runs
        .iter()
        .flat_map(|run| run.at)
        .map(radius)
        .fold(1.0, f64::max);
    let near = NEAR * size;
    let level = |[start, mid, end]: &[V3; 3]| {
        [start, end].into_iter().all(|p| {
            (axis.height(*p) - axis.height(*mid)).abs() <= near
                && (radius(*p) - radius(*mid)).abs() <= near
        })
    };
    let (rims, sides): (Vec<&[V3; 3]>, Vec<&[V3; 3]>) =
        runs.iter().map(|run| &run.at).partition(|run| level(run));
    let [low, high] = rims.as_slice() else {
        return None;
    };
    let (from, to) = (axis.height(low[1]), axis.height(high[1]));
    let (narrow, wide) = (radius(low[1]), radius(high[1]));
    if (to - from).abs() <= near || narrow <= near || wide <= near {
        return None;
    }
    // Every stored point lies on the one surface the two circles span.
    let radius_at = |h: f64| narrow + (wide - narrow) * (h - from) / (to - from);
    if runs
        .iter()
        .flat_map(|run| run.at)
        .any(|p| (radius(p) - radius_at(axis.height(p))).abs() > near)
    {
        return None;
    }
    let spoke = spoke(&axis, [low, high], &sides, near)?;
    Some(add(
        add(axis.origin, scale(axis.along, (from + to) / 2.0)),
        scale(spoke, (narrow + wide) / 2.0),
    ))
}

/// The direction from the axis to a point between two circles about it, or arcs of them, that is
/// clear of the sides joining them.
fn spoke(axis: &Axis, [low, high]: [&[V3; 3]; 2], sides: &[&[V3; 3]], near: f64) -> Option<V3> {
    // Angles are measured from the middle of the first arc.
    let u = unit(axis.radial(low[1]))?;
    let w = cross(axis.along, u);
    let angle = |p: V3| {
        let r = axis.radial(p);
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
        (closed || (apart(angle(*end), middle) - half).abs() <= 1e-6).then_some(Rim {
            middle,
            half,
            closed,
        })
    };
    let (first, second) = (rim(low)?, rim(high)?);
    let (narrow, wide) = if first.half <= second.half {
        (&first, &second)
    } else {
        (&second, &first)
    };
    // Which end of each circle a side runs between, told by place, so by angle and height.
    let end_of = |rim: &[V3; 3], p: V3| {
        [rim[0], rim[2]]
            .iter()
            .position(|end| norm(sub(*end, p)) <= near)
    };
    let joins = |[start, _, end]: &[V3; 3]| {
        [(*start, *end), (*end, *start)]
            .into_iter()
            .find_map(|(a, b)| Some((end_of(low, a)?, end_of(high, b)?)))
    };
    let clear_of = |sides: &[&[V3; 3]], theta: f64, clear: f64| {
        sides
            .iter()
            .flat_map(|side| side.iter())
            .all(|p| apart(angle(*p), theta) >= clear)
    };
    let theta = match sides {
        [] if first.closed && second.closed => narrow.middle,
        // The seam of two full circles: take the angle opposite it.
        [seam] if first.closed && second.closed => {
            joins(seam)?;
            let theta = angle(seam[1]) + PI;
            clear_of(&[*seam], theta, PI / 2.0).then_some(theta)?
        }
        // Each side joins its own ends of the two arcs, so no side bounds a hole.
        [one, other] if !first.closed && !second.closed => {
            let ((a, b), (c, d)) = (joins(one)?, joins(other)?);
            let theta = narrow.middle;
            (a != c && b != d && clear_of(&[*one, *other], theta, narrow.half / 2.0))
                .then_some(theta)?
        }
        _ => return None,
    };
    if !wide.closed && apart(theta, wide.middle) > wide.half - narrow.half / 2.0 + 1e-9 {
        return None;
    }
    Some(add(scale(u, theta.cos()), scale(w, theta.sin())))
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

    fn bounds(edges: &[&str]) -> FaceEdges {
        edges
            .iter()
            .map(|edge| ((*edge).to_owned(), Some(true)))
            .collect()
    }

    const BAND: [&str; 4] = ["low", "high", "a", "b"];

    #[test]
    fn the_point_is_halfway_up_the_band_at_the_middle_of_its_arcs() {
        let p = point(&band(), "band", &bounds(&BAND)).unwrap();
        let t = 45.0_f64.to_radians();
        for (got, want) in p.into_iter().zip([2.5 * t.cos(), 2.5 * t.sin(), 0.5]) {
            assert!((got - want).abs() < 1e-9, "{p:?}");
        }
    }

    #[test]
    fn another_surface_a_side_through_the_middle_and_a_missing_side_are_refused() {
        let mut torus = band();
        torus["face_geometry"][0]["surface"]["kind"] = json!("torus");
        assert!(point(&torus, "band", &bounds(&BAND)).is_none());
        let mut across = band();
        let t = 45.0_f64.to_radians();
        across["edge_geometry"][2]["interior"] =
            json!({"x": 2.5 * t.cos(), "y": 2.5 * t.sin(), "z": 0.5});
        assert!(point(&across, "band", &bounds(&BAND)).is_none());
        let mut open = band();
        open["edge_geometry"].as_array_mut().unwrap().pop();
        assert!(point(&open, "band", &bounds(&BAND)).is_none());
    }

    #[test]
    fn an_edge_without_a_row_is_refused() {
        let holed = bounds(&["low", "high", "a", "b", "hole"]);
        assert!(point(&band(), "band", &holed).is_none());
    }

    #[test]
    fn a_side_that_ends_away_from_the_end_of_an_arc_is_refused() {
        // The side stays on the cone and reaches both heights, ten degrees into the upper arc.
        let mut short = band();
        let p = |r: f64, degrees: f64, z: f64| {
            let t = degrees.to_radians();
            json!({"x": r * t.cos(), "y": r * t.sin(), "z": z})
        };
        short["edge_geometry"][2]["interior"] = p(2.5, 5.0, 0.5);
        short["edge_geometry"][2]["end"] = p(2.0, 10.0, 1.0);
        assert!(point(&short, "band", &bounds(&BAND)).is_none());
    }

    #[test]
    fn a_band_between_full_circles_is_picked_opposite_its_seam() {
        let p = |r: f64, degrees: f64, z: f64| {
            let t = degrees.to_radians();
            json!({"x": r * t.cos(), "y": r * t.sin(), "z": z})
        };
        let mut full = band();
        let edges = full["edge_geometry"].as_array_mut().unwrap();
        edges.pop();
        for (row, (radius, height)) in edges.iter_mut().zip([(3.0, 0.0), (2.0, 1.0)]) {
            row["interior"] = p(radius, 180.0, height);
            row["end"] = row["start"].clone();
        }
        let got = point(&full, "band", &bounds(&["low", "high", "a"])).unwrap();
        for (got, want) in got.into_iter().zip([-2.5, 0.0, 0.5]) {
            assert!((got - want).abs() < 1e-9, "{got} {want}");
        }
    }
}
