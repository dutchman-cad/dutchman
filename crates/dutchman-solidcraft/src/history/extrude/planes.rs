//! Extrusions that end at a plane at a slant to their sketch.
//!
//! SolidCraft's To Object and From Object take a construction plane and follow its slope, so the
//! material is what lies between the two planes, or between the sketch and one plane.

use serde_json::{json, Map, Value};

use super::super::sketch::{dot, number, unit, v3, V3};
use super::super::Context;
use super::ALONG_NORMAL;

/// The smallest absolute cosine between a limiting plane's normal and the sketch normal. SolidCraft
/// starts an extrusion at a level, not on the plane, when it runs closer than this along it.
const LEAST_SLOPE: f64 = 0.1;

/// A distance in millimeters below which two heights are the same.
const SAME: f64 = 1e-6;

/// A limiting plane of the design, with a unit normal.
struct Limit {
    origin: V3,
    normal: V3,
    x: V3,
}

/// What the sketch gives the planes to be measured against.
pub(super) struct Base {
    pub normal: V3,
    pub forward: bool,
    /// Why the rest of the feature cannot take a slanted end, when it cannot.
    pub unfit: Option<&'static str>,
}

/// The SolidCraft extent of an extrusion whose plane ends include a slanted one, or `None` when the
/// ordinary mapping reads it. `samples` gives points on the profile boundary, on the sketch.
pub(super) fn extent(
    extent: Option<&Value>,
    base: &Base,
    target: crate::SolidCraftVersion,
    samples: impl FnOnce() -> Option<Vec<V3>>,
) -> Result<Option<Map<String, Value>>, String> {
    let Some(extent) = extent else {
        return Ok(None);
    };
    let sides: &[&str] = match extent.get("kind").and_then(Value::as_str) {
        Some("one_sided") => &["side"],
        Some("two_sided") => &["first", "second"],
        _ => return Ok(None),
    };
    let mut planes = Vec::new();
    for side in sides {
        let Some(termination) = extent
            .get(side)
            .and_then(|side| side.get("termination"))
            .filter(|end| end.get("kind").and_then(Value::as_str) == Some("to_plane"))
        else {
            return Ok(None);
        };
        planes.push(limit(termination.get("plane"))?);
    }
    if planes
        .iter()
        .all(|plane| dot(plane.normal, base.normal).abs() >= ALONG_NORMAL)
    {
        return Ok(None);
    }
    if let Some(why) = base.unfit {
        return Err(format!(
            "an extrude to a plane at a slant to its sketch is not supported yet {why}"
        ));
    }
    if sides.iter().any(|side| {
        extent
            .get(side)
            .and_then(|side| number(side.get("draft")))
            .is_some_and(|draft| draft != 0.0)
    }) {
        return Err("a taper to a plane at a slant to the sketch is not supported yet".to_owned());
    }
    if planes
        .iter()
        .any(|plane| dot(plane.normal, base.normal).abs() < LEAST_SLOPE)
    {
        return Err(
            "its limiting plane runs almost along the extrusion, which is not supported yet"
                .to_owned(),
        );
    }
    if !crate::VersionGate::SlantedPlaneExtent.supported(target) {
        return Err("an extrude to a plane at a slant to its sketch needs SolidCraft 0.60 or newer; choose a newer target to keep this feature editable".to_owned());
    }
    let samples = samples()
        .filter(|samples| !samples.is_empty())
        .ok_or("an extrude to a slanted plane needs resolved profile boundary samples")?;
    // The first side ends along the direction, so it is To Object; a second one is From Object.
    let mut planes = planes.into_iter();
    let to = planes.next().ok_or("its extent has no side")?;
    let from = planes.next();
    // The height above the sketch, along its normal, of `plane` over the sketch point `point`.
    let height = |plane: &Limit, point: &V3| {
        let offset: V3 = std::array::from_fn(|i| plane.origin[i] - point[i]);
        dot(offset, plane.normal) / dot(base.normal, plane.normal)
    };
    let travel = if base.forward { 1.0 } else { -1.0 };
    let (mut ahead, mut behind) = (false, false);
    for point in &samples {
        let start = from.as_ref().map_or(0.0, |plane| height(plane, point));
        let gap = height(&to, point) - start;
        if !gap.is_finite() {
            return Err("the position of its limiting plane is not usable".to_owned());
        }
        ahead |= gap > SAME;
        behind |= gap < -SAME;
    }
    if ahead && behind {
        return Err(if from.is_some() {
            "its limiting planes cross over the profile, so part of it would have no extent"
        } else {
            "its limiting plane crosses the sketch inside the profile, so part of it would have no extent"
        }
        .to_owned());
    }
    if !ahead && !behind {
        return Err("both ends of its span are at the same place, so it has no length".to_owned());
    }
    // With two planes the material lies between them, whichever way the source runs.
    if from.is_none() && (if ahead { 1.0 } else { -1.0 }) != travel {
        return Err("its terminating plane is not along the selected extrude side".to_owned());
    }
    let mut out = Map::new();
    out.insert(
        "direction".to_owned(),
        json!(if base.forward { "positive" } else { "negative" }),
    );
    out.insert("distance".to_owned(), json!("0 mm"));
    out.insert("to".to_owned(), json!(to.origin));
    out.insert("to_ref".to_owned(), reference(&to));
    if let Some(from) = from {
        out.insert("from".to_owned(), json!(from.origin));
        out.insert("from_ref".to_owned(), reference(&from));
    }
    Ok(Some(out))
}

fn limit(plane: Option<&Value>) -> Result<Limit, String> {
    let plane = plane.ok_or("its terminating plane is missing")?;
    let origin = v3(plane.get("origin")).ok_or("its terminating plane origin is malformed")?;
    let normal = v3(plane.get("normal"))
        .and_then(unit)
        .ok_or("its terminating plane normal is malformed")?;
    let stated = v3(plane.get("u_axis")).ok_or("its terminating plane axes are malformed")?;
    let along = dot(stated, normal);
    let x = unit(std::array::from_fn(|i| stated[i] - along * normal[i]))
        .ok_or("its terminating plane axes are malformed")?;
    Ok(Limit { origin, normal, x })
}

/// The plane as a SolidCraft object reference.
fn reference(plane: &Limit) -> Value {
    let (n, x) = (plane.normal, plane.x);
    let y = [
        n[1] * x[2] - n[2] * x[1],
        n[2] * x[0] - n[0] * x[2],
        n[0] * x[1] - n[1] * x[0],
    ];
    json!({"type": "plane", "plane": {"type": "custom", "plane": {
        "origin": plane.origin, "x_dir": x, "y_dir": y}}})
}

#[cfg(test)]
mod tests;
