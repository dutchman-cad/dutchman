//! Counts-only diagnostic; no source identity or geometry is printed.
use dutchman_core::{design_history::imported, Format, Report};
use std::path::Path;
fn main() {
    let value = std::env::args_os()
        .nth(1)
        .and_then(|path| {
            dutchman_core::read(
                Format::SolidWorksPart,
                Path::new(&path),
                &mut Report::default(),
            )
            .ok()
        })
        .map(|model| imported::probe(&model.ir))
        .unwrap_or_else(|| serde_json::json!([]));
    println!("{value}");
}
