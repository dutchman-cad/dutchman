//! Models for unit tests: the synthetic unit cube, with features and parameters added as
//! CADIR JSON.

// Test helpers outside `#[test]` functions are not covered by clippy.toml's test allowances.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use dutchman_core::{read, Format, Model, Report};
use serde_json::Value;

/// Held by every test that writes a stand-in program and runs it. A script still open for
/// writing when another test forks is inherited by that child, and running it then fails with
/// "text file busy". One lock for the whole crate keeps every writer and runner apart; a lock
/// per module did not, since tests in other modules wrote scripts at the same time.
#[cfg(unix)]
pub(crate) fn scripts() -> std::sync::MutexGuard<'static, ()> {
    static SCRIPTS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    SCRIPTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The synthetic unit cube from the core fixtures.
pub(crate) fn cube() -> Model {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/generated_unit_cube.f3d");
    read(Format::FusionArchive, &path, &mut Report::default()).unwrap()
}

/// The cube model as if read from a file of the registry format `format`.
pub(crate) fn from_format(format: &str) -> Model {
    let model = cube();
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    wire["source"] = serde_json::json!({"identity": {"kind": "unclassified", "format": format},
        "attributes": {}});
    let ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
    Model {
        ir: ir.into(),
        ..model
    }
}

/// `model` with a design whose history holds the given feature rows and parameter rows. The
/// rows are written the way the legacy arenas stated them (`id`, `ordinal`, `name`, `owner`,
/// `expression`, and a `value` tagged `length`, `angle` in radians, `real` or `string`); the
/// design layer keeps no dependencies or properties, so those are not carried.
pub(crate) fn with(model: Model, features: Value, parameters: Value) -> Model {
    use serde_json::json;
    let mut features: Vec<Value> = features.as_array().cloned().unwrap_or_default();
    features.sort_by_key(|row| row["ordinal"].as_u64().unwrap_or(0));
    let mut design_features: Vec<Value> = features
        .iter()
        .map(|row| {
            let mut out = json!({"id": row["id"], "definition": {"operation": native_operation()}});
            if let Some(name) = row.get("name").filter(|name| name.is_string()) {
                out["name"] = name.clone();
            }
            out
        })
        .collect();
    let rows: Vec<Value> = parameters.as_array().cloned().unwrap_or_default();
    // An owner the rows do not state is a feature with no name.
    for owner in rows.iter().filter_map(|row| row.get("owner")) {
        if !design_features.iter().any(|f| &f["id"] == owner) {
            design_features
                .push(json!({"id": owner, "definition": {"operation": native_operation()}}));
        }
    }
    let parameters = rows
        .iter()
        .map(|row| {
            let (amount, value) = match row.get("value") {
                Some(value) => (value["kind"].as_str().unwrap_or(""), value["value"].clone()),
                None => ("", Value::Null),
            };
            let amount = match amount {
                "length" => Amount::Length(value.as_f64().unwrap()),
                "angle" => Amount::Angle(value.as_f64().unwrap().to_degrees()),
                "real" => Amount::Real(value.as_f64().unwrap()),
                "string" => Amount::Text(value.as_str().unwrap().to_owned()),
                _ => Amount::None,
            };
            let mut out = design_parameter(
                0,
                row["name"].as_str(),
                row["expression"].as_str().unwrap_or(""),
                amount,
                None,
            );
            out["id"] = row["id"].clone();
            // The design layer states what an expression names as resolved references; the
            // spelling stays in the text, so a dependency is stated without a place in it.
            out["definition"]["value"]["value"]["unplaced"] = Value::Array(
                row["dependencies"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|id| json!({"target": {"kind": "parameter", "value": id}}))
                    .collect(),
            );
            out["position"] = row["ordinal"].clone();
            if let Some(owner) = row.get("owner") {
                out["owner"] = json!({"kind": "feature", "value": owner});
            }
            out
        })
        .collect();
    designed(model, design_features, parameters, Vec::new())
}

/// A feature row with the given id key, ordinal and definition.
pub(crate) fn feature(key: u32, ordinal: u64, name: &str, definition: Value) -> Value {
    serde_json::json!({
        "id": format!("f3d:model:feature#{key}"),
        "ordinal": ordinal,
        "name": name,
        "suppressed": false,
        "definition": {"kind": "operation", "value": definition},
        "dependencies": [], "source_properties": {}, "source_content": [], "outputs": [],
    })
}

/// `model` with a design of its own: one scope over its first product definition, whose
/// timeline holds `features` in order, with the design `parameters` and `spreadsheets` rows.
pub(crate) fn designed(
    model: Model,
    features: Vec<Value>,
    mut parameters: Vec<Value>,
    spreadsheets: Vec<Value>,
) -> Model {
    use serde_json::json;
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    let scope = wire["model"]["product_definitions"][0]["id"].clone();
    let members: Vec<Value> = features
        .iter()
        .map(|feature| json!({"kind": "feature", "value": feature["id"]}))
        .collect();
    for parameter in &mut parameters {
        parameter["scope"] = scope.clone();
    }
    let design = &mut wire["design"];
    design["scopes"] = json!([{"definition": scope, "roots": ["test:design:container#1"],
        "active_arrangements": [], "occurrences": {}, "current": [], "unproduced": []}]);
    design["containers"] = json!([{"kind": "ordered", "value": {"id": "test:design:container#1",
        "kind": "timeline", "members": members, "folders": [], "rollback": {"kind": "end"}}}]);
    design["features"] = Value::Array(features);
    design["parameters"] = Value::Array(parameters);
    design["spreadsheets"] = Value::Array(spreadsheets);
    let ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
    Model {
        ir: ir.into(),
        ..model
    }
}

/// The records of a prism `length` mm along X from X = 0, whose section is the closed outline
/// `profile` in (Y, Z), counterclockwise seen from +X. Its one body is `synthetic:cube:body#0`.
#[allow(clippy::indexing_slicing)]
pub(crate) fn prism(profile: &[[f64; 2]], length: f64) -> Value {
    use serde_json::json;
    let n = profile.len();
    let id = |arena: &str, key: &dyn std::fmt::Display| format!("synthetic:cube:{arena}#{key}");
    let p = |[x, y, z]: [f64; 3]| json!({"x": x, "y": y, "z": z});
    let mut records = serde_json::to_value(cadmpeg_ir::document::Topology::default()).unwrap();
    records["bodies"] = json!([{"id": id("body", &0), "kind": "solid"}]);
    records["regions"] =
        json!([{"id": id("region", &0), "body": id("body", &0), "shells": [id("shell", &0)]}]);
    records["shells"] = json!([{"id": id("shell", &0), "region": id("region", &0), "members": []}]);
    let corner = |i: usize| {
        let [y, z] = profile[i % n];
        [if i < n { 0.0 } else { length }, y, z]
    };
    let (mut points, mut vertices) = (Vec::new(), Vec::new());
    for i in 0..2 * n {
        points.push(json!({"id": id("point", &i), "position": p(corner(i))}));
        vertices.push(json!({"id": id("vertex", &i), "point": id("point", &i)}));
    }
    // Along the outline at X = 0, then at the far end, then from one end to the other.
    let ends = (0..n)
        .map(|i| (i, (i + 1) % n))
        .chain((0..n).map(|i| (n + i, n + (i + 1) % n)))
        .chain((0..n).map(|i| (i, n + i)));
    let (mut curves, mut edges) = (Vec::new(), Vec::new());
    for (i, (from, to)) in ends.enumerate() {
        let (a, b) = (corner(from), corner(to));
        let run = [0, 1, 2].map(|k| b[k] - a[k]);
        let reach = run.iter().map(|part| part * part).sum::<f64>().sqrt();
        curves.push(
            json!({"id": id("curve", &i), "geometry": {"kind": "solved", "value":
            {"kind": "line", "origin": p(a), "direction": p(run.map(|part| part / reach))}}}),
        );
        edges.push(json!({"id": id("edge", &i),
            "carrier": {"curve": id("curve", &i), "param_range": [0.0, reach]},
            "ends": {"start": id("vertex", &from), "end": id("vertex", &to)}}));
    }
    // Each face: its name, outward normal, a point, a direction in it, and its ring of edges.
    let mut sides = vec![
        (
            "near".to_owned(),
            [-1.0, 0.0, 0.0],
            corner(0),
            [0.0, 1.0, 0.0],
            (0..n).rev().map(|i| (i, false)).collect::<Vec<_>>(),
        ),
        (
            "far".to_owned(),
            [1.0, 0.0, 0.0],
            corner(n),
            [0.0, 1.0, 0.0],
            (0..n).map(|i| (n + i, true)).collect(),
        ),
    ];
    for i in 0..n {
        let next = (i + 1) % n;
        let ([_, y, z], [_, to_y, to_z]) = (corner(i), corner(next));
        let reach = (to_y - y).hypot(to_z - z);
        sides.push((
            format!("side{i}"),
            [0.0, (to_z - z) / reach, (y - to_y) / reach],
            corner(i),
            [1.0, 0.0, 0.0],
            vec![
                (i, true),
                (2 * n + next, true),
                (n + i, false),
                (2 * n + i, false),
            ],
        ));
    }
    let (mut faces, mut surfaces, mut loops) = (Vec::new(), Vec::new(), Vec::new());
    let mut coedges: Vec<Value> = Vec::new();
    for (name, normal, origin, along, ring) in &sides {
        surfaces.push(
            json!({"id": id("surface", name), "geometry": {"kind": "solved", "value":
            {"kind": "plane", "origin": p(*origin), "normal": p(*normal), "u_axis": p(*along)}}}),
        );
        let mut uses = Vec::new();
        for (at, (edge, forward)) in ring.iter().enumerate() {
            let coedge = id("coedge", &format!("{name}:{at}"));
            coedges.push(json!({"id": coedge, "owner_loop": id("loop", name),
                "edge": id("edge", edge), "radial_next": coedge,
                "sense": if *forward { "forward" } else { "reversed" }, "pcurves": []}));
            uses.push(coedge);
        }
        loops.push(json!({"id": id("loop", name), "face": id("face", name),
            "boundary": {"kind": "ring", "coedges": uses, "vertex_uses": []}}));
        faces.push(json!({"id": id("face", name), "shell": id("shell", &0),
            "surface": id("surface", name), "sense": "forward",
            "loops": {"kind": "unspecified", "loops": [id("loop", name)]}}));
    }
    // The two uses of each edge follow each other around it.
    for at in 0..coedges.len() {
        let other = (0..coedges.len())
            .find(|other| *other != at && coedges[*other]["edge"] == coedges[at]["edge"])
            .unwrap();
        coedges[at]["radial_next"] = coedges[other]["id"].clone();
    }
    for (arena, rows) in [
        ("points", points),
        ("vertices", vertices),
        ("curves", curves),
        ("edges", edges),
        ("coedges", coedges),
        ("loops", loops),
        ("faces", faces),
        ("surfaces", surfaces),
    ] {
        records[arena] = Value::Array(rows);
    }
    records
}

/// `records` of a [`prism`], under ids that start with `prefix`.
pub(crate) fn renamed(records: &Value, prefix: &str) -> Value {
    let text = records.to_string().replace("synthetic:cube:", prefix);
    serde_json::from_str(&text).unwrap()
}

/// The records of both `one` and `other`.
pub(crate) fn together(one: &Value, other: &Value) -> Value {
    let mut both = one.clone();
    for (arena, rows) in other.as_object().unwrap() {
        let rows = rows.as_array().unwrap().iter().cloned();
        both[arena].as_array_mut().unwrap().extend(rows);
    }
    both
}

/// The example cube as a Fusion design of two steps, `f3d:design:feature#1` and `#2`, which
/// stores the records `before` after the first and `after` after the second.
pub(crate) fn stored_steps(before: &Value, after: &Value) -> Model {
    use serde_json::json;
    let mut source = designed(
        cube(),
        vec![
            design_feature(1, "First", native_operation()),
            design_feature(2, "Second", native_operation()),
        ],
        vec![],
        vec![],
    );
    let mut wire = dutchman_core::ir_wire::to_value(&source.ir).unwrap();
    let scope = wire["design"]["scopes"][0]["definition"].clone();
    let state = |n: u32, records: &Value| {
        json!({"id": format!("test:design:evaluation#{n}"), "scope": scope, "status": "current",
            "of": {"kind": "state", "value": {"kind": "after", "value":
                {"kind": "feature", "value": format!("test:design:feature#{n}")}}},
            "content": {"base": {"kind": "empty"}, "delta": {"records": records, "removed": [],
                "names": [], "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}})
    };
    let states = json!([state(1, before), state(2, after)]);
    wire["design"]["evaluations"] = states;
    let text = wire
        .to_string()
        .replace("test:design:feature#", "f3d:design:feature#");
    *source.ir = dutchman_core::ir_wire::from_str(&text).unwrap();
    source
}

/// A design feature row of the given number, name and operation.
pub(crate) fn design_feature(key: u32, name: &str, operation: Value) -> Value {
    serde_json::json!({"id": format!("test:design:feature#{key}"), "name": name,
        "definition": {"operation": operation}})
}

/// The operation of a feature the design states no more of.
pub(crate) fn native_operation() -> Value {
    serde_json::json!({"kind": "native", "value": {"kind": "test:operation", "native_options": {},
        "source_settings": {}}})
}

/// The operation of a feature that is the spreadsheet of the given number.
pub(crate) fn sheet_operation(key: u32) -> Value {
    serde_json::json!({"kind": "spreadsheet", "value": format!("test:design:spreadsheet#{key}")})
}

/// A spreadsheet row holding the cells `(address, parameter number)`.
pub(crate) fn design_sheet(key: u32, cells: &[(&str, u32)]) -> Value {
    serde_json::json!({"id": format!("test:design:spreadsheet#{key}"),
        "cells": cells.iter().map(|(address, parameter)| serde_json::json!({
            "address": address, "parameter": format!("test:design:parameter#{parameter}")}))
            .collect::<Vec<_>>(),
        "column_widths": [], "row_heights": [], "merged_ranges": []})
}

/// What a design parameter's value is: a length in mm, an angle in degrees, a plain number or
/// text.
pub(crate) enum Amount {
    Length(f64),
    Angle(f64),
    Real(f64),
    Text(String),
    None,
}

/// A design parameter row. `name` is `None` for a spreadsheet cell with no alias, `owner` the
/// number of the feature that owns it, `expression` the source text, and `position` its place
/// among its owner's parameters.
pub(crate) fn design_parameter(
    key: u32,
    name: Option<&str>,
    expression: &str,
    amount: Amount,
    owner: Option<u32>,
) -> Value {
    use serde_json::json;
    let quantity = |length: u8, angle: u8, symbol: &str| {
        (
            json!({"kind": "quantity", "value": {"length": length, "mass": 0, "angle": angle, "time": 0}}),
            json!([{"symbol": symbol, "power": 1}]),
        )
    };
    let (kind, unit, value) = match amount {
        Amount::Length(v) => {
            let (kind, unit) = quantity(1, 0, "mm");
            (
                kind,
                Some(unit),
                Some(json!({"kind": "number", "value": v})),
            )
        }
        Amount::Angle(degrees) => {
            let (kind, unit) = quantity(0, 1, "rad");
            (
                kind,
                Some(unit),
                Some(json!({"kind": "number", "value": degrees.to_radians()})),
            )
        }
        Amount::Real(v) => (
            json!({"kind": "quantity", "value": {"length": 0, "mass": 0, "angle": 0, "time": 0}}),
            Some(json!([])),
            Some(json!({"kind": "number", "value": v})),
        ),
        Amount::Text(text) => (
            json!({"kind": "text"}),
            None,
            Some(json!({"kind": "text", "value": text})),
        ),
        Amount::None => (
            json!({"kind": "quantity", "value": {"length": 0, "mass": 0, "angle": 0, "time": 0}}),
            Some(json!([])),
            None,
        ),
    };
    let mut row = json!({"id": format!("test:design:parameter#{key}"),
        "scope": "scope", "position": key, "kind": kind,
        "native_options": {}, "source_settings": {},
        "definition": {"kind": "expression", "value": {"kind": "source", "value": {
            "dialect": {"kind": "fusion"},
            "tokens": [{"kind": "text", "value": expression}], "unplaced": []}}}});
    if let Some(name) = name {
        row["name"] = json!(name);
    }
    if let Some(unit) = unit {
        row["unit"] = unit;
    }
    if let Some(value) = value {
        row["value"] = value;
    }
    if let Some(owner) = owner {
        row["owner"] = json!({"kind": "feature", "value": format!("test:design:feature#{owner}")});
    }
    row
}

/// Design-layer input builders, shared with the integration tests.
#[path = "../tests/common/mod.rs"]
pub(crate) mod design;

/// Design rows given as a list or a JSON array.
pub(crate) trait Rows {
    fn rows(self) -> Vec<Value>;
}

impl Rows for Vec<Value> {
    fn rows(self) -> Vec<Value> {
        self
    }
}

impl Rows for Value {
    fn rows(self) -> Vec<Value> {
        match self {
            Value::Array(rows) => rows,
            other => vec![other],
        }
    }
}

/// `model` with its history stated as design rows (see [`design`]): `features` in timeline
/// order, and `parameters`.
pub(crate) fn design_with(model: Model, features: impl Rows, parameters: impl Rows) -> Model {
    design::with_design(model, features.rows(), Vec::new(), parameters.rows())
}
