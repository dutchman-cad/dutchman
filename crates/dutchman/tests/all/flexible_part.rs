//! A flexible part of a SolidWorks assembly, from the file to the exit code.
// Tests run their programs directly.
#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

#[test]
fn a_flexible_part_is_named_and_the_exit_code_says_incomplete() {
    let _integration_test = crate::parallel_test();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../dutchman-core/tests/fixtures");
    let dir = tempfile::tempdir().unwrap();
    for (source, name) in [
        ("flexible_cubes.sldasm", "flexible_cubes.sldasm"),
        ("solidworks_cube_default.sldprt", "solidworks_cube.sldprt"),
    ] {
        std::fs::copy(fixtures.join(source), dir.path().join(name)).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_dutchman"))
        .env("DUTCHMAN_NO_TRASH", "1")
        // Never pick up a SolidCraft installed on the test machine.
        .env("DUTCHMAN_SOLIDCRAFT_SEARCH", "none")
        .arg("convert")
        .arg(dir.path().join("flexible_cubes.sldasm"))
        .arg("-o")
        .arg(dir.path().join("flexible.sc"))
        .args(["--json", "--quiet", "--yes"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|why| panic!("{why}: {}", String::from_utf8_lossy(&out.stderr)));
    assert_eq!(out.status.code(), Some(3), "{report}");
    assert_eq!(report["ok"], false);
    let parts = report["missing_geometry"]["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 1, "{parts:?}");
    assert_eq!(parts[0]["name"], "Second-1");
    assert_eq!(parts[0]["flexible_part"], true);
}
