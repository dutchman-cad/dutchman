//! Modules in general: programs named `dutchman-<name>` that Dutchman can list and run, and
//! modules that write another program's files.
//!
//! The electronics module keeps its own, older code in [`crate::module`]. This is for the
//! others. Dutchman never starts one of its own accord: a module runs only when the person names it
//! ([`find`]) or installs it. Listing them ([`programs_in`]) starts nothing.
//!
//! A module answers `info --json` ([`info`]) and, if it writes, `write <folder> --out <file>
//! --json` ([`write`]). The contract is in docs/modules.md.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;

use crate::module_folder::ModuleFolder;
use crate::module_process::{
    cannot_start, clip, detail, limit_words, lossy, over_limit, printable, run_with, status_words,
    Options, Watch, MAX_OUTPUT_BYTES, MAX_STDOUT_BYTES,
};
use crate::{Error, Model, Report, Severity, Stage};

/// The schema name of a module's answer to `info --json`.
pub const INFO_SCHEMA: &str = "dutchman.module-info/1";
/// The schema name of a writing module's reply.
pub const WRITTEN_SCHEMA: &str = "dutchman.module-written/1";
/// The module interface this Dutchman speaks.
pub const INTERFACE: u64 = 1;

/// How long `info` may take.
const INFO_TIMEOUT: Duration = Duration::from_secs(15);
/// The most of an `info` reply Dutchman reads.
const INFO_REPLY_BYTES: u64 = 1 << 20;
/// The most `info` may leave in its working folder.
const INFO_SCRATCH_BYTES: u64 = 64 << 20;
/// The most extensions a module may list.
const MAX_EXTENSIONS: usize = 64;
/// The longest extension, in characters.
const MAX_EXTENSION_CHARS: usize = 16;
/// The most modules listed.
const MAX_INSTALLED: usize = 200;
/// The most directory entries looked at when listing modules.
const MAX_SCANNED: usize = 10_000;
/// The longest name a module may have.
const MAX_NAME_CHARS: usize = 40;
/// The most of `history.json` Dutchman reads to know the step ids.
const MAX_HISTORY_BYTES: u64 = 256 << 20;
/// The longest reason a module gives for a step, in characters.
const MAX_REASON_CHARS: usize = 500;
/// The longest note a module gives, in characters, and the most notes kept.
const MAX_NOTE_CHARS: usize = 1000;
const MAX_NOTES: usize = 1000;
/// The most entries a module's output folder may hold before it is refused outright.
const MAX_FOLDER_ENTRIES: usize = 1000;

/// Names that are not modules: tools Dutchman already owns and its own subcommands. A program
/// with one of these names is never asked anything.
const RESERVED: &[&str] = &[
    // Tools and programs Dutchman ships or dispatches to.
    "electronics",
    "print",
    "printers",
    "pilot",
    "fixtures",
    "mcp",
    "web",
    "serve",
    "sync",
    "gui",
    "launcher",
    "multicall",
    "telemetry",
    "plugin",
    "dxf",
    "freecad",
    "solidworks",
    "solidcraft",
    "onshape",
    // Built-in subcommands.
    "version",
    "from-solidcraft",
    "batch-report",
    "preflight",
    "report",
    "doctor",
    "investigate",
    "repro",
    "diagnose",
    "watch",
    "addin",
    "module",
    "convert",
    "convert-all",
    "formats",
    "layers",
    "contents",
    "inspect",
    "help",
];

/// What a module says about itself in `info --json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleInfo {
    /// The name in `dutchman-<name>`.
    pub name: String,
    /// A name for people, when the module gives one.
    pub display_name: Option<String>,
    pub version: semver::Version,
    pub interface: u64,
    /// The extensions it reads, lowercase, without the dot.
    pub reads: Vec<String>,
    /// The extensions it writes, lowercase, without the dot.
    pub writes: Vec<String>,
    /// Whether it takes an assembly: a folder per part and an `assembly.json`.
    pub assemblies: bool,
    /// Whether it wants the shape after each step, where the file stores it.
    pub step_shapes: bool,
    pub author: Option<String>,
    pub homepage: Option<String>,
}

/// Whether `name` can be a module's name: a lowercase letter, then lowercase letters, digits and
/// hyphens, 40 characters at most, no hyphen at the end, and not one Dutchman already uses.
pub fn valid_name(name: &str) -> bool {
    well_formed(name) && !RESERVED.contains(&name)
}

fn well_formed(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.ends_with('-')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub(crate) fn label(name: &str) -> String {
    format!("{name} module")
}

/// The file name of the module `name` on this system.
fn file_name(name: &str) -> String {
    format!("dutchman-{name}{}", std::env::consts::EXE_SUFFIX)
}

/// The module name in a program's file name: `dutchman-workpiece` (or `.exe`) is `workpiece`.
/// Reserved names are refused.
pub fn program_name(program: &Path) -> Result<String, String> {
    let file = program
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| format!("{}: the file name is not text", program.display()))?;
    let stem = if cfg!(windows) {
        let lower = file.to_ascii_lowercase();
        match lower.strip_suffix(".exe") {
            Some(stem) => file.get(..stem.len()).unwrap_or(file),
            None => file,
        }
    } else {
        file
    };
    let name = stem.strip_prefix("dutchman-").unwrap_or_default();
    if valid_name(name) {
        Ok(name.to_owned())
    } else {
        Err(format!(
            "{file}: a module's program is named dutchman-NAME, where NAME starts with a lowercase letter and has only lowercase letters, digits, and hyphens, and is not a name Dutchman already uses"
        ))
    }
}

/// At most `max` characters of what a module said, safe to print.
fn clip_to(text: &str, max: usize) -> String {
    crate::module_process::clip_to(&printable(text), max)
}

fn scratch() -> Result<ModuleFolder, String> {
    ModuleFolder::new().map_err(|err| format!("could not make a temporary folder: {err}"))
}

/// A program as it was when asked: path, name, modification time and size.
type Stamp = (PathBuf, String, Option<std::time::SystemTime>, u64);
static INFO_CACHE: OnceLock<Mutex<HashMap<Stamp, ModuleInfo>>> = OnceLock::new();

fn stamp(program: &Path, name: &str) -> Option<Stamp> {
    let meta = std::fs::metadata(program).ok()?;
    Some((
        program.to_path_buf(),
        name.to_owned(),
        meta.modified().ok(),
        meta.len(),
    ))
}

/// Asks the module `name` at `program` about itself. A good answer is remembered for the program
/// file as it is now (path, modification time and size); a failure never is.
pub fn info(program: &Path, name: &str) -> Result<ModuleInfo, String> {
    info_with_start_retry(program, name, false)
}

/// Like [`info`], for a module we have just downloaded and written: a start that finds the file
/// still open for writing is tried again within the same time limit.
pub fn info_just_written(program: &Path, name: &str) -> Result<ModuleInfo, String> {
    info_with_start_retry(program, name, true)
}

fn info_with_start_retry(
    program: &Path,
    name: &str,
    just_written: bool,
) -> Result<ModuleInfo, String> {
    let cache = INFO_CACHE.get_or_init(Default::default);
    let stamp = stamp(program, name);
    if let Some(stamp) = &stamp {
        if let Ok(cache) = cache.lock() {
            if let Some(found) = cache.get(stamp) {
                return Ok(found.clone());
            }
        }
    }
    let fresh = ask_info(program, name, just_written)?;
    if let (Some(stamp), Ok(mut cache)) = (stamp, cache.lock()) {
        cache.retain(|(path, ..), _| path != &stamp.0);
        cache.insert(stamp, fresh.clone());
    }
    Ok(fresh)
}

fn ask_info(program: &Path, name: &str, just_written: bool) -> Result<ModuleInfo, String> {
    let value = answer_of_info(program, name, just_written).map_err(|(_, message)| message)?;
    parse_info(&value, name)
}

/// Why a run of `info --json` gave no answer to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InfoStop {
    /// The program could not be started.
    NotStarted,
    /// It did not answer in time and was stopped.
    TimedOut,
    /// Its answer was longer than Dutchman reads, and it was stopped.
    TooLong,
    /// It left files in its working folder.
    WroteFiles,
    /// It ended with a status other than success.
    Failed,
    /// It ended well, but what it said is not JSON.
    NotJson,
}

/// Runs `info --json` and returns the JSON it answered with, not yet checked. This is the first
/// half of [`info`]; the module check uses it to say which part went wrong.
pub fn info_answer(program: &Path, name: &str) -> Result<Value, (InfoStop, String)> {
    answer_of_info(program, name, false)
}

fn answer_of_info(
    program: &Path,
    name: &str,
    just_written: bool,
) -> Result<Value, (InfoStop, String)> {
    let label = label(name);
    let folder = scratch().map_err(|err| (InfoStop::NotStarted, err))?;
    let options = Options {
        stdout_cap: INFO_REPLY_BYTES,
        strict_stdout: true,
        scrub_env: true,
        cwd: Some(folder.path()),
        watch: Some(Watch {
            dir: folder.path(),
            bytes: INFO_SCRATCH_BYTES,
        }),
        just_written,
        apart: true,
        cancel: None,
    };
    let run = run_with(
        program,
        &[OsStr::new("info"), OsStr::new("--json")],
        INFO_TIMEOUT,
        &format!("ask the {label} what it does"),
        &options,
    )
    .map_err(|err| (InfoStop::NotStarted, cannot_start(program, &err, &label)))?;
    let at = program.display();
    if run.timed_out {
        return Err((
            InfoStop::TimedOut,
            format!(
                "the {label} at {at} did not answer `info --json` within {} seconds",
                INFO_TIMEOUT.as_secs()
            ),
        ));
    }
    if run.flooded {
        return Err((
            InfoStop::TooLong,
            format!(
                "the {label} at {at} answered `info --json` with more than {} MiB, which is too much",
                INFO_REPLY_BYTES >> 20
            ),
        ));
    }
    if run.overfull {
        return Err((
            InfoStop::WroteFiles,
            format!(
                "the {label} at {at} wrote files while answering `info --json`, which it must not do"
            ),
        ));
    }
    if !run.status.is_some_and(|status| status.success()) {
        return Err((
            InfoStop::Failed,
            format!(
                "the {label} at {at} did not answer `info --json`{}",
                printable(&detail(&run))
            ),
        ));
    }
    serde_json::from_slice(&run.stdout).map_err(|err| {
        (
            InfoStop::NotJson,
            format!(
                "the {label} at {at} answered `info --json` with something that is not JSON: {err}"
            ),
        )
    })
}

/// Each field of an `info --json` answer, read on its own. [`parse_info`] stops at the first one
/// that is wrong; the module check lists them all.
pub struct InfoFields {
    pub schema: Result<(), String>,
    pub name: Result<(), String>,
    pub interface: Result<u64, String>,
    pub version: Result<semver::Version, String>,
    /// What the module reads.
    pub extensions: Result<Vec<String>, String>,
    pub writes: Result<Vec<String>, String>,
    /// Whether it takes an assembly: a folder per part and an `assembly.json`.
    pub assemblies: Result<bool, String>,
    /// Whether it wants the shape after each step, where the file stores it.
    pub step_shapes: Result<bool, String>,
    pub homepage: Result<Option<String>, String>,
    pub display_name: Result<Option<String>, String>,
    pub author: Result<Option<String>, String>,
}

/// Reads every field of an `info` answer for the module `name`. Fails when it is not an object.
pub fn info_fields(value: &Value, name: &str) -> Result<InfoFields, String> {
    let label = label(name);
    let object = value.as_object().ok_or_else(|| {
        format!("the {label} answered `info` with something that is not an object")
    })?;
    let schema = if object.get("schema").and_then(Value::as_str) == Some(INFO_SCHEMA) {
        Ok(())
    } else {
        Err(format!(
            "the {label} answered `info` with a schema other than {INFO_SCHEMA}. Install a version of the module made for this Dutchman."
        ))
    };
    let said_name = match object.get("name").and_then(Value::as_str) {
        Some(said) if said == name => Ok(()),
        Some(said) => Err(format!(
            "the program dutchman-{name} says its name is `{}`. The name in `info` must be the one in the program's file name.",
            clip_to(said, 60)
        )),
        None => Err(format!(
            "the {label} did not say its name in `info`. It must be `{name}`."
        )),
    };
    let interface = object
        .get("interface")
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("the {label} did not say which module interface it speaks"))
        .and_then(|interface| {
            if interface > INTERFACE {
                Err(format!(
                    "the {label} speaks module interface {interface}, and this Dutchman speaks interface {INTERFACE}. Update Dutchman."
                ))
            } else if interface < INTERFACE {
                Err(format!(
                    "the {label} speaks module interface {interface}, and this Dutchman speaks interface {INTERFACE}. Update the module."
                ))
            } else {
                Ok(interface)
            }
        });
    let version = object
        .get("version")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("the {label} did not say its version"))
        .and_then(|version| {
            semver::Version::parse(version).map_err(|err| {
                format!(
                    "the {label} says its version is `{}`, which is not a SemVer version: {err}",
                    clip_to(version, 60)
                )
            })
        });
    let extensions = extension_list(object, "extensions", &label);
    let writes = extension_list(object, "writes", &label).and_then(|writes| {
        match writes
            .iter()
            .find(|ext| matches!(ext.as_str(), "sc" | "solidcraft"))
        {
            Some(claimed) => Err(format!(
                "the {label} says it writes .{claimed} files. Dutchman writes those itself, and a module may not claim them."
            )),
            None => Ok(writes),
        }
    });
    let homepage = text_field(object, "homepage", 300, &label).and_then(|homepage| {
        if homepage
            .as_deref()
            .is_some_and(|url| !url.starts_with("https://") && !url.starts_with("http://"))
        {
            Err(format!(
                "the {label} gave a homepage that is not a web address. It must start with https:// or http://."
            ))
        } else {
            Ok(homepage)
        }
    });
    let flag = |key: &str| match object.get(key) {
        None => Ok(false),
        Some(Value::Bool(said)) => Ok(*said),
        Some(_) => Err(format!(
            "the {label} gave `{key}` as something other than true or false"
        )),
    };
    let assemblies = flag("assemblies");
    let step_shapes = flag("step_shapes");
    Ok(InfoFields {
        schema,
        name: said_name,
        interface,
        version,
        extensions,
        writes,
        assemblies,
        step_shapes,
        homepage,
        display_name: text_field(object, "display_name", 80, &label),
        author: text_field(object, "author", 120, &label),
    })
}

/// Checks a module's `info --json` answer strictly.
fn parse_info(value: &Value, name: &str) -> Result<ModuleInfo, String> {
    let fields = info_fields(value, name)?;
    fields.schema?;
    fields.name?;
    let interface = fields.interface?;
    let version = fields.version?;
    let reads = fields.extensions?;
    let writes = fields.writes?;
    let assemblies = fields.assemblies?;
    let step_shapes = fields.step_shapes?;
    let homepage = fields.homepage?;
    Ok(ModuleInfo {
        name: name.to_owned(),
        display_name: fields.display_name?,
        version,
        interface,
        reads,
        writes,
        assemblies,
        step_shapes,
        author: fields.author?,
        homepage,
    })
}

/// An optional one-line text field, trimmed. Empty is none.
fn text_field(
    object: &serde_json::Map<String, Value>,
    key: &str,
    max: usize,
    label: &str,
) -> Result<Option<String>, String> {
    let text = match object.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(text)) => text.trim(),
        Some(_) => {
            return Err(format!(
                "the {label} gave `{key}` as something other than text"
            ))
        }
    };
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().count() > max {
        return Err(format!(
            "the {label} gave a `{key}` longer than {max} characters"
        ));
    }
    if text.chars().any(char::is_control) {
        return Err(format!(
            "the {label} gave a `{key}` with a control character in it"
        ));
    }
    Ok(Some(text.to_owned()))
}

/// An optional list of file extensions: lowercase, no leading dot, no repeats.
fn extension_list(
    object: &serde_json::Map<String, Value>,
    key: &str,
    label: &str,
) -> Result<Vec<String>, String> {
    let rows = match object.get(key) {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(rows)) => rows,
        Some(_) => {
            return Err(format!(
                "the {label} gave `{key}` as something other than a list"
            ))
        }
    };
    if rows.len() > MAX_EXTENSIONS {
        return Err(format!(
            "the {label} lists more than {MAX_EXTENSIONS} extensions in `{key}`"
        ));
    }
    let mut found: Vec<String> = Vec::new();
    for row in rows {
        let text = row
            .as_str()
            .ok_or_else(|| format!("the {label} has an entry in `{key}` that is not text"))?;
        let ext = text.strip_prefix('.').unwrap_or(text).to_ascii_lowercase();
        let usable = !ext.is_empty()
            && ext.chars().count() <= MAX_EXTENSION_CHARS
            && ext
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.')
            && !ext.starts_with('.')
            && !ext.ends_with('.')
            && !ext.contains("..");
        if !usable {
            return Err(format!(
                "the {label} lists `{}` in `{key}`, which is not a file extension: use 1 to {MAX_EXTENSION_CHARS} lowercase letters, digits, or dots",
                clip_to(text, 40)
            ));
        }
        if !found.contains(&ext) {
            found.push(ext);
        }
    }
    Ok(found)
}

/// The module programs in `folder`, by name: regular files named `dutchman-<name>` (`.exe` on
/// Windows) where the name is [`valid_name`], sorted, at most 200. None of them is started.
pub fn programs_in(folder: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten().take(MAX_SCANNED) {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let path = entry.path();
        if let Ok(name) = program_name(&path) {
            found.push((name, path));
        }
    }
    found.sort();
    found.truncate(MAX_INSTALLED);
    found
}

/// The program for a module the person named: a name looked up in the per-user modules folder,
/// then beside this program, then on PATH; or a path (anything with a separator in it), for
/// an author trying a build.
pub fn find(name_or_path: &str) -> Result<PathBuf, String> {
    let text = name_or_path.trim();
    if text.is_empty() {
        return Err(
            "name a module, such as `workpiece`, or give the path to its program".to_owned(),
        );
    }
    if text.contains(['/', '\\']) {
        let path = PathBuf::from(text);
        return match std::fs::metadata(&path) {
            Ok(meta) if meta.is_file() => Ok(path),
            Ok(_) => Err(format!("{}: this is not a program file", path.display())),
            Err(err) => Err(format!("{}: {err}", path.display())),
        };
    }
    if !valid_name(text) {
        return Err(if well_formed(text) {
            format!("`{text}` is a name Dutchman already uses, so it cannot be a module's name")
        } else {
            format!(
                "`{text}` is not a module name: it starts with a lowercase letter and has only lowercase letters, digits, and hyphens, at most {MAX_NAME_CHARS} of them"
            )
        });
    }
    let file = file_name(text);
    let user = dutchman_launcher::modules_folder();
    let beside = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let path_dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();
    let folders = user.iter().cloned().chain(beside).chain(path_dirs);
    for folder in folders {
        let candidate = folder.join(&file);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(match user {
        Some(folder) => format!(
            "no module named `{text}` is installed. Put {file} in {}, or give the path to it.",
            folder.display()
        ),
        None => format!("no module named `{text}` is installed. Give the path to {file}."),
    })
}

/// What bounds one `write`.
#[derive(Clone, Debug)]
pub struct WriteLimits {
    /// How long the module may take.
    pub timeout: Duration,
    /// The most bytes it may write while it runs, and the largest file it may hand back.
    pub output_bytes: u64,
    /// The most of its reply Dutchman reads.
    pub reply_bytes: u64,
    /// Set by the caller to stop the write: the module is stopped, nothing is kept, and `write`
    /// fails with [`WRITE_CANCELED`].
    pub cancel: Option<Arc<AtomicBool>>,
}

/// What `write` says when its [`WriteLimits::cancel`] stopped it.
pub const WRITE_CANCELED: &str = "the write was canceled and nothing was kept";

impl Default for WriteLimits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(600),
            output_bytes: MAX_OUTPUT_BYTES,
            reply_bytes: MAX_STDOUT_BYTES,
            cancel: None,
        }
    }
}

/// What a module did with one step of the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The step is a step in the written file.
    Mapped,
    /// The step's result is in the file as imported geometry, not as a step.
    Frozen,
    /// The step is not in the file.
    Dropped,
    /// The module did not say.
    NotReported,
}

impl Outcome {
    /// The word used in JSON: `mapped`, `frozen`, `dropped`, or `not_reported`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mapped => "mapped",
            Self::Frozen => "frozen",
            Self::Dropped => "dropped",
            Self::NotReported => "not_reported",
        }
    }
}

/// One step of the history and what became of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepOutcome {
    pub id: String,
    /// The step's name in the history.
    pub name: Option<String>,
    pub outcome: Outcome,
    /// Why, as the module said it. At most 500 characters.
    pub reason: Option<String>,
}

/// Something the module (or Dutchman, about the module's reply) wants the person to know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub severity: Severity,
    pub message: String,
}

/// How much of the design's history is in the written file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// All of it.
    All,
    /// Some of it.
    Partly,
    /// None: the file holds the shape only.
    Nothing,
}

impl Kept {
    /// The word used in JSON: `kept`, `partly`, or `none`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "kept",
            Self::Partly => "partly",
            Self::Nothing => "none",
        }
    }
}

/// What a module reported after writing a file that Dutchman has checked and put in place.
#[derive(Clone, Debug)]
pub struct Written {
    /// Every step of the history, in its order.
    pub steps: Vec<StepOutcome>,
    pub notes: Vec<Note>,
    pub history: Kept,
}

/// Whether `output` has an extension the module writes. Checked before anything is run.
pub fn check_output(info: &ModuleInfo, output: &Path) -> Result<(), String> {
    let label = label(&info.name);
    let extension = output
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if info.writes.contains(&extension) {
        return Ok(());
    }
    Err(if info.writes.is_empty() {
        format!("the {label} does not write files")
    } else {
        let list: Vec<String> = info.writes.iter().map(|ext| format!(".{ext}")).collect();
        format!(
            "the {label} writes {}, not {}",
            list.join(", "),
            if extension.is_empty() {
                "a name with no extension".to_owned()
            } else {
                format!(".{extension}")
            }
        )
    })
}

/// Runs `program write <handover> --out <file> --json` and puts the file at `output`.
///
/// The module writes into a temporary folder of its own. Dutchman checks what it left there
/// (one regular file with the asked name, not a link, not empty, within the limit) and only then
/// moves it to `output`, through [`crate::safe_output`], replacing nothing unless `replace`. When
/// anything fails, `output` is as it was and nothing is left behind.
pub fn write(
    program: &Path,
    info: &ModuleInfo,
    handover: &Path,
    output: &Path,
    replace: bool,
    limits: &WriteLimits,
) -> Result<Written, String> {
    let label = label(&info.name);
    let file = output
        .file_name()
        .ok_or_else(|| format!("{}: choose a file name for the output", output.display()))?;
    check_output(info, output)?;
    let parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.is_dir() {
        return Err(format!(
            "{}: the folder for the output does not exist",
            parent.display()
        ));
    }
    if !replace && crate::safe_output::present(output) {
        return Err(already_there(output));
    }
    let steps = history_steps(handover)?;
    let attempt = Attempt::run(program, &info.name, handover, file, limits)?;
    if let Some((_, message)) = attempt.stopped() {
        return Err(message);
    }
    if let Some(message) = attempt.failure() {
        return Err(message);
    }
    let reply = attempt.reply().ok_or_else(|| {
        format!("the {label} answered with something that is not JSON, so Dutchman cannot tell what it wrote")
    })?;
    let written = parse_written(reply, &steps, &label)?;
    check_staged(attempt.out_dir(), file, limits.output_bytes, &label)?;
    if asked_to_stop(limits) {
        return Err(WRITE_CANCELED.to_owned());
    }
    let staged = attempt.staged();
    crate::safe_output::write_with(output, replace, |destination| {
        let mut source = std::fs::File::open(staged)?;
        std::io::copy(&mut source, destination).map(drop)
    })
    .map_err(|err| {
        if err.kind() == std::io::ErrorKind::AlreadyExists {
            already_there(output)
        } else {
            format!("{}: {err}", output.display())
        }
    })?;
    Ok(written)
}

/// Whether the caller has asked to stop this write.
fn asked_to_stop(limits: &WriteLimits) -> bool {
    limits
        .cancel
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Relaxed))
}

/// Why a run of `write` was stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteStop {
    /// The caller canceled it.
    Canceled,
    /// It ran past its time.
    TimedOut,
    /// Its reply on standard output was longer than Dutchman reads.
    TooLong,
    /// It wrote more than Dutchman accepts while it ran.
    TooMuch,
}

/// One run of a module's `write`, and what it left behind in a folder of its own. [`write`] and
/// the module check both use it, so they start the module, limit it, and read it the same way.
pub struct Attempt {
    label: String,
    limits: WriteLimits,
    /// The module's working folder; it is removed when the attempt is dropped.
    folder: ModuleFolder,
    out_dir: PathBuf,
    staged: PathBuf,
    run: crate::module_process::Run,
    reply: Option<Value>,
}

impl Attempt {
    /// Runs `program write <handover> --out <file> --json`, asking for `file` in a folder of its
    /// own. Fails only when the program cannot be started.
    pub fn run(
        program: &Path,
        name: &str,
        handover: &Path,
        file: &OsStr,
        limits: &WriteLimits,
    ) -> Result<Self, String> {
        let label = label(name);
        let handover = std::path::absolute(handover).unwrap_or_else(|_| handover.to_path_buf());
        let folder = scratch()?;
        let out_dir = folder.path().join("out");
        std::fs::create_dir(&out_dir).map_err(|err| format!("{}: {err}", out_dir.display()))?;
        let staged = out_dir.join(file);
        let args: [&OsStr; 5] = [
            OsStr::new("write"),
            handover.as_os_str(),
            OsStr::new("--out"),
            staged.as_os_str(),
            OsStr::new("--json"),
        ];
        let options = Options {
            stdout_cap: limits.reply_bytes,
            strict_stdout: true,
            scrub_env: true,
            cwd: Some(folder.path()),
            watch: Some(Watch {
                dir: folder.path(),
                bytes: limits.output_bytes,
            }),
            apart: true,
            cancel: limits.cancel.clone(),
            just_written: false,
        };
        if asked_to_stop(limits) {
            return Err(WRITE_CANCELED.to_owned());
        }
        let run = run_with(
            program,
            &args,
            limits.timeout,
            &format!("write the design with the {label}"),
            &options,
        )
        .map_err(|err| cannot_start(program, &err, &label))?;
        let reply = serde_json::from_slice(&run.stdout).ok();
        Ok(Self {
            label,
            limits: limits.clone(),
            folder,
            out_dir,
            staged,
            run,
            reply,
        })
    }

    /// The folder the module was asked to write into.
    pub fn out_dir(&self) -> &Path {
        &self.out_dir
    }

    /// The path of the file the module was asked to write.
    pub fn staged(&self) -> &Path {
        &self.staged
    }

    /// What the module printed, when that is JSON.
    pub fn reply(&self) -> Option<&Value> {
        self.reply.as_ref()
    }

    /// Whether it ended with a success status.
    pub fn succeeded(&self) -> bool {
        self.run.status.is_some_and(|status| status.success())
    }

    /// Whether it said, in its reply, that it could not write.
    pub fn refused(&self) -> bool {
        self.reply
            .as_ref()
            .is_some_and(|reply| reply.get("ok") == Some(&Value::Bool(false)))
    }

    /// How it ended, in words: `exit status 3`.
    pub fn status_words(&self) -> String {
        status_words(self.run.status)
    }

    /// Its own message about why it could not write: the `message` of its reply, otherwise what
    /// it wrote on standard error. Safe to print, and cut to a length that fits. Empty if none.
    pub fn message(&self) -> String {
        self.reply
            .as_ref()
            .and_then(|reply| reply.get("message").and_then(Value::as_str))
            .map(|message| clip(&printable(message)))
            .filter(|message| !message.is_empty())
            .unwrap_or_else(|| clip(&printable(&lossy(&self.run.stderr))))
    }

    /// Why Dutchman stopped it, and what to say about that.
    pub fn stopped(&self) -> Option<(WriteStop, String)> {
        let label = &self.label;
        // A cancel that came as the module ended counts too: nothing is kept.
        if self.run.canceled || asked_to_stop(&self.limits) {
            return Some((WriteStop::Canceled, WRITE_CANCELED.to_owned()));
        }
        if self.run.timed_out {
            return Some((
                WriteStop::TimedOut,
                format!(
                    "the {label} did not finish writing within {} seconds and was stopped",
                    self.limits.timeout.as_secs()
                ),
            ));
        }
        if self.run.flooded {
            return Some((
                WriteStop::TooLong,
                format!(
                    "the {label} answered with more than {} MiB on its standard output and was stopped",
                    (self.limits.reply_bytes >> 20).max(1)
                ),
            ));
        }
        if self.run.overfull || over_limit(self.folder.path(), self.limits.output_bytes) {
            return Some((WriteStop::TooMuch, too_much(label, &self.limits)));
        }
        None
    }

    /// What to say when it did not write: it ended with a failure status, or said it could not.
    /// None when it reported success.
    pub fn failure(&self) -> Option<String> {
        let success = self.succeeded();
        if success && !self.refused() {
            return None;
        }
        let message = self.message();
        let how = if success {
            String::new()
        } else {
            format!(" ({})", self.status_words())
        };
        Some(format!(
            "the {} could not write this design{how}{}",
            self.label,
            if message.is_empty() {
                String::new()
            } else {
                format!(": {message}")
            }
        ))
    }
}

fn already_there(output: &Path) -> String {
    format!(
        "{} already exists, so nothing was written. Choose another name, or allow replacing it.",
        output.display()
    )
}

fn too_much(label: &str, limits: &WriteLimits) -> String {
    format!(
        "the {label} wrote more than Dutchman accepts ({}), so it was stopped and nothing was kept",
        limit_words(limits.output_bytes)
    )
}

/// The ids and names of the steps in a handover folder's `history.json`, in order.
pub fn history_steps(handover: &Path) -> Result<Vec<(String, Option<String>)>, String> {
    let path = handover.join("history.json");
    let failed = |err: &dyn std::fmt::Display| format!("{}: {err}", path.display());
    let meta = std::fs::metadata(&path).map_err(|err| failed(&err))?;
    if !meta.is_file() || meta.len() > MAX_HISTORY_BYTES {
        return Err(failed(&"this is not a history.json that Dutchman wrote"));
    }
    let bytes = std::fs::read(&path).map_err(|err| failed(&err))?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|err| failed(&err))?;
    Ok(value
        .get("steps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|step| {
            let id = step.get("id").and_then(Value::as_str)?;
            let name = step.get("name").and_then(Value::as_str).map(printable);
            Some((id.to_owned(), name))
        })
        .collect())
}

/// What was off in a module's reply, counted. Dutchman works around each of these; the module
/// check says so, because a module should not need the work-around.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplyAudit {
    /// Steps with an id that is not in the history, and the first such id.
    pub unknown_ids: usize,
    pub first_unknown: Option<String>,
    /// Steps reported again after the first answer.
    pub repeated: usize,
    /// Step entries with no id.
    pub no_id: usize,
    /// Step entries whose outcome is missing or not `mapped`, `frozen`, or `dropped`.
    pub bad_outcome: usize,
    /// Reasons longer than 500 characters.
    pub long_reasons: usize,
    /// Notes with no message, with a message longer than 1,000 characters, and with no severity or
    /// one other than `Info`, `Degraded`, or `Dropped`.
    pub unusable_notes: usize,
    pub long_notes: usize,
    pub odd_severities: usize,
    /// Notes past the first 1,000.
    pub extra_notes: usize,
}

/// Reads a writing module's reply against the steps it was handed.
fn parse_written(
    reply: &Value,
    steps: &[(String, Option<String>)],
    label: &str,
) -> Result<Written, String> {
    parse_written_audited(reply, steps, label).map(|(written, _)| written)
}

/// [`parse_written`], and what was wrong with the reply.
pub fn parse_written_audited(
    reply: &Value,
    steps: &[(String, Option<String>)],
    label: &str,
) -> Result<(Written, ReplyAudit), String> {
    let mut audit = ReplyAudit::default();
    if reply.get("schema").and_then(Value::as_str) != Some(WRITTEN_SCHEMA) {
        return Err(format!(
            "the {label} answered `write` with a schema other than {WRITTEN_SCHEMA}. Install a version of the module made for this Dutchman."
        ));
    }
    if reply.get("ok") != Some(&Value::Bool(true)) {
        return Err(format!("the {label} did not say that it wrote the file"));
    }
    let history = match reply.get("history").and_then(Value::as_str) {
        Some("kept") => Kept::All,
        Some("partly") => Kept::Partly,
        Some("none") => Kept::Nothing,
        _ => {
            return Err(format!(
            "the {label} did not say how much of the history it kept (`kept`, `partly`, or `none`)"
        ))
        }
    };
    let position: HashMap<&str, usize> = steps
        .iter()
        .enumerate()
        .rev()
        .map(|(index, (id, _))| (id.as_str(), index))
        .collect();
    let mut said: HashMap<usize, (Outcome, Option<String>)> = HashMap::new();
    let (mut unknown, mut repeated, mut unusable) = (0usize, 0usize, 0usize);
    let mut first_unknown: Option<String> = None;
    for entry in reply
        .get("steps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let outcome = match entry.get("outcome").and_then(Value::as_str) {
            Some("mapped") => Some(Outcome::Mapped),
            Some("frozen") => Some(Outcome::Frozen),
            Some("dropped") => Some(Outcome::Dropped),
            _ => None,
        };
        let (Some(id), Some(outcome)) = (entry.get("id").and_then(Value::as_str), outcome) else {
            unusable += 1;
            if entry.get("id").and_then(Value::as_str).is_none() {
                audit.no_id += 1;
            } else {
                audit.bad_outcome += 1;
            }
            continue;
        };
        let Some(&index) = position.get(id) else {
            unknown += 1;
            if first_unknown.is_none() {
                first_unknown = Some(clip_to(id, 60));
            }
            continue;
        };
        if said.contains_key(&index) {
            repeated += 1;
            continue;
        }
        if entry
            .get("reason")
            .and_then(Value::as_str)
            .is_some_and(|reason| reason.trim().chars().count() > MAX_REASON_CHARS)
        {
            audit.long_reasons += 1;
        }
        let reason = entry
            .get("reason")
            .and_then(Value::as_str)
            .map(|reason| clip_to(reason, MAX_REASON_CHARS))
            .filter(|reason| !reason.is_empty());
        said.insert(index, (outcome, reason));
    }
    let mut notes: Vec<Note> = Vec::new();
    let listed = reply.get("notes").and_then(Value::as_array);
    audit.extra_notes = listed.map_or(0, |all| all.len().saturating_sub(MAX_NOTES));
    for entry in listed.into_iter().flatten().take(MAX_NOTES) {
        let Some(message) = entry.get("message").and_then(Value::as_str) else {
            audit.unusable_notes += 1;
            continue;
        };
        if message.trim().chars().count() > MAX_NOTE_CHARS {
            audit.long_notes += 1;
        }
        let message = clip_to(message, MAX_NOTE_CHARS);
        if message.is_empty() {
            audit.unusable_notes += 1;
            continue;
        }
        if !matches!(
            entry.get("severity").and_then(Value::as_str),
            Some("Info" | "Degraded" | "Dropped")
        ) {
            audit.odd_severities += 1;
        }
        let severity = match entry.get("severity").and_then(Value::as_str) {
            Some("Info") | None => Severity::Info,
            Some("Dropped") => Severity::Dropped,
            Some(_) => Severity::Degraded,
        };
        notes.push(Note { severity, message });
    }
    let mut ours = |message: String| {
        notes.push(Note {
            severity: Severity::Info,
            message,
        })
    };
    audit.unknown_ids = unknown;
    audit.repeated = repeated;
    audit.first_unknown = first_unknown.clone();
    if let Some(first) = first_unknown {
        ours(format!(
            "the {label} reported {unknown} step {} that Dutchman did not hand over, such as `{first}`; {} ignored",
            if unknown == 1 { "id" } else { "ids" },
            if unknown == 1 { "it was" } else { "they were" },
        ));
    }
    if repeated > 0 {
        ours(format!(
            "the {label} reported {repeated} step {} more than once; the first answer was kept",
            if repeated == 1 { "id" } else { "ids" },
        ));
    }
    if unusable > 0 {
        ours(format!(
            "the {label} reported {unusable} {} Dutchman could not use, because {} had no step id or an outcome other than mapped, frozen, or dropped",
            if unusable == 1 { "entry" } else { "entries" },
            if unusable == 1 { "it" } else { "they" },
        ));
    }
    let steps = steps
        .iter()
        .enumerate()
        .map(|(index, (id, name))| {
            let (outcome, reason) = said.remove(&index).unwrap_or((Outcome::NotReported, None));
            StepOutcome {
                id: id.clone(),
                name: name.clone(),
                outcome,
                reason,
            }
        })
        .collect();
    Ok((
        Written {
            steps,
            notes,
            history,
        },
        audit,
    ))
}

/// What can be wrong with what a module left in its output folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StagedFault {
    /// The file with the asked name is not there.
    Missing,
    /// Something else is there too.
    Extra,
    /// The file is a link or a folder.
    NotPlain,
    /// The file is empty.
    Empty,
    /// The file is larger than Dutchman accepts.
    TooBig,
}

/// Every way the module's output folder is not "exactly one regular file with the asked name,
/// not empty, within the limit", in the order [`check_staged`] tells them.
pub fn staged_faults(
    out_dir: &Path,
    name: &OsStr,
    limit: u64,
    label: &str,
) -> Result<Vec<(StagedFault, String)>, String> {
    let shown = name.to_string_lossy();
    let entries =
        std::fs::read_dir(out_dir).map_err(|err| format!("{}: {err}", out_dir.display()))?;
    let names: Vec<OsString> = entries
        .flatten()
        .take(MAX_FOLDER_ENTRIES)
        .map(|entry| entry.file_name())
        .collect();
    let present = names.iter().any(|found| found == name);
    let others: Vec<&OsString> = names.iter().filter(|found| *found != name).collect();
    let mut faults = Vec::new();
    if !present {
        faults.push((
            StagedFault::Missing,
            format!("the {label} said it was done, but did not write {shown}"),
        ));
    }
    if !others.is_empty() {
        let list: Vec<String> = others
            .iter()
            .take(3)
            .map(|other| clip_to(&other.to_string_lossy(), 60))
            .collect();
        faults.push((
            StagedFault::Extra,
            if present {
                format!(
                    "the {label} wrote more than the one file it was asked for ({shown}), so nothing was kept"
                )
            } else {
                format!(
                    "the {label} wrote {} instead of {shown}",
                    list.join(", ")
                )
            },
        ));
    }
    if !present {
        return Ok(faults);
    }
    let meta = std::fs::symlink_metadata(out_dir.join(name))
        .map_err(|err| format!("the {label} wrote {shown}, which cannot be read: {err}"))?;
    if !meta.file_type().is_file() {
        faults.push((
            StagedFault::NotPlain,
            format!(
                "the {label} wrote {shown} as a link or a folder, not as a plain file, so nothing was kept"
            ),
        ));
    } else if meta.len() == 0 {
        faults.push((
            StagedFault::Empty,
            format!("the {label} wrote {shown}, but it is empty"),
        ));
    } else if meta.len() > limit {
        faults.push((
            StagedFault::TooBig,
            format!(
                "the {label} wrote {shown}, which is larger than Dutchman accepts ({} GiB)",
                (limit >> 30).max(1)
            ),
        ));
    }
    Ok(faults)
}

/// Checks that the module's output folder holds exactly one regular file with the asked name.
fn check_staged(out_dir: &Path, name: &OsStr, limit: u64, label: &str) -> Result<(), String> {
    match staged_faults(out_dir, name, limit, label)?
        .into_iter()
        .next()
    {
        Some((_, message)) => Err(message),
        None => Ok(()),
    }
}

/// `text` on one line, without control or direction characters.
fn one_line(text: &str) -> String {
    printable(text)
        .chars()
        .map(|c| if matches!(c, '\n' | '\t') { ' ' } else { c })
        .collect()
}

/// Every string in `value`, and every key, made safe to print (see [`one_line`]).
fn scrub_text(value: &mut Value) {
    match value {
        Value::String(text) => *text = one_line(text),
        Value::Array(items) => items.iter_mut().for_each(scrub_text),
        Value::Object(map) => {
            for (key, mut item) in std::mem::take(map) {
                scrub_text(&mut item);
                map.insert(one_line(&key), item);
            }
        }
        _ => {}
    }
}

/// Whether `input`'s name ends with an extension the module lists in `extensions`.
pub fn reads_name(info: &ModuleInfo, input: &Path) -> bool {
    crate::module::name_suffix(input, info.reads.iter().map(String::as_str)).is_some()
}

/// Refuses `program` unless its SHA-256 is still `expected`, the one recorded when it was
/// installed.
pub fn check_unchanged(program: &Path, name: &str, expected: &str) -> Result<(), String> {
    let found = crate::module_package::sha256_file(program, crate::module_package::MAX_PROGRAM);
    match found {
        Ok((hash, _)) if hash == expected => Ok(()),
        _ => Err(format!(
            "the {} changed since we installed it, so we did not start it",
            label(name)
        )),
    }
}

/// Reads `input` with a module the person named: `program read <input> --out <folder> --json`.
///
/// The input must end with an extension the module listed in `info`. The module writes a
/// placed-parts package into a folder of its own, and Dutchman reads it with the package reader
/// the electronics module uses, under the same time and size limits. The module runs in a scratch
/// folder, without environment variables that look like secrets. `report` says which module read
/// the file.
pub fn read(
    program: &Path,
    info: &ModuleInfo,
    input: &Path,
    limits: &crate::module::Limits,
    report: &mut Report,
) -> Result<Model, Error> {
    let label = label(&info.name);
    if !reads_name(info, input) {
        let extension = input
            .extension()
            .and_then(OsStr::to_str)
            .unwrap_or_default();
        return Err(Error::Module(if info.reads.is_empty() {
            format!(
                "the {label} {} does not read files, so it cannot read .{extension} files",
                info.version
            )
        } else {
            format!(
                "the {label} {} does not read .{extension} files; it reads {}",
                info.version,
                info.reads
                    .iter()
                    .map(|ext| format!(".{ext}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }));
    }
    let folder = scratch().map_err(Error::Module)?;
    let out = folder.path().join("out");
    std::fs::create_dir(&out).map_err(|source| Error::Io {
        path: out.clone(),
        source,
    })?;
    let input_path = std::path::absolute(input).unwrap_or_else(|_| input.to_path_buf());
    let args: [&OsStr; 5] = [
        OsStr::new("read"),
        input_path.as_os_str(),
        OsStr::new("--out"),
        out.as_os_str(),
        OsStr::new("--json"),
    ];
    let options = Options {
        stdout_cap: MAX_STDOUT_BYTES,
        strict_stdout: true,
        scrub_env: true,
        cwd: Some(folder.path()),
        watch: Some(Watch {
            dir: folder.path(),
            bytes: limits.output_bytes,
        }),
        just_written: false,
        apart: true,
        cancel: None,
    };
    let run = run_with(
        program,
        &args,
        limits.timeout,
        &format!("read the design with the {label}"),
        &options,
    )
    .map_err(|err| Error::Module(cannot_start(program, &err, &label)))?;
    let stderr = printable(&lossy(&run.stderr));
    let fail = |report: &mut Report, message: String| {
        if !stderr.trim().is_empty() {
            report.push_at(Stage::Decode, Severity::Info, label.clone(), clip(&stderr));
        }
        Err(Error::Module(message))
    };
    if run.timed_out {
        return fail(
            report,
            format!(
                "the {label} did not finish reading this file within {} seconds and was stopped",
                limits.timeout.as_secs()
            ),
        );
    }
    if run.flooded {
        return fail(
            report,
            format!(
                "the {label} answered with more than {} MiB on its standard output and was stopped",
                (MAX_STDOUT_BYTES >> 20).max(1)
            ),
        );
    }
    if run.overfull || over_limit(folder.path(), limits.output_bytes) {
        return fail(
            report,
            format!(
                "the {label} wrote more than Dutchman accepts ({}), so it was stopped and nothing was read",
                limit_words(limits.output_bytes)
            ),
        );
    }
    let said: Option<Value> = serde_json::from_slice(&run.stdout).ok();
    let refused = said
        .as_ref()
        .is_some_and(|reply| reply.get("ok") == Some(&Value::Bool(false)));
    let success = run.status.is_some_and(|status| status.success());
    if !success || refused {
        let message = said
            .as_ref()
            .and_then(|reply| {
                ["message", "error", "reason"]
                    .iter()
                    .find_map(|key| reply.get(key).and_then(Value::as_str))
            })
            .map(|message| clip(&printable(message)))
            .filter(|message| !message.trim().is_empty())
            .unwrap_or_else(|| clip(stderr.trim()));
        return fail(
            report,
            format!(
                "the {label} could not read this file ({}){}",
                status_words(run.status),
                if message.is_empty() {
                    String::new()
                } else {
                    format!(": {message}")
                }
            ),
        );
    }
    let manifest = out.join("manifest.json");
    let bytes = match std::fs::symlink_metadata(&manifest) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_STDOUT_BYTES * 4 => {
            std::fs::read(&manifest).map_err(|source| Error::Io {
                path: manifest.clone(),
                source,
            })?
        }
        Ok(_) => {
            return fail(
                report,
                format!(
                    "the {label} wrote a manifest.json that is not a regular file or is too large"
                ),
            )
        }
        Err(_) => {
            return fail(
                report,
                format!(
                    "the {label} finished but wrote no manifest.json, so there is nothing to read"
                ),
            )
        }
    };
    if !stderr.trim().is_empty() {
        report.push_at(Stage::Decode, Severity::Info, label.clone(), clip(&stderr));
    }
    // A community module's words go into the report and the design: no control characters.
    let bytes = match serde_json::from_slice::<Value>(&bytes) {
        Ok(mut value) => {
            scrub_text(&mut value);
            serde_json::to_vec(&value).unwrap_or(bytes)
        }
        Err(_) => bytes,
    };
    let model = crate::package::read_package(&out, &bytes, report)?;
    report.community_module = Some((info.name.clone(), info.version.to_string()));
    report.push_at(
        Stage::Decode,
        Severity::Info,
        label.clone(),
        format!(
            "this file was read by the community module {} {}, which is not part of Dutchman",
            info.name, info.version
        ),
    );
    Ok(model)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_community_modules_words_lose_control_characters() {
        let mut value = json!({
            "na\u{1b}me": ["a\u{1b}[31mred\nline", {"k\u{7}": "x\u{202e}y"}],
            "n": 3
        });
        scrub_text(&mut value);
        assert_eq!(
            value,
            json!({"name": ["a[31mred line", {"k": "xy"}], "n": 3})
        );
    }

    #[test]
    fn names_follow_the_rule() {
        for good in ["workpiece", "a", "my-tool", "x1", "a-b-c2"] {
            assert!(valid_name(good), "{good}");
        }
        let long = format!("a{}", "b".repeat(39));
        assert_eq!(long.len(), 40);
        assert!(valid_name(&long));
        for bad in [
            "",
            "1abc",
            "-a",
            "a-",
            "Abc",
            "a_b",
            "a b",
            "a.b",
            "é",
            &format!("a{}", "b".repeat(40)),
        ] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn names_dutchman_uses_are_reserved() {
        for name in [
            "electronics",
            "print",
            "printers",
            "pilot",
            "fixtures",
            "mcp",
            "web",
            "sync",
            "gui",
            "convert",
            "formats",
            "module",
            "help",
        ] {
            assert!(!valid_name(name), "{name}");
        }
    }

    #[test]
    fn a_program_name_gives_the_module_name() {
        assert_eq!(
            program_name(Path::new("/x/dutchman-workpiece")).unwrap(),
            "workpiece"
        );
        assert!(program_name(Path::new("/x/workpiece")).is_err());
        assert!(program_name(Path::new("/x/dutchman-print")).is_err());
        assert!(program_name(Path::new("/x/dutchman-Bad")).is_err());
        assert!(program_name(Path::new("/x/dutchman-")).is_err());
    }

    fn good() -> Value {
        json!({
            "schema": INFO_SCHEMA, "name": "demo", "version": "1.2.3-rc.1", "interface": 1,
            "extensions": ["TXT", ".Circuit.JSON"], "writes": ["abc"],
            "display_name": " Demo ", "author": "A. Person", "homepage": "https://example.com/demo",
            "future": true,
        })
    }

    #[test]
    fn a_good_info_is_read_and_cleaned() {
        let info = parse_info(&good(), "demo").unwrap();
        assert_eq!(info.name, "demo");
        assert_eq!(info.display_name.as_deref(), Some("Demo"));
        assert_eq!(info.version, semver::Version::parse("1.2.3-rc.1").unwrap());
        assert_eq!(info.interface, 1);
        assert_eq!(info.reads, ["txt", "circuit.json"]);
        assert_eq!(info.writes, ["abc"]);
        assert_eq!(info.author.as_deref(), Some("A. Person"));
        let bare =
            json!({"schema": INFO_SCHEMA, "name": "demo", "version": "0.1.0", "interface": 1});
        let bare = parse_info(&bare, "demo").unwrap();
        assert!(bare.reads.is_empty() && bare.writes.is_empty() && bare.author.is_none());
    }

    #[test]
    fn a_module_takes_assemblies_only_when_it_says_so() {
        assert!(!parse_info(&good(), "demo").unwrap().assemblies);
        let mut said = good();
        said["assemblies"] = json!(true);
        assert!(parse_info(&said, "demo").unwrap().assemblies);
        said["assemblies"] = json!("yes");
        assert!(parse_info(&said, "demo")
            .unwrap_err()
            .contains("true or false"));
    }

    #[test]
    fn a_module_gets_step_shapes_only_when_it_says_so() {
        assert!(!parse_info(&good(), "demo").unwrap().step_shapes);
        let mut said = good();
        said["step_shapes"] = json!(true);
        let info = parse_info(&said, "demo").unwrap();
        assert!(info.step_shapes && !info.assemblies);
        said["step_shapes"] = json!(1);
        let refused = parse_info(&said, "demo").unwrap_err();
        assert!(refused.contains("`step_shapes`") && refused.contains("true or false"));
    }

    fn broken(change: impl FnOnce(&mut Value)) -> String {
        let mut value = good();
        change(&mut value);
        parse_info(&value, "demo").unwrap_err()
    }

    #[test]
    fn a_wrong_info_is_refused_with_a_reason() {
        assert!(broken(|v| v["schema"] = json!("other/1")).contains("schema"));
        assert!(broken(|v| {
            v.as_object_mut().unwrap().remove("schema");
        })
        .contains("schema"));
        assert!(broken(|v| v["name"] = json!("other")).contains("name"));
        assert!(broken(|v| v["version"] = json!("1.2")).contains("SemVer"));
        assert!(broken(|v| v["interface"] = json!(2)).contains("Update Dutchman"));
        assert!(broken(|v| v["interface"] = json!(0)).contains("Update the module"));
        assert!(broken(|v| v["extensions"] = json!("txt")).contains("list"));
        assert!(broken(|v| v["extensions"] = json!([1])).contains("not text"));
        assert!(broken(|v| v["extensions"] = json!(["a b"])).contains("extension"));
        assert!(broken(|v| v["extensions"] = json!([""])).contains("extension"));
        assert!(broken(|v| v["writes"] = json!(["a".repeat(17)])).contains("extension"));
        let many: Vec<String> = (0..65).map(|n| format!("e{n}")).collect();
        assert!(broken(|v| v["writes"] = json!(many)).contains("more than 64"));
        assert!(broken(|v| v["writes"] = json!(["sc"])).contains("may not claim"));
        assert!(broken(|v| v["writes"] = json!(["SolidCraft"])).contains("may not claim"));
        assert!(broken(|v| v["homepage"] = json!("ftp://x")).contains("web address"));
        assert!(broken(|v| v["author"] = json!(5)).contains("text"));
        assert!(parse_info(&json!([1]), "demo").is_err());
    }

    #[test]
    fn a_reply_is_matched_with_the_handed_over_steps() {
        let steps = vec![
            ("s1".to_owned(), Some("Sketch".to_owned())),
            ("s2".to_owned(), Some("Pad".to_owned())),
            ("s3".to_owned(), None),
        ];
        let reply = json!({
            "schema": WRITTEN_SCHEMA, "ok": true, "history": "partly",
            "steps": [
                {"id": "s2", "outcome": "frozen", "reason": "r".repeat(600)},
                {"id": "s1", "outcome": "mapped"},
                {"id": "s1", "outcome": "dropped"},
                {"id": "zzz", "outcome": "mapped"},
                {"id": "s3", "outcome": "later"},
                {"outcome": "mapped"},
            ],
            "notes": [
                {"severity": "Dropped", "message": "n".repeat(1500)},
                {"severity": "odd", "message": "x"},
                {"message": "plain"},
                {"severity": "Info", "message": ""},
            ],
        });
        let written = parse_written(&reply, &steps, "demo module").unwrap();
        assert_eq!(written.history, Kept::Partly);
        let outcomes: Vec<Outcome> = written.steps.iter().map(|s| s.outcome).collect();
        assert_eq!(
            outcomes,
            [Outcome::Mapped, Outcome::Frozen, Outcome::NotReported]
        );
        assert_eq!(
            written.steps[1].reason.as_ref().unwrap().chars().count(),
            503
        );
        assert_eq!(written.steps[0].name.as_deref(), Some("Sketch"));
        assert_eq!(written.notes[0].severity, Severity::Dropped);
        assert_eq!(written.notes[0].message.chars().count(), 1003);
        assert_eq!(written.notes[1].severity, Severity::Degraded);
        assert_eq!(written.notes[2].severity, Severity::Info);
        let ours: Vec<&str> = written.notes[3..]
            .iter()
            .map(|n| n.message.as_str())
            .collect();
        assert_eq!(ours.len(), 3, "{ours:?}");
        assert!(ours[0].contains("did not hand over") && ours[0].contains("zzz"));
        assert!(ours[1].contains("more than once"));
        assert!(ours[2].contains("could not use"));
    }

    #[test]
    fn a_reply_without_the_basics_is_refused() {
        let steps: Vec<(String, Option<String>)> = Vec::new();
        for reply in [
            json!({"ok": true, "history": "kept"}),
            json!({"schema": "x/1", "ok": true, "history": "kept"}),
            json!({"schema": WRITTEN_SCHEMA, "history": "kept"}),
            json!({"schema": WRITTEN_SCHEMA, "ok": true}),
            json!({"schema": WRITTEN_SCHEMA, "ok": true, "history": "most"}),
        ] {
            assert!(
                parse_written(&reply, &steps, "demo module").is_err(),
                "{reply}"
            );
        }
        let fine = json!({"schema": WRITTEN_SCHEMA, "ok": true, "history": "none"});
        assert_eq!(
            parse_written(&fine, &steps, "demo module").unwrap().history,
            Kept::Nothing
        );
    }

    #[test]
    fn a_program_with_another_checksum_is_not_started_to_read() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join(file_name("boxes"));
        std::fs::write(&program, "#!/bin/sh\ntouch started\n").unwrap();
        let input = dir.path().join("plate.boxes");
        std::fs::write(&input, "synthetic").unwrap();
        let search = crate::PartSearch {
            module_sha256: Some("ab".repeat(32)),
            ..Default::default()
        };
        let with = program.to_str().unwrap();
        let mut report = Report::default();
        let error = crate::read_with_module(with, &input, &search, &mut report, None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("the boxes module changed since we installed it"),
            "{error}"
        );
        assert!(!dir.path().join("started").exists());
    }

    /// The program is right when it is asked `info`, and another one by the time it would read.
    #[cfg(unix)]
    #[test]
    fn a_program_swapped_after_info_is_not_started_to_read() {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("dutchman-boxes");
        let marker = dir.path().join("started");
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = read ]; then touch '{}'; exit 0; fi\n\
             echo '{{\"schema\":\"{INFO_SCHEMA}\",\"name\":\"boxes\",\"version\":\"1.0.0\",\"interface\":1,\"extensions\":[\"boxes\"]}}'\n\
             echo '# changed' >> '{}'\nexit 0\n",
            marker.display(),
            program.display()
        );
        let mut file = std::fs::File::create(&program).unwrap();
        file.write_all(script.as_bytes()).unwrap();
        file.sync_all().unwrap();
        drop(file);
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (hash, _) = crate::module_package::sha256_file(&program, 1 << 20).unwrap();
        let input = dir.path().join("plate.boxes");
        std::fs::write(&input, "synthetic").unwrap();
        let search = crate::PartSearch {
            module_sha256: Some(hash),
            ..Default::default()
        };
        let with = program.to_str().unwrap();
        let mut report = Report::default();
        let error = crate::read_with_module(with, &input, &search, &mut report, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("changed since we installed it"), "{error}");
        assert!(!marker.exists());
    }

    #[test]
    fn the_listing_skips_what_is_not_a_module() {
        let folder = tempfile::tempdir().unwrap();
        for name in [
            "dutchman-print",
            "dutchman-Bad",
            "notes.txt",
            "dutchman-",
            "other-tool",
        ] {
            std::fs::write(folder.path().join(name), "x").unwrap();
        }
        std::fs::create_dir(folder.path().join("dutchman-folder")).unwrap();
        assert!(programs_in(folder.path()).is_empty());
        assert!(programs_in(&folder.path().join("missing")).is_empty());
    }

    #[test]
    fn find_takes_a_path_and_refuses_odd_names() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("dutchman-x");
        std::fs::write(&program, "x").unwrap();
        assert_eq!(find(program.to_str().unwrap()).unwrap(), program);
        assert!(find(folder.path().to_str().unwrap()).is_err());
        assert!(find(folder.path().join("none").to_str().unwrap()).is_err());
        assert!(find("").unwrap_err().contains("name a module"));
        assert!(find("Bad Name").unwrap_err().contains("not a module name"));
        assert!(find("print").unwrap_err().contains("already uses"));
        assert!(find("no-such-module-anywhere")
            .unwrap_err()
            .contains("no module named"));
    }

    /// A program that answers `write` by sleeping, so only a cancel can end it early.
    #[cfg(unix)]
    fn sleeper(dir: &Path) -> PathBuf {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("dutchman-sleeper");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(b"#!/bin/sh\nsleep 30\n").unwrap();
        file.sync_all().unwrap();
        drop(file);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    fn sleeper_info() -> ModuleInfo {
        ModuleInfo {
            name: "sleeper".to_owned(),
            display_name: None,
            version: semver::Version::new(1, 0, 0),
            interface: 1,
            reads: Vec::new(),
            writes: vec!["abc".to_owned()],
            assemblies: false,
            step_shapes: false,
            author: None,
            homepage: None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_cancel_stops_the_module_and_keeps_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let program = sleeper(dir.path());
        let handover = dir.path().join("handover");
        std::fs::create_dir(&handover).unwrap();
        std::fs::write(handover.join("history.json"), r#"{"steps": []}"#).unwrap();
        let output = dir.path().join("out.abc");
        let cancel = Arc::new(AtomicBool::new(false));
        let limits = WriteLimits {
            cancel: Some(Arc::clone(&cancel)),
            ..WriteLimits::default()
        };
        let stopper = Arc::clone(&cancel);
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            stopper.store(true, Ordering::Relaxed);
        });
        let started = std::time::Instant::now();
        let result = write(
            &program,
            &sleeper_info(),
            &handover,
            &output,
            false,
            &limits,
        );
        thread.join().unwrap();
        assert_eq!(result.unwrap_err(), WRITE_CANCELED);
        assert!(started.elapsed() < Duration::from_secs(20));
        assert!(!output.exists());
        // A flag that is already set stops the write before the module is started.
        let started = std::time::Instant::now();
        let result = write(
            &program,
            &sleeper_info(),
            &handover,
            &output,
            false,
            &limits,
        );
        assert_eq!(result.unwrap_err(), WRITE_CANCELED);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_reply_is_audited_for_what_dutchman_works_around() {
        let steps = vec![
            ("s1".to_owned(), None),
            ("s2".to_owned(), None),
            ("s3".to_owned(), None),
        ];
        let reply = json!({
            "schema": WRITTEN_SCHEMA, "ok": true, "history": "partly",
            "steps": [
                {"id": "s2", "outcome": "frozen", "reason": "r".repeat(600)},
                {"id": "s1", "outcome": "mapped"},
                {"id": "s1", "outcome": "dropped"},
                {"id": "zzz", "outcome": "mapped"},
                {"id": "s3", "outcome": "later"},
                {"outcome": "mapped"},
            ],
            "notes": [
                {"severity": "Dropped", "message": "n".repeat(1500)},
                {"severity": "odd", "message": "x"},
                {"message": "plain"},
                {"severity": "Info", "message": ""},
                {"severity": "Info"},
            ],
        });
        let (_, audit) = parse_written_audited(&reply, &steps, "demo module").unwrap();
        assert_eq!(audit.unknown_ids, 1);
        assert_eq!(audit.first_unknown.as_deref(), Some("zzz"));
        assert_eq!(audit.repeated, 1);
        assert_eq!(audit.no_id, 1);
        assert_eq!(audit.bad_outcome, 1);
        assert_eq!(audit.long_reasons, 1);
        assert_eq!(audit.long_notes, 1);
        assert_eq!(audit.odd_severities, 2);
        assert_eq!(audit.unusable_notes, 2);
        let clean = json!({"schema": WRITTEN_SCHEMA, "ok": true, "history": "kept",
            "steps": [{"id": "s1", "outcome": "mapped"}],
            "notes": [{"severity": "Info", "message": "fine"}]});
        let (_, audit) = parse_written_audited(&clean, &steps, "demo module").unwrap();
        assert_eq!(audit, ReplyAudit::default());
    }

    #[test]
    fn every_wrong_field_of_an_info_answer_is_found_at_once() {
        let mut value = good();
        value["schema"] = json!("other/1");
        value["version"] = json!("1.2");
        value["writes"] = json!(["sc"]);
        value["homepage"] = json!("ftp://x");
        let fields = info_fields(&value, "demo").unwrap();
        assert!(fields.schema.is_err());
        assert!(fields.name.is_ok());
        assert!(fields.interface.is_ok());
        assert!(fields.version.is_err());
        assert!(fields.extensions.is_ok());
        assert!(fields.writes.unwrap_err().contains("may not claim"));
        assert!(fields.homepage.is_err());
        assert!(fields.author.is_ok());
        assert!(info_fields(&json!([1]), "demo").is_err());
        // The strict reading stops at the first of them, as it always did.
        assert!(parse_info(&value, "demo").unwrap_err().contains("schema"));
    }

    #[test]
    fn what_a_module_left_behind_is_listed_fault_by_fault() {
        let label = "demo module";
        let folder = tempfile::tempdir().unwrap();
        let name = OsStr::new("result.txt");
        let faults = |limit: u64| -> Vec<StagedFault> {
            staged_faults(folder.path(), name, limit, label)
                .unwrap()
                .into_iter()
                .map(|(kind, _)| kind)
                .collect()
        };
        assert_eq!(faults(10), [StagedFault::Missing]);
        std::fs::write(folder.path().join("other.txt"), "x").unwrap();
        assert_eq!(faults(10), [StagedFault::Missing, StagedFault::Extra]);
        std::fs::write(folder.path().join("result.txt"), "").unwrap();
        assert_eq!(faults(10), [StagedFault::Extra, StagedFault::Empty]);
        std::fs::remove_file(folder.path().join("other.txt")).unwrap();
        std::fs::write(folder.path().join("result.txt"), "0123456789ab").unwrap();
        assert_eq!(faults(10), [StagedFault::TooBig]);
        assert!(faults(100).is_empty());
        assert!(check_staged(folder.path(), name, 100, label).is_ok());
        assert!(check_staged(folder.path(), name, 10, label)
            .unwrap_err()
            .contains("larger than Dutchman accepts"));
    }
}
