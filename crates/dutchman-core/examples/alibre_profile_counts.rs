//! Counts and structural states only; native decoding stays in cadmpeg.
use dutchman_core::{design_history, read, Format, Report};
use serde_json::{json, Value};
use std::path::Path;
fn state(value: Option<&Value>) -> &'static str {
    match value.and_then(|v| v.get("kind")).and_then(Value::as_str) {
        Some("named") => "named",
        Some("unread") => "unread",
        Some("apply") => "apply",
        Some("new_body") => "new_body",
        Some("join") => "join",
        Some("cut") => "cut",
        Some("intersect") => "intersect",
        None => "absent",
        _ => "other",
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    for (part, input) in std::env::args().skip(1).enumerate() {
        let model = read(
            Format::AlibrePart,
            Path::new(&input),
            &mut Report::default(),
        )?;
        let index = design_history::states::StateIndex::new(&model.ir);
        let design = serde_json::to_value(&model.ir.design)?;
        let projected = design_history::project(&model.ir, &mut Report::default());
        let mut features = Vec::new();
        for (position, feature) in design
            .get("features")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let operation = feature
                .pointer("/definition/operation")
                .unwrap_or(&Value::Null);
            let kind = match operation.get("kind").and_then(Value::as_str) {
                Some("extrude") => "extrude",
                Some("revolve") => "revolve",
                _ => continue,
            };
            let id = feature.get("id").and_then(Value::as_str).unwrap_or("");
            let reason = projected
                .as_ref()
                .and_then(|(rows, _)| rows.get("features"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find(|row| row.get("id").and_then(Value::as_str) == Some(id))
                .and_then(|row| row.pointer("/definition/value/value/projection_reason"))
                .and_then(Value::as_str);
            let refusal = match reason {
                None => "none at projection",
                Some(r) if r.contains("profile") || r.contains("boundary") => {
                    "profile mapping or boundary proof is not supported yet"
                }
                Some(r) if r.contains("target") || r.contains("Boolean") => {
                    "Boolean targets are not supported yet"
                }
                Some(_) => "another operand is not supported yet",
            };
            features.push(json!({"position":position,"kind":kind,
                "refusal":refusal,"profile":state(operation.pointer("/value/profile/picks")),
                "boolean":state(operation.pointer("/value/output/boolean")),
                "operation":state(operation.pointer("/value/output/boolean/op")),
                "targets":state(operation.pointer("/value/output/boolean/targets/picks")),
                "body_counts":index.body_counts(id)}));
        }
        println!(
            "{}",
            json!({"part":part+1,"features":features,"projection_available":projected.is_some()})
        );
    }
    Ok(())
}
