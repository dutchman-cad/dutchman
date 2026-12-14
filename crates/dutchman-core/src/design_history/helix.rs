//! Design operands projected for the existing history mapper.
use super::json::{kind, payload, text, vector, xyz};
use super::{parameters::Binder, sketch::Sketches, Plan};
use serde_json::{json, Value};
use std::collections::BTreeMap;
/// A standalone path is not a solid coil: never invent a section to make one.
pub(super) fn curve(
    operation: &Value,
    binder: &Binder<'_>,
) -> Result<(Value, Vec<String>), String> {
    let definition = operation
        .get("definition")
        .ok_or("its curve definition is missing")?;
    if kind(definition) != Some("helix") {
        return Err("this curve definition is not supported yet".into());
    }
    let helix = payload(definition);
    let frame = helix
        .pointer("/placement/resolved")
        .filter(|v| !v.is_null())
        .ok_or("its helix placement.resolved is missing")?;
    for key in ["origin", "x_axis", "y_axis", "z_axis"] {
        if frame
            .get(key)
            .and_then(vector)
            .is_none_or(|v| v.iter().any(|n| !n.is_finite()))
        {
            return Err(format!(
                "its helix placement {key} is missing or not finite"
            ));
        }
    }
    let radius = helix.get("radius").ok_or("its helix radius is missing")?;
    binder
        .number(radius)
        .map_err(|e| format!("its helix radius is unresolved: {e}"))?;
    let law = helix
        .pointer("/shape/value/law")
        .ok_or("its helix law values are missing")?;
    let fields = match kind(law) {
        Some("pitch_height") => ["pitch", "height"],
        Some("pitch_turns") => ["pitch", "turns"],
        Some("height_turns") => ["height", "turns"],
        _ => return Err("its helix law is not supported yet".into()),
    };
    for key in fields {
        let value = payload(law)
            .get(key)
            .ok_or_else(|| format!("its helix {key} is missing"))?;
        binder
            .number(value)
            .map_err(|e| format!("its helix {key} is unresolved: {e}"))?;
    }
    Err("standalone helix curves are not supported yet: SolidCraft's coil requires a solid section profile; a curve cannot be replaced with a solid coil".into())
}

pub(super) fn project(
    operation: &Value,
    feature: &str,
    plan: &Plan,
    _sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Result<(Value, Vec<String>), String> {
    let sketches_rows: Vec<Value> = super::json::rows(&plan.design, "sketches")
        .chain(super::json::rows(&plan.design, "spatial_sketches"))
        .cloned()
        .collect();
    let _entity_rows: Vec<Value> = super::json::rows(&plan.design, "sketch_entities")
        .chain(super::json::rows(&plan.design, "spatial_sketch_entities"))
        .cloned()
        .collect();
    let sketches = sketches_rows
        .iter()
        .filter_map(|r| Some((text(r, "id")?, r)))
        .collect();
    let current = plan
        .positions
        .get(feature)
        .ok_or("a helix has no timeline position")?;
    let earlier = plan
        .features
        .iter()
        .filter(|(id, _)| plan.positions.get(*id).is_some_and(|p| p < current))
        .map(|(id, row)| (id.as_str(), row))
        .collect();
    let row = normalize(operation, &sketches, &earlier, binder)?;
    let dependencies = super::sweep::dependencies(&row, feature, plan, _sketches)?;
    Ok((json!({"kind":"helical_sweep","value":row}), dependencies))
}
fn normalize(
    operation: &Value,
    sketches: &BTreeMap<&str, &Value>,
    earlier: &BTreeMap<&str, &Value>,
    binder: &Binder<'_>,
) -> Result<Value, String> {
    // Validate the public normalized contract, including all unknown fields, before
    // reading its resolved values. Bounded before serde traverses constructions.
    let _: cadmpeg_ir::design::ops::swept::HelicalSweep = serde_json::from_value(operation.clone())
        .map_err(|e| format!("the helical construction is not completely readable: {e}"))?;
    for field in ["native_options", "source_settings"] {
        if operation
            .get(field)
            .and_then(Value::as_object)
            .is_none_or(|m| !m.is_empty())
        {
            return Err(format!("helix {field} are not supported yet"));
        }
    }
    let section = operation
        .get("section")
        .ok_or("its helix section is unresolved")?;
    if kind(section) != Some("profile") {
        return Err("its helix section is not a sketch profile yet".into());
    }
    let profile = section.get("value").unwrap_or(section);
    let selected = profile
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .filter(|picks| picks.len() == 1)
        .and_then(|picks| picks.first())
        .ok_or("its helix path/section is unresolved")?;
    if profile.pointer("/at/kind").and_then(Value::as_str) != Some("input")
        || selected.get("context").is_some()
        || profile.get("native").is_some()
    {
        return Err("its helix path/section has no local input witness".into());
    }
    let target = selected
        .get("target")
        .ok_or("its helix section target is missing")?;
    if kind(target) != Some("sketch") {
        return Err("its helix section selection is not supported yet".into());
    }
    let sketch_id = payload(target)
        .as_str()
        .ok_or("its helix section sketch is missing")?;
    let sketch = sketches
        .get(sketch_id)
        .ok_or("its helix profile is not an earlier mapped sketch")?;
    let owner = text(sketch, "owner")
        .and_then(|id| earlier.get(id))
        .ok_or("its helix profile is not an earlier mapped sketch")?;
    if owner.get("suppressed").is_some_and(|v| v == &json!(true)) {
        return Err("its helix profile is suppressed".into());
    }
    let helix = operation
        .get("helix")
        .ok_or("its helical construction is not resolved")?;
    if helix.get("start").is_some() {
        return Err("an explicit helix start is not supported yet".into());
    }
    let placement = helix
        .get("placement")
        .ok_or("its helix axis origin is malformed")?;
    if placement
        .get("resolved_in")
        .and_then(Value::as_object)
        .is_none_or(|m| !m.is_empty())
    {
        return Err("helix placement configurations are not supported yet".into());
    }
    let frame = placement
        .get("resolved")
        .ok_or("its helix axis origin is malformed")?;
    let origin = frame
        .get("origin")
        .and_then(vector)
        .ok_or("its helix axis origin is malformed")?;
    let axis = frame
        .get("z_axis")
        .and_then(vector)
        .ok_or("its helix axis direction is malformed")?;
    let shape = helix.get("shape").ok_or("its helix travel is missing")?;
    if kind(shape) != Some("helix") || payload(shape).get("taper").is_some() {
        return Err("conical and spiral helical sweeps are not supported yet: SolidCraft's sketch-profile coil has no radial growth or cone angle".into());
    }
    let law = payload(shape)
        .get("law")
        .ok_or("its helix parameter law is not supported yet")?;
    let positive = |key| -> Result<f64, String> {
        let n = binder.number(
            payload(law)
                .get(key)
                .ok_or_else(|| format!("its helix {key} is malformed"))?,
        )?;
        if n > 0.0 {
            Ok(n)
        } else {
            Err(format!("its helix {key} is malformed"))
        }
    };
    let (label, pitch, height, turns) = match kind(law) {
        Some("pitch_height") => {
            let p = positive("pitch")?;
            let h = positive("height")?;
            ("pitch_height_angle", p, h, h / p)
        }
        Some("pitch_turns") => {
            let p = positive("pitch")?;
            let t = positive("turns")?;
            ("pitch_turns_angle", p, p * t, t)
        }
        Some("height_turns") => {
            let h = positive("height")?;
            let t = positive("turns")?;
            ("height_turns_angle", h / t, h, t)
        }
        _ => return Err("its helix parameter law is not supported yet".into()),
    };
    if ![pitch, height, turns]
        .iter()
        .all(|n| n.is_finite() && *n > 0.0)
    {
        return Err("its helix dimensions exceed the supported range".into());
    }
    let hand = helix
        .pointer("/hand/value")
        .and_then(Value::as_str)
        .ok_or("its helix left_handed flag is missing")?;
    if !matches!(hand, "left" | "right") {
        return Err("its helix hand is not supported yet".into());
    }
    let output = operation
        .get("output")
        .ok_or("its helix operation is unresolved")?;
    if output
        .get("body")
        .is_some_and(|body| kind(body) != Some("solid"))
    {
        return Err("this helix result form is not supported yet".into());
    }
    let boolean = output
        .get("boolean")
        .ok_or("its helix operation is unresolved")?;
    let op = match kind(boolean) {
        Some("new_body") => "new_body",
        Some("apply") if boolean.get("targets").is_none() => boolean
            .get("op")
            .and_then(kind)
            .filter(|op| matches!(*op, "join" | "cut" | "intersect"))
            .ok_or("its helix operation is unresolved")?,
        _ => return Err("its helix target bodies are not supported yet".into()),
    };
    Ok(
        json!({"op":op,"construction":{"profile":{"kind":"sketch","value":sketch_id},
        "axis_origin":xyz(origin),"axis_direction":xyz(axis),"law":label,"pitch":pitch,
        "travel":{"kind":"axial","height":height},"turns":turns,"cone_angle":0.0,
        "left_handed":hand == "left","reversed":false}}),
    )
}

#[cfg(test)]
mod tests;
