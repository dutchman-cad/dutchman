//! The bodies the source stores after one feature, for checking a replay at that point.

use std::collections::BTreeSet;

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::design::evaluation::{EvaluationStatus, StateBase, StateDelta};
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use crate::Model;

/// The solid and sheet bodies of the source's own result after the feature `feature`, as a
/// model holding only them. The stored state's base and deltas are composed by cadmpeg.
/// `Ok(None)` when the source states no result there.
///
/// # Errors
///
/// Why a stated result cannot be read: it is stale, ambiguous, or does not resolve.
pub fn state_after(model: &Model, feature: &str) -> Result<Option<Model>, String> {
    let Some(evaluation) = crate::design_history::states::evaluation_after(&model.ir, feature)?
    else {
        return Ok(None);
    };
    if evaluation.status != EvaluationStatus::Current {
        return Err("its stored result is stale or failed".to_owned());
    }
    if evaluation.content.is_none() {
        return Ok(None);
    }
    let state = model
        .ir
        .resolved_evaluation_state(&evaluation.id, &ResourceLimits::default())
        .map_err(|error| error.to_string())?;
    if !state.poses().is_empty() {
        return Err("its stored result moves component placements".to_owned());
    }
    let mut all = holding(&model.ir, model.name.clone());
    all.ir.geometry.clone_from(state.records());
    all.merge_bodies = model.merge_bodies;
    let bodies: Vec<&str> = all
        .ir
        .geometry
        .bodies
        .iter()
        .filter(|body| body.kind != cadmpeg_ir::topology::BodyKind::Wire)
        .map(|body| body.id.as_str())
        .collect();
    if bodies.is_empty() {
        return Err("its stored result holds no solid or sheet body".to_owned());
    }
    crate::with_bodies(&all, &bodies, model.name.clone()).map(Some)
}

fn position(feature: &str) -> Value {
    json!({"kind": "state", "value": {
        "kind": "after", "value": {"kind": "feature", "value": feature}
    }})
}

/// An empty model with `source`'s identity and tolerances, for a state's records.
fn holding(source: &CadIr, name: String) -> Model {
    let mut ir = CadIr::empty();
    ir.source.clone_from(&source.source);
    ir.tolerances.clone_from(&source.tolerances);
    Model {
        ir,
        fidelity: None,
        name,
        source_file: None,
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        merge_bodies: false,
        openscad: None,
    }
}

/// Gives `part`, a slice of `source` keeping the identities `kept` accepts, the stored
/// results after `features`. A stored state builds on the whole design's geometry, so each
/// is composed here, cut to the part's bodies, and restated on its own.
pub(crate) fn carry(
    source: &CadIr,
    part: &mut CadIr,
    features: &[String],
    kept: &dyn Fn(&str) -> bool,
) {
    if features.is_empty() || source.design.evaluations.is_empty() {
        return;
    }
    let positions: Vec<Value> = features.iter().map(|id| position(id)).collect();
    let current: BTreeSet<&str> = source
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect();
    let owners: BTreeSet<&str> = source
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.bodies.iter().any(|body| kept(body.as_str())))
        .map(|definition| definition.id.as_str())
        .collect();
    // Freeze dependent results before replacing a checkpoint they build on. Their
    // geometry must continue to describe the source state, rather than the slice.
    let replaced: BTreeSet<_> = source
        .design
        .evaluations
        .iter()
        .filter(|evaluation| {
            serde_json::to_value(&evaluation.of).is_ok_and(|of| positions.contains(&of))
        })
        .map(|evaluation| evaluation.id.clone())
        .collect();
    for evaluation in &mut part.design.evaluations {
        let mut base = evaluation.content.as_ref().map(|content| &content.base);
        let mut affected = false;
        for _ in 0..source.design.evaluations.len() {
            let Some(StateBase::Evaluation(id)) = base else {
                break;
            };
            if replaced.contains(id) {
                affected = true;
                break;
            }
            base = source
                .design
                .evaluations
                .iter()
                .find(|entry| &entry.id == id)
                .and_then(|entry| entry.content.as_ref())
                .map(|content| &content.base);
        }
        if !affected {
            continue;
        }
        if let Ok(state) =
            source.resolved_evaluation_state(&evaluation.id, &ResourceLimits::default())
        {
            if let Some(content) = &mut evaluation.content {
                content.base = StateBase::Empty;
                content.delta.records.clone_from(state.records());
                content.delta.removed.clear();
                content.delta.owners = state
                    .owners()
                    .iter()
                    .map(|(id, owner)| (id.clone(), Some(owner.clone())))
                    .collect();
                content.delta.poses = state
                    .poses()
                    .iter()
                    .map(|(path, pose)| (path.clone(), Some(*pose)))
                    .collect();
            }
        }
    }
    part.design.evaluations.retain(|evaluation| {
        serde_json::to_value(&evaluation.of).map_or(true, |of| !positions.contains(&of))
    });
    for evaluation in &source.design.evaluations {
        let Ok(of) = serde_json::to_value(&evaluation.of) else {
            continue;
        };
        if !positions.contains(&of) {
            continue;
        }
        let mut carried = evaluation.clone();
        if let (EvaluationStatus::Current, Some(content)) =
            (evaluation.status, &mut carried.content)
        {
            match source.resolved_evaluation_state(&evaluation.id, &ResourceLimits::default()) {
                Ok(state) => {
                    let mut whole = holding(source, String::new());
                    whole.ir.geometry.clone_from(state.records());
                    // A body the design no longer holds belongs to whoever owned it then.
                    let bodies: Vec<&str> = whole
                        .ir
                        .geometry
                        .bodies
                        .iter()
                        .map(|body| (body, body.id.as_str()))
                        .filter(|(body, id)| {
                            kept(id)
                                || (!current.contains(id)
                                    && state
                                        .owners()
                                        .get(&body.id)
                                        .is_some_and(|owner| owners.contains(owner.as_str())))
                        })
                        .map(|(_, id)| id)
                        .collect();
                    let records = if bodies.is_empty() {
                        Default::default()
                    } else {
                        match crate::with_bodies(&whole, &bodies, String::new()) {
                            Ok(sliced) => sliced.ir.geometry,
                            Err(_) => {
                                carried.status = EvaluationStatus::Failed;
                                carried.content = None;
                                part.design.evaluations.push(carried);
                                continue;
                            }
                        }
                    };
                    content.base = StateBase::Empty;
                    content.delta = StateDelta {
                        records,
                        ..Default::default()
                    };
                    content.delta.poses = state
                        .poses()
                        .iter()
                        .map(|(path, pose)| (path.clone(), Some(*pose)))
                        .collect();
                }
                Err(_) => {
                    carried.status = EvaluationStatus::Failed;
                    carried.content = None;
                }
            }
        }
        part.design.evaluations.push(carried);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use serde_json::{json, Value};

    use super::*;

    fn model(evaluations: Value) -> Model {
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.design.evaluations = serde_json::from_value(evaluations).unwrap();
        let mut wire = crate::ir_wire::to_value(&ir).unwrap();
        wire["design"]["scopes"] = json!([{"definition":"test:definition#root", "roots":["test:container#1"], "active_arrangements":[], "occurrences":{}, "current":[], "unproduced":[]}]);
        wire["design"]["containers"] = json!([{"kind":"ordered", "value":{"id":"test:container#1", "kind":"timeline", "members":[{"kind":"feature","value":"test:feature#1"}], "folders":[], "rollback":{"kind":"end"}}}]);
        ir = crate::ir_wire::from_value(wire).unwrap();
        Model {
            ir,
            fidelity: None,
            name: "part".to_owned(),
            source_file: None,
            assembly: None,
            source_step: None,
            configuration_geometry: Default::default(),
            merge_bodies: false,
            openscad: None,
        }
    }

    #[test]
    fn a_part_keeps_the_stored_results_of_its_bodies() {
        let mut records = serde_json::to_value(cadmpeg_ir::document::Topology::default()).unwrap();
        records["bodies"] = json!([
            {"id": "test:body#mine", "kind": "solid", "regions": []},
            {"id": "test:body#other", "kind": "solid", "regions": []}
        ]);
        let mut after = evaluation("after", "current");
        after["content"] = json!({"base": {"kind": "empty"}, "delta": {
            "records": records, "removed": [], "names": [], "owners": {}, "members": {},
            "instance_bodies": [], "poses": []
        }});
        let source = model(json!([after]));
        let mut part = CadIr::empty();
        part.design.scopes = source.ir.design.scopes.clone();
        part.design.containers = source.ir.design.containers.clone();
        carry(
            &source.ir,
            &mut part,
            &["test:feature#1".to_owned()],
            &|id| id == "test:body#mine",
        );
        let mut sliced = model(json!([]));
        sliced.ir = part;
        let state = state_after(&sliced, "test:feature#1").unwrap().unwrap();
        // `other` is absent from the current geometry and no definition here owned it.
        let bodies: Vec<&str> = state
            .ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.as_str())
            .collect();
        assert_eq!(bodies, ["test:body#mine"]);
    }

    #[test]
    fn no_candidates_leave_evaluations_unchanged() {
        let source = model(json!([evaluation("after", "current")]));
        let mut part = source.ir.clone();
        let before = serde_json::to_value(&part.design.evaluations).unwrap();
        carry(&source.ir, &mut part, &[], &|_| true);
        assert_eq!(
            serde_json::to_value(&part.design.evaluations).unwrap(),
            before
        );
    }

    #[test]
    fn an_unreadable_checkpoint_fails_only_its_evaluation() {
        let mut broken = evaluation("after", "current");
        broken["content"] = json!({"base": {"kind":"evaluation", "value":"test:evaluation#missing"},
            "delta": {"records": cadmpeg_ir::document::Topology::default(), "removed":[],
                "names":[], "owners":{}, "members":{}, "instance_bodies":[], "poses":[]}});
        let mut other = evaluation("before", "current");
        other["id"] = json!("test:evaluation#other");
        let source = model(json!([broken, other]));
        let mut part = source.ir.clone();
        let before = serde_json::to_value(&part.design.evaluations[1]).unwrap();
        carry(
            &source.ir,
            &mut part,
            &["test:feature#1".to_owned()],
            &|_| true,
        );
        let unchanged = part
            .design
            .evaluations
            .iter()
            .find(|e| e.id.as_str() == "test:evaluation#other")
            .unwrap();
        assert_eq!(serde_json::to_value(unchanged).unwrap(), before);
        let failed = part
            .design
            .evaluations
            .iter()
            .find(|e| e.id.as_str() == "test:evaluation#1")
            .unwrap();
        assert_eq!(failed.status, EvaluationStatus::Failed);
        assert!(failed.content.is_none());
    }

    #[test]
    fn replacing_a_checkpoint_keeps_a_dependent_features_geometry() {
        let mut first = evaluation("after", "current");
        let delta = json!({"records": {"bodies": [
            {"id":"test:body#mine", "kind":"solid", "regions":[]},
            {"id":"test:body#other", "kind":"solid", "regions":[]}]},
            "removed":[], "names":[], "owners":{}, "members":{}, "instance_bodies":[], "poses":[]});
        first["content"] = json!({"base":{"kind":"empty"}, "delta":delta});
        let mut other = evaluation("before", "current");
        other["id"] = json!("test:evaluation#dependent");
        other["content"] = json!({"base":{"kind":"evaluation", "value":"test:evaluation#1"},
            "delta":{"records":{}, "removed":[], "names":[], "owners":{}, "members":{}, "instance_bodies":[], "poses":[]}});
        let source = model(json!([first, other]));
        let mut part = source.ir.clone();
        carry(
            &source.ir,
            &mut part,
            &["test:feature#1".to_owned()],
            &|id| id == "test:body#mine",
        );
        let id = &part
            .design
            .evaluations
            .iter()
            .find(|e| e.id.as_str() == "test:evaluation#dependent")
            .unwrap()
            .id;
        let state = part
            .resolved_evaluation_state(id, &ResourceLimits::default())
            .unwrap();
        assert_eq!(state.records().bodies.len(), 2);
    }

    fn evaluation(side: &str, status: &str) -> Value {
        json!({"id": "test:evaluation#1", "scope": "test:definition#root", "status": status,
            "of": {"kind": "state", "value": {"kind": side, "value": {
                "kind": "feature", "value": "test:feature#1"}}}})
    }

    #[test]
    fn only_a_stored_result_after_the_feature_is_read() {
        for evaluations in [
            json!([]),
            json!([evaluation("before", "current")]),
            json!([evaluation("after", "current")]),
        ] {
            assert!(
                matches!(state_after(&model(evaluations), "test:feature#1"), Ok(None)),
                "no stored content is no result"
            );
        }
        let stale = model(json!([evaluation("after", "stale")]));
        assert!(state_after(&stale, "test:feature#1")
            .err()
            .is_some_and(|why| why.contains("stale")));
    }

    #[test]
    fn duplicate_results_are_not_selected_by_order() {
        let first = evaluation("after", "current");
        let mut second = first.clone();
        second["id"] = json!("test:evaluation#2");
        let source = model(json!([first, second]));
        assert!(state_after(&source, "test:feature#1")
            .unwrap_err()
            .contains("ambiguous"));
    }

    #[test]
    fn a_stored_result_is_composed_from_its_delta() {
        let mut records = serde_json::to_value(cadmpeg_ir::document::Topology::default()).unwrap();
        records["bodies"] = json!([
            {"id": "test:body#solid", "kind": "solid", "regions": []},
            {"id": "test:body#wire", "kind": "wire", "regions": []}
        ]);
        let mut after = evaluation("after", "current");
        after["content"] = json!({"base": {"kind": "empty"}, "delta": {
            "records": records, "removed": [], "names": [], "owners": {}, "members": {},
            "instance_bodies": [], "poses": []
        }});
        let state = state_after(&model(json!([after])), "test:feature#1")
            .unwrap()
            .unwrap();
        let bodies: Vec<&str> = state
            .ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.as_str())
            .collect();
        assert_eq!(bodies, ["test:body#solid"]);
    }
}
