//! `dutchman module check`: the report, its JSON, and its exit code. The modules that pass and
//! fail each point are tried in examples/module-summary/tests/check.rs.

#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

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
fn the_flags_in_info_must_be_true_or_false() {
    use std::os::unix::fs::PermissionsExt;
    for (flag, said, result) in [
        ("assemblies", "true", "passed"),
        ("assemblies", "\"yes\"", "failed"),
        ("step_shapes", "true", "passed"),
        ("step_shapes", "\"yes\"", "failed"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("dutchman-scripted");
        std::fs::write(
            &program,
            format!("#!/bin/sh\ncase \"$1\" in\n  info) echo '{{\"schema\":\"dutchman.module-info/1\",\"name\":\"scripted\",\"version\":\"1.2.3\",\"interface\":1,\"writes\":[\"txt\"],\"{flag}\":{said}}}';;\n  write) echo '{{\"ok\":false}}'; exit 1;;\nesac\n"),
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
            point(&report, &format!("info.{flag}"))["result"],
            result,
            "{flag}: {said}"
        );
    }
}

/// `module check --json` of a scripted module that says `info` has `extra`, and that writes a file
/// and reports both steps of the sample assembly.
#[cfg(unix)]
fn check_scripted(extra: &str, args: &[&str]) -> (bool, Value) {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("dutchman-scripted");
    std::fs::write(
        &program,
        format!("#!/bin/sh\ncase \"$1\" in\n  info) echo '{{\"schema\":\"dutchman.module-info/1\",\"name\":\"scripted\",\"version\":\"1.2.3\",\"interface\":1,\"writes\":[\"txt\"]{extra}}}';;\n  write) test -f \"$2/assembly.json\" || {{ echo '{{\"ok\":false,\"message\":\"only assemblies\"}}'; exit 1; }}\n    echo hello > \"$4\"\n    echo '{{\"schema\":\"dutchman.module-written/1\",\"ok\":true,\"history\":\"none\",\"steps\":[{{\"id\":\"example:step#1\",\"outcome\":\"dropped\"}},{{\"id\":\"example:step#2\",\"outcome\":\"dropped\"}}]}}';;\nesac\n"),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut all = vec![program.to_str().unwrap(), "--json"];
    all.extend(args);
    for _ in 0..30 {
        let output = check(&all);
        let report = json_of(&output);
        // A program written a moment ago can be "busy" while another test starts a process.
        if !report.to_string().contains("busy") {
            return (output.status.success(), report);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the program stayed busy");
}

#[cfg(unix)]
#[test]
fn the_sample_assembly_goes_to_a_module_that_takes_assemblies() {
    let (_, report) = check_scripted(",\"assemblies\":true", &[]);
    for id in [
        "assembly.run",
        "assembly.reply",
        "assembly.file",
        "assembly.steps",
        "assembly.text",
        "assembly.untouched",
        "assembly.field",
    ] {
        let point = point(&report, id);
        assert_eq!(point["result"], "passed", "{point}");
    }
    assert_eq!(report["design_kind"], Value::Null);
    // It always reports the two steps of that sample, so it is wrong about any other assembly.
    let nested = point(&report, "assembly.nested");
    assert_eq!(nested["result"], "failed", "{nested}");
    assert!(nested["message"].as_str().unwrap().contains("1 of 1 steps"));
    // It refuses the sample part, which is a point of its own.
    assert_eq!(point(&report, "write.run")["result"], "failed");
    let (_, report) = check_scripted("", &[]);
    let point = point(&report, "assembly.run");
    assert_eq!(point["result"], "not_checked");
    assert!(point["message"].as_str().unwrap().contains("`info`"));
}

#[cfg(all(unix, feature = "freecad"))]
#[test]
fn an_assembly_file_goes_only_to_a_module_that_takes_assemblies() {
    let design = fixture("core_design_product.FCStd");
    let args = ["--file", design.to_str().unwrap()];
    let (ended_well, report) = check_scripted("", &args);
    assert!(!ended_well);
    assert_eq!(report["ok"], false);
    assert_eq!(report["design_kind"], "assembly");
    assert_eq!(report["counts"]["failed"], 0);
    let message = report["message"].as_str().unwrap();
    assert!(message.contains("takes assemblies"), "{message}");
    assert_eq!(point(&report, "write.run")["result"], "not_checked");
    let (_, report) = check_scripted(",\"assemblies\":true", &args);
    assert_eq!(report["message"], Value::Null);
    assert_eq!(report["design_kind"], "assembly");
    assert_eq!(point(&report, "assembly.run")["result"], "passed");
}

#[cfg(unix)]
#[test]
fn an_interrupt_stops_the_module_and_what_it_started() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("dutchman-scripted");
    let file = dir.path().join("pids");
    let path = file.display();
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\nsleep 120 &\necho $$ $! > '{path}.new'\nmv '{path}.new' '{path}'\nwait\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let start = || {
        Command::new(env!("CARGO_BIN_EXE_dutchman"))
            .args(["module", "check", program.to_str().unwrap()])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut dutchman = start();
    while !file.exists() {
        assert!(Instant::now() < deadline, "the module did not start");
        // A program written a moment ago can be "busy" while another test starts a process.
        if dutchman.try_wait().unwrap().is_some() {
            dutchman = start();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // Only Dutchman gets the signal, as from a terminal: the module is not in its group.
    let sent = Command::new("kill")
        .args(["-INT", &dutchman.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    dutchman.wait().unwrap();
    let pids = std::fs::read_to_string(&file).unwrap();
    assert_eq!(pids.split_whitespace().count(), 2, "{pids}");
    let deadline = Instant::now() + Duration::from_secs(20);
    for pid in pids.split_whitespace() {
        loop {
            let listed = Command::new("ps")
                .args(["-o", "stat=", "-p", pid])
                .output()
                .unwrap();
            let state = String::from_utf8_lossy(&listed.stdout).trim().to_owned();
            if state.is_empty() || state.starts_with('Z') {
                break;
            }
            assert!(Instant::now() < deadline, "{pid} runs on");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_signal_ignored_at_the_start_stays_ignored() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;
    let mut server = Command::new("/bin/sh")
        .args(["-c", "trap '' HUP; exec \"$0\""])
        .arg(env!("CARGO_BIN_EXE_dutchman-mcp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // A reply shows that the server is past its setup.
    let mut stdin = server.stdin.take().unwrap();
    writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"ping"}}"#).unwrap();
    let mut reply = String::new();
    BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut reply)
        .unwrap();
    let status = std::fs::read_to_string(format!("/proc/{}/status", server.id())).unwrap();
    drop(stdin);
    server.wait().unwrap();
    let ignored = status
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .unwrap();
    // The lowest bit is SIGHUP.
    assert_eq!(u64::from_str_radix(ignored.trim(), 16).unwrap() & 1, 1);
}
