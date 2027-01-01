//! Balls, domes, and rings as true spheres and tori.
//!
//! Only a surface whose arc across the rims the file states too is taken. Where the reader worked
//! that arc out from the corners, it could have been drawn as a line with corners, and stays so.
//! [`super::round`] checks each surface and writes it. Those of one set share rims, so they are
//! written together or not at all, with the cylinders and cones beside them. A barrel, whose arc has
//! its center beyond the axis, stays as it is.

use std::collections::HashSet;

use cadmpeg_ir::geometry::analytic::{SphereSurface, TorusSurface};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::Vector3;
use dutchman_skp::Turned;

use super::cones::cone;
use super::round::{cylinder, frame, is_full, vector, Grid, Kind, Profile, Rim, OFF};
use super::{minus, point};

pub use crate::sketchup_notes::SPHERES_AND_TORI;

/// The spheres and tori of a body, and the cylinders and cones that go with them. A set is left out
/// when one of its surfaces can't be written.
pub(super) fn grids(turned: &[Turned]) -> Vec<Grid<'_>> {
    let mut grids = Vec::new();
    let mut refused = HashSet::new();
    for surface in turned {
        let own = grid(surface).filter(|_| surface.profile_from_file);
        let beside = surface.beside.iter();
        let beside = beside.map(|beside| cylinder(beside, Some(surface.set)));
        let cones = surface.beside_cones.iter().map(|beside| {
            let mut grid = cone(beside)?;
            grid.set = Some(surface.set);
            Some(grid)
        });
        match std::iter::once(own)
            .chain(beside)
            .chain(cones)
            .collect::<Option<Vec<_>>>()
        {
            Some(found) => grids.extend(found),
            None => {
                refused.insert(Some(surface.set));
            }
        }
    }
    grids.retain(|grid| !refused.contains(&grid.set));
    grids
}

/// A part of a sphere or a torus as a grid, or nothing when it states no such surface.
fn grid(turned: &Turned) -> Option<Grid<'_>> {
    let (axis, start) = frame(turned.axis, turned.start)?;
    let (ring, radius) = (turned.ring_radius, turned.profile_radius);
    let center = point(turned.center);
    let surface = if ring == 0.0 {
        SolvedSurfaceGeometry::Sphere(SphereSurface::try_new(center, axis, start, radius).ok()?)
    } else if ring - radius > OFF {
        SolvedSurfaceGeometry::Torus(TorusSurface::try_new(center, axis, start, ring, radius).ok()?)
    } else {
        // A torus that crosses itself at its axis, such as that of a barrel. This part of it may be
        // sound, but not every program takes such a surface.
        return None;
    };
    // Where a corner is from the center: across the axis, and along it.
    let split = |at: Vector3| {
        let along = at.dot(axis);
        ((at - axis.scale(along)).norm(), along)
    };
    let corners = turned.rims.iter().flatten();
    let mut away = corners.map(|&at| {
        let (across, along) = split(minus(at, turned.center));
        ((across - ring).hypot(along) - radius).abs()
    });
    if !away.all(|away| away <= OFF) {
        return None;
    }
    let rims = turned.rims.iter().map(|corners| {
        let (across, along) = split(minus(*corners.first()?, turned.center));
        let center = vector(turned.center) + axis.scale(along);
        Some(Rim {
            corners,
            center: [center.x, center.y, center.z],
            radius: across,
        })
    });
    Some(Grid {
        kind: Kind::Turned,
        surface,
        outward: turned.outward,
        axis,
        start,
        full: is_full(turned.sweep),
        rims: rims.collect::<Option<_>>()?,
        profile: Some(Profile {
            center: turned.center,
            ring,
            radius,
            start: turned.profile_start,
            whole: is_full(turned.profile_sweep),
        }),
        strips: &turned.faces,
        set: Some(turned.set),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;
