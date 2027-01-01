//! Synthetic boxes only, built from cadmpeg's public unit-cube example in memory.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::{json, Value};

pub const A: &str = "f3d:model:component#box";
pub const B: &str = "f3d:model:component#plate";
pub const ROOT: &str = "synthetic:consumed:definition#file";
pub const BOX: &str = "synthetic:consumed:body#0";

pub fn wire() -> Value {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut wire = serde_json::to_value(&cube).unwrap();
    let original = wire["geometry"]["bodies"][0]["id"].clone();
    let mut box_shape: Value = serde_json::from_str(
        &serde_json::to_string(&cube.geometry)
            .unwrap()
            .replace("synthetic:cube:", "synthetic:consumed:"),
    )
    .unwrap();
    box_shape["bodies"][0]["name"] = json!("Box");
    // A thin box, overlapping the box tool at the same origin. The final geometry is
    // stored independently; no geometry or ownership is inferred from this placement.
    wire["geometry"]["bodies"][0]["transform"] = json!([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.25, 0.0]
    ]);
    wire["geometry"]["bodies"][0]["name"] = json!("Plate result");
    wire["source"] = json!({"identity":{"kind":"unclassified","format":"f3d"},"attributes":{}});
    let placed = |n, definition| {
        json!({"id": format!("synthetic:consumed:occurrence#{n}"),
        "prototype": definition, "overrides": [],
        "transform": [[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0]]})
    };
    let occurrences = json!([placed(1, A), placed(2, B)]);
    wire["model"]["product_definitions"] = json!([
        {"id": ROOT, "storage":{"kind":"file","document":{}}, "bodies":[],
            "occurrences": [occurrences[0]["id"], occurrences[1]["id"]],
            "instance_bodies":[], "bom_properties":{}},
        {"id": A, "label":"Box component", "storage":{"kind":"embedded"},
            "bodies":[], "occurrences":[], "instance_bodies":[], "bom_properties":{}},
        {"id": B, "label":"Plate component", "storage":{"kind":"embedded"},
            "bodies":[original], "occurrences":[], "instance_bodies":[], "bom_properties":{}}
    ]);
    wire["model"]["occurrences"] = occurrences;
    let feature = |n, name, operation| {
        json!({"id":format!("synthetic:consumed:feature#{n}"),
        "name":name,"definition":{"operation":operation}})
    };
    let import = |body| {
        json!({"kind":"stored","value":{"bodies":[body],"tessellations":[],
        "origin":{"kind":"imported"},"native_options":{},"source_settings":{}}})
    };
    let pick = |body| {
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"native","value":{}},"resolved":[{"kind":"body","value":body}]}]}})
    };
    wire["design"]["features"] = json!([
        feature(1, "Box", import(json!(BOX))),
        feature(2, "Plate", import(original.clone())),
        feature(
            3,
            "Combine in plate",
            json!({"kind":"combine","value":{
            "target":pick(original.clone()),"tools":pick(json!(BOX)),"op":{"kind":"intersect"},
            "tools_after":"consumed","native_options":{},"source_settings":{}}})
        )
    ]);
    wire["design"]["scopes"] = json!([{"definition":ROOT,"roots":["synthetic:consumed:timeline#1"],
        "active_arrangements":[],"occurrences":{},"current":[],"unproduced":[]}]);
    wire["design"]["containers"] = json!([{"kind":"ordered","value":{
        "id":"synthetic:consumed:timeline#1","kind":"timeline","folders":[],"rollback":{"kind":"end"},
        "members": (1..=3).map(|n| json!({"kind":"feature","value":format!("synthetic:consumed:feature#{n}")})).collect::<Vec<_>>()}}]);
    let mut both = box_shape.clone();
    for (arena, rows) in wire["geometry"].as_object().unwrap() {
        if let Some(held) = both[arena].as_array_mut() {
            held.extend(rows.as_array().unwrap().iter().cloned());
        }
    }
    let state = |n, records, owners| {
        json!({"id":format!("synthetic:consumed:evaluation#{n}"),
        "scope":ROOT,"status":"current","of":{"kind":"state","value":{"kind":"after",
            "value":{"kind":"feature","value":format!("synthetic:consumed:feature#{n}")}}},
        "content":{"base":{"kind":"empty"},"delta":{"records":records,"removed":[],"names":[],
            "owners":owners,"members":{},"instance_bodies":[],"poses":[]}}})
    };
    wire["design"]["evaluations"] = json!([
        state(1, box_shape, json!({BOX:A})),
        state(2, both, json!({BOX:A, original.as_str().unwrap():B})),
        state(
            3,
            wire["geometry"].clone(),
            json!({original.as_str().unwrap():B})
        )
    ]);
    wire
}
