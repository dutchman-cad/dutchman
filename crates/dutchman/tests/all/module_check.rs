//! `dutchman module check`: the report, its JSON, and its exit code. The modules that pass and
//! fail each point are tried in examples/module-summary/tests/check.rs.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn check(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dutchman"))
        .args(["module", "check"])
        .args(args)
        .output()
        .unwrap()
}

fn json_of(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|err| {
        panic!(
            "{err}: {} / {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

fn points(report: &Value) -> &Vec<Value> {
    report["points"].as_array().unwrap()
}

fn point<'a>(report: &'a Value, id: &str) -> &'a Value {
    points(report).iter().find(|p| p["id"] == id).unwrap()
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures")
        .join(name)
}

#[test]
fn a_program_that_is_not_there_fails_the_first_point_and_the_exit_code() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("dutchman-nothing");
    let output = check(&[missing.to_str().unwrap(), "--json"]);
    assert!(!output.status.success());
    let report = json_of(&output);
    assert_eq!(report["schema"], "dutchman.module-check/1");
    assert_eq!(report["ok"], false);
    assert!(report["module"].is_null());
    assert!(report["program"].is_null());
    assert!(report["design"].is_null());
    assert_eq!(report["counts"]["failed"], 1);
    assert_eq!(report["counts"]["passed"], 0);
    assert_eq!(
        report["counts"]["not_checked"].as_u64().unwrap(),
        u64::try_from(points(&report).len() - 1).unwrap()
    );
    let first = point(&report, "program.found");
    assert_eq!(first["result"], "failed");
    assert!(!first["message"].as_str().unwrap().is_empty());
    for other in points(&report).iter().skip(1) {
        assert_eq!(other["result"], "not_checked", "{other}");
        assert!(!other["message"].as_str().unwrap().is_empty(), "{other}");
    }
}

#[test]
fn the_text_names_each_point_and_counts_them() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("dutchman-nothing");
    let output = check(&[missing.to_str().unwrap()]);
    assert!(!output.status.success());
    // The report is the answer, so it is on standard output.
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("[FAILED] The program is found"), "{text}");
    assert!(text.contains("[not checked] "), "{text}");
    assert!(text.contains("0 passed, 1 failed, "), "{text}");
    assert!(text.contains("the built-in sample design"), "{text}");
}

#[test]
fn a_design_file_is_handed_to_the_module_in_place_of_the_sample() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("dutchman-nothing");
    let design = fixture("generated_unit_cube.f3d");
    let output = check(&[
        missing.to_str().unwrap(),
        "--file",
        design.to_str().unwrap(),
        "--json",
    ]);
    let report = json_of(&output);
    assert_eq!(report["design"], design.display().to_string());
}

#[test]
fn a_design_that_cannot_be_read_is_an_error_and_starts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("dutchman-nothing");
    let output = check(&[
        missing.to_str().unwrap(),
        "--file",
        dir.path().join("none.f3d").to_str().unwrap(),
        "--json",
    ]);
    assert!(!output.status.success());
    let report = json_of(&output);
    assert_eq!(report["ok"], false);
    assert!(!report["message"].as_str().unwrap().is_empty());
    assert!(points(&report).is_empty());
}

#[cfg(unix)]
#[test]
fn a_program_that_refuses_is_started_and_its_words_are_shown() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("dutchman-scripted");
    std::fs::write(
        &program,
        "#!/bin/sh\ncase \"$1\" in\n  info) echo '{\"schema\":\"dutchman.module-info/1\",\"name\":\"scripted\",\"version\":\"1.2.3\",\"interface\":1,\"writes\":[\"txt\"]}';;\n  write) echo '{\"ok\":false,\"message\":\"no thanks\"}'; exit 1;;\nesac\n",
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut report = Value::Null;
    // A program written a moment ago can be "busy" while another test starts a process.
    for _ in 0..30 {
        let output = check(&[program.to_str().unwrap(), "--json"]);
        assert!(!output.status.success());
        report = json_of(&output);
        if !report.to_string().contains("busy") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(report["module"]["name"], "scripted");
    assert_eq!(report["module"]["version"], "1.2.3");
    for id in [
        "info.run",
        "info.schema",
        "info.version",
        "refusal.exit",
        "refusal.message",
    ] {
        assert_eq!(point(&report, id)["result"], "passed", "{id}");
    }
    let run = point(&report, "write.run");
    assert_eq!(run["result"], "failed");
    assert!(run["message"].as_str().unwrap().contains("no thanks"));
    assert_eq!(point(&report, "file.exists")["result"], "not_checked");
    assert_eq!(report["ok"], false);
}

#[cfg(unix)]
#[test]
fn assemblies_in_info_must_be_true_or_false() {
    use std::os::unix::fs::PermissionsExt;
    for (said, result) in [("true", "passed"), ("\"yes\"", "failed")] {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("dutchman-scripted");
        std::fs::write(
            &program,
            format!("#!/bin/sh\ncase \"$1\" in\n  info) echo '{{\"schema\":\"dutchman.module-info/1\",\"name\":\"scripted\",\"version\":\"1.2.3\",\"interface\":1,\"writes\":[\"txt\"],\"assemblies\":{said}}}';;\n  write) echo '{{\"ok\":false}}'; exit 1;;\nesac\n"),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut report = Value::Null;
        for _ in 0..30 {
            report = json_of(&check(&[program.to_str().unwrap(), "--json"]));
            if !report.to_string().contains("busy") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(
            point(&report, "info.assemblies")["result"],
            result,
            "{said}"
        );
    }
}
