//! Extrusions that end at an offset of a curved face.
//!
//! The source ends the extrusion at a surface body that copies faces of the part at a distance.
//! SolidCraft's To Object takes one of the copied faces and an offset, and moves the surface of
//! that face by the offset, so the end follows the face. SolidCraft refuses a profile that reaches
//! past the offset surface.

use serde_json::Value;

use super::super::sketch::{along, dot, minus, number, unit, v3, V3};
use super::super::Context;
use super::place::{Cylinder, Sphere, Start};

/// The largest distance in millimeters between a measured offset and the stated one.
const SAME: f64 = 0.01;

/// The smallest share of the offset that lies along the extrusion. A surface that runs closer
/// than this along it gives no side for the offset.
const LEAST_ALONG: f64 = 0.05;

/// The point on a copied face that To Object picks, and the signed offset past it along `travel`.
pub(super) fn side(termination: &Value, ctx: &Context, travel: V3) -> Result<(V3, f64), String> {
    picks(termination, ctx, travel)?
        .into_iter()
        .next()
        .ok_or_else(runs_along)
}

fn runs_along() -> String {
    "its end surface runs along the extrusion".to_owned()
}

/// [`side`] for an end that states its place, and whether the profile meets the end surface only
/// once. The point is on the half of a cylinder that the stated place is on, where one is.
pub(super) fn placed_side(
    termination: &Value,
    ctx: &Context,
    travel: V3,
    start: &Start,
    far: bool,
) -> Result<(V3, f64, bool), String> {
    let picks = picks(termination, ctx, travel)?;
    let first = picks.first().copied().ok_or_else(runs_along)?;
    let source = termination.pointer("/faces/0/source");
    let distance = number(termination.get("distance")).unwrap_or(0.0);
    let read = |key: &str| source.and_then(|source| v3(source.get(key)));
    let radius = source
        .and_then(|source| number(source.get("radius")))
        .map(f64::abs);
    let kind = source
        .and_then(|source| source.get("kind"))
        .and_then(Value::as_str);
    // How far a point lies from `center`, across `axis` where there is one, along the travel.
    let ahead = |point: V3, center: V3, axis: Option<V3>| {
        let from = minus(point, center);
        let beside = axis.map_or(0.0, |axis| dot(from, axis) * dot(axis, travel));
        dot(from, travel) - beside
    };
    // The copy is larger than its source where it lies on the outer side of it.
    let copied = |radius: f64, forward: f64| {
        if (first.1 > 0.0) == (forward > 0.0) {
            radius + distance
        } else {
            radius - distance
        }
    };
    let (mut chosen, mut once) = (first, false);
    match (kind, radius) {
        (Some("cylinder"), Some(radius)) => {
            if let (Some(origin), Some(axis)) = (read("origin"), read("axis").and_then(unit)) {
                let settled = Cylinder {
                    origin,
                    axis,
                    radius: copied(radius, ahead(first.0, origin, Some(axis))),
                    band: None,
                    corners: Vec::new(),
                }
                .settle(travel, start, far);
                once = settled.once;
                chosen = picks
                    .iter()
                    .copied()
                    .find(|(point, _)| (ahead(*point, origin, Some(axis)) < 0.0) == settled.enters)
                    .unwrap_or(first);
            }
        }
        (Some("sphere"), Some(radius)) => {
            if let Some(center) = read("center") {
                let sphere = Sphere {
                    center,
                    radius: copied(radius, ahead(first.0, center, None)),
                    rims: None,
                };
                once = sphere.settle(travel, start, far).once;
            }
        }
        _ => {}
    }
    Ok((chosen.0, chosen.1, once))
}

/// A point on each copied face that is not along the travel, and the signed offset past it.
fn picks(termination: &Value, ctx: &Context, travel: V3) -> Result<Vec<(V3, f64)>, String> {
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
    let mut picks = Vec::new();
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
        if along.abs() >= LEAST_ALONG {
            picks.push((base, distance.copysign(along)));
        }
    }
    Ok(picks)
}

/// Why an end surface of several copied faces stops the history.
fn several() -> String {
    "it ends at a surface body that copies several different faces, which is not supported yet: SolidCraft ends an extrude on one face"
        .to_owned()
}

/// The point of the analytic surface `surface` nearest to `point`.
fn project(surface: &Value, point: V3) -> Option<V3> {
    let read = |key: &str| v3(surface.get(key));
    let radius = |key: &str| number(surface.get(key)).map(f64::abs);
    let from = |center: V3, radius: f64| {
        let out = unit(minus(point, center))?;
        Some(along(center, radius, out))
    };
    match surface.get("kind").and_then(Value::as_str)? {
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
