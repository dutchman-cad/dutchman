//! Fusion's pastes of bodies. A copy is rebuilt from its source only where the stored states
//! prove that source (`StateIndex::paste`). A body pasted into another component has no source
//! in the part it lands in, so there it is a stored body.

use serde_json::{json, Value};

use super::super::json::{kind, payload};
use super::super::Plan;

/// Whether the operation is Fusion's Copy/Paste Bodies.
pub(in super::super) fn is_copy(feature: &str, operation: &Value) -> bool {
    feature.starts_with("f3d:") && kind(operation) == Some("extract")
}

/// The bodies a paste takes as its sources, each resolved to one.
pub(in crate::design_history) fn sources(operation: &Value) -> Result<Vec<String>, String> {
    const UNRESOLVED: &str = "its source body is not resolved, which is not supported yet";
    let value = payload(operation);
    let picks = value
        .get("source")
        .filter(|source| source.pointer("/at/kind").and_then(Value::as_str) == Some("input"))
        .and_then(|source| source.get("picks"))
        .filter(|picks| kind(picks) == Some("named"))
        .and_then(|picks| payload(picks).as_array())
        .ok_or(UNRESOLVED)?;
    super::check_count(picks)?;
    picks
        .iter()
        .map(|pick| {
            super::super::ops::refuse_stated(pick, &["target", "resolved", "native"], &[])?;
            match pick
                .get("resolved")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
            {
                Some([body]) if kind(body) == Some("body") => payload(body)
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| UNRESOLVED.to_owned()),
                _ => Err(UNRESOLVED.to_owned()),
            }
        })
        .collect()
}

/// The row of a Copy/Paste Bodies: a copy in place of its source, or, in another component, the
/// bodies as they are stored.
pub(super) fn copy(value: &Value, feature: &str, plan: &Plan) -> Result<Value, String> {
    super::super::ops::refuse_stated(
        value,
        &["source", "native_options", "source_settings"],
        &[("reversed", "a reversal of its copy")],
    )?;
    let operation = plan
        .features
        .get(feature)
        .and_then(|row| row.pointer("/definition/operation"))
        .ok_or("its operation is missing")?;
    let shown = plan
        .pastes
        .get(feature)
        .ok_or("the states around this copy are not stored")?
        .shown
        .as_ref()
        .map_err(Clone::clone)?;
    if shown.elsewhere {
        return Ok(
            json!({"kind":"base_feature","value":{"bodies":{"kind":"resolved",
            "value":{"bodies":shown.made,"native":"design stored bodies"}}}}),
        );
    }
    let state = plan
        .input_topologies
        .iter()
        .find(|state| super::super::implicit_input_of(state, feature))
        .and_then(|state| state.get("id"))
        .ok_or("its input topology is missing")?;
    Ok(json!({"kind":"move_body","value":{
        "bodies":{"kind":"historical","value":{"state":state,"bodies":sources(operation)?}},
        "copies":1,"translation":super::super::json::xyz([0.0; 3])}}))
}

/// What a part keeps of a copied body's step, as the history of the whole design proves it.
pub(crate) enum KeptCopy {
    /// The bodies the step made in another component than their sources'. The part keeps them as
    /// stored bodies: it holds neither the sources nor the owners.
    Stored(Vec<String>),
    /// The step as it is: it makes these bodies beside their sources.
    Copied(Vec<String>),
    /// The states of the whole design do not prove the step. Those of the part, which state no
    /// owners, must not decide otherwise.
    Unproven,
}

/// Reads what `row`, the step `feature` in the history of the whole design, says of a copy.
/// `None` for any other step.
pub(crate) fn kept_copy(feature: &str, operation: &Value, row: &Value) -> Option<KeptCopy> {
    if !is_copy(feature, operation) {
        return None;
    }
    let listed = |rows: Option<&Value>| -> Vec<String> {
        rows.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let projected = row.pointer("/definition/value").unwrap_or(&Value::Null);
    Some(match kind(projected) {
        Some("base_feature") => {
            KeptCopy::Stored(listed(projected.pointer("/value/bodies/value/bodies")))
        }
        Some("move_body") => KeptCopy::Copied(listed(row.get("outputs"))),
        _ => KeptCopy::Unproven,
    })
}
