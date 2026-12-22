//! Lane-only runner: numeric indexes and projection results, never source names or errors.
use dutchman_core::{Format, Report};
use dutchman_solidcraft::continuation_measure::measure;
use serde_json::{json, Value};
use std::path::Path;
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let Some(folder) = std::env::args_os().nth(1) else {
        return;
    };
    let input = std::path::PathBuf::from(folder);
    let mut files = if input.is_file() {
        vec![input]
    } else {
        let Ok(entries) = std::fs::read_dir(input) else {
            println!("MEASURE_ERROR input directory unavailable");
            return;
        };
        entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .collect::<Vec<_>>()
    };
    files.retain(|p| {
        matches!(p.extension().and_then(|s| s.to_str()), Some("f3d" | "f3z"))
            && p.file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
    });
    files.sort();
    for path in files {
        let number = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let result = std::panic::catch_unwind(|| run(&path));
        let row = match result {
            Ok(Ok((one, all))) => json!({"number":number, "one":one, "all":all}),
            Ok(Err(reason)) => json!({"number":number, "error":reason}),
            Err(_) => json!({"number":number, "error":"panic while reading"}),
        };
        println!("MEASURE\t{row}");
    }
}

/// One read, both modes. A part that cannot be measured keeps its place and its reason.
fn run(path: &Path) -> Result<(Vec<Value>, Vec<Value>), String> {
    let format = Format::from_path(path).ok_or("unknown format")?;
    let mut report = Report::default();
    let model = dutchman_core::read(format, path, &mut report).map_err(|e| format!("read: {e}"))?;
    let models = match &model.assembly {
        Some(assembly) => assembly.parts.iter().collect::<Vec<_>>(),
        None => vec![&model],
    };
    let sweep = |mode: &str| {
        std::env::set_var("DUTCHMAN_MEASURE_CONTINUE", mode);
        models
            .iter()
            .map(|part| {
                let measured = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    measure(part, report.losses())
                }));
                match measured {
                    Ok(Ok(row)) => json!(row),
                    Ok(Err(reason)) => json!({"error": reason}),
                    Err(_) => json!({"error": "panic while mapping"}),
                }
            })
            .collect::<Vec<_>>()
    };
    Ok((sweep("one"), sweep("all")))
}
