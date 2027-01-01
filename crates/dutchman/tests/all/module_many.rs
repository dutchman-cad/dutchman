//! `module write` and `module export` for several files, and `convert FOLDER --with`, with the
//! test modules of examples/module-summary. Everything here is synthetic or a public test file.

#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

use serde_json::Value;

/// The folder with the example's programs. They belong to another package, so Cargo doesn't
/// hand their paths to these tests: they are built here, once, in a folder of their own.
fn programs() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let target = Path::new(env!("CARGO_BIN_EXE_dutchman"))
            .parent()
            .unwrap()
            .join("module-many-tests");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let output = Command::new(cargo)
            .args(["build", "--locked", "--bins", "--manifest-path"])
            .arg(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../examples/module-summary/Cargo.toml"),
            )
            .arg("--target-dir")
            .arg(&target)
            .env_remove("CARGO_BUILD_TARGET")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "the example module did not build: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        target.join("debug")
    })
}

fn program(name: &str) -> PathBuf {
    programs().join(format!("dutchman-{name}{}", std::env::consts::EXE_SUFFIX))
}

/// The test reader under the name `name`, which says how it behaves. A second name for the same
/// file, not a copy, so no other test can hold it open for writing while it is started.
fn reader(name: &str) -> PathBuf {
    static LINKING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = LINKING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let path = program(name);
    if !path.exists() {
        std::fs::hard_link(program("readbox"), &path).unwrap();
    }
    path
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures")
        .join(name)
}

fn dutchman(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dutchman"))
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

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// The row of the file whose path ends with `name`.
fn row<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| Path::new(row["input"].as_str().unwrap()).ends_with(name))
        .unwrap_or_else(|| panic!("no row for {name}: {report}"))
}

/// Two designs that read, one that doesn't, and a file no reader knows, in two folders.
fn designs(root: &Path) -> PathBuf {
    let designs = root.join("designs");
    std::fs::create_dir_all(designs.join("sub")).unwrap();
    std::fs::copy(fixture("generated_unit_cube.f3d"), designs.join("cube.f3d")).unwrap();
    std::fs::copy(
        fixture("inventor_parameter_expressions.ipt"),
        designs.join("sub/plate.ipt"),
    )
    .unwrap();
    std::fs::write(designs.join("sub/broken.f3d"), "this is no design").unwrap();
    std::fs::write(designs.join("notes.xyz"), "a note").unwrap();
    designs
}

#[test]
fn a_folder_is_written_in_one_run_and_one_failure_does_not_stop_the_rest() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    let (designs, out) = (designs(dir.path()), dir.path().join("out"));
    let summary = program("summary");
    let args = [
        "module",
        "write",
        text(&designs),
        "--with",
        text(&summary),
        "--out-dir",
        text(&out),
    ];
    let output = dutchman(&[&args[..], &["--json"]].concat());
    assert_eq!(output.status.code(), Some(1));
    let report = json_of(&output);
    assert_eq!(report["schema"], "dutchman.module-many/1");
    assert_eq!(report["ok"], false);
    assert_eq!(report["action"], "write");
    assert_eq!(report["module"]["name"], "summary");
    assert_eq!(report["interrupted"], false);
    assert_eq!(
        report["counts"],
        serde_json::json!({"written": 2, "failed": 1, "skipped": 1, "not_finished": 0})
    );
    assert!(out.join("cube.txt").is_file());
    assert!(out.join("sub/plate.txt").is_file());
    assert!(!out.join("sub/broken.txt").exists());
    assert_eq!(row(&report, "notes.xyz")["reason"], "unknown_type");
    let broken = row(&report, "sub/broken.f3d");
    assert_eq!(broken["status"], "failed");
    assert_eq!(broken["report"]["schema"], "dutchman.module-write/1");
    assert_eq!(broken["report"]["message"], broken["message"]);

    // A file's report is the one it gets by itself, but for where the file went.
    let plate = designs.join("sub/plate.ipt");
    let alone = dutchman(&[
        "module",
        "write",
        text(&plate),
        "--with",
        text(&summary),
        "--out",
        text(&dir.path().join("alone.txt")),
        "--json",
    ]);
    assert!(alone.status.success());
    let mut alone = json_of(&alone);
    let mut within = row(&report, "sub/plate.ipt")["report"].clone();
    assert_eq!(within["output"], text(&out.join("sub/plate.txt")));
    alone["output"] = Value::Null;
    within["output"] = Value::Null;
    assert_eq!(within, alone);

    // Progress is the JSON lines a folder conversion prints.
    let stderr = String::from_utf8_lossy(&output.stderr);
    let lines: Vec<Value> = stderr
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|err| panic!("{err}: {line}")))
        .collect();
    assert!(lines
        .iter()
        .all(|line| line["schema"] == "dutchman.progress/1"));
    assert!(lines.iter().any(|line| line["stage"] == "decode"));
    let last = lines.last().unwrap();
    assert_eq!(last["job"]["done"], 4);
    assert_eq!(last["job"]["total"], 4);

    // The same command again leaves what is there, and says so before it starts.
    let again = dutchman(&args);
    let stderr = String::from_utf8_lossy(&again.stderr);
    assert!(stderr.contains("cube.txt already exists"), "{stderr}");
    let stdout = String::from_utf8_lossy(&again.stdout);
    assert_eq!(
        stdout.trim_end().lines().last(),
        Some("0 written, 1 failed, 3 skipped"),
        "{stdout}"
    );
}

#[test]
fn files_for_the_same_place_are_named_and_neither_is_started() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("part.f3d");
    let second = dir.path().join("part.ipt");
    std::fs::copy(fixture("generated_unit_cube.f3d"), &first).unwrap();
    std::fs::copy(fixture("inventor_parameter_expressions.ipt"), &second).unwrap();
    let out = dir.path().join("out");
    let output = dutchman(&[
        "module",
        "write",
        text(&first),
        text(&second),
        "--with",
        text(&program("summary")),
        "--out-dir",
        text(&out),
    ]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("part.f3d"), "{stderr}");
    assert!(stderr.contains("part.ipt"), "{stderr}");
    assert!(stderr.contains("the same place"), "{stderr}");
    assert!(!out.exists());
}

#[test]
fn several_files_need_an_output_folder() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    let designs = designs(dir.path());
    let cube = designs.join("cube.f3d");
    for inputs in [vec![text(&designs)], vec![text(&cube), text(&cube)]] {
        let mut args = vec!["module", "write"];
        args.extend(inputs);
        args.extend(["--with", "summary"]);
        let output = dutchman(&args);
        assert_eq!(output.status.code(), Some(2));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("--out-dir"), "{stderr}");
    }
}

#[test]
fn an_export_of_a_folder_gives_each_file_its_own_handover() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    let (designs, out) = (designs(dir.path()), dir.path().join("out"));
    let output = dutchman(&[
        "module",
        "export",
        text(&designs),
        "--out-dir",
        text(&out),
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(1));
    let report = json_of(&output);
    assert_eq!(report["action"], "export");
    assert!(report["module"].is_null());
    assert_eq!(report["counts"]["written"], 2);
    let read =
        |path: &Path| -> Value { serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap() };
    for name in ["cube.f3d", "sub/plate.ipt"] {
        let folder = out.join(name);
        assert!(folder.join("history.json").is_file(), "{name}");
        assert_eq!(
            row(&report, name)["report"],
            read(&folder.join("manifest.json")),
            "{name}"
        );
    }
    // Nothing of the design that didn't read, and no folder a handover was made in.
    let mut names: Vec<String> = std::fs::read_dir(out.join("sub"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["plate.ipt"]);
}

const BOXES: &str = "left 10 20 5 0 0 0\nright 10 20 5 30 0 0\n";

#[test]
fn in_a_folder_the_module_reads_only_what_dutchman_does_not() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir_all(project.join("sub")).unwrap();
    std::fs::write(project.join("sub/rack.boxes"), BOXES).unwrap();
    std::fs::write(project.join("sub/notes.xyz"), "a note").unwrap();
    std::fs::copy(fixture("generated_unit_cube.f3d"), project.join("cube.f3d")).unwrap();
    let out = dir.path().join("out");
    let output = dutchman(&[
        "convert",
        text(&project),
        "--with",
        text(&reader("boxes")),
        "-o",
        text(&out),
        "--no-verify",
        "--json",
    ]);
    let report = json_of(&output);
    assert!(output.status.success(), "{report}");
    assert_eq!(report["schema"], "dutchman.convert-all/1");
    assert_eq!(report["converted"], 2);
    assert_eq!(report["skipped_by_extension"]["xyz"], 1);
    let row = |name: &str| {
        report["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| Path::new(row["input"]["path"].as_str().unwrap()).ends_with(name))
            .unwrap()
    };
    assert_eq!(row("sub/rack.boxes")["community_module"]["name"], "boxes");
    assert!(row("cube.f3d").get("community_module").is_none());
    assert!(out.join("sub/rack.sc").is_file());
    assert!(out.join("cube.sc").is_file());
}

#[test]
fn naming_a_module_leaves_the_names_of_the_other_designs_alone() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("plate.boxes"), BOXES).unwrap();
    std::fs::copy(
        fixture("generated_unit_cube.f3d"),
        project.join("plate.f3d"),
    )
    .unwrap();
    let out = dir.path().join("out");
    let output = dutchman(&[
        "convert",
        text(&project),
        "--with",
        text(&reader("boxes")),
        "-o",
        text(&out),
        "--no-verify",
        "--json",
    ]);
    let report = json_of(&output);
    assert!(output.status.success(), "{report}");
    let written = |name: &str| {
        report["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| Path::new(row["input"]["path"].as_str().unwrap()).ends_with(name))
            .unwrap()["output"]["path"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(written("plate.f3d"), text(&out.join("plate.sc")));
    assert_eq!(written("plate.boxes"), text(&out.join("plate-2.sc")));
    assert_eq!(report["folders_not_searched"], serde_json::json!([]));
}

#[test]
fn a_module_that_read_no_file_in_the_folder_is_named_in_the_text() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::copy(fixture("generated_unit_cube.f3d"), project.join("cube.f3d")).unwrap();
    let output = dutchman(&[
        "convert",
        text(&project),
        "--with",
        text(&reader("boxes")),
        "-o",
        text(&dir.path().join("out")),
        "--no-verify",
    ]);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("the boxes module reads no file here"),
        "{stdout}"
    );
}

#[test]
fn a_module_with_no_type_of_its_own_is_refused_for_a_folder() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("part.step"), "").unwrap();
    let output = dutchman(&[
        "convert",
        text(&project),
        "--with",
        text(&reader("readstep")),
    ]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("reads itself"), "{stderr}");
    // The other commands that convert take no module.
    let output = dutchman(&["convert-all", text(&project), "--with", "boxes"]);
    assert_eq!(output.status.code(), Some(2));
}

/// The example module, behind a script that waits on the design named `second`.
#[cfg(unix)]
#[test]
fn an_interrupt_keeps_finished_files_and_leaves_no_half_written_one() {
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let _integration_test = crate::exclusive_test();
    let dir = tempfile::tempdir().unwrap();
    let designs = dir.path().join("designs");
    std::fs::create_dir(&designs).unwrap();
    for name in ["first.f3d", "second.f3d", "third.f3d"] {
        std::fs::copy(fixture("generated_unit_cube.f3d"), designs.join(name)).unwrap();
    }
    let waiting = dir.path().join("waiting");
    let module = dir.path().join("dutchman-summary");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in\n*second.txt*) echo half > \"$4\"; touch '{}'; sleep 60 ;;\nesac\nexec '{}' \"$@\"\n",
        waiting.display(),
        program("summary").display()
    );
    std::fs::write(&module, script).unwrap();
    std::fs::set_permissions(&module, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = dir.path().join("out");
    let child = Command::new(env!("CARGO_BIN_EXE_dutchman"))
        .args(["module", "write", text(&designs), "--with", text(&module)])
        .args(["--out-dir", text(&out), "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while !waiting.exists() {
        assert!(Instant::now() < deadline, "the second file never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    let interrupted = Instant::now();
    assert!(Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap()
        .success());
    let output = child.wait_with_output().unwrap();
    assert!(interrupted.elapsed() < Duration::from_secs(20));
    assert_eq!(output.status.code(), Some(130));
    let report = json_of(&output);
    assert_eq!(report["interrupted"], true);
    assert_eq!(report["counts"]["written"], 1);
    assert_eq!(report["counts"]["not_finished"], 2);
    assert_eq!(row(&report, "second.f3d")["reason"], "interrupted");
    let names: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["first.txt"]);
}
