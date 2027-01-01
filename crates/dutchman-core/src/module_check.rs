//! `dutchman module check`: runs a module the way the real run does, and says point by point
//! whether it keeps the contract in docs/modules.md ("Modules that write").
//!
//! The check uses the same code as the real run for everything that can be wrong: the same
//! limits, the same parsing of `info`, the same reading of the reply, the same look at the file
//! ([`crate::module_host`]). Where the real run stops at the first problem, the check goes on only
//! where that is safe: the module is never started again after it failed to start, was stopped, or
//! did not answer `info`.
//!
//! Everything a module says is untrusted text. It is cut and made printable before it is shown.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{json, Value};

use crate::module_host::{
    self, Attempt, InfoFields, InfoStop, Outcome, ReplyAudit, StagedFault, WriteLimits, WriteStop,
    Written,
};
use crate::module_process::{clip_to, printable};

/// The history of the built-in sample design: a public FreeCAD file, in the form `module export`
/// writes it. The same file is in docs/examples/module-history.
const SAMPLE_HISTORY: &str =
    include_str!("../../../docs/examples/module-history/freecad-pad-pocket-fillet/history.json");

/// The built-in sample assembly, which is made up: the same files are in
/// docs/examples/module-history/assembly-two-parts. Its first part is the sample design.
const SAMPLE_ASSEMBLY: &str =
    include_str!("../../../docs/examples/module-history/assembly-two-parts/assembly.json");
const SAMPLE_ASSEMBLY_HISTORY: &str =
    include_str!("../../../docs/examples/module-history/assembly-two-parts/history.json");
const SAMPLE_ASSEMBLY_MANIFEST: &str =
    include_str!("../../../docs/examples/module-history/assembly-two-parts/manifest.json");

/// The name of the sample design, and of the file it comes from.
const SAMPLE_NAME: &str = "design_history";

/// The id of the step the check adds to see how a module treats a kind it does not know.
const FUTURE_STEP: &str = "check:future-step";

/// How one point came out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Passed,
    /// The module does not keep the contract here. The message says what to change.
    Failed,
    /// The check could not look at this. The message says why.
    NotChecked,
}

impl Verdict {
    /// The word used in JSON: `passed`, `failed`, or `not_checked`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::NotChecked => "not_checked",
        }
    }
}

/// One thing the check looked at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Point {
    /// A stable name, such as `info.version`.
    pub id: &'static str,
    /// What the contract asks, in a sentence.
    pub title: &'static str,
    pub verdict: Verdict,
    /// For a failed point, what to change; for a point not checked, why; otherwise a detail or
    /// nothing. Safe to print.
    pub message: String,
}

/// The handover folder of the person's own design, or of the built-in one. The check hands over a
/// built-in sample for the kind that is not given.
#[derive(Clone, Copy, Debug)]
pub enum Design<'a> {
    Part(&'a Path),
    Assembly(&'a Path),
}

/// What a check found.
#[derive(Clone, Debug)]
pub struct Checked {
    /// The program that was checked, when it was found.
    pub program: Option<PathBuf>,
    /// The module's name and version, when it said them.
    pub module: Option<(String, String)>,
    /// Every point, in the order the contract is read.
    pub points: Vec<Point>,
    /// Why the design was not handed over: it is an assembly, and the module does not take them.
    pub refused: Option<String>,
}

impl Checked {
    fn count(&self, wanted: Verdict) -> usize {
        self.points.iter().filter(|p| p.verdict == wanted).count()
    }

    pub fn passed(&self) -> usize {
        self.count(Verdict::Passed)
    }

    pub fn failed(&self) -> usize {
        self.count(Verdict::Failed)
    }

    pub fn not_checked(&self) -> usize {
        self.count(Verdict::NotChecked)
    }

    /// Whether the module was given an assembly.
    pub fn tried_assembly(&self) -> bool {
        self.points
            .iter()
            .any(|p| p.id.starts_with(ASSEMBLY) && p.verdict != Verdict::NotChecked)
    }
}

/// Every point, in order.
const POINTS: &[(&str, &str)] = &[
    ("program.found", "The program is found"),
    (
        "program.name",
        "The program's file name is dutchman-NAME, with a name Dutchman accepts",
    ),
    (
        "info.run",
        "`info --json` starts, ends with status 0, and writes no files",
    ),
    ("info.time", "`info --json` answers within 15 seconds"),
    ("info.size", "`info --json` answers with at most 1 MiB"),
    ("info.json", "`info --json` answers with a JSON object"),
    ("info.schema", "`schema` is dutchman.module-info/1"),
    ("info.name", "`name` is the name in the program's file name"),
    ("info.interface", "`interface` is 1"),
    ("info.version", "`version` is a SemVer version"),
    (
        "info.reads",
        "`extensions` is a list of file extensions, or left out",
    ),
    (
        "info.writes",
        "`writes` lists the extensions it writes, and none that Dutchman writes itself",
    ),
    (
        "info.assemblies",
        "`assemblies` is true or false, or left out",
    ),
    (
        "info.step_shapes",
        "`step_shapes` is true or false, or left out",
    ),
    (
        "info.text",
        "`display_name`, `author`, and `homepage` are plain text, and `homepage` is a web address",
    ),
    (
        "write.run",
        "`write` ends with status 0 and `ok: true` for a small design",
    ),
    ("write.time", "`write` finishes within 10 minutes"),
    ("write.reply_size", "`write` prints at most 16 MiB"),
    (
        "write.disk",
        "`write` leaves at most 4 GiB and 100,000 files while it runs",
    ),
    (
        "write.reply",
        "`write` prints one dutchman.module-written/1 object with `ok` and `history`",
    ),
    ("file.exists", "The file is at the path given with --out"),
    ("file.only", "Nothing else is written beside it"),
    ("file.plain", "The file is a plain file, not a link or a folder"),
    ("file.content", "The file is not empty and not too large"),
    (
        "handover.untouched",
        "Nothing is written into the handover folder",
    ),
    (
        "steps.known",
        "Every step id in the reply is a step in history.json",
    ),
    ("steps.complete", "Every step in history.json is reported"),
    ("steps.once", "No step is reported twice"),
    (
        "steps.values",
        "Every step entry has an id and the outcome mapped, frozen, or dropped",
    ),
    (
        "steps.text",
        "Reasons and notes are within their limits and use the severities Info, Degraded, or Dropped",
    ),
    (
        "refusal.exit",
        "A folder with no history makes `write` fail, with a status other than 0 or `ok: false`",
    ),
    ("refusal.message", "A refusal says why"),
    ("future.field", "A field it does not know is ignored"),
    (
        "future.kind",
        "A step of a kind it does not know is treated like an unread step",
    ),
    (
        "assembly.run",
        "`write` ends with status 0 and `ok: true` for a small assembly, within the limits",
    ),
    (
        "assembly.reply",
        "`write` prints one dutchman.module-written/1 object for an assembly",
    ),
    (
        "assembly.file",
        "For an assembly, the file is where --out says, alone, plain, not empty, and not too large",
    ),
    (
        "assembly.steps",
        "Every step in the assembly's own history.json is reported once, and no step of its parts",
    ),
    (
        "assembly.text",
        "For an assembly, each step entry has an id and an outcome, and reasons and notes are within their limits",
    ),
    (
        "assembly.untouched",
        "Nothing is written into the assembly's folder or its part folders",
    ),
    (
        "assembly.nested",
        "An assembly that holds a sub-assembly is written, and its own steps are reported",
    ),
    (
        "assembly.field",
        "A field it does not know is ignored, also in assembly.json and in the part folders",
    ),
];

/// The points for an assembly.
const ASSEMBLY: &str = "assembly.";

/// The points that need a working `write`.
const LATER: [&str; 7] = [
    "write.",
    "file.",
    "handover.",
    "steps.",
    "refusal.",
    "future.",
    ASSEMBLY,
];

/// The points that need a working `write` of a part.
const PART: [&str; 6] = [
    "write.",
    "file.",
    "handover.",
    "steps.",
    "refusal.",
    "future.",
];

/// Why the module is not started again.
const STOPPED: &str = "an earlier `write` was stopped, so the module is not started again";
const NOT_STARTED: &str = "`write` could not be started, so the module is not started again";

/// The points as they come out: all of them, in order, until something sets them.
struct Board {
    rows: Vec<Point>,
}

impl Board {
    fn new() -> Self {
        Self {
            rows: POINTS
                .iter()
                .map(|&(id, title)| Point {
                    id,
                    title,
                    verdict: Verdict::NotChecked,
                    message: String::new(),
                })
                .collect(),
        }
    }

    fn set(&mut self, id: &str, verdict: Verdict, message: impl Into<String>) {
        if let Some(row) = self.rows.iter_mut().find(|row| row.id == id) {
            row.verdict = verdict;
            row.message = message.into();
        }
    }

    fn pass(&mut self, id: &str) {
        self.set(id, Verdict::Passed, "");
    }

    fn fail(&mut self, id: &str, message: impl Into<String>) {
        self.set(id, Verdict::Failed, message);
    }

    /// Whether one of these points failed.
    fn failed(&self, ids: &[&str]) -> bool {
        self.rows
            .iter()
            .any(|row| row.verdict == Verdict::Failed && ids.contains(&row.id))
    }

    /// Points that were not set at all get `why`, when their ids start with one of `prefixes`.
    fn skip(&mut self, prefixes: &[&str], why: &str) {
        for row in &mut self.rows {
            if row.verdict == Verdict::NotChecked
                && row.message.is_empty()
                && prefixes.iter().any(|prefix| row.id.starts_with(prefix))
            {
                row.message = why.to_owned();
            }
        }
    }

    fn skip_one(&mut self, id: &str, why: &str) {
        self.skip(&[id], why);
    }

    fn finish(mut self, program: Option<PathBuf>, module: Option<(String, String)>) -> Checked {
        self.skip(&[""], "an earlier point stopped the check");
        Checked {
            program,
            module,
            points: self.rows,
            refused: None,
        }
    }
}

/// `text` on one line: printable, with every run of white space (line breaks too) as one space, so
/// what a module says cannot start a line that looks like one of ours.
fn one_line(text: &str) -> String {
    printable(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Text from the module, or from a file it handled, as it may be shown: printable and short.
fn shown(text: &str) -> String {
    clip_to(&one_line(text), 600)
}

/// A name or an id from the module or the design, as it may be shown in a sentence.
fn short(text: &str) -> String {
    clip_to(&one_line(text), 60)
}

/// Writes the built-in sample design to `folder` as a handover: the manifest and the history.
/// The sample has no exact shape, so `shape` says `null` and why.
pub fn sample_handover(folder: &Path) -> Result<(), String> {
    let failed = |err: std::io::Error| format!("{}: {err}", folder.display());
    std::fs::create_dir_all(folder).map_err(failed)?;
    let history: Value = serde_json::from_str(SAMPLE_HISTORY).map_err(|err| err.to_string())?;
    let total = history
        .get("steps")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let manifest = json!({
        "schema": "dutchman.handover/1",
        "dutchman": env!("CARGO_PKG_VERSION"),
        "name": SAMPLE_NAME,
        "source": {"format": "freecad_document"},
        "units": {"length": "mm", "angle": "rad"},
        "history": "history.json",
        "steps": {"total": total, "unread": 0},
        "shape": null,
        "shape_missing": "the built-in sample design has no exact shape; check with --file to try a design that has one",
    });
    std::fs::write(folder.join("history.json"), SAMPLE_HISTORY).map_err(failed)?;
    std::fs::write(folder.join("manifest.json"), format!("{manifest:#}\n")).map_err(failed)
}

/// Writes the built-in sample assembly to `folder` as a handover: its manifest, its history, its
/// `assembly.json`, and the folder of its one readable part, which is the sample design. It also
/// has a part and an instance that could not be read, a hidden instance, and an unread joint.
pub fn sample_assembly(folder: &Path) -> Result<(), String> {
    let failed = |err: std::io::Error| format!("{}: {err}", folder.display());
    let parsed = |text: &str| -> Result<Value, String> {
        serde_json::from_str(text).map_err(|err| err.to_string())
    };
    let part = folder.join("parts").join("part-1");
    sample_handover(&part)?;
    let steps = module_host::history_steps(&part)?.len();
    let mut document = parsed(SAMPLE_ASSEMBLY)?;
    if let Some(row) = document
        .pointer_mut("/parts/0")
        .and_then(Value::as_object_mut)
    {
        row.insert("name".to_owned(), json!(SAMPLE_NAME));
        row.insert(
            "identity".to_owned(),
            json!(format!("file {SAMPLE_NAME}.FCStd")),
        );
        row.insert("steps".to_owned(), json!({"total": steps, "unread": 0}));
    }
    let mut manifest = parsed(SAMPLE_ASSEMBLY_MANIFEST)?;
    if let Some(version) = manifest.get_mut("dutchman") {
        *version = json!(env!("CARGO_PKG_VERSION"));
    }
    std::fs::write(folder.join("assembly.json"), format!("{document:#}\n")).map_err(failed)?;
    std::fs::write(folder.join("history.json"), SAMPLE_ASSEMBLY_HISTORY).map_err(failed)?;
    std::fs::write(folder.join("manifest.json"), format!("{manifest:#}\n")).map_err(failed)
}

/// Writes a built-in sample of an assembly that holds a sub-assembly to `folder` as a handover. The
/// sub-assembly is the sample assembly, placed twice. The assembly has one step of its own.
pub fn sample_nested(folder: &Path) -> Result<(), String> {
    let inner = folder.join("parts").join("part-1");
    sample_assembly(&inner)?;
    let inside = read_value(&inner.join("manifest.json"))?;
    let units = json!({"length": "mm", "angle": "rad"});
    let source = json!({"format": "inventor_assembly"});
    let instance = |number: usize, y: f64| {
        json!({
            "id": format!("instance-{number}"),
            "name": format!("frame:{number}"),
            "part": "part-1",
            "visible": true,
            "state": "placed",
            "placement": {
                "origin": [0.0, y, 0.0], "x_axis": [1.0, 0.0, 0.0],
                "y_axis": [0.0, 1.0, 0.0], "z_axis": [0.0, 0.0, 1.0],
            },
        })
    };
    let document = json!({
        "schema": "dutchman.assembly/1",
        "name": "frames",
        "source": source,
        "units": units,
        "parts": [{
            "id": "part-1",
            "name": inside.get("name"),
            "kind": "assembly",
            "definition": null,
            "identity": "file frame.iam",
            "state": "handed_over",
            "folder": "parts/part-1",
            "steps": inside.get("steps"),
            "history_withheld": null,
        }],
        "own_part": null,
        "instances": [instance(1, 0.0), instance(2, 200.0)],
        "held": [["instance-1", "instance-1"]],
        "held_in_source": 1,
        "joints": "not_described",
        "joints_in_source": 0,
        "joint_list": [],
        "grounded": [],
    });
    let history = json!({
        "schema": "dutchman.history/1",
        "source": {"format": "inventor_assembly", "name": "frames"},
        "units": units,
        "state": "read",
        "parameters": [],
        "sketches": [],
        "steps": [{
            "id": "example:frames-step#1",
            "name": "Floor",
            "suppressed": false,
            "rolled_back": false,
            "operation": {"kind": "plane", "plane": {
                "origin": [0.0, 0.0, 0.0], "normal": [0.0, 0.0, 1.0],
                "x_axis": [1.0, 0.0, 0.0], "y_axis": [0.0, 1.0, 0.0],
            }},
        }],
        "bodies": [],
        "notes": [],
    });
    let manifest = json!({
        "schema": "dutchman.handover/1",
        "dutchman": env!("CARGO_PKG_VERSION"),
        "name": "frames",
        "kind": "assembly",
        "source": source,
        "units": units,
        "history": "history.json",
        "assembly": "assembly.json",
        "steps": {"total": 1, "unread": 0},
        "parts": {"total": 1, "unread": 0},
        "instances": {"total": 2, "unread": 0},
        "shape": null,
        "shape_missing": inside.get("shape_missing"),
    });
    write_value(&folder.join("assembly.json"), &document)?;
    write_value(&folder.join("history.json"), &history)?;
    write_value(&folder.join("manifest.json"), &manifest)
}

/// Writes the built-in sample assembly to `folder` with one more field in every object of every
/// document, also in its part folder.
fn sample_with_fields(folder: &Path) -> Result<(), String> {
    sample_assembly(folder)?;
    let part = folder.join("parts").join("part-1");
    for path in [
        part.join("history.json"),
        part.join("manifest.json"),
        folder.join("assembly.json"),
        folder.join("history.json"),
        folder.join("manifest.json"),
    ] {
        let mut value = read_value(&path)?;
        add_field(&mut value);
        write_value(&path, &value)?;
    }
    Ok(())
}

/// Reads a document that the check wrote itself.
fn read_value(path: &Path) -> Result<Value, String> {
    let bytes = std::fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|err| format!("{}: {err}", path.display()))
}

fn write_value(path: &Path, value: &Value) -> Result<(), String> {
    std::fs::write(path, format!("{value:#}\n")).map_err(|err| format!("{}: {err}", path.display()))
}

/// Checks the module `with` (a name, or the path to its program) against `design`, with the
/// limits of a real run.
pub fn check(with: &str, design: Design<'_>) -> Checked {
    check_design(with, design, &WriteLimits::default())
}

/// Checks a module against the handover folder `handover` of a part, with other limits for
/// `write`, for tests that cannot wait ten minutes.
pub fn check_with(with: &str, handover: &Path, limits: &WriteLimits) -> Checked {
    check_design(with, Design::Part(handover), limits)
}

/// [`check`] with other limits for `write`.
pub fn check_design(with: &str, design: Design<'_>, limits: &WriteLimits) -> Checked {
    let mut board = Board::new();
    let program = match module_host::find(with) {
        Ok(program) => {
            board.pass("program.found");
            program
        }
        Err(err) => {
            board.fail("program.found", shown(&err));
            board.skip(&[""], "the program was not found");
            return board.finish(None, None);
        }
    };
    let name = match module_host::program_name(&program) {
        Ok(name) => {
            board.pass("program.name");
            name
        }
        Err(err) => {
            board.fail("program.name", shown(&err));
            board.skip(&[""], "Dutchman never starts a program with this file name");
            return board.finish(Some(program), None);
        }
    };
    let (fields, version) = info_points(&mut board, &program, &name);
    let module = version.map(|version| (name.clone(), version));
    let Some(fields) = fields else {
        board.skip(
            &LATER,
            "`info` gave no answer, so Dutchman cannot ask the module to write",
        );
        return board.finish(Some(program), module);
    };
    if fields.schema.is_err() || fields.name.is_err() || fields.interface.is_err() {
        board.skip(
            &LATER,
            "`info` says this is not a module for this Dutchman, so the check does not ask it to write",
        );
        return board.finish(Some(program), module);
    }
    // `None` when the module says something other than true or false.
    let takes = fields.assemblies.as_ref().ok().copied();
    let Some(extension) = fields
        .writes
        .ok()
        .and_then(|writes| writes.into_iter().next())
    else {
        board.skip(
            &LATER,
            "`info` gave no extension the module writes, so there is no file to ask for",
        );
        return board.finish(Some(program), module);
    };
    if matches!(design, Design::Assembly(_)) && takes == Some(false) {
        board.skip(
            &LATER,
            "the design is an assembly, and `info` does not say that the module takes assemblies",
        );
        return Checked {
            refused: Some(format!(
                "This design is an assembly, and the {name} module does not say in `info` that it takes assemblies, so it was not handed over. Use one of its part files. If the module does take assemblies, add `\"assemblies\": true` to its `info`."
            )),
            ..board.finish(Some(program), module)
        };
    }
    let samples = tempfile::Builder::new()
        .prefix("dutchman-check-")
        .tempdir()
        .map_err(|err| format!("could not make a temporary folder: {err}"));
    let sample = |folder: &str, make: fn(&Path) -> Result<(), String>| {
        let folder = samples.as_ref().map_err(Clone::clone)?.path().join(folder);
        make(&folder)?;
        Ok::<PathBuf, String>(folder)
    };
    let file = OsString::from(format!("check-output.{extension}"));
    let part = match design {
        Design::Part(folder) => Ok(folder.to_path_buf()),
        Design::Assembly(_) => sample("part", sample_handover),
    };
    let again = match part {
        Ok(part) => write_points(&mut board, &program, &name, &file, &part, limits),
        Err(err) => {
            board.skip(
                &PART,
                &format!("the built-in sample design could not be written: {err}"),
            );
            Ok(())
        }
    };
    let assembly = match (takes, again) {
        (None, _) => Err(
            "`assemblies` in `info` is not true or false, so we cannot tell whether the module takes assemblies"
                .to_owned(),
        ),
        (Some(false), _) => {
            Err("`info` does not say that the module takes assemblies".to_owned())
        }
        (Some(true), Err(why)) => Err(why.to_owned()),
        (Some(true), Ok(())) => match design {
            Design::Assembly(folder) => Ok(folder.to_path_buf()),
            Design::Part(_) => sample("assembly", sample_assembly)
                .map_err(|err| format!("the built-in sample assembly could not be written: {err}")),
        },
    };
    match assembly {
        Ok(folder) => assembly_points(&mut board, &program, &name, &file, &folder, limits),
        Err(why) => board.skip(&[ASSEMBLY], &why),
    }
    board.finish(Some(program), module)
}

/// Runs `info --json` and sets its points. Returns the fields when there were any, and the
/// version when it was given.
fn info_points(
    board: &mut Board,
    program: &Path,
    name: &str,
) -> (Option<InfoFields>, Option<String>) {
    let answer = match module_host::info_answer(program, name) {
        Ok(answer) => answer,
        Err((stop, message)) => {
            let message = shown(&message);
            let none = "`info --json` gave no answer";
            match stop {
                InfoStop::NotStarted => board.fail("info.run", message),
                InfoStop::TimedOut => {
                    board.fail("info.time", message);
                    board.skip_one("info.run", "it was stopped when its time was up");
                }
                InfoStop::TooLong => {
                    board.pass("info.time");
                    board.fail("info.size", message);
                    board.skip_one("info.run", "it was stopped when its answer was too long");
                }
                InfoStop::WroteFiles => {
                    board.pass("info.time");
                    board.fail("info.run", message);
                }
                InfoStop::Failed => {
                    board.pass("info.time");
                    board.pass("info.size");
                    board.fail("info.run", message);
                }
                InfoStop::NotJson => {
                    board.pass("info.run");
                    board.pass("info.time");
                    board.pass("info.size");
                    board.fail("info.json", message);
                }
            }
            board.skip(&["info."], none);
            return (None, None);
        }
    };
    board.pass("info.run");
    board.pass("info.time");
    board.pass("info.size");
    let fields = match module_host::info_fields(&answer, name) {
        Ok(fields) => {
            board.pass("info.json");
            fields
        }
        Err(message) => {
            board.fail("info.json", shown(&message));
            board.skip(&["info."], "the answer is not a JSON object");
            return (None, None);
        }
    };
    let mut set = |id: &str, result: &Result<(), String>| match result {
        Ok(()) => board.pass(id),
        Err(message) => board.fail(id, shown(message)),
    };
    set("info.schema", &fields.schema);
    set("info.name", &fields.name);
    set("info.interface", &unit(&fields.interface));
    set("info.version", &unit(&fields.version));
    set("info.reads", &unit(&fields.extensions));
    let writes = unit(&fields.writes).and_then(|()| match &fields.writes {
        Ok(list) if list.is_empty() => Err("`writes` is empty or missing. A module that writes files lists each extension it writes, such as [\"wpc\"].".to_owned()),
        _ => Ok(()),
    });
    set("info.writes", &writes);
    set("info.assemblies", &unit(&fields.assemblies));
    set("info.step_shapes", &unit(&fields.step_shapes));
    let text = unit(&fields.homepage)
        .and(unit(&fields.display_name))
        .and(unit(&fields.author));
    set("info.text", &text);
    let version = fields.version.as_ref().ok().map(ToString::to_string);
    (Some(fields), version)
}

/// A result without its value.
fn unit<T>(result: &Result<T, String>) -> Result<(), String> {
    result.as_ref().map(|_| ()).map_err(Clone::clone)
}

/// What a handover folder looks like from outside: the size and time of everything in it, also in
/// its part folders, by its path in the folder. Links are not followed.
type Listing = BTreeMap<PathBuf, (u64, Option<SystemTime>)>;

/// The most entries of a handover folder that are looked at. The largest export has 1,000 part
/// folders with a few files in each.
const MAX_LISTED: usize = 100_000;

fn listing(folder: &Path) -> Listing {
    let mut found = Listing::new();
    let mut open = vec![PathBuf::new()];
    while let Some(inner) = open.pop() {
        let entries = std::fs::read_dir(folder.join(&inner));
        for entry in entries.into_iter().flatten().flatten() {
            if found.len() >= MAX_LISTED {
                return found;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let path = inner.join(entry.file_name());
            if meta.is_dir() {
                open.push(path.clone());
            }
            found.insert(path, (meta.len(), meta.modified().ok()));
        }
    }
    found
}

/// Which way a copy of the handover differs from the real one.
#[derive(Clone, Copy)]
enum Variant {
    /// Every object has one more field, and the manifest too.
    Field,
    /// The history has one more step, of a kind that does not exist.
    Kind,
}

/// Adds a field to every object in `value`.
fn add_field(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for inner in fields.values_mut() {
                add_field(inner);
            }
            fields.insert(
                "x_future".to_owned(),
                json!({"note": "a field from a newer Dutchman"}),
            );
        }
        Value::Array(rows) => rows.iter_mut().for_each(add_field),
        _ => {}
    }
}

/// Copies the handover's files to `to`, changed as `variant` says.
fn make_variant(from: &Path, to: &Path, variant: Variant) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|err| format!("{}: {err}", to.display()))?;
    for entry in std::fs::read_dir(from)
        .map_err(|err| format!("{}: {err}", from.display()))?
        .flatten()
        .take(1000)
    {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let target = to.join(&name);
        let failed = |err: std::io::Error| format!("{}: {err}", target.display());
        let changed = match name.to_str() {
            Some("history.json") => Some(Name::History),
            Some("manifest.json") => Some(Name::Manifest),
            _ => None,
        };
        let Some(changed) = changed else {
            std::fs::copy(entry.path(), &target).map_err(failed)?;
            continue;
        };
        let bytes = std::fs::read(entry.path()).map_err(failed)?;
        let mut value: Value =
            serde_json::from_slice(&bytes).map_err(|err| format!("{}: {err}", target.display()))?;
        match (variant, changed) {
            (Variant::Field, _) => add_field(&mut value),
            (Variant::Kind, Name::History) => {
                if let Some(steps) = value.get_mut("steps").and_then(Value::as_array_mut) {
                    steps.push(json!({
                        "id": FUTURE_STEP, "name": "Step of a new kind", "suppressed": false,
                        "rolled_back": false,
                        "operation": {"kind": "check_future_kind", "detail": {"size": 3}},
                    }));
                }
            }
            (Variant::Kind, Name::Manifest) => {
                if let Some(total) = value.pointer_mut("/steps/total") {
                    *total = json!(total.as_u64().unwrap_or(0).saturating_add(1));
                }
            }
        }
        std::fs::write(&target, value.to_string()).map_err(failed)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Name {
    History,
    Manifest,
}

/// Runs a `write` that must succeed, and says why when it did not.
fn written_fine(
    attempt: &Attempt,
    steps: &[(String, Option<String>)],
    file: &OsStr,
    limits: &WriteLimits,
    label: &str,
) -> Result<(Written, ReplyAudit), String> {
    if let Some((_, message)) = attempt.stopped() {
        return Err(shown(&message));
    }
    if let Some(message) = attempt.failure() {
        return Err(shown(&message));
    }
    let reply = attempt
        .reply()
        .ok_or("it printed something that is not JSON")?;
    let parsed = module_host::parse_written_audited(reply, steps, label).map_err(|m| shown(&m))?;
    if let Some((_, message)) =
        module_host::staged_faults(attempt.out_dir(), file, limits.output_bytes, label)?
            .into_iter()
            .next()
    {
        return Err(shown(&message));
    }
    Ok(parsed)
}

/// Runs `write` on the handover, on a folder without history, and on two changed copies of the
/// handover, and sets the points for them. Fails, with the reason, when the module may not be
/// started again: it could not be started, or it was stopped.
fn write_points(
    board: &mut Board,
    program: &Path,
    name: &str,
    file: &OsStr,
    handover: &Path,
    limits: &WriteLimits,
) -> Result<(), &'static str> {
    let label = module_host::label(name);
    let steps = match module_host::history_steps(handover) {
        Ok(steps) => steps,
        Err(err) => {
            board.skip(
                &PART,
                &format!("the handover folder cannot be used: {}", shown(&err)),
            );
            return Ok(());
        }
    };
    let before = listing(handover);
    let main = match Attempt::run(program, name, handover, file, limits) {
        Ok(attempt) => attempt,
        Err(err) => {
            board.fail("write.run", shown(&err));
            board.skip(&PART, NOT_STARTED);
            return Err(NOT_STARTED);
        }
    };
    let stopped = main.stopped();
    let main_fine = main_points(board, &main, &steps, file, limits, &label);
    let scratch = tempfile::Builder::new()
        .prefix("dutchman-check-")
        .tempdir()
        .map_err(|err| format!("could not make a temporary folder: {err}"));
    let scratch = match scratch {
        // After a stop the module may still hold things open, so it is not started again.
        Ok(_) if stopped.is_some() => {
            board.skip(
                &["refusal.", "future."],
                "the first `write` was stopped, so the module is not started again",
            );
            untouched(board, "handover.untouched", handover, &before);
            return Err(STOPPED);
        }
        Ok(scratch) => scratch,
        Err(err) => {
            board.skip(&["refusal.", "future."], &err);
            untouched(board, "handover.untouched", handover, &before);
            return Ok(());
        }
    };
    let again = match refusal_points(board, program, name, file, limits, scratch.path()) {
        Err(why) => {
            board.skip(&["future."], why);
            Err(why)
        }
        Ok(()) if main_fine => future_points(
            board,
            program,
            name,
            &steps,
            file,
            limits,
            handover,
            scratch.path(),
            &label,
        ),
        Ok(()) => {
            board.skip(
                &["future."],
                "the first `write` did not pass, so this would say nothing",
            );
            Ok(())
        }
    };
    untouched(board, "handover.untouched", handover, &before);
    again
}

/// Sets the point `id`: whether the folder a module was given is as it was `before`.
fn untouched(board: &mut Board, id: &str, handover: &Path, before: &Listing) {
    let after = listing(handover);
    if after == *before {
        board.pass(id);
        return;
    }
    // What is new or gone says more than what changed with it, such as the folder it is in.
    let new = after.keys().filter(|path| !before.contains_key(*path));
    let gone = before.keys().filter(|path| !after.contains_key(*path));
    let changed = after
        .iter()
        .filter(|(path, now)| before.get(*path).is_some_and(|was| was != *now))
        .map(|(path, _)| path);
    let touched: Vec<String> = new
        .chain(gone)
        .chain(changed)
        .take(3)
        .map(|path| short(&path.to_string_lossy()))
        .collect();
    board.fail(
        id,
        format!(
            "the handover folder changed while `write` ran ({}). The folder is the module's input: write only the file given with --out, and keep temporary files in your own folder.",
            touched.join(", ")
        ),
    );
}

/// Runs `write` on the handover of an assembly, and when that went well on two more built-in ones,
/// and sets the points for them. The module is not started after this.
fn assembly_points(
    board: &mut Board,
    program: &Path,
    name: &str,
    file: &OsStr,
    handover: &Path,
    limits: &WriteLimits,
) {
    let label = module_host::label(name);
    let steps = match module_host::history_steps(handover) {
        Ok(steps) => steps,
        Err(err) => {
            let why = format!("the assembly's folder cannot be used: {}", shown(&err));
            return board.skip(&[ASSEMBLY], &why);
        }
    };
    let before = listing(handover);
    let attempt = match Attempt::run(program, name, handover, file, limits) {
        Ok(attempt) => attempt,
        Err(err) => {
            board.fail("assembly.run", shown(&err));
            return board.skip(&[ASSEMBLY], "`write` could not be started");
        }
    };
    untouched(board, "assembly.untouched", handover, &before);
    if let Some((_, message)) = attempt.stopped() {
        board.fail(
            "assembly.run",
            format!(
                "{} Make `write` quicker, smaller, or quieter for an assembly.",
                shown(&message)
            ),
        );
        return board.skip(
            &[ASSEMBLY],
            "the module was stopped, so there is nothing to look at",
        );
    }
    if let Some(message) = attempt.failure() {
        board.fail(
            "assembly.run",
            format!(
                "{} A module whose `info` says `\"assemblies\": true` must end with status 0 and print `ok: true` for an assembly, also one with a part that could not be read. If it does not take assemblies, take `assemblies` out of `info`.",
                shown(&message)
            ),
        );
        return board.skip(
            &[ASSEMBLY],
            "the module did not report that it wrote the file",
        );
    }
    board.pass("assembly.run");
    match module_host::staged_faults(attempt.out_dir(), file, limits.output_bytes, &label) {
        Err(err) => board.fail("assembly.file", shown(&err)),
        Ok(faults) => match faults.first() {
            Some((_, message)) => board.fail(
                "assembly.file",
                format!(
                    "{}. Write one regular file to the exact path that comes after --out, also for an assembly.",
                    shown(message)
                ),
            ),
            None => board.pass("assembly.file"),
        },
    }
    let said = match attempt.reply() {
        Some(reply) => module_host::parse_written_audited(reply, &steps, &label),
        None => Err(
            "`write --json` must print one JSON object on standard output, and nothing else."
                .to_owned(),
        ),
    };
    match said {
        Ok((written, audit)) => {
            board.pass("assembly.reply");
            assembly_steps(board, &written, &audit);
        }
        Err(err) => {
            board.fail("assembly.reply", shown(&err));
            board.skip(
                &["assembly.steps", "assembly.text"],
                "there is no reply to read the steps from",
            );
        }
    }
    if board.failed(&["assembly.file", "assembly.reply", "assembly.steps"]) {
        return board.skip(
            &[ASSEMBLY],
            "the first `write` of an assembly did not pass, so this would say nothing",
        );
    }
    more_assemblies(board, program, name, file, limits, &label);
}

/// Writes one built-in handover.
type Make = fn(&Path) -> Result<(), String>;

/// Runs `write` on an assembly that holds a sub-assembly, and on one with fields the module does
/// not know. Both are built in, so a large assembly of the person's own is not copied for this.
fn more_assemblies(
    board: &mut Board,
    program: &Path,
    name: &str,
    file: &OsStr,
    limits: &WriteLimits,
    label: &str,
) {
    let scratch = tempfile::Builder::new()
        .prefix("dutchman-check-")
        .tempdir()
        .map_err(|err| format!("could not make a temporary folder: {err}"));
    let scratch = match scratch {
        Ok(scratch) => scratch,
        Err(why) => return board.skip(&[ASSEMBLY], &why),
    };
    for (id, make, what, hint) in [
        (
            "assembly.nested",
            sample_nested as Make,
            "for an assembly that holds a sub-assembly",
            "A part of the kind `assembly` has a folder like the top one, with an assembly.json of its own. Write what is in it, or leave it out and say so in `notes`.",
        ),
        (
            "assembly.field",
            sample_with_fields as Make,
            "when every object in assembly.json, in the manifests, and in the histories had one more field, `x_future`",
            "New fields can appear within version 1, so ignore a field you do not know.",
        ),
    ] {
        let handover = scratch.path().join(id);
        let steps = match make(&handover).and_then(|()| module_host::history_steps(&handover)) {
            Ok(steps) => steps,
            Err(err) => {
                let why = format!("the built-in assembly could not be written: {}", shown(&err));
                board.skip_one(id, &why);
                continue;
            }
        };
        let attempt = match Attempt::run(program, name, &handover, file, limits) {
            Ok(attempt) => attempt,
            Err(err) => {
                board.fail(id, shown(&err));
                return board.skip(&[ASSEMBLY], NOT_STARTED);
            }
        };
        match written_fine(&attempt, &steps, file, limits, label) {
            Err(err) => board.fail(id, format!("`write` failed {what}: {err}. {hint}")),
            Ok((written, audit)) => {
                let problems = step_problems(&written, &audit);
                if problems.is_empty() {
                    board.pass(id);
                } else {
                    let problems = problems.join(" ");
                    board.fail(id, format!("The reply was wrong {what}. {problems} {hint}"));
                }
            }
        }
        if attempt.stopped().is_some() {
            return board.skip(&[ASSEMBLY], STOPPED);
        }
    }
}

/// Whether the reply for an assembly has the steps of its own `history.json`, and only those, and
/// whether Dutchman could use every entry as it was written.
fn assembly_steps(board: &mut Board, written: &Written, audit: &ReplyAudit) {
    let problems = step_problems(written, audit);
    if !problems.is_empty() {
        board.fail("assembly.steps", problems.join(" "));
    } else if written.steps.is_empty() {
        board.skip_one(
            "assembly.steps",
            "the assembly's own history.json has no steps, so there was nothing to report",
        );
    } else {
        board.pass("assembly.steps");
    }
    let problems: Vec<String> = [value_problem(audit), text_problem(audit)]
        .into_iter()
        .flatten()
        .collect();
    if problems.is_empty() {
        board.pass("assembly.text");
    } else {
        board.fail("assembly.text", problems.join(" "));
    }
}

/// What is wrong with the steps in the reply for an assembly, in sentences.
fn step_problems(written: &Written, audit: &ReplyAudit) -> Vec<String> {
    let mut problems: Vec<String> = Vec::new();
    let missing = missing_steps(written);
    if !missing.is_empty() {
        problems.push(format!(
            "{} of {} steps are not in the reply, such as {}. Report every step of the history.json beside assembly.json: mapped, frozen, or dropped, with a reason for the last two.",
            missing.len(),
            written.steps.len(),
            first_few(&missing)
        ));
    }
    if audit.unknown_ids > 0 {
        problems.push(format!(
            "The reply has {} step {} that {} not in the history.json beside assembly.json, such as `{}`. Do not report the steps of the part folders as steps: say what became of them in `notes`.",
            audit.unknown_ids,
            if audit.unknown_ids == 1 { "id" } else { "ids" },
            if audit.unknown_ids == 1 { "is" } else { "are" },
            audit.first_unknown.as_deref().map(short).unwrap_or_default(),
        ));
    }
    if audit.repeated > 0 {
        problems.push(format!(
            "{} step ids are in the reply more than once. Dutchman keeps the first answer. Report each step once, and none of the part folders: a part can have a step with the same id.",
            audit.repeated
        ));
    }
    problems
}

/// The names of the steps a reply does not mention, or their ids when they have none.
fn missing_steps(written: &Written) -> Vec<&str> {
    written
        .steps
        .iter()
        .filter(|step| step.outcome == Outcome::NotReported)
        .map(|step| {
            step.name
                .as_deref()
                .filter(|n| !n.is_empty())
                .unwrap_or(&step.id)
        })
        .collect()
}

/// The first three of `names`, as they may be shown in a sentence.
fn first_few(names: &[&str]) -> String {
    let list: Vec<String> = names.iter().take(3).map(|name| short(name)).collect();
    list.join(", ")
}

/// The points of the first `write`. Returns whether it went well enough to go on.
fn main_points(
    board: &mut Board,
    attempt: &Attempt,
    steps: &[(String, Option<String>)],
    file: &OsStr,
    limits: &WriteLimits,
    label: &str,
) -> bool {
    if let Some((stop, message)) = attempt.stopped() {
        let (id, others): (&str, [&str; 2]) = match stop {
            // The check never cancels a run; it would mean the same here: the module did not finish.
            WriteStop::Canceled | WriteStop::TimedOut => {
                ("write.time", ["write.reply_size", "write.disk"])
            }
            WriteStop::TooLong => ("write.reply_size", ["write.time", "write.disk"]),
            WriteStop::TooMuch => ("write.disk", ["write.time", "write.reply_size"]),
        };
        board.fail(
            id,
            format!(
                "{} Make `write` quicker, smaller, or quieter for a small design.",
                shown(&message)
            ),
        );
        for other in others {
            board.skip_one(other, "the module was stopped by another limit first");
        }
        board.skip(
            &["write.run", "write.reply", "file.", "steps."],
            "the module was stopped, so there is nothing to look at",
        );
        return false;
    }
    for id in ["write.time", "write.reply_size", "write.disk"] {
        board.pass(id);
    }
    if let Some(message) = attempt.failure() {
        board.fail(
            "write.run",
            format!(
                "{} A small, valid design must end with status 0 and print `ok: true`. If the module cannot write it, say why in `message`.",
                shown(&message)
            ),
        );
        board.skip(
            &["write.reply", "file.", "steps."],
            "the module did not report that it wrote the file",
        );
        return false;
    }
    board.pass("write.run");
    let parsed = match attempt.reply() {
        None => {
            board.fail(
                "write.reply",
                "`write --json` must print one JSON object on standard output, and nothing else.",
            );
            None
        }
        Some(reply) => match module_host::parse_written_audited(reply, steps, label) {
            Ok(parsed) => {
                board.pass("write.reply");
                Some(parsed)
            }
            Err(err) => {
                board.fail("write.reply", shown(&err));
                None
            }
        },
    };
    let file_fine = file_points(board, attempt, file, limits, label);
    match parsed {
        Some((written, audit)) => {
            step_points(board, steps, &written, &audit);
            file_fine
        }
        None => {
            board.skip(&["steps."], "there is no reply to read the steps from");
            false
        }
    }
}

fn file_points(
    board: &mut Board,
    attempt: &Attempt,
    file: &OsStr,
    limits: &WriteLimits,
    label: &str,
) -> bool {
    let faults =
        match module_host::staged_faults(attempt.out_dir(), file, limits.output_bytes, label) {
            Ok(faults) => faults,
            Err(err) => {
                board.fail("file.exists", shown(&err));
                board.skip(&["file."], "the output folder cannot be read");
                return false;
            }
        };
    let fault = |wanted: StagedFault| {
        faults
            .iter()
            .find(|(kind, _)| *kind == wanted)
            .map(|(_, message)| shown(message))
    };
    let path = attempt.staged().display();
    match fault(StagedFault::Missing) {
        Some(message) => board.fail(
            "file.exists",
            format!("{message}. Write the file to the exact path that comes after --out ({path})."),
        ),
        None => board.pass("file.exists"),
    }
    match fault(StagedFault::Extra) {
        Some(message) => board.fail(
            "file.only",
            format!("{message}. Write only that file, and keep anything else in a folder of your own, such as the system's temporary folder."),
        ),
        None => board.pass("file.only"),
    }
    if fault(StagedFault::Missing).is_some() {
        board.skip(
            &["file.plain", "file.content"],
            "there is no file to look at",
        );
        return false;
    }
    match fault(StagedFault::NotPlain) {
        Some(message) => {
            board.fail("file.plain", format!("{message}. Write a regular file."));
            board.skip_one("file.content", "the file is not a plain file");
            return false;
        }
        None => board.pass("file.plain"),
    }
    match fault(StagedFault::Empty).or_else(|| fault(StagedFault::TooBig)) {
        Some(message) => {
            board.fail("file.content", message);
            false
        }
        None => {
            board.pass("file.content");
            fault(StagedFault::Extra).is_none()
        }
    }
}

fn step_points(
    board: &mut Board,
    steps: &[(String, Option<String>)],
    written: &Written,
    audit: &ReplyAudit,
) {
    if audit.unknown_ids > 0 {
        let count = audit.unknown_ids;
        board.fail(
            "steps.known",
            format!(
                "The reply has {count} step {} that {} not in history.json, such as `{}`. Report each step with the id from history.json, unchanged.",
                if count == 1 { "id" } else { "ids" },
                if count == 1 { "is" } else { "are" },
                audit.first_unknown.as_deref().map(short).unwrap_or_default(),
            ),
        );
    } else {
        board.pass("steps.known");
    }
    let missing = missing_steps(written);
    if missing.is_empty() {
        board.pass("steps.complete");
    } else {
        board.fail(
            "steps.complete",
            format!(
                "{} of {} steps are not in the reply, such as {}. Report every step: mapped, frozen, or dropped, with a reason for the last two.",
                missing.len(),
                steps.len(),
                first_few(&missing)
            ),
        );
    }
    if audit.repeated > 0 {
        board.fail(
            "steps.once",
            format!(
                "{} step ids are in the reply more than once. Dutchman keeps the first answer. Report each step once.",
                audit.repeated
            ),
        );
    } else {
        board.pass("steps.once");
    }
    match value_problem(audit) {
        Some(problem) => board.fail("steps.values", problem),
        None => board.pass("steps.values"),
    }
    match text_problem(audit) {
        Some(problem) => board.fail("steps.text", problem),
        None => board.pass("steps.text"),
    }
}

/// What to say about step entries that Dutchman could not use.
fn value_problem(audit: &ReplyAudit) -> Option<String> {
    (audit.no_id + audit.bad_outcome > 0).then(|| {
        format!(
            "{} step entries have no `id`, and {} have an `outcome` that is missing or not `mapped`, `frozen`, or `dropped`. Dutchman ignores them.",
            audit.no_id, audit.bad_outcome
        )
    })
}

/// What to say about reasons and notes that Dutchman cuts, leaves out, or reads differently.
fn text_problem(audit: &ReplyAudit) -> Option<String> {
    let mut problems: Vec<String> = Vec::new();
    if audit.long_reasons > 0 {
        problems.push(format!(
            "{} reasons are longer than 500 characters",
            audit.long_reasons
        ));
    }
    if audit.long_notes > 0 {
        problems.push(format!(
            "{} notes are longer than 1,000 characters",
            audit.long_notes
        ));
    }
    if audit.extra_notes > 0 {
        problems.push(format!(
            "{} notes are past the first 1,000",
            audit.extra_notes
        ));
    }
    if audit.unusable_notes > 0 {
        problems.push(format!("{} notes have no `message`", audit.unusable_notes));
    }
    if audit.odd_severities > 0 {
        problems.push(format!(
            "{} notes have a `severity` other than Info, Degraded, or Dropped, and Dutchman reads them as Degraded",
            audit.odd_severities
        ));
    }
    (!problems.is_empty()).then(|| {
        format!(
            "{}. Dutchman cuts or reads them differently from what you wrote.",
            problems.join("; ")
        )
    })
}

/// A folder with no history must make `write` fail, with a reason. Fails, with the reason, when the
/// module may not be started again.
fn refusal_points(
    board: &mut Board,
    program: &Path,
    name: &str,
    file: &OsStr,
    limits: &WriteLimits,
    scratch: &Path,
) -> Result<(), &'static str> {
    let empty = scratch.join("empty");
    if let Err(err) = std::fs::create_dir(&empty) {
        board.skip(&["refusal."], &format!("{}: {err}", empty.display()));
        return Ok(());
    }
    let attempt = match Attempt::run(program, name, &empty, file, limits) {
        Ok(attempt) => attempt,
        Err(err) => {
            board.skip(&["refusal."], &shown(&err));
            return Err(NOT_STARTED);
        }
    };
    if let Some((_, message)) = attempt.stopped() {
        board.fail(
            "refusal.exit",
            format!(
                "{} Given a folder with no history it should stop at once and say so.",
                shown(&message)
            ),
        );
        board.skip_one("refusal.message", "the module was stopped");
        return Err(STOPPED);
    }
    if attempt.succeeded() && !attempt.refused() {
        board.fail(
            "refusal.exit",
            "`write` ended with status 0 for a folder that holds no manifest.json and no history.json. When it cannot write, exit with a status other than 0, or print {\"ok\": false, \"message\": \"...\"}.",
        );
        board.skip_one("refusal.message", "the module did not refuse");
        return Ok(());
    }
    board.pass("refusal.exit");
    if attempt.message().is_empty() {
        board.fail(
            "refusal.message",
            "`write` refused without saying why. Print {\"ok\": false, \"message\": \"...\"} on standard output, or the reason on standard error: Dutchman shows it to the person.",
        );
    } else {
        board.pass("refusal.message");
    }
    Ok(())
}

/// Two changed copies of the handover: a field the module does not know, and a step of a kind it
/// does not know. Fails, with the reason, when the module may not be started again.
#[allow(clippy::too_many_arguments)]
fn future_points(
    board: &mut Board,
    program: &Path,
    name: &str,
    steps: &[(String, Option<String>)],
    file: &OsStr,
    limits: &WriteLimits,
    handover: &Path,
    scratch: &Path,
    label: &str,
) -> Result<(), &'static str> {
    let again: Cell<Result<(), &'static str>> = Cell::new(Ok(()));
    let run = |variant: Variant,
               folder: &str,
               steps: &[(String, Option<String>)]|
     -> Result<(Written, ReplyAudit), String> {
        let to = scratch.join(folder);
        make_variant(handover, &to, variant)?;
        let attempt = Attempt::run(program, name, &to, file, limits).map_err(|err| {
            again.set(Err(NOT_STARTED));
            shown(&err)
        })?;
        if attempt.stopped().is_some() {
            again.set(Err(STOPPED));
        }
        written_fine(&attempt, steps, file, limits, label)
    };
    match run(Variant::Field, "field", steps) {
        Ok(_) => board.pass("future.field"),
        Err(err) => board.fail(
            "future.field",
            format!(
                "`write` failed when every object in the history had one more field, `x_future`: {err}. New fields can appear within version 1, so ignore a field you do not know."
            ),
        ),
    }
    if let Err(why) = again.get() {
        board.skip_one("future.kind", why);
        return Err(why);
    }
    let mut longer = steps.to_vec();
    longer.push((FUTURE_STEP.to_owned(), None));
    match run(Variant::Kind, "kind", &longer) {
        Ok((written, _)) => {
            let outcome = written
                .steps
                .iter()
                .find(|step| step.id == FUTURE_STEP)
                .map(|step| step.outcome);
            match outcome {
                Some(Outcome::Frozen | Outcome::Dropped) => board.pass("future.kind"),
                Some(Outcome::Mapped) => board.fail(
                    "future.kind",
                    "it reported `mapped` for a step of a kind that does not exist. A kind you do not know is like `unread`: report it as `dropped`, or as `frozen` if its result is in the file as geometry.",
                ),
                _ => board.fail(
                    "future.kind",
                    "it did not report a step of a kind it does not know. Report every step, such an unknown one as `dropped` with a reason.",
                ),
            }
        }
        Err(err) => board.fail(
            "future.kind",
            format!(
                "`write` failed when the history had a step of a kind that does not exist: {err}. New kinds can appear within version 1: treat one you do not know like `unread`."
            ),
        ),
    }
    again.get()
}
