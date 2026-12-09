//! Internal blend transaction. No converter calls this reader.
use super::json::{kind, payload};
use crate::input_edges::stored_state::{self, Request};
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Blend {
    /// Source identity, suppression, ownership and provenance remain available.
    pub feature: Value,
    pub operation: Value,
    pub topology: Value,
}

pub fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<Blend>,
) -> ScopeRead<Blend, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let mut budget = 1_000_000usize;
        for arena in ["features", "containers", "scopes", "evaluations"] {
            let records = scope.design.rows(arena);
            if records.len() > 100_000 { return Err("too many blend history records".into()); }
            for record in records { super::sketch_geometry::bounded(record, 0, &mut budget)?; }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != Source::Design {
            return Err(format!("blend timeline is incomplete: {:?}", timeline.fallback));
        }
        let mut rows = Vec::new();
        for id in timeline.rows.iter().flat_map(|row| &row.members) {
            let feature = scope.design.find("features", id).ok_or("a blend feature is missing")?;
            let operation = feature.pointer("/definition/operation").ok_or("a blend operation is missing")?;
            let name = kind(operation).ok_or("a blend operation kind is missing")?;
            if matches!(name, "native" | "unresolved") {
                return Err("an unresolved operation may contain a blend, which is not supported yet".into());
            }
            if !matches!(name, "fillet" | "chamfer") { continue; }
            if feature.pointer("/definition/assembly").is_some()
                || ["native_options", "source_settings"].iter().any(|key| payload(operation).get(*key).is_some_and(|v| !v.is_null() && v.as_object().is_none_or(|m| !m.is_empty()))) {
                return Err("blend assembly or native overrides are not supported yet".into());
            }
            for key in ["unstated", "placement", "driven_by"] {
                if feature.get(key).is_some() { return Err(format!("blend {key} overrides are not supported yet")); }
            }
            let requests = [Request { feature: id.clone(), input: position(id, "before"), result: position(id, "after") }];
            let states = stored_state::read(view, definition, None, &requests, Vec::new);
            if states.source != Source::Design { return Err(format!("blend states are incomplete: {:?}", states.fallback)); }
            let state = states.rows.first().ok_or("the blend input state is missing")?;
            let edges = state.input.records.get("edges").ok_or("the blend input edges are missing")?;
            let bodies = state.input.records.get("bodies").ok_or("the blend input bodies are missing")?;
            let mut snapshot = view.snapshot();
            let document = snapshot.as_object_mut().ok_or("the blend document is missing")?;
            document.insert("design".into(), serde_json::to_value(cadmpeg_ir::document::Design::default()).map_err(|e| e.to_string())?);
            document.insert("model".into(), serde_json::to_value(cadmpeg_ir::document::Model::default()).map_err(|e| e.to_string())?);
            document.insert("geometry".into(), json!(state.input.records.iter().map(|(arena, records)|
                (arena.clone(), records.values().cloned().collect::<Vec<_>>())).collect::<std::collections::BTreeMap<_,_>>()));
            let input = crate::ir_wire::from_value(snapshot)?;
            if edges.len() > 10_000 { return Err("too many blend input edges".into()); }
            let records: std::collections::BTreeMap<_, _> = state.input.records.values().flat_map(|arena| arena.iter()).map(|(id, value)| (id.as_str(), value)).collect();
            let mut children: std::collections::BTreeMap<&str, Vec<&Value>> = std::collections::BTreeMap::new();
            for (arena, key) in [("regions", "body"), ("faces", "shell")] {
                for row in state.input.records.get(arena).into_iter().flat_map(|arena| arena.values()) {
                    if let Some(parent) = row.get(key).and_then(Value::as_str) { children.entry(parent).or_default().push(row); }
                }
            }
            let mut remaining = 100_000usize;
            let mut ownership = Vec::new();
            for (body, row) in bodies {
                let reached = crate::input_edges::reachable(row, &records, &children, &mut remaining).ok_or("the blend input body topology is incomplete or exceeds the work cap")?;
                ownership.push((body, reached));
            }
            let mut geometry = Vec::new();
            for edge in edges.keys() {
                let mut samples = ownership.iter().filter(|(_, reached)| reached.contains(edge.as_str())).filter_map(|(body, _)| crate::input_edges::sample(&input, edge, body));
                let sample = samples.next().ok_or("the input edge carrier is not supported yet")?;
                if samples.next().is_some() { return Err("the input edge body is ambiguous".into()); }
                geometry.push(sample);
            }
            let topology = json!({"id":format!("{id}:design-input"), "input_of":id,
                "edges":edges.keys().collect::<Vec<_>>(), "edge_geometry":geometry, "bodies":bodies.keys().collect::<Vec<_>>(),
                "faces":[],"face_owners":[],"face_geometry":[],"body_writers":[],"vertices":[]});
            // Projection verifies every named pick against this feature's input, never final geometry.
            let mut operands = payload(operation).clone();
            let groups = operands.get_mut("groups").and_then(Value::as_array_mut).ok_or("blend groups are missing")?;
            let mut variable = Vec::new();
            for (index, group) in groups.iter_mut().enumerate() {
                if group.pointer("/edges/at/kind").and_then(Value::as_str) != Some("input") {
                    return Err("blend edges must name their input evaluation".into());
                }
                if group.pointer("/edges/picks/kind").and_then(Value::as_str) == Some("rule") {
                    let resolved = group.pointer("/edges/picks/value/resolved").and_then(Value::as_array).filter(|picks| !picks.is_empty() && picks.len() <= 256).ok_or("the blend selection rule has no complete cached picks")?.clone();
                    let picks = group.pointer_mut("/edges/picks").ok_or("the blend picks are missing")?;
                    *picks = json!({"kind":"named","value":resolved});
                }
                if name == "fillet" && group.pointer("/radius/kind").and_then(Value::as_str) == Some("variable") {
                    // The legacy mapper refuses this law before reading stations. Preserve
                    // it verbatim so its named chain-direction refusal remains authoritative.
                    variable.push((index, group.get("radius").cloned().ok_or("a radius is missing")?));
                    group.as_object_mut().ok_or("a blend group is malformed")?.insert("radius".into(), json!({"kind":"constant","radius":{"kind":"literal","value":1.0}}));
                }
            }
            let (mut mapped, _) = super::ops::blend(name, &operands, id, std::slice::from_ref(&topology))?;
            for (index, law) in variable {
                let group = mapped.pointer_mut("/value/groups").and_then(Value::as_array_mut).and_then(|groups| groups.get_mut(index)).and_then(Value::as_object_mut).ok_or("a variable blend group is missing")?;
                group.insert("radius".into(), law);
            }
            rows.push(Blend { feature: feature.clone(), operation: mapped, topology });
        }
        Ok(rows)
    })
}
fn position(id: &str, side: &str) -> Value {
    json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir_read::Fallback;
    fn document() -> Value {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut wire = crate::ir_wire::to_value(&ir).unwrap();
        let edge = wire["geometry"]["edges"][0]["id"].clone();
        let records = wire["geometry"].clone();
        let delta = json!({"records":records,"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
        wire["design"] = json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"f"}]}}],
            "features":[{"id":"f","name":"Round","definition":{"operation":{"kind":"fillet","value":{"groups":[{
                "edges":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"edge","value":edge}}]}},
                "radius":{"kind":"constant","radius":{"kind":"literal","value":2.0}}}]}}}}],
            "evaluations":[{"id":"in","scope":"part","status":"current","of":position("f","before"),"content":{"base":{"kind":"empty"},"delta":delta}},
                {"id":"out","scope":"part","status":"current","of":position("f","after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":{"records":{},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}}]});
        wire
    }
    #[test]
    fn design_only_blend_reads_input_geometry_and_dimensions() {
        let mut wire = document();
        wire.as_object_mut().unwrap().remove("model");
        let result = read(&ReadView::from_test_document(wire), "part", |_| vec![]);
        assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
        assert_eq!(
            result.rows[0].operation["value"]["groups"][0]["radius"]["radius"],
            2.0
        );
        assert!(!result.rows[0].topology["edge_geometry"]
            .as_array()
            .unwrap()
            .is_empty());
    }
    #[test]
    fn incomplete_scope_discards_prefix_and_keeps_reason() {
        for mutation in [
            "stale",
            "missing",
            "duplicate",
            "final",
            "setbacks",
            "depth",
            "missing_endpoints",
            "unknown",
            "cycle",
            "prefix",
        ] {
            let mut wire = document();
            match mutation {
                "stale" => wire["design"]["evaluations"][0]["status"] = json!("stale"),
                "missing" => wire["design"]["evaluations"] = json!([]),
                "duplicate" => {
                    let row = wire["design"]["features"][0].clone();
                    wire["design"]["features"].as_array_mut().unwrap().push(row);
                }
                "final" => {
                    wire["design"]["features"][0]["definition"]["operation"]["value"]["groups"][0]
                        ["edges"]["at"]["kind"] = json!("final")
                }
                "missing_endpoints" => {
                    wire["design"]["evaluations"][0]["content"]["delta"]["records"]["vertices"] =
                        json!([]);
                }
                "unknown" => {
                    wire["design"]["features"][0]["definition"]["operation"]["value"]["groups"][0]
                        ["edges"]["picks"]["value"][0]["target"]["value"] = json!("absent")
                }
                "prefix" => {
                    wire["design"]["features"].as_array_mut().unwrap().push(
                        json!({"id":"later","definition":{"operation":{"kind":"unresolved"}}}),
                    );
                    wire["design"]["containers"][0]["value"]["members"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"kind":"feature","value":"later"}));
                }
                "cycle" => {
                    wire["design"]["evaluations"][0]["content"]["base"] =
                        json!({"kind":"evaluation","value":"out"})
                }
                "setbacks" => {
                    wire["design"]["features"][0]["definition"]["operation"]["value"]["setbacks"] =
                        json!([1])
                }
                _ => {
                    let mut nested = json!(true);
                    for _ in 0..70 {
                        nested = json!([nested]);
                    }
                    wire["design"]["features"][0]["extra"] = nested;
                }
            }
            let baseline = vec![Blend {
                feature: json!({"name":"Legacy refusal"}),
                operation: json!({"kind":"native"}),
                topology: Value::Null,
            }];
            let result = read(&ReadView::from_test_document(wire), "part", |_| {
                baseline.clone()
            });
            assert_eq!(result.source, Source::Legacy);
            assert!(matches!(result.fallback, Some(Fallback::Incomplete(_))));
            assert_eq!(result.rows, baseline);
        }
    }
}
