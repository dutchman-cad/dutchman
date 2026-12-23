//! Construction steps in a synthetic timeline: one nobody uses, one a later step needs, and
//! steps that can change a solid.

use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::super::tests::{
    blind, cut, design_only, extrude, feature, feature_id, native, new_body, square_sketch,
};
use super::super::{CODE_CONSTRUCTION_STEP, CODE_FEATURE};
use crate::{Report, Severity};

/// An offset of picked faces whose result is `result`.
fn offset(result: Value) -> Value {
    json!({"kind": "offset", "value": {
        "sets": [{"faces": {"at": {"kind": "input"}, "picks": {"kind": "unread"}},
            "distance": {"kind": "literal", "value": 2.0}}],
        "result": result, "native_options": {}, "source_settings": {}}})
}

fn copy() -> Value {
    offset(json!({"kind": "copy"}))
}

/// A native step whose reader states whether it makes a construction body only.
fn native_construction(stated: bool) -> Value {
    let mut operation = native("test:surface");
    operation["value"]["native_options"] = json!({"test:makes-construction-body":
        {"kind": "bool", "value": {"kind": "literal", "value": stated}}});
    operation
}

/// A block, then `middle`, then a pocket whose span is `span`.
fn part(middle: Vec<Value>, span: Value) -> CadIr {
    let mut features = vec![feature(
        1,
        "Block",
        extrude(1, Some(blind(5.0)), new_body()),
    )];
    features.extend(middle);
    features.push(feature(9, "Pocket", extrude(9, Some(span), cut())));
    design_only(
        features,
        vec![square_sketch(1, 1), square_sketch(9, 9)],
        None,
    )
}

/// The kind of each projected row by feature name, and the report.
fn projected(ir: &CadIr) -> (Vec<(String, String)>, Vec<Value>, Report) {
    let mut report = Report::default();
    let (rows, _) = super::super::project(ir, &mut report).unwrap();
    let rows = rows["features"].as_array().unwrap().clone();
    let kinds = rows
        .iter()
        .map(|row| {
            (
                row["name"].as_str().unwrap().to_owned(),
                row["definition"]["value"]["kind"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
            )
        })
        .collect();
    (kinds, rows, report)
}

fn kind_of<'a>(kinds: &'a [(String, String)], name: &str) -> &'a str {
    &kinds.iter().find(|(found, _)| found == name).unwrap().1
}

fn stops(report: &Report) -> Vec<(String, String)> {
    report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some(CODE_FEATURE))
        .map(|loss| (loss.subject.clone(), loss.detail.clone()))
        .collect()
}

fn notes(report: &Report) -> Vec<String> {
    report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some(CODE_CONSTRUCTION_STEP))
        .map(|loss| {
            assert_eq!(loss.severity, Severity::Info);
            loss.subject.clone()
        })
        .collect()
}

/// A span to the face the reader keeps as the native text `name`.
fn to_native_face(name: &str) -> Value {
    json!({"kind": "between", "start": {"kind": "at_origin"},
        "end": {"kind": "to_geometry", "value": {"target": {"at": {"kind": "input"},
            "picks": {"kind": "unread"}, "native": [name]}}}})
}

#[test]
fn a_construction_step_nobody_uses_is_left_out_and_the_history_goes_on() {
    for operation in [
        copy(),
        offset(json!({"kind": "copy", "solid": "sheet", "boolean": {"kind": "new_body"}})),
        offset(json!({"kind": "copy", "solid": "if_closed", "boolean": {"kind": "new_body"}})),
        native_construction(true),
    ] {
        let ir = part(vec![feature(2, "Surface", operation.clone())], blind(2.0));
        let (kinds, rows, report) = projected(&ir);
        assert!(stops(&report).is_empty(), "{operation}: {report:?}");
        assert_eq!(notes(&report), ["Surface"], "{operation}");
        assert_eq!(kind_of(&kinds, "Block"), "extrude");
        assert_eq!(kind_of(&kinds, "Pocket"), "extrude");
        let surface = rows.iter().find(|row| row["name"] == "Surface").unwrap();
        assert_eq!(surface["source_properties"]["construction_only"], "true");
    }
}

#[test]
fn a_step_that_can_change_a_solid_still_stops() {
    for operation in [
        native("test:surface"),
        native_construction(false),
        offset(json!({"kind": "copy", "solid": "if_closed"})),
        offset(json!({"kind": "copy", "boolean": {"kind": "apply", "op": {"kind": "join"}}})),
    ] {
        let ir = part(vec![feature(2, "Surface", operation.clone())], blind(2.0));
        let (_, _, report) = projected(&ir);
        assert!(notes(&report).is_empty(), "{operation}");
        assert_eq!(
            stops(&report).first().map(|stop| stop.0.as_str()),
            Some("Surface"),
            "{operation}"
        );
    }
}

/// An offset of the solid's own faces keeps its type. With faces that are not resolved, its row
/// says so, and the writer stops there.
#[test]
fn an_offset_of_unread_faces_is_handed_on_as_unresolved() {
    let ir = part(
        vec![feature(2, "Surface", offset(json!({"kind": "move"})))],
        blind(2.0),
    );
    let (kinds, rows, report) = projected(&ir);
    assert!(notes(&report).is_empty());
    assert_eq!(kind_of(&kinds, "Surface"), "move_face");
    let surface = rows.iter().find(|row| row["name"] == "Surface").unwrap();
    assert_eq!(
        surface["definition"]["value"]["value"]["faces"]["kind"],
        "unresolved"
    );
}

#[test]
fn a_native_step_after_a_construction_step_is_the_stop() {
    let ir = part(
        vec![
            feature(2, "Surface", copy()),
            feature(3, "Vendor step", native("test:vendor")),
        ],
        blind(2.0),
    );
    let (_, _, report) = projected(&ir);
    assert_eq!(notes(&report), ["Surface"]);
    let stops = stops(&report);
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0].0, "Vendor step");
}

#[test]
fn a_later_extent_that_names_the_step_is_the_stop() {
    // The feature's number is 2: a reader keeps it in decimal or in hexadecimal form.
    for name in [
        feature_id(2),
        "test:feature:2".to_owned(),
        "test:feature:0x2/proxy:0x7".to_owned(),
    ] {
        let ir = part(
            vec![
                feature(2, "Surface", copy()),
                feature(3, "Boss", extrude(1, Some(blind(3.0)), new_body())),
            ],
            to_native_face(&name),
        );
        let (kinds, _, report) = projected(&ir);
        assert_eq!(notes(&report), ["Surface"], "{name}");
        assert_eq!(kind_of(&kinds, "Boss"), "extrude", "{name}");
        let stops = stops(&report);
        assert_eq!(stops.len(), 1, "{name}: {stops:?}");
        assert_eq!(stops[0].0, "Pocket");
        assert!(
            stops[0]
                .1
                .contains("it uses the construction step \"Surface\""),
            "{stops:?}"
        );
    }
}

#[test]
fn another_record_number_is_not_a_use() {
    for name in ["test:feature:0x22/proxy:0x2", "other:feature:2"] {
        let ir = part(vec![feature(2, "Surface", copy())], to_native_face(name));
        let (_, _, report) = projected(&ir);
        assert!(
            stops(&report)
                .iter()
                .all(|(_, detail)| !detail.contains("construction step")),
            "{name}: {report:?}"
        );
    }
}

#[test]
fn a_plane_or_a_sketch_made_from_the_step_is_the_stop() {
    let mut plane = super::super::tests::datum(
        3,
        "Plane",
        "plane",
        super::super::tests::construction(json!({
            "origin": {"x": 0.0, "y": 0.0, "z": 4.0}, "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
            "x_axis": {"x": 1.0, "y": 0.0, "z": 0.0}})),
    );
    plane["definition"]["operation"]["value"]["native_options"] = json!({
        "test:plane-first-parent-object":
            {"kind": "integer", "value": {"kind": "literal", "value": 2}}});
    let ir = part(vec![feature(2, "Surface", copy()), plane], blind(2.0));
    let (_, _, report) = projected(&ir);
    let found = stops(&report);
    assert_eq!(found[0].0, "Plane");
    assert!(found[0].1.contains("construction step \"Surface\""));

    let mut wire =
        crate::ir_wire::to_value(&part(vec![feature(2, "Surface", copy())], blind(2.0))).unwrap();
    // The sketch of the pocket keeps the surface as the record it was drawn on.
    let sketch = wire["design"]["sketches"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["owner"] == feature_id(9))
        .unwrap();
    sketch["native_options"] = json!({"test:support-object":
        {"kind": "integer", "value": {"kind": "literal", "value": 2}}});
    let ir = crate::ir_wire::from_value(wire).unwrap();
    let (_, _, report) = projected(&ir);
    let found = stops(&report);
    assert_eq!(found[0].0, "Pocket");
    assert!(found[0].1.contains("construction step \"Surface\""));
}

#[test]
fn a_chain_of_construction_steps_is_left_out_together() {
    let mut second = copy();
    second["value"]["sets"][0]["faces"]["native"] = json!(["test:feature:0x2/proxy:0x7"]);
    let ir = part(
        vec![
            feature(2, "First surface", copy()),
            feature(3, "Second surface", second),
        ],
        blind(2.0),
    );
    let (_, _, report) = projected(&ir);
    assert!(stops(&report).is_empty(), "{report:?}");
    assert_eq!(notes(&report), ["First surface", "Second surface"]);
}

#[test]
fn a_suppressed_step_does_not_need_the_construction_step() {
    let mut boss = feature(
        3,
        "Boss",
        extrude(1, Some(to_native_face("test:feature:2")), cut()),
    );
    boss["suppressed"] = json!({"kind": "literal", "value": true});
    let ir = part(vec![feature(2, "Surface", copy()), boss], blind(2.0));
    let (kinds, _, report) = projected(&ir);
    assert_eq!(notes(&report), ["Surface"]);
    assert_eq!(kind_of(&kinds, "Pocket"), "extrude");
    assert!(stops(&report)
        .iter()
        .all(|(_, detail)| !detail.contains("construction step")));
}

#[test]
fn a_construction_step_before_the_first_solid_makes_no_earlier_body() {
    let mut join = extrude(1, Some(blind(5.0)), new_body());
    join["value"]["output"]["boolean"] = json!({"kind": "apply", "op": {"kind": "join"},
        "targets": {"kind": "selected", "at": {"kind": "input"}, "picks": {"kind": "unread"}}});
    for (first, op) in [(copy(), Some("new_body")), (native("test:vendor"), None)] {
        let ir = design_only(
            vec![
                feature(2, "First", first),
                feature(3, "Block", join.clone()),
            ],
            vec![square_sketch(1, 3)],
            None,
        );
        let (_, rows, _) = projected(&ir);
        let block = rows.iter().find(|row| row["name"] == "Block").unwrap();
        assert_eq!(block["definition"]["value"]["value"]["op"].as_str(), op);
    }
}

/// A mirror across the plane X = 0 of the steps `seeds`.
fn mirror(seeds: &[u32]) -> Value {
    let picks: Vec<Value> = seeds
        .iter()
        .map(|n| json!({"target": {"kind": "feature_result", "value": feature_id(*n)}}))
        .collect();
    json!({"kind": "pattern", "value": {
        "seeds": {"kind": "features", "features": {"at": {"kind": "input"},
            "picks": {"kind": "named", "value": picks}}},
        "instances": {"kind": "implicit", "value": []},
        "layout": {"kind": "mirror", "value": {"plane": super::super::tests::construction(json!({
            "origin": {"x": 0.0, "y": 0.0, "z": 0.0},
            "normal": {"x": 1.0, "y": 0.0, "z": 0.0},
            "x_axis": {"x": 0.0, "y": 1.0, "z": 0.0}}))}},
        "native_options": {}, "source_settings": {}}})
}

#[test]
fn a_mirror_of_construction_steps_only_is_left_out_with_them() {
    let ir = part(
        vec![
            feature(2, "Surface", copy()),
            feature(3, "Mirrored surface", mirror(&[2])),
            feature(4, "Mirrored again", mirror(&[2, 3])),
        ],
        blind(2.0),
    );
    let (kinds, _, report) = projected(&ir);
    assert!(stops(&report).is_empty(), "{report:?}");
    assert_eq!(
        notes(&report),
        ["Surface", "Mirrored surface", "Mirrored again"]
    );
    assert_eq!(kind_of(&kinds, "Pocket"), "extrude");
}

#[test]
fn a_mirror_of_a_surface_and_a_solid_step_is_the_stop() {
    let ir = part(
        vec![
            feature(2, "Surface", copy()),
            feature(3, "Mirror", mirror(&[1, 2])),
        ],
        blind(2.0),
    );
    let (_, _, report) = projected(&ir);
    assert_eq!(notes(&report), ["Surface"]);
    let stops = stops(&report);
    assert_eq!(stops[0].0, "Mirror");
    assert!(
        stops[0].1.contains("construction step \"Surface\""),
        "{stops:?}"
    );
}
