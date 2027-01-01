//! "Write this design for another program": the button that has an installed module write the
//! designs that are picked in Dutchman as files of that module's program.
//!
//! The steps are the ones `dutchman module write` takes (`dutchman::modules::write_installed`),
//! and what the window says at the end is what that command reports:
//!
//! - Nothing of a module is started before the person presses the button. What is offered comes
//!   from the record of what we installed (the extensions the list said the module writes), read
//!   without starting any program. With no such module, nothing at all is drawn.
//! - After the press the module is asked what it takes. A design that is certainly an assembly is
//!   left out, and the person told so, before a module that takes none is given anything.
//! - Then a save window opens, or for several designs a window to choose a folder. Files that are
//!   already there are replaced only after the person said yes to one question for all of them,
//!   and the write itself still refuses to replace one it was not told to.
//! - The work runs on a background thread, one design after the other. The window shows how long
//!   it has taken and a button that stops the module. The design it was on is not kept, and the
//!   files that are finished stay.
//! - The result says what became of each step. A module that failed, or a file that could not be
//!   put in place, is never reported as written. Whatever a module said is shown with control
//!   characters removed and cut short.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use dutchman::module_list;
use dutchman::modules;
use dutchman_core::module_host::{
    self, Kept, Note, Outcome, StepOutcome, WriteLimits, Written, WRITE_CANCELED,
};
use dutchman_core::{safe_output, Format, Severity};
use eframe::egui;
use serde_json::Value;

use crate::app::wrapped_heading;
use crate::i18n::{self, Locale, Text};
use crate::modules_panel::{live, tidy};
use crate::theme;

/// The most characters of a design's, module's, or step's name the window shows.
const MAX_NAME: usize = 80;
/// The most notes, and files in a question, that are listed, as the command line lists.
const LISTED: usize = 20;
/// How many steps are drawn at first, and how many more each press adds.
const STEPS_SHOWN: usize = 100;

// ---------------------------------------------------------------------------------------------
// What the work needs from outside

/// A module we installed that writes files, as the record says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Writer {
    pub(crate) name: String,
    /// The extensions it writes, without the dot.
    pub(crate) writes: Vec<String>,
}

/// What the record of what is installed says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Scan {
    pub(crate) writers: Vec<Writer>,
    /// Modules of ours whose record does not say what they write (made before it was kept).
    pub(crate) unknown: Vec<String>,
}

/// What a module says about itself, asked only after the person pressed the button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Takes {
    /// The module's name for people.
    pub(crate) display: String,
    /// It says that it takes assemblies.
    pub(crate) assemblies: bool,
}

/// What the save window is asked for.
#[derive(Clone, Debug)]
pub(crate) struct Ask {
    /// The first design. The window starts in its folder.
    design: PathBuf,
    writes: Vec<String>,
    module: String,
    title: String,
    /// There are several designs, so a folder is chosen and not a file.
    folder: bool,
}

/// One write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Job {
    pub(crate) design: PathBuf,
    pub(crate) module: String,
    pub(crate) output: PathBuf,
    /// The person said that a file there may be replaced.
    pub(crate) replace: bool,
}

/// A file the module wrote, and what it reported.
#[derive(Clone, Debug)]
pub(crate) struct Wrote {
    pub(crate) output: PathBuf,
    pub(crate) written: Written,
    /// The `dutchman.module-write/1` object, as the command line prints it.
    pub(crate) report: Value,
}

/// How a program's record changed, to notice a module that was installed or removed meanwhile.
pub(crate) type Stamp = (SystemTime, u64);

/// The record of what is installed, the save window, the module itself, and the file manager.
/// Tests give their own; [`Env::live`] is the real one.
pub(crate) struct Env {
    folder: Option<PathBuf>,
    scan: Arc<dyn Fn(&Path) -> Scan + Send + Sync>,
    stamp: Arc<dyn Fn(&Path) -> Option<Stamp> + Send + Sync>,
    takes: Arc<dyn Fn(&str) -> Result<Takes, String> + Send + Sync>,
    pick: Arc<dyn Fn(&Ask) -> Option<PathBuf> + Send + Sync>,
    write: Arc<dyn Fn(&Job, &Arc<AtomicBool>) -> Result<Wrote, String> + Send + Sync>,
    reveal: Arc<dyn Fn(&Path) -> Result<(), String> + Send + Sync>,
}

/// The modules we installed, unchanged since, that the record says write files. Starts nothing.
fn live_scan(folder: &Path) -> Scan {
    let ours = module_list::ours(folder);
    let mut scan = Scan::default();
    for seen in module_list::found_in(folder) {
        match seen.writes {
            Some(writes) if !writes.is_empty() => scan.writers.push(Writer {
                name: seen.name,
                writes,
            }),
            Some(_) => {}
            None if ours.contains(&seen.name) => scan.unknown.push(seen.name),
            None => {}
        }
    }
    scan.writers.sort_by(|a, b| a.name.cmp(&b.name));
    scan.unknown.sort();
    scan
}

pub(crate) fn live_stamp(folder: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(folder.join(module_list::INSTALLED_FILE)).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn live_pick(ask: &Ask) -> Option<PathBuf> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(ask.title.as_str());
    if let Some(folder) = ask.design.parent().filter(|p| !p.as_os_str().is_empty()) {
        dialog = dialog.set_directory(folder);
    }
    if ask.folder {
        return pollster::block_on(dialog.pick_folder()).map(|folder| folder.path().to_path_buf());
    }
    if let (Some(stem), Some(first)) = (ask.design.file_stem(), ask.writes.first()) {
        dialog = dialog.set_file_name(format!("{}.{first}", stem.to_string_lossy()));
    }
    dialog = dialog.add_filter(ask.module.as_str(), ask.writes.as_slice());
    pollster::block_on(dialog.save_file()).map(|file| file.path().to_path_buf())
}

/// The program of `module`, when it is still the one we installed.
fn live_program(folder: &Path, module: &str) -> Result<PathBuf, String> {
    if module_list::ours(folder).contains(module) {
        Ok(folder.join(module_list::program_file(module)))
    } else {
        Err(format!(
            "the {module} module changed since we installed it, so we did not start it"
        ))
    }
}

const NO_FOLDER: &str = "there is no folder for modules on this computer";

/// Asks the module what it takes: the person's press is the first time it is started.
fn live_takes(folder: Option<&Path>, module: &str) -> Result<Takes, String> {
    let program = live_program(folder.ok_or(NO_FOLDER)?, module)?;
    let info = module_host::info(&program, module)?;
    Ok(Takes {
        display: info.display_name.unwrap_or(info.name),
        assemblies: info.assemblies,
    })
}

/// The write, as the command line does it, with the program that was recorded.
fn live_write(folder: Option<&Path>, job: &Job, cancel: &Arc<AtomicBool>) -> Result<Wrote, String> {
    let folder = folder.ok_or(NO_FOLDER)?;
    // It may have been replaced since the window looked: only the program we installed is run.
    let program = live_program(folder, &job.module)?;
    let verify = || live_program(folder, &job.module).map(drop);
    let limits = WriteLimits {
        cancel: Some(Arc::clone(cancel)),
        ..WriteLimits::default()
    };
    let report = modules::write_installed(
        &job.design,
        &program,
        &job.output,
        job.replace,
        &limits,
        &verify,
    )?;
    Ok(Wrote {
        output: job.output.clone(),
        written: written_of(&report),
        report,
    })
}

/// The steps, notes, and history of a `dutchman.module-write/1` object of a file that was
/// written. A word we don't know is `not reported`, never a success.
fn written_of(report: &Value) -> Written {
    let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let list = |key: &str| {
        report
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let steps = list("steps")
        .map(|step| {
            let word = step.get("outcome").and_then(Value::as_str);
            StepOutcome {
                id: text(step, "id").unwrap_or_default(),
                name: text(step, "name"),
                outcome: [Outcome::Mapped, Outcome::Frozen, Outcome::Dropped]
                    .into_iter()
                    .find(|outcome| word == Some(outcome.as_str()))
                    .unwrap_or(Outcome::NotReported),
                reason: text(step, "reason"),
            }
        })
        .collect();
    let notes = list("notes")
        .map(|note| Note {
            severity: match note.get("severity").and_then(Value::as_str) {
                Some("Info") => Severity::Info,
                Some("Dropped") => Severity::Dropped,
                _ => Severity::Degraded,
            },
            message: text(note, "message").unwrap_or_default(),
        })
        .collect();
    let word = report.get("history").and_then(Value::as_str);
    let history = [Kept::All, Kept::Partly]
        .into_iter()
        .find(|kept| word == Some(kept.as_str()))
        .unwrap_or(Kept::Nothing);
    Written {
        steps,
        notes,
        history,
    }
}

impl Env {
    /// The real record, save window, and modules. Reads nothing yet.
    fn live() -> Self {
        // Tests and screenshots never look at the modules of the computer they run on.
        #[cfg(any(test, feature = "test-support"))]
        let folder = None;
        #[cfg(not(any(test, feature = "test-support")))]
        let folder = dutchman_launcher::modules_folder();
        let (takes_folder, write_folder) = (folder.clone(), folder.clone());
        Self {
            folder,
            scan: Arc::new(live_scan),
            stamp: Arc::new(live_stamp),
            takes: Arc::new(move |module| live_takes(takes_folder.as_deref(), module)),
            pick: Arc::new(live_pick),
            write: Arc::new(move |job, cancel| live_write(write_folder.as_deref(), job, cancel)),
            reveal: Arc::new(crate::platform::reveal),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The state

/// What the person chose, kept while the windows and the questions are up.
#[derive(Clone, Debug)]
struct Plan {
    /// The designs to write, in the order of the list.
    designs: Vec<PathBuf>,
    /// Assemblies the module doesn't take. They are left out, and the result says so.
    left: Vec<PathBuf>,
    /// Every design in the list, chosen or not: none of them is ever the file to write.
    listed: Vec<PathBuf>,
    writer: Writer,
    /// The module's name for people. Its plain name until the module was asked.
    display: String,
    /// What the files of several designs end in, without the dot.
    extension: String,
    locale: Locale,
}

impl Plan {
    /// Whether this is more than one design, those left out included.
    fn many(&self) -> bool {
        self.designs.len() + self.left.len() > 1
    }
}

/// Where the chosen file stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Free,
    Taken,
    /// It is the design itself.
    TheDesign,
    /// It is another design in the list.
    ListedDesign,
}

/// A design, and the file it is to be written to.
#[derive(Clone, Debug)]
struct Placed {
    design: PathBuf,
    output: PathBuf,
    place: Place,
}

/// How the write of one design ended.
#[derive(Clone, Debug)]
enum Ended {
    Wrote(Box<Wrote>),
    Failed {
        output: PathBuf,
        detail: String,
    },
    Canceled(PathBuf),
    /// A file was there, and the person kept it.
    Kept(PathBuf),
    /// It is an assembly, and the module doesn't take one.
    Assembly,
    TheDesign,
    /// The file chosen is another design in the list.
    ListedDesign(PathBuf),
    /// The module could not be asked what it takes.
    NotStarted(String),
    Stopped,
}

/// What the person has opened and pressed in one result.
#[derive(Clone, Debug)]
struct View {
    only_unmapped: bool,
    shown: usize,
    /// Where the report was saved.
    saved: Option<PathBuf>,
    /// What the last button came to, and whether that is a failure.
    said: Option<(String, bool)>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            only_unmapped: false,
            shown: STEPS_SHOWN,
            saved: None,
            said: None,
        }
    }
}

#[derive(Clone, Debug)]
struct Finished {
    design: PathBuf,
    ended: Ended,
    view: View,
}

impl Finished {
    fn new(design: PathBuf, ended: Ended) -> Self {
        Self {
            design,
            ended,
            view: View::default(),
        }
    }
}

/// Writes under way, one after the other.
struct Writing {
    display: String,
    jobs: Vec<Job>,
    /// Which of `jobs` the module is on.
    at: usize,
    done: Vec<Finished>,
    /// When it began the one it is on.
    started: Instant,
    cancel: Arc<AtomicBool>,
    canceling: bool,
}

impl Writing {
    /// Whether there is more than one design in this run.
    fn many(&self) -> bool {
        self.total() > 1
    }

    fn total(&self) -> usize {
        self.jobs.len().saturating_sub(self.at) + self.done.len()
    }
}

struct Results {
    /// The module's name for people.
    display: String,
    /// When it ended. What was opened in an earlier result is not open in this one.
    ended: SystemTime,
    rows: Vec<Finished>,
}

enum Stage {
    Idle,
    /// The module is asked what it takes.
    Looking(Plan),
    /// Some of the designs are assemblies and the module takes none. Nothing goes on until the
    /// person says so.
    Leaving(Plan),
    /// The save window is open.
    Picking(Plan),
    /// Files are there. Nothing is written until the person says so.
    Asking(Plan, Vec<Placed>),
    Writing(Writing),
    Result(Results),
}

enum Done {
    Scanned(Scan),
    Took(Result<Takes, String>),
    Picked(Option<Vec<Placed>>),
    /// One design ended.
    Written(Result<Wrote, String>),
    /// The work on one design, or before the writes, stopped without an answer.
    Stopped,
}

/// An answer to one of the two questions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// Nothing is written.
    Cancel,
    /// The files that are there stay, and the other designs are written.
    Keep,
    /// Go on: replace the files, or leave the assemblies out.
    Yes,
}

/// Gives the keyboard focus back to the button that started a module's work. The button is off
/// while the module works, so the focus is lost, unless the person put it somewhere else.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GiveBack {
    /// The button had the focus when it was pressed.
    keyboard: bool,
    /// How many more drawings may give it back.
    left: u8,
}

impl GiveBack {
    /// The button was pressed. `focused` says that it had the focus.
    pub(crate) fn pressed(&mut self, focused: bool) {
        self.keyboard = focused;
        self.left = 0;
    }

    /// The work that the button started ended.
    pub(crate) fn ended(&mut self) {
        // In the first drawing after it, the button that stops can still have the focus.
        self.left = if std::mem::take(&mut self.keyboard) {
            2
        } else {
            0
        };
    }

    /// Whether the button gets the focus in this drawing. Call it only while the button is on.
    pub(crate) fn due(&mut self, ctx: &egui::Context) -> bool {
        if self.left == 0 {
            return false;
        }
        self.left = self.left.saturating_sub(1);
        if ctx.memory(|memory| memory.focused().is_none()) {
            self.left = 0;
            return true;
        }
        if self.left > 0 {
            ctx.request_repaint();
        }
        false
    }
}

pub(crate) struct Panel {
    env: Arc<Env>,
    /// The modules that write, once looked for.
    writers: Option<Vec<Writer>>,
    /// Modules of ours that may write, but the record does not say.
    unknown: Vec<String>,
    /// What each module said it takes, since the record last changed.
    takes: BTreeMap<String, Takes>,
    scanning: bool,
    stamp: Option<Stamp>,
    /// The designs in the list the person doesn't want written.
    skipped: BTreeSet<PathBuf>,
    /// The designs the card was last drawn for.
    listed: Vec<PathBuf>,
    module: Option<String>,
    extension: Option<String>,
    stage: Stage,
    focus_pending: bool,
    /// Give the focus back to the button that writes: its question or result is gone.
    restore: bool,
    /// Gives the focus back after a write that was started with the keyboard.
    give_back: GiveBack,
    sender: Sender<Done>,
    receiver: Receiver<Done>,
}

impl Drop for Panel {
    /// Closing the app while the module works stops it, and waits a moment for that, so it is
    /// not left running with nobody to keep or throw away what it writes.
    fn drop(&mut self) {
        let Stage::Writing(writing) = &self.stage else {
            return;
        };
        writing.cancel.store(true, Ordering::Relaxed);
        let mut left = writing.jobs.len().saturating_sub(writing.at);
        let until = Instant::now() + Duration::from_secs(2);
        while left > 0 && Instant::now() < until {
            if let Ok(Done::Written(_) | Done::Stopped) =
                self.receiver.recv_timeout(Duration::from_millis(50))
            {
                left -= 1;
            }
        }
    }
}

impl Default for Panel {
    fn default() -> Self {
        Self::new(Env::live())
    }
}

/// A design that `module write` can read: one file in a format that holds geometry. Folders,
/// ZIPs, links, drawings, and boards that need a module are not offered.
pub(crate) fn writable_design(path: &Path) -> bool {
    Format::from_path(path).is_some_and(|format| {
        format.reads_geometry() && !format.is_drawing() && !format.needs_module()
    }) && path.is_file()
}

/// Whether `path` is an assembly by its type alone. Other types can hold one too, which only
/// reading the file tells; the write then refuses it before it hands anything to the module.
fn is_assembly(path: &Path) -> bool {
    Format::from_path(path).is_some_and(Format::is_assembly)
}

/// `path`, with the first extension the module writes when the person typed none.
fn with_extension(path: PathBuf, writes: &[String]) -> PathBuf {
    match writes.first() {
        Some(first) if path.extension().is_none() => path.with_extension(first),
        _ => path,
    }
}

pub(crate) fn short(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect()
}

pub(crate) fn file_name(path: &Path) -> String {
    short(
        &path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy(),
    )
}

/// `text` without control characters, whole: for text the person copies.
fn whole(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

/// `text` as the window shows it: without control characters and cut short, with a mark where
/// it was cut.
fn cut(text: &str) -> String {
    let mut shown = tidy(text);
    if shown.len() < whole(text).len() {
        shown.push('\u{2026}');
    }
    shown
}

/// How a text is put into a line: [`cut`] for the window, [`whole`] for a copy.
type Words = fn(&str) -> String;

fn shown_path(path: &Path) -> String {
    cut(&path.display().to_string())
}

/// The file the person chose for the one design.
fn place_one(chosen: PathBuf, plan: &Plan) -> Vec<Placed> {
    let output = with_extension(chosen, &plan.writer.writes);
    plan.designs
        .iter()
        .take(1)
        .map(|design| Placed {
            design: design.clone(),
            place: if safe_output::same_file(design, &output) {
                Place::TheDesign
            } else if plan
                .listed
                .iter()
                .any(|listed| safe_output::same_file(listed, &output))
            {
                Place::ListedDesign
            } else if safe_output::present(&output) {
                Place::Taken
            } else {
                Place::Free
            },
            output: output.clone(),
        })
        .collect()
}

/// A file in `folder` for each design, with the design's name. Two designs with one name get
/// two files, and no file is ever one of the designs.
fn place_many(folder: &Path, plan: &Plan) -> Vec<Placed> {
    let mut used = BTreeSet::new();
    let mut placed = Vec::new();
    for design in &plan.designs {
        let mut name = design.file_stem().unwrap_or_default().to_os_string();
        name.push(".");
        name.push(&plan.extension);
        let output = safe_output::next_free(&folder.join(name), &|path| {
            used.contains(&safe_output::portable_path_key(path))
                || plan
                    .listed
                    .iter()
                    .chain(&plan.designs)
                    .any(|listed| safe_output::same_file(listed, path))
        });
        used.insert(safe_output::portable_path_key(&output));
        placed.push(Placed {
            design: design.clone(),
            place: if safe_output::present(&output) {
                Place::Taken
            } else {
                Place::Free
            },
            output,
        });
    }
    placed
}

/// Where the report of the file `output` goes: beside it, with a name that tells both.
fn report_path(output: &Path) -> PathBuf {
    let mut name = output.file_name().unwrap_or_default().to_os_string();
    name.push(".module-write.json");
    output.with_file_name(name)
}

/// Saves the module's report beside the file it wrote. Never replaces a file: a name that is
/// taken gets a number.
fn save_report(wrote: &Wrote) -> Result<PathBuf, String> {
    let mut text =
        serde_json::to_string_pretty(&wrote.report).map_err(|error| error.to_string())?;
    text.push('\n');
    safe_output::write_new(&report_path(&wrote.output), text.as_bytes(), false)
        .map_err(|error| error.to_string())
}

impl Panel {
    pub(crate) fn new(env: Env) -> Self {
        let (sender, receiver) = channel();
        Self {
            env: Arc::new(env),
            writers: None,
            unknown: Vec::new(),
            takes: BTreeMap::new(),
            scanning: false,
            stamp: None,
            skipped: BTreeSet::new(),
            listed: Vec::new(),
            module: None,
            extension: None,
            stage: Stage::Idle,
            focus_pending: false,
            restore: false,
            give_back: GiveBack::default(),
            sender,
            receiver,
        }
    }

    /// Something is running.
    #[cfg(test)]
    pub(crate) fn busy(&self) -> bool {
        self.scanning
            || matches!(
                self.stage,
                Stage::Looking(_) | Stage::Picking(_) | Stage::Writing(_)
            )
    }

    /// Looks at the record of what is installed, on a background thread, the first time and
    /// whenever the record changed. Starts no module.
    fn tick(&mut self, ctx: &egui::Context) {
        let Some(folder) = self.env.folder.clone() else {
            self.writers.get_or_insert_with(Vec::new);
            return;
        };
        let stamp = (self.env.stamp)(&folder);
        if self.scanning || (self.writers.is_some() && stamp == self.stamp) {
            return;
        }
        self.scanning = true;
        self.stamp = stamp;
        let (env, sender, ctx) = (Arc::clone(&self.env), self.sender.clone(), ctx.clone());
        std::thread::spawn(move || {
            let found =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (env.scan)(&folder)))
                    .unwrap_or_default();
            sender.send(Done::Scanned(found)).ok();
            ctx.request_repaint();
        });
    }

    /// Takes in what finished work sent back.
    pub(crate) fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(done) = self.receiver.try_recv() {
            self.apply(done, ctx);
        }
    }

    fn apply(&mut self, done: Done, ctx: &egui::Context) {
        match done {
            Done::Scanned(found) => {
                self.scanning = false;
                self.writers = Some(found.writers);
                self.unknown = found.unknown;
                self.takes.clear();
            }
            Done::Took(result) => {
                if !matches!(self.stage, Stage::Looking(_)) {
                    return;
                }
                let Stage::Looking(plan) = std::mem::replace(&mut self.stage, Stage::Idle) else {
                    return;
                };
                self.took(plan, result, ctx);
            }
            Done::Picked(chosen) => {
                if !matches!(self.stage, Stage::Picking(_)) {
                    return;
                }
                let Stage::Picking(plan) = std::mem::replace(&mut self.stage, Stage::Idle) else {
                    return;
                };
                match chosen {
                    None => self.restore = true,
                    Some(placed) if placed.iter().any(|one| one.place == Place::Taken) => {
                        self.focus_pending = true;
                        self.stage = Stage::Asking(plan, placed);
                    }
                    Some(placed) => self.start(plan, placed, false, ctx),
                }
            }
            // What the write returned is what happened, whatever was pressed meanwhile.
            Done::Written(result) => self.ended(Some(result)),
            Done::Stopped => match &self.stage {
                Stage::Looking(plan) | Stage::Picking(plan) => {
                    let design = plan.designs.first().cloned().unwrap_or_default();
                    let display = plan.display.clone();
                    self.finish(display, vec![Finished::new(design, Ended::Stopped)]);
                }
                Stage::Writing(_) => self.ended(None),
                _ => {}
            },
        }
    }

    /// The module said what it takes (or could not). Assemblies are sorted out here, before the
    /// save window and before the module is given anything.
    fn took(&mut self, mut plan: Plan, result: Result<Takes, String>, ctx: &egui::Context) {
        let takes = match result {
            Ok(takes) => takes,
            Err(detail) => {
                let design = plan.designs.first().cloned().unwrap_or_default();
                let row = Finished::new(design, Ended::NotStarted(detail));
                self.finish(plan.display, vec![row]);
                return;
            }
        };
        plan.display = takes.display.clone();
        if !takes.assemblies {
            let (left, designs): (Vec<PathBuf>, Vec<PathBuf>) = std::mem::take(&mut plan.designs)
                .into_iter()
                .partition(|design| is_assembly(design));
            plan.left = left;
            plan.designs = designs;
        }
        self.takes.insert(plan.writer.name.clone(), takes);
        if plan.left.is_empty() {
            self.pick(plan, ctx);
        } else if plan.designs.is_empty() {
            self.start(plan, Vec::new(), false, ctx);
        } else {
            self.focus_pending = true;
            self.stage = Stage::Leaving(plan);
        }
    }

    /// One design ended: with an answer, or with none when the work on it stopped.
    fn ended(&mut self, result: Option<Result<Wrote, String>>) {
        let Stage::Writing(writing) = &mut self.stage else {
            return;
        };
        let Some(job) = writing.jobs.get(writing.at) else {
            return;
        };
        let output = job.output.clone();
        let ended = match result {
            Some(Ok(wrote)) => Ended::Wrote(Box::new(wrote)),
            Some(Err(message)) if message == WRITE_CANCELED => Ended::Canceled(output),
            Some(Err(message)) if message.starts_with(modules::ASSEMBLY_REFUSED) => Ended::Assembly,
            Some(Err(detail)) => Ended::Failed { output, detail },
            None => Ended::Stopped,
        };
        writing.done.push(Finished::new(job.design.clone(), ended));
        writing.at += 1;
        writing.started = Instant::now();
        if writing.at >= writing.jobs.len() {
            let (display, rows) = (writing.display.clone(), std::mem::take(&mut writing.done));
            self.finish(display, rows);
        }
    }

    fn finish(&mut self, display: String, rows: Vec<Finished>) {
        self.give_back.ended();
        self.stage = Stage::Result(Results {
            display,
            ended: SystemTime::now(),
            rows,
        });
    }

    /// Asks the module `module` what it takes, then opens the save window for `designs`. The
    /// files of several designs end in `extension` (the first one the module writes when none is
    /// given). Does nothing while work is under way, with no design, or when the module is not
    /// one that writes.
    pub(crate) fn begin(
        &mut self,
        designs: Vec<PathBuf>,
        module: &str,
        extension: Option<&str>,
        locale: Locale,
        ctx: &egui::Context,
    ) -> bool {
        if designs.is_empty() || !matches!(self.stage, Stage::Idle | Stage::Result(_)) {
            return false;
        }
        let Some(writer) = self
            .writers
            .iter()
            .flatten()
            .find(|writer| writer.name == module)
            .cloned()
        else {
            return false;
        };
        let Some(extension) = extension
            .filter(|wanted| writer.writes.iter().any(|ext| ext == wanted))
            .map(str::to_owned)
            .or_else(|| writer.writes.first().cloned())
        else {
            return false;
        };
        let name = writer.name.clone();
        self.stage = Stage::Looking(Plan {
            designs,
            left: Vec::new(),
            listed: self.listed.clone(),
            display: writer.name.clone(),
            writer,
            extension,
            locale,
        });
        let (env, sender, ctx) = (Arc::clone(&self.env), self.sender.clone(), ctx.clone());
        std::thread::spawn(move || {
            let done =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (env.takes)(&name)))
                    .map_or(Done::Stopped, Done::Took);
            sender.send(done).ok();
            ctx.request_repaint();
        });
        true
    }

    /// Opens the window that asks for the file, or for the folder when there are several.
    fn pick(&mut self, plan: Plan, ctx: &egui::Context) {
        let Some(first) = plan.designs.first() else {
            return;
        };
        let folder = plan.designs.len() > 1;
        let title = if folder {
            i18n::format(
                plan.locale,
                Text::ModuleWriteDialogTitleMany,
                &[("count", &plan.designs.len().to_string())],
            )
        } else {
            i18n::format(
                plan.locale,
                Text::ModuleWriteDialogTitle,
                &[("design", &file_name(first))],
            )
        };
        let ask = Ask {
            design: first.clone(),
            writes: plan.writer.writes.clone(),
            module: plan.writer.name.clone(),
            title,
            folder,
        };
        self.stage = Stage::Picking(plan.clone());
        let (env, sender, ctx) = (Arc::clone(&self.env), self.sender.clone(), ctx.clone());
        std::thread::spawn(move || {
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let chosen = (env.pick)(&ask)?;
                Some(if folder {
                    place_many(&chosen, &plan)
                } else {
                    place_one(chosen, &plan)
                })
            }))
            .map_or(Done::Stopped, Done::Picked);
            sender.send(done).ok();
            ctx.request_repaint();
        });
    }

    /// The answer to the question that is up. Without a question it is ignored.
    pub(crate) fn answer(&mut self, answer: Answer, ctx: &egui::Context) {
        if !matches!(self.stage, Stage::Leaving(_) | Stage::Asking(..)) {
            return;
        }
        match std::mem::replace(&mut self.stage, Stage::Idle) {
            Stage::Leaving(plan) if answer == Answer::Yes => self.pick(plan, ctx),
            Stage::Asking(plan, placed) if answer == Answer::Yes => {
                self.start(plan, placed, true, ctx);
            }
            // Keeping the only file there is means there is nothing to write.
            Stage::Asking(plan, placed) if answer == Answer::Keep && plan.many() => {
                self.start(plan, placed, false, ctx);
            }
            _ => self.restore = true,
        }
    }

    /// Asks the module to stop. The file it is on is not kept, and those that are finished stay.
    pub(crate) fn cancel(&mut self) {
        if let Stage::Writing(writing) = &mut self.stage {
            writing.cancel.store(true, Ordering::Relaxed);
            writing.canceling = true;
        }
    }

    /// Writes the designs one after the other. Files that are there are replaced only with
    /// `replace`, and are kept otherwise.
    fn start(&mut self, plan: Plan, placed: Vec<Placed>, replace: bool, ctx: &egui::Context) {
        let mut done: Vec<Finished> = plan
            .left
            .into_iter()
            .map(|design| Finished::new(design, Ended::Assembly))
            .collect();
        let mut jobs = Vec::new();
        for one in placed {
            match one.place {
                Place::TheDesign => done.push(Finished::new(one.design, Ended::TheDesign)),
                Place::ListedDesign => {
                    done.push(Finished::new(one.design, Ended::ListedDesign(one.output)));
                }
                Place::Taken if !replace => {
                    done.push(Finished::new(one.design, Ended::Kept(one.output)));
                }
                place => jobs.push(Job {
                    design: one.design,
                    module: plan.writer.name.clone(),
                    output: one.output,
                    replace: place == Place::Taken,
                }),
            }
        }
        if jobs.is_empty() {
            self.finish(plan.display, done);
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.stage = Stage::Writing(Writing {
            display: plan.display,
            jobs: jobs.clone(),
            at: 0,
            done,
            started: Instant::now(),
            cancel: Arc::clone(&cancel),
            canceling: false,
        });
        let (env, sender, ctx) = (Arc::clone(&self.env), self.sender.clone(), ctx.clone());
        std::thread::spawn(move || {
            // A design that fails does not keep the next one from being written.
            for job in jobs {
                let done = if cancel.load(Ordering::Relaxed) {
                    Done::Written(Err(WRITE_CANCELED.to_owned()))
                } else {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        (env.write)(&job, &cancel)
                    }))
                    .map_or(Done::Stopped, Done::Written)
                };
                sender.send(done).ok();
                ctx.request_repaint();
            }
        });
    }

    /// Does what was pressed in the result.
    fn act(&mut self, action: Action, locale: Locale, ctx: &egui::Context) {
        let (index, what) = match action {
            Action::Close => {
                self.stage = Stage::Idle;
                self.restore = true;
                return;
            }
            Action::On(index, what) => (index, what),
        };
        let reveal = Arc::clone(&self.env.reveal);
        let Stage::Result(results) = &mut self.stage else {
            return;
        };
        let Some(row) = results.rows.get_mut(index) else {
            return;
        };
        let Ended::Wrote(wrote) = &row.ended else {
            return;
        };
        row.view.said = match what {
            What::Show => reveal(&wrote.output).err().map(|detail| {
                let text = i18n::format(
                    locale,
                    Text::ModuleWriteShowFailed,
                    &[("detail", &cut(&detail))],
                );
                (text, true)
            }),
            What::Copy => {
                ctx.copy_text(list_text(
                    locale,
                    &results.display,
                    wrote,
                    row.view.only_unmapped,
                ));
                Some((
                    i18n::text(locale, Text::ModuleWriteCopied).to_owned(),
                    false,
                ))
            }
            What::Report => {
                // A second press doesn't make a second copy while the first is still there.
                let there = row.view.saved.clone().filter(|path| path.is_file());
                Some(match there.map_or_else(|| save_report(wrote), Ok) {
                    Ok(path) => {
                        let text = i18n::format(
                            locale,
                            Text::ModuleWriteReportSaved,
                            &[("path", &shown_path(&path))],
                        );
                        row.view.saved = Some(path);
                        (text, false)
                    }
                    Err(detail) => (
                        i18n::format(
                            locale,
                            Text::ModuleWriteReportFailed,
                            &[("detail", &cut(&detail))],
                        ),
                        true,
                    ),
                })
            }
        };
    }

    // -----------------------------------------------------------------------------------------
    // Drawing

    /// The card for `designs`, the designs picked in the window. Draws nothing when no module
    /// that writes is installed (or none of the designs can be handed to one), unless a write
    /// is under way or has just ended.
    pub(crate) fn ui(&mut self, ui: &mut egui::Ui, locale: Locale, designs: &[PathBuf]) {
        let ctx = ui.ctx().clone();
        self.receive(&ctx);
        let candidates: Vec<PathBuf> = designs
            .iter()
            .filter(|path| writable_design(path))
            .cloned()
            .collect();
        let idle = matches!(self.stage, Stage::Idle);
        if !candidates.is_empty() || !idle {
            self.tick(&ctx);
        }
        let writers = self.writers.clone().unwrap_or_default();
        let can_choose = !candidates.is_empty() && !writers.is_empty();
        if !can_choose && idle {
            self.restore = false;
            self.give_back = GiveBack::default();
            // A module whose record does not say what it writes: say so quietly, once.
            if !candidates.is_empty() && !self.unknown.is_empty() {
                let list = self
                    .unknown
                    .iter()
                    .map(|name| short(name))
                    .collect::<Vec<_>>()
                    .join(", ");
                ui.add_space(theme::SPACE_2);
                ui.weak(i18n::format(
                    locale,
                    Text::ModuleWriteUnknown,
                    &[("list", &list)],
                ));
            }
            return;
        }
        self.skipped.retain(|path| candidates.contains(path));
        let mut module = self
            .module
            .clone()
            .filter(|chosen| writers.iter().any(|writer| writer.name == *chosen))
            .or_else(|| writers.first().map(|writer| writer.name.clone()));
        let free = matches!(self.stage, Stage::Idle | Stage::Result(_));
        let due = free && self.give_back.due(&ctx);
        let restore = free && std::mem::take(&mut self.restore) || due;
        let mut pressed = None;
        let mut stop = false;
        let mut action = None;
        ui.add_space(theme::SPACE_2);
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            if can_choose {
                pressed = self.offer_ui(
                    ui,
                    locale,
                    &candidates,
                    &writers,
                    &mut module,
                    free,
                    restore,
                );
            }
            match &mut self.stage {
                Stage::Looking(plan) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        live(ui.label(i18n::format(
                            locale,
                            Text::ModuleWriteLooking,
                            &[("name", &short(&plan.display))],
                        )));
                    });
                }
                Stage::Picking(plan) => {
                    live(ui.label(i18n::text(
                        locale,
                        if plan.designs.len() > 1 {
                            Text::ModuleWriteChoosingMany
                        } else {
                            Text::ModuleWriteChoosing
                        },
                    )));
                }
                Stage::Writing(writing) => stop = working_ui(ui, locale, writing),
                Stage::Result(results) => action = result_ui(ui, locale, results),
                Stage::Idle | Stage::Leaving(_) | Stage::Asking(..) => {}
            }
        });
        self.module = module.clone();
        self.listed = candidates;
        let focus = matches!(self.stage, Stage::Leaving(_) | Stage::Asking(..))
            && std::mem::take(&mut self.focus_pending);
        let answer = match &self.stage {
            Stage::Leaving(plan) => leave_ui(&ctx, locale, plan, focus),
            Stage::Asking(plan, placed) => ask_ui(&ctx, locale, plan, placed, focus),
            _ => None,
        };
        if let Some(answer) = answer {
            self.answer(answer, &ctx);
        }
        if let (Some(designs), Some(module)) = (pressed, module) {
            let extension = self.extension.clone();
            self.begin(designs, &module, extension.as_deref(), locale, &ctx);
        }
        if stop {
            self.cancel();
        }
        if let Some(action) = action {
            self.act(action, locale, &ctx);
        }
    }

    /// The designs, the module, and the button. Returns the designs to write when it is pressed.
    #[allow(clippy::too_many_arguments)]
    fn offer_ui(
        &mut self,
        ui: &mut egui::Ui,
        locale: Locale,
        candidates: &[PathBuf],
        writers: &[Writer],
        module: &mut Option<String>,
        free: bool,
        focus: bool,
    ) -> Option<Vec<PathBuf>> {
        let many = candidates.len() > 1;
        ui.strong(i18n::text(locale, Text::ModuleWriteHeading));
        ui.label(i18n::text(
            locale,
            if many {
                Text::ModuleWriteExplainMany
            } else {
                Text::ModuleWriteExplain
            },
        ));
        ui.add_enabled_ui(free, |ui| {
            if many {
                designs_ui(ui, locale, candidates, &mut self.skipped);
            } else if let Some(only) = candidates.first() {
                choice(
                    ui,
                    locale,
                    Text::ModuleWriteDesignLabel,
                    "module-write-design",
                    &mut only.clone(),
                    &[(only.clone(), file_name(only))],
                );
            }
            if let Some(chosen) = module {
                let names: Vec<(String, String)> = writers
                    .iter()
                    .map(|writer| {
                        let text = i18n::format(
                            locale,
                            Text::ModuleWriteOption,
                            &[
                                ("name", &short(&writer.name)),
                                ("list", &dotted(&writer.writes)),
                            ],
                        );
                        (writer.name.clone(), text)
                    })
                    .collect();
                choice(
                    ui,
                    locale,
                    Text::ModuleWriteModuleLabel,
                    "module-write-module",
                    chosen,
                    &names,
                );
            }
        });
        let module = module.as_deref()?;
        let writer = writers.iter().find(|writer| writer.name == module)?;
        let chosen: Vec<PathBuf> = candidates
            .iter()
            .filter(|path| !many || !self.skipped.contains(*path))
            .cloned()
            .collect();
        // One design gets its name, and so its type, in the save window.
        if chosen.len() > 1 && writer.writes.len() > 1 {
            let mut extension = self
                .extension
                .clone()
                .filter(|wanted| writer.writes.contains(wanted))
                .or_else(|| writer.writes.first().cloned())?;
            let items: Vec<(String, String)> = writer
                .writes
                .iter()
                .map(|ext| (ext.clone(), format!(".{ext}")))
                .collect();
            ui.add_enabled_ui(free, |ui| {
                choice(
                    ui,
                    locale,
                    Text::ModuleWriteTypeLabel,
                    "module-write-type",
                    &mut extension,
                    &items,
                );
            });
            self.extension = Some(extension);
        }
        self.assemblies_ui(ui, locale, &chosen, module);
        let (pressed, focused) = write_button(ui, locale, &chosen, module, free, focus);
        if pressed {
            self.give_back.pressed(focused);
        }
        pressed.then_some(chosen)
    }

    /// The line about the assemblies among the chosen designs: what the module said about them,
    /// or that we ask it.
    fn assemblies_ui(&self, ui: &mut egui::Ui, locale: Locale, chosen: &[PathBuf], module: &str) {
        let names: Vec<String> = chosen
            .iter()
            .filter(|path| is_assembly(path))
            .map(|path| file_name(path))
            .collect();
        if names.is_empty() {
            return;
        }
        let mut list = names
            .iter()
            .take(LISTED)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        if names.len() > LISTED {
            list.push(' ');
            list.push_str(&more_text(locale, names.len() - LISTED));
        }
        let (text, name) = match self.takes.get(module) {
            None => (Text::ModuleWriteAssemblyNote, module),
            Some(takes) if takes.assemblies => (Text::ModuleWriteAssemblyTaken, &*takes.display),
            Some(takes) => (Text::ModuleWriteAssemblyRefused, &*takes.display),
        };
        ui.label(i18n::format(
            locale,
            text,
            &[("list", &list), ("name", &short(name))],
        ));
    }
}

/// `.wpc, .wpx`.
fn dotted(extensions: &[String]) -> String {
    extensions
        .iter()
        .map(|ext| format!(".{ext}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Gives a control the words a screen reader says for it.
fn named(response: &egui::Response, words: &str) {
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_label(words));
}

/// A row with a label and a drop-down of `items` (value, text). Changes `chosen`.
pub(crate) fn choice<T: Clone + PartialEq>(
    ui: &mut egui::Ui,
    locale: Locale,
    label: Text,
    id: &str,
    chosen: &mut T,
    items: &[(T, String)],
) {
    let words = i18n::text(locale, label);
    let current = items
        .iter()
        .find(|(value, _)| value == chosen)
        .map(|(_, text)| text.clone())
        .unwrap_or_default();
    theme::control_row(ui, |ui| {
        ui.label(words);
        let combo = egui::ComboBox::from_id_salt(id)
            .selected_text(current)
            .show_ui(ui, |ui| {
                for (value, text) in items {
                    ui.selectable_value(chosen, value.clone(), text.as_str());
                }
            });
        combo
            .response
            .ctx
            .accesskit_node_builder(combo.response.id, |node| {
                node.set_label(words);
            });
    });
}

/// A checkbox for each design, and the buttons that choose all or none.
fn designs_ui(
    ui: &mut egui::Ui,
    locale: Locale,
    candidates: &[PathBuf],
    skipped: &mut BTreeSet<PathBuf>,
) {
    let chosen = candidates.len().saturating_sub(skipped.len());
    ui.label(i18n::format(
        locale,
        Text::ModuleWriteDesignsLabel,
        &[
            ("chosen", &chosen.to_string()),
            ("total", &candidates.len().to_string()),
        ],
    ));
    theme::control_row(ui, |ui| {
        if ui
            .button(i18n::text(locale, Text::ModuleWriteChooseAll))
            .clicked()
        {
            skipped.clear();
        }
        if ui
            .button(i18n::text(locale, Text::ModuleWriteChooseNone))
            .clicked()
        {
            skipped.extend(candidates.iter().cloned());
        }
    });
    let mut names: BTreeMap<String, usize> = BTreeMap::new();
    for path in candidates {
        *names.entry(file_name(path)).or_default() += 1;
    }
    egui::ScrollArea::vertical()
        .id_salt("module-write-designs")
        .max_height(180.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for path in candidates {
                let name = file_name(path);
                // Two designs with one name are told apart by their folders.
                let words = if names.get(&name).is_some_and(|count| *count > 1) {
                    shown_path(path)
                } else {
                    name
                };
                let mut wanted = !skipped.contains(path);
                if ui
                    .checkbox(&mut wanted, words)
                    .on_hover_text(shown_path(path))
                    .changed()
                {
                    if wanted {
                        skipped.remove(path);
                    } else {
                        skipped.insert(path.clone());
                    }
                }
            }
        });
}

/// The button that writes. Returns whether it was pressed, and whether it had the focus.
fn write_button(
    ui: &mut egui::Ui,
    locale: Locale,
    chosen: &[PathBuf],
    module: &str,
    free: bool,
    focus: bool,
) -> (bool, bool) {
    let name = short(module);
    let count = chosen.len().to_string();
    let (label, words) = match chosen {
        [only] => (
            i18n::format(locale, Text::ModuleWriteButton, &[("name", &name)]),
            i18n::format(
                locale,
                Text::ModuleWriteButtonAccessible,
                &[("design", &file_name(only)), ("name", &name)],
            ),
        ),
        _ => (
            i18n::format(
                locale,
                Text::ModuleWriteButtonMany,
                &[("count", &count), ("name", &name)],
            ),
            i18n::format(
                locale,
                Text::ModuleWriteButtonManyAccessible,
                &[("count", &count), ("name", &name)],
            ),
        ),
    };
    let enabled = free && !chosen.is_empty();
    let response = ui.add_enabled(enabled, egui::Button::new(label));
    named(&response, &words);
    if focus && enabled {
        response.request_focus();
    }
    if enabled {
        let focused = response.has_focus();
        return (response.on_hover_text(words).clicked(), focused);
    }
    let why = if chosen.is_empty() {
        // Said in the window too: a button that is off can't be reached with the keyboard.
        ui.label(i18n::text(locale, Text::ModuleWriteNoneChosen));
        Text::ModuleWriteNoneChosen
    } else {
        Text::ModulesWaitBusy
    };
    response.on_disabled_hover_text(i18n::text(locale, why));
    (false, false)
}

/// The lines while the module works, and the button that stops it. Returns true when that is
/// pressed.
fn working_ui(ui: &mut egui::Ui, locale: Locale, writing: &Writing) -> bool {
    ui.ctx().request_repaint_after(Duration::from_millis(500));
    let many = writing.many();
    let path = writing
        .jobs
        .get(writing.at)
        .map(|job| shown_path(&job.output))
        .unwrap_or_default();
    if many {
        for row in &writing.done {
            ui.label(row_text(locale, row));
        }
        live(ui.label(i18n::format(
            locale,
            Text::ModuleWriteProgress,
            &[
                ("number", &(writing.done.len() + 1).to_string()),
                ("total", &writing.total().to_string()),
            ],
        )));
    }
    let mut stop = false;
    ui.horizontal_wrapped(|ui| {
        ui.spinner();
        // Not a live region: the seconds change all the time and a reader would say each one.
        ui.label(i18n::format(
            locale,
            Text::ModuleWriteWorking,
            &[
                ("path", &path),
                ("name", &short(&writing.display)),
                ("seconds", &writing.started.elapsed().as_secs().to_string()),
            ],
        ));
    });
    if writing.canceling {
        live(ui.label(i18n::text(
            locale,
            if many {
                Text::ModuleWriteStoppingMany
            } else {
                Text::ModuleWriteStopping
            },
        )));
    } else {
        let (label, words) = if many {
            (
                Text::ModuleWriteStop,
                i18n::text(locale, Text::ModuleWriteStopAccessible).to_owned(),
            )
        } else {
            (
                Text::ModuleWriteCancel,
                i18n::format(
                    locale,
                    Text::ModuleWriteCancelAccessible,
                    &[("path", &path)],
                ),
            )
        };
        let response = ui.button(i18n::text(locale, label));
        named(&response, &words);
        stop = response.clicked();
    }
    stop
}

/// What was pressed in a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Close,
    /// Something about the row with this number.
    On(usize, What),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Show,
    Copy,
    Report,
}

/// How a file that was written came out, in a few words. What is missing from it is said here, so
/// a closed row never looks complete when it isn't.
fn written_state(locale: Locale, written: &Written) -> String {
    let missing = unmapped(written);
    let mut state = if missing == 0 {
        i18n::text(locale, Text::ModuleWriteRowWrote).to_owned()
    } else {
        i18n::format(
            locale,
            Text::ModuleWriteRowUnmapped,
            &[("count", &missing.to_string())],
        )
    };
    // With steps that are not mapped, this is no news.
    if missing == 0 && !written.steps.is_empty() && written.history != Kept::All {
        state = i18n::format(locale, Text::ModuleWriteRowHistory, &[("state", &state)]);
    }
    let losses = written
        .notes
        .iter()
        .filter(|note| note.severity != Severity::Info)
        .count();
    if losses > 0 {
        state = i18n::format(
            locale,
            Text::ModuleWriteRowLosses,
            &[("state", &state), ("count", &losses.to_string())],
        );
    }
    state
}

/// One design of several and how it ended, in one line. The words say it, never a color alone.
fn row_text(locale: Locale, row: &Finished) -> String {
    let t = |text: Text| i18n::text(locale, text).to_owned();
    let state = match &row.ended {
        Ended::Wrote(wrote) => written_state(locale, &wrote.written),
        Ended::Kept(_) => t(Text::ModuleWriteRowKept),
        Ended::Canceled(_) => t(Text::ModuleWriteRowCanceled),
        Ended::Failed { .. }
        | Ended::Assembly
        | Ended::TheDesign
        | Ended::ListedDesign(_)
        | Ended::NotStarted(_)
        | Ended::Stopped => t(Text::ModuleWriteRowFailed),
    };
    i18n::format(
        locale,
        Text::ModuleWriteRow,
        &[("design", &file_name(&row.design)), ("state", &state)],
    )
}

/// Why nothing was written, and whether that is a failure. `None` for a file that was written.
fn not_written_text(locale: Locale, display: &str, row: &Finished) -> Option<(String, bool)> {
    let name = short(display);
    let path = |text: Text, path: &Path| i18n::format(locale, text, &[("path", &shown_path(path))]);
    Some(match &row.ended {
        Ended::Wrote(_) => return None,
        Ended::Failed { output, detail } => (
            i18n::format(
                locale,
                Text::ModuleWriteFailed,
                &[("path", &shown_path(output)), ("detail", &cut(detail))],
            ),
            true,
        ),
        Ended::Canceled(output) => (path(Text::ModuleWriteCanceled, output), false),
        Ended::Kept(output) => (path(Text::ModuleWriteKept, output), false),
        Ended::Assembly => (
            i18n::format(
                locale,
                Text::ModuleWriteTakesNone,
                &[("design", &file_name(&row.design)), ("name", &name)],
            ),
            true,
        ),
        Ended::TheDesign => (
            i18n::text(locale, Text::ModuleWriteTheDesign).to_owned(),
            true,
        ),
        Ended::ListedDesign(output) => (path(Text::ModuleWriteListedDesign, output), true),
        Ended::NotStarted(detail) => (
            i18n::format(
                locale,
                Text::ModuleWriteNotStarted,
                &[("name", &name), ("detail", &cut(detail))],
            ),
            true,
        ),
        Ended::Stopped => (
            i18n::text(locale, Text::ModuleWriteStopped).to_owned(),
            true,
        ),
    })
}

/// What became of each design, and the Close button. Returns what was pressed.
fn result_ui(ui: &mut egui::Ui, locale: Locale, results: &mut Results) -> Option<Action> {
    let mut action = None;
    let many = results.rows.len() > 1;
    if many {
        let wrote = results
            .rows
            .iter()
            .filter(|row| matches!(row.ended, Ended::Wrote(_)))
            .count();
        let line = i18n::format(
            locale,
            Text::ModuleWriteDoneMany,
            &[
                ("written", &wrote.to_string()),
                ("total", &results.rows.len().to_string()),
                ("name", &short(&results.display)),
            ],
        );
        live(ui.label(egui::RichText::new(line).strong()));
    }
    for (index, row) in results.rows.iter_mut().enumerate() {
        let salt = (results.ended, index);
        let pressed = if many {
            let head = row_text(locale, row);
            // A design that was not written shows why at once.
            let open = !matches!(row.ended, Ended::Wrote(_));
            fold(ui, &head, ("module-write-row", salt), open, |ui| {
                row_ui(ui, locale, &results.display, salt, row, false)
            })
            .flatten()
        } else {
            row_ui(ui, locale, &results.display, salt, row, true)
        };
        action = action.or(pressed.map(|what| Action::On(index, what)));
    }
    let close = ui.button(i18n::text(locale, Text::ModuleWriteClose));
    named(&close, i18n::text(locale, Text::ModuleWriteCloseAccessible));
    if close.clicked() {
        action = Some(Action::Close);
    }
    action
}

/// A row that opens and closes, by mouse or keyboard, and tells a screen reader which it is.
/// Returns what `body` returned while it is open.
fn fold<R>(
    ui: &mut egui::Ui,
    head: &str,
    id: impl std::hash::Hash,
    open: bool,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let color = ui.visuals().text_color();
    let shown = egui::CollapsingHeader::new(wrapped_heading(ui, head, color))
        .id_salt(id)
        .default_open(open)
        .show(ui, body);
    let expanded = !shown.fully_closed();
    shown
        .header_response
        .ctx
        .accesskit_node_builder(shown.header_response.id, |node| node.set_expanded(expanded));
    shown.body_returned
}

/// Which result a row is in, and its number there.
type Salt = (SystemTime, usize);

/// How one design ended. With `announce`, a screen reader is told.
fn row_ui(
    ui: &mut egui::Ui,
    locale: Locale,
    display: &str,
    salt: Salt,
    row: &mut Finished,
    announce: bool,
) -> Option<What> {
    if let Some((text, bad)) = not_written_text(locale, display, row) {
        let mut text = egui::RichText::new(text);
        if bad {
            text = text.color(theme::palette(ui).danger);
        }
        let label = ui.label(text);
        if announce {
            live(label);
        }
        return None;
    }
    let Ended::Wrote(wrote) = &row.ended else {
        return None;
    };
    for (line, text) in summary_lines(locale, display, wrote, cut)
        .into_iter()
        .enumerate()
    {
        if line == 0 {
            let label = ui.label(egui::RichText::new(text).strong());
            if announce {
                live(label);
            }
        } else {
            ui.label(text);
        }
    }
    let what = buttons_ui(ui, locale, &row.design, wrote);
    if let Some((text, bad)) = &row.view.said {
        let mut text = egui::RichText::new(text);
        if *bad {
            text = text.color(theme::palette(ui).danger);
        }
        live(ui.label(text));
    }
    steps_ui(ui, locale, salt, &wrote.written, &mut row.view);
    for line in notes_lines(locale, &wrote.written, LISTED, cut) {
        ui.label(line);
    }
    what
}

/// Show in folder, copy the list, and save the report.
fn buttons_ui(ui: &mut egui::Ui, locale: Locale, design: &Path, wrote: &Wrote) -> Option<What> {
    let path = shown_path(&wrote.output);
    let mut what = None;
    theme::control_row(ui, |ui| {
        for (act, label, words) in [
            (
                What::Show,
                Text::ShowInFolder,
                i18n::format(locale, Text::ModuleWriteShowAccessible, &[("path", &path)]),
            ),
            (
                What::Copy,
                Text::ModuleWriteCopy,
                i18n::format(
                    locale,
                    Text::ModuleWriteCopyAccessible,
                    &[("design", &file_name(design))],
                ),
            ),
            (
                What::Report,
                Text::ModuleWriteReport,
                i18n::format(
                    locale,
                    Text::ModuleWriteReportAccessible,
                    &[("path", &path)],
                ),
            ),
        ] {
            let response = ui.button(i18n::text(locale, label));
            named(&response, &words);
            if response.on_hover_text(words).clicked() {
                what = Some(act);
            }
        }
    });
    what
}

/// How many steps are not in the file as steps.
fn unmapped(written: &Written) -> usize {
    written
        .steps
        .iter()
        .filter(|step| step.outcome != Outcome::Mapped)
        .count()
}

/// The steps the list shows: all, or only those that are not mapped.
fn listed_steps(written: &Written, only_unmapped: bool) -> impl Iterator<Item = &StepOutcome> {
    written
        .steps
        .iter()
        .filter(move |step| !only_unmapped || step.outcome != Outcome::Mapped)
}

/// The list of steps, each of which opens, with the filter above it.
fn steps_ui(ui: &mut egui::Ui, locale: Locale, salt: Salt, written: &Written, view: &mut View) {
    let t = |text: Text| i18n::text(locale, text);
    if written.steps.is_empty() {
        ui.label(t(Text::ModuleWriteNoSteps));
        return;
    }
    ui.strong(t(Text::ModuleWriteSteps));
    let missing = unmapped(written);
    if missing > 0 {
        ui.checkbox(
            &mut view.only_unmapped,
            i18n::format(
                locale,
                Text::ModuleWriteOnlyUnmapped,
                &[("count", &missing.to_string())],
            ),
        );
    }
    let only_unmapped = view.only_unmapped && missing > 0;
    for (number, step) in written
        .steps
        .iter()
        .enumerate()
        .filter(|(_, step)| !only_unmapped || step.outcome != Outcome::Mapped)
        .take(view.shown)
    {
        let head = step_text(locale, step, cut);
        fold(
            ui,
            &head,
            ("module-write-step", salt, number),
            false,
            |ui| {
                for line in step_details(locale, step) {
                    ui.label(line);
                }
            },
        );
    }
    let left = listed_steps(written, only_unmapped)
        .count()
        .saturating_sub(view.shown);
    if left > 0 {
        let more = i18n::format(
            locale,
            Text::ModuleWriteStepsMore,
            &[("count", &left.to_string())],
        );
        if ui.button(more).clicked() {
            view.shown = view.shown.saturating_add(STEPS_SHOWN);
        }
    }
}

/// A step's name, or its id when the history has no name for it, and what became of it.
fn step_text(locale: Locale, step: &StepOutcome, words: Words) -> String {
    let label = step
        .name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&step.id);
    let text = match step.outcome {
        Outcome::Mapped => Text::ModuleWriteStepMapped,
        Outcome::Frozen => Text::ModuleWriteStepFrozen,
        Outcome::Dropped => Text::ModuleWriteStepDropped,
        Outcome::NotReported => Text::ModuleWriteStepUnreported,
    };
    i18n::format(locale, text, &[("step", &words(label))])
}

/// What an opened step shows.
fn step_details(locale: Locale, step: &StepOutcome) -> [String; 2] {
    let why = match (&step.reason, step.outcome) {
        (Some(reason), _) => {
            i18n::format(locale, Text::ModuleWriteReason, &[("reason", &cut(reason))])
        }
        (None, Outcome::NotReported) => i18n::text(locale, Text::ModuleWriteNotSaid).to_owned(),
        (None, _) => i18n::text(locale, Text::ModuleWriteNoReason).to_owned(),
    };
    [
        why,
        i18n::format(locale, Text::ModuleWriteStepId, &[("id", &cut(&step.id))]),
    ]
}

fn severity_text(locale: Locale, severity: Severity) -> &'static str {
    i18n::text(
        locale,
        match severity {
            Severity::Info => Text::ResultInfo,
            Severity::Degraded => Text::ResultDegraded,
            Severity::Dropped => Text::ResultDropped,
        },
    )
}

fn more_text(locale: Locale, count: usize) -> String {
    i18n::format(
        locale,
        Text::ModuleWriteMore,
        &[("count", &count.to_string())],
    )
}

/// The first lines of a write that worked: the file, the counts, and the history. The same
/// facts, in the same order, as the command prints.
fn summary_lines(locale: Locale, display: &str, wrote: &Wrote, words: Words) -> [String; 3] {
    let written = &wrote.written;
    let [mapped, frozen, dropped, unreported] = modules::counts(written);
    [
        i18n::format(
            locale,
            Text::ModuleWriteWrote,
            &[
                ("path", &words(&wrote.output.display().to_string())),
                ("name", &short(display)),
            ],
        ),
        i18n::format(
            locale,
            Text::ModuleWriteCounts,
            &[
                ("total", &written.steps.len().to_string()),
                ("mapped", &mapped.to_string()),
                ("frozen", &frozen.to_string()),
                ("dropped", &dropped.to_string()),
                ("unreported", &unreported.to_string()),
            ],
        ),
        i18n::text(
            locale,
            match written.history {
                Kept::All => Text::ModuleWriteHistoryAll,
                Kept::Partly => Text::ModuleWriteHistoryPartly,
                Kept::Nothing => Text::ModuleWriteHistoryNone,
            },
        )
        .to_owned(),
    ]
}

/// The notes under their heading, `most` of them and how many more there are.
fn notes_lines(locale: Locale, written: &Written, most: usize, words: Words) -> Vec<String> {
    let mut lines = Vec::new();
    if !written.notes.is_empty() {
        lines.push(i18n::text(locale, Text::ModuleWriteNotes).to_owned());
    }
    for note in written.notes.iter().take(most) {
        lines.push(i18n::format(
            locale,
            Text::ModuleWriteNoteLine,
            &[
                ("severity", severity_text(locale, note.severity)),
                ("message", &words(&note.message)),
            ],
        ));
    }
    if written.notes.len() > most {
        lines.push(more_text(locale, written.notes.len() - most));
    }
    lines
}

/// The result as text to paste: every step the list has with this filter, and every note, with
/// no text cut short.
fn list_text(locale: Locale, display: &str, wrote: &Wrote, only_unmapped: bool) -> String {
    let written = &wrote.written;
    let mut lines = summary_lines(locale, display, wrote, whole).to_vec();
    let only_unmapped = only_unmapped && unmapped(written) > 0;
    if written.steps.is_empty() {
        lines.push(i18n::text(locale, Text::ModuleWriteNoSteps).to_owned());
    } else {
        let heading = if only_unmapped {
            Text::ModuleWriteUnmapped
        } else {
            Text::ModuleWriteSteps
        };
        lines.push(i18n::text(locale, heading).to_owned());
    }
    for step in listed_steps(written, only_unmapped) {
        let line = step_text(locale, step, whole);
        lines.push(match &step.reason {
            Some(reason) => i18n::format(
                locale,
                Text::ModuleWriteStepReason,
                &[("line", &line), ("reason", &whole(reason))],
            ),
            None => line,
        });
    }
    lines.extend(notes_lines(locale, written, usize::MAX, whole));
    lines.push(String::new());
    lines.join("\n")
}

/// A button of a question: its text, what a screen reader says, and the answer it gives.
struct Reply {
    label: String,
    words: String,
    answer: Answer,
}

/// A question over the window, with the first reply focused. Escape is a cancel.
fn question(
    ctx: &egui::Context,
    title: &str,
    body: &str,
    list: &[String],
    replies: &[Reply],
    focus: bool,
) -> Option<Answer> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("module-write-question")).show(ctx, |ui| {
        ui.set_width(520.0_f32.min(ctx.content_rect().width() - 48.0).max(200.0));
        ui.heading(title);
        ui.add_space(4.0);
        ui.label(body);
        egui::ScrollArea::vertical()
            .id_salt("module-write-question-list")
            .max_height(200.0)
            .show(ui, |ui| {
                for line in list {
                    ui.label(line);
                }
            });
        ui.add_space(8.0);
        theme::control_row(ui, |ui| {
            for (index, reply) in replies.iter().enumerate() {
                let response = ui.button(reply.label.as_str());
                named(&response, &reply.words);
                if focus && index == 0 {
                    response.request_focus();
                }
                if response.clicked() {
                    answer = Some(reply.answer);
                }
            }
        });
    });
    modal
        .response
        .ctx
        .accesskit_node_builder(modal.response.id, |node| {
            node.set_role(egui::accesskit::Role::Dialog);
            node.set_label(title);
        });
    if modal.should_close() {
        answer = Some(Answer::Cancel);
    }
    answer
}

/// The first of `paths` as lines, and how many more there are.
fn path_lines<'a>(locale: Locale, paths: impl ExactSizeIterator<Item = &'a Path>) -> Vec<String> {
    let total = paths.len();
    let mut lines: Vec<String> = paths.take(LISTED).map(shown_path).collect();
    if total > LISTED {
        lines.push(more_text(locale, total - LISTED));
    }
    lines
}

fn cancel_reply(locale: Locale) -> Reply {
    Reply {
        label: i18n::text(locale, Text::ModuleWriteQuestionCancel).to_owned(),
        words: i18n::text(locale, Text::ModuleWriteQuestionCancelAccessible).to_owned(),
        answer: Answer::Cancel,
    }
}

/// The button that writes the `count` designs that stay, and what a screen reader says for it.
fn leave_go(locale: Locale, count: usize) -> (String, String) {
    if count == 1 {
        return (
            i18n::text(locale, Text::ModuleWriteLeaveGoOne).to_owned(),
            i18n::text(locale, Text::ModuleWriteLeaveGoOneAccessible).to_owned(),
        );
    }
    let count = count.to_string();
    let with = |text| i18n::format(locale, text, &[("count", &count)]);
    (
        with(Text::ModuleWriteLeaveGo),
        with(Text::ModuleWriteLeaveGoAccessible),
    )
}

/// The question before assemblies are left out, because the module doesn't take them.
fn leave_ui(ctx: &egui::Context, locale: Locale, plan: &Plan, focus: bool) -> Option<Answer> {
    let name = short(&plan.display);
    let (label, words) = leave_go(locale, plan.designs.len());
    question(
        ctx,
        &i18n::format(locale, Text::ModuleWriteLeaveTitle, &[("name", &name)]),
        &i18n::format(locale, Text::ModuleWriteLeaveBody, &[("name", &name)]),
        &path_lines(locale, plan.left.iter().map(PathBuf::as_path)),
        &[
            cancel_reply(locale),
            Reply {
                label,
                words,
                answer: Answer::Yes,
            },
        ],
        focus,
    )
}

/// The one question before files are replaced. Returns the answer. "Keep" has the focus.
fn ask_ui(
    ctx: &egui::Context,
    locale: Locale,
    plan: &Plan,
    placed: &[Placed],
    focus: bool,
) -> Option<Answer> {
    let taken: Vec<&Path> = placed
        .iter()
        .filter(|one| one.place == Place::Taken)
        .map(|one| one.output.as_path())
        .collect();
    let t = |text: Text| i18n::text(locale, text).to_owned();
    if let ([only], false) = (taken.as_slice(), plan.many()) {
        let path = shown_path(only);
        let with = |text: Text| i18n::format(locale, text, &[("path", &path)]);
        return question(
            ctx,
            &with(Text::ModuleWriteAskTitle),
            &t(Text::ModuleWriteAskBody),
            &[],
            &[
                Reply {
                    label: t(Text::ModuleWriteKeep),
                    words: with(Text::ModuleWriteKeepAccessible),
                    answer: Answer::Keep,
                },
                Reply {
                    label: t(Text::ModuleWriteReplace),
                    words: with(Text::ModuleWriteReplaceAccessible),
                    answer: Answer::Yes,
                },
            ],
            focus,
        );
    }
    let count = taken.len().to_string();
    let with = |text: Text| i18n::format(locale, text, &[("count", &count)]);
    question(
        ctx,
        &with(Text::ModuleWriteAskTitleMany),
        &t(Text::ModuleWriteAskBodyMany),
        &path_lines(locale, taken.iter().copied()),
        &[
            Reply {
                label: t(Text::ModuleWriteKeepMany),
                words: with(Text::ModuleWriteKeepManyAccessible),
                answer: Answer::Keep,
            },
            Reply {
                label: t(Text::ModuleWriteReplaceMany),
                words: with(Text::ModuleWriteReplaceManyAccessible),
                answer: Answer::Yes,
            },
            cancel_reply(locale),
        ],
        focus,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};
    use std::sync::atomic::AtomicUsize;
    use std::sync::Mutex;

    /// What the fake saw and what it should do.
    struct Fake {
        folder: PathBuf,
        writers: Mutex<Vec<Writer>>,
        unknown: Mutex<Vec<String>>,
        stamp: AtomicUsize,
        scans: AtomicUsize,
        picks: AtomicUsize,
        writes: Mutex<Vec<Job>>,
        /// How often the module was asked what it takes, and what it says.
        asked: AtomicUsize,
        takes: Mutex<Result<Takes, String>>,
        /// What the save window was asked for.
        asks: Mutex<Vec<Ask>>,
        revealed: Mutex<Vec<PathBuf>>,
        reveal_fails: Mutex<Option<String>>,
        /// The path the person chooses in the save window; none means the window is closed.
        chosen: Mutex<Option<PathBuf>>,
        /// What a write returns. None: wait for the cancel and report it.
        result: Mutex<Option<Result<Wrote, String>>>,
        /// What the write of a design with this file name returns, before `result` is looked at.
        results: Mutex<BTreeMap<String, Result<Wrote, String>>>,
    }

    impl Fake {
        fn calls(&self) -> usize {
            self.scans.load(Ordering::SeqCst)
                + self.asked.load(Ordering::SeqCst)
                + self.picks.load(Ordering::SeqCst)
                + self.writes.lock().unwrap().len()
        }
    }

    fn writer() -> Writer {
        Writer {
            name: "workpiece".into(),
            writes: vec!["wpc".into()],
        }
    }

    fn wrote(output: &Path, steps: Vec<StepOutcome>, notes: Vec<Note>, history: Kept) -> Wrote {
        let rows: Vec<Value> = steps
            .iter()
            .map(|step| {
                serde_json::json!({
                    "id": step.id,
                    "name": step.name,
                    "outcome": step.outcome.as_str(),
                    "reason": step.reason,
                })
            })
            .collect();
        Wrote {
            output: output.to_path_buf(),
            report: serde_json::json!({
                "schema": modules::WRITE_SCHEMA,
                "ok": true,
                "output": output.display().to_string(),
                "history": history.as_str(),
                "steps": rows,
            }),
            written: Written {
                steps,
                notes,
                history,
            },
        }
    }

    fn step(id: &str, outcome: Outcome, reason: Option<&str>) -> StepOutcome {
        StepOutcome {
            id: id.into(),
            name: Some(format!("Step {id}")),
            outcome,
            reason: reason.map(str::to_owned),
        }
    }

    struct Rig {
        dir: tempfile::TempDir,
        fake: Arc<Fake>,
        design: PathBuf,
    }

    fn rig(writers: Vec<Writer>) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        // A design the app reads: any file named for a format that holds geometry.
        let design = dir.path().join("part.step");
        std::fs::write(&design, "ISO-10303-21;").unwrap();
        let fake = Arc::new(Fake {
            folder: dir.path().join("modules"),
            writers: Mutex::new(writers),
            unknown: Mutex::new(Vec::new()),
            stamp: AtomicUsize::new(1),
            scans: AtomicUsize::new(0),
            picks: AtomicUsize::new(0),
            writes: Mutex::new(Vec::new()),
            asked: AtomicUsize::new(0),
            takes: Mutex::new(Ok(Takes {
                display: "Workpiece".into(),
                assemblies: false,
            })),
            asks: Mutex::new(Vec::new()),
            revealed: Mutex::new(Vec::new()),
            reveal_fails: Mutex::new(None),
            chosen: Mutex::new(None),
            result: Mutex::new(None),
            results: Mutex::new(BTreeMap::new()),
        });
        Rig { dir, fake, design }
    }

    impl Rig {
        fn env(&self) -> Env {
            let (scan, stamp, takes) = (self.fake.clone(), self.fake.clone(), self.fake.clone());
            let (pick, write, reveal) = (self.fake.clone(), self.fake.clone(), self.fake.clone());
            Env {
                folder: Some(self.fake.folder.clone()),
                scan: Arc::new(move |_| {
                    scan.scans.fetch_add(1, Ordering::SeqCst);
                    Scan {
                        writers: scan.writers.lock().unwrap().clone(),
                        unknown: scan.unknown.lock().unwrap().clone(),
                    }
                }),
                stamp: Arc::new(move |_| {
                    let n = stamp.stamp.load(Ordering::SeqCst) as u64;
                    Some((std::time::SystemTime::UNIX_EPOCH, n))
                }),
                takes: Arc::new(move |_| {
                    takes.asked.fetch_add(1, Ordering::SeqCst);
                    takes.takes.lock().unwrap().clone()
                }),
                pick: Arc::new(move |ask| {
                    pick.asks.lock().unwrap().push(ask.clone());
                    pick.picks.fetch_add(1, Ordering::SeqCst);
                    pick.chosen.lock().unwrap().clone()
                }),
                write: Arc::new(move |job, cancel| {
                    write.writes.lock().unwrap().push(job.clone());
                    let named = write
                        .results
                        .lock()
                        .unwrap()
                        .remove(&file_name(&job.design));
                    let ready = named.or_else(|| write.result.lock().unwrap().take());
                    match ready {
                        Some(result) => result,
                        None => {
                            // A canceled write ends at once; only a hung test waits this long.
                            let until = Instant::now() + Duration::from_secs(120);
                            while Instant::now() < until {
                                if cancel.load(Ordering::Relaxed) {
                                    return Err(WRITE_CANCELED.to_owned());
                                }
                                std::thread::sleep(Duration::from_millis(5));
                            }
                            Err("the test never canceled".to_owned())
                        }
                    }
                }),
                reveal: Arc::new(move |path| {
                    reveal.revealed.lock().unwrap().push(path.to_path_buf());
                    reveal
                        .reveal_fails
                        .lock()
                        .unwrap()
                        .clone()
                        .map_or(Ok(()), Err)
                }),
            }
        }

        fn panel(&self) -> Panel {
            Panel::new(self.env())
        }

        fn designs(&self) -> Vec<PathBuf> {
            vec![self.design.clone()]
        }

        fn out(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }

        /// Another file to write, with this name.
        fn add(&self, name: &str) -> PathBuf {
            let path = self.out(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "ISO-10303-21;").unwrap();
            path
        }

        /// The module answers that it takes assemblies, or that it doesn't.
        fn assemblies(&self, assemblies: bool) {
            *self.fake.takes.lock().unwrap() = Ok(Takes {
                display: "Workpiece".into(),
                assemblies,
            });
        }

        /// The write of the design `name` works, with these steps.
        fn works(&self, name: &str, output: &Path, steps: Vec<StepOutcome>) {
            self.fake.results.lock().unwrap().insert(
                name.to_owned(),
                Ok(wrote(output, steps, Vec::new(), Kept::All)),
            );
        }

        fn jobs(&self) -> Vec<Job> {
            self.fake.writes.lock().unwrap().clone()
        }
    }

    fn ctx() -> egui::Context {
        egui::Context::default()
    }

    /// Waits for the background work to finish and takes in its answer.
    fn settle(panel: &mut Panel) {
        let until = Instant::now() + Duration::from_secs(120);
        while Instant::now() < until {
            panel.receive(&ctx());
            if !panel.busy() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the background work did not finish");
    }

    /// Draws the card once and settles what that started.
    fn look(panel: &mut Panel, designs: &[PathBuf]) {
        let context = ctx();
        let _ = context.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| panel.ui(ui, Locale::En, designs));
        });
        settle(panel);
    }

    fn press(panel: &mut Panel, rig: &Rig) {
        press_all(panel, vec![rig.design.clone()]);
    }

    /// Presses the button for these designs and waits for what that started.
    fn press_all(panel: &mut Panel, designs: Vec<PathBuf>) {
        assert!(panel.begin(designs, "workpiece", None, Locale::En, &ctx()));
        settle(panel);
    }

    /// How each design ended, once nothing is running.
    fn rows(panel: &Panel) -> &[Finished] {
        match &panel.stage {
            Stage::Result(results) => &results.rows,
            _ => &[],
        }
    }

    /// How the only design ended.
    fn only(panel: &Panel) -> &Ended {
        let [row] = rows(panel) else {
            panic!("there should be one result");
        };
        &row.ended
    }

    /// Presses a control by the words a screen reader says for it, and draws again.
    fn push(harness: &mut egui_kittest::Harness<'static, Page>, words: &str) {
        harness.get_by_label(words).click_accesskit();
        harness.run_steps(3);
        settle(&mut harness.state_mut().panel);
        harness.run_steps(4);
    }

    struct Page {
        panel: Panel,
        designs: Vec<PathBuf>,
    }

    fn window(rig: &Rig, locale: Locale) -> egui_kittest::Harness<'static, Page> {
        window_with(rig, locale, rig.designs())
    }

    fn window_with(
        rig: &Rig,
        locale: Locale,
        designs: Vec<PathBuf>,
    ) -> egui_kittest::Harness<'static, Page> {
        let page = Page {
            panel: rig.panel(),
            designs,
        };
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(700.0, 1100.0))
            .build_state(
                move |ctx, page: &mut Page| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let Page { panel, designs } = page;
                        panel.ui(ui, locale, designs)
                    });
                },
                page,
            );
        harness.run_steps(3);
        settle(&mut harness.state_mut().panel);
        harness.run_steps(3);
        harness
    }

    fn button_words(name: &str) -> String {
        format!("Write part.step with the {name} module. A window opens to choose where to save the file.")
    }

    // -----------------------------------------------------------------------------------------

    #[test]
    fn with_no_writing_module_nothing_is_shown_and_nothing_is_started() {
        let rig = rig(Vec::new());
        let harness = window(&rig, Locale::En);
        assert!(harness
            .query_by_label(i18n::text(Locale::En, Text::ModuleWriteHeading))
            .is_none());
        assert!(harness.query_by_label(&button_words("workpiece")).is_none());
        assert_eq!(rig.fake.asked.load(Ordering::SeqCst), 0);
        assert_eq!(rig.fake.picks.load(Ordering::SeqCst), 0);
        assert!(rig.fake.writes.lock().unwrap().is_empty());
    }

    #[test]
    fn a_record_that_does_not_say_what_a_module_writes_gets_one_quiet_line() {
        let rig = rig(Vec::new());
        *rig.fake.unknown.lock().unwrap() = vec!["workpiece".into()];
        let harness = window(&rig, Locale::En);
        let line = i18n::format(
            Locale::En,
            Text::ModuleWriteUnknown,
            &[("list", "workpiece")],
        );
        harness.get_by_label(&line);
        // It offers nothing to press, and starts nothing.
        assert!(harness.query_by_label(&button_words("workpiece")).is_none());
        assert_eq!(rig.fake.asked.load(Ordering::SeqCst), 0);
        assert_eq!(rig.fake.picks.load(Ordering::SeqCst), 0);
        assert!(rig.fake.writes.lock().unwrap().is_empty());
    }

    #[test]
    fn a_module_is_offered_only_for_a_design_it_can_be_given() {
        let rig = rig(vec![writer()]);
        let folder = rig.out("a-folder");
        std::fs::create_dir(&folder).unwrap();
        let unknown = rig.out("notes.txt");
        std::fs::write(&unknown, "x").unwrap();
        assert!(writable_design(&rig.design));
        assert!(!writable_design(&folder));
        assert!(!writable_design(&unknown));
        assert!(!writable_design(&rig.out("missing.step")));
        // Nothing is looked at while there is no design that can be written.
        let mut panel = rig.panel();
        look(&mut panel, &[folder, unknown]);
        assert_eq!(rig.fake.calls(), 0);
    }

    #[test]
    fn the_button_is_there_but_nothing_of_a_module_starts_until_it_is_pressed() {
        let rig = rig(vec![writer()]);
        let mut harness = window(&rig, Locale::En);
        harness.get_by_label(i18n::text(Locale::En, Text::ModuleWriteHeading));
        harness.get_by_label(i18n::text(Locale::En, Text::ModuleWriteExplain));
        harness.get_by_label(&button_words("workpiece"));
        assert_eq!(rig.fake.asked.load(Ordering::SeqCst), 0);
        assert_eq!(rig.fake.picks.load(Ordering::SeqCst), 0);
        assert!(rig.fake.writes.lock().unwrap().is_empty());
        // Looking at the record is not starting a module, and it happens once.
        assert_eq!(rig.fake.scans.load(Ordering::SeqCst), 1);
        harness.run_steps(5);
        assert_eq!(rig.fake.scans.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_module_installed_while_the_window_is_open_shows_up() {
        let rig = rig(Vec::new());
        let mut harness = window(&rig, Locale::En);
        assert!(harness.query_by_label(&button_words("workpiece")).is_none());
        *rig.fake.writers.lock().unwrap() = vec![writer()];
        rig.fake.stamp.fetch_add(1, Ordering::SeqCst);
        harness.run_steps(3);
        settle(&mut harness.state_mut().panel);
        harness.run_steps(3);
        harness.get_by_label(&button_words("workpiece"));
    }

    #[test]
    fn a_write_into_a_free_name_reports_each_step_and_cleans_what_the_module_said() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        let long = "r".repeat(2000);
        *rig.fake.result.lock().unwrap() = Some(Ok(wrote(
            &output,
            vec![
                step("s1", Outcome::Mapped, None),
                step("s2", Outcome::Frozen, Some("a\u{1b}[31mred\u{7} reason")),
                step("s3", Outcome::Dropped, Some(&long)),
                step("s4", Outcome::NotReported, None),
            ],
            vec![Note {
                severity: Severity::Degraded,
                message: "careful\nnow".into(),
            }],
            Kept::Partly,
        )));
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        press(&mut panel, &rig);
        let jobs = rig.fake.writes.lock().unwrap().clone();
        assert_eq!(
            jobs,
            [Job {
                design: rig.design.clone(),
                module: "workpiece".into(),
                output: output.clone(),
                replace: false,
            }]
        );
        let Ended::Wrote(done) = only(&panel) else {
            panic!("the write should have worked");
        };
        let lines: Vec<String> = list_text(Locale::En, "Workpiece", done, true)
            .lines()
            .map(str::to_owned)
            .collect();
        assert_eq!(
            lines[0],
            format!("Wrote {} with the Workpiece module.", output.display())
        );
        assert_eq!(
            lines[1],
            "4 steps: 1 mapped, 1 frozen, 1 dropped, 1 not reported."
        );
        assert_eq!(lines[2], "History: part of it is in the file.");
        assert_eq!(lines[3], "Steps that are not mapped:");
        assert_eq!(
            lines[4],
            "Step s2: frozen (kept as imported geometry). a[31mred reason"
        );
        assert!(lines[5].starts_with("Step s3: dropped. rrr"));
        // The copy is whole. The window cuts, and marks where.
        assert_eq!(lines[5].chars().count(), "Step s3: dropped. ".len() + 2000);
        let [shown, _] = step_details(Locale::En, &done.written.steps[2]);
        assert_eq!(
            shown,
            format!("The module's reason: {}\u{2026}", "r".repeat(600))
        );
        assert_eq!(lines[6], "Step s4: not reported");
        assert_eq!(lines[7], "Notes:");
        assert_eq!(lines[8], "Degraded: carefulnow");
        assert!(lines.iter().all(|line| !line.chars().any(char::is_control)));
    }

    #[test]
    fn the_copied_list_has_every_step_and_the_notes_shown_are_cut_off() {
        let steps = (0..125)
            .map(|n| {
                let outcome = if n < 25 {
                    Outcome::Dropped
                } else {
                    Outcome::Mapped
                };
                step(&format!("s{n}"), outcome, None)
            })
            .collect();
        let notes = (0..22)
            .map(|n| Note {
                severity: Severity::Info,
                message: format!("n{n}"),
            })
            .collect();
        let done = wrote(Path::new("/x/part.wpc"), steps, notes, Kept::Nothing);
        let all = list_text(Locale::En, "Workpiece", &done, false);
        assert!(all.contains("History: none of it is in the file."));
        assert!(all.contains("What became of each step:"));
        assert_eq!(all.lines().filter(|l| l.ends_with(": dropped")).count(), 25);
        assert_eq!(all.lines().filter(|l| l.ends_with(": mapped")).count(), 100);
        assert_eq!(all.lines().filter(|l| l.starts_with("Info: ")).count(), 22);
        let few = list_text(Locale::En, "Workpiece", &done, true);
        assert!(few.contains("Steps that are not mapped:"));
        assert_eq!(few.lines().filter(|l| l.ends_with(": dropped")).count(), 25);
        assert!(!few.lines().any(|l| l.ends_with(": mapped")));
        // The card lists the first 20 notes, as the command line does.
        let lines = notes_lines(Locale::En, &done.written, LISTED, cut);
        assert_eq!(lines.iter().filter(|l| l.starts_with("Info: ")).count(), 20);
        assert_eq!(lines.last().unwrap(), "and 2 more");
    }

    #[test]
    fn a_name_with_no_extension_gets_the_one_the_module_writes() {
        let writes = vec!["wpc".to_owned(), "wpx".to_owned()];
        assert_eq!(
            with_extension(PathBuf::from("/a/part"), &writes),
            PathBuf::from("/a/part.wpc")
        );
        assert_eq!(
            with_extension(PathBuf::from("/a/part.wpx"), &writes),
            PathBuf::from("/a/part.wpx")
        );
        assert_eq!(
            with_extension(PathBuf::from("/a/part.txt"), &writes),
            PathBuf::from("/a/part.txt")
        );
        assert_eq!(
            with_extension(PathBuf::from("/a/part"), &[]),
            PathBuf::from("/a/part")
        );
    }

    #[test]
    fn closing_the_save_window_writes_nothing() {
        let rig = rig(vec![writer()]);
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        press(&mut panel, &rig);
        assert_eq!(rig.fake.picks.load(Ordering::SeqCst), 1);
        assert!(rig.fake.writes.lock().unwrap().is_empty());
        assert!(matches!(panel.stage, Stage::Idle));
    }

    #[test]
    fn a_file_that_is_there_is_replaced_only_after_a_yes() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        std::fs::write(&output, "mine").unwrap();
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        press(&mut panel, &rig);
        // The question is up and nothing was started.
        assert!(matches!(panel.stage, Stage::Asking(..)));
        assert!(rig.fake.writes.lock().unwrap().is_empty());
        // No leaves the file alone and starts nothing.
        panel.answer(Answer::Keep, &ctx());
        settle(&mut panel);
        assert!(matches!(panel.stage, Stage::Idle));
        assert!(rig.fake.writes.lock().unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(&output).unwrap(), "mine");
        // Yes writes with permission to replace, and only then.
        *rig.fake.result.lock().unwrap() =
            Some(Ok(wrote(&output, Vec::new(), Vec::new(), Kept::All)));
        press(&mut panel, &rig);
        panel.answer(Answer::Yes, &ctx());
        settle(&mut panel);
        let jobs = rig.fake.writes.lock().unwrap().clone();
        assert_eq!(jobs.len(), 1);
        assert!(jobs[0].replace);
        assert!(matches!(only(&panel), Ended::Wrote(_)));
    }

    #[test]
    fn the_question_is_a_dialog_with_keep_it_focused() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        std::fs::write(&output, "mine").unwrap();
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        let mut harness = window(&rig, Locale::En);
        harness
            .get_by_label(&button_words("workpiece"))
            .click_accesskit();
        harness.run_steps(3);
        settle(&mut harness.state_mut().panel);
        harness.run_steps(4);
        let words = |text: Text| i18n::text(Locale::En, text);
        harness.get_by_label(words(Text::ModuleWriteAskBody));
        assert!(harness
            .get_by_label(&format!("Keep {} and do not write", output.display()))
            .accesskit_node()
            .is_focused());
        harness.get_by_label(&format!(
            "Replace {} with the file the module writes",
            output.display()
        ));
        assert!(rig.fake.writes.lock().unwrap().is_empty());
        // Escape is a no.
        harness.key_press(egui::Key::Escape);
        harness.run_steps(4);
        assert!(matches!(harness.state().panel.stage, Stage::Idle));
        assert!(rig.fake.writes.lock().unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(&output).unwrap(), "mine");
    }

    #[test]
    fn the_design_itself_is_never_the_file_to_write() {
        let rig = rig(vec![writer()]);
        *rig.fake.chosen.lock().unwrap() = Some(rig.design.clone());
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        press(&mut panel, &rig);
        assert!(matches!(only(&panel), Ended::TheDesign));
        assert!(rig.fake.writes.lock().unwrap().is_empty());
        assert_eq!(
            std::fs::read_to_string(&rig.design).unwrap(),
            "ISO-10303-21;"
        );
    }

    #[test]
    fn another_design_in_the_list_is_never_the_file_to_write() {
        let rig = rig(vec![writer()]);
        let lid = rig.add("lid.step");
        *rig.fake.chosen.lock().unwrap() = Some(lid.clone());
        let mut panel = rig.panel();
        look(&mut panel, &[rig.design.clone(), lid.clone()]);
        // Only one of the two is chosen, so the window asks for a file and not for a folder.
        press(&mut panel, &rig);
        assert!(!rig.fake.asks.lock().unwrap()[0].folder);
        assert!(matches!(only(&panel), Ended::ListedDesign(path) if *path == lid));
        assert!(rig.jobs().is_empty());
        assert_eq!(std::fs::read_to_string(&lid).unwrap(), "ISO-10303-21;");
    }

    #[test]
    fn the_line_of_a_design_says_what_is_missing_from_its_file() {
        let note = |severity: Severity| Note {
            severity,
            message: "made up".into(),
        };
        let line = |steps: Vec<StepOutcome>, notes: Vec<Note>, history: Kept| {
            let done = wrote(Path::new("/x/part.wpc"), steps, notes, history);
            let row = Finished::new(PathBuf::from("/x/part.step"), Ended::Wrote(Box::new(done)));
            row_text(Locale::En, &row)
        };
        let mapped = || vec![step("s1", Outcome::Mapped, None)];
        let dropped = || vec![step("s1", Outcome::Dropped, None)];
        assert_eq!(
            line(mapped(), vec![note(Severity::Info)], Kept::All),
            "part.step: written"
        );
        assert_eq!(
            line(mapped(), Vec::new(), Kept::Partly),
            "part.step: written, not all of the history is in the file"
        );
        assert_eq!(
            line(
                mapped(),
                vec![
                    note(Severity::Info),
                    note(Severity::Degraded),
                    note(Severity::Dropped)
                ],
                Kept::All
            ),
            "part.step: written, notes about losses: 2"
        );
        assert_eq!(
            line(dropped(), vec![note(Severity::Dropped)], Kept::Nothing),
            "part.step: written, steps that are not mapped: 1, notes about losses: 1"
        );
        // A design with no steps has no history to miss.
        assert_eq!(
            line(Vec::new(), Vec::new(), Kept::Nothing),
            "part.step: written"
        );
    }

    #[test]
    fn a_text_that_is_cut_is_marked_and_the_copy_is_whole() {
        assert_eq!(cut("a\u{7}b"), "ab");
        assert_eq!(cut(&"\u{e4}".repeat(600)), "\u{e4}".repeat(600));
        assert_eq!(
            cut(&"\u{e4}".repeat(601)),
            format!("{}\u{2026}", "\u{e4}".repeat(600))
        );
        let mut long = step("s1", Outcome::Mapped, None);
        long.name = Some("n".repeat(700));
        let note = Note {
            severity: Severity::Dropped,
            message: "m".repeat(900),
        };
        let done = wrote(
            Path::new("/x/part.wpc"),
            vec![long],
            vec![note],
            Kept::Partly,
        );
        let text = list_text(Locale::En, "Workpiece", &done, false);
        assert!(text.contains(&format!("{}: mapped", "n".repeat(700))));
        assert!(text.contains(&"m".repeat(900)));
        assert!(!text.contains('\u{2026}'));
    }

    #[test]
    fn a_write_started_with_the_keyboard_gives_the_focus_back_when_it_ends() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        *rig.fake.result.lock().unwrap() =
            Some(Ok(wrote(&output, Vec::new(), Vec::new(), Kept::All)));
        let mut harness = window(&rig, Locale::En);
        harness.get_by_label(&button_words("workpiece")).focus();
        harness.run_steps(2);
        harness.key_press(egui::Key::Enter);
        harness.run_steps(3);
        settle(&mut harness.state_mut().panel);
        harness.run_steps(4);
        assert!(matches!(only(&harness.state().panel), Ended::Wrote(_)));
        assert!(harness
            .get_by_label(&button_words("workpiece"))
            .accesskit_node()
            .is_focused());
        // It is given back once, and then the person can go on from there.
        harness
            .get_by_label(i18n::text(Locale::En, Text::ModuleWriteCloseAccessible))
            .focus();
        harness.run_steps(4);
        assert!(harness
            .get_by_label(i18n::text(Locale::En, Text::ModuleWriteCloseAccessible))
            .accesskit_node()
            .is_focused());
    }

    #[test]
    fn a_module_that_failed_is_never_reported_as_success() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        *rig.fake.result.lock().unwrap() = Some(Err(format!(
            "the workpiece module could not write this design: bad\u{1b}[0m {}",
            "x".repeat(2000)
        )));
        let mut harness = window(&rig, Locale::En);
        harness
            .get_by_label(&button_words("workpiece"))
            .click_accesskit();
        harness.run_steps(3);
        settle(&mut harness.state_mut().panel);
        harness.run_steps(4);
        let Ended::Failed { detail, .. } = only(&harness.state().panel) else {
            panic!("this is a failure");
        };
        assert!(detail.starts_with("the workpiece module could not write"));
        assert!(harness.query_by_label_contains("Wrote ").is_none());
        let shown = format!(
            "{} was not written. the workpiece module could not write this design: bad[0m {}\u{2026}",
            output.display(),
            "x".repeat(600 - "the workpiece module could not write this design: bad[0m ".len())
        );
        harness.get_by_label(&shown);
        // It can be closed, and the button is back.
        harness
            .get_by_label(i18n::text(Locale::En, Text::ModuleWriteCloseAccessible))
            .click_accesskit();
        harness.run_steps(3);
        assert!(matches!(harness.state().panel.stage, Stage::Idle));
        harness.get_by_label(&button_words("workpiece"));
    }

    #[test]
    fn cancel_stops_the_write_and_says_nothing_was_changed() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        // No result is set: the fake waits until it is canceled.
        let mut harness = window(&rig, Locale::En);
        harness
            .get_by_label(&button_words("workpiece"))
            .click_accesskit();
        let until = Instant::now() + Duration::from_secs(120);
        while Instant::now() < until {
            harness.run_steps(1);
            if matches!(harness.state().panel.stage, Stage::Writing(_)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(matches!(harness.state().panel.stage, Stage::Writing(_)));
        harness
            .get_by_label(&format!("Cancel writing {}", output.display()))
            .click_accesskit();
        harness.run_steps(2);
        settle(&mut harness.state_mut().panel);
        harness.run_steps(3);
        assert!(matches!(only(&harness.state().panel), Ended::Canceled(_)));
        harness.get_by_label(&format!("Canceled. {} was not changed.", output.display()));
        assert!(!output.exists());
    }

    #[test]
    fn a_cancel_that_came_too_late_does_not_hide_a_write_that_worked() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        *rig.fake.result.lock().unwrap() =
            Some(Ok(wrote(&output, Vec::new(), Vec::new(), Kept::All)));
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        press(&mut panel, &rig);
        panel.cancel();
        assert!(matches!(only(&panel), Ended::Wrote(_)));
    }

    #[test]
    fn work_that_stops_without_an_answer_is_not_a_success() {
        let rig = rig(vec![writer()]);
        *rig.fake.chosen.lock().unwrap() = Some(rig.out("part.wpc"));
        let mut env = rig.env();
        env.write = Arc::new(|_, _| panic!("the test stopped the write"));
        let mut panel = Panel::new(env);
        look(&mut panel, &rig.designs());
        press(&mut panel, &rig);
        assert!(matches!(only(&panel), Ended::Stopped));
    }

    #[test]
    fn an_answer_or_a_result_that_comes_at_the_wrong_time_changes_nothing() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        // Nobody asked a question, so an answer is ignored, also in the middle of a write.
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        panel.answer(Answer::Yes, &ctx());
        assert!(matches!(panel.stage, Stage::Idle));
        press(&mut panel, &rig);
        panel.stage = Stage::Writing(Writing {
            display: "Workpiece".into(),
            jobs: vec![Job {
                design: rig.design.clone(),
                module: "workpiece".into(),
                output: output.clone(),
                replace: false,
            }],
            at: 0,
            done: Vec::new(),
            started: Instant::now(),
            cancel: Arc::new(AtomicBool::new(false)),
            canceling: false,
        });
        panel.answer(Answer::Yes, &ctx());
        assert!(matches!(panel.stage, Stage::Writing(_)));
        // A late answer from the save window does not end a write either.
        panel.apply(Done::Picked(None), &ctx());
        assert!(matches!(panel.stage, Stage::Writing(_)));
        let sent = Ok(wrote(&output, Vec::new(), Vec::new(), Kept::All));
        panel.stage = Stage::Idle;
        panel.apply(Done::Written(sent), &ctx());
        assert!(matches!(panel.stage, Stage::Idle));
    }

    #[test]
    fn the_program_is_checked_against_the_record_before_it_is_started() {
        let rig = rig(vec![writer()]);
        let job = Job {
            design: rig.design.clone(),
            module: "workpiece".into(),
            output: rig.out("part.wpc"),
            replace: false,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        // No record and no program: nothing is started and nothing is made.
        let folder = rig.out("modules");
        std::fs::create_dir(&folder).unwrap();
        let err = live_write(Some(&folder), &job, &cancel).unwrap_err();
        assert!(err.contains("changed since we installed it"), "{err}");
        // A program that is there but was not recorded is not started either.
        let program = folder.join(module_list::program_file("workpiece"));
        std::fs::write(&program, "#!/bin/sh\ntouch started\n").unwrap();
        assert!(live_write(Some(&folder), &job, &cancel).is_err());
        assert!(live_write(None, &job, &cancel).is_err());
        // Nor is it asked what it takes.
        assert!(live_takes(Some(&folder), "workpiece").is_err());
        assert!(live_takes(None, "workpiece").is_err());
        assert!(!job.output.exists());
        assert!(!folder.join("started").exists());
        assert!(!rig.dir.path().join("started").exists());
    }

    #[test]
    fn closing_the_app_stops_a_write_that_is_under_way() {
        let rig = rig(vec![writer()]);
        *rig.fake.chosen.lock().unwrap() = Some(rig.out("part.wpc"));
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        let context = ctx();
        assert!(panel.begin(rig.designs(), "workpiece", None, Locale::En, &context));
        // The fake waits for a cancel, so this returns only because dropping asked for one.
        let until = Instant::now() + Duration::from_secs(120);
        while !matches!(panel.stage, Stage::Writing(_)) && Instant::now() < until {
            panel.receive(&context);
            std::thread::sleep(Duration::from_millis(5));
        }
        let Stage::Writing(Writing { cancel, .. }) = &panel.stage else {
            panic!("the write should be under way");
        };
        let cancel = Arc::clone(cancel);
        drop(panel);
        assert!(cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn the_card_has_german_text() {
        let rig = rig(vec![writer()]);
        let harness = window(&rig, Locale::De);
        harness.get_by_label(i18n::text(Locale::De, Text::ModuleWriteHeading));
        assert_ne!(
            i18n::text(Locale::De, Text::ModuleWriteHeading),
            i18n::text(Locale::En, Text::ModuleWriteHeading)
        );
        harness.get_by_label(&i18n::format(
            Locale::De,
            Text::ModuleWriteButtonAccessible,
            &[("design", "part.step"), ("name", "workpiece")],
        ));
    }

    // -----------------------------------------------------------------------------------------
    // Several designs

    #[test]
    fn several_designs_are_written_one_after_the_other_into_one_folder() {
        let rig = rig(vec![writer()]);
        let second = rig.add("lid.step");
        let third = rig.add("base.step");
        let folder = rig.out("out");
        std::fs::create_dir(&folder).unwrap();
        *rig.fake.chosen.lock().unwrap() = Some(folder.clone());
        rig.works(
            "part.step",
            &folder.join("part.wpc"),
            vec![step("s1", Outcome::Dropped, None)],
        );
        rig.fake
            .results
            .lock()
            .unwrap()
            .insert("lid.step".into(), Err("it could not be read".into()));
        rig.works("base.step", &folder.join("base.wpc"), Vec::new());
        let designs = vec![rig.design.clone(), second, third];
        let mut panel = rig.panel();
        look(&mut panel, &designs);
        press_all(&mut panel, designs.clone());
        // The window asked for a folder, once, and the module was asked once what it takes.
        let asks = rig.fake.asks.lock().unwrap().clone();
        assert_eq!(asks.len(), 1);
        assert!(asks[0].folder);
        assert_eq!(asks[0].title, "Choose the folder for 3 files");
        assert_eq!(rig.fake.asked.load(Ordering::SeqCst), 1);
        // One write each, in the order of the list, and a failure doesn't stop the next one.
        let jobs = rig.jobs();
        let written: Vec<&Path> = jobs.iter().map(|job| job.design.as_path()).collect();
        assert_eq!(written, designs);
        assert_eq!(jobs[1].output, folder.join("lid.wpc"));
        assert!(jobs.iter().all(|job| !job.replace));
        // One result per design.
        let texts: Vec<String> = rows(&panel)
            .iter()
            .map(|row| row_text(Locale::En, row))
            .collect();
        assert_eq!(
            texts,
            [
                "part.step: written, steps that are not mapped: 1",
                "lid.step: not written",
                "base.step: written",
            ]
        );
    }

    #[test]
    fn one_question_asks_about_all_the_files_that_are_there() {
        let rig = rig(vec![writer()]);
        let lid = rig.add("lid.step");
        let base = rig.add("base.step");
        let folder = rig.out("out");
        std::fs::create_dir(&folder).unwrap();
        for name in ["part.wpc", "lid.wpc"] {
            std::fs::write(folder.join(name), "mine").unwrap();
        }
        *rig.fake.chosen.lock().unwrap() = Some(folder.clone());
        let designs = vec![rig.design.clone(), lid, base];
        let ask = |answer: Answer| {
            rig.fake.writes.lock().unwrap().clear();
            for name in ["part", "lid", "base"] {
                rig.works(
                    &format!("{name}.step"),
                    &folder.join(format!("{name}.wpc")),
                    Vec::new(),
                );
            }
            let mut panel = rig.panel();
            look(&mut panel, &designs);
            press_all(&mut panel, designs.clone());
            assert!(matches!(panel.stage, Stage::Asking(..)));
            assert!(
                rig.jobs().is_empty(),
                "nothing is written before the answer"
            );
            panel.answer(answer, &ctx());
            settle(&mut panel);
            panel
        };
        // Cancel writes nothing at all.
        let panel = ask(Answer::Cancel);
        assert!(matches!(panel.stage, Stage::Idle));
        assert!(rig.jobs().is_empty());
        // Keep writes the others and says which were kept.
        let panel = ask(Answer::Keep);
        let jobs = rig.jobs();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].output, folder.join("base.wpc"));
        assert!(!jobs[0].replace);
        let kept = rows(&panel)
            .iter()
            .filter(|row| matches!(row.ended, Ended::Kept(_)))
            .count();
        assert_eq!((kept, rows(&panel).len()), (2, 3));
        // Yes writes all three, and only those that were there may be replaced.
        ask(Answer::Yes);
        let replace: Vec<bool> = rig.jobs().iter().map(|job| job.replace).collect();
        assert_eq!(replace, [true, true, false]);
        assert_eq!(
            std::fs::read_to_string(folder.join("lid.wpc")).unwrap(),
            "mine"
        );
    }

    #[test]
    fn a_stop_keeps_the_files_that_are_finished_and_starts_no_other() {
        let rig = rig(vec![writer()]);
        let lid = rig.add("lid.step");
        let base = rig.add("base.step");
        let folder = rig.out("out");
        std::fs::create_dir(&folder).unwrap();
        *rig.fake.chosen.lock().unwrap() = Some(folder.clone());
        // The first works. The second has no result, so it waits until it is stopped.
        rig.works("part.step", &folder.join("part.wpc"), Vec::new());
        let designs = vec![rig.design.clone(), lid, base];
        let mut panel = rig.panel();
        look(&mut panel, &designs);
        let context = ctx();
        assert!(panel.begin(designs, "workpiece", None, Locale::En, &context));
        let until = Instant::now() + Duration::from_secs(120);
        while Instant::now() < until {
            panel.receive(&context);
            if matches!(&panel.stage, Stage::Writing(writing) if writing.at == 1) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panel.cancel();
        settle(&mut panel);
        assert!(matches!(
            rows(&panel),
            [
                Finished {
                    ended: Ended::Wrote(_),
                    ..
                },
                Finished {
                    ended: Ended::Canceled(_),
                    ..
                },
                Finished {
                    ended: Ended::Canceled(_),
                    ..
                },
            ]
        ));
        assert!(rig.jobs().len() <= 2, "the third was never started");
    }

    #[test]
    fn two_designs_with_one_name_get_two_files_and_no_design_is_ever_the_output() {
        let rig = rig(vec![writer()]);
        let twin = rig.add("other/part.step");
        let plan = Plan {
            designs: vec![rig.design.clone(), twin.clone()],
            left: Vec::new(),
            listed: vec![rig.design.clone(), twin],
            writer: writer(),
            display: "workpiece".into(),
            extension: "wpc".into(),
            locale: Locale::En,
        };
        let names = |plan: &Plan| -> Vec<String> {
            place_many(rig.dir.path(), plan)
                .iter()
                .map(|one| file_name(&one.output))
                .collect()
        };
        assert_eq!(names(&plan), ["part.wpc", "part (2).wpc"]);
        // The module writes the type of the designs, into their own folder.
        let same = Plan {
            extension: "step".into(),
            ..plan
        };
        assert_eq!(names(&same), ["part (2).step", "part (3).step"]);
    }

    #[test]
    fn the_person_chooses_which_designs_are_written() {
        let rig = rig(vec![writer()]);
        let lid = rig.add("lid.step");
        let designs = vec![rig.design.clone(), lid.clone()];
        let mut harness = window_with(&rig, Locale::En, designs);
        harness.get_by_label("Designs to write (2 of 2):");
        let many = "Write 2 designs with the workpiece module. A window opens to choose the folder for the files.";
        harness.get_by_label(many);
        push(&mut harness, "lid.step");
        harness.get_by_label("Designs to write (1 of 2):");
        harness.get_by_label(&button_words("workpiece"));
        push(&mut harness, "Choose none");
        harness.get_by_label("Choose at least one design.");
        push(&mut harness, "Choose all");
        assert_eq!(rig.fake.asked.load(Ordering::SeqCst), 0);
        push(&mut harness, many);
        assert_eq!(rig.fake.asked.load(Ordering::SeqCst), 1);
        // The folder window was closed, so nothing was written.
        assert!(rig.jobs().is_empty());
        assert!(matches!(harness.state().panel.stage, Stage::Idle));
        // The focus is back on the button.
        assert!(harness.get_by_label(many).accesskit_node().is_focused());
    }

    #[test]
    fn several_designs_end_in_the_type_that_was_chosen() {
        let mut several = writer();
        several.writes.push("wpx".into());
        let rig = rig(vec![several]);
        let lid = rig.add("lid.step");
        let folder = rig.out("out");
        std::fs::create_dir(&folder).unwrap();
        *rig.fake.chosen.lock().unwrap() = Some(folder.clone());
        rig.works("part.step", &folder.join("part.wpx"), Vec::new());
        rig.works("lid.step", &folder.join("lid.wpx"), Vec::new());
        let designs = vec![rig.design.clone(), lid];
        let mut panel = rig.panel();
        look(&mut panel, &designs);
        assert!(panel.begin(designs, "workpiece", Some("wpx"), Locale::En, &ctx()));
        settle(&mut panel);
        let outputs: Vec<PathBuf> = rig.jobs().into_iter().map(|job| job.output).collect();
        assert_eq!(outputs, [folder.join("part.wpx"), folder.join("lid.wpx")]);
    }

    // -----------------------------------------------------------------------------------------
    // Assemblies

    #[test]
    fn an_assembly_goes_to_a_module_that_says_it_takes_one() {
        let rig = rig(vec![writer()]);
        rig.assemblies(true);
        let assembly = rig.add("arm.iam");
        let output = rig.out("arm.wpc");
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        rig.works("arm.iam", &output, Vec::new());
        let mut panel = rig.panel();
        look(&mut panel, std::slice::from_ref(&assembly));
        press_all(&mut panel, vec![assembly.clone()]);
        assert!(matches!(only(&panel), Ended::Wrote(_)));
        assert_eq!(rig.jobs()[0].design, assembly);
    }

    #[test]
    fn a_module_that_takes_no_assembly_is_not_given_one_and_the_window_says_so_first() {
        let rig = rig(vec![writer()]);
        let assembly = rig.add("arm.iam");
        let mut harness = window_with(&rig, Locale::En, vec![assembly]);
        // Before the press we don't know, and say so.
        harness.get_by_label_contains("only if it says that it takes assemblies");
        assert_eq!(rig.fake.asked.load(Ordering::SeqCst), 0);
        push(
            &mut harness,
            "Write arm.iam with the workpiece module. A window opens to choose where to save the file.",
        );
        assert!(matches!(only(&harness.state().panel), Ended::Assembly));
        harness.get_by_label_contains("arm.iam was not written. It is an assembly");
        harness.get_by_label_contains("so it can't write this: arm.iam");
        assert_eq!(rig.fake.picks.load(Ordering::SeqCst), 0);
        assert!(rig.jobs().is_empty());
    }

    #[test]
    fn assemblies_among_several_designs_are_left_out_only_after_a_yes() {
        let rig = rig(vec![writer()]);
        let assembly = rig.add("arm.iam");
        let output = rig.out("part.wpc");
        *rig.fake.chosen.lock().unwrap() = Some(output.clone());
        rig.works("part.step", &output, Vec::new());
        let designs = vec![rig.design.clone(), assembly];
        let mut panel = rig.panel();
        look(&mut panel, &designs);
        press_all(&mut panel, designs.clone());
        assert!(matches!(panel.stage, Stage::Leaving(_)));
        assert_eq!(rig.fake.picks.load(Ordering::SeqCst), 0);
        panel.answer(Answer::Cancel, &ctx());
        assert!(matches!(panel.stage, Stage::Idle));
        assert!(rig.jobs().is_empty());
        press_all(&mut panel, designs);
        panel.answer(Answer::Yes, &ctx());
        settle(&mut panel);
        // The one that was left out is still in the result.
        assert!(matches!(
            rows(&panel),
            [
                Finished {
                    ended: Ended::Assembly,
                    ..
                },
                Finished {
                    ended: Ended::Wrote(_),
                    ..
                },
            ]
        ));
        assert_eq!(rig.jobs().len(), 1);
    }

    #[test]
    fn an_assembly_that_only_reading_the_file_shows_is_worded_the_same_way() {
        let rig = rig(vec![writer()]);
        *rig.fake.chosen.lock().unwrap() = Some(rig.out("part.wpc"));
        *rig.fake.result.lock().unwrap() =
            Some(Err(format!("{} in `info`", modules::ASSEMBLY_REFUSED)));
        let mut panel = rig.panel();
        look(&mut panel, &rig.designs());
        press(&mut panel, &rig);
        assert!(matches!(only(&panel), Ended::Assembly));
    }

    #[test]
    fn a_module_that_does_not_answer_is_given_nothing() {
        let rig = rig(vec![writer()]);
        *rig.fake.takes.lock().unwrap() = Err("it took too long".into());
        let mut harness = window(&rig, Locale::En);
        push(&mut harness, &button_words("workpiece"));
        harness.get_by_label(
            "The workpiece module could not tell us what it takes, so nothing was written. it took too long",
        );
        assert_eq!(rig.fake.picks.load(Ordering::SeqCst), 0);
        assert!(rig.jobs().is_empty());
    }

    // -----------------------------------------------------------------------------------------
    // The result

    /// A window with one finished write of these steps.
    fn finished(
        rig: &Rig,
        locale: Locale,
        steps: Vec<StepOutcome>,
    ) -> egui_kittest::Harness<'static, Page> {
        let output = rig.out("part.wpc");
        std::fs::write(&output, "written").unwrap();
        let mut harness = window(rig, locale);
        harness.state_mut().panel.finish(
            "Workpiece".into(),
            vec![Finished::new(
                rig.design.clone(),
                Ended::Wrote(Box::new(wrote(&output, steps, Vec::new(), Kept::Partly))),
            )],
        );
        harness.run_steps(4);
        harness
    }

    #[test]
    fn each_step_opens_and_the_filter_leaves_the_ones_that_are_not_mapped() {
        let rig = rig(vec![writer()]);
        let mut harness = finished(
            &rig,
            Locale::En,
            vec![
                step("s1", Outcome::Mapped, None),
                step("s2", Outcome::Dropped, Some("no lofts yet")),
                step("s3", Outcome::NotReported, None),
            ],
        );
        harness.get_by_label("Step s1: mapped");
        assert!(harness
            .query_by_label("The module's reason: no lofts yet")
            .is_none());
        push(&mut harness, "Step s2: dropped");
        harness.get_by_label("The module's reason: no lofts yet");
        harness.get_by_label("Id in the history: s2");
        push(&mut harness, "Step s3: not reported");
        harness.get_by_label("The module didn't say what became of this step.");
        push(&mut harness, "Show only the steps that are not mapped (2)");
        assert!(harness.query_by_label("Step s1: mapped").is_none());
        // The step that was open is still the one that is open.
        harness.get_by_label("Step s2: dropped");
        harness.get_by_label("The module's reason: no lofts yet");
    }

    #[test]
    fn a_long_list_of_steps_grows_when_asked() {
        let rig = rig(vec![writer()]);
        let steps = (0..STEPS_SHOWN + 3)
            .map(|n| step(&format!("s{n}"), Outcome::Mapped, None))
            .collect();
        let mut harness = finished(&rig, Locale::En, steps);
        let last = format!("Step s{}: mapped", STEPS_SHOWN + 2);
        assert!(harness.query_by_label(&last).is_none());
        // Nothing to filter when every step is mapped.
        assert!(harness
            .query_by_label_contains("Show only the steps")
            .is_none());
        push(&mut harness, "Show more steps (3 left)");
        harness.get_by_label(&last);
    }

    #[test]
    fn the_buttons_of_a_result_show_the_file_copy_the_list_and_save_the_report() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        let mut harness = finished(
            &rig,
            Locale::En,
            vec![step("s1", Outcome::Frozen, Some("why"))],
        );
        push(
            &mut harness,
            &format!("Show {} in its folder", output.display()),
        );
        assert_eq!(*rig.fake.revealed.lock().unwrap(), [output.clone()]);
        *rig.fake.reveal_fails.lock().unwrap() = Some("no file manager".into());
        push(
            &mut harness,
            &format!("Show {} in its folder", output.display()),
        );
        harness.get_by_label("The folder could not be shown. no file manager");
        push(&mut harness, "Copy the list of steps of part.step as text");
        harness.get_by_label("The list is copied.");
        // The report is saved only when asked for, once, and beside the file.
        let report = rig.out("part.wpc.module-write.json");
        assert!(!report.exists());
        let save = format!(
            "Save the module's report beside {} as a JSON file",
            output.display()
        );
        push(&mut harness, &save);
        harness.get_by_label(&format!("The report is saved as {}.", report.display()));
        push(&mut harness, &save);
        assert!(!rig.out("part.wpc.module-write (2).json").exists());
        let saved: Value =
            serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
        assert_eq!(saved["schema"], "dutchman.module-write/1");
        assert_eq!(saved["steps"][0]["outcome"], "frozen");
        assert_eq!(std::fs::read_to_string(&output).unwrap(), "written");
    }

    #[test]
    fn a_report_never_replaces_a_file_and_a_failure_to_save_is_said() {
        let rig = rig(vec![writer()]);
        let output = rig.out("part.wpc");
        let done = wrote(&output, Vec::new(), Vec::new(), Kept::All);
        std::fs::write(report_path(&output), "mine").unwrap();
        let saved = save_report(&done).unwrap();
        assert_eq!(saved, rig.out("part.wpc.module-write (2).json"));
        assert_eq!(
            std::fs::read_to_string(report_path(&output)).unwrap(),
            "mine"
        );
        let nowhere = wrote(&rig.out("gone/part.wpc"), Vec::new(), Vec::new(), Kept::All);
        assert!(save_report(&nowhere).is_err());
    }

    #[test]
    fn the_report_of_the_command_line_is_read_back_as_it_was_written() {
        let read = written_of(&serde_json::json!({
            "schema": "dutchman.module-write/1",
            "ok": true,
            "history": "partly",
            "steps": [
                {"id": "s1", "name": "Pad", "outcome": "mapped"},
                {"id": "s2", "name": null, "outcome": "frozen", "reason": "why"},
                {"id": "s3", "name": "Loft", "outcome": "not_reported"},
                {"id": "s4", "name": "New", "outcome": "a word we don't know"},
            ],
            "notes": [{"severity": "Info", "message": "hello"}],
        }));
        assert_eq!(modules::counts(&read), [1, 1, 0, 2]);
        assert_eq!(read.history, Kept::Partly);
        assert_eq!(read.steps[1].name, None);
        assert_eq!(read.steps[1].reason.as_deref(), Some("why"));
        assert_eq!(
            read.notes,
            [Note {
                severity: Severity::Info,
                message: "hello".into()
            }]
        );
    }

    #[test]
    fn closing_the_result_gives_the_focus_back_to_the_button() {
        let rig = rig(vec![writer()]);
        let mut harness = finished(&rig, Locale::En, Vec::new());
        harness.get_by_label("The design has no steps.");
        push(
            &mut harness,
            i18n::text(Locale::En, Text::ModuleWriteCloseAccessible),
        );
        assert!(matches!(harness.state().panel.stage, Stage::Idle));
        assert!(harness
            .get_by_label(&button_words("workpiece"))
            .accesskit_node()
            .is_focused());
    }

    #[test]
    fn every_ending_is_told_in_words_in_both_languages() {
        let path = PathBuf::from("/x/part.wpc");
        let endings = [
            Ended::Failed {
                output: path.clone(),
                detail: "why".into(),
            },
            Ended::Canceled(path.clone()),
            Ended::Kept(path.clone()),
            Ended::Assembly,
            Ended::TheDesign,
            Ended::ListedDesign(path.clone()),
            Ended::NotStarted("why".into()),
            Ended::Stopped,
        ];
        for locale in [Locale::En, Locale::De] {
            let mut texts = BTreeSet::new();
            for ended in &endings {
                let row = Finished::new(PathBuf::from("/x/part.step"), ended.clone());
                let (text, _) = not_written_text(locale, "Workpiece", &row).unwrap();
                assert!(!text.contains('{'), "{text}");
                texts.insert(text);
                assert!(row_text(locale, &row).starts_with("part.step: "));
            }
            assert_eq!(texts.len(), endings.len(), "each ending has its own words");
            for outcome in [
                Outcome::Mapped,
                Outcome::Frozen,
                Outcome::Dropped,
                Outcome::NotReported,
            ] {
                let step = step("s1", outcome, None);
                texts.insert(step_text(locale, &step, cut));
                assert!(step_details(locale, &step).iter().all(|l| !l.contains('{')));
            }
            assert_eq!(texts.len(), endings.len() + 4);
        }
    }

    #[test]
    fn the_question_for_several_files_is_a_dialog_with_keep_them_focused() {
        let rig = rig(vec![writer()]);
        let lid = rig.add("lid.step");
        let folder = rig.out("out");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("lid.wpc"), "mine").unwrap();
        *rig.fake.chosen.lock().unwrap() = Some(folder.clone());
        for locale in [Locale::En, Locale::De] {
            let designs = vec![rig.design.clone(), lid.clone()];
            let mut harness = window_with(&rig, locale, designs);
            let write = i18n::format(
                locale,
                Text::ModuleWriteButtonManyAccessible,
                &[("count", "2"), ("name", "workpiece")],
            );
            push(&mut harness, &write);
            harness.get_by_label(i18n::text(locale, Text::ModuleWriteAskBodyMany));
            harness.get_by_label(&folder.join("lid.wpc").display().to_string());
            let keep = i18n::format(
                locale,
                Text::ModuleWriteKeepManyAccessible,
                &[("count", "1")],
            );
            assert!(harness.get_by_label(&keep).accesskit_node().is_focused());
            // Escape writes nothing, and the focus goes back.
            harness.key_press(egui::Key::Escape);
            harness.run_steps(4);
            assert!(matches!(harness.state().panel.stage, Stage::Idle));
            assert!(rig.jobs().is_empty());
            assert!(harness.get_by_label(&write).accesskit_node().is_focused());
        }
    }

    #[test]
    fn the_button_for_one_design_left_has_no_number() {
        for locale in [Locale::En, Locale::De] {
            let (label, words) = leave_go(locale, 1);
            assert!(!label.contains('1') && !words.contains('1'), "{label}");
            let (label, words) = leave_go(locale, 2);
            assert!(label.contains('2') && words.contains('2'), "{label}");
        }
    }
}
