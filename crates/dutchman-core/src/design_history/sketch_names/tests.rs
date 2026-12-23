//! Features that name a sketch by something other than its own id, or one that cannot be read.
//! Every design is built in code and read through the public projection.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::super::tests::{
    blind, cut, design_only, extrude, feature, feature_id, new_body, revolve, sketch_id,
    square_sketch, two_scopes,
};
use crate::Report;

/// A sketch step that states the sketch `id`.
fn step(n: u32, name: &str, id: &str) -> Value {
    feature(n, name, json!({"kind": "sketch", "value": id}))
}

/// An extrude of the whole sketch `id`.
fn extrude_of(id: &str, length: f64, boolean: Value) -> Value {
    let mut operation = extrude(1, Some(blind(length)), boolean);
    operation["value"]["profile"]["picks"]["value"][0]["target"]["value"] = json!(id);
    operation
}

/// The written rows, and how many features have no row of their own kind.
fn read(ir: &CadIr) -> (Value, usize) {
    let (rows, written) = super::super::project(ir, &mut Report::default()).unwrap();
    (rows, written.unprojected)
}

/// [`read`] with every text `from` in the design replaced by `to`, for spellings the typed
/// records need not accept.
fn read_renamed(ir: &CadIr, from: &str, to: &str) -> (Value, usize) {
    let design = serde_json::to_string(&ir.design)
        .unwrap()
        .replace(&json!(from).to_string(), &json!(to).to_string());
    let design = serde_json::from_str(&design).unwrap();
    let (rows, written) =
        super::super::project_design(ir, &design, &mut Report::default()).unwrap();
    (rows, written.unprojected)
}

fn operation<'a>(rows: &'a Value, name: &str) -> &'a Value {
    let row = rows["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .unwrap();
    &row["definition"]["value"]
}

/// Why a feature was refused.
fn refusal(rows: &Value, name: &str) -> String {
    let operation = operation(rows, name);
    assert_eq!(operation["kind"], "native", "{operation}");
    operation["value"]["projection_reason"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The sketch an extrude takes whole.
fn extruded<'a>(rows: &'a Value, name: &str) -> &'a Value {
    let operation = operation(rows, name);
    assert_eq!(operation["kind"], "extrude", "{operation}");
    let profile = &operation["value"]["profile"]["value"];
    assert_eq!(profile["kind"], "sketch", "{profile}");
    &profile["value"]
}

#[test]
fn a_sketch_named_with_its_document_is_the_one_named_without() {
    let qualified = "test:lid@design:sketch#1";
    let ir = design_only(
        vec![
            step(1, "Outline", qualified),
            feature(2, "Plate", extrude_of(qualified, 7.0, new_body())),
        ],
        vec![square_sketch(1, 1)],
        None,
    );
    let (rows, unprojected) = read(&ir);
    assert_eq!(unprojected, 0);
    assert_eq!(extruded(&rows, "Plate"), &json!(sketch_id(1)));
    assert_eq!(
        operation(&rows, "Outline")["value"]["sketch"],
        json!({"kind": "planar", "sketch": sketch_id(1)})
    );
}

#[test]
fn a_sketch_of_another_document_is_never_taken_for_this_one() {
    let (mut sketch, mut entities) = square_sketch(1, 1);
    sketch["id"] = json!("test:lid@design:sketch#1");
    for entity in &mut entities {
        entity["sketch"] = sketch["id"].clone();
    }
    let ir = design_only(
        vec![
            step(1, "Outline", "test:lid@design:sketch#1"),
            feature(
                2,
                "Plate",
                extrude_of("test:base@design:sketch#1", 7.0, cut()),
            ),
        ],
        vec![(sketch, entities)],
        None,
    );
    let (rows, unprojected) = read(&ir);
    assert_eq!(unprojected, 1);
    let reason = refusal(&rows, "Plate");
    assert!(reason.contains("is in another part"), "{reason}");
}

#[test]
fn a_sketch_named_by_its_step_is_the_sketch_the_step_draws() {
    let ir = design_only(
        vec![
            step(1, "Outline", &sketch_id(1)),
            feature(2, "Plate", extrude_of(&sketch_id(9), 7.0, new_body())),
        ],
        vec![square_sketch(1, 1)],
        None,
    );
    let (rows, unprojected) = read_renamed(&ir, &sketch_id(9), &feature_id(1));
    assert_eq!(unprojected, 0);
    assert_eq!(extruded(&rows, "Plate"), &json!(sketch_id(1)));
}

#[test]
fn a_step_that_states_another_id_still_has_the_sketch_it_owns() {
    let ir = design_only(
        vec![
            step(1, "Outline", &sketch_id(8)),
            feature(2, "Plate", extrude_of(&sketch_id(8), 7.0, new_body())),
        ],
        vec![square_sketch(1, 1)],
        None,
    );
    let (rows, unprojected) = read(&ir);
    assert_eq!(unprojected, 0);
    assert_eq!(rows["features"].as_array().unwrap().len(), 2);
    assert_eq!(extruded(&rows, "Plate"), &json!(sketch_id(1)));
}

#[test]
fn a_step_that_owns_two_sketches_does_not_say_which_it_states() {
    let ir = design_only(
        vec![
            step(1, "Outline", &sketch_id(8)),
            feature(2, "Plate", extrude_of(&sketch_id(8), 7.0, cut())),
        ],
        vec![square_sketch(1, 1), square_sketch(2, 1)],
        None,
    );
    let (rows, _) = read(&ir);
    let reason = refusal(&rows, "Plate");
    assert!(reason.contains("not available"), "{reason}");
}

#[test]
fn a_step_that_binds_a_3d_sketch_as_a_planar_one_keeps_its_3d_sketch() {
    let space = "test:design:spatial-sketch#1";
    let ir = design_only(vec![step(1, "Rail", &sketch_id(9))], vec![], None);
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    wire["design"]["spatial_sketches"] = json!([{
        "id": space, "owner": feature_id(1), "solve": {"status": "current"},
        "native_options": {}, "source_settings": {}}]);
    let ir = crate::ir_wire::from_value(wire).unwrap();
    let (rows, unprojected) = read_renamed(&ir, &sketch_id(9), space);
    assert_eq!(unprojected, 0);
    assert_eq!(
        operation(&rows, "Rail"),
        &json!({"kind": "spatial_sketch", "value": {"sketch": space}})
    );
}

#[test]
fn a_sketch_step_that_cannot_be_read_does_not_stop_the_later_steps() {
    let ir = design_only(
        vec![
            feature(1, "Plate", extrude(1, Some(blind(7.0)), new_body())),
            step(2, "Rim outline", &sketch_id(9)),
            feature(3, "Post", extrude(3, Some(blind(12.0)), new_body())),
        ],
        vec![square_sketch(1, 1), square_sketch(3, 3)],
        None,
    );
    let (rows, unprojected) = read(&ir);
    assert_eq!(unprojected, 0);
    let binding = &operation(&rows, "Rim outline")["value"]["sketch"];
    assert_eq!(binding["kind"], "unresolved");
    let reason = binding["reason"].as_str().unwrap();
    // The visible name, not the internal id.
    assert!(reason.contains("\"Rim outline\""), "{reason}");
    assert!(!reason.contains(&sketch_id(9)), "{reason}");
    assert!(reason.contains("plane and curves"), "{reason}");
    assert_eq!(extruded(&rows, "Post"), &json!(sketch_id(3)));
}

#[test]
fn a_sketch_with_curves_and_no_plane_says_so() {
    let (_, entities) = square_sketch(9, 1);
    let ir = design_only(
        vec![
            step(1, "Rim outline", &sketch_id(9)),
            feature(2, "Rim", extrude_of(&sketch_id(9), 2.0, cut())),
        ],
        vec![],
        None,
    );
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    wire["design"]["sketch_entities"] = json!(entities);
    let ir = crate::ir_wire::from_value(wire).unwrap();
    let reason = refusal(&read(&ir).0, "Rim");
    assert!(
        reason.contains("\"Rim outline\" is in the design, but reading its plane is"),
        "{reason}"
    );
}

#[test]
fn a_sketch_the_design_never_mentions_is_not_in_the_design() {
    let missing = sketch_id(9);
    let ir = design_only(
        vec![
            feature(1, "Post", extrude_of(&missing, 4.0, new_body())),
            feature(2, "Notch", extrude_of(&missing, 4.0, cut())),
        ],
        vec![],
        None,
    );
    let (rows, unprojected) = read(&ir);
    // The new body keeps its recipe, so its stored result can still stand in. The cut has none.
    assert_eq!(unprojected, 1);
    let profile = &operation(&rows, "Post")["value"]["profile"]["value"];
    assert_eq!(profile["kind"], "sketch");
    assert_eq!(profile["value"], json!(missing));
    let expected = format!("the sketch {missing} is not in the design");
    assert!(profile["reason"].as_str().unwrap().contains(&expected));
    let reason = refusal(&rows, "Notch");
    assert!(reason.contains(&expected), "{reason}");
}

#[test]
fn a_sketch_kept_with_stored_bodies_can_be_extruded_later() {
    let stored = json!({"kind": "stored", "value": {"bodies": [], "tessellations": [],
        "origin": {"kind": "base"}, "native_options": {}, "source_settings": {}}});
    let ir = design_only(
        vec![
            feature(1, "Imported", stored),
            feature(2, "Plate", extrude(1, Some(blind(7.0)), new_body())),
        ],
        vec![square_sketch(1, 1)],
        None,
    );
    let (rows, _) = read(&ir);
    assert_eq!(extruded(&rows, "Plate"), &json!(sketch_id(1)));
    // The sketch gets no timeline step the design does not state.
    assert_eq!(rows["features"].as_array().unwrap().len(), 2);
    assert_eq!(rows["sketches"][0]["id"], json!(sketch_id(1)));
    assert_eq!(rows["features"][1]["dependencies"], json!([feature_id(1)]));
}

#[test]
fn a_sketch_outside_the_timeline_is_refused_by_name() {
    let ir = design_only(
        vec![
            feature(1, "Plate", extrude(3, Some(blind(7.0)), new_body())),
            step(3, "Scratch", &sketch_id(3)),
        ],
        vec![square_sketch(3, 3)],
        None,
    );
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    wire["design"]["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .retain(|member| member["value"] != feature_id(3));
    let ir = crate::ir_wire::from_value(wire).unwrap();
    let reason = refusal(&read(&ir).0, "Plate");
    assert!(reason.contains("outside the timeline"), "{reason}");
    assert!(reason.contains("\"Scratch\""), "{reason}");
}

#[test]
fn a_sketch_of_an_inserted_design_is_in_another_part() {
    let insert = json!({"kind": "stored", "value": {"bodies": [], "tessellations": [],
        "origin": {"kind": "base"}, "native_options": {}, "source_settings": {}}});
    let ir = two_scopes(
        vec![
            feature(1, "Insert", insert),
            feature(2, "Plate", extrude(3, Some(blind(7.0)), new_body())),
            step(3, "Lid outline", &sketch_id(3)),
        ],
        vec![square_sketch(3, 3)],
        &[3],
    );
    let mut design = serde_json::to_value(&ir.design).unwrap();
    let insert = design["features"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["id"] == feature_id(1))
        .unwrap();
    insert["definition"]["operation"]["value"]["origin"] = json!({"kind": "linked",
        "document": {"definition": "test:design:product-definition#2"}});
    let (rows, _) = super::super::project_design(&ir, &design, &mut Report::default()).unwrap();
    let reason = refusal(&rows, "Plate");
    assert!(
        reason.contains("\"Lid outline\", which is in another part"),
        "{reason}"
    );
}

#[test]
fn a_solved_revolve_axis_does_not_need_the_curve_it_came_from() {
    let turn = |curve: &str| {
        let mut turn = revolve(1, blind(1.25));
        turn["value"]["axis"]["inputs"] = json!([{
            "role": {"subject": "whole", "relation": {"kind": "coincident"}},
            "reference": {"kind": "picks", "value": {"at": {"kind": "input"},
                "picks": {"kind": "named", "value": [
                    {"target": {"kind": "sketch_entity", "value": curve}}]}}}}]);
        design_only(
            vec![feature(1, "Ring", turn)],
            vec![square_sketch(1, 1)],
            None,
        )
    };
    let axis = |ir: &CadIr| {
        let (rows, unprojected) = read(ir);
        assert_eq!(unprojected, 0);
        operation(&rows, "Ring")["value"]["construction"]["value"]["axis"].clone()
    };
    let held = axis(&turn("test:design:sketch-entity#13"));
    assert_eq!(held["reference"]["value"]["sketch"], json!(sketch_id(1)));
    let stale = axis(&turn("test:design:sketch-entity#99"));
    assert!(stale.get("reference").is_none());
    assert_eq!(stale["origin"], held["origin"]);
    assert_eq!(stale["direction"], held["direction"]);
}
