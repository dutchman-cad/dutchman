//! An unchanged final body can witness an earlier new-body profile only when every
//! later operation is proven not to modify that identity. Unknown effects refuse it.
use serde_json::Value;
use std::collections::BTreeMap;

const LIMIT: usize = 10_000;

pub(super) fn unchanged_result_bodies(
    model: &Value,
    design: &Value,
    feature: &Value,
    geometry: &Value,
) -> Option<Vec<String>> {
    use std::collections::BTreeSet;
    let features = model.get("features")?.as_array()?;
    if features.len() > LIMIT {
        return None;
    }
    let ordinal = feature.get("ordinal")?.as_u64()?;
    let feature_id = feature.get("id")?.as_str()?;
    if features
        .iter()
        .filter(|row| row.get("id").and_then(Value::as_str) == Some(feature_id))
        .count()
        != 1
    {
        return None;
    }
    let outputs = feature.get("outputs")?.as_array()?;
    if outputs.is_empty() || outputs.len() > LIMIT {
        return None;
    }
    let ids: BTreeSet<_> = outputs.iter().map(Value::as_str).collect::<Option<_>>()?;
    if ids.len() != outputs.len() {
        return None;
    }
    let bodies = geometry.get("bodies")?.as_array()?;
    if bodies.len() > LIMIT {
        return None;
    }
    let present: BTreeSet<_> = bodies
        .iter()
        .map(|body| body.get("id")?.as_str())
        .collect::<Option<_>>()?;
    if present.len() != bodies.len() || !ids.is_subset(&present) {
        return None;
    }
    let design_features = design
        .get("features")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    if design_features.len() > LIMIT {
        return None;
    }
    let mut declared: BTreeMap<&str, Option<&Value>> = BTreeMap::new();
    for row in design_features {
        if let Some(id) = row.get("id").and_then(Value::as_str) {
            declared
                .entry(id)
                .and_modify(|row| *row = None)
                .or_insert(Some(row));
        }
    }
    for later in features {
        if later.get("id") == feature.get("id") {
            continue;
        }
        let at = later.get("ordinal")?.as_u64()?;
        if at == ordinal {
            return None;
        }
        // Cutting a history can suppress its suffix while retaining the finished geometry.
        // A suppressed mutator therefore still prevents attributing final faces to this step.
        if at < ordinal {
            continue;
        }
        let kind = later.pointer("/definition/value/kind")?.as_str()?;
        if kind == "sketch"
            || kind.starts_with("datum_")
            || matches!(kind, "tree_node" | "reference_image")
            || crate::history::is_grounding(later)
            || later
                .pointer("/source_properties/transition_geometry")
                .and_then(Value::as_str)
                == Some("unchanged")
        {
            continue;
        }
        let written = later.get("outputs")?.as_array()?;
        if written.len() > LIMIT
            || written.is_empty()
            || written
                .iter()
                .any(|id| id.as_str().is_none_or(|id| ids.contains(id)))
        {
            return None;
        }
        // A stated independent sweep cannot modify an existing body, regardless of
        // component placement. An implicit join/cut may, even with disjoint outputs.
        let independent = matches!(kind, "extrude" | "revolve" | "loft" | "sweep")
            && later
                .pointer("/definition/value/value/op")
                .and_then(Value::as_str)
                == Some("new_body");
        if independent {
            if let Some(row) = declared.get(later.get("id")?.as_str()?) {
                let row = row.as_ref()?;
                if row
                    .pointer("/definition/operation/kind")
                    .and_then(Value::as_str)
                    .is_some_and(|actual| actual != kind)
                    || row
                        .pointer("/definition/operation/value/output/boolean/kind")
                        .and_then(Value::as_str)
                        .is_some_and(|kind| kind != "new_body")
                {
                    return None;
                }
            }
            continue;
        }
        // For sketch sweeps with an explicit body scope, require a complete named
        // target list. Never infer targets just from an output or a component name.
        if !matches!(kind, "extrude" | "revolve") {
            return None;
        }
        let id = later.get("id")?.as_str()?;
        let row = declared.get(id)?.as_ref()?;
        let op = row.pointer("/definition/operation")?;
        if op.get("kind").and_then(Value::as_str) != Some(kind) {
            return None;
        }
        let boolean = op.pointer("/value/output/boolean")?;
        if boolean.get("kind").and_then(Value::as_str) != Some("apply") {
            return None;
        }
        let targets = boolean.get("targets")?;
        if targets.pointer("/at/kind").and_then(Value::as_str) != Some("input")
            || targets.get("at")?.as_object()?.len() != 1
            || targets
                .as_object()?
                .keys()
                .any(|key| !matches!(key.as_str(), "at" | "picks"))
            || targets.get("native").is_some()
            || targets.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
        {
            return None;
        }
        let picks = targets.pointer("/picks/value")?.as_array()?;
        if picks.is_empty() || picks.len() > LIMIT {
            return None;
        }
        for pick in picks {
            if pick.as_object()?.len() != 1 || pick.pointer("/target/kind")?.as_str()? != "body" {
                return None;
            }
            if ids.contains(pick.pointer("/target/value")?.as_str()?) {
                return None;
            }
        }
    }
    Some(ids.into_iter().map(str::to_owned).collect())
}

#[cfg(test)]
mod final_body_tests {
    use super::*;
    use serde_json::json;
    fn feature(id: &str, ordinal: u64, body: &str, op: &str) -> Value {
        json!({"id":id,"ordinal":ordinal,"outputs":[body],"suppressed":false,
            "definition":{"kind":"operation","value":{"kind":"extrude","value":{"op":op}}}})
    }
    #[test]
    fn inferred_profile_final_witness_requires_proven_non_mutation() {
        let first = feature("first", 0, "first-body", "new_body");
        let mut later = feature("later", 1, "other-body", "new_body");
        let geometry = json!({"bodies":[{"id":"first-body"},{"id":"other-body"}]});
        let model = |later: &Value| json!({"features":[first,later]});
        assert_eq!(
            unchanged_result_bodies(&model(&later), &json!({}), &first, &geometry),
            Some(vec!["first-body".to_owned()])
        );
        later["outputs"] = json!(["first-body"]);
        assert!(unchanged_result_bodies(&model(&later), &json!({}), &first, &geometry).is_none());
        later["outputs"] = json!(["other-body"]);
        later["definition"]["value"]["value"]["op"] = json!("join");
        assert!(unchanged_result_bodies(&model(&later), &json!({}), &first, &geometry).is_none());
        later["definition"]["value"]["kind"] = json!("native");
        assert!(unchanged_result_bodies(&model(&later), &json!({}), &first, &geometry).is_none());
    }
    #[test]
    fn a_ground_step_keeps_a_final_witness() {
        let first = feature("first", 0, "first-body", "new_body");
        let native = |kind: &str| {
            let step = json!({"id":"step","ordinal":1,"outputs":[],"definition":{
                "kind":"operation","value":{"kind":"native","value":{"kind":kind}}}});
            let geometry = json!({"bodies":[{"id":"first-body"}]});
            let model = json!({"features":[first, step]});
            unchanged_result_bodies(&model, &json!({}), &first, &geometry)
        };
        assert_eq!(native("f3d:Ground"), Some(vec!["first-body".to_owned()]));
        assert_eq!(native("f3d:Other"), None);
    }
    #[test]
    fn inferred_profile_explicit_disjoint_sweep_target_preserves_a_final_witness() {
        let first = feature("first", 0, "first-body", "new_body");
        let later = feature("later", 1, "other-body", "cut");
        let model = json!({"features":[first,later]});
        let geometry = json!({"bodies":[{"id":"first-body"},{"id":"other-body"}]});
        let mut design = json!({"features":[{"id":"later","definition":{"operation":{"kind":"extrude","value":{
            "output":{"boolean":{"kind":"apply","targets":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"body","value":"other-body"}}]}}}}
        }}}}]});
        assert!(unchanged_result_bodies(&model, &design, &first, &geometry).is_some());
        design["features"][0]["definition"]["operation"]["value"]["output"]["boolean"]["targets"]
            ["picks"]["value"][0]["target"]["value"] = json!("first-body");
        assert!(unchanged_result_bodies(&model, &design, &first, &geometry).is_none());
    }

    #[test]
    fn inferred_profile_final_witness_refuses_missing_and_ambiguous_identities() {
        let first = feature("first", 0, "first-body", "new_body");
        let later = feature("later", 1, "other-body", "new_body");
        let geometry = json!({"bodies":[{"id":"first-body"},{"id":"other-body"}]});
        let model = json!({"features":[first,later]});
        let mut duplicate_feature = model.clone();
        duplicate_feature["features"]
            .as_array_mut()
            .unwrap()
            .push(first.clone());
        let mut same_position = model.clone();
        same_position["features"][1]["ordinal"] = json!(0);
        let mut missing_outputs = first.clone();
        missing_outputs["outputs"] = json!([]);
        let mut repeated_outputs = first.clone();
        repeated_outputs["outputs"] = json!(["first-body", "first-body"]);
        for (model, feature) in [
            (&duplicate_feature, &first),
            (&same_position, &first),
            (&model, &missing_outputs),
            (&model, &repeated_outputs),
        ] {
            assert!(unchanged_result_bodies(model, &json!({}), feature, &geometry).is_none());
        }
        for bodies in [
            json!([]),
            json!([{"id":"other-body"}]),
            json!([{"id":"first-body"},{"id":"first-body"}]),
        ] {
            let found =
                unchanged_result_bodies(&model, &json!({}), &first, &json!({"bodies":bodies}));
            assert!(found.is_none());
        }
    }

    #[test]
    fn inferred_profile_suppressed_mutators_do_not_prove_final_bodies_unchanged() {
        let first = feature("first", 0, "first-body", "new_body");
        let mut later = feature("later", 1, "first-body", "join");
        later["suppressed"] = json!(true);
        let model = json!({"features":[first,later]});
        let geometry = json!({"bodies":[{"id":"first-body"}]});
        assert!(unchanged_result_bodies(&model, &json!({}), &first, &geometry).is_none());
    }
}
