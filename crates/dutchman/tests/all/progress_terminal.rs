//! Exercise terminal detection on Linux CI with real stderr descriptors.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::disallowed_methods)]

use std::process::Command;

fn progress(terminal: bool, flags: &[&str]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let binary = env!("CARGO_BIN_EXE_dutchman");
    let mut command = if terminal {
        let mut command = Command::new("python3");
        command
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/support/progress_pty.py"
            ))
            .arg(binary);
        command
    } else {
        Command::new(binary)
    };
    let out = command
        .env("DUTCHMAN_NO_TRASH", "1")
        .env("DUTCHMAN_SOLIDCRAFT_SEARCH", "none")
        .args(["convert", "--no-verify"])
        .args(flags)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../dutchman-core/tests/fixtures/generated_unit_cube.f3d"
        ))
        .arg(dir.path().join("cube.sc"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let (stdout, stderr) = if terminal {
        let capture: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(capture.get("code").unwrap(), 0, "{capture}");
        (
            capture.get("stdout").unwrap().as_str().unwrap().to_owned(),
            capture.get("stderr").unwrap().as_str().unwrap().to_owned(),
        )
    } else {
        (
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    };
    assert!(!stdout.contains("s elapsed"), "{stdout}");
    stderr
}

#[test]
fn progress_updates_one_line_only_when_stderr_is_a_terminal() {
    let _integration_test = crate::parallel_test();
    for flags in [vec![], vec!["--verbose"]] {
        let stderr = progress(true, &flags);
        // Multiple updates share a single line, terminated once on completion.
        let lines: Vec<_> = stderr
            .split('\n')
            .filter(|s| s.contains("s elapsed"))
            .collect();
        assert_eq!(lines.len(), 1, "{stderr:?}");
        assert!(
            lines.first().unwrap().matches('\r').count() > 1,
            "{stderr:?}"
        );
        assert!(!stderr.contains('\x1b'), "{stderr:?}");
    }
}

#[test]
fn redirected_progress_is_silent_unless_verbose_requests_plain_lines() {
    let _integration_test = crate::parallel_test();
    let stderr = progress(false, &[]);
    assert!(!stderr.contains("s elapsed"), "{stderr:?}");
    assert!(!stderr.contains('\r'), "{stderr:?}");
    let stderr = progress(false, &["--verbose"]);
    assert!(
        stderr.lines().filter(|s| s.contains("s elapsed")).count() > 1,
        "{stderr:?}"
    );
    assert!(!stderr.contains('\r'), "{stderr:?}");
    assert!(!stderr.contains('\x1b'), "{stderr:?}");
}

#[test]
fn quiet_suppresses_progress_on_terminals_and_when_redirected() {
    let _integration_test = crate::parallel_test();
    for terminal in [false, true] {
        for flags in [
            vec!["--quiet"],
            vec!["--quiet", "--verbose"],
            vec!["--quiet", "--json"],
        ] {
            let stderr = progress(terminal, &flags);
            assert!(!stderr.contains("s elapsed"), "{stderr:?}");
            assert!(!stderr.contains("dutchman.progress/1"), "{stderr:?}");
            assert!(!stderr.contains('\r'), "{stderr:?}");
        }
    }
}
