//! Restate decoded CADIR for the lane's local edge-drift probe. Never publish its output.
use dutchman_core::{Format, Report};
use std::{io::Write, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("pass an input path")?);
    let output = PathBuf::from(args.next().ok_or("pass a private output path")?);
    let format = Format::from_path(&input).ok_or("format not supported yet")?;
    let model = dutchman_core::read(format, &input, &mut Report::default())?;
    let wire = dutchman_core::ir_wire::to_value(&model.ir)?;
    let mut file = std::io::BufWriter::new(std::fs::File::create(output)?);
    serde_json::to_writer(&mut file, &wire)?;
    file.flush()?;
    Ok(())
}
