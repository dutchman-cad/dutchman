//! A circuit board file converts through the optional electronics module, a separate program
//! found next to `dutchman` or on PATH. The module here is a shell script that answers
//! `info`, `detect` and `read` the way the real one does.
// Tests run their programs directly.
#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
#![cfg(unix)]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput};
use cadmpeg_registry::{build_encoder, Format};

// A fork must not inherit a write descriptor for an executable another test will run.
static EXECUTABLE_PUBLICATION: Mutex<()> = Mutex::new(());

fn cube_step() -> Vec<u8> {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let encoder = build_encoder(Format::Step);
    let (_, target) = encoder.targets().default().unwrap();
    let plan = encoder
        .plan(EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(target.id.as_str())))
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    bytes
}

/// Installs `dutchman-electronics` in `dir`: `read_body` is the shell text for `read`, run with
/// `$in` (the board file), `$out` (the folder to fill) and `$cube` (a STEP file to copy).
fn module(dir: &Path, read_body: &str) {
    module_with_options(dir, read_body, "");
}

/// `info_fields` adds advertised read options to the synthetic module's info response.
fn module_with_options(dir: &Path, read_body: &str, info_fields: &str) {
    let cube = dir.join("cube.step");
    std::fs::write(&cube, cube_step()).unwrap();
    let script = format!(
        r#"#!/bin/sh
cube='{cube}'
case "$1" in
info) echo '{{"schema":"dutchman.module-info/1","name":"electronics","display_name":"Electronics","version":"0.1.0","repository":"x","interface":1,"extensions":["PcbDoc","kicad_pcb"],"formats":[]{info_fields}}}' ;;
detect) echo '{{"schema":"dutchman.module-detect/1","detection":"yes","format":"altium_pcbdoc"}}' ;;
read) in="$2"; out="$4"
{read_body}
;;
esac
"#,
        cube = cube.display()
    );
    let path = dir.join("dutchman-electronics");
    let _guard = EXECUTABLE_PUBLICATION.lock().unwrap();
    let mut temporary = tempfile::NamedTempFile::new_in(dir).unwrap();
    temporary.write_all(script.as_bytes()).unwrap();
    temporary.as_file().sync_all().unwrap();
    let temporary = temporary.into_temp_path();
    std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::rename(&temporary, path).unwrap();
}

const GOOD_READ: &str = r#"cp "$cube" "$out/board.step"
printf '%s' '{"schema":"dutchman.parts/1","name":"Tiny board","models":[{"id":"b","file":"board.step","name":"Board"}],"parts":[{"name":"Board","model":"b"}]}' > "$out/manifest.json"
cat "$out/manifest.json""#;

fn board(dir: &Path) -> PathBuf {
    let path = dir.join("tiny.PcbDoc");
    std::fs::write(&path, b"not a real board; the fake module does not look").unwrap();
    path
}

fn convert(path_dir: Option<&Path>, input: &Path, output: &Path) -> Output {
    let path = match path_dir {
        Some(dir) => format!("{}:/usr/bin:/bin", dir.display()),
        None => "/usr/bin:/bin".to_owned(),
    };
    let _guard = EXECUTABLE_PUBLICATION.lock().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_dutchman"));
    command
        .args(["convert", "--no-verify", "--json"])
        .arg(input)
        .arg(output)
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut retries = 0;
    let child = loop {
        match command.spawn() {
            Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy && retries < 5 => {
                retries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            result => break result.unwrap(),
        }
    };
    drop(_guard);
    child.wait_with_output().unwrap()
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn a_board_converts_to_a_design_through_the_module() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    module(dir.path(), GOOD_READ);
    let input = board(dir.path());
    let output = dir.path().join("tiny.sc");
    let out = convert(Some(dir.path()), &input, &output);
    assert!(out.status.success(), "{}", text(&out));
    assert!(output.is_file(), "{}", text(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["ok"], true, "{report}");
}

#[test]
fn sync_preserves_board_options_in_the_module_arguments() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    module_with_options(
        dir.path(),
        &format!("printf '%s\\n' \"$@\" >> \"$(dirname \"$in\")/calls\"\nprintf '%s\\n' END >> \"$(dirname \"$in\")/calls\"\n{GOOD_READ}"),
        r#", "read_options":{"copper":{"values":["outer","all"]},"bodies":{"values":["file","standard","none"]},"mask":{"values":["conformal","flat"]},"variant":{}}"#,
    );
    let input = board(dir.path());
    let output_folder = dir.path().join("out");
    std::fs::create_dir(&output_folder).unwrap();
    let output = output_folder.join("tiny.sc");
    let models = dir.path().join("models");
    std::fs::create_dir(&models).unwrap();
    let run = |args: &[&str]| {
        let _guard = EXECUTABLE_PUBLICATION.lock().unwrap();
        Command::new(env!("CARGO_BIN_EXE_dutchman"))
            .args(args)
            .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let first = run(&[
        "convert",
        "--no-verify",
        "--solidcraft-version",
        "0.44.1",
        "--copper",
        "all",
        "--board-variant",
        "Assembly B",
        "--board-bodies",
        "standard",
        "--board-mask",
        "flat",
        "--models-dir",
        models.to_str().unwrap(),
        input.to_str().unwrap(),
        output.to_str().unwrap(),
    ]);
    assert!(first.status.success(), "{}", text(&first));
    let record_path = output.with_extension("link.json");
    let record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&record_path).unwrap()).unwrap();
    assert_eq!(record["options"]["models_dir"], "../models");
    std::fs::write(&input, b"synthetic board saved again with different bytes").unwrap();
    let updated = run(&["sync", "--no-verify", output_folder.to_str().unwrap()]);
    assert!(updated.status.success(), "{}", text(&updated));
    assert!(
        text(&updated).contains("updated tiny.sc"),
        "{}",
        text(&updated)
    );
    let after: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&record_path).unwrap()).unwrap();
    assert_eq!(after["options"], record["options"]);
    assert_ne!(after["source"]["sha256"], record["source"]["sha256"]);
    let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
    let calls: Vec<_> = calls
        .split("END\n")
        .filter(|call| !call.is_empty())
        .collect();
    assert_eq!(calls.len(), 2, "{calls:?}");
    // Module scratch paths differ, and Sync reaches the board through the record's folder.
    // Compare the files, and every other argument exactly, with spaces in values.
    let stable_args = |call: &str| {
        let mut args = call.lines();
        let mut stable = Vec::new();
        while let Some(arg) = args.next() {
            if arg == "--out" {
                assert!(args.next().is_some());
            } else if matches!(arg, "read" | "--models") {
                stable.push(arg.to_owned());
                stable.push(
                    std::fs::canonicalize(args.next().unwrap())
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                );
            } else {
                stable.push(arg.to_owned());
            }
        }
        stable
    };
    let before = stable_args(calls[0]);
    assert_eq!(stable_args(calls[1]), before);
    for (flag, value) in [
        ("--copper", "all"),
        ("--variant", "Assembly B"),
        ("--bodies", "standard"),
        ("--mask", "flat"),
    ] {
        assert!(
            before.windows(2).any(|pair| pair == [flag, value]),
            "{before:?}"
        );
    }
    let models_arg = before
        .windows(2)
        .find(|pair| pair[0] == "--models")
        .unwrap();
    assert_eq!(
        std::fs::canonicalize(&models_arg[1]).unwrap(),
        std::fs::canonicalize(&models).unwrap()
    );
}

#[test]
fn a_board_without_the_module_says_to_install_it() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    let input = board(dir.path());
    let out = convert(None, &input, &dir.path().join("tiny.sc"));
    assert!(!out.status.success());
    let text = text(&out);
    assert!(text.contains("electronics module"), "{text}");
    assert!(text.contains("not installed"), "{text}");
    assert!(
        !text.contains("does not convert this kind of file"),
        "{text}"
    );
}

#[test]
fn a_failing_module_is_a_named_error_with_its_message() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    module(
        dir.path(),
        "echo 'copper layer 3 is unreadable' >&2\nexit 2",
    );
    let input = board(dir.path());
    let out = convert(Some(dir.path()), &input, &dir.path().join("tiny.sc"));
    assert!(!out.status.success());
    let text = text(&out);
    assert!(text.contains("electronics module could not read"), "{text}");
    assert!(text.contains("copper layer 3 is unreadable"), "{text}");
}

#[test]
fn a_module_that_wrote_no_manifest_is_a_named_error() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    module(dir.path(), "exit 0");
    let input = board(dir.path());
    let out = convert(Some(dir.path()), &input, &dir.path().join("tiny.sc"));
    assert!(!out.status.success());
    assert!(text(&out).contains("no manifest.json"), "{}", text(&out));
}

#[test]
fn a_module_that_cannot_run_info_is_named() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    module(dir.path(), GOOD_READ);
    let path = dir.path().join("dutchman-electronics");
    let _guard = EXECUTABLE_PUBLICATION.lock().unwrap();
    std::fs::write(&path, "#!/bin/sh\necho broken >&2\nexit 3\n").unwrap();
    drop(_guard);
    let input = board(dir.path());
    let out = convert(Some(dir.path()), &input, &dir.path().join("tiny.sc"));
    assert!(!out.status.success());
    let text = text(&out);
    assert!(text.contains("installed but could not be run"), "{text}");
    // The error must name the failure; the report's build identity may say `"commit":"unknown"`
    // in a build without a commit hash, which is not part of the error.
    let message = text.replace("\"commit\":\"unknown\"", "");
    assert!(!message.contains("unknown"), "{text}");
}

/// A read that lists the board and `lib.ts` (beside the project's `package.json`, one folder
/// above the board) as `source_inputs`, with the SHA-256 they have at read time. A listed file
/// that is gone is listed with an empty hash, as a module that could not read it would.
const READ_WITH_INPUTS: &str = r#"cp "$cube" "$out/board.step"
h() { (sha256sum "$1" 2>/dev/null || shasum -a 256 "$1") 2>/dev/null | cut -d' ' -f1; }
root="$(dirname "$in")/.."
printf '%s' '{"schema":"dutchman.parts/1","name":"Tiny board","models":[{"id":"b","file":"board.step","name":"Board"}],"parts":[{"name":"Board","model":"b"}],"source_inputs":[{"path":"boards/tiny.PcbDoc","sha256":"'$(h "$in")'","role":"entry"},{"path":"lib.ts","sha256":"'$(h "$root/lib.ts")'","role":"import"}]}' > "$out/manifest.json"
cat "$out/manifest.json""#;

/// `project/` (a `package.json`, `lib.ts`, `boards/tiny.PcbDoc`) converted to `out/tiny.sc` by
/// the fake module.
fn project_converted() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    module(dir.path(), READ_WITH_INPUTS);
    let project = dir.path().join("project");
    std::fs::create_dir_all(project.join("boards")).unwrap();
    std::fs::create_dir_all(dir.path().join("out")).unwrap();
    std::fs::write(project.join("package.json"), "{}").unwrap();
    std::fs::write(project.join("lib.ts"), "export const a = 1").unwrap();
    let input = project.join("boards/tiny.PcbDoc");
    std::fs::write(&input, b"board").unwrap();
    let output = dir.path().join("out/tiny.sc");
    let out = convert(Some(dir.path()), &input, &output);
    assert!(out.status.success(), "{}", text(&out));
    (dir, input, output)
}

fn scan_one(dir: &Path) -> dutchman::sync::Entry {
    let mut entries = dutchman::sync::scan(&dir.join("out"));
    assert_eq!(entries.len(), 1);
    entries.remove(0)
}

#[test]
fn the_link_record_keeps_the_inputs_a_board_was_built_from() {
    let _integration_test = crate::parallel_test();
    let (dir, _, output) = project_converted();
    let record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(output.with_extension("link.json")).unwrap())
            .unwrap();
    let inputs = &record["source"]["inputs"];
    assert_eq!(inputs["root_up"], 1, "{record}");
    let files = inputs["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[1]["path"], "lib.ts");
    assert_eq!(files[1]["sha256"].as_str().unwrap().len(), 64);
    drop(dir);
}

#[test]
fn an_unedited_board_project_is_not_changed() {
    let _integration_test = crate::parallel_test();
    let (dir, _, _) = project_converted();
    let entry = scan_one(dir.path());
    assert_eq!(entry.status, dutchman::sync::ScanStatus::Current);
    assert_eq!(entry.input_change, None);
}

#[test]
fn editing_an_imported_file_counts_as_a_change() {
    let _integration_test = crate::parallel_test();
    let (dir, _, _) = project_converted();
    std::fs::write(dir.path().join("project/lib.ts"), "export const a = 2").unwrap();
    let entry = scan_one(dir.path());
    assert_eq!(entry.status, dutchman::sync::ScanStatus::Changed);
    let change = entry.input_change.unwrap();
    assert_eq!((change.path.as_str(), change.missing), ("lib.ts", false));
    assert_eq!(change.to_string(), "input file lib.ts changed");
}

#[test]
fn deleting_an_imported_file_counts_as_a_change_with_its_own_wording() {
    let _integration_test = crate::parallel_test();
    let (dir, _, _) = project_converted();
    std::fs::remove_file(dir.path().join("project/lib.ts")).unwrap();
    let entry = scan_one(dir.path());
    assert_eq!(entry.status, dutchman::sync::ScanStatus::Changed);
    let change = entry.input_change.unwrap();
    assert!(change.missing);
    assert_eq!(change.to_string(), "input file lib.ts is missing");
}

#[test]
fn sync_converts_again_after_an_imported_file_changed_and_then_settles() {
    let _integration_test = crate::parallel_test();
    let (dir, _, output) = project_converted();
    std::fs::write(dir.path().join("project/lib.ts"), "export const a = 2").unwrap();
    let before = std::fs::read(output.with_extension("link.json")).unwrap();
    let out = {
        let _guard = EXECUTABLE_PUBLICATION.lock().unwrap();
        Command::new(env!("CARGO_BIN_EXE_dutchman"))
            .args(["sync", "--no-verify"])
            .arg(dir.path().join("out"))
            .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("updated"),
        "{}",
        text(&out)
    );
    assert_ne!(
        before,
        std::fs::read(output.with_extension("link.json")).unwrap()
    );
    let entry = scan_one(dir.path());
    assert_eq!(entry.status, dutchman::sync::ScanStatus::Current);
}

#[test]
fn a_design_with_no_recorded_inputs_is_checked_by_its_chosen_file_alone() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    module(dir.path(), GOOD_READ);
    let input = board(dir.path());
    std::fs::create_dir_all(dir.path().join("out")).unwrap();
    let output = dir.path().join("out/tiny.sc");
    let out = convert(Some(dir.path()), &input, &output);
    assert!(out.status.success(), "{}", text(&out));
    let record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(output.with_extension("link.json")).unwrap())
            .unwrap();
    assert!(record["source"].get("inputs").is_none(), "{record}");
    assert_eq!(
        scan_one(dir.path()).status,
        dutchman::sync::ScanStatus::Current
    );
    std::fs::write(&input, b"edited").unwrap();
    assert_eq!(
        scan_one(dir.path()).status,
        dutchman::sync::ScanStatus::Changed
    );
}
