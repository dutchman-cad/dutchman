//! A point inside a round face whose surface the source states.
//!
//! The edges around a face often leave its surface open: two equal circles bound a cylinder, but
//! also a barrel. An input state that keeps the face's surface settles that. The point is given
//! only where the boundary leaves one possible face on that surface: a whole band between two
//! circles about its axis, a cone from its one circle to its tip, or the piece of a band between
//! two straight edges. Two circles on a torus, and one on a sphere, bound two pieces each, so
//! those faces give no point.

use super::*;

/// The least distance, in millimeters, between the point and each circle around the face.
const CLEARANCE: f64 = 1e-3;

/// A surface of revolution about `axis`, by its radius at each height along it.
struct Round {
    origin: V3,
    axis: V3,
    shape: Shape,
}

enum Shape {
    /// The radius at height 0, and how much it grows per unit of height.
    Straight {
        radius: f64,
        growth: f64,
    },
    Sphere {
        radius: f64,
    },
}

impl Round {
    fn read(surface: &Value) -> Option<Self> {
        let length = |key: &str| number(surface.get(key)).filter(|v| v.is_finite());
        let (at, shape) = match surface.get("kind")?.as_str()? {
            "cylinder" => {
                let radius = length("radius").filter(|r| *r > NEAR)?;
                (
                    "origin",
                    Shape::Straight {
                        radius,
                        growth: 0.0,
                    },
                )
            }
            "cone" => {
                // An elliptical cone is not a surface of revolution.
                if surface.get("ratio").is_some() && length("ratio") != Some(1.0) {
                    return None;
                }
                let radius = length("radius").filter(|r| *r >= 0.0)?;
                let growth = length("half_angle")?.tan();
                if !growth.is_finite() || growth.abs() <= ANGLE {
                    return None;
                }
                ("origin", Shape::Straight { radius, growth })
            }
            "sphere" => {
                let radius = length("radius").filter(|r| *r > NEAR)?;
                ("center", Shape::Sphere { radius })
            }
            _ => return None,
        };
        Some(Self {
            origin: v3(surface.get(at))?,
            axis: v3(surface.get("axis")).and_then(unit)?,
            shape,
        })
    }

    fn radius(&self, height: f64) -> f64 {
        match self.shape {
            Shape::Straight { radius, growth } => radius + growth * height,
            Shape::Sphere { radius } => (radius * radius - height * height).max(0.0).sqrt(),
        }
    }

    /// The height of a cone's tip.
    fn tip(&self) -> Option<f64> {
        match self.shape {
            Shape::Straight { radius, growth } if growth != 0.0 => Some(-radius / growth),
            _ => None,
        }
    }

    /// The height of `point` along the axis, and its offset square to it.
    fn split(&self, point: V3) -> (f64, V3) {
        let from = sub(point, self.origin);
        let height = dot(from, self.axis);
        (height, sub(from, scale(self.axis, height)))
    }

    /// The height of `point` when it lies on the surface.
    fn on(&self, point: V3) -> Option<f64> {
        let (height, across) = self.split(point);
        ((norm(across) - self.radius(height)).abs() <= NEAR).then_some(height)
    }

    /// The height of a circle about the axis that lies on the surface.
    fn ring(&self, center: V3, radius: f64, axis: V3) -> Option<f64> {
        let (height, across) = self.split(center);
        (norm(across) <= NEAR
            && norm(cross(axis, self.axis)) <= ANGLE
            && radius > NEAR
            && (radius - self.radius(height)).abs() <= NEAR)
            .then_some(height)
    }
}

/// A point in the middle of `face`, which lies on `surface`. `None` when an edge is not on that
/// surface, or when the boundary does not leave exactly one face.
pub(super) fn point(face: &Boundary, surface: &Value) -> Option<V3> {
    let mut round = Round::read(surface)?;
    if let (Shape::Sphere { .. }, Some(Edge::Circle { axis, .. })) =
        (&round.shape, face.edges.first())
    {
        // A sphere is round about every axis; its circles say which one they share.
        round.axis = unit(*axis)?;
    }
    let mut heights: Vec<f64> = Vec::new();
    // Where each circle starts, and the middle of each arc, as offsets from the axis.
    let (mut circles, mut arcs) = (Vec::new(), Vec::new());
    let mut lines = Vec::new();
    for edge in &face.edges {
        match edge {
            Edge::Circle {
                start,
                center,
                radius,
                axis,
                ..
            } => {
                heights.push(round.ring(*center, *radius, *axis)?);
                circles.push(unit(round.split(*start).1)?);
            }
            Edge::Arc {
                mid,
                center,
                radius,
                axis,
                ..
            } => {
                heights.push(round.ring(*center, *radius, *axis)?);
                arcs.push(unit(round.split(*mid).1)?);
            }
            Edge::Ellipse(_) => return None,
            Edge::Line { start, end } => {
                // Three points of a straight edge on a round surface put all of it there.
                round.on(scale(add(*start, *end), 0.5))?;
                lines.push((round.on(*start)?, round.on(*end)?));
            }
        }
    }
    // A cone with one circle or arc runs to its tip.
    if heights.len() == 1 {
        heights.push(round.tip()?);
    }
    let [a, b] = heights.as_slice() else {
        return None;
    };
    let (low, high) = (a.min(*b), a.max(*b));
    if high - low <= 2.0 * CLEARANCE {
        return None;
    }
    let spans = |(from, to): &(f64, f64)| {
        (from.min(*to) - low).abs() <= NEAR && (from.max(*to) - high).abs() <= NEAR
    };
    if !lines.iter().all(spans) {
        return None;
    }
    let direction = match (circles.as_slice(), arcs.as_slice(), lines.len()) {
        // A whole band, with or without the seam some kernels draw across it. The point lies
        // across from where the first circle starts, away from that seam.
        ([first] | [first, _], [], 0 | 1) => scale(*first, -1.0),
        // One closed outline: two straight edges joined by arcs on the same side of the axis.
        ([], [first, rest @ ..], 2)
            if rest.iter().all(|other| dot(*first, *other) > 1.0 - ANGLE)
                && loops(&face.edges).is_ok_and(|rings| rings.len() == 1) =>
        {
            *first
        }
        _ => return None,
    };
    let height = (low + high) / 2.0;
    let found = add(
        round.origin,
        add(
            scale(round.axis, height),
            scale(direction, round.radius(height)),
        ),
    );
    found.iter().all(|v| v.is_finite()).then_some(found)
}
