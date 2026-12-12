//! Store explicitly declared synthetic feature outputs as design states.
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn strings(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::String(s) => {
            out.insert(s.clone());
        }
        Value::Array(rows) => {
            for row in rows {
                strings(row, out);
            }
        }
        Value::Object(fields) => {
            for field in fields.values() {
                strings(field, out);
            }
        }
        _ => {}
    }
}

pub(super) fn translate(wire: &mut Value, legacy: &Value) {
    let features = legacy
        .pointer("/model/features")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let containers = wire["design"]["containers"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let scopes = wire["design"]["scopes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut evaluations = wire["design"]["evaluations"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    // Rebuild our own snapshots after fixture edits. Captured design evaluations
    // are authoritative and must survive, including deliberately empty states.
    evaluations.retain(|e| {
        !e["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("test:legacy-output-"))
    });
    let geometry = wire["geometry"].clone();
    for (index, container) in containers.iter().enumerate() {
        let Some(scope) = scopes.iter().find(|s| {
            s["roots"]
                .as_array()
                .is_some_and(|r| r.contains(&container["value"]["id"]))
        }) else {
            continue;
        };
        let mut held = BTreeSet::new();
        for (ordinal, member) in container["value"]["members"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let Some(feature) = features.iter().find(|f| f["id"] == member["value"]) else {
                continue;
            };
            let mut outputs = feature["outputs"].as_array().cloned().unwrap_or_default();
            // A base feature declares its held bodies as operands, rather than
            // as newly generated outputs. Preserve even an explicitly empty set.
            let base = feature.pointer("/definition/value");
            let declared = base
                .filter(|op| op["kind"] == "base_feature")
                .and_then(|op| op.pointer("/value/bodies/value/bodies"))
                .and_then(Value::as_array);
            if let Some(bodies) = declared {
                outputs = bodies.clone();
            }
            if outputs.is_empty() && declared.is_none() {
                continue;
            }
            for output in outputs.iter().filter_map(Value::as_str) {
                held.insert(output.to_owned());
            }
            let position = json!({"kind":"state","value":{"kind":"after","value":member}});
            // Explicit captured states are authoritative, including negative fixtures.
            if evaluations
                .iter()
                .any(|e| e["scope"] == scope["definition"] && e["of"] == position)
            {
                continue;
            }
            let mut selected = held.clone();
            loop {
                let before = selected.len();
                for rows in geometry
                    .as_object()
                    .into_iter()
                    .flat_map(|o| o.values())
                    .filter_map(Value::as_array)
                {
                    for row in rows {
                        let owned = ["body", "region", "shell"].iter().any(|key| {
                            row.get(key)
                                .and_then(Value::as_str)
                                .is_some_and(|id| selected.contains(id))
                        });
                        if owned || row["id"].as_str().is_some_and(|id| selected.contains(id)) {
                            strings(row, &mut selected);
                        }
                    }
                }
                if before == selected.len() {
                    break;
                }
            }
            let mut records =
                serde_json::to_value(cadmpeg_ir::document::Topology::default()).unwrap();
            for (arena, rows) in records.as_object_mut().unwrap() {
                if let Some(source) = geometry.get(arena).and_then(Value::as_array) {
                    *rows = json!(source
                        .iter()
                        .filter(|r| r["id"].as_str().is_some_and(|id| selected.contains(id)))
                        .collect::<Vec<_>>());
                }
            }
            capture_checkpoint(feature, &mut records);
            let owners: serde_json::Map<String, Value> = held
                .iter()
                .map(|id| (id.clone(), scope["definition"].clone()))
                .collect();
            let mut evaluation = json!({"id":format!("test:legacy-output-{index}:evaluation#{ordinal}"),
                "scope":scope["definition"],"status":"current","of":position,
                "content":{"base":{"kind":"empty"},"delta":{"records":records,"removed":[],"names":[],"owners":owners,"members":{},"instance_bodies":[],"poses":[]}}});
            if feature.pointer("/source_properties/body_centers").is_none() {
                if let Some(body) = held.iter().next() {
                    evaluation["native_ref"] = json!(body);
                }
            }
            evaluations.push(evaluation);
        }
    }
    wire["design"]["evaluations"] = json!(evaluations);
}

/// The old synthetic checkpoint shorthand names box centres rather than storing
/// another copy of the topology. Materialize that copy in the captured state.
pub(super) fn capture_checkpoint(feature: &Value, records: &mut Value) {
    let Some(text) = feature
        .pointer("/source_properties/body_centers")
        .and_then(Value::as_str)
    else {
        return;
    };
    let bodies = rows_in(records, "bodies");
    let entries: Vec<_> = text.split(';').filter(|v| !v.is_empty()).collect();
    if entries.len() != bodies.len() {
        return;
    }
    let mut moves = std::collections::BTreeMap::new();
    for (body, entry) in bodies.iter().zip(entries) {
        let Some((_, coords)) = entry.rsplit_once(':') else {
            return;
        };
        let Some(target) = coords
            .split(',')
            .map(|v| v.parse::<f64>().ok().filter(|v| v.is_finite()))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        if target.len() != 3 {
            return;
        }
        let mut selected = BTreeSet::new();
        strings(&body["id"], &mut selected);
        loop {
            let before = selected.len();
            for arena in records
                .as_object()
                .unwrap()
                .values()
                .filter_map(Value::as_array)
            {
                for row in arena {
                    let owned = ["body", "region", "shell"]
                        .iter()
                        .any(|key| row[key].as_str().is_some_and(|id| selected.contains(id)));
                    if owned || row["id"].as_str().is_some_and(|id| selected.contains(id)) {
                        strings(row, &mut selected);
                    }
                }
            }
            if before == selected.len() {
                break;
            }
        }
        let points: Vec<_> = rows_in(records, "points")
            .into_iter()
            .filter(|p| p["id"].as_str().is_some_and(|id| selected.contains(id)))
            .collect();
        if points.is_empty() {
            return;
        }
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for point in &points {
            for (i, key) in ["x", "y", "z"].iter().enumerate() {
                let Some(n) = point["position"][key].as_f64().filter(|v| v.is_finite()) else {
                    return;
                };
                lo[i] = lo[i].min(n);
                hi[i] = hi[i].max(n);
            }
        }
        let delta: [f64; 3] = std::array::from_fn(|i| target[i] - (lo[i] * 0.5 + hi[i] * 0.5));
        for id in selected.into_iter().filter(|id| {
            ["points", "curves", "surfaces"].iter().any(|arena| {
                rows_in(records, arena)
                    .iter()
                    .any(|row| row["id"].as_str() == Some(id.as_str()))
            })
        }) {
            if let Some(previous) = moves.insert(id, delta) {
                // Shared carriers cannot describe two independently moved bodies.
                if previous != delta {
                    return;
                }
            }
        }
    }
    for (arena, path) in [
        ("points", "/position"),
        ("curves", "/geometry/value/origin"),
        ("curves", "/geometry/value/center"),
        ("surfaces", "/geometry/value/origin"),
        ("surfaces", "/geometry/value/center"),
    ] {
        for row in records[arena].as_array_mut().into_iter().flatten() {
            let Some(delta) = row["id"].as_str().and_then(|id| moves.get(id)) else {
                continue;
            };
            if let Some(point) = row.pointer_mut(path) {
                for (i, key) in ["x", "y", "z"].iter().enumerate() {
                    if let Some(n) = point[key].as_f64() {
                        point[key] = json!(n + delta[i]);
                    }
                }
            }
        }
    }
}

fn rows_in(value: &Value, arena: &str) -> Vec<Value> {
    value[arena].as_array().cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_centers_move_each_body_independently() {
        let mut records = json!({
            "bodies":[{"id":"a"},{"id":"b"}],
            "regions":[{"id":"ra","body":"a","shells":["sa"]},{"id":"rb","body":"b","shells":["sb"]}],
            "shells":[{"id":"sa","region":"ra","members":[{"kind":"wire_edge","id":"ea"}]},
                {"id":"sb","region":"rb","members":[{"kind":"wire_edge","id":"eb"}]}],
            "edges":[{"id":"ea","ends":{"start":"va","end":"va"}},
                {"id":"eb","ends":{"start":"vb","end":"vb"}}],
            "vertices":[{"id":"va","point":"pa"},{"id":"vb","point":"pb"}],
            "points":[{"id":"pa","position":{"x":0.,"y":0.,"z":0.}},
                {"id":"pb","position":{"x":0.,"y":0.,"z":0.}}],
            "curves":[],"surfaces":[]});
        capture_checkpoint(
            &json!({"source_properties":{"body_centers":"1:5,5,10;2:5,5,5"}}),
            &mut records,
        );
        assert_eq!(
            records["points"][0]["position"],
            json!({"x":5.,"y":5.,"z":10.})
        );
        assert_eq!(
            records["points"][1]["position"],
            json!({"x":5.,"y":5.,"z":5.})
        );
    }

    #[test]
    fn outputs_introduce_only_the_declared_body_at_each_position() {
        let mut wire = json!({"geometry":{"bodies":[{"id":"a","kind":"solid"},{"id":"b","kind":"solid"}],
            "regions":[{"id":"ra","body":"a","shells":[]},{"id":"rb","body":"b","shells":[]}]},
            "design":{"scopes":[{"definition":"part","roots":["timeline"]}],
            "containers":[{"value":{"id":"timeline","members":[{"kind":"feature","value":"first"},{"kind":"feature","value":"second"}]}}]}});
        let legacy = json!({"model":{"features":[{"id":"first","outputs":["a"]},{"id":"second","outputs":["b"]}]}});
        translate(&mut wire, &legacy);
        let evaluations = wire["design"]["evaluations"].as_array().unwrap();
        assert_eq!(
            evaluations[0]["content"]["delta"]["records"]["bodies"],
            json!([{"id":"a","kind":"solid"}])
        );
        assert_eq!(
            evaluations[0]["content"]["delta"]["records"]["regions"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            evaluations[1]["content"]["delta"]["records"]["bodies"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let original = wire["design"]["evaluations"].clone();
        translate(&mut wire, &legacy);
        assert_eq!(wire["design"]["evaluations"], original);
    }
    #[test]
    fn fixture_edits_refresh_generated_states_but_keep_captured_states() {
        let mut wire = json!({"geometry":{"bodies":[{"id":"a","kind":"solid"}]},
            "design":{"scopes":[{"definition":"part","roots":["timeline"]}],
            "containers":[{"value":{"id":"timeline","members":[{"kind":"feature","value":"first"}]}}]}});
        let legacy = json!({"model":{"features":[{"id":"first","outputs":["a"]}]}});
        translate(&mut wire, &legacy);
        wire["geometry"]["bodies"][0]["name"] = json!("edited");
        translate(&mut wire, &legacy);
        assert_eq!(
            wire["design"]["evaluations"][0]["content"]["delta"]["records"]["bodies"][0]["name"],
            "edited"
        );
        wire["design"]["evaluations"][0]["id"] = json!("captured:evaluation#1");
        let captured = wire["design"]["evaluations"].clone();
        wire["geometry"]["bodies"][0]["name"] = json!("another edit");
        translate(&mut wire, &legacy);
        assert_eq!(wire["design"]["evaluations"], captured);
    }

    #[test]
    fn empty_base_operands_store_a_proven_empty_state() {
        let mut wire = json!({"geometry":{"bodies":[]},
            "design":{"scopes":[{"definition":"part","roots":["timeline"]}],
            "containers":[{"value":{"id":"timeline","members":[{"kind":"feature","value":"base"}]}}]}});
        translate(
            &mut wire,
            &json!({"model":{"features":[{"id":"base","outputs":[],
            "definition":{"kind":"operation","value":{"kind":"base_feature","value":{
                "bodies":{"kind":"resolved","value":{"bodies":[]}}}}}}]}}),
        );
        assert_eq!(wire["design"]["evaluations"].as_array().unwrap().len(), 1);
        assert_eq!(
            wire["design"]["evaluations"][0]["content"]["delta"]["records"]["bodies"],
            json!([])
        );
    }
}
