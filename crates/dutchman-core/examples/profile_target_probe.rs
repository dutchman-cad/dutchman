//! Worker-only diagnostic. Raw output must stay under .lane/.
use dutchman_core::{design_history, read, Format, Report};
use serde_json::{json, Value};
use std::path::Path;

fn contains_refusal(value: &Value) -> bool {
    match value {
        Value::Object(fields) => {
            fields
                .get("projection_reason")
                .and_then(Value::as_str)
                .is_some_and(|reason| reason.contains("profile target kind native"))
                || fields.values().any(contains_refusal)
        }
        Value::Array(items) => items.iter().any(contains_refusal),
        _ => false,
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for (part, input) in std::env::args().skip(1).enumerate() {
        let model = match read(
            Format::FusionArchive,
            Path::new(&input),
            &mut Report::default(),
        ) {
            Ok(model) => model,
            Err(_) => {
                eprintln!("part {} decode_failed", part + 1);
                continue;
            }
        };
        let projected = design_history::project(&model.ir, &mut Report::default());
        let Some((rows, _)) = projected else {
            continue;
        };
        if !contains_refusal(&rows) {
            continue;
        }
        let index = design_history::states::StateIndex::new(&model.ir);
        let states: Vec<_> = model
            .ir
            .design
            .features
            .iter()
            .map(|feature| {
                let id = feature.id.as_str();
                json!({"feature":id,"input":index.input_topology(id)})
            })
            .collect();
        // Serialize CADIR through its public wire to include the legacy model operands.
        // This file contains private data and is never emitted to the job log.
        let wire = serde_json::to_value(&model.ir)?;
        serde_json::to_writer(
            std::io::stdout(),
            &json!({"part":part+1,
            "design":wire.get("design"),"model":wire.get("model"),
            "native":wire.get("native"),"projection":rows,"states":states}),
        )?;
        println!();
    }
    Ok(())
}
