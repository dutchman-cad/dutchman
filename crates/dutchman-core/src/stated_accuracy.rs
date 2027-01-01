//! How exact a SketchUp shape is, for writers that state an accuracy with it.
//!
//! SketchUp takes points nearer than 0.001 inch as one, and the reader keeps a face flat when its
//! corners are off the plane by a little. A target told that such a shape is exact to a millionth
//! of a millimeter works hard to repair every corner. So we measure how far the corners are from
//! the surfaces and the curves that meet there, and how far an arc is from the faces beside it, and
//! state a value with room above that. Nothing is moved, and the model's own tolerances stay as they
//! are, since our checks and the STEP writer decide by them.

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;

use std::collections::HashMap;

use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::CadIr;

/// What the ids of a SketchUp model start with.
const SKETCHUP: &str = "skp:";

/// The most we state, in millimeters: 0.001 inch, within which SketchUp takes two points as one.
const MOST: f64 = 0.0254;

/// How many times the measured distance we state. SolidCraft still repairs an edge that is off by
/// more than a part of the stated value: a body with corners off by 0.0009 mm opened in 351 seconds
/// as exact to 0.000001 mm, in 126 to 0.001 mm, and in 20 to 0.01 mm, always the same shape.
const ROOM: f64 = 20.0;

/// How many times shorter than the shortest edge the value has to be, as a target may take corners
/// nearer than the accuracy as one.
const BELOW_EDGES: f64 = 4.0;

/// How many equal steps we divide an arc into, to measure it where they meet. Few arcs are longer
/// than half a turn, so hardly any of one is farther off than the farthest of those points.
const ARC_STEPS: u32 = 16;

/// The accuracy to state for a SketchUp model, in millimeters: 20 times how far its corners and arcs
/// are from the surfaces and curves they lie on, rounded up to two digits, and at most 0.0254. It is
/// less where an edge is so short that its ends could be taken as one, but never less than that
/// distance. `None` when the model's own tolerance already covers the distance, and for a model of
/// any other format.
pub fn stated_accuracy(ir: &CadIr) -> Option<f64> {
    let mut bodies = ir.geometry.bodies.iter();
    if ir.geometry.bodies.is_empty() || !bodies.all(|body| body.id.as_str().starts_with(SKETCHUP)) {
        return None;
    }
    let (off, shortest) = measured(ir);
    if off <= ir.tolerances.linear.get() {
        return None;
    }
    let wanted = (off * ROOM).min(shortest / BELOW_EDGES);
    Some(rounded_up(wanted.max(off).min(MOST)))
}

/// Up to two digits, for a value above zero.
fn rounded_up(value: f64) -> f64 {
    let step = 10_f64.powf(value.log10().floor() - 1.0);
    // The product can land just below the value.
    ((value / step).ceil() * step).max(value).min(MOST)
}

/// Where an edge is measured.
struct Along<'a> {
    ends: [Point3; 2],
    /// The circle and the angles at the ends, for an arc. A straight edge is no farther from a
    /// flat face than its ends are.
    arc: Option<(&'a CircleCurve, [f64; 2])>,
}

/// The farthest that a corner is from the curve of an edge that ends there, or that an edge is from
/// the surface of a face it bounds, and how far apart the ends of the shortest edge are. A round rim
/// keeps only two of its corners, so its arcs are measured between them too. What has no place, or a
/// shape we can't measure, is passed over.
fn measured(ir: &CadIr) -> (f64, f64) {
    let geometry = &ir.geometry;
    let points: HashMap<&str, Point3> = geometry
        .points
        .iter()
        .map(|point| (point.id.as_str(), point.position().get()))
        .collect();
    let corners: HashMap<&str, Point3> = geometry
        .vertices
        .iter()
        .filter_map(|vertex| Some((vertex.id.as_str(), *points.get(vertex.point.as_str())?)))
        .collect();
    let curves: HashMap<&str, &CurveGeometry> = geometry
        .curves
        .iter()
        .map(|curve| (curve.id.as_str(), &curve.geometry))
        .collect();
    let (mut off, mut shortest) = (0.0_f64, f64::INFINITY);
    let mut edges: HashMap<&str, Along> = HashMap::with_capacity(geometry.edges.len());
    for edge in &geometry.edges {
        let Some(ends) = &edge.ends else { continue };
        let start = corners.get(ends.start.as_str()).copied();
        let end = corners.get(ends.end.as_str()).copied();
        let Some((start, end)) = start.zip(end) else {
            continue;
        };
        // A full circle ends where it starts.
        if ends.start != ends.end {
            shortest = shortest.min(start.distance(end));
        }
        let curve = edge.carrier.curve();
        let curve = curve.and_then(|curve| curves.get(curve.as_str()).copied());
        let mut arc = None;
        if let Some(CurveGeometry::Solved(curve)) = curve {
            for at in [start, end] {
                off = off.max(from_curve(curve, at).unwrap_or(0.0));
            }
            if let SolvedCurveGeometry::Circle(circle) = curve {
                arc = edge.param_range().map(|range| (circle, range.get()));
            }
        }
        let ends = [start, end];
        edges.insert(edge.id.as_str(), Along { ends, arc });
    }
    let surfaces: HashMap<&str, &SurfaceGeometry> = geometry
        .surfaces
        .iter()
        .map(|surface| (surface.id.as_str(), &surface.geometry))
        .collect();
    let faces: HashMap<&str, &SurfaceGeometry> = geometry
        .faces
        .iter()
        .filter_map(|face| Some((face.id.as_str(), *surfaces.get(face.surface.as_str())?)))
        .collect();
    let loops: HashMap<&str, &SurfaceGeometry> = geometry
        .loops
        .iter()
        .filter_map(|bound| Some((bound.id.as_str(), *faces.get(bound.face.as_str())?)))
        .collect();
    for coedge in &geometry.coedges {
        let surface = loops.get(coedge.owner_loop.as_str()).copied();
        let edge = edges.get(coedge.edge.as_str());
        let Some((SurfaceGeometry::Solved(surface), edge)) = surface.zip(edge) else {
            continue;
        };
        let arc = edge.arc.into_iter();
        let between = arc.flat_map(|(circle, range)| between(circle, range));
        for at in edge.ends.into_iter().chain(between) {
            off = off.max(from_surface(surface, at).unwrap_or(0.0));
        }
    }
    (off, shortest)
}

/// The points between the ends of an arc, which is given by the angles there.
fn between(circle: &CircleCurve, [from, to]: [f64; 2]) -> impl Iterator<Item = Point3> {
    let (center, radius) = (circle.center().get(), circle.radius().get());
    let axis = *circle.frame().axis().as_raw();
    let start = *circle.frame().reference().as_raw();
    let (out, side) = (start.scale(radius), axis.cross(start).scale(radius));
    (1..ARC_STEPS).map(move |step| {
        let angle = from + (to - from) * f64::from(step) / f64::from(ARC_STEPS);
        let (sin, cos) = angle.sin_cos();
        center.translated(out, cos).translated(side, sin)
    })
}

/// How far a point is from an axis, and how far along it.
fn beside(at: Point3, origin: Point3, axis: &Vector3) -> (f64, f64) {
    let from = at.vector_from(origin);
    (from.cross(*axis).norm(), from.dot(*axis))
}

/// The distance to a line or a circle. The adapter writes no other curve.
fn from_curve(curve: &SolvedCurveGeometry, at: Point3) -> Option<f64> {
    match curve {
        SolvedCurveGeometry::Line(line) => {
            Some(beside(at, line.origin().get(), line.direction().as_raw()).0)
        }
        SolvedCurveGeometry::Circle(circle) => {
            let axis = circle.frame().axis().as_raw();
            let (out, along) = beside(at, circle.center().get(), axis);
            Some((out - circle.radius().get()).hypot(along))
        }
        _ => None,
    }
}

/// The distance to a flat or a round surface. The adapter writes no other one.
fn from_surface(surface: &SolvedSurfaceGeometry, at: Point3) -> Option<f64> {
    match surface {
        SolvedSurfaceGeometry::Plane(plane) => {
            let axis = plane.frame().axis().as_raw();
            Some(beside(at, plane.origin().get(), axis).1.abs())
        }
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            let axis = cylinder.frame().axis().as_raw();
            let (out, _) = beside(at, cylinder.origin().get(), axis);
            Some((out - cylinder.radius().get()).abs())
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            // One that is not round across its axis has no such simple distance.
            if (cone.ratio().get() - 1.0).abs() > f64::EPSILON {
                return None;
            }
            let (out, along) = beside(at, cone.origin().get(), cone.frame().axis().as_raw());
            let (sin, cos) = cone.half_angle().get().sin_cos();
            // Past its tip, the cone opens again on the other side.
            let radius_across = (cone.radius().get() * cos + along * sin).abs();
            Some((out * cos.abs() - radius_across).abs())
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let out = at.distance(sphere.center().get());
            Some((out - sphere.radius().get().abs()).abs())
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            let axis = torus.frame().axis().as_raw();
            let (out, along) = beside(at, torus.center().get(), axis);
            let tube = (out - torus.major_radius().get()).hypot(along);
            Some((tube - torus.minor_radius().get().abs()).abs())
        }
        _ => None,
    }
}
