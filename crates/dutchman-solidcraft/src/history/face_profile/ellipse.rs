//! A boundary edge that runs along an ellipse, as a round corner makes on a slanted cut.
//!
//! Its samples alone (the ends, the middle, and the tangent there) also fit a circular arc
//! where the piece lies evenly about an axis of the ellipse, so the curve itself decides.

use serde_json::{json, Value};

use super::{add, close, norm, scale, sub, ReplayedEdge, ANGLE, ARC_STEPS, BAD, NEAR};
use crate::history::sketch::{cross, dot, unit, v3, V3};

/// How many straight pieces measure the length of an ellipse's piece.
const LENGTH_STEPS: u32 = 256;

/// The piece of an ellipse from `start` through `mid` to `end`. Its points are
/// `center + major * cos t + minor * sin t` for `t` from `from` to `to`.
#[derive(Clone, Debug)]
pub(in crate::history) struct Ellipse {
    pub(super) start: V3,
    pub(super) mid: V3,
    pub(super) end: V3,
    pub(super) center: V3,
    major: V3,
    minor: V3,
    from: f64,
    to: f64,
}

/// Whether the sampled edge `row` lies on an ellipse that is no circle.
pub(super) fn on_one(row: &Value) -> bool {
    let radius = |key: &str| {
        row.pointer("/carrier/curve")
            .and_then(|curve| curve.get(key))
            .and_then(Value::as_f64)
    };
    let stated = |at: &str| row.pointer(at).and_then(Value::as_str) == Some("ellipse");
    (stated("/carrier/curve/kind") || stated("/curve_kind"))
        && radius("major_radius")
            .zip(radius("minor_radius"))
            .is_none_or(|(long, short)| (long - short).abs() > NEAR)
}

impl Ellipse {
    /// The ellipse the sampled edge `row` lies on. `None` for an edge on another curve ([`on_one`]).
    pub(super) fn read(row: &Value) -> Result<Option<Ellipse>, String> {
        const UNREAD: &str = "a boundary edge of its face is part of an ellipse that can't be \
                              read, which is not supported yet";
        let curve = row.pointer("/carrier/curve");
        if !on_one(row) {
            return Ok(None);
        }
        let number = |key: &str| {
            curve
                .and_then(|curve| curve.get(key))
                .and_then(Value::as_f64)
                .filter(|radius| radius.is_finite() && *radius > NEAR)
                .ok_or(UNREAD)
        };
        let vector = |key: &str| v3(curve.and_then(|curve| curve.get(key))).ok_or(UNREAD);
        let (long, short) = (number("major_radius")?, number("minor_radius")?);
        let axis = unit(vector("axis")?).ok_or(UNREAD)?;
        let along = unit(vector("major_direction")?).ok_or(UNREAD)?;
        if dot(axis, along).abs() > ANGLE {
            return Err(UNREAD.to_owned());
        }
        let bound = |at: usize| {
            row.pointer("/carrier/range")
                .and_then(|range| range.get(at))
                .and_then(Value::as_f64)
                .filter(|bound| bound.is_finite())
                .ok_or(UNREAD)
        };
        let sample = |key: &str| v3(row.get(key)).ok_or(BAD);
        let mut found = Ellipse {
            start: sample("start")?,
            mid: sample("interior")?,
            end: sample("end")?,
            center: vector("center")?,
            major: scale(along, long),
            minor: scale(unit(cross(axis, along)).ok_or(UNREAD)?, short),
            from: bound(0)?,
            to: bound(1)?,
        };
        if !close(found.at(found.from), found.start) {
            std::mem::swap(&mut found.from, &mut found.to);
        }
        // SolidCraft's conic turns by less than half a turn.
        if found.turn().abs() >= std::f64::consts::PI - ANGLE {
            return Err(
                "a boundary edge of its face runs along half an ellipse or more, which is not \
                 supported yet"
                    .to_owned(),
            );
        }
        let agrees = close(found.at(found.from), found.start)
            && close(found.at(found.to), found.end)
            && close(found.at((found.from + found.to) / 2.0), found.mid);
        if agrees {
            Ok(Some(found))
        } else {
            Err(UNREAD.to_owned())
        }
    }

    fn at(&self, t: f64) -> V3 {
        let (sin, cos) = t.sin_cos();
        add(
            self.center,
            add(scale(self.major, cos), scale(self.minor, sin)),
        )
    }

    /// How far the parameter runs from the start to the end.
    pub(super) fn turn(&self) -> f64 {
        self.to - self.from
    }

    /// The unit normal of its plane.
    pub(super) fn normal(&self) -> Option<V3> {
        unit(cross(self.major, self.minor))
    }

    /// How much of [`Self::turn`] SolidCraft's edge covers, as a positive number: 0 for an edge
    /// that does not lie on this one.
    pub(super) fn covered_by(&self, rebuilt: &ReplayedEdge) -> f64 {
        let tolerance = self.tolerance();
        self.parameter(rebuilt.start, tolerance)
            .zip(self.parameter(rebuilt.end, tolerance))
            .map_or(0.0, |(a, b)| ((b - a) * self.turn()).abs())
    }

    /// How far a point of a rebuilt edge may lie from the ellipse.
    fn tolerance(&self) -> f64 {
        crate::tolerances::FACE_ARC_RADIUS * self.reach().max(1.0)
    }

    /// The points that divide the edge into [`ARC_STEPS`] pieces, ends included, from its start.
    pub(super) fn points(&self) -> Vec<V3> {
        (0..=ARC_STEPS)
            .map(|k| self.at(self.from + self.turn() * f64::from(k) / f64::from(ARC_STEPS)))
            .collect()
    }

    /// The ellipse's half length, which no point of it is farther than from the center.
    pub(super) fn reach(&self) -> f64 {
        norm(self.major).max(norm(self.minor))
    }

    /// The most the straight lines between [`Self::points`] cut off the edge.
    pub(super) fn sagitta(&self) -> f64 {
        self.reach() * (1.0 - (self.turn().abs() / f64::from(ARC_STEPS) / 2.0).cos())
    }

    /// The length of the piece between two parameters.
    fn length_between(&self, from: f64, to: f64) -> f64 {
        let at = |k: u32| self.at(from + (to - from) * f64::from(k) / f64::from(LENGTH_STEPS));
        (0..LENGTH_STEPS).map(|k| norm(sub(at(k + 1), at(k)))).sum()
    }

    pub(super) fn length(&self) -> f64 {
        self.length_between(self.from, self.to)
    }

    /// Twice the area between the edge and the center, positive where it runs counter-clockwise
    /// about `normal`.
    pub(super) fn swept(&self, normal: V3) -> f64 {
        dot(cross(self.major, self.minor), normal) * self.turn()
    }

    /// The sketch curve, in the frame whose `flat` gives a point's place, and `x`, `y` its
    /// directions.
    pub(super) fn entity(&self, flat: impl Fn(V3) -> Value, x: V3, y: V3) -> Value {
        let (low, high) = (self.from.min(self.to), self.from.max(self.to));
        let bounds = if dot(cross(self.major, self.minor), cross(x, y)) > 0.0 {
            [low, high]
        } else {
            [-high, -low]
        };
        json!({
            "kind": "ellipse",
            "center": flat(self.center),
            "major_angle": dot(self.major, y).atan2(dot(self.major, x)),
            "major_radius": norm(self.major),
            "minor_radius": norm(self.minor),
            "bounds": bounds,
        })
    }

    /// Whether both run along the same piece, in either direction.
    pub(super) fn same(&self, other: &Ellipse) -> bool {
        let ends = (close(self.start, other.start) && close(self.end, other.end))
            || (close(self.start, other.end) && close(self.end, other.start));
        ends && close(self.mid, other.mid)
            && close(self.center, other.center)
            && (self.reach() - other.reach()).abs() < NEAR
    }

    /// Whether the two share a length of one ellipse.
    pub(super) fn overlaps(&self, other: &Ellipse) -> bool {
        let holds = |a: &Ellipse, b: &Ellipse| {
            a.parameter(b.mid, NEAR)
                .is_some_and(|t| (0.0..=1.0).contains(&t))
        };
        close(self.center, other.center)
            && (self.reach() - other.reach()).abs() < NEAR
            && (holds(self, other) || holds(other, self))
    }

    pub(super) fn moved(&self, by: V3) -> Ellipse {
        Ellipse {
            start: add(self.start, by),
            mid: add(self.mid, by),
            end: add(self.end, by),
            center: add(self.center, by),
            ..self.clone()
        }
    }

    /// A point of the ellipse's plane in its own axes, where the ellipse is the unit circle.
    fn unit_circle(&self, p: V3) -> [f64; 2] {
        let d = sub(p, self.center);
        [self.major, self.minor].map(|axis| dot(d, axis) / dot(axis, axis))
    }

    /// Whether `p`, on the ellipse's plane, is inside the whole ellipse.
    pub(super) fn encloses(&self, p: V3) -> bool {
        let [a, b] = self.unit_circle(p);
        a.hypot(b) < 1.0
    }

    /// Where along the edge `p` lies, 0 at its start and 1 at its end, and beyond these past
    /// them. `None` for a point farther than `tolerance` from the ellipse.
    fn parameter(&self, p: V3, tolerance: f64) -> Option<f64> {
        let [a, b] = self.unit_circle(p);
        let t = b.atan2(a);
        if norm(sub(p, self.at(t))) > tolerance {
            return None;
        }
        // The turn nearest to the middle of the edge.
        let middle = (self.from + self.to) / 2.0;
        let turn = std::f64::consts::TAU;
        let t = t + turn * ((middle - t) / turn).round();
        Some((t - self.from) / self.turn())
    }

    /// Whether SolidCraft's edge lies along this one: its ends are on the ellipse within the
    /// edge, and its middle and length lie between the straight line through them and the curve.
    pub(super) fn holds(&self, rebuilt: &ReplayedEdge) -> bool {
        let tolerance = self.tolerance();
        let slack = crate::tolerances::FACE_ARC_RADIUS / self.turn().abs();
        let within = |p: V3| {
            self.parameter(p, tolerance)
                .filter(|t| (-slack..=1.0 + slack).contains(t))
        };
        let (Some(a), Some(b)) = (within(rebuilt.start), within(rebuilt.end)) else {
            return false;
        };
        let at = |t: f64| self.from + self.turn() * t;
        let chord = norm(sub(rebuilt.end, rebuilt.start));
        // The deepest a straight line between the ends runs inside the curve.
        let bulge = self.reach() * (1.0 - (self.turn() * (b - a) / 2.0).cos());
        chord > NEAR
            && self
                .parameter(rebuilt.mid, bulge + tolerance)
                .is_some_and(|t| (a.min(b)..=a.max(b)).contains(&t))
            && (chord - tolerance..=self.length_between(at(a), at(b)).abs() + tolerance)
                .contains(&rebuilt.length)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::super::{area, edge, Boundary, Edge};
    use super::*;

    const LONG: f64 = 1.374_368_541_872_553_8;
    const HALF: f64 = 0.629_014_802_353_349_3;

    fn point(t: f64) -> V3 {
        [LONG * t.cos(), t.sin(), 0.0]
    }

    fn vector(p: V3) -> Value {
        json!({"x": p[0], "y": p[1], "z": p[2]})
    }

    /// The samples of an ellipse from `from` to `to`, as the input topology gives them.
    fn row(from: f64, to: f64) -> Value {
        let mid = (from + to) / 2.0;
        json!({
            "start": vector(point(from)),
            "end": vector(point(to)),
            "interior": vector(point(mid)),
            "tangent": vector(unit([-LONG * mid.sin(), mid.cos(), 0.0]).unwrap()),
            "curve_kind": "ellipse",
            "carrier": {"range": [from, to], "curve": {
                "kind": "ellipse",
                "center": vector([0.0; 3]),
                "axis": vector([0.0, 0.0, 1.0]),
                "major_direction": vector([1.0, 0.0, 0.0]),
                "major_radius": LONG,
                "minor_radius": 1.0,
            }},
        })
    }

    fn piece(row: &Value) -> Ellipse {
        match edge(row).unwrap() {
            Edge::Ellipse(piece) => piece,
            other => panic!("{other:?}"),
        }
    }

    fn rebuilt(from: f64, to: f64, mid: V3, length: f64) -> ReplayedEdge {
        ReplayedEdge {
            start: point(from),
            end: point(to),
            mid,
            length,
            name: String::new(),
            index: None,
            circle: None,
        }
    }

    /// A corner's edge that lies evenly about the long axis has the ends, middle, and tangent of
    /// a circular arc, but not its shape.
    #[test]
    fn an_even_piece_of_an_ellipse_is_no_circular_arc() {
        let sampled = row(-HALF, HALF);
        let found = piece(&sampled);
        assert!(close(found.start, point(-HALF)) && close(found.end, point(HALF)));
        let mut circle = sampled.clone();
        circle["carrier"]["curve"]["major_radius"] = json!(1.0);
        assert!(matches!(edge(&circle).unwrap(), Edge::Arc { .. }));

        // The sector from the center has the ellipse's area.
        let line = |start: V3, end: V3| Edge::Line { start, end };
        let sector = Boundary {
            source_id: None,
            edges: vec![
                line([0.0; 3], point(-HALF)),
                Edge::Ellipse(found),
                line(point(HALF), [0.0; 3]),
            ],
            area: 0.0,
        };
        for y in [[0.0, 1.0, 0.0], [0.0, -1.0, 0.0]] {
            let measured = area(&sector, [0.0; 3], [1.0, 0.0, 0.0], y).unwrap();
            assert!((measured - LONG * HALF).abs() < 1e-12, "{measured}");
        }
    }

    #[test]
    fn the_sketch_gets_the_ellipse_itself_from_either_side() {
        // Off the axis's evenness, so a mirrored sketch would show.
        let mut found = piece(&row(-HALF, HALF));
        found.to = 0.2;
        for y in [[0.0, 1.0, 0.0], [0.0, -1.0, 0.0]] {
            let x = [1.0, 0.0, 0.0];
            let entity = found.entity(|p| json!({"u": dot(p, x), "v": dot(p, y)}), x, y);
            assert_eq!(entity["kind"], "ellipse");
            let number = |value: &Value| value.as_f64().unwrap();
            let angle = number(&entity["major_angle"]);
            let ends = [0, 1].map(|at| {
                let t = number(&entity["bounds"][at]);
                let (a, b) = (
                    number(&entity["major_radius"]) * t.cos(),
                    number(&entity["minor_radius"]) * t.sin(),
                );
                let (u, v) = (
                    a * angle.cos() - b * angle.sin(),
                    a * angle.sin() + b * angle.cos(),
                );
                add(scale(x, u), scale(y, v))
            });
            let expected = [point(-HALF), point(0.2)];
            assert!(
                expected
                    .iter()
                    .all(|p| ends.iter().any(|end| close(*end, *p))),
                "{ends:?}"
            );
        }
    }

    #[test]
    fn a_piece_sampled_against_its_curve_keeps_its_direction() {
        let mut sampled = row(-HALF, HALF);
        let end = sampled["end"].clone();
        sampled["end"] = std::mem::replace(&mut sampled["start"], end);
        let found = piece(&sampled);
        assert!(close(found.points()[0], point(HALF)));
        assert!(close(found.start, point(HALF)));
    }

    #[test]
    fn a_rebuilt_edge_lies_on_the_ellipse_and_not_on_the_arc() {
        let found = piece(&row(-HALF, HALF));
        let length = found.length();
        assert!(found.holds(&rebuilt(-HALF, HALF, point(0.0), length)));
        assert!(found.holds(&rebuilt(
            HALF,
            0.1,
            point(0.3),
            found.length_between(0.1, HALF)
        )));
        // Its pieces together cover it.
        let covered = |from: f64, to: f64| found.covered_by(&rebuilt(from, to, point(0.0), 0.0));
        assert!((covered(-HALF, 0.1) + covered(HALF, 0.1) - 2.0 * HALF).abs() < 1e-12);
        // Past its end, bulging out of the ellipse, and on its other side.
        assert!(!found.holds(&rebuilt(-HALF, HALF + 0.1, point(0.05), length)));
        assert!(!found.holds(&rebuilt(-HALF, HALF, [LONG + 0.3, 0.0, 0.0], length)));
        assert!(!found.holds(&rebuilt(-HALF, HALF, point(std::f64::consts::PI), length)));
    }

    #[test]
    fn an_ellipse_that_cant_be_followed_is_refused() {
        // Another curve than the samples say.
        let mut moved = row(-HALF, HALF);
        moved["carrier"]["curve"]["center"]["x"] = json!(0.01);
        assert!(edge(&moved).unwrap_err().contains("can't be read"));
        // No curve at all.
        let mut bare = row(-HALF, HALF);
        bare.as_object_mut().unwrap().remove("carrier");
        assert!(edge(&bare).unwrap_err().contains("can't be read"));
        // Half an ellipse needs more than one conic.
        let half = std::f64::consts::FRAC_PI_2;
        assert!(edge(&row(-half, half))
            .unwrap_err()
            .contains("half an ellipse"));
        // A whole one that starts on its long axis has the samples of a circle.
        let whole = row(0.0, std::f64::consts::TAU);
        assert!(edge(&whole).unwrap_err().contains("not a circle"));
    }
}
