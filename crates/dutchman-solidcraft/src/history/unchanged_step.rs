//! A refused step that the source proves to change nothing: the states stored right before and
//! right after it hold the same bodies.

use serde_json::Value;

use super::{operation, operation_kind, Context};

/// Whether `feature` is an extrude or a revolve that changes no body of the source, and no later
/// step names it. Such a step can be left out without a loss. Only one that joins, cuts or
/// intersects can change nothing: one that makes a body contradicts states that don't show it.
pub(super) fn proven(feature: &Value, ctx: &Context) -> bool {
    let Some(id) = feature.get("id").and_then(Value::as_str) else {
        return false;
    };
    matches!(operation_kind(feature), Some("extrude" | "revolve"))
        && matches!(
            operation(feature).get("op").and_then(Value::as_str),
            Some("join" | "cut" | "intersect")
        )
        && !ctx
            .arena("features")
            .iter()
            .any(|other| names(operation(other), id))
        && ctx
            .states()
            .is_some_and(|states| states.changes_nothing(id))
}

/// Whether `value` names the step `id`, as the maker of a face or an edge or as the seed of a
/// pattern. A place in the timeline right before or after the step says nothing of the step.
fn names(value: &Value, id: &str) -> bool {
    match value {
        Value::String(text) => text == id,
        Value::Array(rows) => rows.iter().any(|row| names(row, id)),
        Value::Object(fields) => {
            let place = matches!(
                fields.get("kind").and_then(Value::as_str),
                Some("after" | "before")
            );
            !place && fields.values().any(|field| names(field, id))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::names;

    #[test]
    fn a_step_is_named_by_a_pick_or_a_pattern_and_not_by_a_place_in_the_timeline() {
        let id = "test:design:feature#2";
        let feature = json!({"kind": "feature", "value": id});
        for (value, named) in [
            (
                json!({"kind": "generated", "value": {"kind": "face", "feature": id}}),
                true,
            ),
            (
                json!({"seeds": {"kind": "features", "features": [id]}}),
                true,
            ),
            (json!({"at": {"kind": "after", "value": feature}}), false),
            (
                json!({"kind": "generated", "value": {"feature": "test:design:feature#21"}}),
                false,
            ),
        ] {
            assert_eq!(names(&value, id), named, "{value}");
        }
    }
}
