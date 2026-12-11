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
            let owners: serde_json::Map<String, Value> = held
                .iter()
                .map(|id| (id.clone(), scope["definition"].clone()))
                .collect();
            evaluations.push(json!({"id":format!("test:legacy-output-{index}:evaluation#{ordinal}"),
                "scope":scope["definition"],"status":"current","of":position,
                "content":{"base":{"kind":"empty"},"delta":{"records":records,"removed":[],"names":[],"owners":owners,"members":{},"instance_bodies":[],"poses":[]}}}));
        }
    }
    wire["design"]["evaluations"] = json!(evaluations);
}

#[cfg(test)]
mod tests {
    use super::*;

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
