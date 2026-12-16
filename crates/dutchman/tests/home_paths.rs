//! Synthetic paths only; subprocess environments avoid changing HOME in parallel tests.
#![allow(clippy::unwrap_used, clippy::disallowed_methods)]

use std::process::Command;

#[test]
fn reports_shorten_home_only_in_text() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("synthetic-home");
    std::fs::create_dir_all(&home).unwrap();
    let input = home.join("empty.step");
    std::fs::write(&input, b"").unwrap();
    for command in ["convert", "convert-all", "diagnose"] {
        let run = |json: bool| {
            let mut child = Command::new(env!("CARGO_BIN_EXE_dutchman"));
            child.env("HOME", &home).env("USERPROFILE", &home);
            child.arg(command).arg(&input);
            if command == "convert-all" {
                child.arg("--out-dir").arg(home.join("converted"));
            } else if command == "diagnose" {
                let folder = if json {
                    "diagnostic-json"
                } else {
                    "diagnostic-text"
                };
                child.arg("--out").arg(home.join(folder));
            }
            if json {
                child.arg("--json");
            }
            child.output().unwrap()
        };
        let output = run(false);
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!text.contains(home.to_str().unwrap()), "{command}: {text}");
        let output = run(true);
        let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let encoded_home = serde_json::to_string(home.to_str().unwrap()).unwrap();
        let encoded_home = encoded_home.trim_matches('"');
        assert!(
            value.to_string().contains(encoded_home),
            "{command}: {value}"
        );
    }
}
