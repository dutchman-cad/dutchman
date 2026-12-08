//! Internal, atomic revolve reads. No converter calls this reader.
use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::json::{kind, payload, text, vector, xyz};
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};

/// The source envelope and mapper operands are kept separately so provenance,
/// suppression and ownership cannot disappear during operand normalization.
#[derive(Debug, Clone, PartialEq)]
pub struct Revolve {
    pub feature: Value,
    pub operation: Value,
    pub profile: Value,
    pub axis_inputs: Vec<Value>,
}

pub fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<Revolve>,
) -> ScopeRead<Revolve, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let mut budget = 1_000_000;
        for arena in [
            "features",
            "containers",
            "scopes",
            "sketches",
            "sketch_entities",
        ] {
            let rows = scope.design.rows(arena);
            if rows.len() > 100_000 {
                return Err("too many revolve history records".into());
            }
            for row in rows {
                super::sketch_geometry::bounded(row, 0, &mut budget)?;
            }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != Source::Design {
            return Err(format!(
                "revolve timeline is not complete: {:?}",
                timeline.fallback
            ));
        }
        let mut features = BTreeMap::new();
        for feature in scope.design.rows("features") {
            let id = text(feature, "id").ok_or("a revolve history feature has no id")?;
            if features.insert(id, feature).is_some() {
                return Err("revolve feature identities are ambiguous".into());
            }
        }
        let mut sketches = BTreeMap::new();
        for sketch in scope.design.rows("sketches") {
            let id = text(sketch, "id").ok_or("a revolve profile sketch has no id")?;
            if sketches.insert(id, sketch).is_some() {
                return Err("revolve sketch identities are ambiguous".into());
            }
        }
        let mut entities = BTreeMap::new();
        for entity in scope.design.rows("sketch_entities") {
            let id = text(entity, "id").ok_or("a revolve axis entity has no id")?;
            if entities.insert(id, entity).is_some() {
                return Err("revolve entity identities are ambiguous".into());
            }
        }
        let mut rows = Vec::new();
        for id in timeline.rows.iter().flat_map(|row| &row.members) {
            let feature = features
                .get(id.as_str())
                .ok_or("a revolve feature is missing")?;
            let Some(operation) = feature.pointer("/definition/operation") else {
                return Err("a revolve history operation is missing".into());
            };
            match kind(operation) {
                Some("revolve") => {
                    rows.push(build(feature, payload(operation), &sketches, &entities)?)
                }
                Some("native" | "unresolved") | None => {
                    return Err("its revolve construction is not resolved".into());
                }
                _ => (),
            }
        }
        Ok(rows)
    })
}

fn build(
    feature: &Value,
    operation: &Value,
    sketches: &BTreeMap<&str, &Value>,
    entities: &BTreeMap<&str, &Value>,
) -> Result<Revolve, String> {
    super::ops::refuse_stated(operation, super::ops::REVOLVE_KEYS, &[])?;
    for key in ["placement", "driven_by", "unstated"] {
        if feature.get(key).is_some() {
            return Err(format!("revolve {key} is not supported yet"));
        }
    }
    for key in ["native_options", "source_settings"] {
        if operation
            .get(key)
            .and_then(Value::as_object)
            .is_some_and(|v| !v.is_empty())
        {
            return Err(format!("revolve {key} is not supported yet"));
        }
    }
    let profile = operation
        .get("profile")
        .ok_or("its revolve profile is not resolved")?;
    let picks = selection(profile)?;
    let [pick] = picks.as_slice() else {
        return Err("its revolve profile does not name exactly one sketch".into());
    };
    if pick.as_object().is_none_or(|fields| fields.len() != 1) {
        return Err("revolve profile instances or trimming are not supported yet".into());
    }
    let target = pick
        .get("target")
        .ok_or("its revolve profile target is missing")?;
    let profile_row = match kind(target) {
        Some("sketch") => json!({"kind":"sketch","value":payload(target)}),
        _ => return Err("this revolve profile selection is not supported yet".into()),
    };
    let sketch_id = payload(target)
        .as_str()
        .ok_or("its revolve sketch identity is missing")?;
    if !sketches.contains_key(sketch_id) {
        return Err("its revolve profile sketch is missing".into());
    }
    let axis = operation.get("axis").ok_or("it has no axis")?;
    if axis
        .get("resolved_in")
        .and_then(Value::as_object)
        .is_some_and(|v| !v.is_empty())
    {
        return Err("revolve axis configurations are not supported yet".into());
    }
    let resolved = axis
        .get("resolved")
        .ok_or("its revolve axis is not resolved")?;
    let origin = resolved
        .get("origin")
        .and_then(vector)
        .ok_or("its axis is malformed")?;
    let direction = resolved
        .get("direction")
        .and_then(vector)
        .ok_or("its axis is malformed")?;
    if direction.iter().all(|v| *v == 0.0) {
        return Err("its axis is malformed".into());
    }
    let mut axis_row = json!({"origin":xyz(origin),"direction":xyz(direction)});
    let mut axis_inputs = Vec::new();
    for input in axis
        .get("inputs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let picks = selection(input)?;
        for pick in &picks {
            if !matches!(
                pick.get("target").and_then(kind),
                Some("sketch_entity" | "edge" | "feature")
            ) {
                return Err("this revolve axis source is not supported yet".into());
            }
        }
        // Preserve instance paths and state positions, including edge/datum picks.
        axis_inputs.push(input.clone());
        if let [pick] = picks.as_slice() {
            if pick.get("target").and_then(kind) == Some("sketch_entity") {
                let entity = payload(pick.get("target").ok_or("its axis target is missing")?);
                let source = entity
                    .as_str()
                    .and_then(|id| entities.get(id))
                    .ok_or("its revolve axis sketch line is missing")?;
                if text(source, "sketch") != Some(sketch_id)
                    || source
                        .pointer("/definition/value/kind")
                        .and_then(Value::as_str)
                        != Some("line")
                {
                    return Err("its revolve axis is not a line of the profile sketch".into());
                }
                if let Some(fields) = axis_row.as_object_mut() {
                    fields.insert(
                        "reference".into(),
                        json!({"kind":"sketch_curves","value":{
                        "sketch":payload(target),"curves":[entity]}}),
                    );
                }
            }
        }
    }
    let extent = super::extent::revolve(operation.get("span").ok_or("it has no extent")?)?;
    let output = operation
        .get("output")
        .ok_or("its revolve output is not resolved")?;
    let boolean = output
        .get("boolean")
        .ok_or("its operation is not resolved")?;
    let op = match kind(boolean) {
        Some("new_body") => "new_body",
        Some("apply") if boolean.get("targets").is_none() => {
            match boolean.get("op").and_then(kind) {
                Some("join") => "join",
                Some("cut") => "cut",
                Some("intersect") => "intersect",
                _ => return Err("its operation is not resolved".into()),
            }
        }
        _ => return Err("its revolve Boolean targets are not supported yet".into()),
    };
    let solid = match output.get("body").and_then(kind) {
        Some("solid") => true,
        Some("surface") => false,
        _ => return Err("its revolve output body is not resolved".into()),
    };
    Ok(Revolve {
        feature: feature.clone(),
        operation: json!({"kind":"revolve","value":{"op":op,"construction":{
            "kind":"resolved","value":{"profile":profile_row,"axis":axis_row,"extent":extent,"solid":solid}}}}),
        profile: profile.clone(),
        axis_inputs,
    })
}

/// Normalize cached rules and named picks without discarding position or instance.
fn selection(selection: &Value) -> Result<Vec<Value>, String> {
    if selection.get("native").is_some() {
        return Err("native revolve selections are not supported yet".into());
    }
    if selection.get("at").and_then(kind) != Some("input") {
        return Err("its revolve selection is not at the input state".into());
    }
    let picks = selection
        .get("picks")
        .ok_or("its revolve picks are missing")?;
    let values = match kind(picks) {
        Some("named") => payload(picks).as_array(),
        Some("rule") => payload(picks).get("resolved").and_then(Value::as_array),
        _ => None,
    }
    .filter(|v| !v.is_empty() && v.len() <= 10_000)
    .ok_or("its revolve selection is not resolved")?;
    Ok(values.clone())
}

#[cfg(test)]
mod tests;
