//! The part of a cylinder that a face covers, where its rims state no parameter range.
//!
//! A circular rim without a range can't be sampled: its two ends lie on two arcs of one circle.
//! The straight sides of the face settle which. A face lies on the left of its boundary, seen
//! from outside the body, so the way the boundary runs along a side shows on which side of it the
//! face lies. The writer compares the whole boundary with the rebuilt face, so a stored direction
//! that is wrong stops there.

use std::f64::consts::TAU;

use serde_json::{json, Value};

use super::super::json::{kind, vector, xyz};
use crate::input_edges::Bare;

type V = [f64; 3];

/// How far (mm) stored points of one place may lie apart.
const NEAR: f64 = 1e-4;
/// The sine of the angle between two directions that count as one.
const ANGLE: f64 = 1e-6;

/// One edge of a boundary, and whether the boundary runs along it from its end to its start.
pub(super) type Side = (Bare, bool);

/// The heights along the axis between which the face lies, the direction from the axis to where
/// it starts, and how far it runs from there, counter-clockwise about the axis. `None` for a
/// face that is not bounded by two circular rims and two straight sides, or by two whole circles.
pub(super) fn of(surface: &Value, reversed: bool, rings: &[Vec<Side>]) -> Option<Value> {
    if kind(surface) != Some("cylinder") {
        return None;
    }
    let cylinder = Cylinder {
        origin: vector(surface.get("origin")?)?,
        axis: unit(vector(surface.get("axis")?)?)?,
        radius: surface.get("radius")?.as_f64().filter(|r| *r > NEAR)?,
    };
    let (rims, from, turn) = match rings {
        [first, second] => {
            let rim = |ring: &[Side]| {
                let [(edge, _)] = ring else { return None };
                let closed = edge.ends.is_none_or(|(a, b)| length(sub(a, b)) <= NEAR);
                closed.then(|| cylinder.rim(&edge.curve)).flatten()
            };
            let across = vector(surface.get("ref_direction")?)?;
            let from = unit(sub(
                across,
                scale(cylinder.axis, dot(across, cylinder.axis)),
            ))?;
            ([rim(first)?, rim(second)?], from, TAU)
        }
        [ring] => cylinder.part(ring, reversed)?,
        _ => return None,
    };
    let [a, b] = rims;
    let (low, high) = (a.min(b), a.max(b));
    (high - low > NEAR).then(|| json!({"low": low, "high": high, "from": xyz(from), "turn": turn}))
}

struct Cylinder {
    origin: V,
    axis: V,
    radius: f64,
}

impl Cylinder {
    /// The height of a circle that runs around the cylinder.
    fn rim(&self, curve: &Value) -> Option<f64> {
        if kind(curve) != Some("circle") {
            return None;
        }
        let (height, off) = self.place(vector(curve.get("center")?)?);
        let axis = unit(vector(curve.get("axis")?)?)?;
        (length(off) <= NEAR
            && length(cross(axis, self.axis)) <= ANGLE
            && (curve.get("radius")?.as_f64()? - self.radius).abs() <= NEAR)
            .then_some(height)
    }

    /// The height of `point`, and its way from the axis.
    fn place(&self, point: V) -> (f64, V) {
        let from = sub(point, self.origin);
        let height = dot(from, self.axis);
        (height, sub(from, scale(self.axis, height)))
    }

    /// The rims, the start and the turn of a face between two straight sides.
    fn part(&self, ring: &[Side], reversed: bool) -> Option<([f64; 2], V, f64)> {
        let [_, _, _, _] = ring else { return None };
        let walked: Vec<(V, V)> = ring
            .iter()
            .map(|(edge, back)| {
                let (start, end) = edge.ends?;
                Some(if *back { (end, start) } else { (start, end) })
            })
            .collect::<Option<_>>()?;
        let next = walked.iter().skip(1).chain(walked.first());
        if walked
            .iter()
            .zip(next)
            .any(|((_, end), (start, _))| length(sub(*end, *start)) > NEAR)
        {
            return None;
        }
        let (mut rims, mut starts, mut ends) = (Vec::new(), Vec::new(), Vec::new());
        let mut heights = Vec::new();
        for ((edge, _), (from, to)) in ring.iter().zip(&walked) {
            let ((low, off), (high, other)) = (self.place(*from), self.place(*to));
            if [off, other]
                .iter()
                .any(|off| (length(*off) - self.radius).abs() > NEAR)
            {
                return None;
            }
            if kind(&edge.curve) == Some("line") {
                let radial = unit(off)?;
                let along = unit(sub(*to, *from))?;
                if length(cross(along, self.axis)) > ANGLE {
                    return None;
                }
                let outward = if reversed {
                    scale(radial, -1.0)
                } else {
                    radial
                };
                let onward = dot(cross(outward, along), cross(self.axis, radial));
                let side = if onward > 0.0 { &mut starts } else { &mut ends };
                side.push(radial);
                heights.push([low.min(high), low.max(high)]);
            } else {
                let height = self.rim(&edge.curve)?;
                if (low - height).abs() > NEAR || (high - height).abs() > NEAR {
                    return None;
                }
                rims.push(height);
            }
        }
        let ([first, second], [from], [to]) = (rims.as_slice(), starts.as_slice(), ends.as_slice())
        else {
            return None;
        };
        let (low, high) = (first.min(*second), first.max(*second));
        if heights
            .iter()
            .any(|[a, b]| (a - low).abs() > NEAR || (b - high).abs() > NEAR)
        {
            return None;
        }
        let turn = dot(cross(*from, *to), self.axis)
            .atan2(dot(*from, *to))
            .rem_euclid(TAU);
        (turn * self.radius > NEAR && (TAU - turn) * self.radius > NEAR).then_some((
            [low, high],
            *from,
            turn,
        ))
    }
}

fn sub([ax, ay, az]: V, [bx, by, bz]: V) -> V {
    [ax - bx, ay - by, az - bz]
}

fn scale(v: V, by: f64) -> V {
    v.map(|c| c * by)
}

fn dot([ax, ay, az]: V, [bx, by, bz]: V) -> f64 {
    ax * bx + ay * by + az * bz
}

fn cross([ax, ay, az]: V, [bx, by, bz]: V) -> V {
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

fn length(v: V) -> f64 {
    dot(v, v).sqrt()
}

fn unit(v: V) -> Option<V> {
    let length = length(v);
    (length.is_finite() && length > 1e-12).then(|| scale(v, 1.0 / length))
}

#[cfg(test)]
mod tests;
