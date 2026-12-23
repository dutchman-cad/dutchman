//! Extrusions that end on a round face and may run past its rims.
//!
//! SolidCraft's To Object ends an extrusion on the whole cylinder of the picked face, and the end
//! follows the face. Where the profile meets the face itself, running past its bounds changes
//! nothing. Past a rim the cylinder goes on as the same surface, so there is still one place to
//! end; the stored result has to agree. Past a straight side the file does not show where the
//! source ends, so that stops.

use std::f64::consts::{PI, TAU};

use serde_json::{json, Value};

use super::super::face_profile::Patch;
use super::super::sketch::{cross, dot, minus, number, v3, V3};
use super::super::Context;

/// The smallest distance in millimeters that counts as clear of an edge or a surface.
const CLEAR: f64 = 1e-3;
/// How near (as a cosine) the travel is to square to the axis.
const SQUARE: f64 = 1e-9;
/// The share of the height of a face that a pick stays away from its rims.
const INSIDE: f64 = 0.1;

/// What a settled end is called until the extent is written.
pub(super) const SETTLED: &str = "round_end";

/// The round face a side ends on, where this module has to settle it: `None` leaves the end to
/// the other rules.
pub(super) fn face(
    feature: &Value,
    termination: &Value,
    ctx: &Context,
) -> Option<Result<Patch, String>> {
    match termination.get("kind").and_then(Value::as_str) {
        Some("to_round_face") => Some(
            Patch::read(termination).ok_or_else(|| "its end on a round face is malformed".into()),
        ),
        Some("to_face")
            if termination.get("extend") == Some(&Value::Bool(true))
                && number(termination.get("offset")).is_none_or(|offset| offset == 0.0) =>
        {
            let value = termination
                .get("face")
                .filter(|face| face.get("kind").and_then(Value::as_str) == Some("historical"))?
                .get("value")?;
            Patch::part(feature, value, ctx).map(Ok)
        }
        _ => None,
    }
}

/// The end with its pick settled, for the extent to write.
pub(super) fn settled([x, y, z]: V3) -> Value {
    json!({"kind": SETTLED, "point": {"x": x, "y": y, "z": z}})
}

/// The pick of a settled end.
pub(super) fn pick(termination: &Value) -> Result<V3, String> {
    v3(termination.get("point")).ok_or_else(|| "its end on a round face is malformed".to_owned())
}

/// Where a profile meets a round face.
#[derive(Debug)]
pub(super) struct Meeting {
    /// A point of the face that the profile runs toward.
    pub(super) point: V3,
    /// Whether some of the profile passes a rim of the face.
    pub(super) past_a_rim: bool,
}

/// Where a profile inside `corners`, at the start of the extrusion, meets the face along
/// `travel`. The reason of a refusal says which part of the profile misses the face.
pub(super) fn meet(face: &Patch, corners: &[V3], travel: V3) -> Result<Meeting, String> {
    if dot(travel, face.axis).abs() > SQUARE {
        return Err(
            "an extrude that runs along the round face it ends on, or at a slant to it, is not supported yet"
                .to_owned(),
        );
    }
    let beside = cross(face.axis, travel);
    let range = |direction: V3| {
        corners
            .iter()
            .map(|corner| dot(minus(*corner, face.origin), direction))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), at| {
                (low.min(at), high.max(at))
            })
    };
    let ((bottom, top), (left, right), (first, last)) =
        (range(face.axis), range(beside), range(travel));
    if ![bottom, top, left, right, first, last]
        .iter()
        .all(|at| at.is_finite())
    {
        return Err("its profile has no known outline to compare with the round face".to_owned());
    }
    let radius = face.radius;
    if left.abs().max(right.abs()) > radius - CLEAR {
        return Err(
            "part of its profile passes beside the whole cylinder of the round face it ends on, so that part has no end; this is not supported yet"
                .to_owned(),
        );
    }
    // How deep the cylinder is, to one side of its axis, over the width of the profile.
    let depth = |off: f64| (radius * radius - off * off).sqrt();
    let deepest = if left <= 0.0 && right >= 0.0 {
        radius
    } else {
        depth(left.abs().min(right.abs()))
    };
    let shallowest = depth(left.abs().max(right.abs()));
    let outside = last < -deepest - CLEAR;
    if !outside && !(first > -shallowest + CLEAR && last < shallowest - CLEAR) {
        return Err(if first > shallowest - CLEAR {
            "the round face it ends on is not on the side it runs to"
        } else {
            "part of its profile starts inside the cylinder of the round face it ends on and part outside; this is not supported yet"
        }
        .to_owned());
    }
    // Angles about the axis, from the travel toward `beside`.
    let near = [PI - (right / radius).asin(), PI - (left / radius).asin()];
    let far = [(left / radius).asin(), (right / radius).asin()];
    let start = dot(face.from, beside).atan2(dot(face.from, travel));
    let slack = CLEAR / radius;
    // The turn from the start of the face to the middle of the profile, where all of it meets
    // the face.
    let covers = |[from, to]: [f64; 2]| {
        let mut on = (from - start).rem_euclid(TAU);
        if TAU - on < slack {
            on -= TAU;
        }
        (face.whole() || on + (to - from) <= face.turn + slack).then_some(on + (to - from) / 2.0)
    };
    let Some(turn) = covers(if outside { near } else { far }) else {
        return Err(if outside && covers(far).is_some() {
            "the round face it ends on is the far side of its cylinder, and the file does not show whether the extrude stops at the near side first; this is not supported yet"
        } else {
            "part of its profile passes a straight side of the round face it ends on, and the file does not show where that part ends; this is not supported yet"
        }
        .to_owned());
    };
    let margin = (face.high - face.low) * INSIDE;
    let (low, high) = (bottom.max(face.low), top.min(face.high));
    let height = ((low + high) / 2.0).clamp(face.low + margin, face.high - margin);
    Ok(Meeting {
        point: face.at(turn, height),
        past_a_rim: bottom < face.low - CLEAR || top > face.high + CLEAR,
    })
}

#[cfg(test)]
mod tests;
