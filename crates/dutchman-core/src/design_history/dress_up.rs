//! Internal dress-up transactions. No converter calls this reader.
use super::json::{kind, payload, text};
use crate::input_edges::stored_state::{self, Request};
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub struct DressUp {
    /// Complete envelope, including identity, suppression and provenance.
    pub feature: Value,
    pub operation: Value,
    /// Versioned input records, never final-body geometry.
    pub topology: Value,
    pub input: BTreeMap<String, BTreeMap<String, Value>>,
}

pub fn read_drafts(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<DressUp>,
) -> ScopeRead<DressUp, String> {
    read(view, definition, "draft", legacy)
}
pub fn read_shells(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<DressUp>,
) -> ScopeRead<DressUp, String> {
    read(view, definition, "shell", legacy)
}
pub fn read_offset_faces(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<DressUp>,
) -> ScopeRead<DressUp, String> {
    read(view, definition, "move_face", legacy)
}
fn read(
    view: &ReadView,
    definition: &str,
    family: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<DressUp>,
) -> ScopeRead<DressUp, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let mut budget = 1_000_000;
        for arena in ["features", "containers", "scopes", "evaluations"] {
            let rows = scope.design.rows(arena);
            if rows.len() > 100_000 { return Err("too many dress-up history records".into()); }
            for row in rows { super::sketch_geometry::bounded(row, 0, &mut budget)?; }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != Source::Design { return Err(format!("dress-up timeline is not complete: {:?}", timeline.fallback)); }
        let mut features = BTreeMap::new();
        for feature in scope.design.rows("features") {
            let id = text(feature, "id").ok_or("a dress-up feature has no id")?;
            if features.insert(id, feature).is_some() { return Err("dress-up feature identities are ambiguous".into()); }
        }
        let mut rows = Vec::new();
        for id in timeline.rows.iter().flat_map(|row| &row.members) {
            let feature = features.get(id.as_str()).ok_or("a dress-up feature is missing")?;
            let operation = feature.pointer("/definition/operation").ok_or("a dress-up operation is missing")?;
            if matches!(kind(operation), None | Some("native" | "unresolved")) { return Err(format!("its {family} operands are not resolved")); }
            if kind(operation) != Some(family) { continue; }
            for key in ["placement", "driven_by", "unstated"] {
                if feature.get(key).is_some() { return Err(format!("dress-up {key} is not supported yet")); }
            }
            let position = |side: &str| json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}});
            let states = stored_state::read(view, definition, None, &[Request { feature: id.clone(), input: position("before"), result: position("after") }], Vec::new);
            if states.source != Source::Design { return Err(format!("dress-up state is not complete: {:?}", states.fallback)); }
            let state = states.rows.first().ok_or("its dress-up input state is missing")?;
            let topology = topology(id, &state.input.records)?;
            let mut operands = payload(operation).clone();
            let keys: &[&str] = if family == "draft" { &["faces", "angle", "outward", "anchor", "second_side"] } else if family == "move_face" { &["faces", "motion"] } else { &["removed_faces", "bodies", "thickness", "outward", "mode", "join"] };
            super::ops::refuse_stated(&operands, keys, &[])?;
            let fields = operands.as_object_mut().ok_or("its dress-up operands are malformed")?;
            let faces = if family == "shell" { "removed_faces" } else { "faces" };
            let selection = fields.get(faces).ok_or("its input faces are not given")?;
            fields.insert(faces.into(), selection_ids(selection, "face", &state.input.records, id)?);
            if family == "draft" {
                for key in ["angle", "outward", "anchor"] { if !fields.contains_key(key) { return Err(format!("its draft {key} is not resolved")); } }
                let anchor = fields.get_mut("anchor").ok_or("its neutral plane is not given")?;
                if kind(anchor) != Some("neutral_plane") { return Err("only fixed-plane drafts are supported yet".into()); }
                super::ops::refuse_stated(anchor, &["kind", "plane", "pull"], &[])?;
                let plane = anchor.get("plane").ok_or("its neutral plane is not given")?;
                let plane = selection_ids(plane, "face", &state.input.records, id)?;
                if let Some(anchor) = anchor.as_object_mut() { anchor.insert("plane".into(), plane); }
                let angle = super::json::number(fields.get("angle").ok_or("its draft angle is not resolved")?)?;
                fields.insert("angle".into(), json!(angle));
            } else if family == "move_face" {
                let motion = fields.get_mut("motion").ok_or("the motion of its faces is not given")?;
                if kind(motion) != Some("offset") { return Err("only face offsets are supported by this internal reader yet".into()); }
                super::ops::refuse_stated(motion, &["kind", "distance"], &[])?;
                let distance = super::json::number(motion.get("distance").ok_or("the distance its faces move is not resolved")?)?;
                if let Some(motion) = motion.as_object_mut() { motion.insert("distance".into(), json!(distance)); }
            } else {
                let thickness = super::json::number(fields.get("thickness").ok_or("its shell thickness is not resolved")?)?;
                fields.insert("thickness".into(), json!(thickness));
                if let Some(bodies) = fields.get("bodies") {
                    let bodies = selection_ids(bodies, "body", &state.input.records, id)?;
                    fields.insert("bodies".into(), bodies);
                }
            }
            if let Some(direction) = fields.get("outward") {
                let direction = super::json::literal(direction).filter(|v| v.is_boolean()).ok_or("its dress-up direction is not resolved")?.clone();
                fields.insert("outward".into(), direction);
            }
            rows.push(DressUp { feature: (*feature).clone(), operation: json!({"kind":family,"value":operands}), topology, input: state.input.records.clone() });
        }
        Ok(rows)
    })
}

/// Preserve selection order; reject instances, partial rules and picks at another state.
fn selection_ids(
    selection: &Value,
    target_kind: &str,
    records: &BTreeMap<String, BTreeMap<String, Value>>,
    feature: &str,
) -> Result<Value, String> {
    super::ops::refuse_stated(selection, &["at", "picks"], &[])?;
    if selection.get("at").and_then(kind) != Some("input") {
        return Err("its dress-up selection is not at the input state".into());
    }
    let picks = selection
        .get("picks")
        .ok_or("its dress-up picks are missing")?;
    let picks = match kind(picks) {
        Some("named") => payload(picks).as_array(),
        Some("rule") => payload(picks).get("resolved").and_then(Value::as_array),
        _ => None,
    }
    .filter(|p| !p.is_empty() && p.len() <= 10_000)
    .ok_or("its dress-up picks are not completely resolved")?;
    let arena = if target_kind == "face" {
        "faces"
    } else {
        "bodies"
    };
    let members = records.get(arena).ok_or("its input topology is missing")?;
    let mut ids = Vec::new();
    let mut seen = BTreeSet::new();
    for pick in picks {
        super::ops::refuse_stated(pick, &["target"], &[])?;
        let target = pick.get("target").ok_or("its dress-up target is missing")?;
        let id = payload(target)
            .as_str()
            .ok_or("its dress-up target has no id")?;
        if kind(target) != Some(target_kind) || !members.contains_key(id) || !seen.insert(id) {
            return Err("its dress-up picks are not unique members of its input topology".into());
        }
        ids.push(id);
    }
    if target_kind == "body" {
        Ok(json!({"kind":"bodies","value":ids}))
    } else {
        Ok(
            json!({"kind":"historical","value":{"state":format!("{feature}:design-input"),"faces":ids,"native":"design input faces"}}),
        )
    }
}

#[cfg(test)]
mod tests;

/// Build mapper checkpoints only from complete evaluated geometry. A partial boundary
/// declines the entire scope rather than quietly falling back to final geometry.
fn topology(
    feature: &str,
    records: &BTreeMap<String, BTreeMap<String, Value>>,
) -> Result<Value, String> {
    if records.values().map(BTreeMap::len).sum::<usize>() > 10_000 {
        return Err("its dress-up input topology exceeds the record cap".into());
    }
    if records.get("edges").is_some_and(|rows| rows.len() > 256) {
        return Err("its dress-up input exceeds the boundary sampling cap".into());
    }
    let geometry: BTreeMap<_, _> = records
        .iter()
        .map(|(arena, rows)| (arena, rows.values().cloned().collect::<Vec<_>>()))
        .collect();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry = serde_json::from_value(json!(geometry))
        .map_err(|e| format!("its dress-up input geometry is not completely readable: {e}"))?;
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let context = cadmpeg_core::decode::DecodeContext::for_loaded_input(&arena, &policy, 0)
        .map_err(|e| e.to_string())?;
    let validation = cadmpeg_ir::validate::validate_neutral_for_decode(&context, &ir, Vec::new())
        .map_err(|e| e.to_string())?;
    context.finish_session().map_err(|e| e.to_string())?;
    if let Some(finding) = validation.findings.iter().find(|f| {
        f.severity >= cadmpeg_ir::report::Severity::Error
            && !f.rule.to_string().starts_with("products.")
    }) {
        return Err(format!(
            "its input topology cannot be read completely: {}",
            finding.message
        ));
    }
    let bodies = records
        .get("bodies")
        .ok_or("its dress-up input body is missing")?;
    let body_rows = bodies.iter().collect::<Vec<_>>();
    let [(body, body_row)] = body_rows.as_slice() else {
        return Err("dress-up input with several bodies is not supported yet".into());
    };
    let body = (*body).clone();
    if body_row.get("transform").is_some_and(|v| !v.is_null()) {
        return Err("placed dress-up input bodies are not supported yet".into());
    }
    let faces = records.get("faces").ok_or("its input faces are missing")?;
    let mut edge_faces: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let row = |arena: &str, id: &str| {
        records
            .get(arena)
            .and_then(|rows| rows.get(id))
            .ok_or_else(|| format!("its input {arena} record {id} is missing"))
    };
    let mut face_geometry = Vec::new();
    let mut owners = Vec::new();
    for (face, value) in faces {
        let loops = value.get("loops").ok_or("its face loops are missing")?;
        let loop_ids = if kind(loops) == Some("classified") {
            let mut ids = vec![loops.get("outer").ok_or("its outer loop is missing")?];
            ids.extend(
                loops
                    .get("inner")
                    .and_then(Value::as_array)
                    .ok_or("its inner loops are missing")?,
            );
            ids
        } else {
            loops
                .get("loops")
                .and_then(Value::as_array)
                .ok_or("its face loops are not resolved")?
                .iter()
                .collect()
        };
        for id in loop_ids {
            let lp = row("loops", id.as_str().ok_or("its loop id is missing")?)?;
            let coedges = lp
                .pointer("/boundary/coedges")
                .and_then(Value::as_array)
                .ok_or("its face boundary is not resolved")?;
            for coedge in coedges {
                let coedge = row(
                    "coedges",
                    coedge.as_str().ok_or("its coedge id is missing")?,
                )?;
                let edge = text(coedge, "edge").ok_or("its boundary edge is missing")?;
                edge_faces
                    .entry(edge.into())
                    .or_default()
                    .push(face.clone());
            }
        }
        let surface = row(
            "surfaces",
            text(value, "surface").ok_or("its face surface is missing")?,
        )?;
        let surface = surface
            .pointer("/geometry/value")
            .ok_or("its input surface is not resolved")?;
        let reversed = match value.get("sense").and_then(Value::as_str) {
            Some("forward") => false,
            Some("reversed") => true,
            _ => return Err("its input face side is missing".into()),
        };
        face_geometry.push(json!({"face":face,"surface":surface,"reversed":reversed}));
        owners.push(json!({"face":face,"body":body}));
    }
    let mut samples = Vec::new();
    for (edge, faces) in &edge_faces {
        let mut sample = crate::input_edges::sample(&ir, edge, &body)
            .ok_or("its input boundary curve is not supported yet")?;
        if let Some(sample) = sample.as_object_mut() {
            sample.insert("faces".into(), json!(faces));
        }
        samples.push(sample);
    }
    Ok(
        json!({"id":format!("{feature}:design-input"),"input_of":feature,"bodies":[body],"faces":faces.keys().collect::<Vec<_>>(),"edges":edge_faces.keys().collect::<Vec<_>>(),"edge_geometry":samples,"face_geometry":face_geometry,"face_owners":owners,"body_writers":[],"vertices":[]}),
    )
}
