//! A point inside a band of a torus: the round of an edge that runs along an arc.
//!
//! The band lies between two circles, or arcs of them, about the axis. Around the tube, two
//! such circles have a band on each side. The middles of the sides or the seam show which one
//! the face is. Without a side, the direction of the face's loops shows it, and only the shorter
//! way around is taken: a round between two faces never reaches halfway around its tube.

use std::f64::consts::{PI, TAU};

use serde_json::Value;

use super::super::{number, ANGLE};
use super::{add, apart, cross, dot, norm, scale, spoke, sub, unit, v3, Axis, Run, NEAR, V3};

/// How far apart, in radians, two places around the tube are told apart.
const TURN: f64 = 1e-6;

pub(super) fn point(face: &Value, runs: &[Run]) -> Option<V3> {
    let surface = face.get("surface")?;
    let axis = Axis {
        origin: v3(surface.get("center"))?,
        along: unit(v3(surface.get("axis"))?)?,
    };
    let ring = number(surface.get("major_radius"))?;
    let tube = number(surface.get("minor_radius"))?.abs();
    let near = NEAR * (ring + tube).max(1.0);
    if ring <= near || tube <= near {
        return None;
    }
    // Every stored point lies on the outer sheet, whose tube center is on its own side.
    let across = |p: V3| norm(axis.radial(p)) - ring;
    if runs.iter().flat_map(|run| run.at).any(|p| {
        norm(axis.radial(p)) <= near || (axis.height(p).hypot(across(p)) - tube).abs() > near
    }) {
        return None;
    }
    // The angle around the tube: 0 at its outermost point, a quarter turn toward the axis' end.
    let turn = |p: V3| axis.height(p).atan2(across(p));
    let (rims, sides): (Vec<&Run>, Vec<&Run>) =
        runs.iter().partition(|run| about(run, &axis, near));
    let [first, second] = rims.as_slice() else {
        return None;
    };
    let from = turn(first.at[1]);
    let span = (turn(second.at[1]) - from).rem_euclid(TAU);
    if !(TURN..=TAU - TURN).contains(&span) {
        return None;
    }
    // Whether each side runs from the first circle to the second by growing angles.
    let ways = sides
        .iter()
        .map(|side| {
            let middle = (turn(side.at[1]) - from).rem_euclid(TAU);
            let told = middle > TURN && middle < TAU - TURN && (middle - span).abs() > TURN;
            told.then_some(middle < span)
        })
        .collect::<Option<Vec<bool>>>()?;
    let up = match ways.as_slice() {
        [] => {
            let up = span < PI;
            ((span - PI).abs() > TURN
                && faces(first, up, face, &axis, ring)?
                && faces(second, !up, face, &axis, ring)?)
            .then_some(up)?
        }
        [way] => *way,
        [way, other] if way == other => *way,
        _ => return None,
    };
    let (middle, half) = if up {
        (from + span / 2.0, span / 2.0)
    } else {
        (from - (TAU - span) / 2.0, (TAU - span) / 2.0)
    };
    // A tube wider than its ring crosses the axis on the inside.
    if ring - tube <= near && apart(middle, PI) <= half {
        return None;
    }
    let sides: Vec<&[V3; 3]> = sides.iter().map(|side| &side.at).collect();
    let spoke = spoke(&axis, [&first.at, &second.at], &sides, near)?;
    Some(add(
        add(axis.origin, scale(axis.along, tube * middle.sin())),
        scale(spoke, ring + tube * middle.cos()),
    ))
}

/// Whether an edge is a circle about `axis`, or an arc of one.
fn about(run: &Run, axis: &Axis, near: f64) -> bool {
    use super::super::Edge;
    match run.round() {
        Some(
            Edge::Arc {
                center,
                axis: normal,
                ..
            }
            | Edge::Circle {
                center,
                axis: normal,
                ..
            },
        ) => norm(cross(normal, axis.along)) <= ANGLE && norm(axis.radial(center)) <= near,
        _ => false,
    }
}

/// Whether the face lies beside its edge `rim` toward growing angles around the tube, or toward
/// shrinking ones when not `up`. A loop runs counterclockwise around the face's own normal, so
/// the face is on its left.
fn faces(rim: &Run, up: bool, face: &Value, axis: &Axis, ring: f64) -> Option<bool> {
    let inside_out = match face.pointer("/surface/parameter_frame") {
        None | Some(Value::Null) => false,
        Some(frame) if frame.as_str() == Some("reversed") => true,
        Some(_) => return None,
    };
    let reversed = face.get("reversed")?.as_bool()?;
    let [_, p, _] = rim.at;
    let out = unit(axis.radial(p))?;
    // The normal points away from the center of the tube, also where its radius is negative.
    let normal = unit(sub(p, add(axis.origin, scale(out, ring))))?;
    let growing = sub(
        scale(axis.along, dot(normal, out)),
        scale(out, dot(normal, axis.along)),
    );
    let normal = scale(normal, if reversed == inside_out { 1.0 } else { -1.0 });
    let toward = dot(cross(normal, rim.travel()?), growing);
    let toward = if up { toward } else { -toward };
    Some(toward > 1.0 - ANGLE)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use dutchman_core::design_history::states::FaceEdges;
    use serde_json::json;

    use super::*;
    use crate::history::face_profile::round;

    /// A point of the torus about Z with ring radius 10 and tube radius 2, by degrees around
    /// the axis and around the tube.
    fn at(around: f64, tube: f64) -> V3 {
        let (a, t) = (around.to_radians(), tube.to_radians());
        let r = 10.0 + 2.0 * t.cos();
        [r * a.cos(), r * a.sin(), 2.0 * t.sin()]
    }

    fn xyz([x, y, z]: V3) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    fn edge(name: &str, [start, mid, end]: [V3; 3], tangent: V3) -> Value {
        json!({"edge": name, "faces": ["band"], "curve_kind": "circle", "start": xyz(start),
            "interior": xyz(mid), "end": xyz(end), "tangent": xyz(tangent)})
    }

    /// The circle about the axis at `tube`, over `sweep` degrees from X.
    fn rim(name: &str, tube: f64, sweep: f64) -> Value {
        let half = (sweep / 2.0).to_radians();
        let ends = [at(0.0, tube), at(sweep / 2.0, tube), at(sweep, tube)];
        edge(name, ends, [-half.sin(), half.cos(), 0.0])
    }

    /// The arc around the tube at `around`, between two angles of it.
    fn side(name: &str, around: f64, from: f64, to: f64) -> Value {
        let middle = (from + to) / 2.0;
        let (a, t) = (around.to_radians(), middle.to_radians());
        let tangent = [-t.sin() * a.cos(), -t.sin() * a.sin(), t.cos()];
        let ends = [at(around, from), at(around, middle), at(around, to)];
        edge(name, ends, tangent)
    }

    fn state(edges: &[Value]) -> Value {
        json!({"face_geometry": [{"face": "band", "reversed": false, "surface": {
                "kind": "torus", "center": xyz([0.0; 3]), "axis": xyz([0.0, 0.0, 1.0]),
                "ref_direction": xyz([1.0, 0.0, 0.0]), "major_radius": 10.0,
                "minor_radius": 2.0}}],
            "edge_geometry": edges})
    }

    fn bounds(edges: &[(&str, Option<bool>)]) -> FaceEdges {
        edges
            .iter()
            .map(|(edge, along)| ((*edge).to_owned(), *along))
            .collect()
    }

    fn assert_near(got: Option<V3>, want: V3) {
        let got = got.unwrap();
        assert!(norm(sub(got, want)) < 1e-9, "{got:?} {want:?}");
    }

    const SIDED: [(&str, Option<bool>); 4] = [
        ("low", Some(true)),
        ("high", Some(false)),
        ("a", Some(false)),
        ("b", Some(true)),
    ];

    #[test]
    fn a_band_with_two_sides_is_picked_at_its_middle() {
        let band = state(&[
            rim("low", 0.0, 90.0),
            rim("high", 90.0, 90.0),
            side("a", 0.0, 0.0, 90.0),
            side("b", 90.0, 0.0, 90.0),
        ]);
        // Radius 10 + 2 cos 45 = 11.414..., at 45 degrees around the axis.
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let r = 10.0 + 2.0 * half;
        let want = [r * half, r * half, 2.0 * half];
        assert_near(round::point(&band, "band", &bounds(&SIDED)), want);
    }

    #[test]
    fn the_sides_show_which_way_around_the_tube_the_band_goes() {
        let sides = |a: [f64; 2], b: [f64; 2]| {
            let band = state(&[
                rim("low", 0.0, 90.0),
                rim("high", 90.0, 90.0),
                side("a", 0.0, a[0], a[1]),
                side("b", 90.0, b[0], b[1]),
            ]);
            round::point(&band, "band", &bounds(&SIDED))
        };
        // The long way from 90 to 360 degrees has its middle at 225.
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let r = 10.0 - 2.0 * half;
        let long = [90.0, 360.0];
        assert_near(sides(long, long), [r * half, r * half, -2.0 * half]);
        assert!(sides([0.0, 90.0], long).is_none());
    }

    #[test]
    fn a_closed_band_is_picked_opposite_its_seam() {
        let band = state(&[
            rim("low", 0.0, 360.0),
            rim("high", 90.0, 360.0),
            side("seam", 0.0, 0.0, 90.0),
        ]);
        let edges = [("low", Some(true)), ("high", Some(false)), ("seam", None)];
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let want = [-10.0 - 2.0 * half, 0.0, 2.0 * half];
        assert_near(round::point(&band, "band", &bounds(&edges)), want);
    }

    #[test]
    fn a_closed_band_without_a_seam_needs_loops_that_agree() {
        let band = state(&[rim("low", 0.0, 360.0), rim("high", 90.0, 360.0)]);
        let picked = |band: &Value, low, high| {
            round::point(band, "band", &bounds(&[("low", low), ("high", high)]))
        };
        let half = std::f64::consts::FRAC_1_SQRT_2;
        // Both circles have their middles at -X.
        let want = [-10.0 - 2.0 * half, 0.0, 2.0 * half];
        assert_near(picked(&band, Some(true), Some(false)), want);
        // Loops the other way bound the rest of the torus, three quarters of its tube.
        assert!(picked(&band, Some(false), Some(true)).is_none());
        assert!(picked(&band, Some(true), Some(true)).is_none());
        assert!(picked(&band, None, Some(false)).is_none());
        // On a face that looks toward the center of the tube, the loops turn around.
        let mut hollow = band.clone();
        hollow["face_geometry"][0]["reversed"] = json!(true);
        assert_near(picked(&hollow, Some(false), Some(true)), want);
        assert!(picked(&hollow, Some(true), Some(false)).is_none());
        // Half the tube is as long one way as the other.
        let even = state(&[rim("low", 0.0, 360.0), rim("high", 180.0, 360.0)]);
        assert!(picked(&even, Some(true), Some(false)).is_none());
    }

    #[test]
    fn circles_around_the_tube_and_curves_that_are_no_circles_are_refused() {
        // A piece of the whole tube between two circles around it.
        let piece = state(&[side("low", 0.0, 0.0, 360.0), side("high", 90.0, 0.0, 360.0)]);
        let edges = bounds(&[("low", Some(true)), ("high", Some(false))]);
        assert!(round::point(&piece, "band", &edges).is_none());
        let mut spline = state(&[rim("low", 0.0, 360.0), rim("high", 90.0, 360.0)]);
        spline["edge_geometry"][0]["curve_kind"] = json!("nurbs");
        assert!(round::point(&spline, "band", &edges).is_none());
    }
}
