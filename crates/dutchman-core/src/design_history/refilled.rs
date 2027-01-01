//! Joins whose only target is a body that an earlier cut left empty.
//!
//! Fusion keeps such a body, without any shape, and a later join can still pick it. The join has
//! nothing to join to: what it adds is the whole body from then on. This module says which steps
//! can be read that way, and [`super::states::StateIndex::refills`] asks the stored states.

use serde_json::Value;

use super::json::{kind, payload, text};
use super::Plan;

/// The one body that the Fusion extrude `id` picks as the target of its join, when the step adds
/// one region of one sketch by a length. `None` for every other step, and for one that a pattern
/// or a mirror repeats: a copy of a join can land on a body, and a copy of a new body doesn't
/// join it.
pub(super) fn target<'p>(plan: &'p Plan<'_>, id: &str) -> Option<&'p str> {
    let operation = plan.features.get(id)?.pointer("/definition/operation")?;
    if !id.starts_with("f3d:") || kind(operation) != Some("extrude") {
        return None;
    }
    let operands = payload(operation);
    let side = |name: &str| {
        operands
            .pointer(&format!("/span/{name}"))
            .and_then(kind)
            .unwrap_or_default()
    };
    if operands.get("span").and_then(kind) != Some("between")
        || (side("start"), side("end")) != ("at_origin", "amount")
        || sole_pick(operands.get("profile")?)?
            .get("target")
            .and_then(kind)
            != Some("sketch_region")
        || operands.pointer("/output/body").and_then(kind) != Some("solid")
    {
        return None;
    }
    let boolean = operands.pointer("/output/boolean")?;
    let targets = boolean.get("targets")?;
    if kind(boolean) != Some("apply")
        || boolean.get("op").and_then(kind) != Some("join")
        || targets.get("at").and_then(kind) != Some("input")
    {
        return None;
    }
    let [body] = sole_pick(targets)?.get("resolved")?.as_array()?.as_slice() else {
        return None;
    };
    let body = text(body, "value").filter(|_| kind(body) == Some("body"))?;
    (!repeated(plan, id)).then_some(body)
}

/// The pick of a selection that names exactly one.
fn sole_pick(selection: &Value) -> Option<&Value> {
    let picks = selection
        .get("picks")
        .filter(|picks| kind(picks) == Some("named"))?;
    match payload(picks).as_array()?.as_slice() {
        [pick] => Some(pick),
        _ => None,
    }
}

/// Whether a pattern or a mirror names the step.
fn repeated(plan: &Plan<'_>, id: &str) -> bool {
    plan.features
        .values()
        .filter_map(|feature| feature.pointer("/definition/operation"))
        .filter(|operation| matches!(kind(operation), Some("pattern" | "mirror")))
        .any(|operation| names(operation, id))
}

fn names(value: &Value, id: &str) -> bool {
    match value {
        Value::String(text) => text == id,
        Value::Array(rows) => rows.iter().any(|row| names(row, id)),
        Value::Object(fields) => fields.values().any(|row| names(row, id)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_selection_with_one_named_pick_has_a_sole_pick() {
        let named = |picks: Value| json!({"picks": {"kind": "named", "value": picks}});
        assert_eq!(sole_pick(&named(json!(["a"]))), Some(&json!("a")));
        assert_eq!(sole_pick(&named(json!(["a", "b"]))), None);
        assert_eq!(sole_pick(&json!({"picks": {"kind": "unread"}})), None);
    }

    #[test]
    fn a_step_is_named_only_by_its_whole_id() {
        let pattern = json!({"seeds": [{"kind": "feature", "value": "f3d:step#12"}]});
        assert!(names(&pattern, "f3d:step#12"));
        assert!(!names(&pattern, "f3d:step#1"));
    }
}
