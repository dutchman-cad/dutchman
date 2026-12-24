use serde_json::{json, Value};

use super::super::tests::{
    blind, construction, design_only, extrude, feature, new_body, sketch_id, square_sketch,
    whole_sketch, xyz,
};
use super::super::CODE_FEATURE;
use crate::Report;

fn number(value: f64) -> Value {
    json!({"kind": "literal", "value": value})
}

/// The projected operation of a rib after `bodies` blocks, and why it was refused.
fn projected(bodies: u32, change: impl FnOnce(&mut Value)) -> (Value, String) {
    let mut rib = json!({"kind": "rib", "value": {
        "profile": whole_sketch(1),
        "thickness": {"kind": "symmetric", "value": number(3.0)},
        "growth": {"kind": "along", "value": construction(xyz([0.0, -1.0, 0.0]))},
        "extent": {"kind": "next"},
        "boolean": {"kind": "apply", "op": {"kind": "join"},
            "targets": {"kind": "selected", "at": {"kind": "input"}, "picks": {"kind": "unread"}}},
        "native_options": {}, "source_settings": {}}});
    change(&mut rib["value"]);
    let mut features: Vec<Value> = (1..=bodies)
        .map(|n| feature(n, "Block", extrude(n, Some(blind(5.0)), new_body())))
        .collect();
    features.push(feature(bodies + 1, "Rib", rib));
    for feature in &mut features {
        feature["suppressed"] = json!({"kind": "literal", "value": false});
    }
    let sketches = (1..=bodies).map(|n| square_sketch(n, n)).collect();
    let ir = design_only(features, sketches, None);
    let mut report = Report::default();
    super::super::project(&ir, &mut report).unwrap();
    let wire = crate::ir_wire::to_value(&ir).unwrap();
    let row = wire["model"]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Rib")
        .unwrap();
    let reason = report
        .losses()
        .iter()
        .find(|loss| loss.code.as_deref() == Some(CODE_FEATURE) && loss.subject == "Rib")
        .map(|loss| loss.detail.clone())
        .unwrap_or_default();
    (row["definition"]["value"].clone(), reason)
}

#[test]
fn a_rib_keeps_its_sketch_thickness_side_and_direction() {
    for (thickness, side) in [
        (json!({"kind": "symmetric", "value": number(3.0)}), "both"),
        (
            json!({"kind": "one_side", "value": {"value": number(3.0), "side": {"kind": "outside"}}}),
            "along",
        ),
        (
            json!({"kind": "one_side", "value": {"value": number(3.0), "side": {"kind": "inside"}}}),
            "against",
        ),
    ] {
        let (row, reason) = projected(1, |rib| rib["thickness"] = thickness);
        assert_eq!(reason, "");
        assert_eq!(row["kind"], "rib");
        assert_eq!(
            row["value"],
            json!({"sketch": sketch_id(1), "thickness": 3.0, "side": side,
                "direction": xyz([0.0, -1.0, 0.0]), "op": "join"})
        );
    }
}

#[test]
fn what_a_rib_does_not_state_or_solidcraft_cannot_build_is_refused_by_name() {
    type Change = fn(&mut Value);
    let cases: [(Change, &str); 11] = [
        (
            |rib| rib["profile"]["picks"] = json!({"kind": "unread"}),
            "the sketch of the rib was not read",
        ),
        (
            |rib| {
                rib.as_object_mut().unwrap().remove("thickness");
            },
            "the thickness of the rib was not read",
        ),
        (
            |rib| {
                rib["thickness"] = json!({"kind": "one_side", "value": {"value": number(3.0)}});
            },
            "the side of the sketch plane that the rib lies on was not read",
        ),
        (
            |rib| {
                rib.as_object_mut().unwrap().remove("growth");
            },
            "which side of its curves the rib fills was not read",
        ),
        (
            |rib| rib["growth"] = json!({"kind": "in_plane"}),
            "which side of its curves the rib fills was not read",
        ),
        (
            |rib| rib["growth"] = json!({"kind": "normal"}),
            "grows out of the plane of its sketch",
        ),
        (
            |rib| {
                rib["growth"] =
                    json!({"kind": "along", "value": construction(xyz([0.0, 0.0, 1.0]))});
            },
            "grows out of the plane of its sketch",
        ),
        (
            |rib| rib["extent"] = json!({"kind": "amount", "value": number(5.0)}),
            "ends before the next face",
        ),
        (
            |rib| rib["draft"] = number(0.05),
            "its draft angle is stated, but not which end",
        ),
        (
            |rib| {
                rib["draft"] = number(0.05);
                rib["thickness_at"] = json!("root");
            },
            "a rib with a draft angle is not supported yet",
        ),
        (
            |rib| rib["boolean"] = new_body(),
            "a rib that does not join the part",
        ),
    ];
    for (change, expected) in cases {
        let (row, reason) = projected(1, change);
        assert_eq!(row["kind"], "native", "{expected}");
        assert!(reason.contains(expected), "{expected}: {reason}");
    }
}

#[test]
fn an_unread_target_is_taken_only_where_one_body_exists() {
    let (row, reason) = projected(2, |_| {});
    assert_eq!(row["kind"], "native");
    assert!(
        reason.contains("does not prove that exactly one body exists"),
        "{reason}"
    );
}
