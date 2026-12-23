//! End to end: `dutchman module check` (Dutchman's own check of a module) against the example
//! module, which keeps the whole contract, and against test programs that break it in the way
//! their file name says. Everything here is synthetic.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dutchman_core::module_check::{self, Checked, Verdict};
use dutchman_core::module_host::WriteLimits;

const SUMMARY: &str = env!("CARGO_BIN_EXE_dutchman-summary");
const MISBEHAVE: &str = env!("CARGO_BIN_EXE_dutchman-misbehave");

/// Copies `program` to `<dir>/dutchman-<name>`.
fn copy_to(dir: &Path, program: &str, name: &str) -> PathBuf {
    let path = dir.join(format!("dutchman-{name}{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(program, &path).unwrap();
    path
}

/// The sample handover the command uses.
fn sample(dir: &Path) -> PathBuf {
    let folder = dir.join("handover");
    module_check::sample_handover(&folder).unwrap();
    folder
}

/// A handover of three steps, `s1` to `s3`, the last of them unread.
fn small(dir: &Path) -> PathBuf {
    let folder = dir.join("small");
    std::fs::create_dir(&folder).unwrap();
    let manifest = serde_json::json!({
        "schema": "dutchman.handover/1", "dutchman": "0.0.0", "name": "Test plate",
        "source": {"format": "fcstd"}, "units": {"length": "mm", "angle": "rad"},
        "history": "history.json", "steps": {"total": 3, "unread": 1}, "shape": null,
    });
    let step = |id: &str, operation: serde_json::Value| {
        serde_json::json!({"id": id, "name": id, "suppressed": false, "rolled_back": false,
                           "operation": operation})
    };
    let history = serde_json::json!({
        "schema": "dutchman.history/1", "source": {"format": "fcstd", "name": "Test plate"},
        "units": {"length": "mm", "angle": "rad"}, "state": "partial",
        "parameters": [], "sketches": [], "bodies": [],
        "steps": [
            step("s1", serde_json::json!({"kind": "sketch", "sketch": "k1"})),
            step("s2", serde_json::json!({"kind": "extrude"})),
            step("s3", serde_json::json!({"kind": "unread", "reason": "not yet"})),
        ],
    });
    std::fs::write(folder.join("manifest.json"), manifest.to_string()).unwrap();
    std::fs::write(folder.join("history.json"), history.to_string()).unwrap();
    folder
}

fn limits() -> WriteLimits {
    WriteLimits {
        timeout: Duration::from_secs(20),
        ..WriteLimits::default()
    }
}

/// Checks a program just copied. A program copied a moment ago can be "busy" while a test running
/// beside this one starts a process, so a check that failed for that is made again.
fn run_check(program: &Path, handover: &Path, limits: &WriteLimits) -> Checked {
    let with = program.to_str().unwrap();
    for _ in 0..30 {
        let checked = module_check::check_with(with, handover, limits);
        let busy = checked
            .points
            .iter()
            .any(|point| point.verdict == Verdict::Failed && point.message.contains("busy"));
        if !busy {
            return checked;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    module_check::check_with(with, handover, limits)
}

fn verdict(checked: &Checked, id: &str) -> Verdict {
    checked
        .points
        .iter()
        .find(|point| point.id == id)
        .unwrap_or_else(|| panic!("no point {id}"))
        .verdict
}

fn message<'a>(checked: &'a Checked, id: &str) -> &'a str {
    &checked
        .points
        .iter()
        .find(|point| point.id == id)
        .unwrap()
        .message
}

/// The ids of the points that failed.
fn failed(checked: &Checked) -> Vec<&'static str> {
    checked
        .points
        .iter()
        .filter(|point| point.verdict == Verdict::Failed)
        .map(|point| point.id)
        .collect()
}

/// Checks the test module `mode` on the small handover.
fn misbehaving(mode: &str, limits: &WriteLimits) -> Checked {
    let dir = tempfile::tempdir().unwrap();
    let handover = small(dir.path());
    let program = copy_to(dir.path(), MISBEHAVE, mode);
    run_check(&program, &handover, limits)
}

#[test]
fn the_example_keeps_the_whole_contract() {
    let dir = tempfile::tempdir().unwrap();
    let handover = sample(dir.path());
    let program = copy_to(dir.path(), SUMMARY, "summary");
    let checked = run_check(&program, &handover, &limits());
    for point in &checked.points {
        assert_eq!(
            point.verdict,
            Verdict::Passed,
            "{}: {}",
            point.id,
            point.message
        );
    }
    assert_eq!(checked.failed(), 0);
    assert_eq!(checked.not_checked(), 0);
    assert_eq!(checked.passed(), checked.points.len());
    let (name, version) = checked.module.unwrap();
    assert_eq!(name, "summary");
    assert_eq!(version, env!("CARGO_PKG_VERSION"));
    // The handover is as it was, and the check left no file in it.
    let mut names: Vec<String> = std::fs::read_dir(&handover)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["history.json", "manifest.json"]);
}

#[test]
fn the_sample_is_a_handover_a_module_can_read() {
    let dir = tempfile::tempdir().unwrap();
    let handover = sample(dir.path());
    let steps = dutchman_core::module_host::history_steps(&handover).unwrap();
    assert_eq!(steps.len(), 5);
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(handover.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["schema"], "dutchman.handover/1");
    assert_eq!(manifest["steps"]["total"], 5);
    assert!(manifest["shape"].is_null());
}

#[test]
fn a_program_that_is_not_there_stops_the_check_with_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let handover = sample(dir.path());
    let missing = dir.path().join("dutchman-nothing");
    let checked = module_check::check_with(missing.to_str().unwrap(), &handover, &limits());
    assert_eq!(failed(&checked), ["program.found"]);
    assert!(checked.program.is_none());
    assert!(checked
        .points
        .iter()
        .filter(|point| point.id != "program.found")
        .all(|point| point.verdict == Verdict::NotChecked && !point.message.is_empty()));
}

#[test]
fn a_name_dutchman_does_not_accept_is_never_started() {
    let dir = tempfile::tempdir().unwrap();
    let handover = sample(dir.path());
    // A program that would leave a trace if it ran.
    let program = copy_to(dir.path(), MISBEHAVE, "print");
    let checked = module_check::check_with(program.to_str().unwrap(), &handover, &limits());
    assert_eq!(failed(&checked), ["program.name"]);
    assert_eq!(verdict(&checked, "info.run"), Verdict::NotChecked);
}

#[test]
fn a_wrong_info_is_named_point_by_point_and_no_write_is_tried() {
    for (mode, id) in [
        ("info-schema", "info.schema"),
        ("info-name", "info.name"),
        ("info-interface", "info.interface"),
    ] {
        let checked = misbehaving(mode, &limits());
        assert_eq!(failed(&checked), [id], "{mode}");
        assert_eq!(
            verdict(&checked, "write.run"),
            Verdict::NotChecked,
            "{mode}"
        );
        assert!(!message(&checked, "write.run").is_empty(), "{mode}");
    }
}

#[test]
fn a_module_that_does_not_start_or_say_its_name_fails_where_it_breaks() {
    let dir = tempfile::tempdir().unwrap();
    let handover = sample(dir.path());
    // Not a program at all.
    let path = dir.path().join("dutchman-fake");
    std::fs::write(&path, "not a program").unwrap();
    let checked = module_check::check_with(path.to_str().unwrap(), &handover, &limits());
    assert_eq!(failed(&checked), ["info.run"]);
    assert_eq!(verdict(&checked, "info.json"), Verdict::NotChecked);
}

#[test]
fn a_module_that_hangs_is_stopped_and_not_started_again() {
    let limits = WriteLimits {
        timeout: Duration::from_secs(1),
        ..WriteLimits::default()
    };
    let started = Instant::now();
    let checked = misbehaving("hang", &limits);
    assert_eq!(failed(&checked), ["write.time"]);
    assert!(message(&checked, "write.time").contains("1 seconds"));
    for id in ["write.run", "file.exists", "refusal.exit", "future.kind"] {
        assert_eq!(verdict(&checked, id), Verdict::NotChecked, "{id}");
    }
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn a_reply_that_is_too_long_and_a_module_that_writes_too_much_are_stopped() {
    let long = WriteLimits {
        reply_bytes: 1024,
        ..limits()
    };
    assert_eq!(failed(&misbehaving("flood", &long)), ["write.reply_size"]);
    let full = WriteLimits {
        output_bytes: 1 << 20,
        ..limits()
    };
    assert_eq!(failed(&misbehaving("fill-forever", &full)), ["write.disk"]);
}

#[test]
fn a_failing_write_shows_the_modules_own_words() {
    let checked = misbehaving("exit-fail", &limits());
    assert_eq!(failed(&checked), ["write.run"]);
    assert!(message(&checked, "write.run").contains("exit status 3"));
    assert!(message(&checked, "write.run").contains("boom"));
    assert_eq!(verdict(&checked, "file.exists"), Verdict::NotChecked);
    // A refusal that says why is a refusal, and still a failure to write a valid design.
    let checked = misbehaving("refuse", &limits());
    assert_eq!(failed(&checked), ["write.run"]);
    assert!(message(&checked, "write.run").contains("cannot do that"));
    assert_eq!(verdict(&checked, "refusal.exit"), Verdict::Passed);
    assert_eq!(verdict(&checked, "refusal.message"), Verdict::Passed);
}

#[test]
fn a_reply_that_is_not_the_contract_fails_the_reply_point() {
    for mode in ["not-json", "wrong-schema"] {
        let checked = misbehaving(mode, &limits());
        assert!(failed(&checked).contains(&"write.reply"), "{mode}");
        assert_eq!(verdict(&checked, "write.run"), Verdict::Passed, "{mode}");
        assert_eq!(verdict(&checked, "steps.known"), Verdict::NotChecked);
    }
}

#[test]
fn each_thing_wrong_with_the_file_has_its_own_point() {
    let cases: &[(&str, &[&str])] = &[
        ("no-file", &["file.exists"]),
        ("second-file", &["file.only"]),
        ("empty-file", &["file.content"]),
        ("directory", &["file.plain"]),
        #[cfg(unix)]
        ("symlink", &["file.plain"]),
    ];
    for (mode, expected) in cases {
        let checked = misbehaving(mode, &limits());
        let mut found = failed(&checked);
        // None of these reports a step.
        found.retain(|id| {
            !id.starts_with("steps.") && !id.starts_with("future.") && !id.starts_with("refusal.")
        });
        assert_eq!(&found, expected, "{mode}");
    }
    let checked = misbehaving("no-file", &limits());
    assert!(message(&checked, "file.exists").contains("check-output.txt"));
    // A file that is not there is not looked at further, and the module is not asked again.
    assert_eq!(verdict(&checked, "file.plain"), Verdict::NotChecked);
    assert_eq!(verdict(&checked, "future.field"), Verdict::NotChecked);
}

#[test]
fn a_module_that_writes_into_the_handover_is_told() {
    let checked = misbehaving("scribble", &limits());
    assert_eq!(failed(&checked), ["handover.untouched"]);
    assert!(message(&checked, "handover.untouched").contains("extra.txt"));
}

#[test]
fn a_reply_is_read_against_the_steps_that_were_handed_over() {
    // It reports s1 and s2, one of them twice, and an id that was never handed over, and not s3.
    let checked = misbehaving("reports", &limits());
    assert_eq!(
        failed(&checked),
        [
            "steps.known",
            "steps.complete",
            "steps.once",
            "refusal.exit",
            "future.kind"
        ]
    );
    assert!(message(&checked, "steps.known").contains("`nope`"));
    assert!(message(&checked, "steps.complete").contains("1 of 3"));
}

#[test]
fn a_reply_with_no_steps_misses_every_one() {
    let checked = misbehaving("plain", &limits());
    assert!(failed(&checked).contains(&"steps.complete"));
    assert!(message(&checked, "steps.complete").contains("3 of 3"));
    // It also never refuses: with no history it still says it wrote a file.
    assert!(failed(&checked).contains(&"refusal.exit"));
    assert_eq!(verdict(&checked, "write.run"), Verdict::Passed);
}

#[test]
fn a_reply_that_is_too_long_or_odd_in_its_text_is_told_what_dutchman_does() {
    let checked = misbehaving("long-text", &limits());
    assert_eq!(verdict(&checked, "steps.text"), Verdict::Failed);
    let text = message(&checked, "steps.text");
    for wanted in ["longer than 500", "longer than 1,000", "other than Info"] {
        assert!(text.contains(wanted), "{text}");
    }
}

#[test]
fn a_module_that_fails_on_a_new_field_or_maps_a_new_kind_is_told() {
    let checked = misbehaving("strict-fields", &limits());
    assert_eq!(verdict(&checked, "future.field"), Verdict::Failed);
    assert!(message(&checked, "future.field").contains("x_future"));
    assert_eq!(verdict(&checked, "future.kind"), Verdict::Passed);
    let checked = misbehaving("maps-all", &limits());
    assert_eq!(verdict(&checked, "future.kind"), Verdict::Failed);
    assert!(message(&checked, "future.kind").contains("mapped"));
    assert_eq!(verdict(&checked, "future.field"), Verdict::Passed);
}

#[test]
fn a_refusal_without_a_reason_is_told() {
    let checked = misbehaving("silent", &limits());
    assert_eq!(verdict(&checked, "refusal.exit"), Verdict::Passed);
    assert_eq!(verdict(&checked, "refusal.message"), Verdict::Failed);
}
