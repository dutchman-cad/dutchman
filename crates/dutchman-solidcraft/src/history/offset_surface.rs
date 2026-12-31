//! The surface body an offset step makes, as SolidCraft's Offset Surface.
//!
//! The projection states this step only where the design stores the body it makes: each face of
//! that body and the surface it is the offset of. SolidCraft picks a face by a point on it, so
//! each pick is a point inside the stored face, carried back onto its source surface. The result
//! stays a surface body, which SolidCraft's Join, Cut and Intersect do not take. A step that
//! cannot be written here stays left out, as construction geometry that changes no solid.

use serde_json::{json, Value};

use super::sketch::{along, dot, minus, number, unit, v3, V3};
use super::{faces, name, operation, operation_kind, Context};

/// The largest distance in millimeters between a measured offset and the stated one.
const SAME: f64 = 0.01;

/// The point to pick on each copied face, and the signed distance along the face normals.
fn picks(surface: &Value, ctx: &Context) -> Option<(Vec<V3>, f64)> {
    if !crate::VersionGate::OffsetSurfaceBody.supported(ctx.target_version) {
        return None;
    }
    let distance = number(surface.get("distance")).filter(|distance| *distance != 0.0)?;
    let faces = surface.get("faces")?.as_array()?;
    // Without the corner control, faces that meet at a sharp edge come apart.
    if faces.is_empty()
        || (faces.len() > 1
            && !crate::VersionGate::OffsetSurfaceCorners.supported(ctx.target_version))
    {
        return None;
    }
    let points = faces
        .iter()
        .map(|face| {
            let point = faces::interior_point(ctx, face.get("face")?.as_str()?)?;
            let base = project(face.get("source")?, point)?;
            let away: V3 = minus(point, base);
            ((dot(away, away).sqrt() - distance.abs()).abs() <= SAME).then_some(base)
        })
        .collect::<Option<Vec<_>>>()?;
    Some((points, distance))
}

/// Whether `feature` is an offset step whose surface body can be written for this target.
pub(super) fn builds(feature: &Value, ctx: &Context) -> bool {
    operation_kind(feature) == Some("surface_offset") && picks(operation(feature), ctx).is_some()
}

pub(super) fn map(feature: &Value, surface: &Value, ctx: &mut Context) -> Result<Value, String> {
    let (points, distance) =
        picks(surface, ctx).ok_or("its offset surface cannot be placed on the faces it copies")?;
    let corners = points.len() > 1;
    let id = ctx.id();
    let step = name(feature)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("OffsetSurface{id}"));
    let body = format!("{step} surface {id}");
    if surface.get("hidden").and_then(Value::as_bool) == Some(true) {
        ctx.hidden_surfaces.push(body.clone());
    }
    if let Some(stored) = surface.get("body").and_then(Value::as_str) {
        ctx.surface_bodies.push((id, stored.to_owned()));
    }
    let mut row = json!({
        "id": id,
        "type": "surface_offset",
        "name": step,
        "suppressed": false,
        "faces": points,
        "distance": format!("{distance} mm"),
        "stays_surface": true,
        "body_names": [body],
    });
    if let Some(fields) = row.as_object_mut().filter(|_| corners) {
        fields.insert("corners".to_owned(), json!("extended"));
    }
    Ok(row)
}

/// The point of the analytic surface `surface` nearest to `point`.
pub(super) fn project(surface: &Value, point: V3) -> Option<V3> {
    let read = |key: &str| v3(surface.get(key));
    let radius = |key: &str| number(surface.get(key)).map(f64::abs);
    let from = |center: V3, radius: f64| {
        let out = unit(minus(point, center))?;
        Some(along(center, radius, out))
    };
    match surface.get("kind").and_then(Value::as_str)? {
        "plane" => {
            let (origin, normal) = (read("origin")?, unit(read("normal")?)?);
            let height = dot(minus(point, origin), normal);
            Some(along(point, -height, normal))
        }
        "cylinder" => {
            let (origin, axis) = (read("origin")?, unit(read("axis")?)?);
            let height = dot(minus(point, origin), axis);
            from(along(origin, height, axis), radius("radius")?)
        }
        "sphere" => from(read("center")?, radius("radius")?),
        "torus" => {
            let (center, axis) = (read("center")?, unit(read("axis")?)?);
            let between: V3 = minus(point, center);
            let height = dot(between, axis);
            let out = unit(along(between, -height, axis))?;
            let major = number(surface.get("major_radius"))?;
            from(along(center, major, out), radius("minor_radius")?)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
