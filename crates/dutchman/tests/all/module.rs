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
    let cube = dir.join("cube.step");
    std::fs::write(&cube, cube_step()).unwrap();
    let script = format!(
        r#"#!/bin/sh
cube='{cube}'
case "$1" in
info) echo '{{"schema":"dutchman.module-info/1","name":"electronics","display_name":"Electronics","version":"0.1.0","repository":"x","interface":1,"extensions":["PcbDoc","kicad_pcb"],"formats":[]}}' ;;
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
    convert_to(path_dir, input, Some(output))
}

fn convert_to(path_dir: Option<&Path>, input: &Path, output: Option<&Path>) -> Output {
    let path = match path_dir {
        Some(dir) => format!("{}:/usr/bin:/bin", dir.display()),
        None => "/usr/bin:/bin".to_owned(),
    };
    let _guard = EXECUTABLE_PUBLICATION.lock().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_dutchman"));
    command
        .args(["convert", "--no-verify", "--json"])
        .arg(input)
        .env("DUTCHMAN_USER_DIR", input.parent().unwrap().join("user"))
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(output) = output {
        command.arg(output);
    }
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

#[test]
fn board_container_archives_convert_with_default_names() {
    let _integration_test = crate::parallel_test();
    for suffix in ["tar", "tgz", "tar.gz", "TAR.GZ"] {
        let dir = tempfile::tempdir().unwrap();
        module(dir.path(), GOOD_READ);
        let input = dir.path().join(format!("job.rev.{suffix}"));
        std::fs::write(&input, b"synthetic archive handed to the module").unwrap();
        let out = convert_to(Some(dir.path()), &input, None);
        assert!(out.status.success(), "{}", text(&out));
        assert!(dir.path().join("job.rev.sc").is_file(), "{}", text(&out));
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["schema"], "dutchman.convert/1");
        assert_eq!(report["input"]["format"], "module_board");
    }
}

#[test]
fn board_container_unclaimed_archives_and_missing_modules_give_advice() {
    let _integration_test = crate::parallel_test();
    for installed in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        if installed {
            module(dir.path(), "echo 'read must not run' >&2; exit 1");
            let program = dir.path().join("dutchman-electronics");
            let _guard = EXECUTABLE_PUBLICATION.lock().unwrap();
            let script = std::fs::read_to_string(&program)
                .unwrap()
                .replace("\"detection\":\"yes\"", "\"detection\":\"no\"");
            std::fs::write(&program, script).unwrap();
        }
        let input = dir.path().join("job.tgz");
        std::fs::write(&input, b"synthetic archive").unwrap();
        let out = convert_to(installed.then_some(dir.path()), &input, None);
        assert!(!out.status.success(), "{}", text(&out));
        let message = text(&out);
        assert!(message.contains(".tgz archive"), "{message}");
        assert!(
            message.contains("Install or update dutchman-electronics"),
            "{message}"
        );
        assert!(
            !message.contains("read must not run") && !message.contains("corrupt"),
            "{message}"
        );
        assert!(!dir.path().join("job.sc").exists());
    }
}

#[test]
fn board_container_job_folders_convert_alone_and_inside_batches() {
    let _integration_test = crate::parallel_test();
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("reads");
    module(
        dir.path(),
        &format!("echo \"$in\" >> '{}'\n{GOOD_READ}", log.display()),
    );
    let batch = dir.path().join("batch");
    let job = batch.join("job.rev");
    std::fs::create_dir_all(job.join("matrix")).unwrap();
    std::fs::create_dir_all(job.join("steps")).unwrap();
    std::fs::write(job.join("matrix/matrix"), b"synthetic matrix").unwrap();
    std::fs::write(job.join("steps/ignored.step"), b"not a separate design").unwrap();
    std::fs::write(batch.join("part.step"), cube_step()).unwrap();
    let out = convert_to(Some(dir.path()), &job, None);
    assert!(out.status.success(), "{}", text(&out));
    assert!(batch.join("job.rev.sc").is_file(), "{}", text(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["schema"], "dutchman.convert/1");
    let out_dir = dir.path().join("out");
    let out = convert(Some(dir.path()), &batch, &out_dir);
    assert!(out.status.success(), "{}", text(&out));
    assert!(out_dir.join("job.rev.sc").is_file());
    assert!(out_dir.join("part.sc").is_file());
    assert!(!out_dir.join("job.rev/steps/ignored.sc").exists());
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["schema"], "dutchman.convert-all/1");
    assert_eq!(report["results"].as_array().unwrap().len(), 2);
    assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 2);
    let ordinary = dir.path().join("ordinary");
    std::fs::create_dir(&ordinary).unwrap();
    std::fs::write(ordinary.join("part.step"), cube_step()).unwrap();
    let out = convert(
        Some(dir.path()),
        &ordinary,
        &dir.path().join("ordinary-out"),
    );
    assert!(out.status.success(), "{}", text(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["schema"], "dutchman.convert-all/1");
    assert_eq!(report["results"].as_array().unwrap().len(), 1);
    assert_eq!(std::fs::read_to_string(log).unwrap().lines().count(), 2);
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

fn odb_job_converted(read_body: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    module(dir.path(), read_body);
    let job = dir.path().join("job");
    std::fs::create_dir_all(job.join("matrix")).unwrap();
    std::fs::create_dir_all(job.join("steps")).unwrap();
    std::fs::write(job.join("matrix/matrix"), b"synthetic matrix").unwrap();
    std::fs::write(job.join("steps/revision"), b"First board").unwrap();
    std::fs::create_dir(dir.path().join("out")).unwrap();
    let output = dir.path().join("out/job.sc");
    let result = convert(Some(dir.path()), &job, &output);
    assert!(result.status.success(), "{}", text(&result));
    (dir, job, output)
}

fn sync_job(dir: &Path) -> Output {
    let _guard = EXECUTABLE_PUBLICATION.lock().unwrap();
    Command::new(env!("CARGO_BIN_EXE_dutchman"))
        .args(["sync", "--json", "--no-verify"])
        .arg(dir.join("out"))
        .env("DUTCHMAN_USER_DIR", dir.join("user"))
        .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn odb_job_convert_edit_sync_writes_a_new_design_and_then_is_current() {
    let _integration_test = crate::parallel_test();
    let read = r#"cp "$cube" "$out/board.step"
name=$(cat "$in/steps/revision")
printf '%s' '{"schema":"dutchman.parts/1","name":"'"$name"'","models":[{"id":"b","file":"board.step","name":"'"$name"'"}],"parts":[{"name":"'"$name"'","model":"b"}]}' > "$out/manifest.json"
cat "$out/manifest.json""#;
    let (dir, job, output) = odb_job_converted(read);
    let before_design = std::fs::read(&output).unwrap();
    let record_path = output.with_extension("link.json");
    let before_record = std::fs::read(&record_path).unwrap();
    let record: serde_json::Value = serde_json::from_slice(&before_record).unwrap();
    assert_eq!(record["source"]["sha256"].as_str().unwrap().len(), 64);
    assert!(record["source"]["odb_job"]["stamp"].is_string());
    assert_eq!(
        scan_one(dir.path()).status,
        dutchman::sync::ScanStatus::Current
    );
    let result = sync_job(dir.path());
    assert!(result.status.success(), "{}", text(&result));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["event"],
        "unchanged"
    );
    assert_eq!(std::fs::read(&record_path).unwrap(), before_record);
    std::fs::write(job.join("steps/revision"), b"Next board").unwrap();
    assert_eq!(
        scan_one(dir.path()).status,
        dutchman::sync::ScanStatus::Changed
    );
    let result = sync_job(dir.path());
    assert!(result.status.success(), "{}", text(&result));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["event"],
        "updated"
    );
    assert_ne!(std::fs::read(&output).unwrap(), before_design);
    let after: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&record_path).unwrap()).unwrap();
    assert_ne!(after["source"]["sha256"], record["source"]["sha256"]);
    assert_eq!(after["options"], record["options"]);
    assert!(dutchman::mark::made_from(&output, &job));
    assert_eq!(
        scan_one(dir.path()).status,
        dutchman::sync::ScanStatus::Current
    );
    let result = sync_job(dir.path());
    assert!(result.status.success(), "{}", text(&result));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["event"],
        "unchanged"
    );
}

#[test]
fn odb_job_saved_during_sync_keeps_the_previous_design_and_record() {
    let _integration_test = crate::parallel_test();
    let changes = [
        (
            "printf '%s' 'another save' >> \"$in/steps/revision\"".to_owned(),
            "changed while it was being read",
        ),
        (
            format!(
                "dd if=/dev/zero of=\"$in/huge\" bs=1 count=0 seek={}",
                dutchman_core::MAX_INPUT_BYTES
            ),
            "input limit",
        ),
    ];
    for (save, message) in changes {
        let (dir, job, output) = odb_job_converted(GOOD_READ);
        let before_design = std::fs::read(&output).unwrap();
        let record_path = output.with_extension("link.json");
        let before_record = std::fs::read(&record_path).unwrap();
        std::fs::write(job.join("steps/revision"), b"Next board").unwrap();
        module(dir.path(), &format!("{GOOD_READ}\n{save}"));
        let result = sync_job(dir.path());
        assert!(!result.status.success(), "{}", text(&result));
        let event: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(event["event"], "failed", "{event}");
        assert!(
            event["message"].as_str().unwrap().contains(message),
            "{event}"
        );
        assert_eq!(std::fs::read(&output).unwrap(), before_design);
        assert_eq!(std::fs::read(&record_path).unwrap(), before_record);
    }
}
