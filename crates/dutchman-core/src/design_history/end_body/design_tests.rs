//! Ends at a surface body, read from whole synthetic designs built in code.

use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use crate::design_history::tests::{
    construction, cut, design_only, extrude, feature, feature_id, new_body, project, square_sketch,
    xyz, FIRST_TIMELINE,
};
use crate::Report;

const SCOPE: &str = "test:design:product-definition#1";
const SHEET: &str = "synthetic:cube:body#0";

/// The cube's records without all but its top face: one flat surface body at the height `z`.
fn sheet(ir: &CadIr, z: f64) -> Value {
    let mut records = serde_json::to_value(&ir.geometry).unwrap();
    let ids = |rows: &Value, key: &str| -> Vec<Value> {
        let rows = rows.as_array().unwrap().iter();
        rows.map(|row| row[key].clone()).collect()
    };
    let retain = |records: &mut Value, arena: &str, key: &str, held: &[Value]| {
        let rows = records[arena].as_array_mut().unwrap();
        rows.retain(|row| held.contains(&row[key]));
    };
    let top = records["surfaces"].as_array().unwrap().iter().find(|row| {
        let plane = &row["geometry"]["value"];
        plane["normal"]["z"] == 1.0
    });
    let top = top.unwrap()["id"].clone();
    retain(&mut records, "surfaces", "id", std::slice::from_ref(&top));
    retain(&mut records, "faces", "surface", &[top]);
    let faces = ids(&records["faces"], "id");
    retain(&mut records, "loops", "face", &faces);
    let loops = ids(&records["loops"], "id");
    retain(&mut records, "coedges", "owner_loop", &loops);
    let edges = ids(&records["coedges"], "edge");
    retain(&mut records, "edges", "id", &edges);
    records["bodies"][0]["kind"] = json!("sheet");
    // The neighboring faces are gone, so no edge has another use.
    for coedge in records["coedges"].as_array_mut().unwrap() {
        coedge["radial_next"] = coedge["id"].clone();
    }
    records["surfaces"][0]["geometry"]["value"]["origin"]["z"] = json!(z);
    for point in records["points"].as_array_mut().unwrap() {
        if point["position"]["z"] != 0.0 {
            point["position"]["z"] = json!(z);
        }
    }
    records
}

/// An extrusion of the square sketch that ends at the whole surface body.
fn to_sheet() -> Value {
    let pick =
        json!({"target": {"kind": "native"}, "resolved": [{"kind": "body", "value": SHEET}]});
    let span = json!({"kind": "between", "start": {"kind": "at_origin"},
        "end": {"kind": "to_geometry", "value": {"target": {"at": {"kind": "input"},
            "picks": {"kind": "named", "value": [pick]}}}}});
    extrude(1, Some(span), new_body())
}

/// The wire form of `features` in order, with the finished surface body at the height `z`.
fn design(features: Vec<Value>, z: f64) -> Value {
    let sketches = (1..=2).take(features.len());
    let sketches = sketches.map(|n| square_sketch(n, n)).collect();
    let ir = design_only(features, sketches, None);
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    wire["geometry"] = sheet(&ir, z);
    wire
}

/// Where the first extrusion of `wire` ends: its termination, or the reason it is refused.
fn end(wire: &Value) -> Result<Value, String> {
    let mut ir = crate::ir_wire::from_str(&wire.to_string()).unwrap();
    project(&mut ir, &mut Report::default()).unwrap();
    let wire = crate::ir_wire::to_value(&ir).unwrap();
    let rows = wire["model"]["features"].as_array().unwrap();
    let row = rows.iter().find(|row| row["id"] == feature_id(1)).unwrap();
    let operation = &row["definition"]["value"];
    if operation["kind"] == "native" {
        let reason = &operation["value"]["projection_reason"];
        return Err(reason.as_str().unwrap().to_owned());
    }
    Ok(operation["value"]["extent"]["side"]["termination"].clone())
}

/// The height of the plane that the first extrusion of `wire` ends at.
fn height(wire: &Value) -> Result<f64, String> {
    let end = end(wire)?;
    assert_eq!(end["kind"], "to_plane", "{end}");
    assert!(end.get("offset_side").is_none(), "{end}");
    Ok(end["plane"]["origin"]["z"].as_f64().unwrap())
}

#[test]
fn an_offset_without_its_side_from_a_surface_body_is_refused() {
    let length = |value: Value| json!({"kind": "length", "value": value});
    let literal = |value: f64| length(json!({"kind": "literal", "value": value}));
    let ends = |side: &str, stated: Option<Value>| {
        let mut wire = design(vec![feature(1, "Up", to_sheet())], 7.0);
        if let Some(stated) = stated {
            wire["design"]["features"][0]["definition"]["operation"]["value"]["native_options"] =
                json!({side: stated});
        }
        height(&wire)
    };
    assert_eq!(ends("f3d:Side1Offset", None), Ok(7.0));
    assert_eq!(ends("f3d:Side1Offset", Some(literal(0.0))), Ok(7.0));
    // The other side's offset says nothing about this end.
    assert_eq!(ends("f3d:Side2Offset", Some(literal(2.5))), Ok(7.0));
    let reason = ends("f3d:Side1Offset", Some(literal(2.5))).unwrap_err();
    assert!(reason.contains("which side"), "{reason}");
    let reason = ends(
        "f3d:Side1Offset",
        Some(json!({"kind": "text", "value": {"kind": "literal", "value": "?"}})),
    )
    .unwrap_err();
    assert!(reason.contains("not readable"), "{reason}");
}

/// A step that moves the bodies `picked` resolves to, 5 mm up.
fn shift(picked: Value) -> Value {
    json!({"kind": "transform_bodies", "value": {
        "bodies": {"at": {"kind": "input"}, "picks": picked}, "mode": {"kind": "move"},
        "transformation": {"steps": [{"kind": "point_to_point", "value": {
            "from": construction(xyz([0.0; 3])), "to": construction(xyz([0.0, 0.0, 5.0]))}}]},
        "native_options": {}, "source_settings": {}}})
}

/// A pick of the body `id`.
fn picked(id: &str) -> Value {
    json!({"kind": "named", "value": [
        {"target": {"kind": "native", "value": {}}, "resolved": [{"kind": "body", "value": id}]}]})
}

/// The stored state at `position` that holds `records`.
fn state(position: Value, records: &Value) -> Value {
    json!({"id": "test:design:evaluation#1", "scope": SCOPE, "status": "current",
        "of": {"kind": "state", "value": position},
        "content": {"base": {"kind": "empty"}, "delta": {"records": records, "removed": [],
            "names": [], "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}})
}

/// The extrusion to the surface body at 7 mm, which the next step moves up to 12 mm.
fn moved_later() -> (Value, Value) {
    let steps = vec![
        feature(1, "Up", to_sheet()),
        feature(2, "Shift", shift(picked(SHEET))),
    ];
    let before = design(steps.clone(), 7.0)["geometry"].clone();
    let start = state(json!({"kind": "start", "value": FIRST_TIMELINE}), &before);
    (design(steps, 12.0), start)
}

#[test]
fn an_end_at_a_surface_body_that_moves_later_reads_the_state_before_the_extrusion() {
    let (mut wire, start) = moved_later();
    wire["design"]["evaluations"] = json!([start]);
    assert_eq!(height(&wire), Ok(7.0));
}

#[test]
fn an_end_at_a_surface_body_that_moves_later_is_refused_without_a_current_state() {
    let (mut wire, start) = moved_later();
    let mut stale = start.clone();
    stale["status"] = json!("stale");
    let mut again = start.clone();
    again["id"] = json!("test:design:evaluation#2");
    for stored in [json!([]), json!([stale]), json!([start, again])] {
        wire["design"]["evaluations"] = stored;
        let reason = height(&wire).unwrap_err();
        assert!(reason.contains("later step \"Shift\""), "{reason}");
    }
}

#[test]
fn an_end_at_a_surface_body_that_no_later_step_changes_converts_without_a_state() {
    let copy = {
        let mut copy = shift(picked(SHEET));
        copy["value"]["mode"] = json!({"kind": "copy",
            "count": {"kind": "literal", "value": 1}});
        copy
    };
    for later in [extrude(2, None, new_body()), copy] {
        let steps = vec![feature(1, "Up", to_sheet()), feature(2, "Later", later)];
        assert_eq!(height(&design(steps, 7.0)), Ok(7.0));
    }
    // A cut that names no target may reach the surface body, unless the state right after the
    // extrusion already is the finished body.
    let steps = vec![
        feature(1, "Up", to_sheet()),
        feature(2, "Later", extrude(2, None, cut())),
    ];
    let mut wire = design(steps, 7.0);
    let reason = height(&wire).unwrap_err();
    assert!(reason.contains("later step \"Later\""), "{reason}");
    let after = json!({"kind": "after", "value": {"kind": "feature", "value": feature_id(1)}});
    wire["design"]["evaluations"] = json!([state(after, &wire["geometry"])]);
    assert_eq!(height(&wire), Ok(7.0));
}

#[test]
fn an_end_at_a_surface_body_of_another_component_needs_the_same_place() {
    for (rise, expected) in [(0.0, true), (5.0, false)] {
        let mut wire = design(vec![feature(1, "Up", to_sheet())], 7.0);
        let used = "test:model:occurrence#1";
        let mut holder = None;
        for definition in wire["model"]["product_definitions"].as_array_mut().unwrap() {
            if definition["id"] == SCOPE {
                definition["occurrences"] = json!([used]);
            } else if definition["bodies"] == json!([SHEET]) {
                holder = Some(definition["id"].clone());
            }
        }
        wire["model"]["occurrences"] = json!([{"id": used, "prototype": holder.unwrap(),
            "overrides": [], "transform":
                [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, rise]]}]);
        match height(&wire) {
            Ok(at) => assert!(expected && at == 7.0, "{at}"),
            Err(reason) => assert!(!expected && reason.contains("same place"), "{reason}"),
        }
    }
}

#[test]
fn an_end_at_a_part_of_a_surface_body_is_refused() {
    let mut up = to_sheet();
    up["value"]["span"]["end"]["value"]["target"]["picks"]["value"][0]["domain"] =
        json!({"kind": "containing", "value": xyz([1.0, 1.0, 7.0])});
    let reason = height(&design(vec![feature(1, "Up", up)], 7.0)).unwrap_err();
    assert!(reason.contains("only a part"), "{reason}");
}
