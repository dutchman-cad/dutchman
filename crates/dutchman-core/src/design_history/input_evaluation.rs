//! Select input as the latest stored evaluation at or before the feature's input
//! boundary, matching the StateIndex rule on the design-history branch. Composition
//! uses the same bounded resolver as blend and dress-up input reads on main.
use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

/// An anonymous evaluation position and whether its resolved state holds the face.
#[derive(Clone, Debug, Serialize)]
pub struct EvaluationEvidence {
    /// `before`, `own` (the feature's result), or `after`.
    pub relation: &'static str,
    pub contains_face: Option<bool>,
    pub used_for_input: bool,
}

/// Shared writer/probe evidence. Unknown or ambiguous states never prove membership.
#[derive(Clone, Debug, Default, Serialize)]
pub struct FaceEvidence {
    pub input_contains_face: Option<bool>,
    pub has_input_evaluation: bool,
    pub first_appears_after_hole: bool,
    pub evaluations: Vec<EvaluationEvidence>,
}

/// Resolve one saved face against the latest evaluation before a feature. The
/// feature arena supplies explicit ordinals only when no design timeline is stored.
/// Never select an older matching face instead of the latest input state.
pub fn face(design: &Value, features: &[Value], feature: &str, face: &str) -> FaceEvidence {
    evidence(design, features, feature, face).unwrap_or_default()
}

fn evidence(design: &Value, features: &[Value], feature: &str, face: &str) -> Option<FaceEvidence> {
    const LIMIT: usize = 10_000;
    let rows = design.get("evaluations")?.as_array()?;
    if rows.len() > LIMIT || features.len() > 100_000 {
        return None;
    }
    let mut positions = BTreeMap::new();
    if let Ok(order) = super::timeline::order(design) {
        for (rank, id) in order.members.iter().enumerate() {
            if positions
                .insert(id.clone(), u64::try_from(rank).ok()?)
                .is_some()
            {
                return None;
            }
        }
    } else {
        // Only a single active scope may borrow legacy global ordinals.
        if design.get("scopes")?.as_array()?.len() != 1 {
            return None;
        }
        for f in features {
            let id = f.get("id")?.as_str()?;
            let ordinal = f.get("ordinal")?.as_u64()?;
            if positions.insert(id.to_owned(), ordinal).is_some() {
                return None;
            }
        }
    }
    let own = *positions.get(feature)?;
    let input = own;
    let scopes = design.get("scopes")?.as_array()?;
    let [scope] = scopes.as_slice() else {
        return None;
    };
    let scope_id = scope.get("definition")?.as_str()?;
    let configuration = scope.get("active_configuration").and_then(Value::as_str);
    let mut selected = Vec::new();
    let mut unknown_position = false;
    for row in rows {
        if row.get("scope").and_then(Value::as_str) != Some(scope_id)
            || row.get("configuration").and_then(Value::as_str) != configuration
        {
            continue;
        }
        let of = row.get("of")?;
        if of.get("kind").and_then(Value::as_str) != Some("state") {
            continue;
        }
        let position = of.get("value")?;
        let side = position.get("kind").and_then(Value::as_str);
        let reference = position.get("value")?;
        let rank = if reference.get("kind").and_then(Value::as_str) == Some("feature") {
            let Some(rank) = reference
                .get("value")
                .and_then(Value::as_str)
                .and_then(|id| positions.get(id))
            else {
                unknown_position = true;
                continue;
            };
            let rank = *rank;
            match side {
                Some("before") => rank,
                Some("after") => rank.checked_add(1)?,
                _ => continue,
            }
        } else if side == Some("start")
            && scope
                .get("roots")
                .and_then(Value::as_array)
                .is_some_and(|roots| roots.len() == 1 && roots.first() == Some(reference))
        {
            0
        } else {
            // A nested container boundary without a known rank cannot establish
            // either input membership or the first appearance of a support.
            unknown_position = true;
            continue;
        };
        let own_result = side == Some("after")
            && reference.get("value").and_then(Value::as_str) == Some(feature);
        selected.push((row, rank, own_result));
    }
    let latest = selected
        .iter()
        .filter(|(_, rank, _)| *rank <= input)
        .map(|(_, rank, _)| *rank)
        .max();
    let unique = latest.is_some_and(|latest| {
        selected
            .iter()
            .filter(|(_, rank, _)| *rank == latest)
            .count()
            == 1
    });
    let requests: Vec<_> = selected
        .iter()
        .map(|(row, _, _)| Some((row.get("id")?.as_str()?, scope_id, configuration)))
        .collect::<Option<_>>()?;
    let membership =
        crate::input_edges::stored_state::resolve_evaluation_faces(rows, &requests, face);
    let mut result = FaceEvidence {
        has_input_evaluation: latest.is_some(),
        ..FaceEvidence::default()
    };
    let mut before_known_absent = true;
    let mut later_present = false;
    for ((_, rank, own_result), contains) in selected.iter().zip(membership) {
        let before = *rank <= input;
        let used = unique && Some(*rank) == latest;
        if used {
            result.input_contains_face = contains;
        }
        if before && contains != Some(false) {
            before_known_absent = false;
        }
        if !before && contains == Some(true) {
            later_present = true;
        }
        result.evaluations.push(EvaluationEvidence {
            relation: if before {
                "before"
            } else if *own_result {
                "own"
            } else {
                "after"
            },
            contains_face: contains,
            used_for_input: used,
        });
    }
    if unknown_position {
        result.input_contains_face = None;
    }
    result.first_appears_after_hole = !unknown_position && before_known_absent && later_present;
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn evaluation(id: &str, at: &str, faces: Value) -> Value {
        json!({"id":id, "scope":"part", "status":"current",
            "of":{"kind":"state", "value":{"kind":"after", "value":{"kind":"feature", "value":at}}},
            "content":{"base":{"kind":"empty"}, "delta":{"records":{"faces":faces},
                "removed":[], "names":[], "owners":{}, "members":{}, "instance_bodies":[], "poses":[]}}})
    }
    fn features() -> Vec<Value> {
        vec![
            json!({"id":"base", "ordinal":0}),
            json!({"id":"middle", "ordinal":1}),
            json!({"id":"hole", "ordinal":2}),
            json!({"id":"later", "ordinal":3}),
        ]
    }
    fn design(evaluations: Vec<Value>) -> Value {
        json!({"scopes":[{"definition":"part"}], "evaluations":evaluations})
    }
    #[test]
    fn the_input_is_the_latest_evaluation_before_the_feature_not_an_exact_tag() {
        let result = face(
            &design(vec![evaluation("old", "base", json!([{"id":"wall"}]))]),
            &features(),
            "hole",
            "wall",
        );
        assert_eq!(result.input_contains_face, Some(true));
        assert!(result
            .evaluations
            .first()
            .is_some_and(|e| e.used_for_input && e.relation == "before"));
    }
    #[test]
    fn own_and_later_results_never_become_input() {
        for at in ["hole", "later"] {
            let result = face(
                &design(vec![evaluation("future", at, json!([{"id":"wall"}]))]),
                &features(),
                "hole",
                "wall",
            );
            assert_eq!(result.input_contains_face, None);
            assert!(result.first_appears_after_hole);
        }
    }
    #[test]
    fn latest_input_removal_overrides_older_membership() {
        let old = evaluation("old", "base", json!([{"id":"wall"}]));
        let mut recent = evaluation("recent", "middle", json!([]));
        recent["content"]["base"] = json!({"kind":"evaluation", "value":"old"});
        recent["content"]["delta"]["removed"] = json!([{"kind":"face", "value":"wall"}]);
        let result = face(&design(vec![old, recent]), &features(), "hole", "wall");
        assert_eq!(result.input_contains_face, Some(false));
        assert!(!result.first_appears_after_hole);
    }
    #[test]
    fn stale_ambiguous_and_other_scope_states_do_not_prove_input() {
        let mut stale = evaluation("stale", "base", json!([{"id":"wall"}]));
        stale["status"] = json!("stale");
        assert_eq!(
            face(&design(vec![stale]), &features(), "hole", "wall").input_contains_face,
            None
        );
        let first = evaluation("first", "base", json!([{"id":"wall"}]));
        let mut second = evaluation("second", "middle", json!([{"id":"wall"}]));
        second["of"]["value"] =
            json!({"kind":"before", "value":{"kind":"feature", "value":"middle"}});
        assert_eq!(
            face(&design(vec![first, second]), &features(), "hole", "wall").input_contains_face,
            None
        );
        let mut other = evaluation("other", "base", json!([{"id":"wall"}]));
        other["scope"] = json!("elsewhere");
        assert_eq!(
            face(&design(vec![other]), &features(), "hole", "wall").input_contains_face,
            None
        );
    }
}
