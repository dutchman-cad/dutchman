//! Countersinks, chamfered rims, and tapered pins as true cones.
//!
//! A cone is a grid of two rims, like a cylinder, and one of them may be its tip. [`super::round`]
//! checks it and writes it, with the arc it shares with a cylinder or another cone.

use cadmpeg_ir::geometry::analytic::ConeSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use dutchman_skp::Cone;

use super::point;
use super::round::{frame, is_full, vector, Grid, Kind, Rim};

/// Code for countersinks, chamfered rims, and tapered pins written as true cones.
pub const CONES: &str = "sketchup/cones";

/// A cone as a grid, or nothing when it states no surface.
pub(super) fn cone(cone: &Cone) -> Option<Grid<'_>> {
    let (axis, start) = frame(cone.axis, cone.start)?;
    let ([low, high], [first, second]) = (cone.centers, cone.radii);
    // The surface is stated at its wider end, as its radius there is never 0. It gets wider along
    // its axis.
    let (wide, radius, widening) = if first >= second {
        (low, first, axis.scale(-1.0))
    } else {
        (high, second, axis)
    };
    let height = (vector(high) - vector(low)).dot(axis);
    let angle = (first - second).abs().atan2(height);
    // Neither a flat ring nor a cylinder.
    if height.is_nan() || height <= 0.0 || angle <= 0.0 {
        return None;
    }
    let surface = ConeSurface::try_new(point(wide), widening, start, radius, 1.0, angle).ok()?;
    let ends = cone.rims.iter().zip(cone.centers).zip(cone.radii);
    Some(Grid {
        kind: Kind::Cone,
        surface: SolvedSurfaceGeometry::Cone(surface),
        outward: cone.outward,
        axis,
        start,
        full: is_full(cone.sweep),
        rims: ends
            .map(|((corners, center), radius)| Rim {
                corners,
                center,
                radius,
            })
            .collect(),
        profile: None,
        strips: &cone.faces,
        set: None,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;
