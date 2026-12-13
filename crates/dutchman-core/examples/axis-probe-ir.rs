//! Private lane diagnostic: decoded IR goes only to the caller's private output file.
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("missing input")?);
    let output = PathBuf::from(args.next().ok_or("missing output")?);
    let model = dutchman_core::read(
        dutchman_core::Format::FusionArchive,
        &input,
        &mut dutchman_core::Report::default(),
    )?;
    let wire = dutchman_core::ir_wire::to_value(&model.ir)?;
    serde_json::to_writer(std::fs::File::create(output)?, &wire)?;
    Ok(())
}
