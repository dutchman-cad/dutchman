//! Component mirrors beside other steps, in synthetic timelines.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::super::tests::{
    blind, design_only, extrude, feature, feature_id, native, new_body, square_sketch,
};
use super::super::{
    after_possible_body, construction, ops, unresolved_body_free_reference, Plan, CODE_FEATURE,
};
use super::{brings_bodies, holders, needed, Holders};
use crate::Report;

const SEED: &str = "test:model:definition#seed";
const COPY: &str = "test:model:definition#copy";
const OTHER: &str = "test:model:definition#other";

/// A mirror of one component whose copy is the occurrence `test:model:occurrence#1`. The source
/// does not state the plane's position, only what was picked for it.
fn mirror() -> Value {
    json!({"kind": "mirror_components", "value": {
        "seeds": {"at": {"kind": "current"}, "picks": {"kind": "named", "value": [
            {"target": {"kind": "component"}, "context": {"kind": "occurrence", "value": [
                {"occurrence": {"kind": "occurrence", "value": "test:model:occurrence#0"}}]}}]}},
        "plane": {"inputs": [], "after": [], "resolved_in": {}},
        "results": [{"occurrence": "test:model:occurrence#1"}],
        "native_options": {}, "source_settings": {}}})
}

/// The same with a copy that is the original's component, turned.
fn turned() -> Value {
    let mut operation = mirror();
    operation["value"]["results"][0]["orientation"] =
        json!({"kind": "seed_axes", "value": {"reversed": "x"}});
    operation
}

fn place() -> Value {
    json!({"kind": "place", "value": {"occurrence": "test:model:occurrence#1", "constraints": [],
        "native_options": {}, "source_settings": {}}})
}

/// `ir` with the original, the copy as an occurrence of `prototype`, and their components.
fn placed(ir: &CadIr, prototype: &str) -> CadIr {
    let mut wire = crate::ir_wire::to_value(ir).unwrap();
    let rows: Vec<Value> = [SEED, prototype]
        .iter()
        .enumerate()
        .map(|(n, id)| {
            json!({"id": format!("test:model:occurrence#{n}"), "prototype": id, "overrides": [],
                "transform": [[1.0, 0.0, 0.0, 20.0 * n as f64], [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0]]})
        })
        .collect();
    let definitions = wire["model"]["product_definitions"].as_array_mut().unwrap();
    for id in [SEED, COPY, OTHER] {
        definitions.push(
            json!({"id": id, "storage": {"kind": "embedded"}, "bom_properties": {},
            "bodies": [], "occurrences": [], "instance_bodies": []}),
        );
    }
    let root = definitions
        .iter_mut()
        .find(|definition| definition["id"] == "test:design:product-definition#1")
        .unwrap();
    root["occurrences"] = rows.iter().map(|row| row["id"].clone()).collect();
    wire["model"]["occurrences"] = json!(rows);
    crate::ir_wire::from_str(&wire.to_string()).unwrap()
}

/// A design record alone: each step's component, if it states one, and its operation.
fn design(steps: &[(Option<&str>, Value)]) -> Value {
    let ids: Vec<String> = (1_u32..).take(steps.len()).map(feature_id).collect();
    let features: Vec<Value> = ids
        .iter()
        .zip(steps)
        .map(|(id, (component, operation))| {
            let mut row = json!({"id": id, "name": id, "definition": {"operation": operation}});
            if let Some(component) = component {
                row["component"] = json!(component);
            }
            row
        })
        .collect();
    let members: Vec<Value> = ids
        .iter()
        .map(|id| json!({"kind": "feature", "value": id}))
        .collect();
    json!({"scopes": [{"definition": "part", "roots": ["root"]}],
        "containers": [{"kind": "ordered", "value": {"id": "root", "kind": "timeline",
            "members": members}}],
        "features": features})
}

fn step(kind: &str) -> Value {
    json!({"kind": kind, "value": {}})
}

#[test]
fn only_an_opposite_hand_copy_brings_bodies() {
    assert!(brings_bodies(&mirror()));
    assert!(!brings_bodies(&turned()));
    assert!(!brings_bodies(&place()));
    // What the copies are is not stated, so they may be mirror images.
    assert!(brings_bodies(&step("mirror_components")));
}

#[test]
fn the_component_of_a_copy_is_read_from_its_occurrence() {
    let made = |operation: Value| design_only(vec![feature(1, "Mirror", operation)], vec![], None);
    let held =
        |component: &str| Holders::from([(feature_id(1), BTreeSet::from([component.to_owned()]))]);
    let ir = made(mirror());
    assert_eq!(holders(&placed(&ir, COPY)), held(COPY));
    // Without the occurrence, where the copy is stays unknown.
    assert!(holders(&ir).is_empty());
    assert!(holders(&placed(&made(turned()), SEED)).is_empty());
    assert!(holders(&placed(&made(place()), COPY)).is_empty());
}

#[test]
fn a_mirror_can_give_a_body_to_the_component_of_its_copy_only() {
    let after = |owner: Option<&str>, operation: Value, holders: &Holders| {
        let design = design(&[
            (owner, operation),
            (None, step("extrude")),
            (Some(COPY), step("extrude")),
            (Some(OTHER), step("extrude")),
        ]);
        let plan = Plan::new(&design).unwrap();
        after_possible_body(
            &plan.order.members,
            &plan.owners,
            &plan.features,
            &BTreeSet::new(),
            holders,
        )
    };
    let known = Holders::from([(feature_id(1), BTreeSet::from([COPY.to_owned()]))]);
    let copy_only = BTreeSet::from([feature_id(3)]);
    // The mirror is listed in the design, and says as much as a placement listed in the copy.
    assert_eq!(after(None, mirror(), &known), copy_only);
    assert_eq!(after(Some(COPY), place(), &Holders::new()), copy_only);
    // A copy that isn't located can be any component but the one that lists the step.
    assert_eq!(
        after(None, mirror(), &Holders::new()),
        BTreeSet::from([feature_id(3), feature_id(4)])
    );
}

#[test]
fn the_frame_mark_of_a_component_does_not_hide_its_copy() {
    let mut copies = super::Reached::default();
    let known = Holders::from([(feature_id(1), BTreeSet::from([COPY.to_owned()]))]);
    copies.add(&known, &feature_id(1), "Mirror", None);
    assert_eq!(copies.step(Some(COPY)), Some("Mirror"));
    assert_eq!(
        copies.step(Some(&format!("{COPY}/stored-frame"))),
        Some("Mirror")
    );
    assert_eq!(copies.step(Some(OTHER)), None);
    assert_eq!(copies.step(None), None);
}

#[test]
fn a_mirrored_copy_is_a_second_component_with_bodies() {
    let one = |operation: Value| {
        let design = design(&[(None, step("extrude")), (None, operation)]);
        ops::one_component_builds(&Plan::new(&design).unwrap())
    };
    assert!(!one(mirror()));
    assert!(one(turned()));
    assert!(one(step("extrude")));
}

/// A cut of the bodies that steps 1 and 2 made, after `between`. The bodies are of `component`.
fn cut_after(between: Value, component: Option<&str>, prototype: &str) -> Option<String> {
    let picks = [1, 2].map(|n| {
        json!({"target": {"kind": "entity", "value": {"kind": "generated",
            "value": {"kind": "body", "feature": feature_id(n)}}}})
    });
    let named = json!({"kind": "apply", "op": {"kind": "cut"}, "targets": {"kind": "selected",
        "at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}}});
    let block = |n: u32, boolean: Value| {
        let mut row = feature(
            n,
            &format!("Step {n}"),
            extrude(n, Some(blind(5.0)), boolean),
        );
        if let Some(component) = component {
            row["component"] = json!(component);
        }
        row
    };
    let ir = design_only(
        vec![
            block(1, new_body()),
            block(2, new_body()),
            feature(3, "Between", between),
            block(4, named),
        ],
        vec![
            square_sketch(1, 1),
            square_sketch(2, 2),
            square_sketch(4, 4),
        ],
        None,
    );
    let mut report = Report::default();
    super::super::project(&placed(&ir, prototype), &mut report).unwrap();
    report
        .losses()
        .iter()
        .find(|loss| loss.code.as_deref() == Some(CODE_FEATURE) && loss.subject == "Step 4")
        .map(|loss| loss.detail.clone())
}

#[test]
fn bodies_can_be_followed_past_a_mirror_except_in_its_copy() {
    let lost = |stop: Option<String>| {
        stop.is_some_and(|why| why.contains("can't be followed yet") && why.contains("Between"))
    };
    assert!(!lost(cut_after(mirror(), None, COPY)));
    assert!(lost(cut_after(native("test:unread"), None, COPY)));
    assert!(lost(cut_after(mirror(), Some(COPY), COPY)));
    assert!(!lost(cut_after(mirror(), Some(COPY), OTHER)));
}

#[test]
fn a_plane_that_is_not_resolved_does_not_stop_a_mirror() {
    let datum = json!({"id": feature_id(1), "name": "Plane 1", "definition": {"operation":
        {"kind": "unresolved", "value": {"family": "datum"}}}});
    let features = BTreeMap::from([(feature_id(1), &datum)]);
    let mut operation = mirror();
    operation["value"]["plane"]["inputs"] =
        json!([{"target": {"kind": "feature_result", "value": feature_id(1)}}]);
    assert!(unresolved_body_free_reference(&operation, &features).is_some());
    assert!(unresolved_body_free_reference(needed(&operation), &features).is_none());
    // Any other step needs all of its operands.
    operation["kind"] = json!("pattern");
    assert!(unresolved_body_free_reference(needed(&operation), &features).is_some());
}

#[test]
fn a_mirror_plane_on_construction_geometry_does_not_stop_a_mirror() {
    let copied = json!({"kind": "offset", "value": {"result": {"kind": "copy"}}});
    let refused = |operation: &str| {
        let mut user = mirror();
        user["kind"] = json!(operation);
        user["value"]["plane"]["inputs"] =
            json!([{"target": {"kind": "feature_result", "value": feature_id(1)}}]);
        let design = design(&[(None, copied.clone()), (None, user)]);
        let plan = Plan::new(&design).unwrap();
        let found = construction::find(&plan, &BTreeMap::new());
        assert_eq!(found.steps, BTreeSet::from([feature_id(1)]));
        found.refusals.contains_key(&feature_id(2))
    };
    assert!(!refused("mirror_components"));
    assert!(refused("pattern"));
}
