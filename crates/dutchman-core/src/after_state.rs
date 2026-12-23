//! The bodies the source stores after one feature, for checking a replay at that point.

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use crate::Model;

/// The solid and sheet bodies of the source's own result after the feature `feature`, as a
/// model holding only them. The stored state's base and deltas are composed by cadmpeg.
/// `Ok(None)` when the source states no result there.
///
/// # Errors
///
/// Why a stated result cannot be read: it is stale, per configuration, or does not resolve.
pub fn state_after(model: &Model, feature: &str) -> Result<Option<Model>, String> {
    let position = position(feature);
    let mut stated = Vec::new();
    for evaluation in &model.ir.design.evaluations {
        if serde_json::to_value(&evaluation.of).map_err(|error| error.to_string())? == position {
            stated.push(evaluation);
        }
    }
    let evaluation = match stated.as_slice() {
        [] => return Ok(None),
        [evaluation] if evaluation.configuration.is_none() => evaluation,
        _ => return Err("its result is stated per configuration".to_owned()),
    };
    if evaluation.status != EvaluationStatus::Current {
        return Err("its stored result is stale or failed".to_owned());
    }
    if evaluation.content.is_none() {
        return Ok(None);
    }
    let state = model
        .ir
        .evaluation_resolver()
        .resolve(&evaluation.id, &ResourceLimits::default())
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
        ir: ir.into(),
        fidelity: None,
        name,
        source_file: None,
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        merge_bodies: false,
        openscad: None,
        preview: None,
        linked_copies: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;

    fn model(evaluations: Value) -> Model {
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.design.evaluations = serde_json::from_value(evaluations).unwrap();
        Model {
            ir: ir.into(),
            fidelity: None,
            name: "part".to_owned(),
            source_file: None,
            assembly: None,
            source_step: None,
            configuration_geometry: Default::default(),
            merge_bodies: false,
            openscad: None,
            preview: None,
            linked_copies: Default::default(),
        }
    }

    fn evaluation(status: &str) -> Value {
        json!({"id": "test:part:evaluation#1", "scope": "test:part:definition#root", "status": status,
            "of": {"kind": "state", "value": {"kind": "after", "value": {
                "kind": "feature", "value": "test:part:feature#1"}}}})
    }

    #[test]
    fn only_a_stored_result_after_the_feature_is_read() {
        let mut start = evaluation("current");
        start["of"]["value"] = json!({"kind": "start", "value": "test:part:definition#root"});
        for evaluations in [json!([]), json!([start]), json!([evaluation("current")])] {
            assert!(
                matches!(
                    state_after(&model(evaluations), "test:part:feature#1"),
                    Ok(None)
                ),
                "no stored content is no result"
            );
        }
        let stale = model(json!([evaluation("stale")]));
        assert!(state_after(&stale, "test:part:feature#1")
            .err()
            .is_some_and(|why| why.contains("stale")));
    }

    #[test]
    fn a_stored_result_is_composed_from_its_delta() {
        let mut records = serde_json::to_value(cadmpeg_ir::document::Topology::default()).unwrap();
        records["bodies"] = json!([
            {"id": "test:part:body#solid", "kind": "solid"},
            {"id": "test:part:body#wire", "kind": "wire"}
        ]);
        let mut after = evaluation("current");
        after["content"] = json!({"base": {"kind": "empty"}, "delta": {
            "records": records, "removed": [], "names": [], "owners": {}, "members": {},
            "instance_bodies": [], "poses": []
        }});
        let state = state_after(&model(json!([after])), "test:part:feature#1")
            .unwrap()
            .unwrap();
        let bodies: Vec<&str> = state
            .ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.as_str())
            .collect();
        assert_eq!(bodies, ["test:part:body#solid"]);
    }
}
