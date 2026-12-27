//! Tests of `FreeCAD`'s base feature, on synthetic CADIR built in code.

use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::{is_base_copy, selection, source_name};
use crate::design_history::tests::{
    blind, cut, design_only, extrude, feature, feature_id, square_sketch,
};
use crate::Report;

const SCOPE: &str = "test:design:product-definition#1";
const BASE: &str = "fcstd:design:feature#1";
const BODY: &str = "synthetic:cube:body#0";

fn copy_of(source: Value) -> Value {
    json!({"kind": "extract", "value": {"source": {"at": {"kind": "current"}, "picks": source},
        "native_options": {}, "source_settings": {}}})
}

/// A Body that starts with a base feature and, where `cut_after`, cuts it. The document ends
/// at the last step with the cube; `stored` keeps the base feature's own, other, solid.
fn body(cut_after: bool, stored: bool) -> CadIr {
    let mut features = vec![feature(1, "Copy", copy_of(json!({"kind": "unread"})))];
    let mut sketches = Vec::new();
    if cut_after {
        features.push(feature(2, "Pocket", extrude(2, Some(blind(2.0)), cut())));
        sketches.push(square_sketch(2, 2));
    }
    let ir = design_only(features, sketches, None);
    let earlier: Value = serde_json::from_str(
        &serde_json::to_string(&ir.geometry)
            .unwrap()
            .replace("synthetic:cube:", "synthetic:earlier:"),
    )
    .unwrap();
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    let tip = if cut_after {
        feature_id(2)
    } else {
        feature_id(1)
    };
    wire["design"]["scopes"][0]["current"] = json!([{
        "at": {"kind": "after", "value": {"kind": "feature", "value": tip}},
        "bodies": [BODY], "poses": [], "status": "current"}]);
    if stored {
        wire["design"]["evaluations"] = json!([{
            "id": "test:design:evaluation#1", "scope": SCOPE, "status": "current",
            "of": {"kind": "state", "value": {"kind": "after",
                "value": {"kind": "feature", "value": feature_id(1)}}},
            "content": {"base": {"kind": "empty"}, "delta": {"records": earlier,
                "removed": [], "names": [], "owners": {}, "members": {},
                "instance_bodies": [], "poses": []}}
        }]);
    }
    let text = wire.to_string().replace(&feature_id(1), BASE);
    crate::ir_wire::from_str(&text).unwrap()
}

/// The base feature's operation as projected, and what the report says.
fn projected(ir: &CadIr) -> (Value, String) {
    let mut report = Report::default();
    let (rows, _) = crate::design_history::project(ir, &mut report).unwrap();
    let row = rows["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == BASE)
        .unwrap();
    let said = report
        .losses()
        .iter()
        .map(|loss| loss.detail.clone())
        .collect::<Vec<_>>()
        .join("\n");
    (row["definition"]["value"].clone(), said)
}

#[test]
fn a_body_that_starts_with_a_copy_keeps_its_base_as_a_solid() {
    for cut_after in [false, true] {
        let (operation, said) = projected(&body(cut_after, cut_after));
        assert_eq!(operation["kind"], "base_feature", "{said}");
        assert_eq!(
            operation["value"]["bodies"]["value"]["bodies"],
            json!([BODY])
        );
        assert!(said.contains("came over as a solid"), "{said}");
    }
}

#[test]
fn a_copy_with_later_steps_and_no_stored_shape_is_refused() {
    let (operation, said) = projected(&body(true, false));
    assert_ne!(operation["kind"], "base_feature");
    assert!(said.contains("keeps no shape"), "{said}");
}

#[test]
fn a_refinement_and_a_reversal_are_not_base_copies() {
    let row =
        |id: &str, operation: Value| json!({"id": id, "definition": {"operation": operation}});
    let copy = copy_of(json!({"kind": "unread"}));
    assert!(is_base_copy(&row(BASE, copy.clone())));
    assert!(!is_base_copy(&row("f3d:design:feature#1", copy.clone())));
    let mut refined = row(BASE, copy.clone());
    refined["definition"]["refine"] = json!(true);
    assert!(!is_base_copy(&refined));
    let mut reversed = copy;
    reversed["value"]["reversed"] = json!(true);
    assert!(!is_base_copy(&row(BASE, reversed)));
}

#[test]
fn a_copy_of_another_body_reads_no_other_timeline() {
    let body = |id: &str, member: &str| {
        json!({"kind": "ordered", "value": {"id": id, "kind": "body",
            "members": [{"kind": "feature", "value": member}]}})
    };
    let copy = copy_of(json!({"kind": "named",
        "value": [{"target": {"kind": "feature_result", "value": "source"}}]}));
    let mut design = json!({"scopes": [{"roots": ["a", "b"]}],
        "containers": [body("a", "source"), body("b", BASE)],
        "features": [
            {"id": "source", "definition": {"operation": {"kind": "extrude", "value": {}}}},
            {"id": BASE, "definition": {"operation": copy}}]});
    // Whether the copy is refused for reading the first timeline.
    let reads_it = |design: &Value| {
        let order = crate::design_history::timeline::order(design).unwrap();
        assert!(!order.refusals.contains_key("source"));
        order
            .refusals
            .get(BASE)
            .is_some_and(|why| why.contains("another root's result"))
    };
    assert!(!reads_it(&design));
    // Any other copy of another timeline's result is still a dependency between them.
    design["features"][1]["definition"]["operation"]["value"]["reversed"] = json!(true);
    assert!(reads_it(&design));
}

#[test]
fn later_steps_need_one_stored_solid() {
    assert!(selection(false, 2, &[BODY])
        .unwrap_err()
        .contains("2 solids"));
    assert!(selection(true, 0, &[]).is_err());
    assert_eq!(selection(false, 1, &[]).unwrap()["kind"], "unresolved");
    let design = json!({"features": [], "containers": [
        {"kind": "ordered", "value": {"id": "a", "name": "Bracket"}}]});
    let copy = json!({"definition": {"operation": copy_of(json!({"kind": "named",
        "value": [{"target": {"kind": "container_result", "value": "a"}}]}))}});
    assert_eq!(source_name(&design, &copy), Some("Bracket"));
}
