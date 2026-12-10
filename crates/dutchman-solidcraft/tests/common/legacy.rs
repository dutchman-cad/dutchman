//! Tests state a history as rows of the model-history view the mappers read (`model.features`,
//! `model.sketches`, `model.sketch_entities`, `model.parameters`). A document no longer keeps
//! those rows: its only history is the design layer, and the view is projected from it. This
//! reads a document edited at that view back into a document, by stating what the rows say in
//! the design layer.
//!
//! What the design layer cannot state is not carried. Profiles chosen among several loops of a
//! sketch, sketch constraints, the dependencies between parameters, and the kinds of feature the
//! projection does not read yet are dropped or stated as a native feature, exactly as a reader
//! that decoded such a document would state them.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeMap;

use cadmpeg_ir::CadIr;
use serde_json::{json, Map, Value};

use super::{feature_id, lit, xyz, SCOPE, TIMELINE};

/// [`dutchman_core::ir_wire::from_str`] for a document whose history is stated as model rows.
pub fn from_str(text: &str) -> Result<CadIr, String> {
    from_value(serde_json::from_str(text).map_err(|e| e.to_string())?)
}

/// [`dutchman_core::ir_wire::from_value`] for a document whose history is stated as model rows.
pub fn from_value(mut wire: Value) -> Result<CadIr, String> {
    to_design(&mut wire);
    let mut last = String::new();
    for _ in 0..64 {
        match dutchman_core::ir_wire::from_value(wire.clone()) {
            Ok(ir) => return Ok(ir),
            Err(message) => {
                // A row of the model view that the document no longer has a field for.
                let Some(field) = message
                    .split("unknown field `")
                    .nth(1)
                    .and_then(|rest| rest.split('`').next())
                    .map(str::to_owned)
                else {
                    return Err(message);
                };
                if !strip(&mut wire, &field) {
                    return Err(message);
                }
                last = message;
            }
        }
    }
    Err(last)
}

/// Removes `field` from the model view: from the model itself, or from the rows of its arenas.
fn strip(wire: &mut Value, field: &str) -> bool {
    let Some(model) = wire.get_mut("model").and_then(Value::as_object_mut) else {
        return false;
    };
    if model.remove(field).is_some() {
        return true;
    }
    let mut removed = false;
    for rows in model.values_mut() {
        let Some(rows) = rows.as_array_mut() else {
            continue;
        };
        for row in rows {
            if let Some(row) = row.as_object_mut() {
                removed |= row.remove(field).is_some();
            }
        }
    }
    removed
}

fn to_design(wire: &mut Value) {
    let Some(model) = wire.get_mut("model").and_then(Value::as_object_mut) else {
        return;
    };
    let features = model.remove("features");
    let sketches = model.remove("sketches");
    let entities = model.remove("sketch_entities");
    let parameters = model.remove("parameters");
    model.remove("sketch_constraints");
    if features.is_none() && sketches.is_none() && entities.is_none() && parameters.is_none() {
        return;
    }
    let design = wire["design"].take();
    let mut design = if design.is_object() {
        design
    } else {
        json!({})
    };
    let scope = design
        .pointer("/scopes/0/definition")
        .and_then(Value::as_str)
        .unwrap_or(SCOPE)
        .to_owned();
    let timeline = design
        .pointer("/scopes/0/roots/0")
        .and_then(Value::as_str)
        .unwrap_or(TIMELINE)
        .to_owned();
    if let Some(features) = features {
        let mut rows: Vec<Value> = features.as_array().cloned().unwrap_or_default();
        rows.sort_by_key(|row| row["ordinal"].as_u64().unwrap_or(0));
        let sketches: Vec<Value> = sketches
            .as_ref()
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let entities: Vec<Value> = entities
            .as_ref()
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let ctx = Ctx::new(&rows, &sketches);
        let design_features: Vec<Value> = rows.iter().map(|row| ctx.feature(row)).collect();
        let members: Vec<Value> = rows
            .iter()
            .map(|row| json!({"kind": "feature", "value": row["id"]}))
            .collect();
        design["scopes"] = json!([{"definition": scope, "roots": [timeline], "active_arrangements": [],
            "occurrences": {}, "current": [], "unproduced": []}]);
        design["containers"] = json!([{"kind": "ordered", "value": {"id": timeline, "kind": "timeline",
            "members": members, "folders": [], "rollback": {"kind": "end"}}}]);
        design["features"] = Value::Array(design_features);
        design["sketches"] = Value::Array(
            sketches
                .iter()
                .filter_map(|sketch| ctx.sketch(sketch))
                .collect(),
        );
        design["sketch_entities"] = Value::Array(
            entities
                .iter()
                .filter(|entity| {
                    ctx.owners
                        .contains_key(entity["sketch"].as_str().unwrap_or(""))
                })
                .map(entity)
                .collect(),
        );
    }
    if let Some(parameters) = parameters {
        let members: Vec<String> = design
            .pointer("/features")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|f| f["id"].as_str().map(str::to_owned))
            .collect();
        let rows: Vec<Value> = parameters.as_array().cloned().unwrap_or_default();
        design["parameters"] = Value::Array(
            rows.iter()
                .map(|row| parameter(row, &scope, &members))
                .collect(),
        );
        if design.get("scopes").is_none() {
            design["scopes"] = json!([{"definition": scope, "roots": [timeline], "active_arrangements": [],
                "occurrences": {}, "current": [], "unproduced": []}]);
            design["containers"] = json!([{"kind": "ordered", "value": {"id": timeline, "kind": "timeline",
                "members": [], "folders": [], "rollback": {"kind": "end"}}}]);
        }
    }
    wire["design"] = design;
}

struct Ctx {
    /// The feature that owns each sketch, by sketch id.
    owners: BTreeMap<String, String>,
}

impl Ctx {
    fn new(features: &[Value], sketches: &[Value]) -> Self {
        let mut owners = BTreeMap::new();
        // A sketch feature owns the sketch it carries.
        for feature in features {
            let operation = &feature["definition"]["value"];
            if operation["kind"] == "sketch" {
                if let (Some(sketch), Some(id)) = (
                    operation["value"]["sketch"]["sketch"].as_str(),
                    feature["id"].as_str(),
                ) {
                    owners.entry(sketch.to_owned()).or_insert(id.to_owned());
                }
            }
        }
        // Otherwise the first feature that names it, then the first feature.
        for sketch in sketches {
            let Some(id) = sketch["id"].as_str() else {
                continue;
            };
            if owners.contains_key(id) {
                continue;
            }
            let owner = features
                .iter()
                .find(|feature| feature["definition"].to_string().contains(id))
                .or_else(|| features.first())
                .and_then(|feature| feature["id"].as_str());
            if let Some(owner) = owner {
                owners.insert(id.to_owned(), owner.to_owned());
            }
        }
        Self { owners }
    }

    fn sketch(&self, sketch: &Value) -> Option<Value> {
        let id = sketch["id"].as_str()?;
        let owner = self.owners.get(id)?;
        let plane = match sketch.pointer("/placement/frame") {
            Some(frame) if sketch.pointer("/placement/kind") == Some(&json!("resolved")) => {
                let v = |key: &str| {
                    let p = &frame[key];
                    [
                        p["x"].as_f64().unwrap_or(0.0),
                        p["y"].as_f64().unwrap_or(0.0),
                        p["z"].as_f64().unwrap_or(0.0),
                    ]
                };
                let (normal, x) = (v("normal"), v("u_axis"));
                let y = [
                    normal[1] * x[2] - normal[2] * x[1],
                    normal[2] * x[0] - normal[0] * x[2],
                    normal[0] * x[1] - normal[1] * x[0],
                ];
                json!({"kind": "placed", "inputs": [], "after": [], "resolved_in": {},
                    "resolved": {"origin": xyz(v("origin")), "x_axis": xyz(x), "y_axis": xyz(y), "z_axis": xyz(normal)}})
            }
            _ => json!({"kind": "placed", "inputs": [], "after": [], "resolved_in": {}}),
        };
        let mut row = json!({"id": id, "owner": owner, "plane": plane,
            "solve": {"status": "current"}, "native_options": {}, "source_settings": {}});
        if let Some(name) = sketch["name"].as_str() {
            row["name"] = json!(name);
        }
        Some(row)
    }

    fn feature(&self, row: &Value) -> Value {
        let mut out = json!({"id": row["id"], "name": row["name"],
            "definition": {"operation": operation(&row["definition"]["value"])}});
        if let Some(state) = row["suppressed"].as_bool() {
            out["suppressed"] = lit(json!(state));
        }
        out
    }
}

fn native(kind: &str) -> Value {
    super::native_operation(kind)
}

fn operation(op: &Value) -> Value {
    let kind = op["kind"].as_str().unwrap_or("unknown");
    let value = &op["value"];
    let converted = match kind {
        "sketch" => match (
            value.pointer("/sketch/kind").and_then(Value::as_str),
            value.pointer("/sketch/sketch").and_then(Value::as_str),
        ) {
            (Some("planar"), Some(id)) => Some(json!({"kind": "sketch", "value": id})),
            _ => None,
        },
        "datum_plane" => datum_plane(value),
        "datum_axis" => {
            let axis = &value["axis"];
            Some(datum(
                "axis",
                json!({"origin": axis["origin"], "direction": axis["direction"]}),
            ))
        }
        "datum_point" => Some(datum("points", value["position"].clone())),
        "datum_principal_plane" => Some(principal(value["plane"].as_str().unwrap_or("top"))),
        "extrude" => extrude(value),
        "revolve" => revolve(value),
        _ => None,
    };
    converted.unwrap_or_else(|| native(kind))
}

fn datum(element: &str, resolved: Value) -> Value {
    let construction = json!({"inputs": [], "after": [], "resolved_in": {}, "resolved": resolved});
    let value = if element == "points" {
        json!([construction])
    } else {
        construction
    };
    json!({"kind": "datum", "value": {"element": {"kind": element, "value": value},
        "native_options": {}, "source_settings": {}}})
}

fn datum_plane(value: &Value) -> Option<Value> {
    let frame = value.get("frame")?;
    Some(datum(
        "plane",
        json!({"origin": frame["origin"], "normal": frame["normal"], "x_axis": frame["u_axis"]}),
    ))
}

fn principal(plane: &str) -> Value {
    let (normal, x) = match plane {
        "front" => ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
        "right" => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        _ => ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    };
    datum(
        "plane",
        json!({"origin": xyz([0.0; 3]), "normal": xyz(normal), "x_axis": xyz(x)}),
    )
}

/// The whole sketch a legacy profile names, when it is one: either the whole sketch, or its only
/// loop. A choice among several loops is not a design-layer profile.
fn whole_sketch(profile: &Value) -> Option<String> {
    let value = if profile["kind"] == "planar" {
        &profile["value"]
    } else {
        profile
    };
    match value["kind"].as_str() {
        Some("sketch") => value["value"].as_str().map(str::to_owned),
        Some("sketch_profiles") => {
            let only_first = value["value"]["profiles"] == json!([0]);
            // Whether the sketch has one loop is not known here: a first-loop choice is read as
            // the whole sketch, which the mapper then confirms against the geometry.
            only_first
                .then(|| value["value"]["sketch"].as_str().map(str::to_owned))
                .flatten()
        }
        _ => None,
    }
}

fn profile(sketch: &str) -> Value {
    json!({"at": {"kind": "input"},
        "picks": {"kind": "named", "value": [{"target": {"kind": "sketch", "value": sketch}}]}})
}

fn output(op: &Value, solid: Option<bool>) -> Option<Value> {
    let mut out = Map::new();
    if solid == Some(true) {
        out.insert("body".to_owned(), json!({"kind": "solid"}));
    } else if solid.is_some() {
        return None;
    }
    match op.as_str() {
        Some("new_body") => {
            out.insert("boolean".to_owned(), json!({"kind": "new_body"}));
        }
        Some(kind @ ("join" | "cut" | "intersect")) => {
            out.insert(
                "boolean".to_owned(),
                json!({"kind": "apply", "op": {"kind": kind}}),
            );
        }
        _ => {}
    }
    Some(Value::Object(out))
}

fn amount(length: f64) -> Value {
    json!({"kind": "amount", "value": lit(json!(length))})
}

fn between(start: Value, end: Value) -> Value {
    json!({"kind": "between", "start": start, "end": end})
}

fn side_end(side: &Value) -> Option<Value> {
    let termination = &side["termination"];
    match termination["kind"].as_str() {
        Some("blind") => Some(amount(termination["length"].as_f64()?)),
        Some("through_all") => Some(json!({"kind": "through_all"})),
        _ => None,
    }
}

fn extrude(value: &Value) -> Option<Value> {
    let known = ["profile", "direction", "start", "extent", "op", "solid"];
    if value
        .as_object()?
        .keys()
        .any(|key| !known.contains(&key.as_str()))
    {
        return None;
    }
    let sketch = whole_sketch(&value["profile"])?;
    let reversed = match value["direction"]["kind"].as_str()? {
        "profile_normal" => false,
        "reversed_profile_normal" => true,
        _ => return None,
    };
    let origin = match value["start"]["kind"].as_str()? {
        "profile_plane" => json!({"kind": "profile_plane"}),
        "offset_profile_plane" => json!({"kind": "offset",
            "value": lit(json!(value["start"]["offset"].as_f64()?))}),
        _ => return None,
    };
    let extent = &value["extent"];
    let span = match extent["kind"].as_str()? {
        "one_sided" => between(json!({"kind": "at_origin"}), side_end(&extent["side"])?),
        "symmetric" => {
            let termination = &extent["side"]["termination"];
            if termination["kind"] != "blind" {
                return None;
            }
            json!({"kind": "symmetric", "measure": "total",
                "amount": lit(json!(termination["length"].as_f64()?))})
        }
        "two_sided" => between(side_end(&extent["second"])?, side_end(&extent["first"])?),
        _ => return None,
    };
    let output = output(&value["op"], value["solid"].as_bool().or(Some(true)))?;
    Some(json!({"kind": "extrude", "value": {
        "profile": profile(&sketch),
        "direction": {"kind": "profile_normal", "reversed": lit(json!(reversed))},
        "origin": origin, "span": span, "output": output,
        "native_options": {}, "source_settings": {}}}))
}

fn revolve(value: &Value) -> Option<Value> {
    let construction = &value["construction"];
    if construction["kind"] != "resolved" {
        return None;
    }
    let body = &construction["value"];
    let sketch = whole_sketch(&body["profile"])?;
    let angle = |termination: &Value| -> Option<Value> {
        match termination["kind"].as_str()? {
            "angle" => Some(amount(termination["angle"].as_f64()?)),
            "through_all" => Some(json!({"kind": "through_all"})),
            _ => None,
        }
    };
    let extent = &body["extent"];
    let span = match extent["kind"].as_str()? {
        "one_sided" => between(json!({"kind": "at_origin"}), angle(&extent["termination"])?),
        "two_sided" => between(angle(&extent["second"])?, angle(&extent["first"])?),
        "symmetric" => json!({"kind": "symmetric", "measure": "total",
            "amount": lit(json!(extent["termination"]["angle"].as_f64()?))}),
        _ => return None,
    };
    let output = output(&value["op"], body["solid"].as_bool().or(Some(true)))?;
    Some(json!({"kind": "revolve", "value": {
        "profile": profile(&sketch),
        "axis": {"inputs": [], "after": [], "resolved_in": {},
            "resolved": {"origin": body["axis"]["origin"], "direction": body["axis"]["direction"]}},
        "span": span, "output": output,
        "native_options": {}, "source_settings": {}}}))
}

fn entity(row: &Value) -> Value {
    let geometry = &row["geometry"];
    let uv = |p: &Value| json!({"u": p["u"], "v": p["v"]});
    let curve = match geometry["kind"].as_str() {
        Some("line") => {
            json!({"kind": "line", "value": {"start": uv(&geometry["start"]), "end": uv(&geometry["end"])}})
        }
        Some("point") => json!({"kind": "point", "value": uv(&geometry["position"])}),
        Some("circle") => {
            json!({"kind": "circle", "value": {"center": uv(&geometry["center"]), "radius": geometry["radius"]}})
        }
        Some("arc") => json!({"kind": "arc", "value": {"center": uv(&geometry["center"]),
            "radius": geometry["radius"], "start": geometry["start_angle"], "end": geometry["end_angle"]}}),
        Some("reference_line") => json!({"kind": "infinite_line", "value": {
            "through": uv(&geometry["origin"]),
            "direction": [geometry["direction"]["u"], geometry["direction"]["v"]]}}),
        Some("ellipse") => {
            let angle = geometry["major_angle"].as_f64().unwrap_or(0.0);
            let mut value = json!({"center": uv(&geometry["center"]),
                "major": [angle.cos(), angle.sin()],
                "radii": [geometry["major_radius"], geometry["minor_radius"]]});
            if let Some(bounds) = geometry.get("bounds") {
                value["range"] = bounds.clone();
            }
            json!({"kind": "ellipse", "value": value})
        }
        Some(other) => json!({"kind": other, "value": geometry}),
        None => json!({"kind": "unknown", "value": {}}),
    };
    json!({"id": row["id"], "sketch": row["sketch"], "construction": row["construction"].as_bool().unwrap_or(false),
        "definition": {"kind": "free", "value": curve},
        "roles": [], "native_options": {}, "source_settings": {}})
}

fn parameter(row: &Value, scope: &str, members: &[String]) -> Value {
    let kind = row["value"]["kind"].as_str().unwrap_or("real");
    let (quantity, unit) = match kind {
        "length" => (
            json!({"length": 1, "mass": 0, "angle": 0, "time": 0}),
            json!([{"symbol": "mm", "power": 1}]),
        ),
        "angle" => (
            json!({"length": 0, "mass": 0, "angle": 1, "time": 0}),
            json!([{"symbol": "rad", "power": 1}]),
        ),
        _ => (
            json!({"length": 0, "mass": 0, "angle": 0, "time": 0}),
            json!([]),
        ),
    };
    let expression = row["expression"].as_str().unwrap_or("");
    let mut out = json!({"id": row["id"], "scope": scope,
        "position": row["ordinal"].as_u64().unwrap_or(0),
        "name": row["name"],
        "kind": {"kind": "quantity", "value": quantity}, "unit": unit,
        "definition": {"kind": "expression", "value": {"kind": "source", "dialect": {"kind": "fusion"},
            "tokens": [{"kind": "text", "value": expression}], "unplaced": []}},
        "native_options": {}, "source_settings": {}});
    if let Some(value) = row["value"]["value"].as_f64() {
        out["value"] = json!({"kind": "number", "value": value});
    }
    if let Some(owner) = row["owner"]
        .as_str()
        .filter(|o| members.iter().any(|m| m == o))
    {
        out["owner"] = json!({"kind": "feature", "value": owner});
    }
    out
}

#[allow(dead_code)]
fn unused() -> String {
    feature_id(0)
}
