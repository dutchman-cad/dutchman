//! Reads one CAD file with dutchman-core and prints the rows of its design history.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use dutchman_core::{design_history, Error, Format, Report};

/// The readers follow deeply nested files, so give them more than a thread's usual stack.
const STACK: usize = 64 << 20;

fn main() -> ExitCode {
    let Some(input) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("Give a CAD file to read.");
        return ExitCode::from(2);
    };
    let reader = std::thread::Builder::new().stack_size(STACK);
    match reader.spawn(move || read(&input)).map(|run| run.join()) {
        Ok(Ok(Ok(summary))) => {
            println!("{summary}");
            ExitCode::SUCCESS
        }
        Ok(Ok(Err(error))) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
        Ok(Err(_)) | Err(_) => {
            eprintln!("The reader could not run.");
            ExitCode::FAILURE
        }
    }
}

fn read(input: &Path) -> Result<String, Error> {
    let format = Format::from_path(input).ok_or_else(|| Error::UnknownFormat {
        path: input.to_path_buf(),
    })?;
    // What could not be carried across is recorded in the report.
    let mut report = Report::default();
    let model = dutchman_core::read(format, input, &mut report)?;
    // Internal to Dutchman: these names and rows may change between releases.
    Ok(match design_history::project(&model.ir, &mut report) {
        Some((rows, _)) => format!("{rows:#}"),
        None => "No design history was read from this file.".to_owned(),
    })
}
