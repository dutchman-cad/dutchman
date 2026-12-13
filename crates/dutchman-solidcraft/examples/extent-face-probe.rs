//! Local private-file probe. All output is enums, booleans, ordinals, and counts.
use std::path::Path;

use dutchman_core::{Format, Report};
use serde_json::json;

fn main() {
    for (index, input) in std::env::args_os().skip(1).enumerate() {
        let mut report = Report::default();
        match dutchman_core::read(Format::FusionArchive, Path::new(&input), &mut report) {
            Ok(model) => {
                let events = dutchman_solidcraft::extent_face_probe(&model);
                println!(
                    "{}",
                    json!({"file":index + 1,"decode":"ok","events":events})
                );
            }
            Err(_) => println!("{}", json!({"file":index + 1,"decode":"error","events":[]})),
        }
    }
}
