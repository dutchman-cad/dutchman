//! Counts and enum diagnostics only; decoding stays in cadmpeg.
use dutchman_core::{design_history, read, Format, Report};
use serde_json::{json, Value};
use std::path::Path;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    for input in std::env::args().skip(1) {
        let model = read(
            Format::from_path(Path::new(&input)).ok_or("file format is not supported yet")?,
            Path::new(&input),
            &mut Report::default(),
        )?;
        let projected = design_history::project(&model.ir, &mut Report::default());
        let design = serde_json::to_value(&model.ir.design)?;
        // Describe only record types and stated field names, never source labels or values.
        if let Some((projection, _)) = &projected {
            for row in projection
                .get("features")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if row
                    .pointer("/definition/value/value/projection_reason")
                    .is_none()
                {
                    continue;
                }
                let source = design
                    .get("features")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .find(|feature| feature.get("id") == row.get("id"));
                let operation = source.and_then(|feature| feature.pointer("/definition/operation"));
                let stated: Vec<_> = operation
                    .and_then(|operation| operation.get("value"))
                    .and_then(Value::as_object)
                    .into_iter()
                    .flat_map(|value| value.keys())
                    .collect();
                eprintln!(
                    "blocked native: kind={} design_type={} stated={}",
                    operation
                        .and_then(|op| op
                            .pointer("/value/kind")
                            .or_else(|| op.pointer("/value/family")))
                        .unwrap_or(&Value::Null),
                    operation
                        .and_then(|op| op.get("kind"))
                        .unwrap_or(&Value::Null),
                    serde_json::to_string(&stated)?
                );
            }
        }
        let index = design_history::states::StateIndex::new(&model.ir);
        let states: Vec<_> = model
            .ir
            .design
            .features
            .iter()
            .map(|f| {
                let id = f.id.as_str();
                json!({"feature":id,"input":index.input_topology(id),
                "made":index.made_by(id).iter().map(|b| &b.id).collect::<Vec<_>>()})
            })
            .collect();
        // This diagnostic is consumed by lanejob's bounded summary, never printed raw.
        serde_json::to_writer(
            std::io::stdout(),
            &json!({"file":input,"design":design,"states":states,
            "projection":projected.map(|(value, counts)| json!({"rows":value,"mapped":counts.features.saturating_sub(counts.unprojected),"blocked":counts.unprojected})).unwrap_or(Value::Null)}),
        )?;
        println!();
    }
    Ok(())
}
