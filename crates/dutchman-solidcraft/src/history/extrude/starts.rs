//! Extrusions that start at a face or a plane away from their sketch.
//!
//! SolidCraft's From Object follows a face. Where it cannot take the source's face, a start
//! parallel to the sketch is one height along the sketch normal, and a start offset gives the
//! same shape. The link to the face is then lost, which the report says.

use dutchman_core::{Report, Severity};
use serde_json::{json, Value};

use super::super::sketch::{dot, minus, number, unit, v3, Mapped, V3};
use super::super::{describe, faces, Context};
use super::ALONG_NORMAL;

/// Marks an extrude whose start face became a start offset. [`note`] takes it off.
pub(super) const START_NOTE: &str = "_start_note";

/// A distance in millimeters below which two heights are the same.
const SAME: f64 = 1e-9;

/// The code of the report entry about a start face that is no longer followed.
const CODE: &str = "history/start-face-fixed";

/// An extrusion whose start is a height above its sketch.
pub(super) struct Level {
    /// The definition with the start as an offset from the sketch plane, along its normal.
    pub definition: Value,
    /// Whether the start no longer follows a face.
    pub lost: bool,
}

/// The extrusion with its start as an offset from the sketch, or `None` when the ordinary
/// mapping reads the start as it is. `sketch_feature` is the sketch the profile is written in.
pub(super) fn level(
    feature: &Value,
    definition: &Value,
    sketch: &Mapped,
    sketch_feature: u64,
    forward: bool,
    preceding: &[Value],
    ctx: &Context,
) -> Result<Option<Level>, String> {
    let Some(start) = definition.get("start") else {
        return Ok(None);
    };
    let needed = ends_need_a_height(definition, forward);
    let height = |point: V3| dot(minus(point, sketch.origin), sketch.normal);
    match start.get("kind").and_then(Value::as_str) {
        Some("from_face") => {}
        Some("from_plane") if needed => {
            let plane = start.get("plane");
            let read = |key: &str| v3(plane.and_then(|plane| plane.get(key)));
            let (Some(origin), Some(normal)) = (read("origin"), read("normal").and_then(unit))
            else {
                return Ok(None);
            };
            if dot(normal, sketch.normal).abs() < ALONG_NORMAL {
                return Ok(None);
            }
            return Ok(Some(Level {
                definition: with_offset(definition, height(origin), None)?,
                lost: false,
            }));
        }
        _ => return Ok(None),
    }
    let face = start.get("face");
    let offset = number(start.get("offset")).unwrap_or(0.0);
    let historical =
        face.and_then(|face| face.get("kind")).and_then(Value::as_str) == Some("historical");
    // The ordinary mapping writes this one as a height already.
    if historical && offset != 0.0 && !needed {
        return Ok(None);
    }
    let slanted = crate::VersionGate::SlantedFaceExtent.supported(ctx.target_version);
    let (base, picked) = match faces::pick(ctx, feature, face, sketch.normal, slanted) {
        // A slanted start has no single height; From Object follows its slope.
        Ok((_, true)) => return Ok(None),
        Ok((point, false)) => (height(point), true),
        Err(reason) => {
            if let Some(kind) =
                faces::surface_kind(ctx, feature, face).filter(|kind| *kind != "plane")
            {
                return Err(curved(kind));
            }
            let Ok((point, normal)) = faces::start_plane(ctx, feature, face) else {
                return Ok(None);
            };
            if dot(normal, sketch.normal).abs() < ALONG_NORMAL {
                // An older target names the release that takes the slanted face.
                return if slanted {
                    Err(format!(
                        "an extrude starting on a flat (plane) face at a slant to its sketch is \
                         not supported yet for this face: {reason}"
                    ))
                } else {
                    Ok(None)
                };
            }
            (height(point), false)
        }
    };
    // The offset runs along the travel, whichever way the face looks.
    let at = base + if forward { offset } else { -offset };
    if !at.is_finite() {
        return Err("the position of its start face is not usable".to_owned());
    }
    let refused_helper = !forward
        && at.abs() > SAME
        && straight_blind(definition)
        && !helper_fits(feature, definition, sketch_feature, preceding, ctx);
    if picked && !needed && !refused_helper {
        return Ok(None);
    }
    // A parameter gives the whole height only for a face on the sketch plane. Its sign is
    // stated along the travel, and the height runs along the normal.
    let parameter = (base.abs() <= SAME)
        .then(|| {
            let name = start.get("parameter")?.as_str()?;
            let negated = start.get("parameter_negated")?.as_bool()?;
            Some((name, negated != !forward))
        })
        .flatten();
    Ok(Some(Level {
        definition: with_offset(definition, at, parameter)?,
        lost: true,
    }))
}

/// Why a start on a curved face stops the history.
fn curved(kind: &str) -> String {
    format!(
        "an extrude starting on a curved ({kind}) face is not supported yet: SolidCraft starts at \
         one level there and does not follow the surface"
    )
}

/// Reports a start face that became a start offset, and takes the mark off the extrude.
pub(in crate::history) fn note(feature: &Value, mapped: &mut Value, report: &mut Report) {
    if take_note(mapped) {
        report.push_coded(
            Severity::Info,
            describe(feature),
            CODE,
            "it starts at a face in the source and now starts at a fixed distance from its \
             sketch, which is where that face lies; the link to the face isn't kept",
        );
    }
}

/// Takes the mark for [`note`] off an extrude, and says whether it was there.
pub(super) fn take_note(mapped: &mut Value) -> bool {
    mapped
        .as_object_mut()
        .and_then(|fields| fields.remove(START_NOTE))
        .is_some()
}

/// Marks an extrude for [`note`].
pub(super) fn mark(mapped: &mut Value) {
    if let Some(fields) = mapped.as_object_mut() {
        fields.insert(START_NOTE.to_owned(), Value::Bool(true));
    }
}

fn with_offset(
    definition: &Value,
    offset: f64,
    parameter: Option<(&str, bool)>,
) -> Result<Value, String> {
    if !offset.is_finite() {
        return Err("the position of its start plane is not usable".to_owned());
    }
    let mut start = json!({"kind": "offset_profile_plane", "offset": offset});
    if let (Some((name, negated)), Some(fields)) = (parameter, start.as_object_mut()) {
        fields.insert("parameter".to_owned(), json!(name));
        fields.insert("parameter_negated".to_owned(), json!(negated));
    }
    let mut out = definition.clone();
    out.as_object_mut()
        .ok_or("its extrude definition is malformed")?
        .insert("start".to_owned(), start);
    Ok(out)
}

/// Whether an end is measured from the height of the start: two ends on one side of it, a
/// point, the next face, or the first of several faces.
fn ends_need_a_height(definition: &Value, forward: bool) -> bool {
    let extent = definition.get("extent");
    matches!(super::same_side_span(extent, forward), Ok(Some(_)))
        || super::SIDES.iter().any(|side| {
            let end = extent
                .and_then(|extent| extent.get(side))
                .and_then(|side| side.get("termination"));
            match end.and_then(|end| end.get("kind")).and_then(Value::as_str) {
                Some("to_vertex" | "through_next") => true,
                Some("to_shape") => end
                    .and_then(|end| end.pointer("/target/value/faces"))
                    .and_then(Value::as_array)
                    .is_some_and(|faces| faces.len() > 1),
                _ => false,
            }
        })
}

/// Whether the extrude runs one set distance to one side, without a taper.
fn straight_blind(definition: &Value) -> bool {
    definition.pointer("/extent/kind").and_then(Value::as_str) == Some("one_sided")
        && definition
            .pointer("/extent/side/termination/kind")
            .and_then(Value::as_str)
            == Some("blind")
        && number(definition.pointer("/extent/side/draft")).is_none_or(|draft| draft == 0.0)
}

/// Whether a run against the normal can start on a copy of its sketch at the face: the copy
/// needs stored edges of the result to be checked with, and a sketch without external links.
fn helper_fits(
    feature: &Value,
    definition: &Value,
    sketch_feature: u64,
    preceding: &[Value],
    ctx: &Context,
) -> bool {
    let linked = || {
        ctx.extra
            .iter()
            .chain(preceding)
            .find(|row| row.get("id").and_then(Value::as_u64) == Some(sketch_feature))
            .and_then(|row| row.pointer("/sketch/links"))
            .and_then(Value::as_array)
            .is_some_and(|links| !links.is_empty())
    };
    // A cut region has a sketch of its own, which has no links.
    super::start_result_samples(feature, ctx).is_ok()
        && (super::cuts_a_region(definition) || !linked())
}

#[cfg(test)]
mod tests;
