//! Timeline selection over the same bounded evaluation composer used by input readers.
//! IDs are interpreted within their scope and active configuration, never as producers.
use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{json, Value};

use crate::input_edges::stored_state::Forest;

const LIMIT: usize = 10_000;
type Position = (u64, bool);
mod scope;

/// Geometry available around one feature. The topology values contain geometry arenas,
/// not a current-document substitution for missing evaluation records.
#[derive(Clone, Debug, Default)]
pub struct ProfileStates {
    pub input: Option<Value>,
    pub result: Option<Value>,
    pub result_kind: Option<&'static str>,
    pub own_exists: bool,
    /// Whole-tail proof: no later active feature can modify geometry. This is stricter
    /// than guessing that an unmeasured later operation touches a different region.
    pub final_unchanged: bool,
}

/// Anonymous evaluation availability; no feature, scope or evaluation identities escape.
#[derive(Clone, Debug, Serialize)]
pub struct EvaluationSummary {
    pub relative_ordinal: Option<i64>,
    pub after_feature: Option<bool>,
    pub position_kind: &'static str,
    pub has_bodies: Option<bool>,
}

struct Index<'a> {
    scope: &'a str,
    configuration: Option<&'a str>,
    current: u64,
    ordered: BTreeMap<Position, &'a Value>,
    unpositioned: Vec<&'a Value>,
    forest: Forest<'a>,
    timeline: Vec<Value>,
}

impl<'a> Index<'a> {
    fn new(
        design: &'a Value,
        features: &[Value],
        feature: &Value,
        model: &Value,
    ) -> Result<Self, String> {
        if features.len() > LIMIT {
            return Err("evaluation timeline exceeds the feature limit".into());
        }
        let selected = scope::select(design, model, feature)?;
        let scope = selected.row;
        let scope_id = scope
            .get("definition")
            .and_then(Value::as_str)
            .ok_or("evaluation scope has no identity")?;
        let configuration = scope.get("active_configuration").and_then(Value::as_str);
        let evaluations = design
            .get("evaluations")
            .and_then(Value::as_array)
            .ok_or("evaluations are missing")?;
        let forest =
            Forest::new(evaluations).map_err(|_| "stored evaluation index could not be read")?;
        // Restrict ordinal validation to the selected scope. An unrelated component's
        // missing or repeated local ordinal must not disable a part's witnesses.
        let mut timeline = if selected.members.is_empty() {
            features.to_vec()
        } else {
            let mut by_id: BTreeMap<&str, &Value> = BTreeMap::new();
            for row in features {
                if let Some(id) = row.get("id").and_then(Value::as_str) {
                    if let Some(previous) = by_id.get(id).copied() {
                        let same = row.get("definition").is_some()
                            && row.get("definition") == previous.get("definition");
                        if !same && row != previous {
                            return Err("feature identity has 2 conflicting model records".into());
                        }
                        let owner = scope.get("definition").and_then(Value::as_str);
                        if row.get("product_definition").and_then(Value::as_str) == owner {
                            by_id.insert(id, row);
                        }
                    } else {
                        by_id.insert(id, row);
                    }
                }
            }
            selected.members.iter().map(|id| by_id.get(id.as_str()).map(|row| (*row).clone())
                .unwrap_or_else(|| json!({"id":id,"suppressed":false,"definition":{"kind":"operation","value":{"kind":"native"}}})))
                .collect::<Vec<_>>()
        };
        let mut used = std::collections::BTreeSet::new();
        let has_ordinals = timeline.iter().all(|row| {
            row.get("ordinal")
                .and_then(Value::as_u64)
                .is_some_and(|at| used.insert(at))
        });
        if !has_ordinals {
            if selected.members.is_empty() || !selected.ordered {
                return Err(
                    "implied scope timeline has missing or repeated ordinals and no unique order"
                        .into(),
                );
            }
            for (ordinal, row) in timeline.iter_mut().enumerate() {
                let fields = row
                    .as_object_mut()
                    .ok_or("timeline feature is not an object")?;
                fields.insert("ordinal".to_owned(), json!(ordinal));
            }
        }
        let mut positions = BTreeMap::new();
        for row in &timeline {
            let id = row
                .get("id")
                .and_then(Value::as_str)
                .ok_or("timeline feature identity is missing")?;
            let ordinal = row
                .get("ordinal")
                .and_then(Value::as_u64)
                .ok_or("timeline feature ordinal is missing")?;
            if positions.insert(id.to_owned(), ordinal).is_some() {
                return Err("timeline feature identities are ambiguous".into());
            }
        }
        let feature_id = feature
            .get("id")
            .and_then(Value::as_str)
            .ok_or("feature identity is missing")?;
        let current = positions
            .get(feature_id)
            .copied()
            .ok_or("feature position is absent from the selected scope timeline")?;
        let mut ordered = BTreeMap::new();
        let mut unpositioned = Vec::new();
        for evaluation in evaluations {
            if evaluation.get("scope").and_then(Value::as_str) != Some(scope_id)
                || evaluation.get("configuration").and_then(Value::as_str) != configuration
            {
                continue;
            }
            if evaluation.pointer("/of/kind").and_then(Value::as_str) != Some("state") {
                unpositioned.push(evaluation);
                continue;
            }
            let kind = evaluation.pointer("/of/value/kind").and_then(Value::as_str);
            let position = if matches!(kind, Some("before" | "after"))
                && evaluation
                    .pointer("/of/value/value/kind")
                    .and_then(Value::as_str)
                    == Some("feature")
            {
                evaluation
                    .pointer("/of/value/value/value")
                    .and_then(Value::as_str)
                    .and_then(|id| positions.get(id))
                    .map(|ordinal| (*ordinal, kind == Some("after")))
            } else if kind == Some("start") {
                let container = evaluation.pointer("/of/value/value");
                let root = scope
                    .get("roots")
                    .and_then(Value::as_array)
                    .is_some_and(|roots| roots.iter().any(|id| Some(id) == container));
                root.then(|| {
                    positions
                        .values()
                        .min()
                        .copied()
                        .map(|ordinal| (ordinal, false))
                })
                .flatten()
            } else {
                None
            };
            if let Some(position) = position {
                if ordered.insert(position, evaluation).is_some() {
                    return Err("evaluations at the same timeline position are ambiguous".into());
                }
            } else {
                unpositioned.push(evaluation);
            }
        }
        Ok(Self {
            scope: scope_id,
            configuration,
            current,
            ordered,
            unpositioned,
            forest,
            timeline,
        })
    }

    fn geometry(&mut self, evaluation: &'a Value) -> Option<Value> {
        let id = evaluation.get("id")?.as_str()?;
        let state = self
            .forest
            .resolve(id, self.scope, self.configuration)
            .ok()?;
        if ["instance_bodies", "poses"].into_iter().any(|key| {
            state
                .maps
                .get(key)
                .is_some_and(|entries| !entries.is_empty())
        }) {
            return None;
        }
        Some(json!(state
            .records
            .into_iter()
            .map(|(arena, rows)| (arena, Value::Array(rows.into_values().collect())))
            .collect::<BTreeMap<_, _>>()))
    }
}

/// Resolve the latest input, the feature's own result, or the first later state with
/// no other unsuppressed feature between. A later body's identical ID proves nothing.
pub fn resolve(
    design: &Value,
    features: &[Value],
    feature: &Value,
) -> Result<ProfileStates, String> {
    let model = json!({"features":features});
    resolve_in(design, &model, feature)
}

/// Resolve scoped states with component sketch/body ownership available.
pub fn resolve_in(design: &Value, model: &Value, feature: &Value) -> Result<ProfileStates, String> {
    let features = model
        .get("features")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let mut index = Index::new(design, features, feature, model)?;
    let current = index.current;
    let input = index
        .ordered
        .range(..=(current, false))
        .next_back()
        .map(|(_, row)| *row);
    let own = index.ordered.get(&(current, true)).copied();
    let mut output = ProfileStates {
        input: input.and_then(|row| index.geometry(row)),
        own_exists: own.is_some(),
        final_unchanged: suffix_unchanged(&index.timeline, current),
        ..ProfileStates::default()
    };
    if let Some(geometry) = own.and_then(|row| index.geometry(row)).filter(has_bodies) {
        output.result = Some(geometry);
        output.result_kind = Some("own evaluation");
        return Ok(output);
    }
    let next = index
        .ordered
        .range((
            std::ops::Bound::Excluded((current, true)),
            std::ops::Bound::Unbounded,
        ))
        .next()
        .map(|(position, row)| (*position, *row));
    if let Some(((ordinal, after), row)) = next {
        let intervenes = index.timeline.iter().any(|row| {
            row.get("suppressed").and_then(Value::as_bool) != Some(true)
                && row
                    .get("ordinal")
                    .and_then(Value::as_u64)
                    .is_some_and(|at| at > current && (at < ordinal || (at == ordinal && after)))
        });
        if !intervenes {
            output.result = index.geometry(row).filter(has_bodies);
            output.result_kind = output
                .result
                .as_ref()
                .map(|_| "first attributable later evaluation");
        }
    }
    Ok(output)
}

fn has_bodies(geometry: &Value) -> bool {
    geometry
        .get("bodies")
        .and_then(Value::as_array)
        .is_some_and(|rows| !rows.is_empty())
}

fn suffix_unchanged(features: &[Value], ordinal: u64) -> bool {
    features
        .iter()
        .filter(|row| {
            row.get("ordinal")
                .and_then(Value::as_u64)
                .is_some_and(|at| at > ordinal)
        })
        .all(|row| {
            row.get("suppressed").and_then(Value::as_bool) == Some(true)
                || row
                    .pointer("/source_properties/transition_geometry")
                    .and_then(Value::as_str)
                    == Some("unchanged")
                || row
                    .pointer("/definition/value/kind")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| {
                        kind == "sketch"
                            || kind.starts_with("datum_")
                            || matches!(kind, "tree_node" | "reference_image")
                    })
        })
}

/// Report evaluation positions using relative ordinals and composed body availability.
pub fn around(
    design: &Value,
    features: &[Value],
    feature: &Value,
) -> Result<Vec<EvaluationSummary>, String> {
    let model = json!({"features":features});
    around_in(design, &model, feature)
}

/// Anonymous availability using the same ownership-aware scope selection as conversion.
pub fn around_in(
    design: &Value,
    model: &Value,
    feature: &Value,
) -> Result<Vec<EvaluationSummary>, String> {
    let features = model
        .get("features")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let mut index = Index::new(design, features, feature, model)?;
    let rows: Vec<_> = index
        .ordered
        .iter()
        .map(|(position, row)| (*position, *row))
        .collect();
    let mut summaries: Vec<_> = rows
        .into_iter()
        .map(|((ordinal, after), row)| EvaluationSummary {
            relative_ordinal: i64::try_from(i128::from(ordinal) - i128::from(index.current)).ok(),
            after_feature: Some(after),
            position_kind: "state",
            has_bodies: index.geometry(row).as_ref().map(has_bodies),
        })
        .collect();
    let others = index.unpositioned.clone();
    for row in others {
        summaries.push(EvaluationSummary {
            relative_ordinal: None,
            after_feature: None,
            position_kind: if row.pointer("/of/kind").and_then(Value::as_str) == Some("tool") {
                "tool"
            } else {
                "unpositioned state"
            },
            has_bodies: index.geometry(row).as_ref().map(has_bodies),
        });
    }
    Ok(summaries)
}

/// Counts of stored evaluation records for this feature's selected scope.
/// Presence does not imply that cached geometry composes or passes verification.
pub fn feature_counts(design: &Value, model: &Value, feature: &Value) -> Result<Value,String> {
    let features = model.get("features").and_then(Value::as_array).map_or(&[][..],Vec::as_slice);
    let index = Index::new(design,features,feature,model)?;
    let evaluations = design.get("evaluations").and_then(Value::as_array).map_or(&[][..],Vec::as_slice);
    Ok(json!({"document_evaluations":evaluations.len(),
        "scope_evaluations":evaluations.iter().filter(|row|row.get("scope").and_then(Value::as_str)==Some(index.scope)).count(),
        "active_scope_evaluations":index.ordered.len()+index.unpositioned.len(),
        "own_after_evaluations":usize::from(index.ordered.contains_key(&(index.current,true))),
        "earlier_evaluations":index.ordered.range(..=(index.current,false)).count()}))
}

/// Scope/timeline failure details and evaluation keys without source identities.
pub fn scope_diagnostics(design: &Value, model: &Value, feature: &Value) -> Value {
    let mut report = scope::diagnostics(design, model, feature);
    if let Err(reason) = Index::new(
        design,
        model
            .get("features")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice),
        feature,
        model,
    ) {
        if let Some(fields) = report.as_object_mut() {
            fields.insert("lookup_failure".to_owned(), json!(reason));
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feature(id: &str, ordinal: u64) -> Value {
        json!({"id":id,"ordinal":ordinal,"suppressed":false,
            "definition":{"kind":"operation","value":{"kind":"extrude","value":{}}}})
    }
    fn evaluation(id: &str, feature: &str, after: bool, marker: &str) -> Value {
        json!({"id":id,"scope":"part","status":"current",
            "of":{"kind":"state","value":{"kind":if after {"after"} else {"before"},
                "value":{"kind":"feature","value":feature}}},
            "content":{"base":{"kind":"empty"},"delta":{
                "records":{"bodies":[{"id":"body","marker":marker}]},
                "removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}})
    }
    fn design(evaluations: Value) -> Value {
        json!({"scopes":[{"definition":"part"}],"evaluations":evaluations})
    }

    #[test]
    fn own_evaluation_and_latest_input_share_the_bounded_composer() {
        let features = vec![
            feature("earlier", 0),
            feature("current", 1),
            feature("later", 2),
        ];
        let doc = design(json!([
            evaluation("input", "earlier", true, "input"),
            evaluation("own", "current", true, "own"),
            evaluation("later", "later", true, "later")
        ]));
        let result = resolve(&doc, &features, &features[1]).unwrap();
        assert!(result.own_exists);
        assert_eq!(result.result_kind, Some("own evaluation"));
        assert_eq!(result.input.unwrap()["bodies"][0]["marker"], "input");
        assert_eq!(result.result.unwrap()["bodies"][0]["marker"], "own");
        let report = around(&doc, &features, &features[1]).unwrap();
        assert_eq!(
            report
                .iter()
                .map(|row| row.relative_ordinal)
                .collect::<Vec<_>>(),
            vec![Some(-1), Some(0), Some(1)]
        );
        assert!(report.iter().all(|row| row.has_bodies == Some(true)));
        let anonymous = serde_json::to_string(&report).unwrap();
        assert!(
            !anonymous.contains("earlier")
                && !anonymous.contains("current")
                && !anonymous.contains("marker")
        );
    }

    #[test]
    fn a_later_state_is_attributable_only_without_an_intervening_feature() {
        let features = vec![
            feature("earlier", 0),
            feature("current", 1),
            feature("later", 2),
        ];
        let doc = design(json!([evaluation("result", "later", false, "own")]));
        let result = resolve(&doc, &features, &features[1]).unwrap();
        assert!(!result.own_exists);
        assert_eq!(
            result.result_kind,
            Some("first attributable later evaluation")
        );
        assert_eq!(result.result.unwrap()["bodies"][0]["marker"], "own");
        let changed = design(json!([evaluation("result", "later", true, "later")]));
        assert!(resolve(&changed, &features, &features[1])
            .unwrap()
            .result
            .is_none());
        let mut interrupted = features.clone();
        interrupted[2]["ordinal"] = json!(3);
        interrupted.push(feature("intervening", 2));
        assert!(resolve(&doc, &interrupted, &interrupted[1])
            .unwrap()
            .result
            .is_none());
    }

    #[test]
    fn missing_states_and_changed_suffix_never_substitute_the_final_body() {
        let features = vec![feature("current", 0), feature("later", 1)];
        let result = resolve(&design(json!([])), &features, &features[0]).unwrap();
        assert!(result.input.is_none() && result.result.is_none());
        assert!(!result.final_unchanged);
        let mut unchanged = features.clone();
        unchanged[1]["definition"]["value"]["kind"] = json!("sketch");
        assert!(
            resolve(&design(json!([])), &unchanged, &unchanged[0])
                .unwrap()
                .final_unchanged
        );
    }

    #[test]
    fn wrong_configuration_duplicate_positions_and_failed_states_cannot_confirm() {
        let features = vec![feature("current", 0)];
        let mut wrong = evaluation("wrong", "current", true, "wrong");
        wrong["configuration"] = json!("other");
        assert!(resolve(&design(json!([wrong])), &features, &features[0])
            .unwrap()
            .result
            .is_none());
        let own = evaluation("own", "current", true, "own");
        let mut duplicate = own.clone();
        duplicate["id"] = json!("duplicate");
        assert!(resolve(
            &design(json!([own.clone(), duplicate])),
            &features,
            &features[0]
        )
        .is_err());
        let mut failed = own;
        failed["status"] = json!("failed");
        let result = resolve(&design(json!([failed])), &features, &features[0]).unwrap();
        assert!(result.own_exists && result.result.is_none());
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    fn feature(id: &str, ordinal: u64) -> Value {
        json!({"id":id,"ordinal":ordinal,"suppressed":false,"definition":{"kind":"operation",
            "value":{"kind":"extrude","value":{"profile":{"kind":"sketch","value":"sketch"}}}}})
    }
    fn evaluation(scope: &str, id: &str, feature: &str, marker: &str) -> Value {
        json!({"id":id,"scope":scope,"status":"current","of":{"kind":"state",
            "value":{"kind":"after","value":{"kind":"feature","value":feature}}},
            "content":{"base":{"kind":"empty"},"delta":{"records":{"bodies":[{"id":"body","marker":marker}]},
            "removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}})
    }
    fn container(id: &str) -> Value {
        json!({"kind":"ordered","value":{"id":id,"members":[{"kind":"feature","value":"before"},
            {"kind":"feature","value":"consumer"}],"rollback":{"kind":"end"}}})
    }
    fn fixture() -> (Value, Value, Value) {
        let current = feature("consumer", 1);
        let model = json!({"features":[feature("before",0),current],"product_definitions":[
            {"id":"part","kind":"part","sketches":["sketch"],"bodies":[]} ]});
        let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[container("root")],"features":[{"id":"consumer","definition":{"operation":{"kind":"extrude"}}}],
            "evaluations":[evaluation("part","input","before","input"),evaluation("part","own","consumer","result")]});
        (design, model, current)
    }

    #[test]
    fn single_part_scope_resolves_unscoped_features_by_timeline_identity() {
        let (design, model, current) = fixture();
        assert!(current.get("scope").is_none() && current.get("product_definition").is_none());
        let states = resolve_in(&design, &model, &current).unwrap();
        assert_eq!(states.input.unwrap()["bodies"][0]["marker"], "input");
        assert_eq!(states.result.unwrap()["bodies"][0]["marker"], "result");
        let probe = scope_diagnostics(&design, &model, &current);
        assert_eq!(probe["timelines_containing_feature"], 1);
        assert_eq!(probe["feature_found_in_timeline"], true);
        assert_eq!(probe["scope_count"], 1);
        assert_eq!(probe["component_count"], 1);
        assert!(probe.get("lookup_failure").is_none());
    }

    #[test]
    fn part_scope_wins_over_a_flattened_copy_and_unrelated_ordinals_do_not_interfere() {
        let (mut design, mut model, mut current) = fixture();
        current["product_definition"] = json!("flat");
        design["scopes"]
            .as_array_mut()
            .unwrap()
            .insert(0, json!({"definition":"flat","roots":["flat-root"]}));
        design["containers"]
            .as_array_mut()
            .unwrap()
            .push(container("flat-root"));
        design["evaluations"]
            .as_array_mut()
            .unwrap()
            .push(evaluation("flat", "flat-eval", "consumer", "wrong"));
        model["product_definitions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"flat","kind":"assembly"}));
        model["features"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"unrelated","ordinal":1}));
        model["features"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"also-unrelated"}));
        let mut copy = current.clone();
        copy["ordinal"] = json!(0);
        model["features"].as_array_mut().unwrap().push(copy);
        let states = resolve_in(&design, &model, &current).unwrap();
        assert_eq!(states.result.unwrap()["bodies"][0]["marker"], "result");
        let probe = scope_diagnostics(&design, &model, &current);
        assert_eq!(probe["timelines_containing_feature"], 2);
        assert_eq!(
            probe["selection_reason"],
            "preferred part-owned scope over flattened timeline"
        );
        assert_eq!(probe["selected_scope"], 1);
        let text = serde_json::to_string(&probe).unwrap();
        assert!(
            !text.contains("consumer")
                && !text.contains("flat-root")
                && !text.contains("flat-eval")
        );
    }

    #[test]
    fn a_part_root_nested_in_a_flattened_part_scope_identifies_the_inner_owner() {
        let (mut design, mut model, current) = fixture();
        design["scopes"]
            .as_array_mut()
            .unwrap()
            .insert(0, json!({"definition":"flat-part","roots":["flat-root"]}));
        design["containers"]
            .as_array_mut()
            .unwrap()
            .push(json!({"kind":"ordered","value":{"id":"flat-root",
            "members":[{"kind":"container","value":"root"}],"rollback":{"kind":"end"}}}));
        model["product_definitions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"flat-part","kind":"part","sketches":["sketch"]}));
        let result = resolve_in(&design, &model, &current).unwrap();
        assert_eq!(result.result.unwrap()["bodies"][0]["marker"], "result");
        assert_eq!(
            scope_diagnostics(&design, &model, &current)["selected_scope"],
            1
        );
    }

    #[test]
    fn genuinely_ambiguous_part_scopes_report_the_count_and_keep_evaluation_keys() {
        let (mut design, mut model, current) = fixture();
        design["scopes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"definition":"other-part","roots":["other-root"]}));
        design["containers"]
            .as_array_mut()
            .unwrap()
            .push(container("other-root"));
        model["product_definitions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"other-part","kind":"part","sketches":["sketch"]}));
        let reason = resolve_in(&design, &model, &current).unwrap_err();
        assert!(reason.contains("2 candidate timelines"), "{reason}");
        let probe = scope_diagnostics(&design, &model, &current);
        assert_eq!(probe["timelines_containing_feature"], 2);
        assert_eq!(probe["evaluation_count"], 2);
        assert_eq!(probe["evaluation_keys"][0]["ordinal"], 0);
        assert!(probe["lookup_failure"]
            .as_str()
            .unwrap()
            .contains("2 candidate timelines"));
    }

    #[test]
    fn scope_can_be_implied_by_a_single_part_or_by_its_body() {
        let (mut design, mut model, mut current) = fixture();
        design["scopes"][0]["roots"] = json!([]);
        assert!(resolve_in(&design, &model, &current)
            .unwrap()
            .result
            .is_some());
        design["scopes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"definition":"other-part","roots":[]}));
        model["product_definitions"][0]["sketches"] = json!([]);
        model["product_definitions"][0]["bodies"] = json!(["owned-body"]);
        model["product_definitions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"other-part","kind":"part"}));
        current["outputs"] = json!(["owned-body"]);
        assert!(resolve_in(&design, &model, &current)
            .unwrap()
            .result
            .is_some());
    }
}

/// Bodies still present with the producing feature's identity and provably untouched
/// by every later active geometry operation. Merely finding the ID at the end is not proof.
pub fn unchanged_result_bodies(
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
        if at < ordinal || later.get("suppressed").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let kind = later.pointer("/definition/value/kind")?.as_str()?;
        if kind == "sketch"
            || kind.starts_with("datum_")
            || matches!(kind, "tree_node" | "reference_image")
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
    fn feature(id: &str, ordinal: u64, body: &str, op: &str) -> Value {
        json!({"id":id,"ordinal":ordinal,"outputs":[body],"suppressed":false,
            "definition":{"kind":"operation","value":{"kind":"extrude","value":{"op":op}}}})
    }
    #[test]
    fn final_body_identity_requires_proven_non_mutation_not_just_disjoint_outputs() {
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
    fn an_explicit_disjoint_sweep_target_preserves_a_final_witness() {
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
}

/// Compare the typed cadmpeg design arena with the snapshot supplied to readers.
/// Scope labels are numeric indices; no evaluation, feature or scope identities escape.
pub fn inventory(ir: &cadmpeg_ir::CadIr, design: &Value) -> Value {
    let snapshot = design.get("evaluations").and_then(Value::as_array);
    let mut indices = BTreeMap::new();
    for scope in &ir.design.scopes {
        let next = indices.len();
        indices.entry(scope.definition.as_str()).or_insert(next);
    }
    for evaluation in &ir.design.evaluations {
        let next = indices.len();
        indices.entry(evaluation.scope.as_str()).or_insert(next);
    }
    let scopes: Vec<_> = indices.iter().map(|(id,index)| json!({
        "scope":index,
        "declared":ir.design.scopes.iter().any(|scope|scope.definition.as_str()==*id),
        "typed_evaluations":ir.design.evaluations.iter().filter(|evaluation|evaluation.scope.as_str()==*id).count(),
        "snapshot_evaluations":snapshot.map(|rows|rows.iter().filter(|row|row.get("scope").and_then(Value::as_str)==Some(*id)).count()),
    })).collect();
    json!({"fragment":ir.fragment,"typed_total_evaluations":ir.design.evaluations.len(),
        "snapshot_available":snapshot.is_some(),"snapshot_total_evaluations":snapshot.map(Vec::len),"scope_count":ir.design.scopes.len(),"scopes":scopes})
}

#[cfg(test)]
mod cache_tests;
