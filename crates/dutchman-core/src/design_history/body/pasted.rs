//! Fusion's pastes of bodies. A copy is rebuilt from its source only where the stored states
//! prove that source (`StateIndex::shows_paste`). A body pasted into
//! another component has no source in the part it lands in, so there it is a stored body. A cut
//! body also has to leave the component it came from.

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
const CUT_WITHIN: &str =
    "cutting and pasting a body within its component is not supported yet; use Move in the source design";

/// Whether the operation is Fusion's Copy/Paste Bodies.
pub(in super::super) fn is_copy(feature: &str, operation: &Value) -> bool {
    feature.starts_with("f3d:") && kind(operation) == Some("extract")
}

/// Whether the operation takes its source bodies away. A reader that doesn't say so may still
/// have a source that goes, so `false` proves nothing.
pub(in crate::design_history) fn is_cut(operation: &Value) -> bool {
    let options = operation.pointer("/value/native_options");
    let option = |key: &str| options.and_then(|options| options.get(key));
    option(MOVED).is_some()
        || option(REMOVED).is_some_and(|option| {
            option.pointer("/value/value").and_then(Value::as_bool) != Some(false)
        })
}

/// Whether the operation pastes bodies, copied or cut.
pub(in super::super) fn pastes_bodies(feature: &str, operation: &Value) -> bool {
    is_copy(feature, operation) || is_cut(operation)
}

/// The bodies a paste takes as its sources, each resolved to one.
pub(in crate::design_history) fn sources(operation: &Value) -> Result<Vec<String>, String> {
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
/// bodies land in, [`stored_elsewhere`] turns it into stored bodies.
pub(in super::super) fn cut_refusal(operation: &Value, feature: &str, plan: &Plan) -> String {
    match plan.pastes.get(feature) {
        Some(Ok(shown)) if !shown.elsewhere => CUT_WITHIN.to_owned(),
        Some(Ok(shown)) => {
            let made: BTreeSet<&str> = shown.made.iter().map(String::as_str).collect();
            let stated: BTreeSet<&str> = stated_bodies(operation).collect();
            if made == stated {
                CUT_ELSEWHERE.to_owned()
            } else {
                "the stored states show other new bodies than this paste states".to_owned()
            }
        }
        Some(Err(reason)) => reason.clone(),
        None => "the states around this paste are not stored".to_owned(),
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

/// The bodies the paste `feature` made in another component than their sources', where its `row`
/// in the history of the whole design says that the stored states prove it. The slice of that
/// component keeps them as stored bodies: it holds neither the sources nor the owners.
pub(crate) fn stored_elsewhere(
    feature: &str,
    operation: &Value,
    row: &Value,
) -> Option<Vec<String>> {
    let projected = row.pointer("/definition/value")?;
    let bodies: Vec<String> = if is_cut(operation) {
        (text(payload(projected), "projection_reason") == Some(CUT_ELSEWHERE))
            .then(|| stated_bodies(operation).map(str::to_owned).collect())?
    } else if is_copy(feature, operation) && kind(projected) == Some("base_feature") {
        projected
            .pointer("/value/bodies/value/bodies")?
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    } else {
        return None;
    };
    (!bodies.is_empty()).then_some(bodies)
}

/// The bodies a paste takes out of the design: `None` when it takes none as far as it says, and
/// an empty list when it doesn't say which.
pub(crate) fn taken(operation: &Value) -> Option<Vec<String>> {
    is_cut(operation).then(|| sources(operation).unwrap_or_default())
}
