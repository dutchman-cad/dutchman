//! Anonymous diagnostics over decoded IR only; never prints a source path or error.
use dutchman_core::{read, Format, Report};
use std::path::Path;
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let input = std::env::args().nth(1).ok_or("input required")?;
    let format = if input.to_ascii_lowercase().ends_with(".f3z") {
        Format::FusionMultiDocument
    } else {
        Format::FusionArchive
    };
    let model = read(format, Path::new(&input), &mut Report::default())?;
    let document = serde_json::to_value(&model.ir)?;
    let design = document.get("design").ok_or("design unavailable")?;
    serde_json::to_writer_pretty(
        std::io::stdout(),
        &dutchman_core::design_history::sheet_boundary::probe(design),
    )?;
    Ok(())
}
fn main() {
    if run().is_err() {
        println!("{{\"probe\":\"unavailable\"}}");
        std::process::exit(1);
    }
}
