//! The target bodies of a cut, join or intersection that belong to another component.
//!
//! Fusion lets one step name bodies of several components. A part's history builds only its own
//! bodies, so a target of another component can go only where the stored states of the whole
//! design show that the step left that body as it was. Where it changed the body too, or nothing
//! shows that it did not, the target stays and the step is refused later, by name.

use std::collections::BTreeSet;

use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::stored_states::Index;

/// Whether the targets of `source` are read here. Only Fusion's have been compared with files.
pub(super) fn reads(source: &CadIr) -> bool {
    source
        .source
        .as_ref()
        .is_some_and(|source| source.format() == "f3d")
}

/// Whether the stored states show that `step`, which changes a body of the component `own`, left
/// `body` as it was, and `body` belongs to other components alone.
fn untouched(source: &CadIr, index: &Index, own: &str, step: &str, body: &str) -> bool {
    // Only with both states around it complete is what the step changed the whole of it.
    let Some(changed) = index
        .feature_bodies
        .get(step)
        .filter(|_| index.settled.contains(step))
    else {
        return false;
    };
    let owners = |body: &str| -> BTreeSet<&str> {
        source
            .model
            .product_definitions
            .iter()
            .filter(|part| part.bodies.iter().any(|held| held.as_str() == body))
            .map(|part| part.id.as_str())
            .collect()
    };
    let ends = index.holders(body);
    // A body that leads to no finished one keeps its earlier id, and could be any body.
    changed.iter().all(|body| !owners(body).is_empty())
        && changed.iter().any(|body| owners(body).contains(own))
        && !ends.is_empty()
        && ends.iter().all(|body| {
            let owners = owners(body);
            !changed.contains(body) && !owners.is_empty() && !owners.contains(own)
        })
}

/// Takes the targets of other components that `feature` left as they were out of it, as a step
/// of the component `own`. Whether there were any.
pub(super) fn settle(
    feature: &mut Feature,
    source: &CadIr,
    index: &Index,
    own: &str,
) -> Result<bool, String> {
    let step = feature.id.as_str().to_owned();
    if !index.settled.contains(&step) {
        return Ok(false);
    }
    let mut row = serde_json::to_value(&feature.definition).map_err(|err| err.to_string())?;
    if !keep_own(&mut row, &|body| untouched(source, index, own, &step, body)) {
        return Ok(false);
    }
    feature.definition = serde_json::from_value(row).map_err(|err| err.to_string())?;
    Ok(true)
}

/// Takes the picks that name one body `untouched` accepts out of the targets of `definition`.
/// Nothing is taken when no target would be left. Whether anything was.
fn keep_own(definition: &mut Value, untouched: &dyn Fn(&str) -> bool) -> bool {
    let Some(targets) = definition
        .pointer_mut("/operation/value/output/boolean")
        .filter(|boolean| boolean.get("kind").and_then(Value::as_str) == Some("apply"))
        .and_then(|boolean| boolean.get_mut("targets"))
        .filter(|targets| targets.get("kind").and_then(Value::as_str) == Some("selected"))
        .and_then(|targets| targets.get_mut("picks"))
        .filter(|picks| picks.get("kind").and_then(Value::as_str) == Some("named"))
        .and_then(|picks| picks.get_mut("value"))
        .and_then(Value::as_array_mut)
    else {
        return false;
    };
    let foreign = |pick: &Value| {
        let Some([body]) = pick
            .get("resolved")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        else {
            return false;
        };
        body.get("kind").and_then(Value::as_str) == Some("body")
            && body
                .get("value")
                .and_then(Value::as_str)
                .is_some_and(untouched)
    };
    let own: Vec<Value> = targets
        .iter()
        .filter(|pick| !foreign(pick))
        .cloned()
        .collect();
    if own.is_empty() || own.len() == targets.len() {
        return false;
    }
    *targets = own;
    true
}

/// Where a part keeps the steps that [`settle`] took a target out of.
pub(crate) const NOTE: &str = "dutchman.untouched-targets";

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use serde_json::json;

    fn cut(targets: &[Value]) -> Value {
        json!({"operation": {"kind": "extrude", "value": {"output": {"boolean": {
            "kind": "apply", "op": {"kind": "cut"}, "targets": {"kind": "selected",
                "at": {"kind": "input"}, "picks": {"kind": "named", "value": targets}}}}}}})
    }

    fn pick(bodies: &[&str]) -> Value {
        let resolved: Vec<Value> = bodies
            .iter()
            .map(|id| json!({"kind": "body", "value": id}))
            .collect();
        json!({"target": {"kind": "native", "value": {}}, "resolved": resolved})
    }

    #[test]
    fn only_a_target_that_is_shown_untouched_is_left_out() {
        let untouched = |body: &str| body.starts_with("other");
        let mut step = cut(&[pick(&["own"]), pick(&["other"])]);
        assert!(keep_own(&mut step, &untouched));
        assert_eq!(step, cut(&[pick(&["own"])]));
        for kept in [
            // Changed too, or not known: the step has to be refused by name.
            cut(&[pick(&["own"]), pick(&["changed"])]),
            cut(&[pick(&["own"]), pick(&[])]),
            // One pick of two bodies.
            cut(&[pick(&["own"]), pick(&["other", "changed"])]),
            // Without a target the step would combine with every body.
            cut(&[pick(&["other"])]),
        ] {
            let mut step = kept.clone();
            assert!(!keep_own(&mut step, &untouched));
            assert_eq!(step, kept);
        }
    }
}
