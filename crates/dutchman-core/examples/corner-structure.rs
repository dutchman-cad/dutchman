//! Local measurement companion: print structure only for corner-style blockers.
use std::path::Path;

use dutchman_core::{Format, Report};
use serde_json::{json, Map, Value};

fn structure(value: &Value) -> Value {
    match value {
        Value::Object(fields) => {
            let mut out = Map::new();
            for (key, value) in fields {
                let shape = if key == "kind" {
                    // Native kind text can contain source names; emit only known enums.
                    match value.as_str() {
                        Some(
                            kind @ ("fillet" | "chamfer" | "native" | "edges" | "faces"
                            | "rolling_ball" | "setback" | "radius" | "chord" | "variable"
                            | "constant" | "circular" | "literal" | "input" | "named"
                            | "edge" | "entity" | "bounded" | "distance" | "distances"
                            | "distance_angle" | "historical" | "unresolved"),
                        ) => json!(kind),
                        _ => json!("<other enum>"),
                    }
                } else if matches!(
                    key.as_str(),
                    "native_options" | "source_settings" | "parameters" | "resolved_in"
                ) {
                    // These are maps keyed by source data rather than schema fields.
                    json!({})
                } else {
                    structure(value)
                };
                out.insert(key.clone(), shape);
            }
            Value::Object(out)
        }
        Value::Array(items) => {
            let mut shapes = Vec::new();
            for item in items {
                let shape = structure(item);
                if !shapes.contains(&shape) {
                    shapes.push(shape);
                }
            }
            Value::Array(shapes)
        }
        _ => Value::Null,
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let input = args.next().ok_or("input path is required")?;
    let report_path = args.next().ok_or("report path is required")?;
    let report: Value = serde_json::from_slice(&std::fs::read(report_path)?)?;
    let Some(features) = report
        .pointer("/history/features")
        .and_then(Value::as_array)
    else {
        return Ok(());
    };
    let blocked: Vec<_> = features
        .iter()
        .filter(|row| {
            row.get("reason").and_then(Value::as_str).is_some_and(|r| {
                r.contains("corner_style")
                    || r.contains("corner style")
                    || r.contains("fillet corners")
            })
        })
        .collect();
    if blocked.is_empty() {
        return Ok(());
    }
    let model = dutchman_core::read(
        Format::FusionArchive,
        Path::new(&input),
        &mut Report::default(),
    )?;
    let design = serde_json::to_value(&model.ir.design)?;
    for row in blocked {
        let source = row.get("source_id").and_then(Value::as_str);
        let operation = design
            .get("features")
            .and_then(Value::as_array)
            .and_then(|features| {
                features.iter().find(|feature| {
                    source.is_some() && feature.get("id").and_then(Value::as_str) == source
                })
            })
            .and_then(|feature| feature.pointer("/definition/operation"));
        println!(
            "{}",
            json!({
                "row_kind": structure(&json!({"kind":row.get("kind")})),
                "operation_structure": operation.map(structure),
            })
        );
    }
    Ok(())
}
