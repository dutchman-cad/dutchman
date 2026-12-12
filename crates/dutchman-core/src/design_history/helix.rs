//! Internal helix reads. No converter calls this transaction or changes its writer.
use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::json::{kind, number, payload, text, vector, xyz};
use crate::input_edges::stored_state::{self, Request};
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};

/// Source identity and provenance accompany the legacy-shaped mapper operand.
#[derive(Clone, Debug, PartialEq)]
pub struct Helix {
    pub feature: Value,
    pub definition: Value,
}

pub fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<Helix>,
) -> ScopeRead<Helix, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let mut budget = 1_000_000;
        for arena in [
            "scopes",
            "containers",
            "features",
            "sketches",
            "sketch_entities",
        ] {
            if scope.design.rows(arena).len() > 100_000 {
                return Err(format!("too many {arena} records to read helixes"));
            }
            for row in scope.design.rows(arena) {
                super::sketch_geometry::bounded(row, 0, &mut budget)?;
            }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != Source::Design {
            return Err(format!(
                "helix timeline is not complete: {:?}",
                timeline.fallback
            ));
        }
        let owners = super::sketch_geometry::owners(scope)?;
        let mut features = BTreeMap::new();
        for feature in scope.design.rows("features") {
            let id = text(feature, "id").ok_or("a helix feature has no id")?;
            if features.insert(id, feature).is_some() {
                return Err("a helix feature id is repeated".into());
            }
        }
        let mut sketches = BTreeMap::new();
        for sketch in scope.design.rows("sketches") {
            let id = text(sketch, "id").ok_or("a helix section sketch has no id")?;
            if sketches.insert(id, sketch).is_some() {
                return Err("a helix section sketch id is repeated".into());
            }
        }
        let mut earlier = BTreeMap::new();
        let mut rows = Vec::new();
        let mut requests = Vec::new();
        for id in timeline.rows.iter().flat_map(|t| &t.members) {
            let feature = features
                .get(id.as_str())
                .ok_or("a helix feature is missing")?;
            let operation = feature
                .pointer("/definition/operation")
                .ok_or("a helix operation is missing")?;
            if matches!(kind(operation), Some("native" | "unresolved")) {
                return Err("its helical construction is not resolved".into());
            }
            if kind(operation) == Some("helical_sweep") {
                if owners
                    .get(id)
                    .is_none_or(|claims| claims.as_slice() != [definition])
                {
                    return Err("helix ownership is ambiguous".into());
                }
                if ["unstated", "placement", "driven_by"]
                    .iter()
                    .any(|key| feature.get(key).is_some())
                {
                    return Err("helix overrides are not supported yet".into());
                }
                let operand = normalize(payload(operation), &sketches, &earlier)?;
                rows.push(Helix {
                    feature: (*feature).clone(),
                    definition: operand,
                });
                requests.push(Request {
                    feature: id.clone(),
                    input: position(id, "before"),
                    result: position(id, "after"),
                });
            }
            earlier.insert(id.as_str(), *feature);
        }
        if !requests.is_empty() {
            let states = stored_state::read(view, definition, None, &requests, Vec::new);
            if states.source != Source::Design {
                return Err(format!(
                    "helix state is not complete: {:?}",
                    states.fallback
                ));
            }
        }
        Ok(rows)
    })
}

fn position(id: &str, side: &str) -> Value {
    json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}})
}

fn normalize(
    operation: &Value,
    sketches: &BTreeMap<&str, &Value>,
    earlier: &BTreeMap<&str, &Value>,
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
        let n = number(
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
