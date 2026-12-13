//! Run through lanejob/probe.sh. Never print the source path or decoding errors.
use dutchman_core::{Format, Report};
use dutchman_solidcraft::SolidCraftWriter;

fn main() {
    let Some(input) = std::env::args_os().nth(1) else {
        eprintln!("pass one design to probe");
        std::process::exit(2);
    };
    let input = std::path::Path::new(&input);
    let Some(format) = Format::from_path(input) else {
        eprintln!("source format not supported yet");
        std::process::exit(1);
    };
    let Ok(model) = dutchman_core::read(format, input, &mut Report::default()) else {
        eprintln!("source could not be read; details withheld");
        std::process::exit(1);
    };
    let probe = SolidCraftWriter::new().probe_profiles(&model);
    match serde_json::to_string_pretty(&probe) {
        Ok(text) => println!("{text}"),
        Err(_) => {
            eprintln!("probe report unavailable");
            std::process::exit(1);
        }
    }
}
