//! `module write` and `module export` for several files and folders in one run (`--out-dir`).
//!
//! The run is planned whole before the first file is started: what nobody reads, what is there
//! already, and what two files would both write is named first. Then the files are done one after
//! the other. A file that fails doesn't stop the rest, and an interrupt ends the running module,
//! keeps the finished files, and leaves no half-written one.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use dutchman_core::module_host::{self, ModuleInfo, WriteLimits, WRITE_CANCELED};
use dutchman_core::{safe_output, Error, Format, ProgressEvent, Report, Stage, WorkProgress};
use serde_json::{json, Value};

use super::{assembly, step_shapes, Action, Chosen, Command, LISTED};
use crate::{batch, exit_codes};

/// The schema name of the report of a run.
pub const SCHEMA: &str = "dutchman.module-many/1";

/// How often the run looks whether it was interrupted.
const POLL: Duration = Duration::from_millis(50);
/// How often a file that takes long says it is still running.
const HEARTBEAT: Duration = Duration::from_secs(5);
/// How long an interrupted run waits for the file it is at. A module is ended at once; reading a
/// large design can't be ended, so it is left behind and the program ends without it.
const GRACE: Duration = Duration::from_secs(3);
/// Stack for the thread a file is read on, the same as the command line's own.
const STACK: usize = 64 * 1024 * 1024;

/// What a run does with each file.
enum Work {
    Write(Writing),
    Export {
        /// Also write the shape after each step, where the file stores it.
        step_shapes: bool,
    },
}

/// The module that writes, asked once before the first file.
struct Writing {
    program: PathBuf,
    info: ModuleInfo,
    /// The extension of the files to write.
    extension: String,
    force: bool,
}

impl Work {
    fn word(&self) -> &'static str {
        match self {
            Self::Write(_) => "write",
            Self::Export { .. } => "export",
        }
    }
}

/// How one file ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Written,
    Failed,
    Skipped,
    /// The run was interrupted before it was done.
    NotFinished,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Self::Written => "written",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::NotFinished => "not_finished",
        }
    }
}

/// Why a file was not written: a stable code, and the words for a person.
#[derive(Clone, Debug)]
struct End {
    status: Status,
    reason: Option<&'static str>,
    message: Option<String>,
    /// The file's own report: `dutchman.module-write/1`, or the manifest of the folder.
    report: Option<Value>,
}

impl End {
    fn new(status: Status, reason: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            reason: Some(reason),
            message: Some(message.into()),
            report: None,
        }
    }

    fn written(report: Value) -> Self {
        Self {
            status: Status::Written,
            reason: None,
            message: None,
            report: Some(report),
        }
    }
}

/// One file of the run. `end` is set for what the plan already settled.
#[derive(Debug)]
struct Item {
    input: PathBuf,
    output: Option<PathBuf>,
    end: Option<End>,
}

impl Item {
    fn settled(input: PathBuf, end: End) -> Self {
        Self {
            input,
            output: None,
            end: Some(end),
        }
    }
}

/// The files of a run, and what a person should know about how they were found.
#[derive(Default)]
struct Plan {
    items: Vec<Item>,
    notes: Vec<String>,
}

/// What a run printed as JSON or as text is made from.
struct Finished<'a> {
    work: &'a Work,
    out_dir: &'a Path,
    plan: &'a Plan,
    interrupted: bool,
}

/// Runs `command` when it is for several files or a folder, prints what came of it, and returns
/// the exit code. `None` leaves the command to [`super::run`], as for one file.
pub fn run(command: &Command, quiet: bool, verbose: bool) -> Option<u8> {
    let (inputs, out_dir, json, export) = match &command.action {
        Action::Write {
            input,
            out_dir,
            json,
            ..
        } => (input, out_dir, *json, false),
        Action::Export {
            input,
            out_dir,
            json,
            ..
        } => (input, out_dir, *json, true),
        _ => return None,
    };
    let refuse = |code: u8, message: &str| {
        if json {
            println!("{}", refusal(export, out_dir.as_deref(), message));
        } else {
            eprintln!("dutchman: {message}");
        }
        Some(code)
    };
    let Some(out_dir) = out_dir.as_deref() else {
        let folder = inputs.iter().find(|input| input.is_dir());
        let subject = match (folder, inputs.len()) {
            (Some(folder), _) => format!("{} is a folder.", folder.display()),
            (None, 0 | 1) => return None,
            (None, count) => format!("{count} files were named."),
        };
        return refuse(
            exit_codes::USAGE,
            &format!(
                "{subject} To do more than one file, name a folder for the results with --out-dir DIR. --out is for one file."
            ),
        );
    };
    if out_dir.exists() && !out_dir.is_dir() {
        return refuse(
            exit_codes::USAGE,
            &format!(
                "{} is a file. Name a folder with --out-dir.",
                out_dir.display()
            ),
        );
    }
    let work = match &command.action {
        Action::Write {
            with,
            extension,
            force,
            ..
        } => match writing(with, extension.as_deref(), *force) {
            Ok(writing) => Work::Write(writing),
            Err(message) => return refuse(exit_codes::FAILURE, &message),
        },
        Action::Export { step_shapes, .. } => Work::Export {
            step_shapes: *step_shapes,
        },
        _ => return None,
    };
    let mut plan = plan(inputs, out_dir, &work);
    if !json && !quiet {
        for line in preview(&plan, &work, verbose) {
            eprintln!("dutchman: {line}");
        }
    }
    // From here on, Ctrl+C sets this flag instead of ending the program.
    let stop = match crate::shutdown::graceful_shutdown() {
        Ok(stop) => stop,
        Err(message) => return refuse(exit_codes::FAILURE, &message),
    };
    let progress = crate::progress::StderrProgress::new(quiet, json, verbose);
    let interrupted = run_items(&mut plan.items, &work, out_dir, &stop, &|input, event| {
        progress.report(input, event)
    });
    progress.finish();
    if interrupted {
        // A file that was left behind may still have a module running, such as one that reads
        // its design. Modules have process groups of their own and would outlive this program.
        dutchman_core::stop_modules();
    }
    let finished = Finished {
        work: &work,
        out_dir,
        plan: &plan,
        interrupted,
    };
    if json {
        println!("{}", report(&finished));
    } else {
        println!("{}", text(&finished, verbose));
    }
    Some(if interrupted {
        exit_codes::CANCELLED
    } else if count(&plan.items, Status::Failed) > 0 {
        exit_codes::FAILURE
    } else {
        exit_codes::SUCCESS
    })
}

/// Finds the module, asks it what it writes, and settles which kind of file this run writes.
fn writing(with: &str, extension: Option<&str>, force: bool) -> Result<Writing, String> {
    let program = module_host::find(with)?;
    let name = module_host::program_name(&program)?;
    let info = module_host::info(&program, &name)?;
    let extension = choose_extension(&info, extension)?;
    Ok(Writing {
        program,
        info,
        extension,
        force,
    })
}

fn choose_extension(info: &ModuleInfo, asked: Option<&str>) -> Result<String, String> {
    if let Some(asked) = asked {
        let asked = asked.trim_start_matches('.').to_ascii_lowercase();
        module_host::check_output(info, &Path::new("design").with_extension(&asked))?;
        return Ok(asked);
    }
    match info.writes.as_slice() {
        [only] => Ok(only.clone()),
        [] => Err(format!("the {} module does not write files", info.name)),
        several => {
            let list: Vec<String> = several.iter().map(|ext| format!(".{ext}")).collect();
            Err(format!(
                "the {} module writes {}. Choose which with --extension EXT.",
                info.name,
                list.join(" and ")
            ))
        }
    }
}

/// Finds the files and settles everything that can be settled before one is started.
fn plan(inputs: &[PathBuf], out_dir: &Path, work: &Work) -> Plan {
    let mut plan = Plan::default();
    for input in inputs {
        if let Some(message) = crate::missing_link(input) {
            plan.items.push(Item::settled(
                input.clone(),
                End::new(Status::Failed, "not_found", message),
            ));
        } else if input.is_dir() {
            search_folder(input, out_dir, work, &mut plan);
        } else if !input.is_file() {
            plan.items.push(Item::settled(
                input.clone(),
                End::new(Status::Failed, "not_found", "no such file or folder"),
            ));
        } else if Format::from_path(input).is_none() {
            let error = Error::UnknownFormat {
                path: input.clone(),
            };
            plan.items.push(Item::settled(
                input.clone(),
                End::new(Status::Failed, "unknown_type", error.to_string()),
            ));
        } else {
            let name = input.file_name().map(PathBuf::from).unwrap_or_default();
            plan.items.push(Item {
                input: input.clone(),
                output: Some(output_for(out_dir, &name, work)),
                end: None,
            });
        }
    }
    settle_repeats(&mut plan.items);
    settle_limit(&mut plan.items);
    settle_clashes(&mut plan.items, out_dir);
    settle_existing(&mut plan.items, work);
    plan
}

/// Adds the files of `folder`: those Dutchman reads, and with a reason those it leaves.
fn search_folder(folder: &Path, out_dir: &Path, work: &Work, plan: &mut Plan) {
    let mut searched = batch::Searched::new();
    let known = |path: &Path| Format::from_path(path).is_some();
    batch::search(folder, folder, 0, |_| true, &known, &mut searched);
    let stopped = searched.left == 0;
    let mut files = searched.files;
    // Results of an earlier run are not designs of this one.
    if let Some(results) = inside(folder, out_dir) {
        files.retain(|(_, relative)| !relative.starts_with(&results));
        let kept = |path: &PathBuf| {
            !path
                .strip_prefix(folder)
                .is_ok_and(|relative| relative.starts_with(&results))
        };
        searched.unknown.retain(kept);
        searched.closed.retain(kept);
        plan.notes.push(format!(
            "{} is inside {} and was not searched for designs.",
            out_dir.display(),
            folder.display()
        ));
    }
    let mut older = Vec::new();
    batch::newest_revisions(&mut files, &mut older);
    if matches!(work, Work::Write(_)) {
        leave_step_copies(&mut files, plan);
    }
    for (path, relative) in files {
        if Format::from_path(&path).is_some_and(Format::is_drawing) {
            plan.items.push(Item::settled(
                path,
                End::new(
                    Status::Skipped,
                    "drawing",
                    "a drawing has no steps or bodies to hand to a module",
                ),
            ));
            continue;
        }
        plan.items.push(Item {
            output: Some(output_for(out_dir, &relative, work)),
            input: path,
            end: None,
        });
    }
    for row in &older {
        let field = |key: &str| row.get(key).and_then(Value::as_str).unwrap_or_default();
        plan.items.push(Item::settled(
            PathBuf::from(field("path")),
            End::new(
                Status::Skipped,
                "older_revision",
                format!("an older revision; {} is used", field("newer")),
            ),
        ));
    }
    for path in searched.unknown {
        plan.items.push(Item::settled(
            path,
            End::new(
                Status::Skipped,
                "unknown_type",
                "Dutchman has no reader for this type of file",
            ),
        ));
    }
    for path in searched.closed {
        plan.items.push(Item::settled(
            path,
            End::new(
                Status::Failed,
                "folder_not_searched",
                "this folder could not be listed, or is too many folders deep. Name it by itself, or check that you may read it.",
            ),
        ));
    }
    if stopped {
        plan.items.push(Item::settled(
            folder.to_path_buf(),
            End::new(
                Status::Failed,
                "folder_not_searched",
                format!(
                    "the search stopped after {} entries, so files are missing from this run. Choose a smaller folder.",
                    dutchman_core::MAX_SEARCHED
                ),
            ),
        ));
    }
}

/// Leaves out the STEP files that have a design of the same name beside them: each is that design's
/// export, as in a folder conversion, and both would be written to the same place. A handover
/// folder has the whole file name, so an export keeps both.
fn leave_step_copies(files: &mut Vec<(PathBuf, PathBuf)>, plan: &mut Plan) {
    let key = |path: &Path| {
        let name = Format::part_revision(path).map_or_else(|| path.to_path_buf(), |(part, _)| part);
        safe_output::portable_path_key(&name.with_extension(""))
    };
    let designs: BTreeMap<String, PathBuf> = files
        .iter()
        .map(|(path, _)| path)
        .filter(|path| {
            !batch::is_step(path) && !Format::from_path(path).is_some_and(Format::is_drawing)
        })
        .map(|path| (key(path), path.clone()))
        .collect();
    files.retain(|(path, _)| {
        let Some(design) = batch::is_step(path)
            .then(|| designs.get(&key(path)))
            .flatten()
        else {
            return true;
        };
        plan.items.push(Item::settled(
            path.clone(),
            End::new(
                Status::Skipped,
                "step_copy",
                format!(
                    "a STEP file with the name of {}, which is used. Name the STEP file itself to use it instead.",
                    design.display()
                ),
            ),
        ));
        false
    });
}

/// Where `out_dir` is within `folder`, when it is a folder further inside it.
fn inside(folder: &Path, out_dir: &Path) -> Option<PathBuf> {
    let folder = std::fs::canonicalize(folder).ok()?;
    let out_dir = std::fs::canonicalize(out_dir).ok()?;
    let relative = out_dir.strip_prefix(folder).ok()?;
    (!relative.as_os_str().is_empty()).then(|| relative.to_path_buf())
}

/// Where the result for a file goes, from its path within the folder it was found in. A handover
/// folder has the file's whole name, so `a.ipt` and `a.step` each get one.
fn output_for(out_dir: &Path, relative: &Path, work: &Work) -> PathBuf {
    let path = match work {
        Work::Write(writing) => Format::part_revision(relative)
            .map_or_else(|| relative.to_path_buf(), |(part, _)| part)
            .with_extension(&writing.extension),
        Work::Export { .. } => relative.to_path_buf(),
    };
    batch::portable_name(&out_dir.join(path))
}

/// The path of a file itself, whatever it was called by.
fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// A file named twice, or named and also in a folder, is done once.
fn settle_repeats(items: &mut [Item]) {
    let mut seen = BTreeSet::new();
    for item in items.iter_mut().filter(|item| item.end.is_none()) {
        if !seen.insert(real(&item.input)) {
            item.output = None;
            item.end = Some(End::new(
                Status::Skipped,
                "given_twice",
                "this file is already in the run",
            ));
        }
    }
}

fn settle_limit(items: &mut [Item]) {
    let waiting = items.iter_mut().filter(|item| item.end.is_none());
    for item in waiting.skip(batch::MAX_FILES) {
        item.output = None;
        item.end = Some(End::new(
            Status::Failed,
            "too_many_files",
            format!(
                "one run takes at most {} files. Run the folders one by one.",
                batch::MAX_FILES
            ),
        ));
    }
}

/// Files that would write to the same place are not started: which one is meant is for the person
/// to say. The same goes when one result would be inside the other: a handover folder in another
/// one, or a file `a.txt` where a folder `a.txt` has to be.
fn settle_clashes(items: &mut [Item], out_dir: &Path) {
    let mut by_place: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let waiting = |item: &Item| item.end.is_none().then(|| item.output.clone()).flatten();
    for (index, item) in items.iter().enumerate() {
        if let Some(output) = waiting(item) {
            by_place
                .entry(safe_output::portable_path_key(&output))
                .or_default()
                .push(index);
        }
    }
    let mut rivals: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for (index, item) in items.iter().enumerate() {
        let Some(output) = waiting(item) else {
            continue;
        };
        let above = output
            .ancestors()
            .skip(1)
            .take_while(|path| *path != out_dir && path.starts_with(out_dir));
        for place in std::iter::once(output.as_path()).chain(above) {
            let others = by_place.get(&safe_output::portable_path_key(place));
            for other in others
                .into_iter()
                .flatten()
                .filter(|other| **other != index)
            {
                rivals.entry(index).or_default().insert(*other);
                rivals.entry(*other).or_default().insert(index);
            }
        }
    }
    let ends: Vec<(usize, End)> = rivals
        .into_iter()
        .map(|(index, others)| {
            let names: Vec<String> = others
                .iter()
                .take(3)
                .filter_map(|other| items.get(*other))
                .map(|item| item.input.display().to_string())
                .collect();
            let more = others.len().saturating_sub(names.len());
            let more = if more == 0 {
                String::new()
            } else {
                format!(" and {more} more")
            };
            let message = format!(
                "{}{more} would write to the same place, so none of them was started. Do them in separate runs with different --out-dir folders.",
                names.join(", ")
            );
            (index, End::new(Status::Failed, "same_output", message))
        })
        .collect();
    for (index, end) in ends {
        if let Some(item) = items.get_mut(index) {
            item.end = Some(end);
        }
    }
}

/// Settles the files whose result is there already, and those that would replace a design.
fn settle_existing(items: &mut [Item], work: &Work) {
    let designs: BTreeSet<PathBuf> = items
        .iter()
        // A file nobody reads is no design: it may well be the result of an earlier run.
        .filter(|item| {
            item.input.is_file()
                && item
                    .end
                    .as_ref()
                    .is_none_or(|end| end.reason != Some("unknown_type"))
        })
        .map(|item| real(&item.input))
        .collect();
    for item in items.iter_mut().filter(|item| item.end.is_none()) {
        let Some(output) = &item.output else {
            continue;
        };
        if !safe_output::present(output) {
            continue;
        }
        let end = match work {
            _ if designs.contains(&real(output)) => End::new(
                Status::Failed,
                "replaces_input",
                format!(
                    "the result would replace {}, a design of this run. Choose another --out-dir.",
                    output.display()
                ),
            ),
            Work::Write(writing) if writing.force => continue,
            Work::Write(_) => End::new(
                Status::Skipped,
                "exists",
                format!(
                    "{} already exists. Use --force to replace it.",
                    output.display()
                ),
            ),
            Work::Export { .. } if is_empty_folder(output) => continue,
            Work::Export { .. } => End::new(
                Status::Skipped,
                "exists",
                format!(
                    "{} already exists and was left untouched. Choose another --out-dir, or remove it.",
                    output.display()
                ),
            ),
        };
        item.end = Some(end);
    }
}

fn is_empty_folder(path: &Path) -> bool {
    std::fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
}

/// Does the files that are still to do, one after the other. Returns whether it was interrupted.
fn run_items(
    items: &mut [Item],
    work: &Work,
    out_dir: &Path,
    stop: &Arc<AtomicBool>,
    tell: &dyn Fn(&Path, ProgressEvent),
) -> bool {
    let total = items.len() as u64;
    let mut done = items.iter().filter(|item| item.end.is_some()).count() as u64;
    let mut interrupted = false;
    for item in items.iter_mut().filter(|item| item.end.is_none()) {
        if stop.load(Ordering::Relaxed) {
            interrupted = true;
            item.end = Some(End::new(
                Status::NotFinished,
                "interrupted",
                "not started, because the run was interrupted",
            ));
            continue;
        }
        let Some(output) = item.output.clone() else {
            continue;
        };
        let started = Instant::now();
        let input = item.input.clone();
        let event = |stage: Stage, heartbeat: bool, done: u64| ProgressEvent {
            stage,
            elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            designs_read: 0,
            designs_total: None,
            job: (total > 1).then(|| {
                Box::new(WorkProgress {
                    done,
                    total,
                    work_done: done.saturating_mul(1_000_000),
                    work_total: total.saturating_mul(1_000_000),
                })
            }),
            assembly: None,
            heartbeat,
            running: None,
        };
        let end = one(&input, &output, work, out_dir, stop, &|stage, heartbeat| {
            tell(&input, event(stage, heartbeat, done));
        });
        done += 1;
        interrupted |= end.status == Status::NotFinished;
        item.end = Some(end);
        tell(&input, event(Stage::Write, false, done));
    }
    interrupted
}

/// Does one file, and takes away the folders made for it when nothing was written.
fn one(
    input: &Path,
    output: &Path,
    work: &Work,
    out_dir: &Path,
    stop: &Arc<AtomicBool>,
    tell: &dyn Fn(Stage, bool),
) -> End {
    let parent = output.parent().unwrap_or(out_dir);
    let made = match make_folders(parent) {
        Ok(made) => made,
        Err(err) => {
            return End::new(
                Status::Failed,
                "failed",
                format!("{}: {err}", parent.display()),
            )
        }
    };
    let end = match work {
        Work::Write(writing) => write_one(input, output, writing, stop, tell),
        Work::Export { step_shapes } => export_one(input, output, parent, *step_shapes, stop, tell),
    };
    if end.status != Status::Written {
        for folder in made {
            // Only an empty folder can be removed this way.
            if std::fs::remove_dir(folder).is_err() {
                break;
            }
        }
    }
    end
}

/// Makes `folder` and those above it, and returns the ones that were not there, deepest first.
fn make_folders(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let missing: Vec<PathBuf> = folder
        .ancestors()
        .take_while(|path| !path.as_os_str().is_empty() && !path.exists())
        .map(Path::to_path_buf)
        .collect();
    std::fs::create_dir_all(folder)?;
    Ok(missing)
}

/// The stages a file goes through here, as [`Steps`] counts them.
const STAGES: [Stage; 3] = [Stage::Input, Stage::Decode, Stage::Write];

/// Which of [`STAGES`] the running file is at, set by its thread.
#[derive(Clone, Default)]
struct Steps(Arc<AtomicU8>);

impl Steps {
    fn next(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }

    fn stage(&self) -> Stage {
        let at = usize::from(self.0.load(Ordering::Relaxed));
        STAGES.get(at).copied().unwrap_or(Stage::Write)
    }
}

/// How a file's thread ended.
enum Attended<T> {
    Done(T),
    /// It panicked, or could not be started.
    Crashed(String),
    /// It was still busy when an interrupted run stopped waiting.
    LeftBehind,
}

/// Runs `work` on a thread of its own, telling its stage as it changes and every few seconds.
fn attend<T: Send + 'static>(
    stop: &AtomicBool,
    grace: Duration,
    steps: &Steps,
    tell: &dyn Fn(Stage, bool),
    work: impl FnOnce() -> T + Send + 'static,
) -> Attended<T> {
    let (send, receive) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("dutchman-module-file".to_owned())
        .stack_size(STACK)
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            // Nobody listens any more once the run was interrupted.
            let _ = send.send(result);
        });
    if let Err(err) = thread {
        return Attended::Crashed(format!("could not start a thread: {err}"));
    }
    let mut stage = steps.stage();
    tell(stage, false);
    let mut told = Instant::now();
    let mut stopped: Option<Instant> = None;
    loop {
        match receive.recv_timeout(POLL) {
            Ok(Ok(done)) => return Attended::Done(done),
            Ok(Err(payload)) => return Attended::Crashed(crash(payload.as_ref())),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Attended::Crashed(crash(&()));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if stop.load(Ordering::Relaxed)
            && stopped.get_or_insert_with(Instant::now).elapsed() >= grace
        {
            return Attended::LeftBehind;
        }
        let now = steps.stage();
        if now != stage || told.elapsed() >= HEARTBEAT {
            tell(now, now == stage);
            stage = now;
            told = Instant::now();
        }
    }
}

fn crash(payload: &(dyn Any + Send)) -> String {
    let said = payload
        .downcast_ref::<&str>()
        .map(|said| (*said).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "no message".to_owned());
    format!("Dutchman stopped unexpectedly on this file (a bug in Dutchman: {said})")
}

/// What an attended file came to, before its result is looked at.
fn settled<T>(attended: Attended<T>) -> Result<T, End> {
    match attended {
        Attended::Done(done) => Ok(done),
        Attended::Crashed(message) => Err(End::new(Status::Failed, "crashed", message)),
        Attended::LeftBehind => Err(End::new(
            Status::NotFinished,
            "interrupted",
            "the run was interrupted while this file was read. Nothing was written for it.",
        )),
    }
}

/// How a file that was not written ended: canceled by the interrupt, or failed.
fn not_written(message: String) -> End {
    if message == WRITE_CANCELED {
        End::new(
            Status::NotFinished,
            "interrupted",
            "the run was interrupted during this file. Nothing was written for it.",
        )
    } else {
        End::new(Status::Failed, "failed", message)
    }
}

/// `module write` for one file of the run.
fn write_one(
    input: &Path,
    output: &Path,
    writing: &Writing,
    stop: &Arc<AtomicBool>,
    tell: &dyn Fn(Stage, bool),
) -> End {
    let steps = Steps::default();
    let work = {
        let (input, output) = (input.to_path_buf(), output.to_path_buf());
        let (program, force) = (writing.program.clone(), writing.force);
        let steps = steps.clone();
        let limits = WriteLimits {
            cancel: Some(Arc::clone(stop)),
            ..WriteLimits::default()
        };
        move || {
            let mut chosen = Chosen::default();
            // Called right before the design is read, and again right before the module writes.
            let verify = || -> Result<(), String> {
                steps.next();
                Ok(())
            };
            let written = super::write_program(
                &input,
                &program,
                Some(&output),
                force,
                &mut chosen,
                &limits,
                &verify,
            );
            match written {
                Ok(written) => Ok(super::write_report(&input, &chosen, &written)),
                Err(message) => {
                    let report = super::write_failure(&input, &chosen, &message);
                    Err((message, report))
                }
            }
        }
    };
    match settled(attend(stop, GRACE, &steps, tell, work)) {
        Ok(Ok(report)) => End::written(report),
        Ok(Err((message, report))) => End {
            report: Some(report),
            ..not_written(message)
        },
        Err(end) => {
            // The thread left behind asks before it starts the module and before it writes; a
            // file it is copying right now is taken away.
            if end.status == Status::NotFinished {
                safe_output::cancel_pending();
            }
            end
        }
    }
}

/// `module export` for one file of the run. The folder is made beside its place and moved there
/// when it is complete.
fn export_one(
    input: &Path,
    output: &Path,
    parent: &Path,
    step_shapes: bool,
    stop: &Arc<AtomicBool>,
    tell: &dyn Fn(Stage, bool),
) -> End {
    let failed = |message: String| End::new(Status::Failed, "failed", message);
    let staging = match tempfile::Builder::new()
        .prefix(".dutchman-handover-")
        .tempdir_in(parent)
    {
        Ok(staging) => staging,
        Err(err) => return failed(format!("{}: {err}", parent.display())),
    };
    let folder = staging.path().join("handover");
    let steps = Steps::default();
    let work = {
        let (input, folder) = (input.to_path_buf(), folder.clone());
        let (steps, stop) = (steps.clone(), Arc::clone(stop));
        // The setting belongs to the thread that exports, so it is made there.
        move || step_shapes::asked(step_shapes, || export_into(&input, &folder, &steps, &stop))
    };
    let manifest = match settled(attend(stop, GRACE, &steps, tell, work)) {
        Ok(Ok(manifest)) => manifest,
        Ok(Err(message)) => return not_written(message),
        Err(end) => return end,
    };
    // An empty folder may be there already. Windows doesn't move a folder over it.
    if is_empty_folder(output) {
        if let Err(err) = std::fs::remove_dir(output) {
            return failed(format!("{}: {err}", output.display()));
        }
    }
    if safe_output::present(output) {
        return End::new(
            Status::Skipped,
            "exists",
            format!(
                "{} was made by something else during the run and was left untouched.",
                output.display()
            ),
        );
    }
    match std::fs::rename(&folder, output) {
        Ok(()) => End::written(manifest),
        Err(err) => failed(format!("{}: {err}", output.display())),
    }
}

/// [`super::export`], which also stops between reading the design and writing the folder.
fn export_into(
    input: &Path,
    folder: &Path,
    steps: &Steps,
    stop: &AtomicBool,
) -> Result<Value, String> {
    let format = super::format_of(input)?;
    super::prepare(folder)?;
    steps.next();
    let mut report = Report::default();
    let model = super::read_design(format, input, &mut report, true)?;
    if stop.load(Ordering::Relaxed) {
        return Err(WRITE_CANCELED.to_owned());
    }
    steps.next();
    let mut share = assembly::Share::new();
    super::hand_over(&model, format.id(), &mut report, folder, &mut share)
}

fn count(items: &[Item], status: Status) -> usize {
    items
        .iter()
        .filter(|item| item.end.as_ref().is_some_and(|end| end.status == status))
        .count()
}

/// What a person is told before the first file is started.
fn preview(plan: &Plan, work: &Work, verbose: bool) -> Vec<String> {
    let waiting = plan.items.iter().filter(|item| item.end.is_none()).count();
    let files = if waiting == 1 { "file" } else { "files" };
    let mut lines = vec![match work {
        Work::Write(writing) => format!(
            "{waiting} {files} to write with the {} module {}",
            writing.info.name, writing.info.version
        ),
        Work::Export { .. } => format!("{waiting} {files} to export"),
    }];
    lines.extend(plan.notes.iter().cloned());
    lines.extend(rows(&plan.items, verbose));
    lines
}

/// A line for each file that has ended. Of the files no reader knows, which can be thousands,
/// the first ones are named and the rest counted unless `verbose`.
fn rows(items: &[Item], verbose: bool) -> Vec<String> {
    let mut lines = Vec::new();
    let mut unknown = 0_usize;
    for item in items {
        let Some(end) = &item.end else {
            continue;
        };
        if end.status == Status::Skipped && end.reason == Some("unknown_type") {
            unknown += 1;
            if unknown > LISTED && !verbose {
                continue;
            }
        }
        lines.push(row(item, end));
    }
    let hidden = unknown.saturating_sub(LISTED);
    if hidden > 0 && !verbose {
        lines.push(format!(
            "skipped       and {hidden} more of a type Dutchman has no reader for (--verbose names them)"
        ));
    }
    lines
}

fn row(item: &Item, end: &End) -> String {
    let input = item.input.display();
    let message = end.message.as_deref().unwrap_or_default();
    let word = match end.status {
        Status::Written => {
            let output = item.output.as_deref().unwrap_or(Path::new(""));
            return format!(
                "written       {input} -> {} ({})",
                output.display(),
                steps_text(end.report.as_ref())
            );
        }
        Status::Failed => "failed       ",
        Status::Skipped => "skipped      ",
        Status::NotFinished => "not finished ",
    };
    format!("{word} {input}: {message}")
}

/// The step counts of a file's own report, in words.
fn steps_text(report: Option<&Value>) -> String {
    let number = |pointer: &str| {
        report
            .and_then(|report| report.pointer(pointer))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    if report.is_some_and(|report| report.get("counts").is_some()) {
        return format!(
            "steps: {} mapped, {} frozen, {} dropped, {} not reported",
            number("/counts/mapped"),
            number("/counts/frozen"),
            number("/counts/dropped"),
            number("/counts/not_reported")
        );
    }
    if report.is_some_and(|report| report.get("kind").and_then(Value::as_str) == Some("assembly")) {
        return format!(
            "an assembly of {} parts, {} not readable",
            number("/parts/total"),
            number("/parts/unread")
        );
    }
    format!(
        "{} steps, {} not readable yet",
        number("/steps/total"),
        number("/steps/unread")
    )
}

/// The report a person reads. Its last line says how many files ended each way.
fn text(finished: &Finished, verbose: bool) -> String {
    let items = &finished.plan.items;
    let mut lines = rows(items, verbose);
    if items.is_empty() {
        lines.push(
            "No designs were found. Run `dutchman formats` to see the supported file extensions."
                .to_owned(),
        );
    }
    if finished.interrupted {
        lines.push(match finished.work {
            Work::Write(writing) if writing.force => {
                "Interrupted. The finished files are kept. Run the same command without --force to do only the rest."
            }
            _ => {
                "Interrupted. The finished files are kept. Run the same command again to do the rest."
            }
        }
        .to_owned());
    }
    let mut counts = format!(
        "{} written, {} failed, {} skipped",
        count(items, Status::Written),
        count(items, Status::Failed),
        count(items, Status::Skipped)
    );
    let left = count(items, Status::NotFinished);
    if left > 0 {
        counts.push_str(&format!(", {left} not finished"));
    }
    lines.push(counts);
    lines.join("\n")
}

/// The `dutchman.module-many/1` object of a run.
fn report(finished: &Finished) -> Value {
    let items = &finished.plan.items;
    let results: Vec<Value> = items
        .iter()
        .map(|item| {
            let end = item.end.as_ref();
            json!({
                "input": item.input.display().to_string(),
                "output": item.output.as_ref().map(|path| path.display().to_string()),
                "status": end.map_or(Status::NotFinished, |end| end.status).as_str(),
                "reason": end.and_then(|end| end.reason),
                "message": end.and_then(|end| end.message.as_deref()),
                "report": end.and_then(|end| end.report.as_ref()),
            })
        })
        .collect();
    let failed = count(items, Status::Failed);
    json!({
        "schema": SCHEMA,
        "ok": failed == 0 && !finished.interrupted,
        "dutchman": crate::BUILD_VERSION,
        "action": finished.work.word(),
        "module": match finished.work {
            Work::Write(writing) => json!({
                "name": writing.info.name,
                "version": writing.info.version.to_string(),
            }),
            Work::Export { .. } => Value::Null,
        },
        "out_dir": finished.out_dir.display().to_string(),
        "interrupted": finished.interrupted,
        "counts": {
            "written": count(items, Status::Written),
            "failed": failed,
            "skipped": count(items, Status::Skipped),
            "not_finished": count(items, Status::NotFinished),
        },
        "notes": finished.plan.notes,
        "results": results,
        "message": null,
    })
}

/// The `dutchman.module-many/1` object of a run that could not begin.
fn refusal(export: bool, out_dir: Option<&Path>, message: &str) -> Value {
    json!({
        "schema": SCHEMA,
        "ok": false,
        "dutchman": crate::BUILD_VERSION,
        "action": if export { "export" } else { "write" },
        "module": null,
        "out_dir": out_dir.map(|path| path.display().to_string()),
        "interrupted": false,
        "counts": {"written": 0, "failed": 0, "skipped": 0, "not_finished": 0},
        "notes": [],
        "results": [],
        "message": message,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn info(writes: &[&str]) -> ModuleInfo {
        ModuleInfo {
            name: "summary".to_owned(),
            display_name: None,
            version: semver::Version::new(1, 2, 3),
            interface: 1,
            reads: Vec::new(),
            writes: writes.iter().map(|ext| (*ext).to_owned()).collect(),
            assemblies: false,
            step_shapes: false,
            author: None,
            homepage: None,
        }
    }

    fn write_work(extension: &str, force: bool) -> Work {
        Work::Write(Writing {
            program: PathBuf::from("dutchman-summary"),
            info: info(&[extension]),
            extension: extension.to_owned(),
            force,
        })
    }

    /// Empty files are enough: planning looks at names only.
    fn touch(root: &Path, names: &[&str]) {
        for name in names {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
    }

    fn reason(plan: &Plan, name: &str) -> Option<&'static str> {
        plan.items
            .iter()
            .find(|item| item.input.ends_with(name))
            .unwrap_or_else(|| panic!("{name} is not in the plan"))
            .end
            .as_ref()
            .and_then(|end| end.reason)
    }

    #[test]
    fn a_folder_keeps_its_structure_and_names_what_nobody_reads() {
        let dir = tempfile::tempdir().unwrap();
        let designs = dir.path().join("designs");
        touch(&designs, &["a.f3d", "sub/b.ipt", "sub/notes.xyz"]);
        let out = dir.path().join("out");
        let inputs = [designs];
        let plan = plan(&inputs, &out, &write_work("txt", false));
        let outputs: Vec<_> = plan.items.iter().filter_map(|i| i.output.clone()).collect();
        assert_eq!(outputs, [out.join("a.txt"), out.join("sub/b.txt")]);
        assert_eq!(reason(&plan, "sub/notes.xyz"), Some("unknown_type"));
        assert_eq!(count(&plan.items, Status::Skipped), 1);
        assert!(!out.exists());
        let lines = preview(&plan, &write_work("txt", false), false);
        assert!(
            lines.iter().any(|line| line.contains("notes.xyz")),
            "{lines:?}"
        );
    }

    #[test]
    fn a_step_file_beside_its_design_is_left_out_of_a_write_only() {
        let dir = tempfile::tempdir().unwrap();
        let designs = dir.path().join("designs");
        touch(
            &designs,
            &[
                "a.ipt",
                "A.step",
                "b.stp",
                "sub/a.step",
                "c.prt.1",
                "c.prt.2",
                "c.stp",
            ],
        );
        let out = dir.path().join("out");
        let inputs = [designs.clone()];
        let writing = plan(&inputs, &out, &write_work("txt", false));
        assert_eq!(reason(&writing, "A.step"), Some("step_copy"));
        assert_eq!(reason(&writing, "c.stp"), Some("step_copy"));
        for kept in ["a.ipt", "b.stp", "sub/a.step", "c.prt.2"] {
            assert_eq!(reason(&writing, kept), None, "{kept}");
        }
        assert_eq!(count(&writing.items, Status::Failed), 0);
        // A handover folder has the whole file name, so both get one.
        let exporting = plan(&inputs, &out, &Work::Export { step_shapes: false });
        assert_eq!(reason(&exporting, "A.step"), None);
        // Named by itself, the STEP file is what the person wants.
        let named = plan(&[designs.join("A.step")], &out, &write_work("txt", false));
        assert_eq!(reason(&named, "A.step"), None);
    }

    #[test]
    fn two_files_for_one_place_are_both_named_and_not_started() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), &["in/a.f3d", "in/A.ipt", "in/b.f3d"]);
        let out = dir.path().join("out");
        let inputs = [dir.path().join("in")];
        let writing = plan(&inputs, &out, &write_work("txt", false));
        assert_eq!(reason(&writing, "a.f3d"), Some("same_output"));
        assert_eq!(reason(&writing, "A.ipt"), Some("same_output"));
        assert_eq!(reason(&writing, "b.f3d"), None);
        let end = writing.items[0].end.as_ref().unwrap();
        assert!(end.message.as_ref().unwrap().contains("a.f3d"));
        // A handover folder has the whole file name, so the same two files don't clash.
        let exporting = plan(&inputs, &out, &Work::Export { step_shapes: false });
        assert_eq!(count(&exporting.items, Status::Failed), 0);
    }

    #[test]
    fn a_handover_folder_never_goes_inside_another_ones() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), &["one/a.ipt", "two/a.ipt/b.ipt"]);
        let inputs = [dir.path().join("one"), dir.path().join("two")];
        let plan = plan(
            &inputs,
            &dir.path().join("out"),
            &Work::Export { step_shapes: false },
        );
        assert_eq!(count(&plan.items, Status::Failed), 2);
        assert_eq!(reason(&plan, "a.ipt/b.ipt"), Some("same_output"));
    }

    #[test]
    fn a_result_never_takes_the_place_of_a_folder_of_the_run() {
        let dir = tempfile::tempdir().unwrap();
        touch(
            dir.path(),
            &["in/a.ipt", "in/a.txt/b.ipt", "in/c/d.ipt", "in/c.ipt"],
        );
        let inputs = [dir.path().join("in")];
        let out = dir.path().join("out");
        let plan = plan(&inputs, &out, &write_work("txt", false));
        assert_eq!(reason(&plan, "in/a.ipt"), Some("same_output"));
        assert_eq!(reason(&plan, "a.txt/b.ipt"), Some("same_output"));
        // `c.txt` and the folder `c` don't meet.
        assert_eq!(reason(&plan, "in/c.ipt"), None);
        assert_eq!(reason(&plan, "c/d.ipt"), None);
    }

    #[test]
    fn a_folder_that_is_too_deep_to_search_fails_the_run_and_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        touch(&input, &["a.f3d"]);
        let deep: PathBuf = std::iter::repeat_n("d", 33).collect();
        std::fs::create_dir_all(input.join(&deep)).unwrap();
        let inputs = [input];
        let plan = plan(
            &inputs,
            &dir.path().join("out"),
            &Work::Export { step_shapes: false },
        );
        assert_eq!(count(&plan.items, Status::Failed), 1);
        assert_eq!(
            reason(&plan, &deep.display().to_string()),
            Some("folder_not_searched")
        );
        assert_eq!(reason(&plan, "a.f3d"), None);
    }

    #[test]
    fn a_result_that_is_there_is_skipped_unless_forced() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), &["in/a.f3d", "in/b.f3d", "out/a.txt"]);
        let out = dir.path().join("out");
        let inputs = [dir.path().join("in")];
        let kept = plan(&inputs, &out, &write_work("txt", false));
        assert_eq!(reason(&kept, "a.f3d"), Some("exists"));
        assert_eq!(reason(&kept, "b.f3d"), None);
        let forced = plan(&inputs, &out, &write_work("txt", true));
        assert_eq!(reason(&forced, "a.f3d"), None);
    }

    #[test]
    fn results_beside_their_designs_can_be_replaced_when_forced() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), &["a.f3d", "a.txt"]);
        let inputs = [dir.path().to_path_buf()];
        let forced = plan(&inputs, dir.path(), &write_work("txt", true));
        assert_eq!(reason(&forced, "a.f3d"), None);
        let kept = plan(&inputs, dir.path(), &write_work("txt", false));
        assert_eq!(reason(&kept, "a.f3d"), Some("exists"));
    }

    #[test]
    fn a_result_never_replaces_a_design_even_when_forced() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), &["a.f3d", "sub/a.step"]);
        let inputs = [dir.path().join("a.f3d"), dir.path().join("sub/a.step")];
        // The result for a.f3d would be sub/a.step, a design of the same run.
        let mut items = plan(
            &inputs[1..],
            &dir.path().join("x"),
            &Work::Export { step_shapes: false },
        )
        .items;
        items.push(Item {
            input: inputs[0].clone(),
            output: Some(dir.path().join("sub/a.step")),
            end: None,
        });
        settle_existing(&mut items, &write_work("step", true));
        let end = items[1].end.as_ref().unwrap();
        assert_eq!(end.reason, Some("replaces_input"));
    }

    #[test]
    fn a_file_named_twice_is_done_once_and_the_results_folder_is_not_searched() {
        let dir = tempfile::tempdir().unwrap();
        touch(
            dir.path(),
            &["in/a.f3d", "in/results/a.f3d/shape.step", "in/other.f3d"],
        );
        let inputs = [dir.path().join("in"), dir.path().join("in/a.f3d")];
        let out = dir.path().join("in/results");
        let plan = plan(&inputs, &out, &write_work("txt", false));
        assert_eq!(plan.items.len(), 3);
        assert_eq!(
            plan.items[2].end.as_ref().unwrap().reason,
            Some("given_twice")
        );
        assert_eq!(plan.notes.len(), 1);
    }

    #[test]
    fn a_file_that_is_named_must_be_there_and_be_known() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), &["notes.xyz"]);
        let inputs = [dir.path().join("notes.xyz"), dir.path().join("gone.f3d")];
        let plan = plan(
            &inputs,
            &dir.path().join("out"),
            &Work::Export { step_shapes: false },
        );
        assert_eq!(reason(&plan, "notes.xyz"), Some("unknown_type"));
        assert_eq!(reason(&plan, "gone.f3d"), Some("not_found"));
        assert_eq!(count(&plan.items, Status::Failed), 2);
    }

    #[test]
    fn a_module_with_several_kinds_of_file_needs_a_choice() {
        assert_eq!(choose_extension(&info(&["wpc"]), None).unwrap(), "wpc");
        let both = info(&["wpc", "wpx"]);
        let refused = choose_extension(&both, None).unwrap_err();
        assert!(refused.contains("--extension"), "{refused}");
        assert_eq!(choose_extension(&both, Some(".WPX")).unwrap(), "wpx");
        assert!(choose_extension(&both, Some("txt")).is_err());
        assert!(choose_extension(&info(&[]), None).is_err());
    }

    #[test]
    fn a_crash_is_that_files_failure_and_an_interrupt_does_not_wait_for_ever() {
        let steps = Steps::default();
        let running = AtomicBool::new(false);
        let crashed = attend::<()>(&running, GRACE, &steps, &|_, _| {}, || {
            panic!("a synthetic crash")
        });
        let Attended::Crashed(message) = crashed else {
            panic!("the crash was lost");
        };
        assert!(message.contains("a synthetic crash"), "{message}");
        let stopped = AtomicBool::new(true);
        let (hold, wait) = mpsc::channel::<()>();
        let left = attend(&stopped, Duration::ZERO, &steps, &|_, _| {}, move || {
            let _ = wait.recv();
        });
        assert!(matches!(left, Attended::LeftBehind));
        drop(hold);
    }

    #[test]
    fn an_interrupt_before_a_file_leaves_it_and_the_folder_alone() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), &["in/a.f3d", "in/b.f3d"]);
        let out = dir.path().join("out");
        let work = Work::Export { step_shapes: false };
        let mut plan = plan(&[dir.path().join("in")], &out, &work);
        let stop = Arc::new(AtomicBool::new(true));
        let interrupted = run_items(&mut plan.items, &work, &out, &stop, &|_, _| {});
        assert!(interrupted);
        assert!(!out.exists());
        let finished = Finished {
            work: &work,
            out_dir: &out,
            plan: &plan,
            interrupted,
        };
        let report = report(&finished);
        assert_eq!(report["ok"], false);
        assert_eq!(report["counts"]["not_finished"], 2);
        assert!(text(&finished, false).ends_with("0 written, 0 failed, 0 skipped, 2 not finished"));
    }

    #[test]
    fn many_files_no_reader_knows_are_counted_after_the_first_ones() {
        let items: Vec<Item> = (0..LISTED + 5)
            .map(|index| {
                Item::settled(
                    PathBuf::from(format!("{index}.xyz")),
                    End::new(Status::Skipped, "unknown_type", "no reader"),
                )
            })
            .collect();
        let short = rows(&items, false);
        assert_eq!(short.len(), LISTED + 1);
        assert!(short[LISTED].contains("5 more"), "{short:?}");
        assert_eq!(rows(&items, true).len(), LISTED + 5);
    }
}
