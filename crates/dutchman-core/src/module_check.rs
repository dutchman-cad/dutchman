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

/// What a check found.
#[derive(Clone, Debug)]
pub struct Checked {
    /// The program that was checked, when it was found.
    pub program: Option<PathBuf>,
    /// The module's name and version, when it said them.
    pub module: Option<(String, String)>,
    /// Every point, in the order the contract is read.
    pub points: Vec<Point>,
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
];

/// The points that need a working `write`.
const LATER: [&str; 6] = [
    "write.",
    "file.",
    "handover.",
    "steps.",
    "refusal.",
    "future.",
];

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
        "name": "design_history",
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

/// Checks the module `with` (a name, or the path to its program) against the handover folder
/// `handover`, with the limits of a real run.
pub fn check(with: &str, handover: &Path) -> Checked {
    check_with(with, handover, &WriteLimits::default())
}

/// [`check`] with other limits for `write`, for tests that cannot wait ten minutes.
pub fn check_with(with: &str, handover: &Path, limits: &WriteLimits) -> Checked {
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
    write_points(&mut board, &program, &name, &extension, handover, limits);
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

/// What a handover folder looks like from outside: names, sizes, and times, sorted.
fn listing(folder: &Path) -> Vec<(OsString, u64, Option<SystemTime>)> {
    let mut found: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .take(10_000)
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            Some((entry.file_name(), meta.len(), meta.modified().ok()))
        })
        .collect();
    found.sort();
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
/// handover, and sets the points for them.
fn write_points(
    board: &mut Board,
    program: &Path,
    name: &str,
    extension: &str,
    handover: &Path,
    limits: &WriteLimits,
) {
    let label = module_host::label(name);
    let file = OsString::from(format!("check-output.{extension}"));
    let steps = match module_host::history_steps(handover) {
        Ok(steps) => steps,
        Err(err) => {
            board.skip(
                &LATER,
                &format!("the handover folder cannot be used: {}", shown(&err)),
            );
            return;
        }
    };
    let before = listing(handover);
    let main = match Attempt::run(program, name, handover, &file, limits) {
        Ok(attempt) => attempt,
        Err(err) => {
            board.fail("write.run", shown(&err));
            board.skip(&LATER, "`write` could not be started");
            return;
        }
    };
    let stopped = main.stopped();
    let main_fine = main_points(board, &main, &steps, &file, limits, &label);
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
            return untouched(board, handover, &before);
        }
        Ok(scratch) => scratch,
        Err(err) => {
            board.skip(&["refusal.", "future."], &err);
            return untouched(board, handover, &before);
        }
    };
    refusal_points(board, program, name, &file, limits, scratch.path());
    let why = "the first `write` did not pass, so this would say nothing";
    if main_fine {
        future_points(
            board,
            program,
            name,
            &steps,
            &file,
            limits,
            handover,
            scratch.path(),
            &label,
        );
    } else {
        board.skip(&["future."], why);
    }
    untouched(board, handover, &before);
}

fn untouched(board: &mut Board, handover: &Path, before: &[(OsString, u64, Option<SystemTime>)]) {
    let after = listing(handover);
    if after == before {
        board.pass("handover.untouched");
        return;
    }
    let names = |list: &[(OsString, u64, Option<SystemTime>)]| -> Vec<OsString> {
        list.iter().map(|(name, ..)| name.clone()).collect()
    };
    let (was, now) = (names(before), names(&after));
    let touched: Vec<String> = now
        .iter()
        .filter(|name| !was.contains(name))
        .chain(was.iter().filter(|name| !now.contains(name)))
        .chain(
            after
                .iter()
                .zip(before)
                .filter(|(a, b)| a != b)
                .map(|(a, _)| &a.0),
        )
        .take(3)
        .map(|name| short(&name.to_string_lossy()))
        .collect();
    board.fail(
        "handover.untouched",
        format!(
            "the handover folder changed while `write` ran ({}). The folder is the module's input: write only the file given with --out, and keep temporary files in your own folder.",
            touched.join(", ")
        ),
    );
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
    let missing: Vec<&str> = written
        .steps
        .iter()
        .filter(|step| step.outcome == Outcome::NotReported)
        .map(|step| {
            step.name
                .as_deref()
                .filter(|n| !n.is_empty())
                .unwrap_or(&step.id)
        })
        .collect();
    if missing.is_empty() {
        board.pass("steps.complete");
    } else {
        let list: Vec<String> = missing.iter().take(3).map(|name| short(name)).collect();
        board.fail(
            "steps.complete",
            format!(
                "{} of {} steps are not in the reply, such as {}. Report every step: mapped, frozen, or dropped, with a reason for the last two.",
                missing.len(),
                steps.len(),
                list.join(", ")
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
    if audit.no_id + audit.bad_outcome > 0 {
        board.fail(
            "steps.values",
            format!(
                "{} step entries have no `id`, and {} have an `outcome` that is missing or not `mapped`, `frozen`, or `dropped`. Dutchman ignores them.",
                audit.no_id, audit.bad_outcome
            ),
        );
    } else {
        board.pass("steps.values");
    }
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
    if problems.is_empty() {
        board.pass("steps.text");
    } else {
        board.fail(
            "steps.text",
            format!(
                "{}. Dutchman cuts or reads them differently from what you wrote.",
                problems.join("; ")
            ),
        );
    }
}

/// A folder with no history must make `write` fail, with a reason.
fn refusal_points(
    board: &mut Board,
    program: &Path,
    name: &str,
    file: &OsStr,
    limits: &WriteLimits,
    scratch: &Path,
) {
    let empty = scratch.join("empty");
    if let Err(err) = std::fs::create_dir(&empty) {
        board.skip(&["refusal."], &format!("{}: {err}", empty.display()));
        return;
    }
    let attempt = match Attempt::run(program, name, &empty, file, limits) {
        Ok(attempt) => attempt,
        Err(err) => {
            board.skip(&["refusal."], &shown(&err));
            return;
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
        return;
    }
    if attempt.succeeded() && !attempt.refused() {
        board.fail(
            "refusal.exit",
            "`write` ended with status 0 for a folder that holds no manifest.json and no history.json. When it cannot write, exit with a status other than 0, or print {\"ok\": false, \"message\": \"...\"}.",
        );
        board.skip_one("refusal.message", "the module did not refuse");
        return;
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
}

/// Two changed copies of the handover: a field the module does not know, and a step of a kind it
/// does not know.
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
) {
    let run = |variant: Variant,
               folder: &str,
               steps: &[(String, Option<String>)]|
     -> Result<(Written, ReplyAudit), String> {
        let to = scratch.join(folder);
        make_variant(handover, &to, variant)?;
        let attempt = Attempt::run(program, name, &to, file, limits).map_err(|e| shown(&e))?;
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
}
