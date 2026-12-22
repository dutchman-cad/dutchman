//! End to end: Dutchman's module runner against the example module, and against test programs
//! that misbehave. Everything here is synthetic, and it runs on every platform CI builds on.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dutchman_core::module_host::{self, Kept, ModuleInfo, Outcome, WriteLimits, Written};
use dutchman_core::Severity;
use serde_json::json;

const SUMMARY: &str = env!("CARGO_BIN_EXE_dutchman-summary");
const MISBEHAVE: &str = env!("CARGO_BIN_EXE_dutchman-misbehave");

/// The folder Dutchman hands a module: a manifest and a history of three steps.
fn handover(root: &Path) -> PathBuf {
    let folder = root.join("handover");
    std::fs::create_dir(&folder).unwrap();
    let manifest = json!({
        "schema": "dutchman.handover/1", "dutchman": "0.0.0", "name": "Test plate",
        "source": {"format": "fcstd"}, "units": {"length": "mm", "angle": "rad"},
        "history": "history.json", "steps": {"total": 3, "unread": 1}, "shape": null,
    });
    let step = |id: &str, name: &str, operation: serde_json::Value| {
        json!({"id": id, "name": name, "suppressed": false, "rolled_back": false,
               "operation": operation})
    };
    let history = json!({
        "schema": "dutchman.history/1", "source": {"format": "fcstd", "name": "Test plate"},
        "units": {"length": "mm", "angle": "rad"}, "state": "partial",
        "parameters": [
            {"id": "p1", "name": "Width", "value": 20.0, "unit": "mm"},
            {"id": "p2", "name": "Count", "value": 3, "unit": "none"},
        ],
        "sketches": [],
        "steps": [
            step("s1", "Sketch 1", json!({"kind": "sketch", "sketch": "k1"})),
            step("s2", "Pad", json!({"kind": "extrude"})),
            step("s3", "Loft", json!({"kind": "unread", "source_kind": "x",
                                      "reason": "lofts are not read yet"})),
        ],
        "bodies": [{"id": "b1", "name": "Body", "kind": "solid"}],
    });
    std::fs::write(folder.join("manifest.json"), manifest.to_string()).unwrap();
    std::fs::write(folder.join("history.json"), history.to_string()).unwrap();
    folder
}

/// Copies `program` to `<dir>/dutchman-<name>`.
fn copy_to(dir: &Path, program: &str, name: &str) -> PathBuf {
    let path = dir.join(format!("dutchman-{name}{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(program, &path).unwrap();
    path
}

/// Asks a module about itself. A program copied a moment ago can be "busy" while a test running
/// beside this one starts a process, so that answer is asked again.
fn info_of(path: &Path, name: &str) -> Result<ModuleInfo, String> {
    for _ in 0..30 {
        match module_host::info(path, name) {
            Err(err) if err.contains("busy") => std::thread::sleep(Duration::from_millis(100)),
            other => return other,
        }
    }
    module_host::info(path, name)
}

fn install(dir: &Path, program: &str, name: &str) -> (PathBuf, ModuleInfo) {
    let path = copy_to(dir, program, name);
    let info = info_of(&path, name).unwrap();
    (path, info)
}

#[test]
fn the_example_module_answers_info() {
    let dir = tempfile::tempdir().unwrap();
    let (_, info) = install(dir.path(), SUMMARY, "summary");
    assert_eq!(info.name, "summary");
    assert_eq!(info.display_name.as_deref(), Some("Summary"));
    assert_eq!(info.interface, 1);
    assert!(info.reads.is_empty());
    assert_eq!(info.writes, ["txt"]);
}

#[test]
fn the_listing_asks_only_valid_names_in_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    copy_to(dir.path(), SUMMARY, "summary");
    copy_to(dir.path(), MISBEHAVE, "info-name");
    // A name Dutchman already uses, and files that are not modules, are never started.
    copy_to(dir.path(), MISBEHAVE, "print");
    std::fs::write(dir.path().join("notes.txt"), "x").unwrap();
    std::fs::create_dir(dir.path().join("dutchman-folder")).unwrap();
    let mut listed = module_host::installed_in(dir.path());
    for _ in 0..30 {
        let busy = listed
            .iter()
            .any(|module| module.info.as_ref().is_err_and(|err| err.contains("busy")));
        if !busy {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        listed = module_host::installed_in(dir.path());
    }
    let names: Vec<String> = listed
        .iter()
        .map(|module| {
            let file = module.path.file_name().unwrap().to_string_lossy();
            file.strip_suffix(std::env::consts::EXE_SUFFIX)
                .unwrap_or(&file)
                .to_owned()
        })
        .collect();
    assert_eq!(names, ["dutchman-info-name", "dutchman-summary"]);
    assert!(listed[0].info.as_ref().unwrap_err().contains("name"));
    assert_eq!(listed[1].info.as_ref().unwrap().name, "summary");
}

#[test]
fn a_path_finds_a_program() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_to(dir.path(), SUMMARY, "summary");
    assert_eq!(module_host::find(path.to_str().unwrap()).unwrap(), path);
    assert_eq!(module_host::program_name(&path).unwrap(), "summary");
}

#[test]
fn the_example_writes_a_summary() {
    let root = tempfile::tempdir().unwrap();
    let handover = handover(root.path());
    let (program, info) = install(root.path(), SUMMARY, "summary");
    let out_dir = root.path().join("out");
    std::fs::create_dir(&out_dir).unwrap();
    let output = out_dir.join("plate.txt");
    let written = module_host::write(
        &program,
        &info,
        &handover,
        &output,
        false,
        &WriteLimits::default(),
    )
    .unwrap();
    let text = std::fs::read_to_string(&output).unwrap();
    for wanted in [
        "Design: Test plate",
        "Width = 20.0 mm",
        "Count = 3",
        "1. Sketch 1: sketch",
        "2. Pad: extrude",
        "3. Loft: unread",
        "not read: lofts are not read yet",
        "Body (solid)",
    ] {
        assert!(text.contains(wanted), "{wanted:?} is not in:\n{text}");
    }
    assert_eq!(written.history, Kept::Partly);
    let outcomes: Vec<Outcome> = written.steps.iter().map(|step| step.outcome).collect();
    assert_eq!(
        outcomes,
        [Outcome::Mapped, Outcome::Mapped, Outcome::Dropped]
    );
    assert_eq!(written.steps[0].name.as_deref(), Some("Sketch 1"));
    assert_eq!(
        written.steps[2].reason.as_deref(),
        Some("lofts are not read yet")
    );
    assert_eq!(written.notes.len(), 1);
    assert_eq!(written.notes[0].severity, Severity::Info);
    // Only the file is in the folder: no temporary file is left.
    let names: Vec<OsString> = std::fs::read_dir(&out_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, [OsString::from("plate.txt")]);
}

#[test]
fn a_file_is_kept_unless_replacing_is_allowed() {
    let root = tempfile::tempdir().unwrap();
    let handover = handover(root.path());
    let (program, info) = install(root.path(), SUMMARY, "summary");
    let output = root.path().join("plate.txt");
    std::fs::write(&output, "keep").unwrap();
    let limits = WriteLimits::default();
    let err = module_host::write(&program, &info, &handover, &output, false, &limits).unwrap_err();
    assert!(err.contains("already exists"), "{err}");
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "keep");
    module_host::write(&program, &info, &handover, &output, true, &limits).unwrap();
    assert!(std::fs::read_to_string(&output)
        .unwrap()
        .starts_with("Design: Test plate"));
}

#[test]
fn an_extension_the_module_does_not_write_is_refused_before_it_runs() {
    let root = tempfile::tempdir().unwrap();
    let handover = handover(root.path());
    let (program, info) = install(root.path(), SUMMARY, "summary");
    let limits = WriteLimits::default();
    for (name, wanted) in [("plate.sc", "writes .txt"), ("plate", "no extension")] {
        let output = root.path().join(name);
        let err =
            module_host::write(&program, &info, &handover, &output, false, &limits).unwrap_err();
        assert!(err.contains(wanted), "{err}");
        assert!(!output.exists());
    }
    let missing = root.path().join("no-folder").join("plate.txt");
    let err = module_host::write(&program, &info, &handover, &missing, false, &limits).unwrap_err();
    assert!(err.contains("does not exist"), "{err}");
}

#[test]
fn a_folder_without_a_history_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let empty = root.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let (program, info) = install(root.path(), SUMMARY, "summary");
    let output = root.path().join("plate.txt");
    let err = module_host::write(
        &program,
        &info,
        &empty,
        &output,
        false,
        &WriteLimits::default(),
    )
    .unwrap_err();
    assert!(err.contains("history.json"), "{err}");
    assert!(!output.exists());
}

#[test]
fn a_folder_in_another_schema_says_to_update() {
    let root = tempfile::tempdir().unwrap();
    let handover = handover(root.path());
    let manifest = std::fs::read_to_string(handover.join("manifest.json")).unwrap();
    std::fs::write(
        handover.join("manifest.json"),
        manifest.replace("handover/1", "handover/2"),
    )
    .unwrap();
    let (program, info) = install(root.path(), SUMMARY, "summary");
    let output = root.path().join("plate.txt");
    let err = module_host::write(
        &program,
        &info,
        &handover,
        &output,
        false,
        &WriteLimits::default(),
    )
    .unwrap_err();
    assert!(err.contains("Update this module or Dutchman"), "{err}");
    assert!(!output.exists());
}

/// A run of a misbehaving module against a file that is already there.
struct Case {
    _root: tempfile::TempDir,
    output: PathBuf,
}

impl Case {
    /// The output is as it was, and the folder holds nothing else.
    fn assert_untouched(&self) {
        assert_eq!(std::fs::read_to_string(&self.output).unwrap(), "keep");
        let names: Vec<OsString> = std::fs::read_dir(self.output.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, [OsString::from("result.txt")]);
    }
}

/// Runs the test module `mode` (its file name) and asks it to replace `result.txt`.
fn attempt(mode: &str, limits: &WriteLimits) -> (Result<Written, String>, Case) {
    let root = tempfile::tempdir().unwrap();
    let handover = handover(root.path());
    let (program, info) = install(root.path(), MISBEHAVE, mode);
    let out_dir = root.path().join("out");
    std::fs::create_dir(&out_dir).unwrap();
    let output = out_dir.join("result.txt");
    std::fs::write(&output, "keep").unwrap();
    let result = module_host::write(&program, &info, &handover, &output, true, limits);
    (
        result,
        Case {
            _root: root,
            output,
        },
    )
}

/// The module `mode` fails with a message that has `wanted` in it, and nothing changes.
fn fails(mode: &str, limits: &WriteLimits, wanted: &str) {
    let (result, case) = attempt(mode, limits);
    let err = result.unwrap_err();
    assert!(err.contains(wanted), "{mode}: {err}");
    case.assert_untouched();
}

#[test]
fn a_module_that_never_finishes_is_stopped() {
    let limits = WriteLimits {
        timeout: Duration::from_secs(1),
        ..WriteLimits::default()
    };
    let started = Instant::now();
    fails("hang", &limits, "did not finish writing within 1 seconds");
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn a_program_a_module_leaves_behind_does_not_outlast_the_limit() {
    let limits = WriteLimits {
        timeout: Duration::from_secs(2),
        ..WriteLimits::default()
    };
    let started = Instant::now();
    fails(
        "leftover",
        &limits,
        "did not finish writing within 2 seconds",
    );
    assert!(started.elapsed() < Duration::from_secs(15));
}

#[test]
fn a_reply_that_is_too_long_is_an_error() {
    let limits = WriteLimits {
        reply_bytes: 1024,
        ..WriteLimits::default()
    };
    fails("flood", &limits, "standard output");
}

#[test]
fn a_module_that_writes_without_end_is_stopped_while_it_runs() {
    let limits = WriteLimits {
        output_bytes: 1 << 20,
        timeout: Duration::from_secs(60),
        ..WriteLimits::default()
    };
    let started = Instant::now();
    fails("fill-forever", &limits, "wrote more than Dutchman accepts");
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn a_file_over_the_limit_is_refused() {
    let limits = WriteLimits {
        output_bytes: 1 << 20,
        ..WriteLimits::default()
    };
    fails("bigfile", &limits, "wrote more than Dutchman accepts");
}

#[test]
fn what_is_not_a_plain_file_is_refused() {
    let limits = WriteLimits::default();
    fails("directory", &limits, "not as a plain file");
    #[cfg(unix)]
    fails("symlink", &limits, "not as a plain file");
}

#[test]
fn the_wrong_files_are_refused() {
    let limits = WriteLimits::default();
    fails("second-file", &limits, "more than the one file");
    fails("no-file", &limits, "did not write result.txt");
    fails("empty-file", &limits, "is empty");
}

#[test]
fn a_failing_module_shows_its_message_and_leaves_nothing() {
    let (result, case) = attempt("exit-fail", &WriteLimits::default());
    let err = result.unwrap_err();
    assert!(
        err.contains("exit status 3") && err.contains("boom"),
        "{err}"
    );
    case.assert_untouched();
    // Its working folder is gone.
    let folder = err.split("boom in ").nth(1).unwrap().trim();
    assert!(!Path::new(folder).exists(), "{folder} is still there");
}

#[test]
fn a_refusal_shows_its_message() {
    fails("refuse", &WriteLimits::default(), "cannot do that");
}

#[test]
fn a_reply_that_is_not_json_or_in_another_schema_is_an_error() {
    let limits = WriteLimits::default();
    fails("not-json", &limits, "not JSON");
    fails("wrong-schema", &limits, "dutchman.module-written/1");
}

#[test]
fn an_info_in_another_schema_name_or_interface_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    for (mode, wanted) in [
        ("info-schema", "schema"),
        ("info-name", "name"),
        ("info-interface", "Update Dutchman"),
    ] {
        let path = copy_to(dir.path(), MISBEHAVE, mode);
        let err = info_of(&path, mode).unwrap_err();
        assert!(err.contains(wanted), "{mode}: {err}");
    }
}

#[test]
// A plain `Command`, for comparison with how Dutchman starts a module: no console handling is needed.
#[allow(clippy::disallowed_methods)]
fn a_secret_looking_variable_does_not_reach_the_module() {
    std::env::set_var("DUTCHMAN_TEST_SECRET_TOKEN", "hunter2");
    // The variable is there for a program started the plain way.
    let dir = tempfile::tempdir().unwrap();
    let program = copy_to(dir.path(), MISBEHAVE, "env");
    let direct = dir.path().join("direct.txt");
    let started = || {
        std::process::Command::new(&program)
            .args(["write", "x", "--out"])
            .arg(&direct)
            .env("DUTCHMAN_TEST_SECRET_TOKEN", "hunter2")
            .output()
    };
    // The copy may be busy for a moment, as in `info_of`.
    let mut ran = started();
    for _ in 0..30 {
        if ran.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        ran = started();
    }
    assert!(ran.unwrap().status.success());
    assert!(std::fs::read_to_string(&direct)
        .unwrap()
        .starts_with("token=present path=present"));

    let (result, case) = attempt("env", &WriteLimits::default());
    result.unwrap();
    let text = std::fs::read_to_string(&case.output).unwrap();
    assert!(text.starts_with("token=absent path=present cwd="), "{text}");
    // The module ran in a folder of its own, which is gone now.
    let folder = Path::new(text.split("cwd=").nth(1).unwrap());
    assert!(folder
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("dutchman-module-"));
    assert!(!folder.exists());
}

#[test]
fn a_reply_is_matched_with_the_history() {
    let (result, case) = attempt("reports", &WriteLimits::default());
    let written = result.unwrap();
    assert_eq!(std::fs::read_to_string(&case.output).unwrap(), "hello");
    assert_eq!(written.history, Kept::Partly);
    let outcomes: Vec<Outcome> = written.steps.iter().map(|step| step.outcome).collect();
    assert_eq!(
        outcomes,
        [Outcome::Mapped, Outcome::Frozen, Outcome::NotReported]
    );
    assert_eq!(written.steps[1].reason.as_deref(), Some("kept as a shape"));
    let notes: Vec<&str> = written
        .notes
        .iter()
        .map(|note| note.message.as_str())
        .collect();
    assert_eq!(notes.len(), 3, "{notes:?}");
    assert_eq!(notes[0], "hello");
    assert!(notes[1].contains("did not hand over") && notes[1].contains("nope"));
    assert!(notes[2].contains("more than once"));
}
