//! Internal move-body transaction; no converter calls this reader.
use super::json::{kind, number, payload, vector, xyz};
use crate::input_edges::stored_state::{self, Request};
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct MoveBody {
    pub feature: Value,
    pub operation: Value,
    pub outputs: Vec<String>,
}

pub fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<MoveBody>,
) -> ScopeRead<MoveBody, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let mut budget = 1_000_000;
        for arena in ["features", "containers", "scopes", "evaluations"] {
            let rows = scope.design.rows(arena);
            if rows.len() > 100_000 { return Err("too many move-body records".into()); }
            for row in rows { super::sketch_geometry::bounded(row, 0, &mut budget)?; }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != Source::Design { return Err(format!("move-body timeline is incomplete: {:?}", timeline.fallback)); }
        let mut features = BTreeMap::new();
        for feature in scope.design.rows("features") {
            let id = feature.get("id").and_then(Value::as_str).ok_or("a move-body feature identity is absent")?;
            if features.insert(id, feature).is_some() {
                return Err("move-body feature identities are ambiguous".into());
            }
        }
        let inputs = input_positions(scope)?;
        let mut requests = Vec::new();
        for id in timeline.rows.iter().flat_map(|r| &r.members) {
            if features.get(id.as_str()).and_then(|f| f.pointer("/definition/operation")).and_then(kind) == Some("transform_bodies") {
                requests.push(Request {
                    feature: id.clone(),
                    input: inputs.get(id).cloned().ok_or("its move-body input position is absent")?,
                    result: position(id),
                });
            }
        }
        // One resolver transaction shares its work allowance across all moves.
        let states = if requests.is_empty() { Vec::new() } else {
            let states = stored_state::read(view, definition, None, &requests, Vec::new);
            if states.source != Source::Design { return Err(format!("move-body states are incomplete: {:?}", states.fallback)); }
            states.rows
        };
        let states: BTreeMap<_, _> = states.iter().map(|state| (state.feature.as_str(), state)).collect();
        let mut rows = Vec::new();
        for id in timeline.rows.iter().flat_map(|r| &r.members) {
            let feature = *features.get(id.as_str()).ok_or("a move-body feature is absent")?;
            let op = feature.pointer("/definition/operation").ok_or("a move-body operation is absent")?;
            match kind(op) {
                Some("transform_bodies") => (),
                Some("native" | "unresolved") | None => return Err("its body motion is not resolved".into()),
                _ => continue,
            }
            for key in ["unstated", "placement", "driven_by"] {
                if feature.get(key).is_some() { return Err(format!("move-body {key} is not supported yet")); }
            }
            if feature.pointer("/definition/assembly").is_some() {
                return Err("move-body assembly operands are not supported yet".into());
            }
            let op = payload(op);
            let _: cadmpeg_ir::design::ops::body::TransformBodies = serde_json::from_value(op.clone()).map_err(|e| format!("its body motion is not completely readable: {e}"))?;
            super::ops::refuse_stated(op, &["bodies", "transformation", "mode", "native_options", "source_settings"], &[])?;
            for key in ["native_options", "source_settings"] {
                if op.get(key).and_then(Value::as_object).is_some_and(|v| !v.is_empty()) { return Err(format!("move-body {key} is not supported yet")); }
            }
            let selection = op.get("bodies").ok_or("its moved bodies are not given")?;
            if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input") || selection.get("native").is_some() { return Err("its moved bodies are not selected at input".into()); }
            let picks = selection.get("picks").ok_or("its moved bodies are not given")?;
            if kind(picks) != Some("named") { return Err("its moved body selection is not supported yet".into()); }
            let mut bodies = Vec::new();
            for pick in payload(picks).as_array().ok_or("its moved bodies are not given")? {
                if pick.get("context").is_some() || pick.get("domain").is_some() || pick.get("native").is_some()
                    || pick.pointer("/target/kind").and_then(Value::as_str) != Some("entity") {
                    return Err("moved body instances are not supported yet".into());
                }
                let resolved = pick.get("resolved").and_then(Value::as_array).ok_or("its moved body identities are not resolved")?;
                if resolved.is_empty() { return Err("its moved body identities are not resolved".into()); }
                for target in resolved {
                    if kind(target) != Some("body") { return Err("its selection does not resolve only to bodies".into()); }
                    bodies.push(payload(target).as_str().ok_or("its moved body identity is absent")?.to_owned());
                }
            }
            if bodies.is_empty() { return Err("its moved bodies are not given".into()); }
            let state = states.get(id.as_str()).ok_or("its move-body states are absent")?;
            if bodies.iter().any(|b| !state.input.records.get("bodies").is_some_and(|r| r.contains_key(b))) { return Err("its moved body is absent from the input state".into()); }
            let mode = op.get("mode").ok_or("its move or copy mode is not resolved")?;
            let copies = match kind(mode) {
                Some("move") => 0,
                Some("copy") => {
                    if number(mode.get("divisions").ok_or("its copy divisions are not resolved")?)? != 1.0 { return Err("divided body copies are not supported yet".into()); }
                    let n = number(mode.get("count").ok_or("its copy count is not resolved")?)?;
                    if n.fract()!=0.0 || !(1.0..=100_000.0).contains(&n) { return Err("its copy count is not supported yet".into()); }
                    n as u64
                }
                _ => return Err("its move or copy mode is not resolved".into()),
            };
            if bodies.iter().any(|body| !state.result.records.get("bodies").is_some_and(|r| r.contains_key(body))) {
                return Err("its selected body does not survive in the result state".into());
            }
            let outputs: Vec<String> = if copies == 0 { bodies.clone() } else {
                state.result.records.get("bodies").into_iter().flat_map(|r| r.keys()).filter(|b| !state.input.records.get("bodies").is_some_and(|r| r.contains_key(*b))).cloned().collect()
            };
            if copies > 0 {
                let count = usize::try_from(copies).map_err(|_| "its copy count exceeds the size limit")?;
                let expected = bodies.len().checked_mul(count).ok_or("too many copied bodies")?;
                if expected > 100_000 || outputs.len() != expected {
                    return Err("its copied output identities are not complete".into());
                }
            }
            if outputs.is_empty() || outputs.iter().any(|b| !state.result.records.get("bodies").is_some_and(|r| r.contains_key(b))) { return Err("its moved result bodies are absent".into()); }
            let (translation, rotation) = motion(op.get("transformation").ok_or("its body transform is absent")?)?;
            let mut operation = json!({"kind":"move_body","value":{"bodies":{"kind":"bodies","value":bodies},"copies":copies,"translation":xyz(translation)}});
            if let Some(rotation) = rotation { if let Some(v) = operation.get_mut("value").and_then(Value::as_object_mut) { v.insert("rotation".into(), rotation); } }
            rows.push(MoveBody { feature: feature.clone(), operation, outputs });
        }
        Ok(rows)
    })
}
fn position(id: &str) -> Value {
    json!({"kind":"state","value":{"kind":"after","value":{"kind":"feature","value":id}}})
}

// Input is the preceding direct member, or this container's start. CADIR has
// no Before(feature) position; arena order cannot establish an input state.
fn input_positions(scope: Scope<'_>) -> Result<BTreeMap<String, Value>, String> {
    let mut found = BTreeMap::new();
    for container in scope.design.rows("containers") {
        let container = payload(container);
        let members = container
            .get("members")
            .and_then(Value::as_array)
            .ok_or("its move-body container members are absent")?;
        let mut previous = None;
        for member in members {
            if kind(member) == Some("feature") {
                let feature = payload(member)
                    .as_str()
                    .ok_or("its move-body member identity is absent")?;
                let at = match previous {
                    Some(previous) => json!({"kind":"after","value":previous}),
                    None => {
                        json!({"kind":"start","value":container.get("id").and_then(Value::as_str).ok_or("its move-body container identity is absent")?})
                    }
                };
                if found
                    .insert(feature.to_owned(), json!({"kind":"state","value":at}))
                    .is_some()
                {
                    return Err("its move-body input position is ambiguous".into());
                }
            }
            previous = Some(member);
        }
    }
    Ok(found)
}

fn resolved(value: Option<&Value>) -> Result<&Value, String> {
    let value = value.ok_or("its transform construction is absent")?;
    if value
        .get("resolved_in")
        .and_then(Value::as_object)
        .is_some_and(|v| !v.is_empty())
    {
        return Err("configured body transforms are not supported yet".into());
    }
    value
        .get("resolved")
        .ok_or_else(|| "its transform construction is not resolved".into())
}
fn point(value: &Value) -> Result<[f64; 3], String> {
    vector(value)
        .filter(|v| v.iter().all(|n| n.is_finite()))
        .ok_or_else(|| "its body transform has no finite coordinates".into())
}
fn motion(value: &Value) -> Result<([f64; 3], Option<Value>), String> {
    if value.get("resolved").is_some() {
        return Err("composed body transform caches are not supported yet".into());
    }
    let steps = value
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("its transform steps are absent")?;
    if steps.is_empty() {
        return Err("its body transform is not resolved".into());
    }
    let mut translation = [0.0; 3];
    let mut rotation = None;
    for step in steps {
        let v = payload(step);
        let delta = match kind(step) {
            Some("translate") => {
                let direction = point(resolved(v.get("direction"))?)?;
                let [x, y, z] = direction;
                let norm = x.hypot(y).hypot(z);
                if norm == 0.0 || !norm.is_finite() {
                    return Err("its body direction is not resolved".into());
                }
                let distance = number(
                    v.get("distance")
                        .ok_or("its body distance is not resolved")?,
                )?;
                // The typed construction already requires a unit direction. Preserve
                // its stored coefficients rather than normalizing them a second time.
                direction.map(|n| n * distance)
            }
            Some("components") => {
                let frame = resolved(v.get("frame"))?;
                let axes = ["x_axis", "y_axis", "z_axis"]
                    .map(|key| point(frame.get(key).unwrap_or(&Value::Null)));
                let [x_axis, y_axis, z_axis] = axes;
                let axes = [x_axis?, y_axis?, z_axis?];
                let mut basis = axes.iter();
                while let Some(axis) = basis.next() {
                    let norm = axis.iter().map(|n| n * n).sum::<f64>();
                    if (norm - 1.0).abs() > 1e-9
                        || basis.clone().any(|other| {
                            axis.iter()
                                .zip(other)
                                .map(|(a, b)| a * b)
                                .sum::<f64>()
                                .abs()
                                > 1e-9
                        })
                    {
                        return Err("its body component frame is not orthonormal".into());
                    }
                }
                let values = v
                    .get("delta")
                    .and_then(Value::as_array)
                    .ok_or("its body components are absent")?;
                let [x, y, z] = values.as_slice() else {
                    return Err("its body components are absent".into());
                };
                let mut delta = [0.0; 3];
                for (axis, length) in axes.iter().zip([number(x)?, number(y)?, number(z)?]) {
                    for (d, a) in delta.iter_mut().zip(axis) {
                        *d += a * length;
                    }
                }
                delta
            }
            Some("point_to_point") => {
                let from = point(resolved(v.get("from"))?)?;
                let to = point(resolved(v.get("to"))?)?;
                let mut delta = [0.0; 3];
                for ((d, t), f) in delta.iter_mut().zip(to).zip(from) {
                    *d = t - f;
                }
                delta
            }
            Some("rotate") if rotation.is_none() && translation.iter().all(|n| *n == 0.0) => {
                let axis = resolved(v.get("axis"))?;
                let origin = point(
                    axis.get("origin")
                        .ok_or("its rotation pivot is not resolved")?,
                )?;
                let direction = point(
                    axis.get("direction")
                        .ok_or("its rotation axis is not resolved")?,
                )?;
                let angle = number(v.get("angle").ok_or("its rotation angle is not resolved")?)?;
                rotation =
                    Some(json!({"origin":xyz(origin),"direction":xyz(direction),"angle":angle}));
                [0.0; 3]
            }
            Some(other) => return Err(format!("a {other} body transform is not supported yet")),
            None => return Err("its body transform kind is absent".into()),
        };
        for (t, d) in translation.iter_mut().zip(delta) {
            *t += d;
        }
    }
    if translation.iter().any(|n| !n.is_finite()) {
        return Err("its body transform exceeds finite coordinates".into());
    }
    Ok((translation, rotation))
}
#[cfg(test)]
mod tests;
