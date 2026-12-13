//! SolidWorks imports have no recipe. Never replay a changed final body as their base.
use super::{json::kind, states::StateIndex, Plan};
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

fn is_imported(operation: &Value) -> bool {
    let native = operation.pointer("/value/kind");
    kind(operation) == Some("native")
        && native.is_some_and(|v| {
            v.as_str() == Some("sldprt:Imported")
                || (v.get("codec").and_then(Value::as_str) == Some("sldprt")
                    && v.pointer("/value/kind").and_then(Value::as_str) == Some("text")
                    && v.pointer("/value/value").and_then(Value::as_str) == Some("Imported"))
        })
}

fn harmless(operation: &Value) -> bool {
    matches!(kind(operation), Some("sketch" | "datum"))
        || operation.pointer("/value/kind").and_then(Value::as_str) == Some("sldprt:tree_node")
}

fn adds_only(operation: &Value) -> bool {
    matches!(
        kind(operation),
        Some("extrude" | "revolve" | "sweep" | "loft" | "helical_sweep" | "primitive")
    ) && operation
        .pointer("/value/output/boolean/kind")
        .and_then(Value::as_str)
        == Some("new_body")
}

fn base(bodies: &[String], proof: &str) -> Value {
    json!({"kind":"base_feature","value":{"bodies":{"kind":"resolved","value":{"bodies":bodies,"native":proof}}}})
}

pub(super) fn prepare(plan: &mut Plan, ir: &CadIr, states: &StateIndex<'_>) {
    for (ordinal, id) in plan.order.members.iter().enumerate() {
        let operation = |id: &String| {
            plan.features
                .get(id)
                .and_then(|f| f.pointer("/definition/operation"))
        };
        let Some(op) = operation(id) else { continue };
        if !is_imported(op) {
            continue;
        }
        // Tool evaluations and ordinal model evaluations are resolved by the shared
        // state index, including topology retained outside the final geometry.
        let captured = states.made_by(id);
        let result = if captured.len() == 1 {
            Ok(json!({"kind":"base_feature","value":{"bodies":{"kind":"unresolved"}}}))
        } else if captured.len() > 1 {
            Err("Imported body is not supported yet: more than one captured ordinal body is stated; a unique feature body payload or state is required".into())
        } else {
            let before_clear = plan
                .order
                .members
                .iter()
                .take(ordinal)
                .all(|id| operation(id).is_some_and(harmless));
            let later: Vec<_> = plan
                .order
                .members
                .iter()
                .skip(ordinal.saturating_add(1))
                .collect();
            let result = unchanged_final(plan, ir, states, id, &later);
            if before_clear && plan.order.scopes.len() == 1 {
                result
            } else {
                Err("Imported body is not supported yet: no feature body payload or unique body state at its ordinal; an unambiguous first solid feature in one scope is required".into())
            }
        };
        plan.imported.insert(id.clone(), result);
    }
}

// Look at all operands, not just boolean targets: a new solid can still use a
// face, edge, body or generated result of the import as its construction input.
fn strings(value: &Value, depth: usize, out: &mut BTreeSet<String>) -> bool {
    if depth > 64 {
        return false;
    }
    match value {
        Value::String(s) => {
            out.insert(s.clone());
            true
        }
        Value::Array(rows) => rows.iter().all(|v| strings(v, depth + 1, out)),
        Value::Object(fields) => fields.values().all(|v| strings(v, depth + 1, out)),
        _ => true,
    }
}

fn outputs(states: &StateIndex<'_>, id: &str) -> BTreeSet<String> {
    states
        .named_outputs(id)
        .into_iter()
        .chain(states.final_outputs(id))
        .collect()
}

// Topology records form an identity graph. Include descendants and referenced
// edges/vertices, so face and edge picks cannot evade the body-level check.
fn entities(ir: &CadIr, body: &str) -> Result<BTreeSet<String>, String> {
    let wire =
        serde_json::to_value(&ir.geometry).map_err(|_| "body topology cannot be inspected")?;
    let mut graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let rows: Vec<_> = wire
        .as_object()
        .into_iter()
        .flat_map(|o| o.values())
        .filter_map(Value::as_array)
        .flatten()
        .collect();
    let ids: BTreeSet<_> = rows
        .iter()
        .filter_map(|r| r.get("id").and_then(Value::as_str))
        .collect();
    for row in &rows {
        let Some(id) = row.get("id").and_then(Value::as_str) else {
            continue;
        };
        let mut refs = BTreeSet::new();
        if !strings(row, 0, &mut refs) {
            return Err("body topology exceeds the inspection depth".into());
        }
        for target in refs
            .iter()
            .filter(|r| ids.contains(r.as_str()) && r.as_str() != id)
        {
            graph.entry(id.into()).or_default().insert(target.clone());
            graph.entry(target.clone()).or_default().insert(id.into());
        }
    }
    let mut found = BTreeSet::from([body.to_owned()]);
    let mut queue = VecDeque::from([body.to_owned()]);
    while let Some(id) = queue.pop_front() {
        for target in graph.get(&id).into_iter().flatten() {
            if found.insert(target.clone()) {
                queue.push_back(target.clone());
            }
        }
    }
    Ok(found)
}

fn unchanged_final(
    plan: &Plan,
    ir: &CadIr,
    states: &StateIndex<'_>,
    id: &str,
    later: &[&String],
) -> Result<Value, String> {
    let refuse = |why: &str| {
        format!("Imported body is not supported yet: no feature body payload or unique body state at its ordinal; {why}")
    };
    let final_ids: BTreeSet<String> = ir
        .geometry
        .bodies
        .iter()
        .map(|b| b.id.as_str().to_owned())
        .collect();
    let own = outputs(states, id);
    if own.len() > 1 || !own.is_subset(&final_ids) {
        return Err(refuse("the imported body's final identity is ambiguous"));
    }
    let mut attributed = BTreeSet::new();
    for next in later {
        let op = plan
            .features
            .get(*next)
            .and_then(|f| f.pointer("/definition/operation"))
            .ok_or_else(|| refuse("a later operation is missing"))?;
        if harmless(op) {
            continue;
        }
        // Native Imported steps also add independent bodies, provided their
        // final outputs are uniquely attributable. Unknown natives stay refused.
        let stored = kind(op) == Some("stored")
            && op.get("value").is_some_and(super::ops::is_imported_solid);
        if !adds_only(op) && !is_imported(op) && !stored {
            return Err(refuse(
                "a later feature may modify, consume, split or pattern the imported body",
            ));
        }
        let mut made = outputs(states, next);
        if stored {
            made.extend(
                op.pointer("/value/bodies")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned),
            );
        }
        if (made.is_empty() && own.is_empty())
            || !made.is_subset(&final_ids)
            || !made.is_disjoint(&attributed)
            || !made.is_disjoint(&own)
        {
            return Err(refuse(
                "later independent final bodies cannot be uniquely attributed",
            ));
        }
        attributed.extend(made);
    }
    let remaining: BTreeSet<_> = if own.is_empty() {
        final_ids.difference(&attributed).cloned().collect()
    } else {
        own.clone()
    };
    if remaining.len() != 1 {
        return Err(refuse(
            "final body count and creator attribution do not identify exactly one imported body",
        ));
    }
    let body = remaining
        .first()
        .ok_or_else(|| refuse("the final imported body is missing"))?;
    let mut protected = entities(ir, body).map_err(|why| refuse(&why))?;
    protected.insert(id.to_owned());
    for next in later {
        if states
            .consumed_by(next)
            .iter()
            .any(|b| b.id == *body || b.state_of.as_deref() == Some(body.as_str()))
        {
            return Err(refuse(
                "a later state consumes or changes the imported body",
            ));
        }
    }
    for next in later {
        let feature = plan
            .features
            .get(*next)
            .ok_or_else(|| refuse("a later feature is missing"))?;
        let mut refs = BTreeSet::new();
        if !strings(feature, 0, &mut refs) || !refs.is_disjoint(&protected) {
            return Err(refuse(
                "a later feature targets or picks the imported body or its entities",
            ));
        }
        // A sketch owned by a later operation may carry the actual face/edge pick.
        for sketch in super::json::rows(&plan.design, "sketches")
            .filter(|s| s.get("owner").and_then(Value::as_str) == Some(next.as_str()))
        {
            let mut refs = BTreeSet::new();
            for entity in super::json::rows(&plan.design, "sketch_entities")
                .filter(|e| e.get("sketch") == sketch.get("id"))
            {
                if !strings(entity, 0, &mut refs) {
                    return Err(refuse("a later sketch entity exceeds the inspection depth"));
                }
            }
            if !strings(sketch, 0, &mut refs) || !refs.is_disjoint(&protected) {
                return Err(refuse(
                    "a later sketch picks the imported body or its entities",
                ));
            }
        }
    }
    let proof = if own.is_empty() {
        "final_count_and_creator_attribution"
    } else {
        "surviving_body_identity"
    };
    Ok(base(&remaining.into_iter().collect::<Vec<_>>(), proof))
}

/// Counts-only diagnostic for Imported body selection. Does not expose source IDs,
/// names, coordinates, or geometry and does not change the conversion report schema.
pub fn probe(ir: &CadIr) -> Value {
    let Ok(design) = serde_json::to_value(&ir.design) else {
        return json!([]);
    };
    let Ok(mut plan) = Plan::new(&design) else {
        return json!([]);
    };
    let states = StateIndex::new(ir);
    prepare(&mut plan, ir, &states);
    let rows: Vec<_> = plan
        .order
        .members
        .iter()
        .filter_map(|id| {
            let result = plan.imported.get(id)?;
            let captured = states.made_by(id);
            let mut bodies = Vec::new();
            let proof = match result {
                Ok(row)
                    if row.pointer("/value/bodies/kind").and_then(Value::as_str)
                        == Some("unresolved") =>
                {
                    for body in &captured {
                        if let Some(topology) = states.topology(body) {
                            bodies.push(body_counts(&topology, &body.id));
                        }
                    }
                    "ordinal_state"
                }
                Ok(row) => {
                    for body in row
                        .pointer("/value/bodies/value/bodies")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        bodies.push(body_counts(&ir.geometry, body));
                    }
                    row.pointer("/value/bodies/value/native")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                }
                Err(_) => "not_proven",
            };
            Some(json!({"proof":proof,"bodies":bodies}))
        })
        .collect();
    json!(rows)
}

fn body_counts(topology: &cadmpeg_ir::document::Topology, body: &str) -> Value {
    let regions: BTreeSet<_> = topology
        .regions
        .iter()
        .filter(|r| r.body.as_str() == body)
        .map(|r| r.id.as_str())
        .collect();
    let shells: BTreeSet<_> = topology
        .shells
        .iter()
        .filter(|s| regions.contains(s.region.as_str()))
        .map(|s| s.id.as_str())
        .collect();
    let faces: Vec<_> = topology
        .faces
        .iter()
        .filter(|f| shells.contains(f.shell.as_str()))
        .collect();
    // Count edge uses through each face loop. This reports topology as supplied,
    // not SolidCraft's later geometric sewing or volume calculation.
    let wire = serde_json::to_value(topology).unwrap_or(Value::Null);
    let loops: BTreeMap<_, _> = super::json::rows(&wire, "loops")
        .filter_map(|r| Some((r.get("id")?.as_str()?, r)))
        .collect();
    let coedges: BTreeMap<_, _> = super::json::rows(&wire, "coedges")
        .filter_map(|r| Some((r.get("id")?.as_str()?, r)))
        .collect();
    let mut uses: BTreeMap<String, usize> = BTreeMap::new();
    let mut complete = !faces.is_empty();
    for face in &faces {
        let Ok(row) = serde_json::to_value(face) else {
            complete = false;
            continue;
        };
        let Some(set) = row.get("loops") else {
            complete = false;
            continue;
        };
        let ids: Vec<_> = if kind(set) == Some("classified") {
            set.get("outer")
                .into_iter()
                .chain(
                    set.get("inner")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten(),
                )
                .collect()
        } else {
            set.get("loops")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .collect()
        };
        if ids.is_empty() {
            complete = false;
        }
        for id in ids {
            let ring = id
                .as_str()
                .and_then(|id| loops.get(id))
                .and_then(|r| r.pointer("/boundary/coedges"))
                .and_then(Value::as_array);
            let Some(ring) = ring else {
                complete = false;
                continue;
            };
            for id in ring {
                if let Some(edge) = id
                    .as_str()
                    .and_then(|id| coedges.get(id))
                    .and_then(|c| c.get("edge"))
                    .and_then(Value::as_str)
                {
                    let count = uses.entry(edge.to_owned()).or_default();
                    *count = count.saturating_add(1);
                } else {
                    complete = false;
                }
            }
        }
    }
    let unpaired = uses.values().filter(|n| **n != 2).count();
    json!({"faces":faces.len(),"shells":shells.len(),"edges":uses.len(),"unpaired_edges":unpaired,
        "closedness": if !complete || uses.is_empty() {"unknown"} else if unpaired == 0 {"edge_uses_paired"} else {"unpaired_edge_uses"}})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_new_bodies_preserve_an_import() {
        assert!(adds_only(
            &json!({"kind":"extrude","value":{"output":{"boolean":{"kind":"new_body"}}}})
        ));
        assert!(!adds_only(
            &json!({"kind":"extrude","value":{"output":{"boolean":{"kind":"apply","op":{"kind":"cut"}}}}})
        ));
        assert!(!adds_only(&json!({"kind":"native"})));
    }
}
