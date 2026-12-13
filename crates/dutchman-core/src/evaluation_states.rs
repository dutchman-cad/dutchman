//! Timeline selection over the same bounded evaluation composer used by input readers.
//! IDs are interpreted within their scope and active configuration, never as producers.
use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{json, Value};

use crate::input_edges::stored_state::Forest;

const LIMIT: usize = 10_000;
type Position = (u64, bool);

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
}

impl<'a> Index<'a> {
    fn new(design: &'a Value, features: &[Value], feature: &Value) -> Result<Self, String> {
        if features.len() > LIMIT {
            return Err("evaluation timeline exceeds the feature limit".into());
        }
        let scopes = design
            .get("scopes")
            .and_then(Value::as_array)
            .ok_or("evaluation scope is missing")?;
        let owner = feature.get("product_definition").and_then(Value::as_str);
        if scopes.len() > LIMIT {
            return Err("evaluation scope count exceeds the limit".into());
        }
        let selected: Vec<_> = scopes
            .iter()
            .filter(|scope| {
                owner.is_none_or(|owner| {
                    scope.get("definition").and_then(Value::as_str) == Some(owner)
                })
            })
            .collect();
        let scope: &'a Value = match selected.as_slice() {
            [scope] => *scope,
            _ => return Err("evaluation scope is missing or ambiguous".into()),
        };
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
        let current = feature
            .get("ordinal")
            .and_then(Value::as_u64)
            .ok_or("feature ordinal is missing")?;
        let mut positions = BTreeMap::new();
        let mut ordinals = BTreeMap::new();
        for row in features {
            let id = row
                .get("id")
                .and_then(Value::as_str)
                .ok_or("timeline feature identity is missing")?;
            let ordinal = row
                .get("ordinal")
                .and_then(Value::as_u64)
                .ok_or("timeline feature ordinal is missing")?;
            if positions.insert(id, ordinal).is_some() || ordinals.insert(ordinal, id).is_some() {
                return Err("evaluation timeline is ambiguous".into());
            }
        }
        let feature_id = feature
            .get("id")
            .and_then(Value::as_str)
            .ok_or("feature identity is missing")?;
        if positions.get(feature_id) != Some(&current) {
            return Err("feature position does not match the evaluation timeline".into());
        }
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
    let mut index = Index::new(design, features, feature)?;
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
        final_unchanged: suffix_unchanged(features, current),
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
        let intervenes = features.iter().any(|row| {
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
    let mut index = Index::new(design, features, feature)?;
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
