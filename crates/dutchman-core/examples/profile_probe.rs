//! Decode through cadmpeg, then expose design records and projection totals to lane tooling.
use dutchman_core::{design_history, read, Format, Report};
use serde_json::json;
use std::path::Path;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let input = std::env::args().nth(1).ok_or("provide a Fusion path")?;
    let format = if input.to_ascii_lowercase().ends_with(".f3z") {
        Format::FusionMultiDocument
    } else {
        Format::FusionArchive
    };
    let model = read(format, Path::new(&input), &mut Report::default())?;
    let index = design_history::states::StateIndex::new(&model.ir);
    let states: Vec<_> = model
        .ir
        .design
        .features
        .iter()
        .filter_map(|feature| index.input_topology(feature.id.as_str()))
        .collect();
    let projected = design_history::project(&model.ir, &mut Report::default());
    let summary = projected.as_ref().map(|(_, p)| {
        json!({
            "mode":"design", "mapped":p.features.saturating_sub(p.unprojected),
            "blocked":p.unprojected
        })
    });
    serde_json::to_writer(
        std::io::stdout(),
        &json!({
            "design":model.ir.design, "summary":summary, "states":states,
            "projection":projected.map(|(value, _)| value)
        }),
    )?;
    Ok(())
}
