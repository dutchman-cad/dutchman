//! Private-lane projection measurement. No writer calls this entry point.
use std::collections::BTreeSet;
use dutchman_core::{Model, Report};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use crate::history::{self, Context};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Stop {
    pub index: usize,
    pub kind: String,
    pub refusal: String,
    pub replacement_refusal: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Measurement {
    pub total: usize,
    pub stops: Vec<Stop>,
    pub mapped_after: Vec<usize>,
    pub needs_stored_face_binding: Vec<usize>,
    pub replacements: usize,
}

/// Requires DUTCHMAN_MEASURE_CONTINUE=one or all. Never writes a converted design.
pub fn measure(model: &Model, losses: &[dutchman_core::Loss]) -> Result<Measurement, String> {
    if Run::new().is_none() { return Err("enable the continuation measurement mode".into()); }
    let history = history::map_into(model, &mut Report::default(), &mut Vec::new(),
        &mut history::History::default(), crate::SolidCraftVersion::V0_68_0, true, false,
        &mut history::infer::Unmeasured, None, losses, None)?;
    history.measurement.ok_or_else(|| "measurement did not run".into())
}

pub(crate) struct Run {
    pub summary: Measurement,
    all: bool,
    halted: bool,
    held: Option<BTreeSet<String>>,
    frozen: BTreeSet<String>,
    unknown_birth: BTreeSet<String>,
    redactions: Vec<String>,
}
impl Run {
    pub(crate) fn new() -> Option<Self> {
        let mode = std::env::var("DUTCHMAN_MEASURE_CONTINUE").ok()?;
        if !matches!(mode.as_str(), "one" | "all") { return None; }
        Some(Self {summary: Measurement::default(), all: mode == "all", halted: false, held: None,
            frozen: BTreeSet::new(), unknown_birth: BTreeSet::new(), redactions: Vec::new()})
    }
    pub(crate) fn configure_privacy(&mut self, document: &Value, model: &Model) {
        fn names(v: &Value, out: &mut BTreeSet<String>) {
            match v {
                Value::Object(fields) => { for (key, value) in fields {
                    if matches!(key.as_str(), "name" | "label" | "filename" | "file_name" | "path" | "source_file") {
                        if let Some(text) = value.as_str().filter(|text| !text.is_empty()) { out.insert(text.to_owned()); }
                    }
                    names(value, out);
                } }
                Value::Array(rows) => { for row in rows { names(row, out); } }
                _ => {}
            }
        }
        let mut values = BTreeSet::new();
        names(document, &mut values);
        if !model.name.is_empty() { values.insert(model.name.clone()); }
        if let Some(name) = &model.source_file { values.insert(name.clone()); }
        self.redactions = values.into_iter().collect();
        self.redactions.sort_by_key(|text| std::cmp::Reverse(text.len()));
    }
    fn scrub(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for value in &self.redactions { text = text.replace(value, "<reference>"); }
        redact(&text)
    }
    pub(crate) fn stop(&mut self, position: usize, kind: String, reason: &str) -> bool {
        let refusal = self.scrub(reason);
        self.summary.stops.push(Stop {index: position, kind, refusal,
            replacement_refusal: None});
        let replace = self.all || self.summary.stops.len() == 1;
        self.halted = !replace;
        replace
    }
    pub(crate) fn failed(&mut self, why: &str) {
        self.halted = true;
        let why = self.scrub(why);
        if let Some(stop) = self.summary.stops.last_mut() {
            stop.replacement_refusal = Some(why);
        }
    }
    pub(crate) fn replaced(&mut self, feature: &Value, ctx: &Context) {
        let id = feature.get("id").and_then(Value::as_str).unwrap_or("");
        if let Some(states) = ctx.states() {
            let before = states.input_topology(id);
            let after = states.after_topology(id);
            self.held = after.as_ref().map(inventory);
            if let (Some(held), Some(after)) = (&self.held, after.as_ref()) {
                if let Some(before) = before {
                    let old_ids = inventory(&before);
                    let old_geometry = fingerprints(&before);
                    let new_geometry = fingerprints(after);
                    for id in held {
                        if !old_ids.contains(id) || old_geometry.get(id) != new_geometry.get(id) {
                            self.frozen.insert(id.clone());
                        } else if new_geometry.get(id).is_none() {
                            self.unknown_birth.insert(id.clone());
                        }
                    }
                } else { self.unknown_birth.extend(held.iter().cloned()); }
            }
        }
        self.summary.replacements += 1;
    }
    pub(crate) fn guard(&self, feature: &Value, ctx: &Context) -> Result<bool, String> {
        if self.summary.replacements == 0 { return Ok(false); }
        let mut picks = BTreeSet::new();
        picks_in(super::history::operation(feature), false, &mut picks);
        // Sketch attachment picks live on the bound sketch rather than its feature row.
        if let Some(id) = super::history::operation(feature).pointer("/sketch/sketch").and_then(Value::as_str) {
            if let Some(sketch) = ctx.row("sketches", id) { picks_in(sketch, false, &mut picks); }
        }
        // Projection can turn a face-attached sketch into a solved Cartesian frame.
        // Check its original design picks too, so that solved frame cannot conceal a
        // dangling attachment after a replacement.
        if let Some(id) = feature.get("id").and_then(Value::as_str) {
            if let Some(source) = ctx.design.get("features").and_then(Value::as_array)
                .and_then(|rows| rows.iter().find(|row| row.get("id").and_then(Value::as_str) == Some(id))) {
                let input = ctx.states().and_then(|states| states.input_topology(id));
                source_picks(source, input.as_ref(), &mut picks)?;
                if let Some(sketch_id) = source.pointer("/definition/operation/value").and_then(Value::as_str) {
                    if let Some(sketch) = ctx.design.get("sketches").and_then(Value::as_array)
                        .and_then(|rows| rows.iter().find(|row| row.get("id").and_then(Value::as_str) == Some(sketch_id))) {
                        if let Some(plane) = sketch.get("plane") { source_picks(plane, input.as_ref(), &mut picks)?; }
                    }
                }
            }
        }
        if picks.is_empty() { return Ok(false); }
        let held = self.held.as_ref().ok_or("the carried input topology is unavailable; picks cannot be proven")?;
        if !picks.is_subset(held) {
            return Err("a later face or edge pick is absent from the carried body topology".into());
        }
        if !picks.is_disjoint(&self.unknown_birth) {
            return Err("the before-state is unavailable; stored-face creation cannot be classified".into());
        }
        Ok(!picks.is_disjoint(&self.frozen))
    }
    pub(crate) fn mapped(&mut self, position: usize, feature: &Value, ctx: &Context, stored: bool) {
        if self.halted || self.summary.replacements == 0 { return; }
        self.summary.mapped_after.push(position);
        if stored { self.summary.needs_stored_face_binding.push(position); }
        // Sketches/datums leave the carried bodies alone; a body operation requires its
        // own after-state before a later topology pick can be accepted.
        if !matches!(super::history::operation_kind(feature),
            Some("sketch" | "spatial_sketch" | "datum_plane" | "datum_axis" | "datum_point" | "tree_node" | "reference_image")) {
            self.held = feature.get("id").and_then(Value::as_str)
                .and_then(|id| ctx.states().and_then(|states| states.after_topology(id)))
                .map(|v| inventory(&v));
        }
    }
}
// Include incident edge witnesses in each face fingerprint: an unchanged surface ID
// does not mean an unchanged trim, and source IDs can survive geometry changes.
fn fingerprints(v: &Value) -> std::collections::BTreeMap<String, Vec<Value>> {
    let mut out: std::collections::BTreeMap<String, Vec<Value>> = Default::default();
    for (arena, key) in [("face_geometry", "face"), ("edge_geometry", "edge")] {
        for row in v.get(arena).and_then(Value::as_array).into_iter().flatten() {
            if let Some(id) = row.get(key).and_then(Value::as_str) {
                out.entry(id.to_owned()).or_default().push(row.clone());
            }
            if key == "edge" {
                for face in row.get("faces").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                    out.entry(face.to_owned()).or_default().push(row.clone());
                }
            }
        }
    }
    out
}
fn inventory(v: &Value) -> BTreeSet<String> {
    ["faces", "edges"].into_iter().flat_map(|key| v.get(key).and_then(Value::as_array)
        .into_iter().flatten().filter_map(Value::as_str).map(str::to_owned)).collect()
}
fn source_picks(v: &Value, input: Option<&Value>, out: &mut BTreeSet<String>) -> Result<(), String> {
    match v {
        Value::Object(fields) => {
            if let Some(target) = fields.get("target") {
                if let Some(rows) = fields.get("resolved").and_then(Value::as_array) {
                    for row in rows { picks_in(row, false, out); }
                }
                let kind = target.get("kind").and_then(Value::as_str);
                if matches!(kind, Some("face" | "edge")) {
                    if let Some(id) = target.get("value").and_then(Value::as_str) { out.insert(id.to_owned()); }
                } else if kind == Some("entity") && topology_name(target.get("value").unwrap_or(&Value::Null)) {
                    let mut resolved = BTreeSet::new();
                    if let Some(rows) = fields.get("resolved").and_then(Value::as_array) {
                        for row in rows { picks_in(row, false, &mut resolved); }
                    }
                    if resolved.is_empty() {
                        for row in input.and_then(|v| v.get("entity_names")).and_then(Value::as_array).into_iter().flatten() {
                            if row.get("name") == target.get("value") {
                                picks_in(row.get("entity").unwrap_or(&Value::Null), false, &mut resolved);
                            }
                        }
                    }
                    if resolved.is_empty() { return Err("a source face or edge attachment has no bound input identity".into()); }
                    out.extend(resolved);
                }
            }
            for value in fields.values() { source_picks(value, input, out)?; }
        }
        Value::Array(rows) => { for row in rows { source_picks(row, input, out)?; } }
        _ => {}
    }
    Ok(())
}
fn topology_name(v: &Value) -> bool {
    match v {
        Value::Object(fields) => matches!(fields.get("kind").and_then(Value::as_str), Some("face" | "edge"))
            || fields.values().any(topology_name),
        Value::Array(rows) => rows.iter().any(topology_name),
        _ => false,
    }
}
fn picks_in(v: &Value, selected: bool, out: &mut BTreeSet<String>) {
    match v {
        Value::String(id) if selected => { out.insert(id.clone()); }
        Value::Array(rows) => { for row in rows { picks_in(row, selected, out); } }
        Value::Object(fields) => {
            if matches!(fields.get("kind").and_then(Value::as_str), Some("face" | "edge")) {
                if let Some(id) = fields.get("value").and_then(Value::as_str) { out.insert(id.to_owned()); }
            }
            for (key, value) in fields {
            picks_in(value, matches!(key.as_str(), "face" | "edge" | "faces" | "edges"), out);
        } }
        _ => {}
    }
}
fn redact(reason: &str) -> String {
    let mut quote = None;
    let mut out = String::new();
    for c in reason.chars() {
        if let Some(q) = quote {
            if c == q { quote = None; }
        } else if c == '"' || c == '`' {
            quote = Some(c); out.push_str("<reference>");
        } else { out.push(c); }
    }
    out.split_whitespace().map(|word| {
        if word.contains('#') || word.contains('/') || word.chars().any(|c| c.is_ascii_digit()) {
            "<reference>"
        } else { word }
    }).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn run() -> Run {
        Run { summary: Measurement {replacements: 1, ..Default::default()}, all: false,
            halted: false, held: Some(BTreeSet::from(["retained-face".into()])),
            frozen: BTreeSet::from(["retained-face".into()]), unknown_birth: BTreeSet::new(), redactions: Vec::new() }
    }
    #[test]
    fn continuation_binding_requires_a_face_present_on_the_carried_body() {
        let wire = json!({});
        let ctx = Context::new(&wire);
        let feature = |face: &str| json!({"definition":{"kind":"operation", "value":{
            "kind":"delete_face", "value":{"faces":{"kind":"historical", "value":{
                "state":"input", "faces":[face]}}}}}});
        assert_eq!(run().guard(&feature("retained-face"), &ctx), Ok(true));
        assert!(run().guard(&feature("missing-face"), &ctx).is_err());
        let mut absent = run();
        absent.held = None;
        assert!(absent.guard(&feature("retained-face"), &ctx).is_err());
    }
    #[test]
    fn continuation_one_stops_counting_after_the_second_refusal() {
        let mut run = run();
        assert!(run.stop(1, "native".into(), "not supported yet"));
        assert!(!run.stop(3, "fillet".into(), "pick absent"));
        assert!(run.halted);
        assert_eq!(run.summary.stops.len(), 2);
        run.all = true;
        assert!(run.stop(4, "native".into(), "not supported yet"));
    }
    #[test]
    fn continuation_refusals_remove_source_references() {
        assert_eq!(redact("feature \"Private label\" has face#123 at 12.5"),
            "feature <reference> has <reference> at <reference>");
    }
    #[test]
    fn continuation_source_attachments_need_an_evaluated_topology_identity() {
        let name = json!({"kind":"generated","value":{"kind":"face","feature":"synthetic-producer"}});
        let pick = json!({"target":{"kind":"entity","value":name}});
        let mut ids = BTreeSet::new();
        assert!(source_picks(&pick, None, &mut ids).is_err());
        let input = json!({"entity_names":[{"name":name,"entity":{"kind":"face","value":"retained-face"}}]});
        assert!(source_picks(&pick, Some(&input), &mut ids).is_ok());
        assert_eq!(ids, BTreeSet::from(["retained-face".into()]));
    }

    #[test]
    fn continuation_a_retained_id_can_have_changed_face_geometry() {
        let before = json!({"faces":["same-face"], "face_geometry":[{"face":"same-face", "surface":{"radius":1.0}}]});
        let after = json!({"faces":["same-face"], "face_geometry":[{"face":"same-face", "surface":{"radius":2.0}}]});
        assert_eq!(inventory(&before), inventory(&after));
        assert_ne!(fingerprints(&before), fingerprints(&after));
    }

}
