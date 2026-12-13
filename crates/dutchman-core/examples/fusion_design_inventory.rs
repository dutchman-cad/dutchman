//! Inspect decoded design records without reading native bytes outside cadmpeg.
use dutchman_core::{read, Format, Report};
use std::path::Path;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let input = std::env::args().nth(1).ok_or("provide a Fusion path")?;
    let format = if input.to_ascii_lowercase().ends_with(".f3z") {
        Format::FusionMultiDocument
    } else {
        Format::FusionArchive
    };
    let model = read(format, Path::new(&input), &mut Report::default())?;
    let index = dutchman_core::design_history::states::StateIndex::new(&model.ir);
    let states: Vec<_> = model
        .ir
        .design
        .features
        .iter()
        .filter_map(|feature| index.input_topology(feature.id.as_str()))
        .collect();
    let mut wire = serde_json::to_value(&model.ir)?;
    if let Some(fields) = wire.as_object_mut() {
        if let Ok((rows, _)) =
            dutchman_core::design_history::project(&model.ir, &mut Report::default())
        {
            fields.insert("lane_projection".into(), rows);
        }
        fields.insert(
            "lane_input_topologies".into(),
            serde_json::to_value(states)?,
        );
    }
    serde_json::to_writer(std::io::stdout(), &wire)?;
    Ok(())
}
