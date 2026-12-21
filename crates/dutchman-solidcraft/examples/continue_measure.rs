//! Lane-only runner: numeric indexes and projection results, never source names or errors.
use dutchman_core::{Format, Report};
use dutchman_solidcraft::continuation_measure::measure;
use serde_json::json;
use std::path::Path;
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let Some(folder) = std::env::args_os().nth(1) else { return; };
    let input = std::path::PathBuf::from(folder);
    let mut files = if input.is_file() { vec![input] } else {
        let Ok(entries) = std::fs::read_dir(input) else {
            println!("MEASURE_ERROR input directory unavailable"); return;
        };
        entries.filter_map(Result::ok).map(|e| e.path()).collect::<Vec<_>>()
    };
    files.retain(|p| matches!(p.extension().and_then(|s| s.to_str()), Some("f3d" | "f3z"))
        && p.file_stem().and_then(|s| s.to_str()).is_some_and(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())));
    files.sort();
    for path in files {
        let number = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let result = std::panic::catch_unwind(|| run(&path));
        match result {
            Ok(Some(parts)) => println!("MEASURE\t{}", json!({"number":number, "parts":parts})),
            _ => println!("MEASURE\t{}", json!({"number":number,"error":"read or projection unavailable"})),
        }
    }
}
fn run(path: &Path) -> Option<Vec<serde_json::Value>> {
    let format = Format::from_path(path)?;
    let mut report = Report::default();
    let model = dutchman_core::read(format, path, &mut report).ok()?;
    let models = if let Some(assembly) = &model.assembly { assembly.parts.iter().collect::<Vec<_>>() } else { vec![&model] };
    let mut results = Vec::new();
    for part in models {
        results.push(serde_json::to_value(measure(part, report.losses()).ok()?).ok()?);
    }
    Some(results)
}
