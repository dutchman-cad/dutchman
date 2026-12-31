//! The bodies a Boolean names as its targets, for the operations whose row can carry a list.
//!
//! The picks resolve through the same input-body reader as extrusions, combines and holes. A
//! list that names every input body is the unscoped Boolean; a smaller one stays a list, tied to
//! the feature's own input state. A pick that does not resolve is an `Err`, never a wider scope.
use super::json::{kind, text};
use super::Plan;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// A Boolean and, when it changes only some of its input bodies, those bodies.
pub(super) type Scope = (&'static str, Option<Value>);

/// The Boolean of an output that names its target bodies, or `None` when it names none and the
/// caller's own reading applies.
pub(super) fn named(output: &Value, feature: &str, plan: &Plan) -> Result<Option<Scope>, String> {
    let Some(boolean) = output
        .get("boolean")
        .filter(|boolean| kind(boolean) == Some("apply"))
    else {
        return Ok(None);
    };
    let Some(targets) = boolean
        .get("targets")
        .filter(|targets| targets.pointer("/picks/kind").and_then(Value::as_str) == Some("named"))
    else {
        return Ok(None);
    };
    let op = super::ops::required_op(&unscoped(output))?;
    let Err(reason) = super::ops::all_input_bodies(targets, feature, plan) else {
        return Ok(Some((op, None)));
    };
    let mut selection = targets.clone();
    if let Some(fields) = selection.as_object_mut() {
        if fields.get("kind").and_then(Value::as_str) == Some("selected") {
            fields.remove("kind");
        }
    }
    // Every selected body is a member of the one input state from here on.
    let bodies = super::body::input_bodies(&selection, feature, plan)?;
    let state = plan
        .input_topologies
        .iter()
        .find(|state| super::implicit_input_of(state, feature))
        .ok_or("its input topology is missing")?;
    let held = state
        .get("bodies")
        .and_then(Value::as_array)
        .ok_or("its input bodies are missing")?;
    let distinct: BTreeSet<&str> = held.iter().filter_map(Value::as_str).collect();
    // A state that repeats or does not state an identity cannot tell its bodies apart.
    if distinct.len() != held.len() || bodies.len() >= held.len() {
        return Err(reason);
    }
    let id = text(state, "id").ok_or("its input topology has no id")?;
    Ok(Some((
        op,
        Some(json!({"kind":"historical","value":{"state":id,"bodies":bodies}})),
    )))
}

/// The output with the Boolean's target list left out.
pub(super) fn unscoped(output: &Value) -> Value {
    let mut output = output.clone();
    if let Some(boolean) = output.get_mut("boolean").and_then(Value::as_object_mut) {
        boolean.remove("targets");
    }
    output
}

/// The operation with its Boolean's target list left out.
pub(super) fn unscoped_operation(operation: &Value) -> Value {
    let mut operation = operation.clone();
    if let Some(output) = operation.get_mut("output") {
        *output = unscoped(output);
    }
    operation
}

/// Adds the target list, if any, to the fields of a history row.
pub(super) fn insert(row: &mut Value, targets: Option<Value>) {
    if let (Some(targets), Some(fields)) = (targets, row.as_object_mut()) {
        fields.insert("targets".into(), targets);
    }
}

#[cfg(test)]
mod tests;
