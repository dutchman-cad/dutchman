//! Internal, atomic move-face reads. No converter calls this reader.
use super::json::{kind, payload, text};
use crate::input_edges::stored_state::{self, Request};
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct MoveFace {
    pub feature: Value,
    pub operation: Value,
    pub input_topology: Value,
}

pub fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<MoveFace>,
) -> ScopeRead<MoveFace, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let mut budget = 1_000_000;
        for arena in ["features", "containers", "scopes", "evaluations"] {
            let rows = scope.design.rows(arena);
            if rows.len() > 100_000 { return Err("too many move-face history records".into()); }
            for row in rows { super::sketch_geometry::bounded(row, 0, &mut budget)?; }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != Source::Design {
            return Err(format!("move-face timeline is not complete: {:?}", timeline.fallback));
        }
        if timeline.rows.iter().flat_map(|row| &row.positions).any(|position|
            matches!(&position.rollback, super::timeline::scoped::Rollback::Before { .. })) {
            return Err("move-face rollback is not supported yet".into());
        }
        let mut features = BTreeMap::new();
        for feature in scope.design.rows("features") {
            let id = text(feature, "id").ok_or("a move-face feature has no id")?;
            if features.insert(id, feature).is_some() { return Err("move-face feature identities are ambiguous".into()); }
        }
        let owners = super::sketch_geometry::owners(scope)?;
        let mut rows = Vec::new();
        for id in timeline.rows.iter().flat_map(|row| &row.members) {
            let feature = features.get(id.as_str()).ok_or("a move-face feature is missing")?;
            let operation = feature.pointer("/definition/operation").ok_or("a history operation is missing")?;
            match kind(operation) {
                Some("move_face") => (),
                Some("native" | "unresolved") | None => return Err("its move-face construction is not resolved".into()),
                _ => continue,
            }
            if owners.get(id).is_none_or(|claims| claims.len() != 1 || claims.first().is_none_or(|claim| claim != definition)) {
                return Err("move-face scope ownership is ambiguous".into());
            }
            if rows.len() >= 256 { return Err("too many move-face operations in one scope".into()); }
            let body = payload(operation);
            for key in ["placement", "driven_by", "unstated", "component"] {
                if feature.get(key).is_some() { return Err(format!("move-face {key} is not supported yet")); }
            }
            super::ops::refuse_stated(body, &["faces", "motion"], &[])?;
            let motion = body.get("motion").ok_or("the motion of its faces is not given")?;
            // Preserve unresolved motion and parameter bindings for the existing mapper's
            // named refusal; never decompose an affine matrix into a normal offset.
            let motion = normalize_motion(motion)?;
            let selection = body.get("faces").ok_or("its faces are not given")?;
            if selection.get("native").is_some() || selection.get("at").and_then(kind) != Some("input") {
                return Err("moved faces must come from the feature's own input topology".into());
            }
            let picks = selection.get("picks").ok_or("its face picks are missing")?;
            let picks = match kind(picks) {
                Some("named") => payload(picks).as_array(),
                Some("rule") => payload(picks).get("resolved").and_then(Value::as_array),
                _ => None,
            }.filter(|p| !p.is_empty() && p.len() <= 10_000).ok_or("its face selection is not resolved")?;
            let mut faces = Vec::new();
            for pick in picks {
                if pick.as_object().is_none_or(|p| p.len() != 1) { return Err("move-face instances are not supported yet".into()); }
                let target = pick.get("target").ok_or("its face target is missing")?;
                if kind(target) != Some("face") { return Err("its selection does not name whole faces".into()); }
                faces.push(payload(target).as_str().ok_or("its face identity is missing")?);
            }
            let position = json!({"kind":"state","value":{"kind":"before","value":{"kind":"feature","value":id}}});
            let request = Request {feature:id.clone(), input:position.clone(), result:position};
            let states = stored_state::read(view, definition, None, &[request], Vec::new);
            if states.source != Source::Design { return Err(format!("move-face input state: {:?}", states.fallback)); }
            let state = states.rows.first().ok_or("its input state is missing")?;
            let held = state.input.records.get("faces").ok_or("its input faces are missing")?;
            if faces.iter().any(|id| !held.contains_key(*id)) { return Err("some of its faces are not resolved in its input topology".into()); }
            if state.input.maps.values().any(|map| !map.is_empty()) {
                return Err("move-face state-map projection is not supported yet".into());
            }
            let state_id = format!("{id}/design-input");
            let topology = input_topology(&state.input.records, id, &state_id)?;
            rows.push(MoveFace {feature:feature_envelope(feature)?, operation:json!({"kind":"move_face","value":{
                "motion":motion,"faces":{"kind":"historical","value":{"state":state_id,"faces":faces,"native":"design input faces"}}}}), input_topology:topology});
        }
        Ok(rows)
    })
}

fn feature_envelope(feature: &Value) -> Result<Value, String> {
    let mut row = feature.clone();
    if let Some(value) = feature.get("suppressed") {
        let state = if kind(value) == Some("literal") {
            payload(value)
        } else {
            value
        };
        let state = state
            .as_bool()
            .ok_or("move-face suppression is not resolved")?;
        if let Some(fields) = row.as_object_mut() {
            fields.insert("suppressed".into(), json!(state));
        }
    }
    Ok(row)
}

fn input_topology(
    records: &BTreeMap<String, BTreeMap<String, Value>>,
    feature: &str,
    id: &str,
) -> Result<Value, String> {
    if records.values().map(BTreeMap::len).sum::<usize>() > 10_000 {
        return Err("move-face input topology exceeds the resolution limit".into());
    }
    let records: BTreeMap<_, _> = records
        .iter()
        .map(|(arena, rows)| (arena, rows.values().collect::<Vec<_>>()))
        .collect();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry = serde_json::from_value(json!(records))
        .map_err(|e| format!("move-face input topology cannot be read: {e}"))?;
    let regions: BTreeMap<_, _> = ir
        .geometry
        .regions
        .iter()
        .map(|r| (r.id.as_str(), r.body.as_str()))
        .collect();
    let shells: BTreeMap<_, _> = ir
        .geometry
        .shells
        .iter()
        .filter_map(|s| Some((s.id.as_str(), *regions.get(s.region.as_str())?)))
        .collect();
    let faces: BTreeMap<_, _> = ir
        .geometry
        .faces
        .iter()
        .filter_map(|f| Some((f.id.as_str(), *shells.get(f.shell.as_str())?)))
        .collect();
    if faces.len() != ir.geometry.faces.len() {
        return Err("an input face has no owner body".into());
    }
    let loops: BTreeMap<_, _> = ir
        .geometry
        .loops
        .iter()
        .map(|l| (l.id.as_str(), l.face.as_str()))
        .collect();
    let mut edge_faces: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for coedge in &ir.geometry.coedges {
        let face = loops
            .get(coedge.owner_loop.as_str())
            .ok_or("an input face loop is missing")?;
        let members = edge_faces.entry(coedge.edge.as_str()).or_default();
        if !members.contains(face) {
            members.push(face);
        }
    }
    let mut samples = Vec::new();
    for (edge, adjacent) in edge_faces {
        let face = adjacent.first().ok_or("an input edge has no face")?;
        let body = faces.get(face).ok_or("an input face has no owner body")?;
        let mut sample = crate::input_edges::sample(&ir, edge, body)
            .ok_or("move-face input edge geometry is not supported yet")?;
        if let Some(fields) = sample.as_object_mut() {
            fields.insert("faces".into(), json!(adjacent));
        }
        samples.push(sample);
    }
    Ok(json!({"id":id,"input_of":feature,
        "faces":ir.geometry.faces.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
        "edges":ir.geometry.edges.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        "bodies":ir.geometry.bodies.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
        "face_owners":faces.iter().map(|(face,body)| json!({"face":face,"body":body})).collect::<Vec<_>>(),
        "edge_geometry":samples,"vertices":[],"face_geometry":[],"body_writers":[]}))
}

fn normalize_motion(motion: &Value) -> Result<Value, String> {
    let keys: &[&str] = match kind(motion) {
        Some("offset") => &["kind", "distance"],
        Some("translate") => &["kind", "direction", "distance"],
        Some("rotate") => &["kind", "axis_origin", "axis_dir", "angle"],
        _ => return Err("the motion of its faces is not resolved".into()),
    };
    let tagged = motion.get("value");
    if tagged.is_some() {
        super::ops::refuse_stated(motion, &["kind", "value"], &[])?;
    }
    let body = tagged.unwrap_or(motion);
    super::ops::refuse_stated(body, keys, &[])?;
    for key in keys.iter().copied().filter(|key| *key != "kind") {
        if body.get(key).is_none() {
            return Err(format!("move-face {key} is not resolved"));
        }
    }
    let mut out = body.clone();
    if let Some(fields) = out.as_object_mut() {
        fields.insert("kind".into(), json!(kind(motion)));
    }
    let motion = body;
    for key in ["distance", "angle"] {
        if let Some(value) = motion.get(key) {
            let value = if kind(value) == Some("literal") {
                payload(value)
            } else {
                value
            };
            if value.as_f64().is_none_or(|v| !v.is_finite()) {
                return Err(format!("move-face {key} is not resolved"));
            }
            if let Some(fields) = out.as_object_mut() {
                fields.insert(key.into(), value.clone());
            }
        }
    }
    for key in ["direction", "axis_origin", "axis_dir"] {
        if let Some(value) = motion.get(key) {
            let vector = super::json::vector(value)
                .filter(|v| v.iter().all(|x| x.is_finite()))
                .ok_or_else(|| format!("move-face {key} is not resolved"))?;
            if let Some(fields) = out.as_object_mut() {
                fields.insert(key.into(), super::json::xyz(vector));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
