//! Span ends whose stored position alone fixes them.
//!
//! A plane parallel to the sketch, and a vertex, are each at one height along the sweep. Where
//! the two ends of a span lie on opposite sides of the sketch the ordinary projection keeps
//! them. This handles the rest: both ends on one side, an end on the sketch plane, and a plane
//! that both sides of a symmetric span reach.

use serde_json::{json, Value};

use super::{face_surface_input, vertex_distance, Binder, NO_LENGTH, ON_PLANE, SWAPPED_ENDS};
use crate::design_history::json::{kind, payload, vector};
use crate::design_history::ops::refuse_stated;

/// Smallest absolute cosine between a limiting plane's normal and the sweep direction. The
/// writer uses the same bound for the planes it receives.
const PARALLEL: f64 = 1.0 - 1e-9;

/// An extrusion whose ends were replaced by their stored positions.
pub(in crate::design_history) struct Fixed {
    pub operation: Value,
    /// Whether an end no longer follows a vertex.
    pub vertex: bool,
    /// Whether an end no longer follows a plane.
    pub plane: bool,
}

/// Where one end lies along the direction of the extrusion, from the profile plane.
#[derive(Clone, Copy)]
enum Place {
    At(f64),
    /// An end the shape decides: a face, or the whole part.
    Open,
    /// Not known here. The ordinary projection reads or refuses it.
    Unknown,
}

/// Restate a cut through the whole part that begins ahead of its profile plane.
///
/// Its other end is a negative amount, so both ends lie on one side of the profile plane.
/// The same sweep starts at that distance and runs one way through all. `None` leaves the
/// operation as it is: a taper is measured from the profile plane, and a start that is
/// already somewhere else is not combined with this one. A join is left out too: SolidCraft
/// runs it on past the body it joins.
pub(in crate::design_history) fn through_all_from_an_offset(
    operation: &Value,
    binder: &Binder<'_>,
) -> Option<Value> {
    let span = operation.get("span")?;
    if kind(span) != Some("between")
        || operation.get("draft").is_some()
        || operation
            .pointer("/output/boolean/op/kind")
            .and_then(Value::as_str)
            != Some("cut")
        || operation.get("origin") != Some(&json!({"kind":"profile_plane"}))
    {
        return None;
    }
    let (start, end) = (span.get("start")?, span.get("end")?);
    let all = |limit: &Value| kind(limit) == Some("through_all");
    let ahead = |limit: &Value| {
        kind(limit) == Some("amount") && binder.number(payload(limit)).is_ok_and(|a| a < 0.0)
    };
    // An origin is measured along the direction, as the end of a span is and its start is not.
    let (offset, side) = if ahead(start) && all(end) {
        (negated(payload(start))?, "start")
    } else if all(start) && ahead(end) {
        (payload(end).clone(), "end")
    } else {
        return None;
    };
    let mut restated = operation.clone();
    let fields = restated.as_object_mut()?;
    fields.insert("origin".into(), json!({"kind":"offset","value":offset}));
    fields
        .get_mut("span")?
        .as_object_mut()?
        .insert(side.into(), json!({"kind":"at_origin"}));
    Some(restated)
}

/// A length with its sign turned, still bound to the parameter that sets it.
fn negated(length: &Value) -> Option<Value> {
    let value = length.get("value")?;
    match kind(length)? {
        "literal" => Some(json!({"kind":"literal","value":-value.as_f64()?})),
        "parameter" => Some(json!({"kind":"negated","value":value})),
        "negated" => Some(json!({"kind":"parameter","value":value})),
        _ => None,
    }
}

/// Replace the ends of an extrusion that a stored plane or vertex fixes.
///
/// `frame` is the origin and normal of the profile plane, and `reversed` says whether the
/// extrusion runs against that normal. `None` means that the ordinary projection reads the
/// span as it is.
pub(in crate::design_history) fn fix_ends(
    operation: &Value,
    frame: Option<([f64; 3], [f64; 3])>,
    reversed: Option<bool>,
    binder: &Binder<'_>,
    resolve: impl Fn(&Value) -> Result<Value, String>,
) -> Result<Option<Fixed>, String> {
    let Some(span) = operation.get("span") else {
        return Ok(None);
    };
    // A taper is measured from the profile plane, and another start moves every amount.
    let plain = operation.get("draft").is_none()
        && operation.get("origin") == Some(&json!({"kind":"profile_plane"}));
    if kind(span) == Some("symmetric") {
        return symmetric(operation, span, frame, plain, &resolve);
    }
    let (Some(start), Some(end)) = (span.get("start"), span.get("end")) else {
        return Ok(None);
    };
    let stored = |limit: &Value| matches!(kind(limit), Some("to_plane" | "to_point"));
    let at_origin = |limit: &Value| kind(limit) == Some("at_origin");
    if !plain
        || kind(span) != Some("between")
        || !(stored(start) || stored(end))
        || at_origin(start)
        || at_origin(end)
    {
        return Ok(None);
    }
    let (Some((origin, normal)), Some(reversed)) = (frame, reversed) else {
        return Ok(None);
    };
    let travel = if reversed { normal.map(|v| -v) } else { normal };
    let place = |limit: &Value, sign: f64| -> Result<Place, String> {
        Ok(match kind(limit) {
            Some("amount") => Place::At(sign * binder.number(payload(limit))?),
            Some("to_plane") => stored_plane(payload(limit), &resolve)
                .and_then(|plane| plane_height(plane, origin, travel))
                .map_or(Place::Unknown, Place::At),
            Some("to_point") => {
                vertex_distance(limit, origin, travel).map_or(Place::Unknown, Place::At)
            }
            Some("through_all" | "next" | "last" | "to_geometry") => Place::Open,
            _ => Place::Unknown,
        })
    };
    let on = |height: f64| height.abs() <= ON_PLANE;
    let origin_end = || json!({"kind":"at_origin"});
    // The length of an end whose position is stored; a stated amount keeps its parameter.
    let length = |limit: &Value, value: f64| {
        if stored(limit) {
            json!({"kind":"amount","value":{"kind":"literal","value":value}})
        } else {
            limit.clone()
        }
    };
    let (new_start, new_end, shift) = match (place(start, -1.0)?, place(end, 1.0)?) {
        (Place::At(low), Place::At(high)) => {
            if on(high - low) {
                return Err(NO_LENGTH.into());
            }
            if on(low) {
                (origin_end(), end.clone(), None)
            } else if on(high) {
                (start.clone(), origin_end(), None)
            } else if low < 0.0 && high > 0.0 {
                return Ok(None);
            } else if low > 0.0 && high < 0.0 {
                return Err(SWAPPED_ENDS.into());
            } else {
                (length(start, -low), length(end, high), None)
            }
        }
        // The other end is open, so the sweep starts at the stored position and runs to it.
        (Place::At(low), Place::Open) if low >= -ON_PLANE => {
            (origin_end(), end.clone(), (!on(low)).then_some(low))
        }
        (Place::Open, Place::At(high)) if high <= ON_PLANE => {
            (start.clone(), origin_end(), (!on(high)).then_some(high))
        }
        _ => return Ok(None),
    };
    let lost = |name: &str| {
        [(start, &new_start), (end, &new_end)]
            .iter()
            .any(|(before, after)| kind(before) == Some(name) && before != after)
    };
    let (vertex, plane) = (lost("to_point"), lost("to_plane"));
    let mut operation = with_span(
        operation,
        json!({"kind":"between","start":new_start,"end":new_end}),
    )?;
    if let (Some(offset), Some(fields)) = (shift, operation.as_object_mut()) {
        fields.insert(
            "origin".into(),
            json!({"kind":"offset","value":{"kind":"literal","value":offset}}),
        );
    }
    Ok(Some(Fixed {
        operation,
        vertex,
        plane,
    }))
}

/// A symmetric span without an amount, whose one limit applies to both sides.
fn symmetric(
    operation: &Value,
    span: &Value,
    frame: Option<([f64; 3], [f64; 3])>,
    plain: bool,
    resolve: &impl Fn(&Value) -> Result<Value, String>,
) -> Result<Option<Fixed>, String> {
    if span.get("amount").is_some() {
        return Ok(None);
    }
    let limit = span.get("limit").unwrap_or(&Value::Null);
    let (span, plane) = match kind(limit) {
        Some("through_all") => (json!({"kind":"between","start":limit,"end":limit}), false),
        Some("to_plane") => {
            if !plain {
                return Err("an extrude to both sides that ends at a plane is not supported yet with a taper or with a start away from its sketch".into());
            }
            if !matches!(
                span.get("measure").map(Value::as_str),
                None | Some(Some("per_side"))
            ) {
                return Err("it runs to both sides of its sketch, but its limiting plane is not stated as the end of one side".into());
            }
            let (origin, normal) = frame.ok_or("its profile plane is not resolved")?;
            // The two sides are equal, so it does not matter which one reaches the plane.
            let height =
                plane_height(stored_plane(payload(limit), resolve)?, origin, normal)?.abs();
            if height <= ON_PLANE {
                return Err(
                    "its limiting plane lies on the sketch plane, so it does not give a length"
                        .into(),
                );
            }
            (
                json!({"kind":"symmetric","measure":"per_side",
                    "amount":{"kind":"literal","value":height}}),
                true,
            )
        }
        _ => return Ok(None),
    };
    Ok(Some(Fixed {
        operation: with_span(operation, span)?,
        vertex: false,
        plane,
    }))
}

fn with_span(operation: &Value, span: Value) -> Result<Value, String> {
    let mut operation = operation.clone();
    operation
        .as_object_mut()
        .ok_or("its operation is malformed")?
        .insert("span".into(), span);
    Ok(operation)
}

/// The origin and normal of a limiting plane, under the conditions that a one-sided plane end
/// is read with.
fn stored_plane(
    construction: &Value,
    resolve: &impl Fn(&Value) -> Result<Value, String>,
) -> Result<([f64; 3], [f64; 3]), String> {
    const NO_POSITION: &str = "its limiting plane has no stored position";
    refuse_stated(
        construction,
        &["inputs", "after", "resolved", "resolved_in"],
        &[],
    )?;
    face_surface_input(construction, resolve)?;
    let _: cadmpeg_ir::design::construction::Construction<
        cadmpeg_ir::design::construction::kinds::Plane,
    > = serde_json::from_value(construction.clone())
        .map_err(|e| format!("its limiting plane is not completely readable: {e}"))?;
    if construction
        .get("resolved_in")
        .and_then(Value::as_object)
        .is_some_and(|v| !v.is_empty())
    {
        return Err("the position of its limiting plane depends on the configuration, which is not supported yet".into());
    }
    let read = |path: &str| construction.pointer(path).and_then(vector);
    Ok((
        read("/resolved/origin").ok_or(NO_POSITION)?,
        read("/resolved/normal").ok_or(NO_POSITION)?,
    ))
}

/// How far a plane parallel to the profile lies along `travel` from the profile's `origin`.
fn plane_height(
    (point, normal): ([f64; 3], [f64; 3]),
    origin: [f64; 3],
    travel: [f64; 3],
) -> Result<f64, String> {
    let dot = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let size = dot(travel, travel).sqrt();
    let cosine = dot(normal, travel) / (size * dot(normal, normal).sqrt());
    // A zero or non-finite vector gives no number here, and is not parallel either.
    if !cosine.is_finite() || cosine.abs() < PARALLEL {
        return Err(
            "its limiting plane is not parallel to its sketch, which is not supported yet".into(),
        );
    }
    let height = (dot(point, travel) - dot(origin, travel)) / size;
    if !height.is_finite() {
        return Err("the position of its limiting plane is not usable".into());
    }
    Ok(height)
}

#[cfg(test)]
mod tests;
