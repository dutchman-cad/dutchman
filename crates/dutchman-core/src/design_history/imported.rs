//! The body a SolidWorks Imported step brings in.
//!
//! An import has no recipe, so the step can only be replayed by importing its body again. That
//! body must be the one the step made: a stored state from right after the step, or a final body
//! nothing after the step changed. A final body that a later step may have changed is never used
//! as the import, because the later step would then apply twice.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::json::{kind, payload, rows, text};
use super::states::StateIndex;
use super::Plan;

/// How deep a record is searched for the ids it names.
const MAX_DEPTH: usize = 64;

/// The proven body of an Imported step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Import {
    /// The final geometry still holds the body as the step made it.
    Final(String),
    /// A stored state from right after the step holds the body; a later step changed it.
    Historical,
}

impl Import {
    /// The model-history operation that brings the body in.
    pub(super) fn operation(&self) -> Value {
        match self {
            // The bodies are named by the row's outputs, as for every other imported solid.
            Self::Final(_) => json!({"kind":"stored_geometry","value":{}}),
            // The writer reads the body from the stored state after the step.
            Self::Historical => {
                json!({"kind":"base_feature","value":{"bodies":{"kind":"unresolved"}}})
            }
        }
    }
}

/// Whether the operation is a SolidWorks import whose type the reader left native.
fn is_native_import(operation: &Value) -> bool {
    kind(operation) == Some("native") && text(payload(operation), "kind") == Some("sldprt:Imported")
}

/// Whether the operation is an imported solid the reader typed without naming its bodies.
fn is_unbound_import(id: &str, operation: &Value) -> bool {
    let value = payload(operation);
    id.starts_with("sldprt:")
        && kind(operation) == Some("stored")
        && value.get("origin").and_then(kind) == Some("imported")
        && value.get("bodies").is_none_or(Value::is_null)
        && value
            .get("tessellations")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
}

/// Whether the step leaves every body as it is.
fn harmless(feature: &Value) -> bool {
    feature
        .pointer("/definition/operation")
        .and_then(kind)
        .is_some_and(|kind| kind == "datum")
        || super::timeline::independent_group_feature(feature)
}

/// Whether the step only adds bodies.
fn adds_only(operation: &Value) -> bool {
    matches!(
        kind(operation),
        Some("extrude" | "revolve" | "sweep" | "loft" | "helical_sweep" | "primitive")
    ) && operation
        .pointer("/value/output/boolean/kind")
        .and_then(Value::as_str)
        == Some("new_body")
}

/// The body of every active SolidWorks import, or why it can't be told.
pub(super) fn read(
    plan: &Plan,
    ir: &CadIr,
    states: &StateIndex<'_>,
) -> BTreeMap<String, Result<Import, String>> {
    let mut found = BTreeMap::new();
    for (ordinal, id) in plan.order.members.iter().enumerate() {
        let Some(feature) = plan.features.get(id) else {
            continue;
        };
        let Some(operation) = feature.pointer("/definition/operation") else {
            continue;
        };
        let unbound = is_unbound_import(id, operation);
        if !unbound && !is_native_import(operation) {
            continue;
        }
        // A step that is off or rolled back brings no body into the model.
        if !matches!(super::suppressed(feature), Ok(None | Some(false)))
            || plan.order.rolled_back.contains(id)
        {
            continue;
        }
        // An imported solid whose bodies are already bound keeps its projection.
        if unbound && !outputs(states, id).is_empty() {
            continue;
        }
        let import = body(plan, ir, states, ordinal, id)
            .map_err(|why| format!("this imported body is not supported yet: {why}"));
        found.insert(id.clone(), import);
    }
    found
}

fn body(
    plan: &Plan,
    ir: &CadIr,
    states: &StateIndex<'_>,
    ordinal: usize,
    id: &str,
) -> Result<Import, String> {
    let (earlier, rest) = plan
        .order
        .members
        .split_at_checked(ordinal)
        .ok_or("its place in the history is not stated")?;
    let one_history = plan.order.scopes.len() == 1;
    // With no step before it that touches a body, the import starts from an empty part.
    let first = one_history
        && earlier
            .iter()
            .all(|id| plan.features.get(id).is_some_and(harmless));
    let captured = states.made_by(id);
    match captured.as_slice() {
        [] => {}
        [only] => {
            // The import may have made more bodies than the one a later step changed. Bringing
            // in only that one would lose the others.
            return if states.imported_outputs(id, first) == Some(BTreeSet::from([only.id.clone()]))
            {
                Ok(Import::Historical)
            } else {
                Err("the file does not state every body the import made, or it made both a body a later step changes and one that stays as it was".into())
            };
        }
        _ => return Err("the import made several bodies that later steps change".into()),
    }
    if !one_history {
        return Err("the design has several histories, and the file does not state which body the import made".into());
    }
    if !first {
        return Err("steps before the import may have made or changed bodies, and the file does not state which body the import made".into());
    }
    unchanged_final(plan, ir, states, id, rest.get(1..).unwrap_or_default())
}

/// The ids and other text `value` holds, or `None` when it nests too deep to search.
fn strings(value: &Value, depth: usize, out: &mut BTreeSet<String>) -> Option<()> {
    if depth > MAX_DEPTH {
        return None;
    }
    match value {
        Value::String(text) => {
            out.insert(text.clone());
        }
        Value::Array(rows) => {
            for row in rows {
                strings(row, depth + 1, out)?;
            }
        }
        // A map may be keyed by the ids it names.
        Value::Object(fields) => {
            for (key, field) in fields {
                out.insert(key.clone());
                strings(field, depth + 1, out)?;
            }
        }
        _ => {}
    }
    Some(())
}

/// The final bodies the design states `id` made.
fn outputs(states: &StateIndex<'_>, id: &str) -> BTreeSet<String> {
    states
        .named_outputs(id)
        .into_iter()
        .chain(states.final_outputs(id))
        .collect()
}

/// `body` and every topology record connected to it, so that a pick of one of its faces, edges
/// or vertices is found like a pick of the body.
fn entities(ir: &CadIr, body: &str) -> Option<BTreeSet<String>> {
    let wire = serde_json::to_value(&ir.geometry).ok()?;
    let records: BTreeMap<&str, &Value> = wire
        .as_object()?
        .values()
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|record| Some((text(record, "id")?, record)))
        .collect();
    let mut graph: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (id, record) in &records {
        let mut named = BTreeSet::new();
        strings(record, 0, &mut named)?;
        for target in &named {
            let Some((target, _)) = records.get_key_value(target.as_str()) else {
                continue;
            };
            if target != id {
                graph.entry(*id).or_default().insert(*target);
                graph.entry(*target).or_default().insert(*id);
            }
        }
    }
    let mut found = BTreeSet::from([body.to_owned()]);
    let mut queue = VecDeque::from([body.to_owned()]);
    while let Some(id) = queue.pop_front() {
        for target in graph.get(id.as_str()).into_iter().flatten() {
            if found.insert((*target).to_owned()) {
                queue.push_back((*target).to_owned());
            }
        }
    }
    Some(found)
}

/// The final body the import `id` made, when nothing in `later` can have changed it.
fn unchanged_final(
    plan: &Plan,
    ir: &CadIr,
    states: &StateIndex<'_>,
    id: &str,
    later: &[String],
) -> Result<Import, String> {
    let final_ids: BTreeSet<String> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str().to_owned())
        .collect();
    let own = outputs(states, id);
    if own.len() > 1 || !own.is_subset(&final_ids) {
        return Err("the file does not state which one final body the import made".into());
    }
    let mut attributed = BTreeSet::new();
    for next in later {
        let feature = plan
            .features
            .get(next)
            .ok_or("a later step is not stated")?;
        if harmless(feature) {
            continue;
        }
        let operation = feature
            .pointer("/definition/operation")
            .ok_or("a later step is not stated")?;
        let stored =
            kind(operation) == Some("stored") && super::ops::is_imported_solid(payload(operation));
        if !adds_only(operation) && !is_native_import(operation) && !stored {
            return Err("a later step may change the imported body, and the file does not keep the body as it was before that step".into());
        }
        let mut made = outputs(states, next);
        if stored {
            made.extend(
                payload(operation)
                    .get("bodies")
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
            return Err("the file does not state which bodies the later steps made".into());
        }
        attributed.extend(made);
    }
    // A body the source says no step made is not the import's.
    let unproduced: BTreeSet<&str> = ir
        .design
        .scopes
        .iter()
        .flat_map(|scope| &scope.unproduced)
        .map(|body| body.as_str())
        .collect();
    let mut remaining: Vec<String> = if own.is_empty() {
        final_ids.difference(&attributed).cloned().collect()
    } else {
        own.into_iter().collect()
    };
    remaining.retain(|body| !unproduced.contains(body.as_str()));
    let [body] = remaining.as_slice() else {
        return Err("the file does not state which one final body the import made".into());
    };
    if later.is_empty() {
        return Ok(Import::Final(body.clone()));
    }
    let mut protected = entities(ir, body).ok_or("the imported body can't be searched")?;
    protected.insert(id.to_owned());
    for next in later {
        if states
            .consumed_by(next)
            .iter()
            .any(|consumed| consumed.id == *body)
        {
            return Err("a later step uses up the imported body".into());
        }
        // A sketch a later step owns can carry the actual face or edge pick.
        let sketches: BTreeSet<&str> = rows(&plan.design, "sketches")
            .filter(|sketch| text(sketch, "owner") == Some(next.as_str()))
            .filter_map(|sketch| text(sketch, "id"))
            .collect();
        let owned =
            rows(&plan.design, "sketches")
                .filter(|sketch| text(sketch, "id").is_some_and(|id| sketches.contains(id)))
                .chain(rows(&plan.design, "sketch_entities").filter(|entity| {
                    text(entity, "sketch").is_some_and(|id| sketches.contains(id))
                }));
        let mut named = BTreeSet::new();
        for record in plan.features.get(next).into_iter().chain(owned) {
            strings(record, 0, &mut named).ok_or("a later step can't be searched")?;
        }
        if !named.is_disjoint(&protected) {
            return Err(
                "a later step picks the imported body, or a face, edge or vertex of it".into(),
            );
        }
    }
    Ok(Import::Final(body.clone()))
}
