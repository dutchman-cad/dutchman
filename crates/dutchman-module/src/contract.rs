//! What Dutchman asks of a module, and the command line that answers it.
//!
//! A module is a program named `dutchman-<name>`. Implement [`Module`], and call [`main`] from the
//! program's `main`. It answers these commands:
//!
//! | Command | What happens |
//! |---|---|
//! | `info --json` | Checks [`Module::info`] and prints it. |
//! | `write FOLDER --out FILE --json` | Reads the folder, calls [`Module::write`], and prints what became of each step. |
//! | `read FILE --out FOLDER --json` | Calls [`Module::read`]. |
//!
//! Each prints one JSON object on standard output. When something fails, the object has
//! `"ok": false` and a `message` for the person, and the program ends with a status other than 0.
//! That object is all there may be: a module must not print to standard output itself. Use
//! [`Report::note`] for the person, and standard error for a log.
//! `docs/modules.md` has the whole contract.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::Serialize;
use serde_json::{json, Value};

use crate::history::History;
use crate::{Error, Handover, Id};

const INFO_SCHEMA: &str = "dutchman.module-info/1";
const WRITTEN_SCHEMA: &str = "dutchman.module-written/1";
/// The version of the module interface.
const INTERFACE: u32 = 1;
/// The limits of Dutchman, which refuses or cuts what is over them.
const MAX_REPLY_BYTES: usize = 16 * 1024 * 1024;
const MAX_REASON: usize = 500;
const MAX_NOTE: usize = 1000;
const MAX_NOTES: usize = 1000;

const USAGE: &str = "Use `info --json`, `write FOLDER --out FILE --json`, or `read FILE --out \
                     FOLDER --json`. Dutchman runs these for you: dutchman module write DESIGN \
                     --with MODULE";

/// A module: what it is, and what it does.
///
/// No method may print to standard output, also not from another thread or through a library.
/// [`main`] prints the reply there, and Dutchman reads all of it as one JSON object. Standard error
/// is free for a log.
///
/// ```
/// use std::path::Path;
/// use dutchman_module::{Error, Handover, Info, Module, Report};
///
/// struct StepCount;
///
/// impl Module for StepCount {
///     fn info(&self) -> Info {
///         Info::new("stepcount", "0.1.0").writes(&["txt"])
///     }
///
///     fn write(&self, design: &Handover, out: &Path, report: &mut Report) -> Result<(), Error> {
///         std::fs::write(out, format!("{} steps\n", design.history().steps.len()))?;
///         report.note_info("Only the number of steps is in the file.");
///         Ok(())
///     }
/// }
/// ```
pub trait Module {
    /// Who the module is, and which files it reads and writes. It has to be quick, and it must not
    /// write files.
    fn info(&self) -> Info;

    /// Writes the design to the file `out`, and says in `report` what became of each step.
    ///
    /// Write only that file. A step you say nothing about is reported as dropped. When the design
    /// can't be written at all, return an error: Dutchman shows its message to the person.
    fn write(&self, design: &Handover, out: &Path, report: &mut Report) -> Result<(), Error>;

    /// Reads `file` and writes a placed-parts package into the folder `out`: a `manifest.json`
    /// and the model files it names. [`Package`](crate::package::Package) makes the
    /// manifest.
    ///
    /// Only a module whose [`Info`] says what it [`reads`](Info::reads) is asked to.
    fn read(&self, file: &Path, out: &Path) -> Result<(), Error> {
        let _ = (file, out);
        Err("This module doesn't read files.".into())
    }
}

/// Who a module is. Dutchman is strict about these fields, and so is [`check`](Self::check).
///
/// ```
/// use dutchman_module::Info;
/// let info = Info::new("workpiece", "0.3.0")
///     .display_name("Workpiece")
///     .writes(&["wpc"])
///     .author("A. Person")
///     .homepage("https://example.com/workpiece");
/// assert!(info.check().is_ok());
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    name: String,
    version: String,
    display_name: Option<String>,
    reads: Vec<String>,
    writes: Vec<String>,
    assemblies: bool,
    author: Option<String>,
    homepage: Option<String>,
}

impl Info {
    /// A module with this name and version.
    ///
    /// The name is the one in the program's file name, `dutchman-<name>`. The version is a
    /// [SemVer](https://semver.org) version, for example `env!("CARGO_PKG_VERSION")`.
    ///
    /// ```
    /// use dutchman_module::Info;
    /// assert!(Info::new("workpiece", "0.3.0").check().is_ok());
    /// assert!(Info::new("Work Piece", "0.3.0").check().is_err());
    /// ```
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
            display_name: None,
            reads: Vec::new(),
            writes: Vec::new(),
            assemblies: false,
            author: None,
            homepage: None,
        }
    }

    /// The name people see. At most 80 characters.
    ///
    /// ```
    /// let info = dutchman_module::Info::new("workpiece", "0.3.0").display_name("Workpiece");
    /// assert_eq!(info.to_json()["display_name"], "Workpiece");
    /// ```
    #[must_use]
    pub fn display_name(mut self, name: impl Into<String>) -> Self {
        self.display_name = Some(name.into());
        self
    }

    /// The extensions it reads, without a dot in front, such as `boxes`. It needs a
    /// [`Module::read`].
    ///
    /// ```
    /// let info = dutchman_module::Info::new("boxes", "0.1.0").reads(&["boxes"]);
    /// assert_eq!(info.to_json()["extensions"][0], "boxes");
    /// ```
    #[must_use]
    pub fn reads(mut self, extensions: &[&str]) -> Self {
        self.reads = extensions.iter().map(|&one| one.to_owned()).collect();
        self
    }

    /// The extensions it writes, without a dot in front, such as `wpc`.
    ///
    /// ```
    /// let info = dutchman_module::Info::new("workpiece", "0.3.0").writes(&["wpc"]);
    /// assert_eq!(info.to_json()["writes"][0], "wpc");
    /// ```
    #[must_use]
    pub fn writes(mut self, extensions: &[&str]) -> Self {
        self.writes = extensions.iter().map(|&one| one.to_owned()).collect();
        self
    }

    /// Says that it takes assemblies. Without this, it gets single parts only.
    ///
    /// ```
    /// let info = dutchman_module::Info::new("workpiece", "0.3.0").takes_assemblies();
    /// assert_eq!(info.to_json()["assemblies"], true);
    /// ```
    #[must_use]
    pub fn takes_assemblies(mut self) -> Self {
        self.assemblies = true;
        self
    }

    /// Who made it. At most 120 characters.
    ///
    /// ```
    /// let info = dutchman_module::Info::new("workpiece", "0.3.0").author("A. Person");
    /// assert_eq!(info.to_json()["author"], "A. Person");
    /// ```
    #[must_use]
    pub fn author(mut self, author: impl Into<String>) -> Self {
        self.author = Some(author.into());
        self
    }

    /// Its web page. It starts with `https://` or `http://`, and has at most 300 characters.
    ///
    /// ```
    /// use dutchman_module::Info;
    /// assert!(Info::new("workpiece", "0.3.0").homepage("example.com").check().is_err());
    /// ```
    #[must_use]
    pub fn homepage(mut self, address: impl Into<String>) -> Self {
        self.homepage = Some(address.into());
        self
    }

    /// Checks each field by Dutchman's rules, and says what to change.
    ///
    /// It doesn't check whether Dutchman already uses the name itself. `dutchman module check`
    /// does.
    ///
    /// ```
    /// use dutchman_module::Info;
    /// let error = Info::new("workpiece", "3").check().unwrap_err();
    /// assert!(error.to_string().contains("SemVer"));
    /// ```
    pub fn check(&self) -> Result<(), Error> {
        let mut letters = self.name.chars();
        let good_name = letters.next().is_some_and(|c| c.is_ascii_lowercase())
            && letters.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            && self.name.len() <= 40
            && !self.name.ends_with('-');
        if !good_name {
            return Err(format!(
                "the module's name {:?} needs 1 to 40 lowercase letters, digits, and hyphens, \
                 starting with a letter and not ending in a hyphen",
                self.name
            )
            .into());
        }
        if !is_semver(&self.version) {
            return Err(format!(
                "the module's version {:?} is not a SemVer version, such as 0.3.0",
                self.version
            )
            .into());
        }
        extensions(&self.reads, "reads")?;
        extensions(&self.writes, "writes")?;
        text("display name", self.display_name.as_deref(), 80)?;
        text("author", self.author.as_deref(), 120)?;
        text("homepage", self.homepage.as_deref(), 300)?;
        let address = self.homepage.as_deref().unwrap_or("https://");
        if !address.starts_with("https://") && !address.starts_with("http://") {
            return Err("the module's homepage has to start with https:// or http://".into());
        }
        Ok(())
    }

    /// The answer to `info --json`.
    ///
    /// ```
    /// let info = dutchman_module::Info::new("workpiece", "0.3.0").to_json();
    /// assert_eq!(info["schema"], "dutchman.module-info/1");
    /// ```
    pub fn to_json(&self) -> Value {
        let mut info = json!({
            "schema": INFO_SCHEMA,
            "name": self.name,
            "version": self.version,
            "interface": INTERFACE,
            "extensions": self.reads,
            "writes": self.writes,
            "assemblies": self.assemblies,
        });
        if let Some(fields) = info.as_object_mut() {
            let stated = [
                ("display_name", &self.display_name),
                ("author", &self.author),
                ("homepage", &self.homepage),
            ];
            for (field, value) in stated {
                if let Some(value) = value {
                    fields.insert(field.to_owned(), json!(value));
                }
            }
        }
        info
    }
}

fn text(what: &str, value: Option<&str>, most: usize) -> Result<(), Error> {
    let Some(value) = value else {
        return Ok(());
    };
    if value.chars().count() > most || value.chars().any(char::is_control) {
        return Err(format!(
            "the module's {what} needs at most {most} characters, without line breaks or other \
             control characters"
        )
        .into());
    }
    Ok(())
}

fn extensions(list: &[String], what: &str) -> Result<(), Error> {
    if list.len() > 64 {
        return Err(format!("the module {what} more than 64 extensions").into());
    }
    for one in list {
        let good = (1..=16).contains(&one.len())
            && one
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.')
            && !one.starts_with('.')
            && !one.ends_with('.')
            && !one.contains("..");
        if !good {
            return Err(format!(
                "the extension {one:?} needs 1 to 16 of a-z, 0-9, and dots, without a dot at \
                 either end"
            )
            .into());
        }
        if what == "writes" && (one == "sc" || one == "solidcraft") {
            return Err(
                format!("a module can't write {one:?} files: Dutchman writes them itself").into(),
            );
        }
    }
    Ok(())
}

/// Whether this is `MAJOR.MINOR.PATCH`, with an optional `-pre.release` and `+build`.
fn is_semver(version: &str) -> bool {
    let word =
        |one: &str| !one.is_empty() && one.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let digits = |one: &str| !one.is_empty() && one.chars().all(|c| c.is_ascii_digit());
    let no_zero_first = |one: &str| one == "0" || !one.starts_with('0');
    let (rest, build) = match version.split_once('+') {
        Some((rest, build)) => (rest, Some(build)),
        None => (version, None),
    };
    let (core, before) = match rest.split_once('-') {
        Some((core, before)) => (core, Some(before)),
        None => (rest, None),
    };
    core.split('.').count() == 3
        && core
            .split('.')
            .all(|one| digits(one) && no_zero_first(one) && one.parse::<u64>().is_ok())
        && before.is_none_or(|before| {
            before
                .split('.')
                .all(|one| word(one) && (!digits(one) || no_zero_first(one)))
        })
        && build.is_none_or(|build| build.split('.').all(word))
}

/// What became of a step.
///
/// ```
/// use dutchman_module::contract::Outcome;
/// // The worse one stands when a step is reported twice.
/// assert!(Outcome::Mapped < Outcome::Dropped);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// It is a step in the file.
    Mapped,
    /// Its result is in the file as imported geometry.
    Frozen,
    /// It is not in the file.
    Dropped,
}

/// How much of the history is in the file.
///
/// ```
/// use dutchman_module::contract::Kept;
/// assert_eq!(serde_json::to_value(Kept::All)?, "kept");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum Kept {
    /// All of it.
    #[serde(rename = "kept")]
    All,
    /// Some of it.
    #[serde(rename = "partly")]
    Partly,
    /// None of it. The file holds the shape only.
    #[serde(rename = "none")]
    None,
}

/// How much a note matters.
///
/// ```
/// use dutchman_module::contract::Severity;
/// assert_eq!(serde_json::to_value(Severity::Degraded)?, "Degraded");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Severity {
    /// Nothing was lost.
    Info,
    /// Something was approximated.
    Degraded,
    /// Something was left out.
    Dropped,
}

#[derive(Clone, Debug)]
struct Line {
    id: Id,
    /// Why nobody can map the step: Dutchman could not read it, or this crate doesn't know it or a
    /// part of it.
    unread: Option<String>,
    said: Option<(Outcome, String)>,
}

/// What a module says about its work: the outcome of each step, and notes.
///
/// Every step of the history is reported exactly once, whatever the module says:
///
/// - A step it doesn't mention is dropped, with a reason that says so. It is never mapped.
/// - A step it calls mapped but that has an
///   [`unread_reason`](crate::history::Operation::unread_reason) is dropped, with that reason.
///   Dutchman could not read it, or it has a kind in it that this crate doesn't know.
/// - When it reports a step twice, the worse outcome stands.
/// - A step that isn't in the history becomes a note.
///
/// ```
/// use dutchman_module::{history::History, Report};
/// let history = History::from_json(br#"{"schema": "dutchman.history/1",
///     "source": {"format": "x"}, "units": {"length": "mm", "angle": "rad"}, "state": "read",
///     "parameters": [], "sketches": [], "bodies": [], "notes": [], "steps": [
///         {"id": "s1", "name": "A", "suppressed": null, "rolled_back": false,
///          "operation": {"kind": "stored_shape"}},
///         {"id": "s2", "name": "B", "suppressed": null, "rolled_back": false,
///          "operation": {"kind": "stored_shape"}}]}"#)?;
/// let mut report = Report::new(&history);
/// report.mapped("s1");
/// let reply = report.to_json();
/// assert_eq!(reply["history"], "partly");
/// assert_eq!(reply["steps"][1]["outcome"], "dropped"); // Nothing was said about s2.
/// # Ok::<(), dutchman_module::Error>(())
/// ```
#[derive(Clone, Debug)]
pub struct Report {
    lines: Vec<Line>,
    /// Where each id is in `lines`.
    places: HashMap<Id, usize>,
    notes: Vec<(Severity, String)>,
    notes_left_out: usize,
    at_most: Kept,
}

impl Report {
    /// An empty report on the steps of this history.
    ///
    /// [`main`] makes one for you. Make one yourself in a test of your own writer.
    ///
    /// ```
    /// # use dutchman_module::{history::History, Report};
    /// # let history = History::from_json(br#"{"schema": "dutchman.history/1",
    /// #     "source": {"format": "x"}, "units": {"length": "mm", "angle": "rad"}, "state": "none",
    /// #     "parameters": [], "sketches": [], "steps": [], "bodies": [], "notes": []}"#)?;
    /// assert_eq!(Report::new(&history).to_json()["history"], "none");
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn new(history: &History) -> Self {
        let mut report = Self {
            lines: Vec::with_capacity(history.steps.len()),
            places: HashMap::with_capacity(history.steps.len()),
            notes: Vec::new(),
            notes_left_out: 0,
            at_most: Kept::All,
        };
        for step in &history.steps {
            let unread = step.operation.unread_reason();
            let next = report.lines.len();
            let place = *report.places.entry(step.id.clone()).or_insert(next);
            match report.lines.get_mut(place) {
                // An id that is there twice gets one line, which can't be better than either.
                Some(line) => line.unread = line.unread.take().or(unread),
                None => report.lines.push(Line {
                    id: step.id.clone(),
                    unread,
                    said: None,
                }),
            }
        }
        report
    }

    /// The step is a step in the file.
    ///
    /// ```
    /// # use dutchman_module::{Handover, Report};
    /// fn write_steps(design: &Handover, report: &mut Report) {
    ///     for step in &design.history().steps {
    ///         report.mapped(&step.id);
    ///     }
    /// }
    /// ```
    pub fn mapped(&mut self, step: &str) {
        self.say(step, Outcome::Mapped, String::new());
    }

    /// The step's result is in the file as imported geometry, and `reason` says why. Dutchman
    /// shows the reason to the person.
    ///
    /// ```
    /// # fn example(report: &mut dutchman_module::Report) {
    /// report.frozen("s2", "The result is kept as imported geometry.");
    /// # }
    /// ```
    pub fn frozen(&mut self, step: &str, reason: impl Into<String>) {
        self.say(step, Outcome::Frozen, reason.into());
    }

    /// The step is not in the file, and `reason` says why. Dutchman shows the reason to the
    /// person.
    ///
    /// ```
    /// # fn example(report: &mut dutchman_module::Report) {
    /// report.dropped("s3", "Lofts are not supported yet.");
    /// # }
    /// ```
    pub fn dropped(&mut self, step: &str, reason: impl Into<String>) {
        self.say(step, Outcome::Dropped, reason.into());
    }

    fn say(&mut self, step: &str, outcome: Outcome, reason: String) {
        let line = self
            .places
            .get(step)
            .copied()
            .and_then(|place| self.lines.get_mut(place));
        let Some(line) = line else {
            let step = clip(step, 200);
            self.note(
                Severity::Degraded,
                format!("The module reported a step that is not in the history: {step}"),
            );
            return;
        };
        let (outcome, reason) = match (&line.unread, outcome) {
            (Some(why), Outcome::Mapped) => (Outcome::Dropped, why.clone()),
            _ => (outcome, reason),
        };
        if line
            .said
            .as_ref()
            .is_none_or(|(before, _)| outcome > *before)
        {
            line.said = Some((outcome, reason));
        }
    }

    /// Adds a note for the person.
    ///
    /// Dutchman takes at most 1,000 notes of at most 1,000 characters. A longer one is cut, and
    /// the last note then says how many were left out.
    ///
    /// ```
    /// use dutchman_module::contract::Severity;
    /// # fn example(report: &mut dutchman_module::Report) {
    /// report.note(Severity::Degraded, "Fillet sizes were rounded to 0.01 mm.");
    /// # }
    /// ```
    pub fn note(&mut self, severity: Severity, message: impl Into<String>) {
        // One place stays free for the note about the rest.
        if self.notes.len() + 1 >= MAX_NOTES {
            self.notes_left_out = self.notes_left_out.saturating_add(1);
            return;
        }
        self.notes.push((severity, clip(&message.into(), MAX_NOTE)));
    }

    /// Adds a [`Severity::Info`] note: nothing was lost.
    ///
    /// ```
    /// # fn example(report: &mut dutchman_module::Report) {
    /// report.note_info("Colors are in the file too.");
    /// # }
    /// ```
    pub fn note_info(&mut self, message: impl Into<String>) {
        self.note(Severity::Info, message);
    }

    /// Says that no more than this much of the history is in the file, for a module that maps
    /// every step but still loses something, such as the parameters.
    ///
    /// Without it, the history is [`Kept::All`] when every step is mapped, [`Kept::Partly`] when
    /// some are, and [`Kept::None`] when no step is.
    ///
    /// ```
    /// use dutchman_module::contract::Kept;
    /// # fn example(report: &mut dutchman_module::Report) {
    /// report.keeps_at_most(Kept::Partly);
    /// # }
    /// ```
    pub fn keeps_at_most(&mut self, kept: Kept) {
        self.at_most = self.at_most.max(kept);
    }

    /// The reply to a `write` that worked.
    ///
    /// ```
    /// # use dutchman_module::{history::History, Report};
    /// # let history = History::from_json(br#"{"schema": "dutchman.history/1",
    /// #     "source": {"format": "x"}, "units": {"length": "mm", "angle": "rad"}, "state": "none",
    /// #     "parameters": [], "sketches": [], "steps": [], "bodies": [], "notes": []}"#)?;
    /// let mut report = Report::new(&history);
    /// report.note_info("The file holds the shape only.");
    /// assert_eq!(report.to_json()["notes"][0]["severity"], "Info");
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn to_json(&self) -> Value {
        let mut mapped = 0;
        let mut steps = Vec::with_capacity(self.lines.len());
        for line in &self.lines {
            let (outcome, reason) = match (&line.said, &line.unread) {
                (Some((outcome, reason)), _) => (*outcome, reason.as_str()),
                (None, Some(why)) => (Outcome::Dropped, why.as_str()),
                (None, None) => (
                    Outcome::Dropped,
                    "The module did not say what became of this step.",
                ),
            };
            if outcome == Outcome::Mapped {
                mapped += 1;
                steps.push(json!({"id": line.id, "outcome": outcome}));
                continue;
            }
            let reason = if reason.trim().is_empty() {
                "The module gave no reason.".to_owned()
            } else {
                clip(reason, MAX_REASON)
            };
            steps.push(json!({"id": line.id, "outcome": outcome, "reason": reason}));
        }
        let kept = match mapped {
            0 => Kept::None,
            all if all == self.lines.len() => Kept::All,
            _ => Kept::Partly,
        };
        let mut notes: Vec<Value> = self
            .notes
            .iter()
            .map(|(severity, message)| json!({"severity": severity, "message": message}))
            .collect();
        if self.notes_left_out > 0 {
            let message = format!("{} more notes were left out.", self.notes_left_out);
            notes.push(json!({"severity": Severity::Info, "message": message}));
        }
        json!({
            "schema": WRITTEN_SCHEMA,
            "ok": true,
            "history": kept.max(self.at_most),
            "steps": steps,
            "notes": notes,
        })
    }
}

/// The text on one line and at most `most` characters long.
fn clip(text: &str, most: usize) -> String {
    let mut line = text
        .trim()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c });
    let short: String = line.by_ref().take(most).collect();
    if line.next().is_none() {
        return short;
    }
    let mut cut: String = short.chars().take(most.saturating_sub(3)).collect();
    cut.push_str("...");
    cut
}

/// The whole `main` of a module: it reads the program's arguments, does what they say, prints the
/// reply, and gives the exit status.
///
/// ```no_run
/// # use std::path::Path;
/// use dutchman_module::{Error, Handover, Info, Module, Report};
/// # struct Mine;
/// # impl Module for Mine {
/// #     fn info(&self) -> Info { Info::new("mine", "0.1.0") }
/// #     fn write(&self, _: &Handover, _: &Path, _: &mut Report) -> Result<(), Error> { Ok(()) }
/// # }
/// fn main() -> std::process::ExitCode {
///     dutchman_module::main(&Mine)
/// }
/// ```
pub fn main<M: Module + ?Sized>(module: &M) -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if on_stdout(module, &args) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Standard output is passed on without its lock, so it is locked only while the reply is printed.
/// With the lock held for the whole run, a module that prints from a second thread would wait
/// forever.
fn on_stdout<M: Module + ?Sized>(module: &M, args: &[OsString]) -> bool {
    run(module, args, &mut std::io::stdout())
}

/// What [`main`] does, with arguments and an output of your own, for tests. The arguments are
/// without the program's name. It says whether everything worked.
///
/// ```
/// # use std::path::Path;
/// use dutchman_module::{run, Error, Handover, Info, Module, Report};
/// # struct Mine;
/// # impl Module for Mine {
/// #     fn info(&self) -> Info { Info::new("mine", "0.1.0") }
/// #     fn write(&self, _: &Handover, _: &Path, _: &mut Report) -> Result<(), Error> { Ok(()) }
/// # }
/// let mut printed = Vec::new();
/// assert!(run(&Mine, &["info".into(), "--json".into()], &mut printed));
/// let info: serde_json::Value = serde_json::from_slice(&printed)?;
/// assert_eq!(info["name"], "mine");
/// # Ok::<(), serde_json::Error>(())
/// ```
pub fn run<M: Module + ?Sized>(module: &M, args: &[OsString], output: &mut dyn Write) -> bool {
    let reply = answer(module, args).and_then(|reply| {
        let text = reply.to_string();
        if text.len() >= MAX_REPLY_BYTES {
            return Err(
                "The report on this design is over 16 MiB, the most Dutchman reads.".into(),
            );
        }
        Ok(text)
    });
    let (text, worked) = match reply {
        Ok(text) => (text, true),
        Err(error) => {
            let message = clip(&error.to_string(), MAX_NOTE);
            (json!({"ok": false, "message": message}).to_string(), false)
        }
    };
    let printed = writeln!(output, "{text}").and_then(|()| output.flush());
    worked && printed.is_ok()
}

fn answer<M: Module + ?Sized>(module: &M, args: &[OsString]) -> Result<Value, Error> {
    let (command, rest) = args.split_first().ok_or(USAGE)?;
    match command.to_str() {
        Some("info") => {
            if rest.iter().any(|arg| arg.to_str() != Some("--json")) {
                return Err(USAGE.into());
            }
            let info = module.info();
            info.check()?;
            Ok(info.to_json())
        }
        Some("write") => write(module, &Asked::parse(rest)?),
        Some("read") => read(module, &Asked::parse(rest)?),
        _ => Err(USAGE.into()),
    }
}

/// The arguments of `write` and `read`.
struct Asked {
    input: PathBuf,
    out: PathBuf,
}

impl Asked {
    fn parse(args: &[OsString]) -> Result<Self, Error> {
        let (mut input, mut out) = (None, None);
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let (place, value) = match arg.to_str() {
                Some("--json") => continue,
                Some("--out") => {
                    let value = args.next().ok_or("--out needs a path after it")?;
                    (&mut out, value)
                }
                Some(option) if option.starts_with("--") => {
                    return Err(
                        format!("This module doesn't know the option {option}. {USAGE}").into(),
                    )
                }
                _ => (&mut input, arg),
            };
            if place.replace(PathBuf::from(value)).is_some() {
                return Err(format!("Only one file can be asked for at a time. {USAGE}").into());
            }
        }
        match (input, out) {
            (Some(input), Some(out)) => Ok(Self { input, out }),
            _ => Err(USAGE.into()),
        }
    }
}

/// Refuses a file whose name has none of these extensions.
fn takes(path: &Path, extensions: &[String], what: &str) -> Result<(), Error> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = name.to_lowercase();
    if extensions
        .iter()
        .any(|extension| name.ends_with(&format!(".{extension}")))
    {
        return Ok(());
    }
    if extensions.is_empty() {
        return Err(format!("This module {what} no files.").into());
    }
    Err(format!(
        "This module {what} only .{}, not {name:?}.",
        extensions.join(", .")
    )
    .into())
}

fn write<M: Module + ?Sized>(module: &M, asked: &Asked) -> Result<Value, Error> {
    let info = module.info();
    info.check()?;
    takes(&asked.out, &info.writes, "writes")?;
    let shown = asked.out.display();
    if fs::symlink_metadata(&asked.out).is_ok() {
        return Err(format!("{shown} is already there. Name a new file.").into());
    }
    let design = Handover::open(&asked.input)?;
    if design.assembly().is_some() && !info.assemblies {
        return Err("This module doesn't take assemblies. Use one of the part files.".into());
    }
    let beside = match asked.out.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let beside = fs::canonicalize(beside).map_err(|err| Error::from(err).at(beside.display()))?;
    if beside.starts_with(design.folder()) {
        return Err(
            format!("{shown} is in the folder this module reads. Name another one.").into(),
        );
    }
    let mut report = Report::new(design.history());
    module.write(&design, &asked.out, &mut report)?;
    has_content(&asked.out)?;
    Ok(report.to_json())
}

fn read<M: Module + ?Sized>(module: &M, asked: &Asked) -> Result<Value, Error> {
    let info = module.info();
    info.check()?;
    takes(&asked.input, &info.reads, "reads")?;
    let shown = asked.input.display();
    let about = |err: std::io::Error| Error::from(err).at(&shown);
    if !fs::metadata(&asked.input).map_err(about)?.is_file() {
        return Err(format!("{shown}: this is not a regular file").into());
    }
    if !asked.out.is_dir() {
        return Err(format!("{}: this is not a folder", asked.out.display()).into());
    }
    module.read(&asked.input, &asked.out)?;
    has_content(&asked.out.join(crate::folder::MANIFEST))?;
    Ok(json!({"ok": true}))
}

/// A module that says it worked has to have written its file. Dutchman checks the same.
fn has_content(path: &Path) -> Result<(), Error> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Err(format!("The module finished but did not write {name}.").into());
    };
    if !meta.is_file() {
        return Err(format!("The module made {name}, but not as a regular file.").into());
    }
    if meta.len() == 0 {
        return Err(format!("The module finished but left {name} empty.").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use super::*;

    /// A module that prints from a second thread, and waits for it.
    struct Chatty {
        printed: Cell<bool>,
    }

    impl Module for Chatty {
        fn info(&self) -> Info {
            let (done, wait) = mpsc::channel();
            // It isn't joined: when it can't print, the test has to fail and not hang.
            thread::spawn(move || {
                let printed = writeln!(std::io::stdout(), "from a second thread").is_ok();
                let _ = done.send(printed);
            });
            let printed = wait.recv_timeout(Duration::from_secs(20));
            self.printed.set(printed == Ok(true));
            Info::new("chatty", "1.0.0")
        }

        fn write(&self, _: &Handover, _: &Path, _: &mut Report) -> Result<(), Error> {
            Ok(())
        }
    }

    #[test]
    fn a_second_thread_can_print_while_the_module_works() {
        let module = Chatty {
            printed: Cell::new(false),
        };
        assert!(on_stdout(&module, &["info".into(), "--json".into()]));
        assert!(module.printed.get(), "standard output was locked");
    }
}
