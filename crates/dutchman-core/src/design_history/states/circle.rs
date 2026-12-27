//! A closed ring whose own curve is absent can still be stated exactly by its two faces.
//! Only a cylinder cut square by a plane supplies a circle; samples never supply its radius.

use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

type V3 = [f64; 3];
// Match the blend proof's position and direction tolerances, including displacement of
// the entire rim when the two stored directions differ by serialization roundoff.
const POSITION: f64 = 1e-6;
const DIRECTION: f64 = 1e-6;

fn dot(a: V3, b: V3) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

fn cross([a, b, c]: V3, [d, e, f]: V3) -> V3 {
    [b * f - c * e, c * d - a * f, a * e - b * d]
}

fn sub([a, b, c]: V3, [d, e, f]: V3) -> V3 {
    [a - d, b - e, c - f]
}

fn along([a, b, c]: V3, [x, y, z]: V3, by: f64) -> V3 {
    [a + by * x, b + by * y, c + by * z]
}

fn unit(v: V3) -> Option<V3> {
    let length = dot(v, v).sqrt();
    (length.is_finite() && length > 1e-12).then(|| v.map(|v| v / length))
}

fn xyz(value: &Value) -> Option<V3> {
    let number = |key| value.get(key)?.as_f64().filter(|v| v.is_finite());
    Some([number("x")?, number("y")?, number("z")?])
}

fn point([x, y, z]: V3) -> Value {
    json!({"x": x, "y": y, "z": z})
}

fn placed_point(transform: Transform, [x, y, z]: V3) -> Option<V3> {
    let p = transform
        .apply_point(cadmpeg_ir::math::Point3::new(x, y, z))?
        .get();
    Some([p.x, p.y, p.z])
}

fn placed_vector(transform: Transform, [x, y, z]: V3) -> Option<V3> {
    let p = transform
        .apply_vector(cadmpeg_ir::math::Vector3::new(x, y, z))?
        .get();
    Some([p.x, p.y, p.z])
}

/// `surfaces` come only from the two distinct faces incident to this edge in this state.
/// The caller also proves that one face uses the edge as a complete ring.
pub(super) fn sample(ir: &CadIr, id: &str, body: &str, surfaces: [&Value; 2]) -> Option<Value> {
    let edge = ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str() == id)?;
    // An explicit curve, even one we cannot evaluate, is evidence we must not overwrite.
    if edge.curve().is_some() || edge.param_range().is_some() {
        return None;
    }
    let [a, b] = surfaces;
    let (plane, cylinder) = match (a.get("kind")?.as_str()?, b.get("kind")?.as_str()?) {
        ("plane", "cylinder") => (a, b),
        ("cylinder", "plane") => (b, a),
        _ => return None,
    };
    let axis = unit(xyz(cylinder.get("axis")?)?)?;
    let normal = unit(xyz(plane.get("normal")?)?)?;
    let radius = cylinder
        .get("radius")?
        .as_f64()
        .filter(|r| r.is_finite() && *r > POSITION)?;
    let tilt = cross(axis, normal);
    let sine = dot(tilt, tilt).sqrt();
    if sine > DIRECTION || sine * radius > POSITION {
        return None;
    }
    let origin = xyz(cylinder.get("origin")?)?;
    let plane_origin = xyz(plane.get("origin")?)?;
    let height = dot(sub(plane_origin, origin), normal) / dot(axis, normal);
    let center = along(origin, axis, height);
    let on_circle = |p| {
        let offset = sub(p, center);
        dot(offset, axis).abs() <= POSITION
            && (dot(offset, offset).sqrt() - radius).abs() <= POSITION
    };
    let position = |id: &cadmpeg_ir::ids::VertexId| {
        let vertex = ir.geometry.vertices.iter().find(|v| v.id == *id)?;
        let p = ir
            .geometry
            .points
            .iter()
            .find(|p| p.id == vertex.point)?
            .position()
            .get();
        Some([p.x, p.y, p.z])
    };
    let (start, end) = if edge.ends.is_some() {
        let start = position(edge.start()?)?;
        let end = position(edge.end()?)?;
        let gap = sub(start, end);
        if dot(gap, gap).sqrt() > POSITION || !on_circle(start) || !on_circle(end) {
            return None;
        }
        (start, end)
    } else {
        // A whole ring has no distinguished seam. Use the cylinder's stated reference.
        let reference = unit(xyz(cylinder.get("ref_direction")?)?)?;
        if dot(reference, axis).abs() > DIRECTION {
            return None;
        }
        let seam = along(center, reference, radius);
        if !on_circle(seam) {
            return None;
        }
        (seam, seam)
    };
    let radial = unit(sub(start, center))?;
    let interior = along(center, sub(center, start), 1.0);
    let tangent = unit(cross(axis, sub(interior, center)))?;
    let transform = ir
        .geometry
        .bodies
        .iter()
        .find(|row| row.id.as_str() == body)?
        .transform
        .unwrap_or_else(Transform::identity);
    if !crate::input_edges::rigid(transform) {
        return None;
    }
    let center = placed_point(transform, center)?;
    let axis = unit(placed_vector(transform, axis)?)?;
    let reference = unit(placed_vector(transform, radial)?)?;
    Some(
        json!({"edge": id, "start": point(placed_point(transform, start)?),
        "end": point(placed_point(transform, end)?),
        "interior": point(placed_point(transform, interior)?),
        "tangent": point(unit(placed_vector(transform, tangent)?)?),
        "curve_kind": "circle", "faces": [], "supports": [],
        "carrier": {"source": "incident_surfaces", "range": [0.0, std::f64::consts::TAU], "curve": {
            "kind": "circle", "center": point(center), "axis": point(axis),
            "ref_direction": point(reference), "radius": radius}}}),
    )
}
