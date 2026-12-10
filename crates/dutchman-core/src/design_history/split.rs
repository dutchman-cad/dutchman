//! Atomic split and Boolean operand reads. Deliberately disconnected from converters.
use super::json::{kind, payload, text};
use crate::input_edges::stored_state::{self, Request};
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    pub feature: Value,
    pub operation: Value,
    /// Exact input records, never the final body's later version.
    pub bodies: Vec<Value>,
    /// Resolved input records for historical face selections.
    pub input_records: BTreeMap<String, Vec<Value>>,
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
            if !matches!(label, "split" | "combine" | "split_body" | "split_face" | "boolean") { continue; }
            if operation.as_object().is_none_or(|fields| fields.len() != 2)
                || feature.pointer("/definition/assembly").is_some() {
                return Err("split operation overrides are not supported yet".into());
            }
            let _: cadmpeg_ir::design::feature::FeatureOperation = serde_json::from_value(operation.clone())
                .map_err(|error| format!("its split operation is not completely readable: {error}"))?;
            let normalized = normalize(operation)?;
            let operation = &normalized;
            let label = kind(operation).ok_or("its normalized split kind is missing")?;
            // Unknown operation fields must never silently become defaults.
            let value = payload(operation);
            let allowed = if matches!(label, "combine" | "boolean") {
                &["operands", "op", "keep_tools", "destination", "native_options", "source_settings"][..]
            } else { &["targets", "tool", "method", "native_options", "source_settings"][..] };
            let fields = value.as_object().ok_or("its split operands are missing")?;
            if fields.keys().any(|key| !allowed.contains(&key.as_str())) { return Err("split options are not supported yet".into()); }
            for key in ["placement", "driven_by", "unstated"] {
                if feature.get(key).is_some() { return Err(format!("split {key} is not supported yet")); }
            }
            for key in ["native_options", "source_settings"] {
                if value.get(key).is_some_and(|v| v.as_object().is_none_or(|v| !v.is_empty())) { return Err(format!("split {key} is not supported yet")); }
            }
            if value.get("destination").is_some_and(|v| !v.is_null() && v.as_str() != Some("target_component")) { return Err("a Boolean destination is not supported yet".into()); }
            let mut face_selections = Vec::new();
            let mut ids = Vec::new();
            let mut mapped = value.clone();
            if matches!(label, "combine" | "boolean") {
                let operands = value.get("operands").ok_or("its boolean operands are missing")?;
                if operands.as_object().is_none_or(|v| v.len() != 2) { return Err("its Boolean operand options are not supported yet".into()); }
                let target = selection(operands.get("target"))?;
                let tools = selection(operands.get("tools"))?;
                ids.extend(target.clone()); ids.extend(tools.clone());
                if let Some(fields) = mapped.as_object_mut() { fields.insert("operands".into(), json!({"target":{"kind":"bodies","value":target},"tools":{"kind":"bodies","value":tools}})); }
                if !matches!(text(value, "op"), Some("join" | "cut" | "intersect")) { return Err("its boolean operation is not supported yet".into()); }
                if value.get("keep_tools").is_some_and(|v| !v.is_boolean()) { return Err("its keep-tools value is not resolved".into()); }
            } else {
                let targets = if label == "split_face" {
                    let faces = named(value.get("targets"), "face")?;
                    face_selections.push(("targets", faces));
                    Vec::new()
                } else { selection(value.get("targets"))? };
                ids.extend(targets.clone());
                if label != "split_face" { if let Some(fields) = mapped.as_object_mut() { fields.insert("targets".into(), json!({"kind":"bodies","value":targets})); } }
                let tool = value.get("tool").ok_or("its splitting tool is not resolved")?;
                if label == "split_face" {
                    let method = value.get("method").ok_or("its face split method is missing")?;
                    if method.as_object().is_none_or(|v| v.keys().any(|k| !matches!(k.as_str(), "kind" | "extend"))) || kind(method) != Some("surface_intersection") || method.get("extend").and_then(Value::as_bool).is_none() { return Err("its face split method is not supported yet".into()); }
                } else if value.get("method").is_some() { return Err("its body split method is not supported yet".into()); }
                if tool.as_object().is_none_or(|v| v.len() != 2) { return Err("its splitting tool options are not supported yet".into()); }
                if !matches!(kind(tool), Some("plane" | "sketch" | "body" | "faces")) { return Err("its splitting tool is not resolved".into()); }
                match kind(tool) {
                    Some("plane") => {
                        let plane = payload(tool).get("plane").and_then(Value::as_str).ok_or("its splitting plane is not resolved")?;
                        if payload(tool).as_object().is_none_or(|v| v.len() != 1) { return Err("its splitting plane options are not supported yet".into()); }
                        let datum = features.get(plane).ok_or("its splitting plane is not an earlier resolved datum plane")?;
                        if datum.pointer("/definition/operation/kind").and_then(Value::as_str) != Some("datum") { return Err("its splitting plane is not a datum".into()); }
                        let datums = super::datum::read(view, definition, |_| vec![]);
                        if datums.source != Source::Design || !datums.rows.iter().any(|row| text(&row.feature, "id") == Some(plane) && row.element == "plane") { return Err("its splitting plane is not completely readable".into()); }
                        let members: Vec<_> = timeline.rows.iter().flat_map(|row| &row.members).collect();
                        let earlier = members.iter().position(|v| v.as_str() == plane);
                        if earlier.is_none() || earlier >= members.iter().position(|v| *v == id) { return Err("its splitting plane is not earlier in the timeline".into()); }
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
                        let members: Vec<_> = timeline.rows.iter().flat_map(|row| &row.members).collect();
                        let geometry = super::sketch_geometry::read(view, definition, |_| vec![]);
                        let row = geometry.rows.iter().find(|row| text(&row.sketch, "id") == Some(sketch));
                        let earlier = row.and_then(|row| members.iter().position(|v| **v == row.owner));
                        if geometry.source != Source::Design || earlier.is_none() || earlier >= members.iter().position(|v| *v == id) {
                            return Err("its splitting sketch is not completely readable".into());
                        }
                    }
                    Some("faces") => { face_selections.push(("tool", named(Some(payload(tool)), "face")?)); }
                    _ => return Err("its splitting tool is not resolved".into()),
                }
            }
            let requests = [Request { feature: id.clone(), input: position(id, "before"), result: position(id, "after") }];
            let states = stored_state::read(view, definition, None, &requests, Vec::new);
            if states.source != Source::Design { return Err(format!("split body state is not complete: {:?}", states.fallback)); }
            let state = states.rows.first().ok_or("its split body state is missing")?;
            if state.input.maps.values().any(|map| !map.is_empty()) {
                return Err("split input state maps are not supported yet".into());
            }
            for (field, faces) in face_selections {
                for face in &faces {
                    if !state.input.records.get("faces").is_some_and(|rows| rows.contains_key(face)) { return Err("its selected face is not in its input state".into()); }
                }
                let historical = json!({"kind":"historical","value":{"state":format!("{id}:input"),"faces":faces}});
                if let Some(fields) = mapped.as_object_mut() {
                    fields.insert(field.into(), if field == "tool" { json!({"kind":"faces","value":historical}) } else { historical });
                }
            }
            let input_records = state.input.records.iter().map(|(arena, rows)| (arena.clone(), rows.values().cloned().collect())).collect();
            let mut bodies = Vec::new();
            for body in ids {
                bodies.push(state.input.records.get("bodies").and_then(|rows| rows.get(&body)).ok_or("its target or tool body is not in its input state")?.clone());
            }
            out.push(Split { feature: (*feature).clone(), operation: json!({"kind":if label == "boolean" { "combine" } else { label },"value":mapped}), bodies, input_records });
        }
        Ok(out)
    })
}
fn position(id: &str, side: &str) -> Value {
    json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}})
}
fn selection(value: Option<&Value>) -> Result<Vec<String>, String> {
    named(value, "body")
}
fn named(value: Option<&Value>, expected: &str) -> Result<Vec<String>, String> {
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
    if value
        .get("at")
        .and_then(Value::as_object)
        .is_none_or(|v| v.len() != 1)
        || picks.as_object().is_none_or(|v| v.len() != 2)
        || kind(picks) != Some("named")
    {
        return Err("its body picks are not resolved".into());
    }
    let picks = payload(picks)
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 10_000)
        .ok_or("its body picks are empty or exceed the selection limit")?;
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for pick in picks {
        if pick.as_object().is_none_or(|v| v.len() != 1) {
            return Err("body instances are not supported yet".into());
        }
        let target = pick.get("target").ok_or("its body target is missing")?;
        if target.as_object().is_none_or(|v| v.len() != 2) || kind(target) != Some(expected) {
            return Err("its selection does not name bodies".into());
        }
        let id = payload(target)
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("its body identity is missing")?;
        if !seen.insert(id) {
            return Err("its body selection repeats a body".into());
        }
        out.push(id.to_owned());
    }
    Ok(out)
}

// Adapt only the supported design facts to the existing mapper contract.
fn normalize(operation: &Value) -> Result<Value, String> {
    let value = payload(operation);
    for key in ["native_options", "source_settings"] {
        if value
            .get(key)
            .is_none_or(|v| v.as_object().is_none_or(|v| !v.is_empty()))
        {
            return Err(format!("split {key} is not supported yet"));
        }
    }
    if kind(operation) == Some("combine") {
        if value.get("new_component").is_some() {
            return Err("a Boolean destination is not supported yet".into());
        }
        let keep = match text(value, "tools_after") {
            Some("kept") => true,
            Some("consumed") => false,
            _ => return Err("its Boolean tool disposition is not supported yet".into()),
        };
        return Ok(
            json!({"kind":"combine","value":{"operands":{"target":value.get("target"),"tools":value.get("tools")},"op":value.get("op").and_then(kind),"keep_tools":keep}}),
        );
    }
    let mode = value.get("mode").ok_or("its split mode is missing")?;
    if kind(mode) != Some("by_tools") || mode.get("kept").is_some() {
        return Err("its split mode or kept pieces are not supported yet".into());
    }
    let targets = mode.get("targets").ok_or("its split targets are missing")?;
    let picks = targets
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .ok_or("its split targets are not named")?;
    let target_kind = picks
        .first()
        .and_then(|v| v.pointer("/target/kind"))
        .and_then(Value::as_str)
        .ok_or("its split target kind is missing")?;
    let label = match target_kind {
        "body" => "split_body",
        "face" => "split_face",
        _ => return Err("its split targets are not supported yet".into()),
    };
    let tools = mode.get("tools").ok_or("its splitting tools are missing")?;
    if kind(tools) != Some("geometry") {
        return Err("its splitting tool is not supported yet".into());
    }
    let selection = tools
        .get("tools")
        .ok_or("its splitting selection is missing")?;
    let tool_picks = selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .ok_or("its splitting tools are not named")?;
    let tool_kind = tool_picks
        .first()
        .and_then(|v| v.pointer("/target/kind"))
        .and_then(Value::as_str)
        .ok_or("its splitting tool kind is missing")?;
    let tool = match tool_kind {
        "body" => json!({"kind":"body","value":selection}),
        "face" => json!({"kind":"faces","value":selection}),
        "sketch" => {
            let sketches = named(Some(selection), "sketch")?;
            if sketches.len() != 1 {
                return Err("multiple splitting sketches are not supported yet".into());
            }
            json!({"kind":"sketch","value":sketches.first()})
        }
        _ => return Err("its splitting tool is not supported yet".into()),
    };
    let extend = match tools.get("extend") {
        Some(v) if v == &json!({"kind":"extended"}) => true,
        Some(v) if v == &json!({"kind":"off"}) => false,
        _ => return Err("its splitting tool extension is not supported yet".into()),
    };
    if mode.get("method") != Some(&json!({"kind":"intersect"})) {
        return Err("its split method is not supported yet".into());
    }
    let mut mapped = json!({"targets":targets,"tool":tool});
    if label == "split_face" {
        if let Some(fields) = mapped.as_object_mut() {
            fields.insert(
                "method".into(),
                json!({"kind":"surface_intersection","extend":extend}),
            );
        }
    } else if extend {
        return Err("body split extension is not supported yet".into());
    }
    Ok(json!({"kind":label,"value":mapped}))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::names::{NameKind, TopoName};
    use cadmpeg_ir::design::ops::body::Combine;
    use cadmpeg_ir::design::ops::shared::ToolDisposition;
    use cadmpeg_ir::design::options::BooleanOp;
    use cadmpeg_ir::design::selection::{
        Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection,
    };

    fn selection<O: MemberOrder>(feature: &str) -> Selection<O> {
        Selection {
            at: Anchor::Input,
            picks: Picks::Named(
                Members::new(vec![Picked {
                    target: PickTarget::Entity(TopoName::Generated {
                        kind: NameKind::Body,
                        feature: cadmpeg_ir::design::ids::FeatureId::mint(feature).unwrap(),
                        role: None,
                        generator: None,
                        index: None,
                    }),
                    context: None,
                    native: None,
                    domain: None,
                    witness: None,
                    resolved: None,
                }])
                .unwrap(),
            ),
            native: None,
        }
    }

    fn combine(disposition: ToolDisposition) -> Value {
        serde_json::to_value(FeatureOperation::Combine(Box::new(Combine {
            target: Some(selection("synthetic:model:feature#1")),
            tools: selection("synthetic:model:feature#2"),
            op: Some(BooleanOp::Cut),
            tools_after: Some(disposition),
            new_component: None,
            native_options: Default::default(),
            source_settings: Default::default(),
        })))
        .unwrap()
    }

    #[test]
    fn combine_preserves_the_design_operation_and_tool_disposition() {
        for (disposition, keep) in [
            (ToolDisposition::Kept, true),
            (ToolDisposition::Consumed, false),
        ] {
            let operation = combine(disposition);
            assert!(
                serde_json::from_value::<cadmpeg_ir::design::feature::FeatureOperation>(
                    operation.clone()
                )
                .is_ok()
            );
            let mapped = normalize(&operation);
            assert_eq!(
                mapped
                    .as_ref()
                    .ok()
                    .and_then(|v| v.pointer("/value/keep_tools")),
                Some(&json!(keep))
            );
            assert_eq!(
                mapped.as_ref().ok().and_then(|v| v.pointer("/value/op")),
                Some(&json!("cut"))
            );
        }
    }

    #[test]
    fn unsupported_design_facts_cannot_disappear_during_normalization() {
        for (key, value) in [
            ("tools_after", json!("absorbed")),
            (
                "new_component",
                json!({"occurrence":"synthetic:model:occurrence#1"}),
            ),
            ("native_options", json!({"unknown":true})),
            ("source_settings", json!({"unknown":true})),
        ] {
            let mut operation = combine(ToolDisposition::Kept);
            if let Some(fields) = operation.get_mut("value").and_then(Value::as_object_mut) {
                fields.insert(key.into(), value);
            }
            assert!(normalize(&operation).is_err(), "{key}");
        }
    }
}
