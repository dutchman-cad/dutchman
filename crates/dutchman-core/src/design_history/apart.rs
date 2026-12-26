//! Joins that touch no body.
//!
//! Fusion keeps what such a join adds as bodies of their own. SolidCraft would put them into the
//! body the join names, so the step is written as a new body instead. That is another step as
//! soon as something else reads it as a join, so only the plain cases count: this module says
//! which, and [`super::states::StateIndex::joins_apart`] compares the stored states.

use std::collections::BTreeSet;

use serde_json::Value;

use super::json::{kind, payload, text};
use super::Plan;

/// Every text in the patterns and mirrors of the timeline: the ids of the steps they repeat are
/// among them. A copy of a join joins the bodies it lands on, and a copy of a new body doesn't.
pub(super) fn repeated<'p>(plan: &'p Plan<'_>) -> BTreeSet<&'p str> {
    let mut texts = BTreeSet::new();
    for feature in plan.features.values() {
        let operation = feature.pointer("/definition/operation");
        if let Some(operation) =
            operation.filter(|row| matches!(kind(row), Some("pattern" | "mirror")))
        {
            note(operation, &mut texts);
        }
    }
    texts
}

fn note<'v>(value: &'v Value, texts: &mut BTreeSet<&'v str>) {
    match value {
        Value::String(text) => {
            texts.insert(text);
        }
        Value::Array(rows) => rows.iter().for_each(|row| note(row, texts)),
        Value::Object(fields) => fields.values().for_each(|row| note(row, texts)),
        _ => {}
    }
}

/// How many separate solids the Fusion join `id` adds when it touches no body. `None` for every
/// other step, and for a join that is written as several steps or whose pieces aren't stated.
pub(super) fn pieces(plan: &Plan<'_>, id: &str) -> Option<usize> {
    let operation = plan.features.get(id)?.pointer("/definition/operation")?;
    let operands = payload(operation);
    let output = operands.get("output")?;
    if !id.starts_with("f3d:")
        || output.get("body").and_then(kind) != Some("solid")
        || output.pointer("/boolean/op").and_then(kind) != Some("join")
    {
        return None;
    }
    match kind(operation)? {
        "extrude" | "revolve" if one_open_end(operands.get("span")?) => {
            regions(operands.get("profile")?)
        }
        "sweep" => regions(operands.get("section")?).filter(|count| *count == 1),
        "loft" => Some(1),
        _ => None,
    }
}

/// The number of regions a profile picks, all of them in one sketch.
fn regions(profile: &Value) -> Option<usize> {
    let picks = profile.get("picks")?;
    let picks = payload(picks)
        .as_array()
        .filter(|_| kind(picks) == Some("named"))?;
    let mut sketches = BTreeSet::new();
    for pick in picks {
        let target = pick.get("target")?;
        if !matches!(kind(target), Some("sketch_region" | "sketch_loop_region")) {
            return None;
        }
        sketches.insert(text(payload(target), "sketch")?);
    }
    (sketches.len() == 1).then_some(picks.len())
}

/// Whether at most one side of the span ends at something in the model, and not at the next
/// face, which a new body doesn't have.
fn one_open_end(span: &Value) -> bool {
    let sides = ["start", "end", "limit"].map(|side| span.get(side).and_then(kind));
    let open = sides
        .into_iter()
        .flatten()
        .filter(|end| !matches!(*end, "at_origin" | "amount"))
        .count();
    open <= 1 && !sides.contains(&Some("through_next"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use serde_json::json;

    fn region(sketch: &str) -> Value {
        json!({"target": {"kind": "sketch_region", "value": {"sketch": sketch}}})
    }

    #[test]
    fn a_profile_counts_only_as_regions_of_one_sketch() {
        let profile = |picks: Value| json!({"picks": {"kind": "named", "value": picks}});
        assert_eq!(regions(&profile(json!([region("a")]))), Some(1));
        assert_eq!(
            regions(&profile(json!([region("a"), region("a")]))),
            Some(2)
        );
        assert_eq!(regions(&profile(json!([region("a"), region("b")]))), None);
        let unread = json!({"target": {"kind": "native", "value": {}}});
        assert_eq!(regions(&profile(json!([region("a"), unread]))), None);
        assert_eq!(regions(&json!({"picks": {"kind": "unread"}})), None);
    }

    #[test]
    fn one_side_may_end_at_something() {
        let side = |kind: &str| json!({"kind": kind});
        for (start, end, plain) in [
            ("at_origin", "amount", true),
            ("amount", "amount", true),
            ("at_origin", "to_geometry", true),
            ("amount", "to_plane", true),
            ("to_geometry", "to_geometry", false),
            ("at_origin", "through_next", false),
        ] {
            let span = json!({"kind": "between", "start": side(start), "end": side(end)});
            assert_eq!(one_open_end(&span), plain, "{span}");
        }
    }

    #[test]
    fn a_step_that_a_pattern_repeats_is_found() {
        let step = |id: &str, operation: Value| json!({"id": id, "name": id, "definition": {"operation": operation}});
        let design = json!({"scopes": [{"definition": "part", "roots": ["root"]}],
            "containers": [{"kind": "ordered", "value": {
                "id": "root", "kind": "timeline", "members": []}}],
            "features": [
            step("f3d:a", json!({"kind": "extrude", "value": {}})),
            step("f3d:b", json!({"kind": "pattern", "value": {"seeds": {"kind": "features",
                "features": {"picks": {"kind": "named", "value": [
                    {"target": {"kind": "feature_result", "value": "f3d:a"}}]}}}}})),
        ]});
        let mut plan = Plan::new(&design).unwrap();
        plan.features = super::super::json::rows(&design, "features")
            .map(|row| (text(row, "id").unwrap().to_owned(), row))
            .collect();
        let found = repeated(&plan);
        assert!(found.contains("f3d:a"));
        assert!(!found.contains("f3d:b"));
    }
}
