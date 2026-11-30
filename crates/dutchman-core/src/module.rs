//! Optional modules: separate programs that read a file Dutchman does not.
//!
//! Modules use the newer bundled or per-user `dutchman-<name>` copy, with bundled winning ties.
//! PATH is used only when neither installed copy exists. It answers `info --json` (what it reads), `detect <file>
//! --json` (does it read this one) and `read <file> --out <dir> --json` (write a placed-parts
//! package, see [`crate::package`]). Dutchman reads that package like any other input.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::package::read_package;
use crate::{Error, Format, Model, Report, Severity, Stage};

/// The command name of the electronics module: `dutchman-electronics`.
pub const ELECTRONICS: &str = "electronics";

/// The module interface version this Dutchman speaks.
pub const INTERFACE: u64 = 1;

/// Where to get the electronics module.
pub const ELECTRONICS_URL: &str = "https://github.com/dutchman-cad/dutchman-electronics";

/// The extensions recognised while the module is absent, so a board file gets "needs the
/// electronics module" instead of an unknown-file error. With the module installed, its own
/// `info` listing decides.
pub const FALLBACK_EXTENSIONS: &[&str] = &["PcbDoc"];

/// The most a module may write into its output folder.
const MAX_OUTPUT_BYTES: u64 = 4 << 30;
/// The most files a module may write into its output folder.
const MAX_OUTPUT_FILES: u64 = 100_000;
/// The most of a module's output on stdout or stderr Dutchman keeps.
const MAX_STDOUT_BYTES: u64 = 16 << 20;
const MAX_STDERR_BYTES: u64 = 64 << 10;
/// The longest part of a module's own message shown in an error.
const MAX_MESSAGE_CHARS: usize = 2000;

/// What bounds one run of a module.
#[derive(Clone, Debug)]
pub struct Limits {
    /// How long `read` may run before it is stopped.
    pub timeout: Duration,
    /// How long the quick questions, `info` and `detect`, may take.
    pub query_timeout: Duration,
    /// The most bytes of files the module may leave in its output folder.
    pub output_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(600),
            query_timeout: Duration::from_secs(15),
            output_bytes: MAX_OUTPUT_BYTES,
        }
    }
}

/// What `info --json` says about a module.
#[derive(Clone, Debug)]
pub struct Info {
    pub name: String,
    pub version: String,
    pub interface: u64,
    /// Every extension the module reads, lowercase, without the dot.
    pub extensions: Vec<String>,
    /// Advertised suffix spelling, for case-sensitive file dialogs.
    pub advertised_extensions: Vec<String>,
    pub read_options: Option<Value>,
}

/// The message for a board file when the module is not installed.
pub fn missing_message() -> String {
    format!(
        "this is a circuit board file, and Dutchman reads those with its electronics module, which is \
         not installed. Install `dutchman-electronics` next to `dutchman` or on your PATH: {ELECTRONICS_URL}"
    )
}

/// The electronics module, when it is installed.
pub fn find() -> Option<PathBuf> {
    select(
        dutchman_launcher::module_candidates(ELECTRONICS),
        &mut Report::default(),
    )
}

/// Prefer usable copies; equal versions keep the bundled copy.
/// If none works, retain the first candidate so reading reports why it cannot run.
pub(crate) fn select(candidates: Vec<PathBuf>, report: &mut Report) -> Option<PathBuf> {
    let fallback = candidates.first().cloned();
    let mut selected: Option<(PathBuf, semver::Version)> = None;
    for path in candidates {
        let version = info(&path, &Limits::default()).and_then(|info| {
            semver::Version::parse(&info.version).map_err(|err| {
                Error::Module(format!(
                    "module version {} is not supported: {err}",
                    info.version
                ))
            })
        });
        match version {
            Ok(version) => {
                if selected
                    .as_ref()
                    .is_none_or(|(_, current)| version.cmp_precedence(current).is_gt())
                {
                    selected = Some((path, version));
                }
            }
            Err(err) => report.push_at(
                Stage::Decode,
                Severity::Info,
                "electronics module",
                format!("Skipped electronics module at {}: {err}", path.display()),
            ),
        }
    }
    selected.map(|(path, _)| path).or(fallback)
}

/// Whether the electronics module is installed.
pub fn installed() -> bool {
    find().is_some()
}

/// A module program as it was when asked: path, modification time and size.
type Stamp = (PathBuf, Option<std::time::SystemTime>, u64);
type Cache = Mutex<HashMap<Stamp, Info>>;
static INFO_CACHE: OnceLock<Cache> = OnceLock::new();

/// Latest already-discovered installed electronics release, without starting a module.
/// Only the release string leaves the discovery cache.
pub fn cached_version() -> Option<String> {
    let cache = INFO_CACHE.get()?.lock().ok()?;
    cache
        .iter()
        .filter(|((path, modified, size), info)| {
            info.interface == INTERFACE
                && std::fs::metadata(path)
                    .ok()
                    .is_some_and(|m| m.len() == *size && m.modified().ok() == *modified)
        })
        .filter_map(|(_, info)| semver::Version::parse(&info.version).ok())
        .max()
        .map(|v| v.to_string())
}

/// Asks a module what it reads. Answers are remembered per program file as it is now (path,
/// modification time and size), so an upgraded module is asked again. A failure is never
/// remembered: the next call tries again.
pub fn info(program: &Path, limits: &Limits) -> Result<Info, Error> {
    let cache = INFO_CACHE.get_or_init(Default::default);
    let stamp = std::fs::metadata(program)
        .ok()
        .map(|meta| (program.to_path_buf(), meta.modified().ok(), meta.len()));
    if let Some(stamp) = &stamp {
        if let Ok(cache) = cache.lock() {
            if let Some(found) = cache.get(stamp) {
                return Ok(found.clone());
            }
        }
    }
    let fresh = ask_info(program, limits).map_err(Error::Module)?;
    if let (Some(stamp), Ok(mut cache)) = (stamp, cache.lock()) {
        cache.retain(|(path, _, _), _| path != &stamp.0);
        cache.insert(stamp, fresh.clone());
    }
    Ok(fresh)
}

fn ask_info(program: &Path, limits: &Limits) -> Result<Info, String> {
    let run = run(
        program,
        &["info".as_ref(), "--json".as_ref()],
        limits.query_timeout,
    )
    .map_err(|err| cannot_start(program, &err))?;
    if run.timed_out || !run.status.is_some_and(|status| status.success()) {
        return Err(format!(
            "the electronics module at {} did not answer `info --json`{}",
            program.display(),
            detail(&run)
        ));
    }
    let value: Value = serde_json::from_slice(&run.stdout).map_err(|err| {
        format!(
            "the electronics module at {} answered `info --json` with something that is not JSON: {err}",
            program.display()
        )
    })?;
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(ELECTRONICS)
        .to_owned();
    let version = value
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_owned();
    let interface = value.get("interface").and_then(Value::as_u64).unwrap_or(0);
    let advertised_extensions: Vec<String> = value
        .get("extensions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|ext| ext.trim_start_matches('.').to_owned())
        .filter(|ext| !ext.is_empty())
        .collect();
    let extensions = advertised_extensions
        .iter()
        .map(|ext| ext.to_ascii_lowercase())
        .collect();
    Ok(Info {
        name,
        version,
        interface,
        extensions,
        advertised_extensions,
        read_options: value.get("read_options").cloned(),
    })
}

/// Extensions of circuit board files, used only when the installed module cannot be run, so such
/// a file gets the module's own error and not "unknown format".
const BOARD_LIKE_EXTENSIONS: &[&str] = &["PcbDoc", "kicad_pcb", "brd", "SchDoc"];

/// Whether the installed electronics module reads files with this extension. When the module is
/// installed but cannot be run, a board-like extension still counts, and `read` then says why
/// the module could not be run.
pub fn reads_extension(ext: &str) -> bool {
    let Some(program) = find() else {
        return false;
    };
    let ext = ext.trim_start_matches('.');
    match info(&program, &Limits::default()) {
        Ok(info) => info.extensions.iter().any(|e| e.eq_ignore_ascii_case(ext)),
        Err(_) => BOARD_LIKE_EXTENSIONS
            .iter()
            .any(|e| e.eq_ignore_ascii_case(ext)),
    }
}

/// Read a known option's advertised values; older modules accept the original options.
fn read_option_accepts(options: Option<&Value>, name: &str, value: &str) -> bool {
    match options {
        None => matches!(
            (name, value),
            ("bodies", "standard" | "file")
                | ("copper", "outer" | "all")
                | ("accept_overlay", "laminate")
        ),
        Some(options) => options
            .get(name)
            .and_then(|v| v.get("values"))
            .and_then(Value::as_array)
            .is_some_and(|values| values.iter().any(|v| v.as_str() == Some(value))),
    }
}

/// Solder mask shape requested from the electronics module.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoardMask {
    /// Follow the copper surface.
    #[default]
    Conformal,
    /// Use a flat sheet.
    Flat,
}
impl BoardMask {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Conformal => "conformal",
            Self::Flat => "flat",
        }
    }
}
impl std::fmt::Display for BoardMask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}
impl std::str::FromStr for BoardMask {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "conformal" => Ok(Self::Conformal),
            "flat" => Ok(Self::Flat),
            _ => Err("board mask must be conformal or flat".to_owned()),
        }
    }
}

/// Which component bodies the electronics module should use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoardBodies {
    /// Use Dutchman's realistic standard packages.
    Standard,
    /// Keep the board models and fill only missing models with stand-ins.
    #[default]
    File,
}
impl BoardBodies {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::File => "file",
        }
    }
}
impl std::fmt::Display for BoardBodies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}
impl std::str::FromStr for BoardBodies {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "standard" => Ok(Self::Standard),
            "file" => Ok(Self::File),
            _ => Err("board bodies must be standard or file".to_owned()),
        }
    }
}

/// Which copper layers of a board the module is asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopperLayers {
    /// The two outer faces only (the default).
    #[default]
    Outer,
    /// The outer faces and every inner copper layer (`read --copper all`).
    All,
}

impl CopperLayers {
    /// Stable command-line and JSON spelling.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Outer => "outer",
            Self::All => "all",
        }
    }
}

impl std::fmt::Display for CopperLayers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl std::str::FromStr for CopperLayers {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "outer" => Ok(Self::Outer),
            "all" => Ok(Self::All),
            _ => Err("copper must be outer or all".to_owned()),
        }
    }
}

/// Reads `input` with the installed electronics module.
pub fn read(
    input: &Path,
    copper: CopperLayers,
    bodies: BoardBodies,
    report: &mut Report,
) -> Result<Model, Error> {
    let program = select(dutchman_launcher::module_candidates(ELECTRONICS), report).ok_or(
        Error::NotSupportedYet {
            format: Format::ModuleBoard,
        },
    )?;
    read_with(&program, input, copper, bodies, &Limits::default(), report)
}

/// Reads `input` with the module `program`: checks its interface and that it reads this file,
/// runs `read` into a temporary folder, reads the package it wrote there and deletes the folder.
pub fn read_with(
    program: &Path,
    input: &Path,
    copper: CopperLayers,
    bodies: BoardBodies,
    limits: &Limits,
    report: &mut Report,
) -> Result<Model, Error> {
    read_board_with(
        program,
        input,
        copper,
        bodies,
        BoardMask::default(),
        None,
        limits,
        report,
    )
}

/// Read a board using advertised mask and variant options.
#[allow(clippy::too_many_arguments)]
pub fn read_board_with(
    program: &Path,
    input: &Path,
    copper: CopperLayers,
    bodies: BoardBodies,
    mask: BoardMask,
    variant: Option<&str>,
    limits: &Limits,
    report: &mut Report,
) -> Result<Model, Error> {
    read_board_models_with(
        program, input, copper, bodies, mask, variant, None, limits, report,
    )
}

/// Read a board with a user-selected models folder.
#[allow(clippy::too_many_arguments)]
pub fn read_board_models_with(
    program: &Path,
    input: &Path,
    copper: CopperLayers,
    bodies: BoardBodies,
    mask: BoardMask,
    variant: Option<&str>,
    models_dir: Option<&Path>,
    limits: &Limits,
    report: &mut Report,
) -> Result<Model, Error> {
    let env_models = std::env::var_os("DUTCHMAN_MODELS_DIR").map(std::path::PathBuf::from);
    let models_dir = models_dir.or(env_models.as_deref());
    let info = info(program, limits).map_err(|err| match err {
        Error::Module(reason) => Error::Module(format!(
            "the electronics module is installed but could not be run: {reason}"
        )),
        other => other,
    })?;
    if info.interface != INTERFACE {
        return Err(Error::Module(format!(
            "the electronics module {} speaks module interface {}, and this Dutchman speaks interface {INTERFACE}. \
             Install a matching version: {ELECTRONICS_URL}",
            info.version, info.interface
        )));
    }
    let extension = input
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or_default();
    if !info
        .extensions
        .iter()
        .any(|e| e.eq_ignore_ascii_case(extension))
    {
        return Err(Error::Module(format!(
            "the installed electronics module {} does not read .{extension} files; it reads {}",
            info.version,
            info.extensions
                .iter()
                .map(|e| format!(".{e}"))
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    if let Some(false) = detects(program, input, limits) {
        return Err(Error::Module(format!(
            "the electronics module {} says {} is not a circuit board it reads, so Dutchman does not treat it as one (the module decides this from the file's contents and its name)",
            info.version,
            input.display()
        )));
    }
    let scratch = tempfile::Builder::new()
        .prefix("dutchman-module-")
        .tempdir()
        .map_err(|source| Error::Io {
            path: std::env::temp_dir(),
            source,
        })?;
    let out = scratch.path();
    let supports =
        |option: &str, value: &str| read_option_accepts(info.read_options.as_ref(), option, value);
    let supports_bodies = supports("bodies", bodies.name());
    let supports_mask = supports("mask", mask.name());
    let mut supports_variant = info
        .read_options
        .as_ref()
        .is_some_and(|v| v.get("variant").is_some() || v.get("variants").is_some());

    if let Some(name) = variant.filter(|_| !supports_variant) {
        let mut base_report = Report::default();
        let _ = read_board_models_with(
            program,
            input,
            copper,
            bodies,
            mask,
            None,
            models_dir,
            limits,
            &mut base_report,
        )?;
        supports_variant = base_report.board_variants.iter().any(|v| v == name);
    }
    // `--copper all` (when asked for) first, then one `--accept-overlay <kind>` for each kind
    // the module only sends when told. An older module rejects an option it does not know.
    let read_args = |copper_all: bool,
                     accept: bool,
                     body: bool,
                     mask_arg: bool,
                     variant_arg: bool|
     -> Vec<&OsStr> {
        let mut args: Vec<&OsStr> = vec![
            "read".as_ref(),
            input.as_os_str(),
            "--out".as_ref(),
            out.as_os_str(),
            "--json".as_ref(),
        ];
        if let Some(folder) = models_dir {
            args.extend([OsStr::new("--models"), folder.as_os_str()]);
        }
        if mask_arg && supports_mask {
            args.extend([OsStr::new("--mask"), OsStr::new(mask.name())]);
        }
        if variant_arg && supports_variant {
            if let Some(name) = variant {
                args.extend([OsStr::new("--variant"), OsStr::new(name)]);
            }
        }
        if body {
            args.extend([OsStr::new("--bodies"), OsStr::new(bodies.name())]);
        }
        if copper_all {
            args.push(OsStr::new("--copper"));
            args.push(OsStr::new("all"));
        }
        if accept {
            for kind in crate::package::ACCEPTED_OVERLAY_KINDS {
                args.push(OsStr::new("--accept-overlay"));
                args.push(OsStr::new(kind));
            }
        }
        args
    };
    let want_copper = copper == CopperLayers::All && supports("copper", "all");
    let mut run = run(
        program,
        &read_args(
            want_copper,
            supports("accept_overlay", "laminate"),
            supports_bodies,
            true,
            true,
        ),
        limits.timeout,
    )
    .map_err(|err| Error::Module(cannot_start(program, &err)))?;
    // Which options an older module turned down: the one extra read leaves out only those.
    let (mut copper_unsupported, mut accept_unsupported) = (
        copper == CopperLayers::All && !want_copper,
        !supports("accept_overlay", "laminate"),
    );
    let mut bodies_unsupported = !supports_bodies;
    let mut mask_used = true;
    let mut variant_used = true;
    if !run.timed_out && !run.status.is_some_and(|s| s.success()) {
        let said = format!("{}{}", lossy(&run.stderr), lossy(&run.stdout)).to_ascii_lowercase();
        let rejected = said.contains("unexpected argument")
            || said.contains("unrecognized")
            || said.contains("unknown option")
            || said.contains("unknown argument");
        let names_copper = said.contains("--copper");
        let names_accept = said.contains("--accept-overlay");
        let names_bodies = said.contains("--bodies");
        let names_extra = said.contains("--mask") || said.contains("--variant");
        if rejected
            || names_copper
            || names_accept
            || names_bodies
            || said.contains("--mask")
            || said.contains("--variant")
        {
            let unnamed =
                rejected && !names_copper && !names_accept && !names_bodies && !names_extra;
            mask_used = !said.contains("--mask") && !unnamed;
            variant_used = !said.contains("--variant") && !unnamed;
            bodies_unsupported = !supports_bodies
                || names_bodies
                || (rejected && !names_copper && !names_accept && !names_extra);
            // `--copper` came before `--accept-overlay` in modules, so one that does not know
            // `--copper` does not know `--accept-overlay` either. An error that names only
            // `--accept-overlay` keeps `--copper`; one that names neither leaves both out.
            accept_unsupported = !names_bodies && !names_extra;
            copper_unsupported =
                want_copper && (names_copper || (!names_accept && !names_bodies && !names_extra));
            run = self::run(
                program,
                &read_args(
                    want_copper && !copper_unsupported,
                    !accept_unsupported && supports("accept_overlay", "laminate"),
                    !bodies_unsupported,
                    mask_used,
                    variant_used,
                ),
                limits.timeout,
            )
            .map_err(|err| Error::Module(cannot_start(program, &err)))?;
        }
    }
    report.board_mask = (mask_used && supports_mask).then(|| mask.name().to_owned());
    report.board_variant = variant
        .filter(|_| variant_used && supports_variant)
        .map(str::to_owned);
    if variant.is_some() && report.board_variant.is_none() {
        return Err(Error::Module("The electronics module does not support this variant selection yet; update it and try again.".to_owned()));
    }
    report.board_bodies = if bodies_unsupported {
        None
    } else {
        Some(bodies.name().to_owned())
    };
    let stderr = lossy(&run.stderr);
    let fail = |report: &mut Report, message: String| {
        if !stderr.trim().is_empty() {
            report.push_at(
                Stage::Decode,
                Severity::Info,
                "electronics module",
                clip(&stderr),
            );
        }
        Err(Error::Module(message))
    };
    if run.timed_out {
        return fail(
            report,
            format!(
                "the electronics module did not finish reading this file within {} seconds and was stopped",
                limits.timeout.as_secs()
            ),
        );
    }
    let said = serde_json::from_slice::<Value>(&run.stdout).ok();
    let refused = said
        .as_ref()
        .is_some_and(|v| v.get("ok") == Some(&Value::Bool(false)));
    let success = run.status.is_some_and(|status| status.success());
    if !success || refused {
        let message = said
            .as_ref()
            .and_then(|v| {
                ["message", "error", "reason"]
                    .iter()
                    .find_map(|key| v.get(key).and_then(Value::as_str))
            })
            .map(str::to_owned)
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| stderr.trim().to_owned());
        return fail(
            report,
            format!(
                "the electronics module could not read this file ({}){}",
                status_words(run.status),
                if message.is_empty() {
                    String::new()
                } else {
                    format!(": {}", clip(&message))
                }
            ),
        );
    }
    if let Err(message) = measure(out, limits.output_bytes) {
        return fail(report, message);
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
                "the electronics module wrote a manifest.json that is not a regular file or is too large"
                    .to_owned(),
            )
        }
        Err(_) => {
            return fail(
                report,
                "the electronics module finished but wrote no manifest.json, so there is nothing to read"
                    .to_owned(),
            )
        }
    };
    if let Ok(manifest) = serde_json::from_slice::<Value>(&bytes) {
        report.board_summary = Some(board_summary(&manifest));
        if supports_variant || manifest.get("variants").is_some() {
            report.board_variants = board_variants(&manifest);
            if let Some(said) = &said {
                for name in board_variants(said) {
                    if report.board_variants.len() < 1024 && !report.board_variants.contains(&name)
                    {
                        report.board_variants.push(name);
                    }
                }
            }
        }
    }
    if report.board_mask.is_none() && (supports_mask || mask == BoardMask::Flat) {
        report.push_at(Stage::Decode, Severity::Degraded, "electronics module", "The electronics module does not support the selected solder mask mode yet; its default was used. Update the module to choose a solder mask mode.".to_owned());
    }
    if bodies_unsupported {
        report.push_at(Stage::Decode, Severity::Degraded, "electronics module", "The electronics module does not support the selected part bodies mode; its own default was used. Install a newer electronics module to choose part bodies.".to_owned());
    }
    if accept_unsupported {
        report.push_at(
            Stage::Decode,
            Severity::Info,
            "electronics module",
            format!(
                "the installed electronics module {} does not support `--accept-overlay`, so it sent no laminate and an opaque solder mask; install a newer module for those: {ELECTRONICS_URL}",
                info.version
            ),
        );
    }
    if copper_unsupported {
        report.push_at(
            Stage::Decode,
            Severity::Degraded,
            "electronics module",
            format!(
                "the installed electronics module {} does not support `--copper all`, so only the top and bottom copper layers were read; install a newer module for inner layers: {ELECTRONICS_URL}",
                info.version
            ),
        );
    }
    read_package(out, &bytes, report)
}

/// `Some(true)` when the module says it reads the file, `Some(false)` when it says it does not,
/// `None` when it gave no usable answer (`read` then says what is wrong).
fn detects(program: &Path, input: &Path, limits: &Limits) -> Option<bool> {
    let run = run(
        program,
        &["detect".as_ref(), input.as_os_str(), "--json".as_ref()],
        limits.query_timeout,
    )
    .ok()?;
    if run.timed_out || !run.status.is_some_and(|status| status.success()) {
        return None;
    }
    let value: Value = serde_json::from_slice(&run.stdout).ok()?;
    match value.get("detection").and_then(Value::as_str)? {
        "no" => Some(false),
        "yes" | "maybe_by_name" => Some(true),
        _ => None,
    }
}

/// Fails when the folder holds more than `limit` bytes or too many files.
fn measure(dir: &Path, limit: u64) -> Result<(), String> {
    let (mut bytes, mut files) = (0u64, 0u64);
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            files += 1;
            if meta.is_dir() {
                pending.push(entry.path());
            } else {
                bytes = bytes.saturating_add(meta.len());
            }
            if bytes > limit || files > MAX_OUTPUT_FILES {
                return Err(format!(
                    "the electronics module wrote more than Dutchman accepts ({} GiB or {MAX_OUTPUT_FILES} files), so the file was not read",
                    limit >> 30
                ));
            }
        }
    }
    Ok(())
}

struct Run {
    status: Option<ExitStatus>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    timed_out: bool,
}

fn drain(mut pipe: impl Read + Send + 'static, keep: u64) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let _ = (&mut pipe).take(keep).read_to_end(&mut kept);
        // Read the rest so the module never blocks on a full pipe.
        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
        kept
    })
}

/// Runs `program`, keeping a bounded part of its output, and stops it at `timeout`.
fn run(program: &Path, args: &[&OsStr], timeout: Duration) -> std::io::Result<Run> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().map(|p| drain(p, MAX_STDOUT_BYTES));
    let stderr = child.stderr.take().map(|p| drain(p, MAX_STDERR_BYTES));
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if Instant::now() >= deadline {
            timed_out = true;
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    // After a timeout a child of the module may still hold the pipes: leave the readers behind.
    let collect = |handle: Option<std::thread::JoinHandle<Vec<u8>>>| {
        if timed_out {
            return Vec::new();
        }
        handle.and_then(|h| h.join().ok()).unwrap_or_default()
    };
    Ok(Run {
        status,
        stdout: collect(stdout),
        stderr: collect(stderr),
        timed_out,
    })
}

fn cannot_start(program: &Path, err: &std::io::Error) -> String {
    format!(
        "the electronics module at {} could not be started: {err}",
        program.display()
    )
}

fn status_words(status: Option<ExitStatus>) -> String {
    match status {
        Some(status) => match status.code() {
            Some(code) => format!("exit status {code}"),
            None => "stopped by a signal".to_owned(),
        },
        None => "no exit status".to_owned(),
    }
}

fn detail(run: &Run) -> String {
    let stderr = lossy(&run.stderr);
    let stderr = stderr.trim();
    let how = if run.timed_out {
        "it timed out".to_owned()
    } else {
        status_words(run.status)
    };
    if stderr.is_empty() {
        format!(" ({how})")
    } else {
        format!(" ({how}): {}", clip(stderr))
    }
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn clip(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() <= MAX_MESSAGE_CHARS {
        return text.to_owned();
    }
    let kept: String = text.chars().take(MAX_MESSAGE_CHARS).collect();
    format!("{kept}...")
}

/// Plain description of the contents listed by the electronics module.
fn board_summary(manifest: &Value) -> String {
    let mut items = vec!["Board".to_owned()];
    let overlays = manifest.get("overlays").and_then(Value::as_array);
    for (kind, label) in [
        ("copper", "copper"),
        ("mask", "solder mask"),
        ("silkscreen", "silkscreen"),
        ("laminate", "laminate"),
    ] {
        if overlays.is_some_and(|rows| {
            rows.iter()
                .any(|row| row.get("kind").and_then(Value::as_str) == Some(kind))
        }) {
            items.push(label.to_owned());
        }
    }
    if let Some(parts) = manifest.get("parts").and_then(Value::as_array) {
        // The manifest includes the board substrate itself.
        let count = parts.len().saturating_sub(1);
        items.push(format!(
            "{count} {}",
            if count == 1 { "part" } else { "parts" }
        ));
    }
    let last = items.pop().unwrap_or_default();
    if items.is_empty() {
        format!("{last}.")
    } else {
        format!("{} and {last}.", items.join(", "))
    }
}

/// Available board variants advertised by a module manifest or Info notes.
pub fn board_variants(value: &Value) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(items) = value.get("variants").and_then(Value::as_array) {
        for item in items.iter().take(1024) {
            if let Some(name) = item
                .as_str()
                .or_else(|| item.get("name").and_then(Value::as_str))
            {
                if names.len() < 1024 && !names.iter().any(|n| n == name) {
                    names.push(name.to_owned());
                }
            }
        }
    }
    if let Some(notes) = value.get("notes").and_then(Value::as_array) {
        for note in notes.iter().take(1024) {
            let message = note
                .as_str()
                .or_else(|| note.get("message").and_then(Value::as_str))
                .unwrap_or_default();
            if let Some(rest) = message.strip_prefix("Available variants: ") {
                for name in rest
                    .split(';')
                    .next()
                    .unwrap_or_default()
                    .split(',')
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                {
                    if names.len() < 1024 && !names.iter().any(|n| n == name) {
                        names.push(name.to_owned());
                    }
                }
            }
        }
    }
    names
}

#[cfg(test)]
#[cfg(unix)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Held by every test here: each writes a module script and runs it. A script still open
    /// for writing when another test forks is inherited by that child, and running it then
    /// fails with "text file busy".
    pub(super) fn scripts() -> std::sync::MutexGuard<'static, ()> {
        static SCRIPTS: std::sync::Mutex<()> = std::sync::Mutex::new(());
        SCRIPTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A module script: `read` body is the shell text run for `read`.
    fn fake(dir: &Path, interface: u64, read: &str) -> PathBuf {
        let path = dir.join("dutchman-electronics");
        let script = format!(
            r#"#!/bin/sh
case "$1" in
info) echo '{{"schema":"dutchman.module-info/1","name":"electronics","version":"9.9.9","interface":{interface},"extensions":["PcbDoc","kicad_pcb"]}}' ;;
detect) echo '{{"schema":"dutchman.module-detect/1","detection":"yes","format":"altium_pcbdoc"}}' ;;
read) in="$2"; out="$4"
{read}
;;
esac
"#
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn ok_read() -> String {
        r#"echo step > "$out/b.step"
printf '%s' '{"schema":"dutchman.parts/1","name":"Tiny","models":[{"id":"m","file":"b.step"}],"parts":[{"name":"Board","model":"m"}]}' > "$out/manifest.json"
cat "$out/manifest.json""#
            .to_owned()
    }

    fn board(dir: &Path) -> PathBuf {
        let path = dir.join("tiny.PcbDoc");
        std::fs::write(&path, b"board").unwrap();
        path
    }

    fn run_read(read: &str, limits: &Limits) -> Result<Model, Error> {
        let dir = tempfile::tempdir().unwrap();
        let program = fake(dir.path(), 1, read);
        read_with(
            &program,
            &board(dir.path()),
            CopperLayers::Outer,
            BoardBodies::Standard,
            limits,
            &mut Report::default(),
        )
    }

    #[test]
    fn model_sources_chosen_folder_is_forwarded() {
        let _scripts = scripts();
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("args");
        let program = fake(
            dir.path(),
            1,
            &format!("echo \"$*\" > '{}'\n{}", log.display(), ok_read()),
        );
        let folder = dir.path().join("My models");
        let _ = read_board_models_with(
            &program,
            &board(dir.path()),
            CopperLayers::Outer,
            BoardBodies::Standard,
            BoardMask::Conformal,
            None,
            Some(&folder),
            &Limits::default(),
            &mut Report::default(),
        );
        let args = std::fs::read_to_string(log).unwrap();
        assert!(args.contains(&format!("--models {}", folder.display())));
    }

    #[test]
    fn board_contents_summary() {
        assert_eq!(
            super::board_summary(
                &serde_json::json!({"parts":[{},{},{}],"overlays":[{"kind":"copper"},{"kind":"mask"}]})
            ),
            "Board, copper, solder mask and 2 parts."
        );
        assert_eq!(super::board_summary(&serde_json::json!({})), "Board.");
    }

    #[test]
    fn advertised_mask_is_forwarded_and_rejected_mask_retries() {
        let _scripts = scripts();
        for (advertise, reject) in [(false, false), (true, false), (true, true)] {
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().join("args");
            let check = if reject {
                "case \" $* \" in *' --mask '*) echo 'unknown option --mask' >&2; exit 2;; esac"
            } else {
                ""
            };
            let body = format!("echo \"$*\" >> '{}'\n{check}\n{}", log.display(), ok_read());
            let program = fake(dir.path(), 1, &body);
            let script = std::fs::read_to_string(&program).unwrap().replace(
                "\"interface\":1",
                "\"read_options\":{\"mask\":{\"values\":[\"conformal\",\"flat\"]},\"bodies\":{\"values\":[\"standard\"]}},\"interface\":1");
            if advertise {
                std::fs::write(&program, script).unwrap();
            }
            let mut report = Report::default();
            let _ = read_board_with(
                &program,
                &board(dir.path()),
                CopperLayers::Outer,
                BoardBodies::Standard,
                BoardMask::Flat,
                None,
                &Limits::default(),
                &mut report,
            );
            let args = std::fs::read_to_string(log).unwrap();
            assert_eq!(args.contains("--mask flat"), advertise, "{args}");
            assert_eq!(args.lines().count(), if reject { 2 } else { 1 });
            assert_eq!(
                report.board_mask.as_deref(),
                if advertise && !reject {
                    Some("flat")
                } else {
                    None
                }
            );
        }
    }

    #[test]
    fn manifest_variants_enable_named_read() {
        let _scripts = scripts();
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("args");
        let source = dir.path().join("source.step");
        std::fs::write(&source, crate::package::box_step("Board", [7.0, 5.0, 1.0])).unwrap();
        let package_read = ok_read().replace(
            "echo step > \"$out/b.step\"",
            &format!("cp '{}' \"$out/b.step\"", source.display()),
        );
        let body = format!(
            "echo \"$*\" >> '{}'\n{}",
            log.display(),
            package_read.replace(
                "\"name\":\"Tiny\"",
                "\"name\":\"Tiny\",\"variants\":[\"A\",\"B\"]"
            )
        );
        let program = fake(dir.path(), 1, &body);
        let mut report = Report::default();
        let _ = read_board_with(
            &program,
            &board(dir.path()),
            CopperLayers::Outer,
            BoardBodies::Standard,
            BoardMask::Conformal,
            Some("B"),
            &Limits::default(),
            &mut report,
        )
        .unwrap();
        let args = std::fs::read_to_string(log).unwrap();
        assert_eq!(args.lines().count(), 2, "{args}");
        assert!(
            args.lines().last().unwrap().contains("--variant B"),
            "{args}"
        );
        assert_eq!(report.board_variant.as_deref(), Some("B"));
        assert_eq!(report.board_variants, vec!["A", "B"]);
    }

    #[test]
    fn info_preserves_optional_read_options() {
        let _scripts = scripts();
        let dir = tempfile::tempdir().unwrap();
        let program = fake(dir.path(), 1, "exit 0");
        assert!(info(&program, &Limits::default())
            .unwrap()
            .read_options
            .is_none());
        let script = std::fs::read_to_string(&program).unwrap();
        let published = r#"{"bodies": {"values": ["standard","file"], "default": "standard"}, "copper": {"values": ["outer","all"], "default": "outer"}, "mask": {"values": ["conformal","flat"], "default": "conformal"}, "accept_overlay": {"values": ["laminate"]}}"#;
        let script = script.replace(
            "\"interface\":1",
            &format!("\"read_options\":{published},\"interface\":1"),
        );
        std::fs::write(&program, script).unwrap();
        let parsed = info(&program, &Limits::default()).unwrap();
        assert!(read_option_accepts(
            parsed.read_options.as_ref(),
            "bodies",
            "standard"
        ));
        assert_eq!(
            parsed.read_options,
            Some(serde_json::from_str(published).unwrap())
        );
        assert!(read_option_accepts(
            parsed.read_options.as_ref(),
            "copper",
            "all"
        ));
        assert!(read_option_accepts(
            parsed.read_options.as_ref(),
            "accept_overlay",
            "laminate"
        ));
    }

    #[test]
    fn advertised_read_options_and_legacy_defaults() {
        assert!(read_option_accepts(None, "bodies", "standard"));
        assert!(read_option_accepts(None, "bodies", "file"));
        let options = serde_json::json!({"bodies":{"values":["file"],"default":"file"},"mask":{"values":["flat"]}});
        assert!(read_option_accepts(Some(&options), "bodies", "file"));
        assert!(!read_option_accepts(Some(&options), "bodies", "standard"));
        assert!(!read_option_accepts(Some(&options), "copper", "all"));
    }

    #[test]
    fn file_bodies_are_explicit_and_reported() {
        let _scripts = scripts();
        let (report, calls) = read_bodies(&copper_echo(), CopperLayers::Outer, BoardBodies::File);
        assert!(calls[0].contains("--bodies file"));
        assert_eq!(report.board_bodies.as_deref(), Some("file"));
    }

    #[test]
    fn rejected_bodies_keeps_other_options() {
        let _scripts = scripts();
        let (report, calls) = read_copper(&rejecting("--bodies"), CopperLayers::All);
        assert!(calls[0].contains("--bodies standard"));
        assert!(!calls[2].contains("--bodies"));
        assert!(calls[2].contains("--copper all"));
        assert!(report.board_bodies.is_none());
    }

    #[test]
    fn a_failing_module_is_a_named_error_with_its_message() {
        let _scripts = scripts();
        let error = run_read(
            "echo 'layer table is truncated' >&2; exit 3",
            &Limits::default(),
        )
        .unwrap_err();
        let text = error.to_string();
        assert!(matches!(error, Error::Module(_)), "{text}");
        assert!(text.contains("exit status 3"), "{text}");
        assert!(text.contains("layer table is truncated"), "{text}");
    }

    #[test]
    fn a_module_saying_not_ok_shows_its_message() {
        let _scripts = scripts();
        let error = run_read(
            r#"echo '{"ok":false,"message":"unsupported board version"}'; exit 1"#,
            &Limits::default(),
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("unsupported board version"),
            "{error}"
        );
    }

    #[test]
    fn a_module_that_never_finishes_is_stopped() {
        let _scripts = scripts();
        let limits = Limits {
            timeout: Duration::from_millis(300),
            ..Limits::default()
        };
        let started = Instant::now();
        let error = run_read("sleep 30", &limits).unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(20));
        assert!(error.to_string().contains("did not finish"), "{error}");
    }

    #[test]
    fn a_module_without_a_manifest_is_a_named_error() {
        let _scripts = scripts();
        let error = run_read("exit 0", &Limits::default()).unwrap_err();
        assert!(error.to_string().contains("no manifest.json"), "{error}");
    }

    /// A module that records each `read` command line it is given beside the board.
    fn copper_echo() -> String {
        r#"echo "$*" >> "$(dirname "$in")/calls.log"
echo step > "$out/b.step"
printf '%s' '{"schema":"dutchman.parts/1","name":"Tiny","models":[{"id":"m","file":"b.step"}],"parts":[{"name":"Board","model":"m"}]}' > "$out/manifest.json"
cat "$out/manifest.json""#
            .to_owned()
    }

    /// Reads with the module `read` script and returns the report and each command line the
    /// module was run with. The package itself is not what these tests are about.
    fn read_copper(read: &str, copper: CopperLayers) -> (Report, Vec<String>) {
        read_bodies(read, copper, BoardBodies::Standard)
    }

    fn read_bodies(read: &str, copper: CopperLayers, bodies: BoardBodies) -> (Report, Vec<String>) {
        let dir = tempfile::tempdir().unwrap();
        let program = fake(dir.path(), 1, read);
        let mut report = Report::default();
        read_with(
            &program,
            &board(dir.path()),
            copper,
            bodies,
            &Limits::default(),
            &mut report,
        )
        .ok();
        let calls = std::fs::read_to_string(dir.path().join("calls.log")).unwrap_or_default();
        (report, calls.lines().map(str::to_owned).collect())
    }

    /// A `read` script that rejects any command line naming `flag`, as an older module does,
    /// and otherwise acts like `copper_echo`. Each run is recorded, so a rejected run shows once
    /// and an accepted one twice.
    fn rejecting(flag: &str) -> String {
        format!(
            "echo \"$*\" >> \"$(dirname \"$in\")/calls.log\"\ncase \"$*\" in *{flag}*) echo \"error: unexpected argument '{flag}' found\" >&2; exit 2 ;; esac\n{}",
            copper_echo()
        )
    }

    #[test]
    fn an_argparse_style_rejection_that_names_no_option_still_gets_one_plain_retry() {
        let _scripts = scripts();
        let older = format!(
            "echo \"$*\" >> \"$(dirname \"$in\")/calls.log\"\ncase \"$*\" in *--copper*|*--accept-overlay*) echo \"usage: electronics read [-h]\nerror: unrecognized arguments\" >&2; exit 2 ;; esac\n{}",
            copper_echo()
        );
        let (report, calls) = read_copper(&older, CopperLayers::All);
        assert_eq!(calls.len(), 3, "{calls:?}");
        assert!(
            !calls[2].contains("--copper") && !calls[2].contains("--accept-overlay"),
            "{calls:?}"
        );
        assert!(note(&report, "does not support `--accept-overlay`").is_some());
    }

    fn note<'a>(report: &'a Report, needle: &str) -> Option<&'a crate::report::Loss> {
        report.losses().iter().find(|l| l.detail.contains(needle))
    }

    #[test]
    fn both_options_are_passed_to_the_module_and_only_the_accepted_kinds_when_outer() {
        let _scripts = scripts();
        let (report, all) = read_copper(&copper_echo(), CopperLayers::All);
        assert_eq!(all.len(), 1, "{all:?}");
        assert!(
            all[0].ends_with("--json --bodies standard --copper all --accept-overlay laminate"),
            "{all:?}"
        );
        assert!(note(&report, "does not support").is_none());
        let (_, outer) = read_copper(&copper_echo(), CopperLayers::Outer);
        assert_eq!(outer.len(), 1, "{outer:?}");
        assert!(!outer[0].contains("--copper"), "{outer:?}");
        assert!(outer[0].ends_with("--accept-overlay laminate"), "{outer:?}");
        assert_eq!("all".parse::<CopperLayers>(), Ok(CopperLayers::All));
        assert!("inner".parse::<CopperLayers>().is_err());
    }

    #[test]
    fn an_older_module_without_copper_falls_back_with_both_notes_in_one_extra_read() {
        let _scripts = scripts();
        let (report, calls) = read_copper(&rejecting("--copper"), CopperLayers::All);
        // Asked with both, refused, then asked once more with neither.
        assert_eq!(calls.len(), 3, "{calls:?}");
        assert!(calls[0].contains("--copper all"), "{calls:?}");
        assert!(
            !calls[2].contains("--copper") && !calls[2].contains("--accept-overlay"),
            "{calls:?}"
        );
        let copper = note(&report, "does not support `--copper all`").expect("copper note");
        assert_eq!(copper.severity, Severity::Degraded);
        assert!(note(&report, "does not support `--accept-overlay`").is_some());
    }

    #[test]
    fn a_module_without_accept_overlay_keeps_copper_and_notes_the_missing_kinds() {
        let _scripts = scripts();
        let (report, calls) = read_copper(&rejecting("--accept-overlay"), CopperLayers::All);
        assert_eq!(calls.len(), 3, "{calls:?}");
        assert!(calls[0].contains("--accept-overlay laminate"), "{calls:?}");
        assert!(calls[2].ends_with("--copper all"), "{calls:?}");
        assert!(note(&report, "does not support `--accept-overlay`").is_some());
        assert!(note(&report, "does not support `--copper all`").is_none());
    }

    #[test]
    fn a_module_with_another_interface_is_refused() {
        let _scripts = scripts();
        let dir = tempfile::tempdir().unwrap();
        let program = fake(dir.path(), 2, &ok_read());
        let error = read_with(
            &program,
            &board(dir.path()),
            CopperLayers::Outer,
            BoardBodies::Standard,
            &Limits::default(),
            &mut Report::default(),
        )
        .unwrap_err();
        assert!(error.to_string().contains("interface 2"), "{error}");
    }

    #[test]
    fn too_much_output_is_refused() {
        let _scripts = scripts();
        let limits = Limits {
            output_bytes: 10,
            ..Limits::default()
        };
        let error = run_read(&ok_read(), &limits).unwrap_err();
        assert!(
            error.to_string().contains("more than Dutchman accepts"),
            "{error}"
        );
    }

    #[test]
    fn a_failed_info_is_retried_and_an_upgraded_module_is_read_again() {
        let _scripts = scripts();
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("dutchman-electronics");
        let write = |body: &str| {
            std::fs::write(&program, body).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let limits = Limits::default();
        write("#!/bin/sh\nexit 4\n");
        assert!(info(&program, &limits).is_err());
        write("#!/bin/sh\necho '{\"version\":\"1.0.0\",\"interface\":1,\"extensions\":[\"PcbDoc\"]}'\n");
        let advertised = info(&program, &limits).unwrap();
        assert_eq!(advertised.version, "1.0.0");
        assert_eq!(advertised.extensions, ["pcbdoc"]);
        assert_eq!(advertised.advertised_extensions, ["PcbDoc"]);
        // Same size, a new modification time and new answer.
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        write("#!/bin/sh\necho '{\"version\":\"2.0.0\",\"interface\":1,\"extensions\":[\"PcbDoc\"]}'\n");
        std::fs::File::options()
            .write(true)
            .open(&program)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert_eq!(info(&program, &limits).unwrap().version, "2.0.0");
        // Cached metadata remains available without executing the installed program.
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(cached_version().is_some());
    }

    #[test]
    fn a_module_that_cannot_be_run_is_named() {
        let _scripts = scripts();
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("dutchman-electronics");
        std::fs::write(&program, "#!/bin/sh\necho broken install >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let error = read_with(
            &program,
            &board(dir.path()),
            CopperLayers::Outer,
            BoardBodies::Standard,
            &Limits::default(),
            &mut Report::default(),
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("the electronics module is installed but could not be run"),
            "{error}"
        );
    }

    #[test]
    fn a_detect_no_means_not_a_board() {
        let _scripts = scripts();
        let dir = tempfile::tempdir().unwrap();
        let program = fake(dir.path(), 1, &ok_read());
        let script = std::fs::read_to_string(&program)
            .unwrap()
            .replace(r#""detection":"yes""#, r#""detection":"no""#);
        std::fs::write(&program, script).unwrap();
        let error = read_with(
            &program,
            &board(dir.path()),
            CopperLayers::Outer,
            BoardBodies::Standard,
            &Limits::default(),
            &mut Report::default(),
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("is not a circuit board"),
            "{error}"
        );
    }
}

/// Read-only description of module discovery for Settings.
pub fn location_description() -> String {
    if let Some(path) = find() {
        let source = if dutchman_launcher::modules_folder()
            .is_some_and(|folder| path.parent() == Some(folder.as_path()))
        {
            "your modules folder"
        } else if std::env::current_exe()
            .and_then(std::fs::canonicalize)
            .ok()
            .is_some_and(|exe| exe.parent() == path.parent())
        {
            "bundled"
        } else {
            "PATH"
        };
        return format!("Electronics module: {} ({source})", path.display());
    }
    let folder = dutchman_launcher::modules_folder().map_or_else(
        || "user modules folder (unavailable)".to_owned(),
        |p| p.display().to_string(),
    );
    format!("Electronics module: not found. Looked beside the Dutchman program, then in {folder}, then on PATH.")
}

#[cfg(test)]
mod location_tests {
    #[test]
    fn settings_description_names_the_module() {
        assert!(super::location_description().starts_with("Electronics module: "));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod selection_tests {
    use super::*;

    fn stub(dir: &Path, version: Option<&str>) -> PathBuf {
        let path = dir.join(format!(
            "dutchman-electronics{}",
            std::env::consts::EXE_SUFFIX
        ));
        let json =
            serde_json::json!({"version": version, "interface": 1, "extensions": ["PcbDoc"]})
                .to_string();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let body = version.map_or_else(|| "exit 3".to_owned(), |_| format!("echo '{json}'"));
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        #[cfg(windows)]
        {
            // Use a real executable, as production discovery accepts .exe rather than .cmd.
            let source = dir.join("stub.rs");
            let body = version.map_or_else(
                || "std::process::exit(3);".to_owned(),
                |_| format!("println!(\"{{}}\", {json:?});"),
            );
            std::fs::write(&source, format!("fn main() {{ {body} }}")).unwrap();
            assert!(Command::new("rustc")
                .arg(&source)
                .arg("-o")
                .arg(&path)
                .status()
                .unwrap()
                .success());
        }
        path
    }

    #[test]
    fn module_versions_and_failed_info_choose_the_usable_copy() {
        #[cfg(unix)]
        let _scripts = super::tests::scripts();
        for (bundled_version, user_version, user_wins, skipped) in [
            ("1.9.0", Some("1.10.0"), true, false),
            ("1.0.0", Some("1.0.0"), false, false),
            ("1.0.0", Some("1.0.0+update"), false, false),
            ("1.0.0", None, false, true),
            ("1.0.0", Some("unknown"), false, true),
        ] {
            let bundled_dir = tempfile::tempdir().unwrap();
            let user_dir = tempfile::tempdir().unwrap();
            let bundled = stub(bundled_dir.path(), Some(bundled_version));
            let user = stub(user_dir.path(), user_version);
            let mut report = Report::default();
            assert_eq!(
                select(vec![bundled.clone(), user.clone()], &mut report),
                Some(if user_wins { user } else { bundled })
            );
            assert_eq!(
                report
                    .losses()
                    .iter()
                    .any(|loss| loss.detail.contains("Skipped electronics module")),
                skipped
            );
        }
    }

    #[test]
    fn a_broken_copy_reports_that_it_could_not_run() {
        #[cfg(unix)]
        let _scripts = super::tests::scripts();
        let dir = tempfile::tempdir().unwrap();
        let broken = stub(dir.path(), None);
        let mut report = Report::default();
        let selected = select(vec![broken.clone()], &mut report).unwrap();
        assert_eq!(selected, broken);
        let error = read_with(
            &selected,
            &dir.path().join("board.PcbDoc"),
            CopperLayers::Outer,
            BoardBodies::Standard,
            &Limits::default(),
            &mut report,
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("the electronics module is installed but could not be run:"),
            "{error}"
        );
    }

    #[test]
    fn all_broken_copies_keep_the_bundled_reason() {
        #[cfg(unix)]
        let _scripts = super::tests::scripts();
        let bundled_dir = tempfile::tempdir().unwrap();
        let user_dir = tempfile::tempdir().unwrap();
        let bundled = stub(bundled_dir.path(), None);
        let user = stub(user_dir.path(), None);
        let mut report = Report::default();
        let selected = select(vec![bundled.clone(), user.clone()], &mut report).unwrap();
        let error = read_with(
            &selected,
            &bundled_dir.path().join("board.PcbDoc"),
            CopperLayers::Outer,
            BoardBodies::Standard,
            &Limits::default(),
            &mut report,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("installed but could not be run:"), "{error}");
        assert!(error.contains(&bundled.display().to_string()), "{error}");
        assert!(!error.contains(&user.display().to_string()), "{error}");
    }

    #[test]
    fn a_broken_bundled_copy_uses_the_working_user_copy_with_a_note() {
        #[cfg(unix)]
        let _scripts = super::tests::scripts();
        let bundled_dir = tempfile::tempdir().unwrap();
        let user_dir = tempfile::tempdir().unwrap();
        let bundled = stub(bundled_dir.path(), None);
        let user = stub(user_dir.path(), Some("1.0.0"));
        let mut report = Report::default();
        assert_eq!(select(vec![bundled, user.clone()], &mut report), Some(user));
        assert!(report.losses().iter().any(|loss| {
            loss.detail.contains("Skipped electronics module")
                && loss.detail.contains("did not answer")
        }));
    }

    #[test]
    fn only_path_module_is_used() {
        #[cfg(unix)]
        let _scripts = super::tests::scripts();
        let dir = tempfile::tempdir().unwrap();
        let path = stub(dir.path(), Some("1.0.0"));
        assert_eq!(
            select(vec![path.clone()], &mut Report::default()),
            Some(path)
        );
    }
}

#[cfg(test)]
mod board_option_tests {
    use super::*;
    #[test]
    fn mask_capability_and_variant_sources() {
        let options =
            serde_json::json!({"mask":{"values":["conformal","flat"],"default":"conformal"}});
        assert!(read_option_accepts(Some(&options), "mask", "flat"));
        assert!(!read_option_accepts(
            Some(&serde_json::json!({})),
            "mask",
            "flat"
        ));
        assert_eq!(
            board_variants(
                &serde_json::json!({"variants":["A",{"name":"B"}], "notes":[{"message":"Available variants: B, C; the base design was converted"}]})
            ),
            vec!["A", "B", "C"]
        );
        assert!(board_variants(&serde_json::json!({})).is_empty());
        assert_eq!("flat".parse::<BoardMask>().unwrap(), BoardMask::Flat);
        assert!("sheet".parse::<BoardMask>().is_err());
    }
}
