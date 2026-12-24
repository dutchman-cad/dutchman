//! Synthetic cache identities deliberately differ from the component's model identities.
use super::*;
use serde_json::{json, Value};

const SCOPE: &str = "test:products:product-definition#1";
const ROOT: &str = "test:layout:container#1";
const FEATURE: &str = "test:design:feature#1";

fn fixture() -> Design {
    let scope = serde_json::from_value(json!({
        "definition": SCOPE, "roots": [ROOT], "active_arrangements": [],
        "occurrences": {}, "current": [], "unproduced": []
    }))
    .unwrap();
    let mut source = Design::default();
    source.scopes.push(scope);
    let positions = [
        json!({"kind":"state","value":{"kind":"start","value":ROOT}}),
        json!({"kind":"state","value":{"kind":"after","value":{"kind":"feature","value":FEATURE}}}),
        json!({"kind":"tool","value":FEATURE}),
        json!({"kind":"state","value":{"kind":"after","value":{"kind":"container","value":ROOT}}}),
    ];
    let geometry =
        serde_json::to_value(cadmpeg_ir::examples::unit_cube().unwrap().geometry).unwrap();
    let mut empty = geometry.clone();
    for arena in empty.as_object_mut().unwrap().values_mut() {
        *arena = json!([]);
    }
    for (index, position) in positions.into_iter().enumerate() {
        let base = if index == 0 {
            json!({"kind":"empty"})
        } else {
            json!({"kind":"evaluation","value":"cache:design:evaluation#1"})
        };
        let records = if index == 0 {
            geometry.clone()
        } else {
            empty.clone()
        };
        let evaluation = json!({
            "id": format!("cache:design:evaluation#{}", index + 1),
            "scope": SCOPE, "status": "current", "of": position,
            "content":{"base":base,"delta":{"records":records,"removed":[],
                "names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}
        });
        source
            .evaluations
            .push(serde_json::from_value(evaluation).unwrap());
    }
    let mut unrelated = serde_json::to_value(&source.evaluations[0]).unwrap();
    unrelated["id"] = json!("other:design:evaluation#1");
    unrelated["scope"] = json!("test:products:product-definition#2");
    unrelated["of"]["value"]["value"] = json!("test:layout:container#2");
    source
        .evaluations
        .push(serde_json::from_value(unrelated).unwrap());
    source
}

#[test]
fn inferred_profile_retains_scope_cohorts_by_every_supported_reference() {
    let source = fixture();
    for kept in [SCOPE, ROOT, FEATURE, "cache:design:evaluation#2"] {
        let selected = design(&source, &|id| id == kept);
        assert_eq!(selected.evaluations.len(), 4, "{kept}");
        assert_eq!(
            serde_json::to_value(&selected.evaluations).unwrap(),
            serde_json::to_value(&source.evaluations[..4]).unwrap()
        );
    }
    assert!(design(&source, &|_| false).evaluations.is_empty());
    assert_eq!(design(&source, &|_| true).evaluations.len(), 5);
    // Each position form must independently anchor its cohort, even without a scope row.
    for anchor in 0..4 {
        let mut source = fixture();
        source.scopes.clear();
        for (index, evaluation) in source.evaluations.iter_mut().enumerate() {
            if index != anchor {
                evaluation.of = serde_json::from_value(json!({
                    "kind":"tool","value":"test:design:feature#99"
                }))
                .unwrap();
            }
        }
        let kept = if anchor == 0 || anchor == 3 {
            ROOT
        } else {
            FEATURE
        };
        assert_eq!(design(&source, &|id| id == kept).evaluations.len(), 4);
    }
}

#[test]
fn inferred_profile_retained_cache_bases_resolve_and_survive_both_snapshot_paths() {
    let source = fixture();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.design = design(&source, &|id| id == SCOPE || id == FEATURE);
    ir.fragment = true;
    let state = ir
        .resolved_evaluation_state(
            &ir.design.evaluations[1].id,
            &cadmpeg_core::decode::ResourceLimits::default(),
        )
        .unwrap();
    assert!(!state.records().bodies.is_empty());
    let value = crate::ir_wire::to_value(&ir).unwrap();
    let text: Value = serde_json::from_str(&crate::ir_wire::to_string(&ir).unwrap()).unwrap();
    let expected = serde_json::to_value(&ir.design.evaluations).unwrap();
    assert_eq!(value["design"]["evaluations"], expected);
    assert_eq!(text["design"]["evaluations"], expected);
}

#[test]
fn a_design_without_its_evaluations_says_which_they_are() {
    let source = fixture();
    let keep = |id: &str| id == FEATURE;
    let whole = design(&source, &keep);
    let (mut beside, stated) = super::design_without_evaluations(&source, &keep);
    assert!(beside.evaluations.is_empty());
    assert_eq!(stated, [0, 1, 2, 3]);
    beside.evaluations = super::evaluations(&source, &stated);
    assert_eq!(
        serde_json::to_value(&beside).unwrap(),
        serde_json::to_value(&whole).unwrap()
    );
}
