//! Upgrade Dutchman's earlier internal history-state wire to design evaluations.
//! This operates on neutral IR records, never native file bytes.

use serde_json::{json, Value};

pub(crate) fn upgrade(document: &mut Value) -> Result<(), String> {
    let nests = document
        .pointer_mut("/model/history_bodies")
        .and_then(|value| value.as_array_mut())
        .map(std::mem::take)
        .unwrap_or_default();
    if let Some(model) = document.get_mut("model").and_then(Value::as_object_mut) {
        model.remove("history_bodies");
    }
    if nests.is_empty() {
        return Ok(());
    }
    let fallback = document
        .pointer("/model/product_definitions")
        .and_then(Value::as_array)
        .and_then(|rows| rows.first())
        .and_then(|row| row.get("id"))
        .cloned()
        .ok_or("stored history has no owning product definition")?;
    let features = document
        .pointer("/model/features")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let design = document
        .get_mut("design")
        .and_then(Value::as_object_mut)
        .ok_or("stored history has no design arena")?;
    let existing: std::collections::BTreeSet<String> = design
        .get("evaluations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| row.get("id")?.as_str().map(str::to_owned))
        .collect();
    let mut evaluations = Vec::new();
    for nest in nests {
        let id = nest
            .get("id")
            .and_then(Value::as_str)
            .ok_or("stored history has no identity")?;
        if existing.contains(id) {
            continue;
        }
        let producer = nest.get("produced_by").and_then(Value::as_str);
        let consumer = nest.get("consumed_by").and_then(Value::as_str);
        let feature = producer
            .or(consumer)
            .ok_or("stored history names no feature")?;
        let row = features
            .iter()
            .find(|row| row.get("id").and_then(Value::as_str) == Some(feature));
        let scope = row
            .and_then(|row| row.get("product_definition"))
            .filter(|id| id.is_string())
            .unwrap_or(&fallback);
        let mut topology = nest
            .get("topology")
            .and_then(Value::as_object)
            .cloned()
            .ok_or("stored history has no topology")?;
        let mut body = topology
            .remove("body")
            .ok_or("stored history has no body")?;
        if let Some(state_of) = nest.get("state_of").filter(|value| value.is_string()) {
            let old_id = body.get("id").cloned();
            body.as_object_mut()
                .ok_or("stored history body has no record fields")?
                .insert("id".to_owned(), state_of.clone());
            if let Some(regions) = topology.get_mut("regions").and_then(Value::as_array_mut) {
                for region in regions {
                    if region.get("body") == old_id.as_ref() {
                        region
                            .as_object_mut()
                            .ok_or("stored history region has no record fields")?
                            .insert("body".to_owned(), state_of.clone());
                    }
                }
            }
        }
        topology.insert("bodies".to_owned(), json!([body]));
        // The former single-body nest omitted newer empty geometry arenas.
        for field in ["subds", "procedural_surfaces", "procedural_curves"] {
            topology
                .entry(field.to_owned())
                .or_insert_with(|| json!([]));
        }
        let of = if let Some(producer) = producer {
            json!({"kind":"state","value":{"kind":"after","value":{"kind":"feature","value":producer}}})
        } else {
            // Older internal snapshots could name only their consumer. Give the
            // input its own ordered container start, with the consumer first.
            let container = format!("dutchman:history:container#{}", id.replace([':', '#'], "/"));
            let containers = design
                .entry("containers")
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .ok_or("design containers are not a list")?;
            containers.push(json!({"kind":"ordered","value":{"id":container,"kind":"timeline","members":[{"kind":"feature","value":feature}],"folders":[]}}));
            json!({"kind":"state","value":{"kind":"start","value":container}})
        };
        evaluations.push(json!({"id":id,"scope":scope,"of":of,"status":"current",
            "content":{"base":{"kind":"empty"},"delta":{"records":topology,
            "removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}}));
    }
    design
        .entry("evaluations")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or("design evaluations are not a list")?
        .extend(evaluations);
    Ok(())
}

pub(crate) fn rows(ir: &cadmpeg_ir::CadIr) -> Vec<Value> {
    use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
    let mut rows = Vec::new();
    for evaluation in &ir.design.evaluations {
        let feature = match &evaluation.of {
            Evaluated::State(Position::After(Member::Feature(id))) => Some(id.as_str()),
            _ => None,
        };
        // Input snapshots belong to the next feature in their ordered container.
        // Keep that link in the internal row index so component slicing carries
        // a consumed state even when it has no producing feature.
        let mut consumers = std::collections::BTreeSet::new();
        for container in &ir.design.containers {
            let cadmpeg_ir::design::container::Container::Ordered { id, members, .. } = container
            else {
                continue;
            };
            let mut before = Position::Start(id.clone());
            for member in members {
                if evaluation.of == Evaluated::State(before.clone()) {
                    if let Member::Feature(id) = member {
                        consumers.insert(id.as_str());
                    }
                }
                let stateless = match member {
                    Member::Feature(id) => ir.is_stateless(id, None).unwrap_or(false),
                    Member::Container(_) => false,
                };
                if !stateless {
                    before = Position::After(member.clone());
                }
            }
        }
        let consumer = if consumers.len() == 1 {
            consumers.first().copied()
        } else {
            None
        };
        // These are index links, not a second serialization of every composed
        // scope state. The native evaluation retains its full delta and base;
        // geometry is resolved lazily when replay or component recovery needs it.
        rows.push(json!({"id":evaluation.id,"produced_by":feature,"consumed_by":consumer}));
    }
    rows
}
