//! Scratch: dump a native file's decoded CADIR as JSON for inspection.

use std::path::Path;
use std::process::ExitCode;

use dutchman_core::{Format, Report};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(input), Some(output)) = (args.first(), args.get(1)) else {
        eprintln!("usage: dump_ir <input.ipt> <out.json>");
        return ExitCode::FAILURE;
    };
    let mut report = Report::default();
    let model = match dutchman_core::read(Format::InventorPart, Path::new(input), &mut report) {
        Ok(model) => model,
        Err(err) => {
            eprintln!("read failed: {err}");
            return ExitCode::FAILURE;
        }
    };
    let wire = match serde_json::to_value(&model.ir) {
        Ok(wire) => wire,
        Err(err) => {
            eprintln!("cannot serialise the model: {err}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(err) = std::fs::write(output, serde_json::to_string_pretty(&wire).unwrap_or_default()) {
        eprintln!("write failed: {err}");
        return ExitCode::FAILURE;
    }
    for loss in report.losses() {
        eprintln!("{:?}", loss);
    }
    ExitCode::SUCCESS
}
