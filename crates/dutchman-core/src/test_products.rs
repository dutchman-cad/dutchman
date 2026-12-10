//! Synthetic product fixtures described as placed trees, emitted as definition-owned CADIR.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Keep fixture recipes concise while constructing the pinned product schema. Each
/// recipe row names its parent placement; shared definitions own the union of their
/// children, with per-insertion suppression overrides selecting each stored layout.
pub(crate) fn read(wire: &Value) -> cadmpeg_ir::CadIr {
    let mut wire = wire.clone();
    let model = &mut wire["model"];
    let mut definitions = model["product_definitions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut rows = model["occurrences"].as_array().cloned().unwrap_or_default();
    let legacy = rows.iter().any(|row| row["prototype"].is_object());
    let file_id = "synthetic:fixture:definition#file";
    let mut parents = BTreeMap::new();
    let mut prototypes = BTreeMap::new();
    for row in &mut rows {
        let id = row["id"].as_str().unwrap().to_owned();
        if let Some(prototype) = row["prototype"].as_object() {
            let definition = if prototype["kind"] == "local" {
                prototype["definition"].as_str().unwrap().to_owned()
            } else {
                let definition = format!("{id}/external");
                let mut storage = prototype
                    .get("document")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                storage["kind"] = json!("external");
                if let Some(object) = prototype.get("object") {
                    storage["object"] = object.clone();
                }
                definitions.push(json!({"id":definition, "storage":storage}));
                definition
            };
            row["prototype"] = json!(definition);
        }
        prototypes.insert(id.clone(), row["prototype"].as_str().unwrap().to_owned());
        if legacy || row.get("parent").is_some() {
            parents.insert(
                id,
                row.pointer("/parent/occurrence")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            );
        }
        if let Some(scale) = row.get("scale") {
            assert!(
                scale
                    .as_array()
                    .is_some_and(|axes| axes.len() == 3
                        && axes.iter().all(|axis| axis.as_f64() == Some(1.0))),
                "fixture placements must have unit scale"
            );
        }
        for field in ["parent", "ordinal", "scale"] {
            row.as_object_mut().unwrap().remove(field);
        }
        row.as_object_mut()
            .unwrap()
            .entry("overrides")
            .or_insert(json!([]));
    }
    if !parents.is_empty() {
        if !definitions.iter().any(|d| d["id"] == file_id) {
            definitions.push(json!({"id":file_id, "storage":{"kind":"file", "document":{}}}));
        }
        let mut children: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        let mut per_placement: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for row in &rows {
            let id = row["id"].as_str().unwrap();
            let Some(parent) = parents.get(id) else {
                continue;
            };
            let owner = parent
                .as_ref()
                .map_or(file_id, |id| prototypes.get(id).unwrap().as_str());
            children
                .entry(owner.to_owned())
                .or_default()
                .push(json!(id));
            if let Some(parent) = parent {
                per_placement
                    .entry(parent.clone())
                    .or_default()
                    .insert(id.to_owned());
            }
        }
        for definition in &mut definitions {
            let id = definition["id"].as_str().unwrap();
            if let Some(children) = children.get(id) {
                definition["occurrences"] = json!(children);
            }
        }
        for row in &mut rows {
            let id = row["id"].as_str().unwrap();
            let Some(children) = children.get(row["prototype"].as_str().unwrap()) else {
                continue;
            };
            let owned = per_placement.get(id);
            let suppressed: Vec<_> = children.iter().filter(|child| !owned.is_some_and(|owned| owned.contains(child.as_str().unwrap())))
                .map(|child| json!({"path":[{"occurrence":{"kind":"occurrence", "value":child}}], "suppressed":true})).collect();
            row["overrides"].as_array_mut().unwrap().extend(suppressed);
        }
    }
    for definition in &mut definitions {
        let fields = definition.as_object_mut().unwrap();
        fields
            .entry("storage")
            .or_insert(json!({"kind":"embedded"}));
        fields.entry("bom_properties").or_insert(json!({}));
        for field in ["bodies", "occurrences", "instance_bodies"] {
            fields.entry(field).or_insert(json!([]));
        }
    }
    model["product_definitions"] = json!(definitions);
    model["occurrences"] = json!(rows);
    legacy_joints_to_design(&mut wire);
    crate::ir_wire::from_str(&wire.to_string())
        .unwrap_or_else(|error| panic!("fixture IR: {error}"))
}

/// A connector's frame as the design states it: the placement's axes and origin, picked on one
/// occurrence.
fn design_connector(connector: &Value) -> Value {
    let matrix = &connector["frame"];
    let column = |c: usize| json!({"x": matrix[0][c], "y": matrix[1][c], "z": matrix[2][c]});
    // A connector in another design is stated as a native occurrence the design cannot place.
    let occurrence = match connector.pointer("/operand/container/occurrence") {
        Some(occurrence) => json!({"kind": "occurrence", "value": occurrence}),
        None => json!({"kind": "native", "value": {"codec": "f3d",
            "value": {"kind": "text", "value": "external"}}}),
    };
    json!({"kind": "frame", "after": [], "resolved_in": {},
        "resolved": {"x_axis": column(0), "y_axis": column(1), "z_axis": column(2), "origin": column(3)},
        "inputs": [{"reference": {"kind": "picks", "value": {"at": {"kind": "current"},
            "picks": {"kind": "named", "value": [{"target": {"kind": "principal", "value": {"entity": "frame"}},
                "context": {"kind": "occurrence", "value": [
                    {"occurrence": occurrence}]}}]}}}}]})
}

fn literal(value: &Value) -> Value {
    json!({"kind": "literal", "value": value})
}

/// One legacy-shaped joint row (`operands.pair`) as the design layer's joint feature.
fn design_joint(row: &Value) -> Value {
    let pair = &row["operands"]["value"];
    let kind = &pair["kind"];
    let family = kind["kind"].as_str().unwrap_or("fixed");
    let motion = match family {
        "fixed" => json!({"kind": "rigid"}),
        "ball" => json!({"kind": "ball"}),
        other => json!({"kind": other, "value": {"axis": "z"}}),
    };
    let translation = kind["translation_offset"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let at = |i: usize| translation.get(i).and_then(Value::as_f64).unwrap_or(0.0);
    let mut offset = serde_json::Map::new();
    for (name, value) in [("x", at(0)), ("y", at(1))] {
        if value != 0.0 {
            offset.insert(name.to_owned(), literal(&json!(value)));
        }
    }
    let z = if family == "slider" {
        kind["distance"].as_f64().unwrap_or(0.0)
    } else {
        at(2)
    };
    if z != 0.0 {
        offset.insert("z".to_owned(), literal(&json!(z)));
    }
    if let Some(angle) = kind["angle"].as_f64().filter(|angle| *angle != 0.0) {
        offset.insert("angle".to_owned(), literal(&json!(angle)));
    }
    let mut limits = Vec::new();
    if let Some(range) = kind.get("angular_limits") {
        let mut bounds = serde_json::Map::new();
        if let Some(minimum) = range.get("minimum") {
            bounds.insert("min".to_owned(), literal(minimum));
        }
        if let Some(maximum) = range.get("maximum") {
            bounds.insert("max".to_owned(), literal(maximum));
        }
        limits.push(json!({"kind": "rotation", "axis": "z", "limits": bounds}));
    }
    let alignment = match pair["frame_sense"].as_str() {
        Some("aligned") => "aligned",
        _ => "opposed",
    };
    json!({"connectors": [design_connector(&pair["connectors"][0]), design_connector(&pair["connectors"][1])],
        "alignment": {"kind": alignment}, "native_options": {}, "source_settings": {},
        "kind": {"kind": "motion", "value": {"motion": motion, "offset": offset,
            "limits": limits, "drives": []}}})
}

/// A fixture that states joints as legacy rows (`model.assembly_joints`) states them as the
/// design layer's joint features in one timeline, with grounded occurrences on the scope.
fn legacy_joints_to_design(wire: &mut Value) {
    let Some(rows) = wire["model"]
        .as_object_mut()
        .and_then(|model| model.remove("assembly_joints"))
        .and_then(|rows| rows.as_array().cloned())
    else {
        return;
    };
    if rows.is_empty() {
        return;
    }
    let mut features = Vec::new();
    let mut grounded = serde_json::Map::new();
    for (index, row) in rows.iter().enumerate() {
        let id = row["id"].as_str().unwrap().to_owned();
        if row["operands"]["kind"] == "grounded" {
            let occurrence = row["operands"]["value"]["connector"]["operand"]["container"]
                ["occurrence"]
                .as_str()
                .unwrap()
                .to_owned();
            grounded.insert(
                occurrence,
                json!({"arrangements": [], "grounded": true, "parameters": {}}),
            );
            continue;
        }
        features.push(json!({"id": format!("synthetic:design:feature#joint{index}"), "name": id,
            "suppressed": {"kind": "literal", "value": row["suppressed"].as_bool().unwrap_or(false)},
            "definition": {"operation": {"kind": "joint", "value": design_joint(row)}}}));
    }
    let members: Vec<Value> = features
        .iter()
        .map(|feature| json!({"kind": "feature", "value": feature["id"]}))
        .collect();
    let design = &mut wire["design"];
    let push = |design: &mut Value, arena: &str, rows: Vec<Value>| {
        let mut all = design[arena].as_array().cloned().unwrap_or_default();
        all.extend(rows);
        design[arena] = Value::Array(all);
    };
    push(
        design,
        "scopes",
        vec![
            json!({"definition": "synthetic:design:product-definition#fixture", "roots": ["synthetic:design:container#fixture"],
            "active_arrangements": [], "occurrences": grounded, "current": [], "unproduced": []}),
        ],
    );
    push(
        design,
        "containers",
        vec![
            json!({"kind": "ordered", "value": {"id": "synthetic:design:container#fixture", "kind": "timeline",
            "members": members, "folders": [], "rollback": {"kind": "end"}}}),
        ],
    );
    push(design, "features", features);
}
