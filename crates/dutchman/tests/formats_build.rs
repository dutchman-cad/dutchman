//! `dutchman formats --json` can differ by build. With the optional electronics module
//! installed, the circuit board row changes `status` and `converts`; nothing else does.
//! The module here is a shell script that answers `info` the way the real one does.
// Tests run their programs directly.
#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
#![cfg(target_os = "linux")]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

/// The fields of the circuit board row that depend on the module being installed.
const MODULE_FIELDS: &[&str] = &["status", "converts"];

fn install_module(dir: &Path) {
    let script = r#"#!/bin/sh
case "$1" in
info) echo '{"schema":"dutchman.module-info/1","name":"electronics","display_name":"Electronics","version":"0.1.0","repository":"x","interface":1,"extensions":["PcbDoc","kicad_pcb"],"formats":[]}' ;;
esac
"#;
    let mut temporary = tempfile::NamedTempFile::new_in(dir).unwrap();
    temporary.write_all(script.as_bytes()).unwrap();
    temporary.as_file().sync_all().unwrap();
    let temporary = temporary.into_temp_path();
    std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::rename(&temporary, dir.join("dutchman-electronics")).unwrap();
}

/// The listing with `module_dir` (when given) first on PATH and no per-user modules folder.
fn formats(module_dir: Option<&Path>, user_dir: &Path) -> Value {
    let path = match module_dir {
        Some(dir) => format!("{}:/usr/bin:/bin", dir.display()),
        None => "/usr/bin:/bin".to_owned(),
    };
    let mut retries = 0;
    let child = loop {
        match Command::new(env!("CARGO_BIN_EXE_dutchman"))
            .args(["formats", "--json"])
            .env("PATH", &path)
            .env("DUTCHMAN_USER_DIR", user_dir)
            .env("DUTCHMAN_NO_TRASH", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy && retries < 5 => {
                retries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            result => break result.unwrap(),
        }
    };
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn row<'a>(listing: &'a Value, id: &str) -> &'a Value {
    listing["formats"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == id)
        .unwrap()
}

#[test]
fn only_the_documented_fields_differ_with_the_electronics_module() {
    let dir = tempfile::tempdir().unwrap();
    let user = tempfile::tempdir().unwrap();
    install_module(dir.path());

    let without = formats(None, user.path());
    let with = formats(Some(dir.path()), user.path());

    // The circuit board row differs in exactly the documented fields.
    let (a, b) = (row(&without, "module_board"), row(&with, "module_board"));
    assert_eq!(a["status"], "not_supported");
    assert_eq!(b["status"], "converts");
    assert_ne!(a["converts"], b["converts"]);
    let (a, b) = (a.as_object().unwrap(), b.as_object().unwrap());
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
    for (key, value) in a {
        if !MODULE_FIELDS.contains(&key.as_str()) {
            assert_eq!(value, &b[key], "`{key}` must not depend on the module");
        }
    }

    // Everything else in the listing is the same.
    let strip = |listing: &Value| {
        let mut listing = listing.clone();
        let rows = listing["formats"].as_array_mut().unwrap();
        rows.retain(|f| f["id"] != "module_board");
        listing
    };
    assert_eq!(strip(&without), strip(&with));
    assert_eq!(
        without["formats"].as_array().unwrap().len(),
        with["formats"].as_array().unwrap().len()
    );

    // The `freecad` feature is the other build switch; the row follows it, module or not.
    let freecad = row(&with, "freecad_document");
    if cfg!(feature = "freecad") {
        assert_eq!(freecad["status"], "converts");
    } else {
        assert_eq!(freecad["status"], "not_supported");
        assert!(freecad["converts"]
            .as_str()
            .unwrap()
            .starts_with("left out of this build"));
    }
}
