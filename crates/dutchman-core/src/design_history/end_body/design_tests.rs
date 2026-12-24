//! Ends at a surface body, read from whole synthetic designs built in code.

use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use crate::design_history::tests::{
    design_only, extrude, feature, feature_id, new_body, project, square_sketch,
};
use crate::Report;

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
    retain(&mut records, "surfaces", "id", &[top.clone()]);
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
