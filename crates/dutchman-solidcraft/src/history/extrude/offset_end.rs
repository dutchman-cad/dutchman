//! Extrusions that end at an offset of a curved face.
//!
//! The source ends the extrusion at a surface body that copies faces of the part at a distance.
//! SolidCraft's To Object takes one of the copied faces and an offset, and moves the surface of
//! that face by the offset, so the end follows the face. SolidCraft carries that surface on past the
//! edges of the face, and refuses only a profile the surface never crosses.

use serde_json::Value;

use super::super::offset_surface::project;
use super::super::sketch::{dot, minus, number, V3};
use super::super::Context;

/// The largest distance in millimeters between a measured offset and the stated one.
const SAME: f64 = 0.01;

/// The smallest share of the offset that lies along the extrusion. A surface that runs closer
/// than this along it gives no side for the offset.
const LEAST_ALONG: f64 = 0.05;

/// The point on a copied face that To Object picks, and the signed offset past it along `travel`.
pub(super) fn side(termination: &Value, ctx: &Context, travel: V3) -> Result<(V3, f64), String> {
    let malformed = "its end at an offset surface is malformed";
    let faces = termination
        .get("faces")
        .and_then(Value::as_array)
        .ok_or(malformed)?;
    let distance = number(termination.get("distance"))
        .filter(|distance| *distance > 0.0)
        .ok_or("its end at an offset surface has no distance")?;
    let first = faces.first().ok_or(malformed)?;
    let source = first.get("source").ok_or(malformed)?;
    if source.get("kind").and_then(Value::as_str) == Some("plane") {
        return Err(several());
    }
    if !crate::VersionGate::OffsetSurfaceEnd.supported(ctx.target_version) {
        return Err(
            "an extrude ending at an offset of a curved face needs SolidCraft 0.65 or newer; choose a newer target to keep this feature editable"
                .to_owned(),
        );
    }
    let mut pick = None;
    for face in faces {
        let id = face.get("face").and_then(Value::as_str).ok_or(malformed)?;
        let point = super::super::faces::interior_point(ctx, id)
            .ok_or("its end surface has no interior point to measure from")?;
        let base = project(source, point).ok_or(malformed)?;
        let away: V3 = minus(point, base);
        if (dot(away, away).sqrt() - distance).abs() > SAME {
            return Err(several());
        }
        let along = dot(away, travel) / distance;
        if pick.is_none() && along.abs() >= LEAST_ALONG {
            pick = Some((base, distance.copysign(along)));
        }
    }
    pick.ok_or_else(|| "its end surface runs along the extrusion".to_owned())
}

/// Why an end surface of several copied faces stops the history.
fn several() -> String {
    "it ends at a surface body that copies several different faces, which is not supported yet: SolidCraft ends an extrude on one face, and that the whole profile lies over one of them is not proven"
        .to_owned()
}

#[cfg(test)]
mod tests;
