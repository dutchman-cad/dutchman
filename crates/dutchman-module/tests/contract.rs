//! A module's command line: its replies, and that every step is reported exactly once.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use common::Folder;
use dutchman_module::contract::{Kept, Severity};
use dutchman_module::history::History;
use dutchman_module::{run, Error, Handover, Info, Module, Report};
use serde_json::{json, Value};

type Writer = fn(&Handover, &Path, &mut Report) -> Result<(), Error>;

/// A module that writes with the function of a test.
struct Fake {
    info: Info,
    write: Writer,
}

impl Module for Fake {
    fn info(&self) -> Info {
        self.info.clone()
    }

    fn write(&self, design: &Handover, out: &Path, report: &mut Report) -> Result<(), Error> {
        (self.write)(design, out, report)
    }

    fn read(&self, file: &Path, out: &Path) -> Result<(), Error> {
        fs::copy(file, out.join("manifest.json"))?;
        Ok(())
    }
}

fn fake(write: Writer) -> Fake {
    Fake {
        info: Info::new("fake", "1.0.0")
            .writes(&["txt"])
            .reads(&["boxes"]),
        write,
    }
}

fn call(module: &Fake, args: &[&dyn AsRef<Path>]) -> (bool, Value) {
    let args: Vec<OsString> = args
        .iter()
        .map(|arg| {
            let path: &Path = arg.as_ref();
            path.as_os_str().to_owned()
        })
        .collect();
    let mut printed = Vec::new();
    let worked = run(module, &args, &mut printed);
    let reply = serde_json::from_slice(&printed).expect("one JSON object");
    (worked, reply)
}

fn write_with(module: &Fake, folder: &Folder) -> (bool, Value) {
    let out = Folder::new();
    call(
        module,
        &[
            &"write",
            &folder.0,
            &"--out",
            &out.0.join("a.txt"),
            &"--json",
        ],
    )
}

fn three_steps() -> Value {
    common::history(json!([
        common::step("s1", json!({"kind": "stored_shape"})),
        common::step(
            "s2",
            json!({"kind": "unread", "source_kind": "x", "reason": "It is odd."})
        ),
        common::step("s3", json!({"kind": "check_future_kind"})),
    ]))
}

fn report(history: &Value) -> Report {
    Report::new(&History::from_json(history.to_string().as_bytes()).unwrap())
}

#[test]
fn a_step_that_is_not_mentioned_is_dropped() {
    let silent = fake(|_, out, _| Ok(fs::write(out, "text")?));
    let (worked, reply) = write_with(&silent, &Folder::with(&three_steps()));
    assert!(worked, "{reply}");
    assert_eq!(reply["schema"], "dutchman.module-written/1");
    assert_eq!(
        (&reply["ok"], &reply["history"]),
        (&json!(true), &json!("none"))
    );
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 3);
    for step in steps {
        assert_eq!(step["outcome"], "dropped");
        assert!(!step["reason"].as_str().unwrap().is_empty());
    }
    assert_eq!(steps[1]["reason"], "It is odd.");
}

#[test]
fn a_step_nobody_could_read_is_never_mapped() {
    let mut report = report(&three_steps());
    for id in ["s1", "s2", "s3"] {
        report.mapped(id);
    }
    let reply = report.to_json();
    let outcomes: Vec<&str> = (0..3)
        .map(|at| reply["steps"][at]["outcome"].as_str().unwrap())
        .collect();
    assert_eq!(outcomes, ["mapped", "dropped", "dropped"]);
    assert_eq!(reply["history"], "partly");
    assert!(reply["steps"][2]["reason"]
        .as_str()
        .unwrap()
        .contains("check_future_kind"));
}

#[test]
fn a_step_with_a_part_nobody_knows_is_never_mapped() {
    let mut report = report(&common::history(json!([common::step(
        "s1",
        json!({"kind": "move_faces", "faces": [], "motions": [{"kind": "check_future_kind"}]})
    )])));
    report.mapped("s1");
    let reply = report.to_json();
    assert_eq!(reply["steps"][0]["outcome"], "dropped");
    assert!(reply["steps"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("check_future_kind"));
    assert_eq!(reply["history"], "none");
}

#[test]
fn the_worse_outcome_stands_and_each_step_is_there_once() {
    let twice = common::history(json!([
        common::step("s1", json!({"kind": "stored_shape"})),
        common::step("s1", json!({"kind": "stored_shape"})),
        common::step("s2", json!({"kind": "stored_shape"})),
    ]));
    let mut report = report(&twice);
    report.frozen("s1", "Kept as a shape.");
    report.mapped("s1");
    report.mapped("s2");
    report.dropped("s2", " \n");
    report.mapped("s9");
    let reply = report.to_json();
    let steps = reply["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2);
    assert_eq!(
        (&steps[0]["outcome"], &steps[0]["reason"]),
        (&json!("frozen"), &json!("Kept as a shape."))
    );
    assert_eq!(steps[1]["outcome"], "dropped");
    assert_eq!(steps[1]["reason"], "The module gave no reason.");
    assert!(reply["notes"][0]["message"]
        .as_str()
        .unwrap()
        .contains("s9"));
}

#[test]
fn history_says_how_much_is_kept() {
    let one = common::history(json!([common::step("s1", json!({"kind": "stored_shape"}))]));
    let mut all = report(&one);
    all.mapped("s1");
    assert_eq!(all.to_json()["history"], "kept");
    all.keeps_at_most(Kept::Partly);
    all.keeps_at_most(Kept::All); // It never goes back up.
    assert_eq!(all.to_json()["history"], "partly");
    assert_eq!(
        report(&common::history(json!([]))).to_json()["history"],
        "none"
    );
}

#[test]
fn long_reasons_and_many_notes_are_cut() {
    let mut report = report(&three_steps());
    report.dropped("s1", "é\n".repeat(1000));
    for _ in 0..1500 {
        report.note(Severity::Degraded, "x".repeat(2000));
    }
    let reply = report.to_json();
    let reason = reply["steps"][0]["reason"].as_str().unwrap();
    assert_eq!(reason.chars().count(), 500);
    assert!(reason.ends_with("...") && !reason.contains('\n'));
    let notes = reply["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1000);
    assert_eq!(notes[0]["message"].as_str().unwrap().len(), 1000);
    assert_eq!(notes[999]["message"], "501 more notes were left out.");
}

#[test]
fn an_error_is_a_reply_with_a_message() {
    let folder = Folder::with(&three_steps());
    let unable = fake(|_, _, _| Err("This design has no body to write.".into()));
    let (worked, reply) = write_with(&unable, &folder);
    assert!(!worked);
    assert_eq!(
        reply,
        json!({"ok": false, "message": "This design has no body to write."})
    );

    let forgetful = fake(|_, _, _| Ok(()));
    let (worked, reply) = write_with(&forgetful, &folder);
    assert!(
        !worked
            && reply["message"]
                .as_str()
                .unwrap()
                .contains("did not write a.txt")
    );
    let empty = fake(|_, out, _| Ok(fs::write(out, "")?));
    let (worked, reply) = write_with(&empty, &folder);
    assert!(!worked && reply["message"].as_str().unwrap().contains("empty"));

    // What `dutchman module check` tries: a folder with nothing in it.
    let (worked, reply) = write_with(&fake(|_, _, _| Ok(())), &Folder::new());
    assert!(!worked && reply["message"].as_str().unwrap().contains("manifest.json"));
}

#[test]
fn only_a_module_that_takes_assemblies_gets_one() {
    let folder = Folder::new();
    common::put_assembly(&folder, ".", &common::assembly(json!([]), json!([])));
    let mut module = fake(|_, out, _| Ok(fs::write(out, "text")?));
    let (worked, reply) = write_with(&module, &folder);
    assert!(!worked && reply["message"].as_str().unwrap().contains("assemblies"));
    module.info = module.info.takes_assemblies();
    assert!(write_with(&module, &folder).0);
}

#[test]
fn nothing_is_replaced_or_written_into_the_design() {
    let module = fake(|_, out, _| Ok(fs::write(out, "text")?));
    let folder = Folder::with(&three_steps());
    let inside = folder.0.join("a.txt");
    let (worked, _) = call(&module, &[&"write", &folder.0, &"--out", &inside]);
    assert!(!worked && !inside.exists());
    let out = Folder::new();
    let there = out.0.join("a.txt");
    fs::write(&there, "mine").unwrap();
    let (worked, _) = call(&module, &[&"write", &folder.0, &"--out", &there]);
    assert!(!worked);
    assert_eq!(fs::read_to_string(&there).unwrap(), "mine");
}

#[test]
fn arguments_are_checked() {
    let module = fake(|_, out, _| Ok(fs::write(out, "text")?));
    let bad: [&[&dyn AsRef<Path>]; 10] = [
        &[],
        &[&"help"],
        &[&"info", &"extra"],
        &[&"write"],
        &[&"write", &"folder"],
        &[&"write", &"folder", &"--out"],
        &[&"write", &"a", &"b", &"--out", &"c.txt"],
        &[&"write", &"a", &"--out", &"c.txt", &"--out", &"d.txt"],
        &[&"write", &"a", &"--out", &"c.txt", &"--fast"],
        &[&"write", &"a", &"--out", &"c.step"],
    ];
    for args in bad {
        let (worked, reply) = call(&module, args);
        assert!(!worked && reply["ok"] == false);
        assert!(!reply["message"].as_str().unwrap().is_empty());
    }
}

#[test]
fn info_is_checked_before_it_is_printed() {
    let mut module = fake(|_, _, _| Ok(()));
    let (worked, info) = call(&module, &[&"info", &"--json"]);
    assert!(worked);
    assert_eq!(
        (&info["interface"], &info["writes"]),
        (&json!(1), &json!(["txt"]))
    );
    assert!(info.get("author").is_none());

    let long = "a".repeat(41);
    for name in ["", "Fake", "1fake", "fake-", "fa_ke", long.as_str()] {
        assert!(Info::new(name, "1.0.0").check().is_err(), "{name:?}");
    }
    for version in [
        "", "1", "1.0", "1.0.0.0", "01.0.0", "1.0.0-", "1.0.0-01", "1.0.0+", "v1.0.0",
    ] {
        assert!(Info::new("fake", version).check().is_err(), "{version:?}");
    }
    for version in ["0.0.0", "1.2.3-rc.1", "1.2.3-0a+build.007", "1.0.0--"] {
        assert!(Info::new("fake", version).check().is_ok(), "{version:?}");
    }
    for extension in [
        "",
        ".txt",
        "TXT",
        "a..b",
        "sc",
        "solidcraft",
        "abcdefghijklmnopq",
    ] {
        let info = Info::new("fake", "1.0.0").writes(&[extension]);
        assert!(info.check().is_err(), "{extension:?}");
    }
    module.info = module.info.author("A\nB");
    assert!(!call(&module, &[&"info", &"--json"]).0);
}

#[test]
fn reading_needs_a_manifest_in_the_end() {
    let module = fake(|_, _, _| Ok(()));
    let (input, out) = (Folder::new(), Folder::new());
    let file = input.0.join("plate.BOXES");
    fs::write(&file, "{}").unwrap();
    let (worked, reply) = call(&module, &[&"read", &file, &"--out", &out.0, &"--json"]);
    assert!(worked, "{reply}");
    assert_eq!(reply["ok"], true);
    fs::write(&file, "").unwrap();
    let (worked, reply) = call(&module, &[&"read", &file, &"--out", &out.0, &"--json"]);
    assert!(!worked && reply["message"].as_str().unwrap().contains("empty"));
    let other = input.0.join("plate.step");
    fs::write(&other, "x").unwrap();
    assert!(!call(&module, &[&"read", &other, &"--out", &out.0]).0);
}
