//! Fusion's pastes of bodies. A copy is rebuilt from its source only where the stored states
//! prove that source (`StateIndex::paste`). A body pasted into another component has no source
//! in the part it lands in, so there it is a stored body. A cut body also has to leave the
//! component it came from.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::super::json::{kind, payload, text};
use super::super::Plan;

/// The option cadmpeg states where a paste takes its source bodies out of the design.
const REMOVED: &str = "f3d:source_removed";
/// The bodies such a paste moved, where its results are not in the final geometry.
const MOVED: &str = "f3d:moved_body_suffixes";

const CUT_ELSEWHERE: &str =
    "a body cut and pasted into another component is not supported yet outside that component";
/// Why a step that moves a body within one component is refused.
pub(crate) const CUT_WITHIN: &str =
    "it takes a body out of its component and puts one in, which is not supported yet; use Move in the source design";

/// Whether the operation is Fusion's Copy/Paste Bodies.
pub(in super::super) fn is_copy(feature: &str, operation: &Value) -> bool {
    feature.starts_with("f3d:") && kind(operation) == Some("extract")
}

/// Whether the operation takes its source bodies away. A reader that doesn't say so may still
/// have a source that goes, so `false` proves nothing: the stored states can show it.
pub(crate) fn is_cut(operation: &Value) -> bool {
    let options = operation.pointer("/value/native_options");
    let option = |key: &str| options.and_then(|options| options.get(key));
    option(MOVED).is_some()
        || option(REMOVED).is_some_and(|option| {
            option.pointer("/value/value").and_then(Value::as_bool) != Some(false)
        })
}

/// The bodies a paste takes as its sources, each resolved to one.
pub(crate) fn sources(operation: &Value) -> Result<Vec<String>, String> {
    const UNRESOLVED: &str = "its source body is not resolved, which is not supported yet";
    let value = payload(operation);
    let picks = value
        .get("source")
        .or_else(|| value.pointer("/origin/source"))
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
    if is_cut(operation) {
        return Err(CUT_WITHIN.into());
    }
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

/// Why a cut and paste of bodies stops the history of the design as a whole. In the part the
/// bodies land in, [`kept_copy`] turns it into stored bodies.
pub(in super::super) fn cut_refusal(operation: &Value, feature: &str, plan: &Plan) -> String {
    let Some(paste) = plan.pastes.get(feature) else {
        return "the states around this paste are not stored".to_owned();
    };
    match &paste.shown {
        Ok(shown) if !shown.elsewhere => CUT_WITHIN.to_owned(),
        Ok(shown) => {
            let made: BTreeSet<&str> = shown.made.iter().map(String::as_str).collect();
            let stated: BTreeSet<&str> = stated_bodies(operation).collect();
            if made == stated {
                CUT_ELSEWHERE.to_owned()
            } else {
                "the stored states show other new bodies than this paste states".to_owned()
            }
        }
        Err(reason) => reason.clone(),
    }
}

fn stated_bodies(operation: &Value) -> impl Iterator<Item = &str> {
    payload(operation)
        .get("bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

/// What a part keeps of a pasted body's step, as the history of the whole design proves it.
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

/// Reads what `row`, the step `feature` in the history of the whole design, says of a paste
/// of bodies. `None` for any other step.
pub(crate) fn kept_copy(feature: &str, operation: &Value, row: &Value) -> Option<KeptCopy> {
    if is_cut(operation) {
        let projected = row
            .pointer("/definition/value")
            .map_or(&Value::Null, payload);
        let proven = text(projected, "projection_reason") == Some(CUT_ELSEWHERE);
        return Some(if proven {
            KeptCopy::Stored(stated_bodies(operation).map(str::to_owned).collect())
        } else {
            KeptCopy::Unproven
        });
    }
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
