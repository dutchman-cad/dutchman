//! Every JSON command must leave stdout parseable as exactly one value.
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::process::{Command, Stdio};

#[test]
fn every_json_command_writes_one_document() {
    let dir = tempfile::tempdir().unwrap();
    // Synthetic undecodable input exercises ordinary failure reports without native data.
    std::fs::write(dir.path().join("part.f3d"), b"synthetic input").unwrap();
    std::fs::create_dir(dir.path().join("inbox")).unwrap();
    let cases: &[&[&str]] = &[
        &["version"],
        &["formats"],
        &["preflight", "part.f3d"],
        &["contents", "part.f3d"],
        &["inspect", "part.f3d"],
        &["convert", "part.f3d", "--no-verify"],
        &[
            "convert-all",
            "part.f3d",
            "--out-dir",
            "batch",
            "--no-verify",
        ],
        &["layers", "part.f3d"],
        &["doctor", "part.f3d", "--out", "doctor"],
        &["diagnose", "part.f3d", "--out", "diagnose"],
        &[
            "investigate",
            "part.f3d",
            "--out",
            "investigate",
            "--no-send",
            "--no-compare",
        ],
        &["repro", "part.f3d", "--out", "repro"],
        &["report", "--folder", "report"],
        &["onshape", "fetch", "not-a-url"],
        &["watch", "inbox", "--out-dir", "watched", "--once"],
        &["sync", "inbox"],
    ];
    for args in cases {
        let output = Command::new(env!("CARGO_BIN_EXE_dutchman"))
            .args(*args)
            .arg("--json")
            .current_dir(dir.path())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            serde_json::from_slice::<serde_json::Value>(&output.stdout).is_ok(),
            "{args:?}: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
