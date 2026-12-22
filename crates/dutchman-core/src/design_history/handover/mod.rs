//! `dutchman.history/1`: the feature history as Dutchman hands it to a module that writes.
//!
//! The rows come from [`super::project`], the same ones the SolidCraft mapper reads, but the
//! field names here are ours and documented in `docs/module-history.md`. They stay fixed within
//! a schema version, whatever the rows or cadmpeg's design layer call things.
//!
//! Nothing is guessed. A step this version cannot describe stays in the list as `unread` with
//! its reason, and a picked face or edge says how it is known.

mod geometry;
mod loops;
mod picks;
mod steps;

use std::collections::BTreeMap;

use cadmpeg_ir::CadIr;
use serde_json::{json, Map, Value};

use super::json::{kind, payload, rows, text};
use super::{parameters, states, Plan};
use crate::{Report, Severity};

/// The schema name of the history document.
pub const SCHEMA: &str = "dutchman.history/1";

/// The resolved number of each parameter.
type Values<'a> = BTreeMap<&'a str, f64>;

/// What every part of the export reads.
struct Source<'a> {
    design: &'a Value,
    plan: &'a Plan,
    /// Whether a body stands unmoved in the stored shape before a step.
    unmoved: &'a (dyn Fn(&str, &str) -> bool + 'a),
    /// The projected sketch rows by sketch id.
    sketches: BTreeMap<&'a str, &'a Value>,
    /// The projected curve rows by entity id.
    curves: BTreeMap<&'a str, &'a Value>,
    /// The resolved number of each parameter, in millimeters or radians.
    values: &'a Values<'a>,
}

impl Source<'_> {
    /// A dimension: its value, its unit, and the parameter that drives it when the design binds
    /// one. `value` is the number the step uses, `stated` what the design states for it.
    fn dimension(&self, value: f64, unit: &str, stated: Option<&Value>) -> Value {
        dimension(self.values, value, unit, stated)
    }

    /// A dimension read straight from the design.
    fn stated(&self, stated: Option<&Value>, unit: &str) -> Result<Value, String> {
        let stated = stated.ok_or("a size is not stated")?;
        let value = match parameters::bound(self.design, stated)? {
            Some(bound) => bound.value,
            None => super::json::number(stated)?,
        };
        Ok(self.dimension(value, unit, Some(stated)))
    }
}

fn dimension(values: &Values<'_>, value: f64, unit: &str, stated: Option<&Value>) -> Value {
    let mut out = json!({"value": value, "unit": unit});
    let bound = stated
        .filter(|stated| matches!(kind(stated), Some("parameter" | "negated")))
        .and_then(|stated| payload(stated).as_str());
    let (Some(id), Some(fields)) = (bound, out.as_object_mut()) else {
        return out;
    };
    let Some(number) = values.get(id).copied().filter(|n| *n != 0.0) else {
        return out;
    };
    // The step may use the parameter's value negated, doubled, or halved.
    let ratio = value / number;
    if let Some(factor) = [1.0, -1.0, 2.0, -2.0, 0.5, -0.5]
        .into_iter()
        .find(|factor: &f64| (ratio - factor).abs() <= 1e-9)
    {
        fields.insert("parameter".into(), json!(id));
        if factor != 1.0 {
            fields.insert("factor".into(), json!(factor));
        }
    }
    out
}

/// The history of `ir` as a `dutchman.history/1` document. `format` is the source format's
/// stable id and `name` the design's display name.
pub fn history(ir: &CadIr, format: &str, name: &str) -> Value {
    let mut report = Report::default();
    let design = serde_json::to_value(&ir.design).unwrap_or(Value::Null);
    let projected = super::project_planned(ir, &design, &mut report);
    let index = states::StateIndex::new(ir);
    let unmoved = |step: &str, body: &str| index.input_body_unmoved(step, body);
    let mut out = Map::new();
    out.insert("schema".into(), json!(SCHEMA));
    out.insert("source".into(), json!({"format": format, "name": name}));
    out.insert("units".into(), json!({"length": "mm", "angle": "rad"}));
    out.insert("parameters".into(), parameter_rows(ir, &design));

    let values: Values<'_> = super::json::rows(&design, "parameters")
        .filter_map(|row| Some((text(row, "id")?, payload(row.get("value")?).as_f64()?)))
        .filter(|(_, value)| value.is_finite())
        .collect();
    let (rows, plan) = match projected {
        Some((rows, _, Some(plan))) => (rows, plan),
        other => {
            // Without a plan there is no order to hand over. The report holds the reason.
            let reason = report
                .losses()
                .iter()
                .find(|loss| loss.severity != Severity::Info)
                .map_or_else(
                    || "the file holds no feature history".to_owned(),
                    |loss| loss.detail.clone(),
                );
            out.insert("state".into(), json!("none"));
            out.insert("reason".into(), json!(reason));
            // A design saved without history can still hold sketches.
            let rows = other.map_or(Value::Null, |(rows, _, _)| rows);
            out.insert(
                "sketches".into(),
                sketch_rows(&BTreeMap::new(), &values, &rows),
            );
            out.insert("steps".into(), json!([]));
            out.insert("bodies".into(), body_rows(ir, &BTreeMap::new()));
            return Value::Object(out);
        }
    };
    let source = Source {
        design: &design,
        plan: &plan,
        unmoved: &unmoved,
        sketches: super::json::rows(&rows, "sketches")
            .filter_map(|row| Some((text(row, "id")?, row)))
            .collect(),
        curves: super::json::rows(&rows, "sketch_entities")
            .filter_map(|row| Some((text(row, "id")?, row)))
            .collect(),
        values: &values,
    };
    let steps = steps::list(&source, &rows);
    let unread = steps
        .iter()
        .any(|step| step.pointer("/operation/kind").and_then(Value::as_str) == Some("unread"));
    let mut makers = BTreeMap::new();
    for step in &steps {
        let id = text(step, "id").unwrap_or_default();
        for body in step
            .get("makes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            makers.insert(body.to_owned(), id.to_owned());
        }
    }
    out.insert(
        "state".into(),
        json!(if unread { "partial" } else { "read" }),
    );
    out.insert(
        "sketches".into(),
        sketch_rows(&plan.sketch_features, &values, &rows),
    );
    out.insert("steps".into(), json!(steps));
    out.insert("bodies".into(), body_rows(ir, &makers));
    Value::Object(out)
}

/// Every parameter with its value in the document's units. The expression and what it reads are
/// left out when the design does not state them completely.
fn parameter_rows(ir: &CadIr, design: &Value) -> Value {
    let read = super::parameters(ir);
    let read: BTreeMap<&str, &super::Parameter> =
        read.iter().map(|row| (row.id.as_str(), row)).collect();
    json!(rows(design, "parameters")
        .filter_map(|row| {
            let id = text(row, "id")?;
            let known = read.get(id);
            let mut out = Map::new();
            out.insert("id".into(), json!(id));
            let name = known
                .map(|known| known.entry.name.as_str())
                .or_else(|| text(row, "name"));
            if let Some(name) = name.filter(|name| !name.is_empty()) {
                out.insert("name".into(), json!(name));
            }
            if let Some(owner) = row
                .get("owner")
                .filter(|owner| kind(owner) == Some("feature"))
                .and_then(|owner| payload(owner).as_str())
            {
                out.insert("step".into(), json!(owner));
            }
            let value = row.get("value").map(payload).filter(|v| !v.is_null());
            out.insert("value".into(), value.cloned().unwrap_or(Value::Null));
            if let Some(known) = known {
                let unit = match known.entry.unit {
                    Some("mm") => "mm",
                    Some("deg" | "rad") => "rad",
                    _ => "none",
                };
                out.insert("unit".into(), json!(unit));
                if !known.entry.expression.is_empty() {
                    out.insert("expression".into(), json!(known.entry.expression));
                }
                if !known.dependencies.is_empty() {
                    out.insert("reads".into(), json!(known.dependencies));
                }
            }
            Some(Value::Object(out))
        })
        .collect::<Vec<_>>())
}

/// The bodies of the final shape, with the last step that made or changed each.
fn body_rows(ir: &CadIr, makers: &BTreeMap<String, String>) -> Value {
    use cadmpeg_ir::topology::BodyKind;
    json!(ir
        .geometry
        .bodies
        .iter()
        .map(|body| {
            let mut out = Map::new();
            out.insert("id".into(), json!(body.id.as_str()));
            if let Some(name) = &body.name {
                out.insert("name".into(), json!(name));
            }
            out.insert(
                "kind".into(),
                json!(match body.kind {
                    BodyKind::Solid => "solid",
                    BodyKind::Sheet => "surface",
                    BodyKind::Wire => "wire",
                    BodyKind::General => "mixed",
                }),
            );
            if let Some(step) = makers.get(body.id.as_str()) {
                out.insert("step".into(), json!(step));
            }
            Value::Object(out)
        })
        .collect::<Vec<_>>())
}

/// The sketches, with the step that carries each.
fn sketch_rows(carriers: &BTreeMap<String, String>, values: &Values<'_>, rows_: &Value) -> Value {
    let mut curves: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for row in rows(rows_, "sketch_entities") {
        let (Some(sketch), Some(id)) = (text(row, "sketch"), text(row, "id")) else {
            continue;
        };
        let mut curve = geometry::flat_curve(row.get("geometry").unwrap_or(&Value::Null));
        if let Some(fields) = curve.as_object_mut() {
            fields.insert("id".into(), json!(id));
            fields.insert(
                "construction".into(),
                json!(row.get("construction").and_then(Value::as_bool) == Some(true)),
            );
        }
        curves.entry(sketch).or_default().push(curve);
    }
    let mut constraints: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for row in rows(rows_, "sketch_constraints") {
        if let Some(sketch) = text(row, "sketch") {
            constraints
                .entry(sketch)
                .or_default()
                .push(steps::constraint(values, row));
        }
    }
    json!(rows(rows_, "sketches")
        .filter_map(|row| {
            let id = text(row, "id")?;
            let mut out = Map::new();
            out.insert("id".into(), json!(id));
            if let Some(name) = text(row, "name") {
                out.insert("name".into(), json!(name));
            }
            if let Some(step) = carriers.get(id) {
                out.insert("step".into(), json!(step));
            }
            out.insert(
                "plane".into(),
                row.pointer("/placement/frame")
                    .and_then(geometry::frame)
                    .unwrap_or(Value::Null),
            );
            out.insert(
                "curves".into(),
                json!(curves.remove(id).unwrap_or_default()),
            );
            out.insert(
                "constraints".into(),
                json!(constraints.remove(id).unwrap_or_default()),
            );
            Some(Value::Object(out))
        })
        .collect::<Vec<_>>())
}
