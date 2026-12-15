//! Feed projected operands to the lane's counts-only plane diagnostic.
use dutchman_core::{design_history, read, Format, Report};
use std::path::Path;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let input = std::env::args()
        .nth(1)
        .ok_or("supply a SolidWorks part path")?;
    let model = read(
        Format::SolidWorksPart,
        Path::new(&input),
        &mut Report::default(),
    )?;
    let projected = design_history::project(&model.ir, &mut Report::default());
    serde_json::to_writer(std::io::stdout(), &projected.map(|(rows, _)| rows))?;
    Ok(())
}
