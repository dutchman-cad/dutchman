//! JSON reports are single documents; Watch and Sync retain their event streams.
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::process::{Command, Stdio};

#[test]
fn every_json_command_preserves_its_stdout_format() {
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
        let valid = if matches!(args.first(), Some(&"watch" | &"sync")) {
            std::str::from_utf8(&output.stdout).is_ok_and(|stdout| {
                stdout.lines().all(|line| {
                    serde_json::from_str::<serde_json::Value>(line)
                        .is_ok_and(|value| value.is_object())
                })
            })
        } else {
            serde_json::from_slice::<serde_json::Value>(&output.stdout).is_ok()
        };
        assert!(
            valid,
            "{args:?}: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn watch_and_sync_keep_multiple_events_on_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("inbox");
    let links = dir.path().join("links");
    std::fs::create_dir(&inbox).unwrap();
    std::fs::create_dir(&links).unwrap();
    for name in ["first", "second"] {
        std::fs::write(inbox.join(format!("{name}.f3d")), b"synthetic input").unwrap();
        std::fs::write(links.join(format!("{name}.sc.link.json")), b"{}").unwrap();
    }
    for (args, schema) in [
        (
            vec![
                "watch",
                "inbox",
                "--out-dir",
                "watched",
                "--once",
                "--settle",
                "0",
                "--no-verify",
            ],
            "dutchman.watch-event/1",
        ),
        (vec!["sync", "links"], "dutchman.sync-event/1"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_dutchman"))
            .args(&args)
            .arg("--json")
            .current_dir(dir.path())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let stdout = std::str::from_utf8(&output.stdout).unwrap();
        let events: Vec<serde_json::Value> = stdout
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(events.len(), 2, "{args:?}: {stdout}");
        for event in events {
            assert!(event.is_object());
            assert_eq!(event["schema"], schema);
        }
    }
}
