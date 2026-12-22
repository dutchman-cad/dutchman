//! Summary contract tests. Synthetic workers isolate reporting from native decoding.
#![cfg(unix)]
#![allow(clippy::disallowed_methods, clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::Value;
use std::path::Path;

fn normalize(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                match key.as_str() {
                    "version" | "commit" | "os" | "arch" => *value = "<identity>".into(),
                    "elapsed_ms" => *value = 0.into(),
                    _ => normalize(value),
                }
            }
        }
        Value::Array(values) => values.iter_mut().for_each(normalize),
        _ => {}
    }
}

fn golden(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/batch-summary")
        .join(name);
    if std::env::var_os("DUTCHMAN_UPDATE_GOLDEN").is_some_and(|value| value == "1") {
        std::fs::write(&path, actual).unwrap();
    }
    assert_eq!(std::fs::read_to_string(path).unwrap(), actual);
}

fn documented(value: &Value) {
    let docs = include_str!("../../../../docs/json.md");
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                assert!(
                    docs.contains(&format!("`{key}`")),
                    "undocumented JSON field: {key}"
                );
                documented(value);
            }
        }
        Value::Array(values) => values.iter().for_each(documented),
        _ => {}
    }
}

#[test]
fn convert_all_summary_goldens() {
    let _integration_test = crate::parallel_test();
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let samples: Vec<Value> =
        serde_json::from_str(include_str!("../batch-summary/worker-results.json")).unwrap();
    let mut inputs = Vec::new();
    let mut script = String::from("#!/bin/sh\ncase \"$2\" in\n");
    for sample in &samples {
        let name = sample["input"]["path"].as_str().unwrap();
        let input = dir.path().join(name);
        std::fs::write(&input, b"synthetic worker input").unwrap();
        inputs.push(input);
        script.push_str(&format!(
            "*{name}) cat <<'REPORT'\n{sample}\nREPORT\n;;\n"
        ));
    }
    script.push_str("*) exit 2;;\nesac\n");
    let worker = dir.path().join("worker");
    std::fs::write(&worker, script).unwrap();
    std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o700)).unwrap();
    let options = dutchman::ConvertOptions {
        no_verify: true,
        ..Default::default()
    };
    let settings = dutchman::batch::Settings {
        jobs: std::num::NonZeroUsize::new(1),
        worker: Some(worker),
        ..Default::default()
    };
    let mut report =
        dutchman::batch::convert_all(&inputs, &dir.path().join("out"), &options, &settings)
            .unwrap();
    assert_eq!(report["results"].as_array().unwrap().len(), 3);
    assert_eq!(report["converted"], 2);
    assert_eq!(report["failed"], 1);
    assert_eq!(report["ok"], false);
    normalize(&mut report);
    documented(&report);
    golden("summary.txt", &dutchman::batch::text(&report, false));
    golden(
        "summary.json",
        &(serde_json::to_string_pretty(&report).unwrap() + "\n"),
    );
}
