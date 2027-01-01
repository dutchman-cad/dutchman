//! End to end: `dutchman module check` (Dutchman's own check of a module) against the example
//! module, which keeps the whole contract, and against test programs that break it in the way
//! their file name says. Everything here is synthetic.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dutchman_core::module_check::{self, Checked, Design, Verdict};
use dutchman_core::module_host::WriteLimits;

const SUMMARY: &str = env!("CARGO_BIN_EXE_dutchman-summary");
const MISBEHAVE: &str = env!("CARGO_BIN_EXE_dutchman-misbehave");

const ASSEMBLY_POINTS: [&str; 8] = [
    "assembly.run",
    "assembly.reply",
    "assembly.file",
    "assembly.steps",
    "assembly.text",
    "assembly.untouched",
    "assembly.nested",
    "assembly.field",
];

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
    run_design(program, Design::Part(handover), limits)
}

/// [`run_check`] with a part or an assembly.
fn run_design(program: &Path, design: Design<'_>, limits: &WriteLimits) -> Checked {
    let with = program.to_str().unwrap();
    for _ in 0..30 {
        let checked = module_check::check_design(with, design, limits);
        let busy = checked
            .points
            .iter()
            .any(|point| point.verdict == Verdict::Failed && point.message.contains("busy"));
        if !busy {
            return checked;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    module_check::check_design(with, design, limits)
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
        // It writes from one part, and its `info` does not say that it takes assemblies.
        if point.id.starts_with("assembly.") {
            assert_eq!(point.verdict, Verdict::NotChecked, "{}", point.id);
            assert!(point.message.contains("takes assemblies"), "{}", point.id);
            continue;
        }
        assert_eq!(
            point.verdict,
            Verdict::Passed,
            "{}: {}",
            point.id,
            point.message
        );
    }
    assert_eq!(checked.failed(), 0);
    assert_eq!(checked.not_checked(), ASSEMBLY_POINTS.len());
    assert!(checked.refused.is_none());
    assert!(!checked.tried_assembly());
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

#[test]
fn a_module_that_takes_assemblies_is_handed_one() {
    let checked = misbehaving("asm-sound", &limits());
    for point in &checked.points {
        assert_eq!(
            point.verdict,
            Verdict::Passed,
            "{}: {}",
            point.id,
            point.message
        );
    }
    assert!(checked.tried_assembly());
}

#[test]
fn the_sample_assembly_is_a_handover_with_steps_and_a_part_folder() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("assembly");
    module_check::sample_assembly(&folder).unwrap();
    let read = |name: &str| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(folder.join(name)).unwrap()).unwrap()
    };
    let steps = |folder: &Path| dutchman_core::module_host::history_steps(folder).unwrap();
    let manifest = read("manifest.json");
    assert_eq!(manifest["kind"], "assembly");
    assert_eq!(manifest["dutchman"], env!("CARGO_PKG_VERSION"));
    // Without a step the check could not see whether the module reports each one.
    assert_eq!(manifest["steps"]["total"], steps(&folder).len());
    assert_eq!(steps(&folder).len(), 2);
    let document = read("assembly.json");
    assert_eq!(document["schema"], "dutchman.assembly/1");
    let parts = document["parts"].as_array().unwrap();
    assert_eq!(manifest["parts"]["total"], parts.len());
    for part in parts {
        let Some(inside) = part["folder"].as_str() else {
            assert_eq!(part["state"], "unread");
            continue;
        };
        // What the list says about a part is what its folder holds, and no shape is promised.
        let inner = read(&format!("{inside}/manifest.json"));
        assert_eq!(part["name"], inner["name"]);
        assert_eq!(part["steps"], inner["steps"]);
        assert_eq!(part["steps"]["total"], steps(&folder.join(inside)).len());
        assert!(inner["shape"].is_null());
    }
}

#[test]
fn the_nested_sample_lists_what_is_in_its_folders() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("nested");
    module_check::sample_nested(&folder).unwrap();
    let read = |path: PathBuf| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    };
    let steps = |folder: &Path| dutchman_core::module_host::history_steps(folder).unwrap();
    let manifest = read(folder.join("manifest.json"));
    let document = read(folder.join("assembly.json"));
    assert_eq!(manifest["steps"]["total"], steps(&folder).len());
    let part = &document["parts"][0];
    assert_eq!(part["kind"], "assembly");
    let inside = folder.join(part["folder"].as_str().unwrap());
    let inner = read(inside.join("manifest.json"));
    assert_eq!(inner["kind"], "assembly");
    assert_eq!(part["name"], inner["name"]);
    assert_eq!(part["steps"], inner["steps"]);
    // The held path names one instance at each level.
    let below = read(inside.join("assembly.json"));
    let ids = |document: &serde_json::Value| -> Vec<serde_json::Value> {
        let rows = document["instances"].as_array().unwrap();
        rows.iter().map(|row| row["id"].clone()).collect()
    };
    let held = &document["held"][0];
    assert!(ids(&document).contains(&held[0]));
    assert!(ids(&below).contains(&held[1]));
    // No id of the top history is one of the sub-assembly's, so a mix-up shows.
    for (id, _) in steps(&folder) {
        assert!(steps(&inside).iter().all(|(other, _)| *other != id));
    }
}

#[test]
fn a_module_that_hangs_on_a_sub_assembly_is_not_started_again() {
    let limits = WriteLimits {
        timeout: Duration::from_secs(5),
        ..WriteLimits::default()
    };
    let checked = misbehaving("asm-hang-nested", &limits);
    assert_eq!(failed(&checked), ["assembly.nested"]);
    assert!(message(&checked, "assembly.nested").contains("5 seconds"));
    assert_eq!(verdict(&checked, "assembly.run"), Verdict::Passed);
    assert_eq!(verdict(&checked, "assembly.field"), Verdict::NotChecked);
    assert!(message(&checked, "assembly.field").contains("not started again"));
}

#[test]
fn each_thing_wrong_with_an_assembly_has_its_own_point() {
    for (mode, id, word) in [
        ("asm-refuse", "assembly.run", "no assemblies today"),
        ("asm-not-json", "assembly.reply", "one JSON object"),
        ("asm-wrong-schema", "assembly.reply", "schema"),
        ("asm-no-file", "assembly.file", "check-output.txt"),
        ("asm-second-file", "assembly.file", "more than the one file"),
        ("asm-no-steps", "assembly.steps", "2 of 2 steps"),
        ("asm-part-steps", "assembly.steps", "5 step ids"),
        ("asm-twice", "assembly.steps", "more than once"),
        ("asm-no-id", "assembly.text", "1 step entries have no `id`"),
        ("asm-many-notes", "assembly.text", "1 notes are past"),
        (
            "asm-flat",
            "assembly.nested",
            "cannot read a part of this kind",
        ),
        ("asm-strict-fields", "assembly.field", "x_future"),
        ("asm-scribble", "assembly.untouched", "extra.txt"),
    ] {
        let checked = misbehaving(mode, &limits());
        assert_eq!(failed(&checked), [id], "{mode}");
        let said = message(&checked, id);
        assert!(said.contains(word), "{mode}: {said}");
        assert!(checked.refused.is_none(), "{mode}");
        for other in ASSEMBLY_POINTS {
            // A point that was not looked at says why.
            assert!(
                verdict(&checked, other) != Verdict::NotChecked
                    || !message(&checked, other).is_empty(),
                "{mode} {other}"
            );
        }
    }
}

#[test]
fn a_module_that_hangs_on_an_assembly_is_stopped() {
    // The parts are written in this time too, so it is not as short as for `hang`.
    let limits = WriteLimits {
        timeout: Duration::from_secs(5),
        ..WriteLimits::default()
    };
    let checked = misbehaving("asm-hang", &limits);
    assert_eq!(failed(&checked), ["assembly.run"]);
    assert!(message(&checked, "assembly.run").contains("5 seconds"));
    assert_eq!(verdict(&checked, "assembly.untouched"), Verdict::Passed);
    assert_eq!(verdict(&checked, "assembly.reply"), Verdict::NotChecked);
}

#[test]
fn an_assemblies_field_that_is_not_true_or_false_leaves_the_assembly_unchecked() {
    let checked = misbehaving("asm-odd-info", &limits());
    assert_eq!(failed(&checked), ["info.assemblies"]);
    assert_eq!(verdict(&checked, "write.run"), Verdict::Passed);
    for id in ASSEMBLY_POINTS {
        assert_eq!(verdict(&checked, id), Verdict::NotChecked, "{id}");
        assert!(message(&checked, id).contains("true or false"), "{id}");
    }
}

#[test]
fn a_module_that_was_stopped_is_not_started_again() {
    let limits = WriteLimits {
        timeout: Duration::from_secs(5),
        ..WriteLimits::default()
    };
    let checked = misbehaving("hang-empty", &limits);
    assert_eq!(failed(&checked), ["refusal.exit"]);
    for id in ["future.field", "future.kind"] {
        assert_eq!(verdict(&checked, id), Verdict::NotChecked, "{id}");
        assert!(message(&checked, id).contains("not started again"), "{id}");
    }
    let checked = misbehaving("hang-field", &limits);
    assert_eq!(failed(&checked), ["future.field"]);
    assert_eq!(verdict(&checked, "future.kind"), Verdict::NotChecked);
}

#[test]
fn an_assembly_of_your_own_takes_the_place_of_the_sample_assembly() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("own");
    module_check::sample_assembly(&folder).unwrap();
    // An assembly whose own file holds no steps, as in most formats.
    let path = folder.join("history.json");
    let mut history: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    history["steps"] = serde_json::json!([]);
    std::fs::write(&path, history.to_string()).unwrap();
    let program = copy_to(dir.path(), MISBEHAVE, "asm-sound");
    let checked = run_design(&program, Design::Assembly(&folder), &limits());
    assert!(failed(&checked).is_empty(), "{:?}", failed(&checked));
    // The part points are for the built-in sample design.
    assert_eq!(verdict(&checked, "steps.complete"), Verdict::Passed);
    assert_eq!(verdict(&checked, "assembly.run"), Verdict::Passed);
    assert_eq!(verdict(&checked, "assembly.steps"), Verdict::NotChecked);
    assert!(message(&checked, "assembly.steps").contains("no steps"));
    // These two are for built-in samples.
    assert_eq!(verdict(&checked, "assembly.nested"), Verdict::Passed);
    assert_eq!(verdict(&checked, "assembly.field"), Verdict::Passed);
}

#[test]
fn an_assembly_is_not_handed_to_a_module_that_does_not_take_them() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("own");
    module_check::sample_assembly(&folder).unwrap();
    // It would write into the folder if it were given it.
    let program = copy_to(dir.path(), MISBEHAVE, "scribble");
    let checked = run_design(&program, Design::Assembly(&folder), &limits());
    assert!(failed(&checked).is_empty());
    let refused = checked.refused.as_deref().unwrap();
    assert!(
        refused.contains("the scribble module does not say"),
        "{refused}"
    );
    assert_eq!(verdict(&checked, "info.run"), Verdict::Passed);
    for id in ["write.run", "refusal.exit", "assembly.run"] {
        assert_eq!(verdict(&checked, id), Verdict::NotChecked, "{id}");
    }
    assert!(!folder.join("extra.txt").exists());
}
