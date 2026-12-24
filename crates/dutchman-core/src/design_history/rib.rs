//! Ribs that grow in the plane of their sketch until they meet material.
//!
//! The row states the sketch, the thickness with the parameter that holds it, the side of the
//! sketch plane the wall lies on, and the direction the wall grows in. An operand the design
//! leaves unread is refused by name: neither side is ever chosen here.

use serde_json::{json, Value};

use super::json::{kind, payload, text, vector, xyz};
use super::ops::{carrier, refuse_stated, sole_body_without_state, stated};
use super::parameters::Binder;
use super::sketch::Sketches;
use super::Plan;

const KEYS: &[&str] = &[
    "profile",
    "thickness",
    "growth",
    "extent",
    "boolean",
    "native_options",
    "source_settings",
];

/// How far the growth direction may lean out of the sketch plane (a cosine).
const IN_PLANE: f64 = 1e-9;

pub(super) fn project(
    operation: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Result<(Value, Vec<String>), String> {
    let _: cadmpeg_ir::design::ops::swept::Rib = serde_json::from_value(operation.clone())
        .map_err(|error| format!("the rib is not completely readable: {error}"))?;
    if operation.get("draft").is_some_and(stated) {
        return Err(if operation.get("thickness_at").is_some_and(stated) {
            "a rib with a draft angle is not supported yet".into()
        } else {
            "its draft angle is stated, but not which end of the wall has the stated thickness or which way the wall narrows, so a drafted rib is not supported yet".into()
        });
    }
    refuse_stated(
        operation,
        KEYS,
        &[
            ("flipped", "a flip of its own"),
            ("root_fillet", "a fillet at its root"),
            ("extend_profile", "how its curves are extended"),
        ],
    )?;
    match operation.get("extent") {
        None => {}
        Some(extent) if kind(extent) == Some("next") => {}
        Some(_) => return Err("a rib that ends before the next face is not supported yet".into()),
    }
    let profile = operation.get("profile").ok_or(SKETCH)?;
    let sketch = curves(profile)?;
    let carrier = carrier(sketch, feature, plan, sketches)?;
    let (thickness, side) = thickness(operation.get("thickness"))?;
    let direction = growth(operation.get("growth"))?;
    let normal = super::json::rows(&plan.design, "sketches")
        .find(|row| text(row, "id") == Some(sketch))
        .and_then(|row| row.pointer("/plane/resolved/z_axis"))
        .and_then(vector)
        .ok_or("the plane of its sketch is not resolved")?;
    let lean: f64 = normal.iter().zip(direction).map(|(a, b)| a * b).sum();
    if lean.abs() > IN_PLANE {
        return Err("a rib that grows out of the plane of its sketch is not supported yet".into());
    }
    joins(operation.get("boolean"), feature, plan)?;
    let mut row = json!({
        "sketch": sketch,
        "thickness": binder.number(thickness)?,
        "side": side,
        "direction": xyz(direction),
        "op": "join",
    });
    if let (Some("parameter"), Some(fields)) = (kind(thickness), row.as_object_mut()) {
        fields.insert("thickness_parameter".into(), payload(thickness).clone());
    }
    Ok((
        json!({"kind": "rib", "value": row}),
        vec![carrier.to_owned()],
    ))
}

const SKETCH: &str = "the sketch of the rib was not read from the file";

/// The sketch whose curves, all of them, the rib runs along. They need not close.
fn curves(profile: &Value) -> Result<&str, String> {
    if profile.pointer("/at/kind").and_then(Value::as_str) != Some("input")
        || profile.get("native").is_some()
    {
        return Err("the sketch of the rib is not stated as an earlier sketch".into());
    }
    let picks = profile.get("picks").ok_or(SKETCH)?;
    if kind(picks) == Some("unread") {
        return Err(SKETCH.into());
    }
    let picked = match payload(picks).as_array().map(Vec::as_slice) {
        Some([pick]) if kind(picks) == Some("named") => pick.get("target"),
        _ => None,
    };
    picked
        .filter(|target| kind(target) == Some("sketch"))
        .and_then(|target| payload(target).as_str())
        .ok_or_else(|| "a rib along selected curves of its sketch is not supported yet".into())
}

/// The stated thickness and the side of the sketch plane it lies on: `both`, or `along` or
/// `against` the sketch normal.
fn thickness(thickness: Option<&Value>) -> Result<(&Value, &'static str), String> {
    const MISSING: &str = "the thickness of the rib was not read from the file";
    let thickness = thickness.ok_or(MISSING)?;
    let value = payload(thickness);
    match kind(thickness) {
        Some("symmetric") => Ok((value, "both")),
        Some("one_side") => {
            let side = match value.get("side").and_then(kind) {
                Some("outside") => "along",
                Some("inside") => "against",
                None => return Err("the side of the sketch plane that the rib lies on was not read from the file".into()),
                Some(_) => return Err("the side of the sketch plane that the rib lies on is stated in the source's own terms, which are not supported yet".into()),
            };
            Ok((value.get("value").ok_or(MISSING)?, side))
        }
        _ => Err("a rib with a separate thickness on each side is not supported yet".into()),
    }
}

/// The resolved direction the wall grows in.
fn growth(growth: Option<&Value>) -> Result<[f64; 3], String> {
    const SIDE: &str = "which side of its curves the rib fills was not read from the file";
    let growth = growth.ok_or(SIDE)?;
    match kind(growth) {
        Some("along") => payload(growth)
            .get("resolved")
            .and_then(vector)
            .ok_or_else(|| SIDE.to_owned()),
        Some("in_plane") => Err(SIDE.into()),
        Some("normal") => {
            Err("a rib that grows out of the plane of its sketch is not supported yet".into())
        }
        _ => Err("the growth of the rib is stated in the source's own terms, which are not supported yet".into()),
    }
}

/// Whether the rib joins the one body before it. A target body the source leaves unread is
/// taken only where the stored states show the join, or a single body exists before the rib.
fn joins(boolean: Option<&Value>, feature: &str, plan: &Plan) -> Result<(), String> {
    let boolean = boolean.ok_or("how the rib joins the part is not stated")?;
    if kind(boolean) != Some("apply") || boolean.get("op").and_then(kind) != Some("join") {
        return Err("a rib that does not join the part is not supported yet".into());
    }
    if plan.proven_joins.contains_key(feature) {
        return Ok(());
    }
    let mut states = plan
        .input_topologies
        .iter()
        .filter(|state| text(state, "input_of") == Some(feature));
    let one = match (states.next(), states.next()) {
        (None, _) => sole_body_without_state(feature, plan),
        (Some(state), None) => state
            .get("bodies")
            .and_then(Value::as_array)
            .is_some_and(|bodies| bodies.len() == 1),
        _ => false,
    };
    if one {
        Ok(())
    } else {
        Err("the body the rib joins is not stated in the file, and the history does not prove that exactly one body exists before the rib".into())
    }
}

/// Whether the rib takes its body from the timeline, which the report has to say.
pub(super) fn takes_timeline_body(operation: &Value, feature: &str, plan: &Plan) -> bool {
    operation
        .pointer("/value/boolean/targets")
        .is_some_and(super::hole::unread_input)
        && !plan.proven_joins.contains_key(feature)
        && sole_body_without_state(feature, plan)
}

#[cfg(test)]
mod tests;
