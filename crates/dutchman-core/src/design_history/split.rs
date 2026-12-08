//! Atomic split and Boolean operand reads. Deliberately disconnected from converters.
use super::json::{kind, payload, text};
use crate::input_edges::stored_state::{self, Request};
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    pub feature: Value,
    pub operation: Value,
    /// Exact input records, never the final body's later version.
    pub bodies: Vec<Value>,
}

pub fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<Split>,
) -> ScopeRead<Split, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let mut budget = 1_000_000;
        for arena in ["features", "containers", "scopes", "evaluations", "sketches", "sketch_entities"] {
            let rows = scope.design.rows(arena);
            if rows.len() > 100_000 { return Err("too many split history records".into()); }
            for row in rows { super::sketch_geometry::bounded(row, 0, &mut budget)?; }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != Source::Design { return Err(format!("split timeline is not complete: {:?}", timeline.fallback)); }
        let mut features = BTreeMap::new();
        for row in scope.design.rows("features") {
            let id = text(row, "id").ok_or("a split history feature has no id")?;
            if features.insert(id, row).is_some() { return Err("split feature identities are ambiguous".into()); }
        }
        let mut out = Vec::new();
        for id in timeline.rows.iter().flat_map(|row| &row.members) {
            let feature = features.get(id.as_str()).ok_or("a split history feature is missing")?;
            let operation = feature.pointer("/definition/operation").ok_or("a split history operation is missing")?;
            let label = kind(operation).ok_or("a split history operation has no kind")?;
            if matches!(label, "unresolved" | "native") { return Err("its split or Boolean construction is not resolved".into()); }
            if !matches!(label, "split_body" | "split_face" | "combine" | "boolean") { continue; }
            // Unknown operation fields must never silently become defaults.
            let value = payload(operation);
            let allowed = if matches!(label, "combine" | "boolean") {
                &["operands", "op", "keep_tools", "destination", "native_options", "source_settings"][..]
            } else { &["targets", "tool", "native_options", "source_settings"][..] };
            let fields = value.as_object().ok_or("its split operands are missing")?;
            if fields.keys().any(|key| !allowed.contains(&key.as_str())) { return Err("split options are not supported yet".into()); }
            for key in ["placement", "driven_by", "unstated"] {
                if feature.get(key).is_some() { return Err(format!("split {key} is not supported yet")); }
            }
            for key in ["native_options", "source_settings"] {
                if value.get(key).is_some_and(|v| v.as_object().is_none_or(|v| !v.is_empty())) { return Err(format!("split {key} is not supported yet")); }
            }
            let mut ids = Vec::new();
            let mut mapped = value.clone();
            if matches!(label, "combine" | "boolean") {
                let operands = value.get("operands").ok_or("its boolean operands are missing")?;
                let target = selection(operands.get("target"))?;
                let tools = selection(operands.get("tools"))?;
                ids.extend(target.clone()); ids.extend(tools.clone());
                if let Some(fields) = mapped.as_object_mut() { fields.insert("operands".into(), json!({"target":{"kind":"bodies","value":target},"tools":{"kind":"bodies","value":tools}})); }
                if !matches!(text(value, "op"), Some("join" | "cut" | "intersect")) { return Err("its boolean operation is not supported yet".into()); }
                if value.get("keep_tools").is_some_and(|v| !v.is_boolean()) { return Err("its keep-tools value is not resolved".into()); }
            } else {
                let targets = selection(value.get("targets"))?;
                ids.extend(targets.clone());
                if let Some(fields) = mapped.as_object_mut() { fields.insert("targets".into(), json!({"kind":"bodies","value":targets})); }
                let tool = value.get("tool").ok_or("its splitting tool is not resolved")?;
                // Body and sketch tools remain explicit refusals in the current writer.
                if !matches!(kind(tool), Some("plane" | "sketch" | "body" | "faces")) { return Err("its splitting tool is not resolved".into()); }
                match kind(tool) {
                    Some("plane") => {
                        let plane = payload(tool).get("plane").and_then(Value::as_str).ok_or("its splitting plane is not resolved")?;
                        let datum = features.get(plane).ok_or("its splitting plane is not an earlier resolved datum plane")?;
                        if datum.pointer("/definition/operation/kind").and_then(Value::as_str) != Some("datum") { return Err("its splitting plane is not a datum".into()); }
                        let datums = super::datum::read(view, definition, |_| vec![]);
                        if datums.source != Source::Design { return Err("its splitting plane is not completely readable".into()); }
                        let members: Vec<_> = timeline.rows.iter().flat_map(|row| &row.members).collect();
                        if members.iter().position(|v| v.as_str() == plane) >= members.iter().position(|v| *v == id) { return Err("its splitting plane is not earlier in the timeline".into()); }
                    }
                    Some("body") => {
                        let tools = selection(Some(payload(tool)))?;
                        ids.extend(tools.clone());
                        if let Some(fields) = mapped.as_object_mut() {
                            fields.insert("tool".into(), json!({"kind":"body","value":{"kind":"bodies","value":tools}}));
                        }
                    }
                    Some("sketch") => {
                        let sketch = payload(tool).as_str().ok_or("its splitting sketch is not resolved")?;
                        let geometry = super::sketch_geometry::read(view, definition, |_| vec![]);
                        if geometry.source != Source::Design || !geometry.rows.iter().any(|row| text(&row.sketch, "id") == Some(sketch)) {
                            return Err("its splitting sketch is not completely readable".into());
                        }
                    }
                    // Face and sketch selections need topology/profile translation before
                    // this reader can claim a complete scope.
                    _ => return Err("split face or sketch tools are not supported yet".into()),
                }
            }
            let requests = [Request { feature: id.clone(), input: position(id, "before"), result: position(id, "after") }];
            let states = stored_state::read(view, definition, None, &requests, Vec::new);
            if states.source != Source::Design { return Err(format!("split body state is not complete: {:?}", states.fallback)); }
            let state = states.rows.first().ok_or("its split body state is missing")?;
            let mut bodies = Vec::new();
            for body in ids {
                bodies.push(state.input.records.get("bodies").and_then(|rows| rows.get(&body)).ok_or("its target or tool body is not in its input state")?.clone());
            }
            out.push(Split { feature: (*feature).clone(), operation: json!({"kind":if label == "boolean" { "combine" } else { label },"value":mapped}), bodies });
        }
        Ok(out)
    })
}
fn position(id: &str, side: &str) -> Value {
    json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}})
}
fn selection(value: Option<&Value>) -> Result<Vec<String>, String> {
    let value = value.ok_or("its body selection is missing")?;
    if value.as_object().is_none_or(|fields| {
        fields
            .keys()
            .any(|key| !matches!(key.as_str(), "at" | "picks"))
    }) {
        return Err("body selection options are not supported yet".into());
    }
    if value.pointer("/at/kind").and_then(Value::as_str) != Some("input")
        || value.get("native").is_some()
    {
        return Err("its body selection is not at its input state".into());
    }
    let _: cadmpeg_ir::design::selection::OrderedSelection = serde_json::from_value(value.clone())
        .map_err(|error| format!("its body selection is not completely readable: {error}"))?;
    let picks = value.get("picks").ok_or("its body picks are missing")?;
    if kind(picks) != Some("named") {
        return Err("its body picks are not resolved".into());
    }
    let picks = payload(picks)
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or("its body picks are empty")?;
    let mut out = Vec::new();
    for pick in picks {
        if pick.as_object().is_none_or(|v| v.len() != 1) {
            return Err("body instances are not supported yet".into());
        }
        let target = pick.get("target").ok_or("its body target is missing")?;
        if kind(target) != Some("body") {
            return Err("its selection does not name bodies".into());
        }
        let id = payload(target)
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("its body identity is missing")?;
        if out.iter().any(|known| known == id) {
            return Err("its body selection repeats a body".into());
        }
        out.push(id.to_owned());
    }
    Ok(out)
}
