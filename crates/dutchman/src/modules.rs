//! What Dutchman hands to a module that writes another program's files: a folder with a
//! manifest, the feature history, and the final shape. The contract is docs/module-history.md.

use std::path::{Path, PathBuf};

use crate::module_list::{self, InfoArgs, InstallArgs, ListArgs, RemoveArgs, UpdateArgs};
use crate::module_shape;
use dutchman_core::design_history::handover;
use dutchman_core::module_check::{self, Checked, Design, Verdict};
use dutchman_core::module_host::{self, Outcome, Written};
use dutchman_core::{Error, Format, Model, PartSearch, Report, Severity, Sources};
use serde_json::{json, Value};

mod assembly;
mod joints;
pub mod many;
mod step_shapes;

/// The schema name of the folder's manifest.
pub const HANDOVER: &str = "dutchman.handover/1";

/// Why the history of one design is not given for an assembly.
const ASSEMBLY_HISTORY: &str = "this is an assembly, so it has no one history to give. Use assembly_structure for its parts, instances, and joints, and assembly_part_history for the history of one of its parts.";

/// Why the structure of an assembly is not given for a part.
const NOT_ASSEMBLY: &str =
    "this is one part, not an assembly. Use design_history for its feature history.";

/// What reading an assembly fails with when the request was taken back.
pub(crate) const READ_CANCELED: &str = "the request was canceled and nothing was kept";

const NO_OPENSCAD: &str = "handing an OpenSCAD script to a module is not supported yet.";

/// The file names in the folder.
pub(crate) const MANIFEST: &str = "manifest.json";
const HISTORY: &str = "history.json";
const SHAPE: &str = "shape.step";

/// `dutchman module`.
#[derive(clap::Args)]
pub struct Command {
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Write the folder a module gets for a design: its feature history and its exact shape.
    ///
    /// For people who write a module: try it on a file and read what comes out.
    /// With --out-dir, it takes several files and folders, and writes one such folder for each file.
    #[command(verbatim_doc_comment)]
    Export {
        /// The design file to read. With --out-dir: files, and folders to search for files.
        #[arg(required = true)]
        #[arg(verbatim_doc_comment)]
        input: Vec<PathBuf>,
        /// The folder to write. It must be empty or not exist yet.
        #[arg(long, value_name = "DIR", required_unless_present = "out_dir")]
        #[arg(verbatim_doc_comment)]
        out: Option<PathBuf>,
        /// Write a folder for each file into DIR, keeping the folder structure.
        #[arg(long, value_name = "DIR", conflicts_with = "out")]
        #[arg(verbatim_doc_comment)]
        out_dir: Option<PathBuf>,
        /// With --out-dir: print one JSON object (dutchman.module-many/1) instead of text.
        #[arg(long, requires = "out_dir")]
        #[arg(verbatim_doc_comment)]
        json: bool,
        /// Also write the shape after each step, where the file stores it.
        #[arg(long)]
        #[arg(verbatim_doc_comment)]
        step_shapes: bool,
    },
    /// Write a design as a file of another program, with a module that writes that program's files.
    ///
    /// The module gets what `module export` writes. It says what became of each step.
    /// With --out-dir, it takes several files and folders, and writes one file for each.
    #[command(verbatim_doc_comment)]
    Write {
        /// The design file to read. With --out-dir: files, and folders to search for files.
        #[arg(required = true)]
        #[arg(verbatim_doc_comment)]
        input: Vec<PathBuf>,
        /// The module: its name, such as workpiece, or the path to its program.
        #[arg(long, value_name = "NAME_OR_PATH")]
        #[arg(verbatim_doc_comment)]
        with: String,
        /// The file to write. By default it is beside the input, with the module's extension.
        #[arg(long, value_name = "FILE")]
        #[arg(verbatim_doc_comment)]
        out: Option<PathBuf>,
        /// Write the files into DIR, keeping the folder structure.
        #[arg(long, value_name = "DIR", conflicts_with = "out")]
        #[arg(verbatim_doc_comment)]
        out_dir: Option<PathBuf>,
        /// With --out-dir: the kind of file to write, when the module writes more than one.
        #[arg(long, value_name = "EXT", requires = "out_dir")]
        #[arg(verbatim_doc_comment)]
        extension: Option<String>,
        /// Replace the file when it is already there.
        #[arg(long)]
        #[arg(verbatim_doc_comment)]
        force: bool,
        /// Print one JSON object (dutchman.module-write/1) instead of text.
        /// With --out-dir, one object for the whole run (dutchman.module-many/1).
        #[arg(long)]
        #[arg(verbatim_doc_comment)]
        json: bool,
    },
    /// Check that a module keeps the contract for modules that write, point by point.
    ///
    /// Runs the program it is given on a small design, and on a small assembly when the module
    /// takes assemblies, and says what to change where it breaks the contract. Exits 0 only when
    /// no point failed.
    #[command(verbatim_doc_comment)]
    Check {
        /// The module: its name, such as workpiece, or the path to its program.
        #[arg(value_name = "NAME_OR_PATH")]
        #[arg(verbatim_doc_comment)]
        program: String,
        /// A design file to hand to the module, a part or an assembly. By default, a small design
        /// built into Dutchman.
        #[arg(long, value_name = "FILE")]
        #[arg(verbatim_doc_comment)]
        file: Option<PathBuf>,
        /// Print one JSON object (dutchman.module-check/1) instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Show the community modules: programs other people made, and which of them you have.
    #[command(verbatim_doc_comment)]
    List(ListArgs),
    /// Show everything the list says about one module, and how it stands on this computer.
    #[command(verbatim_doc_comment)]
    Info(InfoArgs),
    /// Download a community module, check it, and install it.
    #[command(verbatim_doc_comment)]
    Install(InstallArgs),
    /// Update the modules you installed to the newest version on the list.
    Update(UpdateArgs),
    /// Remove a module that `dutchman module install` installed.
    #[command(verbatim_doc_comment)]
    Remove(RemoveArgs),
}

/// Why a command failed: what to say, and what to print on standard output instead of it: the
/// JSON when `--json` was asked for, or the report of `module check`, which has failed points.
pub struct Failure {
    pub message: String,
    pub json: Option<String>,
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self {
            message,
            json: None,
        }
    }
}

/// The schema name of `module write --json`.
pub const WRITE_SCHEMA: &str = "dutchman.module-write/1";
/// The most unmapped steps and notes listed in the text summary.
const LISTED: usize = 20;

/// Runs the command and returns what to print. Several files and folders are [`many::run`]'s.
pub fn run(command: &Command) -> Result<String, Failure> {
    match &command.action {
        Action::List(args) => module_list::run_list(args).map_err(Failure::from),
        Action::Info(args) => module_list::run_info(args),
        Action::Install(args) => module_list::run_install(args).map_err(Failure::from),
        Action::Update(args) => module_list::run_update(args),
        Action::Remove(args) => module_list::run_remove(args).map_err(Failure::from),
        Action::Check {
            program,
            file,
            json,
        } => check(program, file.as_deref(), *json),
        Action::Export {
            input,
            out,
            step_shapes,
            ..
        } => {
            let (Some(input), Some(out)) = (input.first(), out) else {
                return Err("name a design file, and a folder with --out"
                    .to_owned()
                    .into());
            };
            let manifest = step_shapes::asked(*step_shapes, || export(input, out))?;
            let count = |state: &str| manifest.pointer(state).and_then(Value::as_u64).unwrap_or(0);
            if manifest.get("kind").and_then(Value::as_str) == Some("assembly") {
                return Ok(format!(
                    "Wrote {}: an assembly of {} parts ({} not readable) and {} instances ({} not placed). The steps of the parts are in their folders.",
                    out.display(),
                    count("/parts/total"),
                    count("/parts/unread"),
                    count("/instances/total"),
                    count("/instances/unread"),
                ));
            }
            let mut text = format!(
                "Wrote {}: {} steps, {} of them not readable yet.",
                out.display(),
                count("/steps/total"),
                count("/steps/unread"),
            );
            if manifest.get("step_shapes").is_some() {
                text.push_str(&format!(
                    " The shape after the step is there for {} of them. history.json says why for the others.",
                    count("/step_shapes/written"),
                ));
            }
            Ok(text)
        }
        Action::Write {
            input,
            with,
            out,
            force,
            json,
            ..
        } => {
            let Some(input) = input.first() else {
                return Err("name a design file".to_owned().into());
            };
            let mut chosen = Chosen::default();
            match write_with(
                input,
                with,
                out.as_deref(),
                *force,
                &mut chosen,
                &module_host::WriteLimits::default(),
            ) {
                Ok(written) => Ok(if *json {
                    write_report(input, &chosen, &written).to_string()
                } else {
                    write_text(&chosen, &written)
                }),
                Err(message) => Err(Failure {
                    json: json.then(|| write_failure(input, &chosen, &message).to_string()),
                    message,
                }),
            }
        }
    }
}

/// The schema name of `module check --json`.
pub const CHECK_SCHEMA: &str = "dutchman.module-check/1";

/// Runs `module check`: the handover is the built-in sample, or `file` exported.
fn check(with: &str, file: Option<&Path>, json: bool) -> Result<String, Failure> {
    let refuse = |message: String| Failure {
        json: json.then(|| check_failure(file, &message).to_string()),
        message,
    };
    let scratch = tempfile::Builder::new()
        .prefix("dutchman-handover-")
        .tempdir()
        .map_err(|err| refuse(format!("could not make a temporary folder: {err}")))?;
    let folder = scratch.path().join("handover");
    let design = match file {
        // The check asks the module whether it takes assemblies, and hands it none if it doesn't.
        Some(file) => {
            let manifest = export_for(file, &folder, true).map_err(refuse)?;
            if manifest.get("kind").and_then(Value::as_str) == Some("assembly") {
                Design::Assembly(&folder)
            } else {
                Design::Part(&folder)
            }
        }
        None => {
            module_check::sample_handover(&folder).map_err(refuse)?;
            Design::Part(&folder)
        }
    };
    let checked = module_check::check(with, design);
    let given = file.map(|file| Given {
        file,
        assembly: matches!(design, Design::Assembly(_)),
    });
    let report = if json {
        check_report(given, &checked).to_string()
    } else {
        check_text(given, &checked)
    };
    if checked.failed() == 0 && checked.refused.is_none() {
        Ok(report)
    } else {
        Err(Failure {
            message: report.clone(),
            json: Some(report),
        })
    }
}

/// The design given with `--file`, once it is read.
#[derive(Clone, Copy)]
struct Given<'a> {
    file: &'a Path,
    assembly: bool,
}

fn check_failure(file: Option<&Path>, message: &str) -> Value {
    json!({
        "schema": CHECK_SCHEMA,
        "ok": false,
        "module": null,
        "program": null,
        "design": file.map(|file| file.display().to_string()),
        "design_kind": null,
        "counts": null,
        "points": [],
        "message": message,
    })
}

/// The `dutchman.module-check/1` object.
fn check_report(given: Option<Given<'_>>, checked: &Checked) -> Value {
    let points: Vec<Value> = checked
        .points
        .iter()
        .map(|point| {
            json!({
                "id": point.id,
                "title": point.title,
                "result": point.verdict.as_str(),
                "message": (!point.message.is_empty()).then_some(point.message.as_str()),
            })
        })
        .collect();
    json!({
        "schema": CHECK_SCHEMA,
        "ok": checked.failed() == 0 && checked.refused.is_none(),
        "module": checked.module.as_ref().map(|(name, version)| json!({"name": name, "version": version})),
        "program": checked.program.as_ref().map(|path| path.display().to_string()),
        "design": given.map(|given| given.file.display().to_string()),
        "design_kind": given.map(|given| if given.assembly { "assembly" } else { "part" }),
        "counts": {
            "passed": checked.passed(),
            "failed": checked.failed(),
            "not_checked": checked.not_checked(),
        },
        "points": points,
        "message": checked.refused,
    })
}

/// The report a person reads.
fn check_text(given: Option<Given<'_>>, checked: &Checked) -> String {
    let who = match (&checked.module, &checked.program) {
        (Some((name, version)), Some(path)) => {
            format!("the {name} module {version} at {}", path.display())
        }
        (None, Some(path)) => format!("the program at {}", path.display()),
        _ => "the module".to_owned(),
    };
    let own = given.map_or_else(
        || "the built-in sample design".to_owned(),
        |given| given.file.display().to_string(),
    );
    let design = match (checked.tried_assembly(), given) {
        (true, Some(Given { assembly: true, .. })) => {
            format!("{own} and the built-in samples")
        }
        (true, _) => format!("{own} and the built-in sample assemblies"),
        (false, _) => own,
    };
    let mut text = if checked.refused.is_some() {
        format!("Checked what {who} says in `info`.\n")
    } else {
        format!("Checked {who} with {design}.\n")
    };
    for point in &checked.points {
        let mark = match point.verdict {
            Verdict::Passed => "passed",
            Verdict::Failed => "FAILED",
            Verdict::NotChecked => "not checked",
        };
        text.push_str(&format!("\n[{mark}] {}", point.title));
        if !point.message.is_empty() {
            text.push_str(&format!("\n    {}", point.message));
        }
    }
    text.push_str(&format!(
        "\n\n{} passed, {} failed, {} not checked.",
        checked.passed(),
        checked.failed(),
        checked.not_checked()
    ));
    if let Some(refused) = &checked.refused {
        text.push_str(&format!("\n{refused}"));
    }
    text
}

/// What a `module write` has settled on so far, for the report.
#[derive(Default)]
pub struct Chosen {
    pub module: Option<module_host::ModuleInfo>,
    pub output: Option<PathBuf>,
}

/// Finds the module, exports the design for it, and has it write the file. The desktop app runs
/// the same steps with its own limits, so it can stop the module.
pub fn write_with(
    input: &Path,
    with: &str,
    out: Option<&Path>,
    force: bool,
    chosen: &mut Chosen,
    limits: &module_host::WriteLimits,
) -> Result<Written, String> {
    let program = module_host::find(with)?;
    write_program(input, &program, out, force, chosen, limits, &|| Ok(()))
}

/// Exports the design for the module at `program`, and has it write the file.
pub fn write_program(
    input: &Path,
    program: &Path,
    out: Option<&Path>,
    force: bool,
    chosen: &mut Chosen,
    limits: &module_host::WriteLimits,
    verify: &dyn Fn() -> Result<(), String>,
) -> Result<Written, String> {
    let name = module_host::program_name(program)?;
    // Asked again right before each start, so a program swapped while the design is read is not run.
    verify()?;
    let info = module_host::info(program, &name)?;
    chosen.module = Some(info.clone());
    let output = match out {
        Some(out) => out.to_path_buf(),
        None => match info.writes.as_slice() {
            [only] => input.with_extension(only),
            [] => return Err(format!("the {name} module does not write files")),
            several => {
                let list: Vec<String> = several.iter().map(|ext| format!(".{ext}")).collect();
                return Err(format!(
                    "the {name} module writes {}. Choose which with --out FILE.",
                    list.join(" and ")
                ));
            }
        },
    };
    chosen.output = Some(output.clone());
    // Everything that can be refused cheaply is refused before the design is read.
    module_host::check_output(&info, &output)?;
    if dutchman_core::safe_output::same_file(input, &output) {
        return Err(
            "the output would replace the design itself. Choose another name with --out."
                .to_owned(),
        );
    }
    if !force && dutchman_core::safe_output::present(&output) {
        return Err(format!(
            "{} already exists. Use --force to replace it, or --out to choose another name.",
            output.display()
        ));
    }
    let scratch = tempfile::Builder::new()
        .prefix("dutchman-handover-")
        .tempdir()
        .map_err(|err| format!("could not make a temporary folder: {err}"))?;
    let folder = scratch.path().join("handover");
    let manifest = step_shapes::asked(info.step_shapes, || {
        export_for(input, &folder, info.assemblies)
    })?;
    verify()?;
    let mut written = module_host::write(program, &info, &folder, &output, force, limits)?;
    if manifest.get("kind").and_then(Value::as_str) == Some("assembly") {
        // The module answers for the steps of the root history.json, not for those of the parts.
        written.notes.push(module_host::Note {
            severity: Severity::Info,
            message: "this was an assembly. The step counts and the history word above are for the assembly file's own history.json only. Dutchman does not count the steps of the part folders.".to_owned(),
        });
    }
    Ok(written)
}

/// The program of a module that Dutchman installed and that has not changed since: a regular file
/// in the per-user modules folder whose SHA-256 is the recorded one.
/// Unlike `--with`, this takes only a name, so no program elsewhere can be started by it.
pub fn installed_program(name: &str) -> Result<PathBuf, String> {
    if !module_host::valid_name(name) {
        return Err(format!(
            "`{}` is not the name of an installed module. Call list_modules for the names.",
            module_list::clean(name)
        ));
    }
    let folder = dutchman_launcher::modules_folder()
        .ok_or_else(|| "We could not find your modules folder.".to_owned())?;
    installed_in(&folder, name)
}

pub(crate) fn installed_in(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let program = module_host::programs_in(folder)
        .into_iter()
        .find(|(found, _)| found == name)
        .map(|(_, path)| path)
        .ok_or_else(|| {
            format!(
                "no module named `{name}` is installed. Call list_modules for the names; a person installs one with `dutchman module install`."
            )
        })?;
    if !module_list::ours(folder).contains(name) {
        return Err(format!(
            "the `{name}` module was not installed by Dutchman, or it has changed since, so it is not started from here. A person can use it with `dutchman module write --with {name}`."
        ));
    }
    Ok(program)
}

/// What `module write --json` prints, for an installed module writing to `out`. Refuses an
/// existing file unless `force`. `verify` says whether the program is still the one that was
/// checked; it is called right before each time the program is started.
pub fn write_installed(
    input: &Path,
    program: &Path,
    out: &Path,
    force: bool,
    limits: &module_host::WriteLimits,
    verify: &dyn Fn() -> Result<(), String>,
) -> Result<Value, String> {
    let mut chosen = Chosen::default();
    let written = write_program(
        input,
        program,
        Some(out),
        force,
        &mut chosen,
        limits,
        verify,
    )?;
    Ok(write_report(input, &chosen, &written))
}

/// How many steps ended each way: mapped, frozen, dropped, not reported.
pub fn counts(written: &Written) -> [usize; 4] {
    let count = |wanted: Outcome| written.steps.iter().filter(|s| s.outcome == wanted).count();
    [
        count(Outcome::Mapped),
        count(Outcome::Frozen),
        count(Outcome::Dropped),
        count(Outcome::NotReported),
    ]
}

fn severity_word(severity: Severity) -> &'static str {
    match severity {
        Severity::Info => "Info",
        Severity::Degraded => "Degraded",
        Severity::Dropped => "Dropped",
    }
}

/// The short summary a person reads.
fn write_text(chosen: &Chosen, written: &Written) -> String {
    let name = chosen.module.as_ref().map_or("module", |m| m.name.as_str());
    let output = chosen.output.as_deref().unwrap_or(Path::new(""));
    let [mapped, frozen, dropped, unreported] = counts(written);
    let mut text = format!(
        "Wrote {} with the {name} module.\n{} steps: {mapped} mapped, {frozen} frozen, {dropped} dropped, {unreported} not reported.\nHistory: {}.",
        output.display(),
        written.steps.len(),
        match written.history {
            module_host::Kept::All => "all of it is in the file",
            module_host::Kept::Partly => "part of it is in the file",
            module_host::Kept::Nothing => "none of it is in the file",
        },
    );
    let unmapped: Vec<_> = written
        .steps
        .iter()
        .filter(|step| step.outcome != Outcome::Mapped)
        .collect();
    if !unmapped.is_empty() {
        text.push_str("\nSteps that are not mapped:");
    }
    for step in unmapped.iter().take(LISTED) {
        let label = step
            .name
            .as_deref()
            .filter(|n| !n.is_empty())
            .unwrap_or(&step.id);
        let how = match step.outcome {
            Outcome::Frozen => "frozen (kept as imported geometry)",
            Outcome::Dropped => "dropped",
            _ => "not reported",
        };
        text.push_str(&format!("\n  {label}: {how}"));
        if let Some(reason) = &step.reason {
            text.push_str(&format!(". {reason}"));
        }
    }
    if unmapped.len() > LISTED {
        text.push_str(&format!("\n  and {} more", unmapped.len() - LISTED));
    }
    if !written.notes.is_empty() {
        text.push_str("\nNotes:");
    }
    for note in written.notes.iter().take(LISTED) {
        text.push_str(&format!(
            "\n  {}: {}",
            severity_word(note.severity),
            note.message
        ));
    }
    if written.notes.len() > LISTED {
        text.push_str(&format!("\n  and {} more", written.notes.len() - LISTED));
    }
    text
}

/// The `dutchman.module-write/1` object for a file that was written.
fn write_report(input: &Path, chosen: &Chosen, written: &Written) -> Value {
    let [mapped, frozen, dropped, not_reported] = counts(written);
    let steps: Vec<Value> = written
        .steps
        .iter()
        .map(|step| {
            let mut row =
                json!({"id": step.id, "name": step.name, "outcome": step.outcome.as_str()});
            if let (Some(reason), Some(fields)) = (&step.reason, row.as_object_mut()) {
                fields.insert("reason".to_owned(), json!(reason));
            }
            row
        })
        .collect();
    let notes: Vec<Value> = written
        .notes
        .iter()
        .map(|note| json!({"severity": severity_word(note.severity), "message": note.message}))
        .collect();
    let mut report = write_header(input, chosen, true);
    if let Some(fields) = report.as_object_mut() {
        fields.insert("history".to_owned(), json!(written.history.as_str()));
        fields.insert(
            "counts".to_owned(),
            json!({"mapped": mapped, "frozen": frozen, "dropped": dropped, "not_reported": not_reported}),
        );
        fields.insert("steps".to_owned(), json!(steps));
        fields.insert("notes".to_owned(), json!(notes));
    }
    report
}

/// The `dutchman.module-write/1` object for a failure.
fn write_failure(input: &Path, chosen: &Chosen, message: &str) -> Value {
    let mut report = write_header(input, chosen, false);
    if let Some(fields) = report.as_object_mut() {
        fields.insert("message".to_owned(), json!(message));
    }
    report
}

/// The fields every `dutchman.module-write/1` object has, as far as they are known.
fn write_header(input: &Path, chosen: &Chosen, ok: bool) -> Value {
    json!({
        "schema": WRITE_SCHEMA,
        "ok": ok,
        "module": chosen.module.as_ref().map(|m| json!({"name": m.name, "version": m.version.to_string()})),
        "input": input.display().to_string(),
        "output": chosen.output.as_ref().map(|path| path.display().to_string()),
    })
}

/// What a design file gives, as far as handing it to a module goes. An assembly is given only
/// when `assemblies` says the module it is for takes assemblies.
fn read_design(
    format: Format,
    input: &Path,
    report: &mut Report,
    assemblies: bool,
) -> Result<dutchman_core::Model, String> {
    let model = dutchman_core::read(format, input, report).map_err(|err| err.to_string())?;
    can_hand_over(&model, assemblies)?;
    Ok(model)
}

/// How the refusal of an assembly starts, for a module that doesn't take them. The desktop app
/// tells this refusal from other failures by it.
pub const ASSEMBLY_REFUSED: &str = "this is an assembly, and the module does not say";

/// Refuses a design that can't go to a module.
fn can_hand_over(model: &Model, assemblies: bool) -> Result<(), String> {
    if model.assembly.is_some() && !assemblies {
        return Err(format!(
            "{ASSEMBLY_REFUSED} in `info` that it takes assemblies. Use one of its part files."
        ));
    }
    if model.assembly.is_none() && model.openscad.is_some() {
        return Err(NO_OPENSCAD.to_owned());
    }
    Ok(())
}

fn format_of(input: &Path) -> Result<Format, String> {
    Format::from_path(input).ok_or_else(|| {
        Error::UnknownFormat {
            path: input.to_path_buf(),
        }
        .to_string()
    })
}

/// The `dutchman.history/1` document of the design at `input`, as `module export` writes it.
pub fn history_of(input: &Path) -> Result<Value, String> {
    let format = format_of(input)?;
    let mut report = Report::default();
    let model = read_design(format, input, &mut report, true)?;
    if model.assembly.is_some() {
        return Err(ASSEMBLY_HISTORY.to_owned());
    }
    Ok(handover::history(
        &model.ir,
        format.id(),
        &model.name,
        &report,
    ))
}

/// Writes the folder a module gets for the assembly at `input`, and refuses a part. `go_on` can end
/// it, and is asked before the file is read, before each part is written, and at the end. Once it
/// has said to end, it must keep saying so. Reading the file with its parts is not stopped halfway.
/// What was written stays when this fails: the caller removes the folder.
///
/// Returns what on disk the folder came from. None when we can't tell later whether a new export
/// would be the same: then the folder answers this one question only.
pub(crate) fn export_assembly(
    input: &Path,
    out: &Path,
    go_on: &dyn Fn() -> Result<(), String>,
) -> Result<Option<Sources>, String> {
    let format = format_of(input)?;
    go_on()?;
    let mut report = Report::default();
    let search = PartSearch::default();
    let (model, sources) = dutchman_core::read_with_sources(format, input, &search, &mut report)
        .map_err(|err| err.to_string())?;
    can_hand_over(&model, true)?;
    if model.assembly.is_none() {
        return Err(NOT_ASSEMBLY.to_owned());
    }
    go_on()?;
    prepare(out)?;
    let mut share = assembly::Share::that_can_end(go_on);
    hand_over(&model, format.id(), &mut report, out, &mut share)?;
    go_on()?;
    // A part can fail for a reason that passes, such as a full disk.
    Ok(sources.filter(|_| !share.part_failed))
}

/// Reads `input` and writes the folder a module gets for it. Returns the manifest.
pub fn export(input: &Path, out: &Path) -> Result<Value, String> {
    export_for(input, out, true)
}

/// [`export`], refusing an assembly unless the module it is for takes assemblies.
fn export_for(input: &Path, out: &Path, assemblies: bool) -> Result<Value, String> {
    let format = format_of(input)?;
    prepare(out)?;
    let mut report = Report::default();
    let model = read_design(format, input, &mut report, assemblies)?;
    let mut share = assembly::Share::new();
    hand_over(&model, format.id(), &mut report, out, &mut share)
}

/// Writes the folder for a design that is read: a part, or an assembly with a folder per part.
/// `share` is what the whole export may still use, and where it is in the assembly.
fn hand_over<'a>(
    model: &'a Model,
    format_id: &str,
    report: &mut Report,
    out: &Path,
    share: &mut assembly::Share<'a>,
) -> Result<Value, String> {
    if let Some(parts) = &model.assembly {
        return assembly::export(model, parts, format_id, report, out, share);
    }
    let mut history = handover::history(&model.ir, format_id, &model.name, report);
    if !share.owned {
        assembly::withhold(&mut history);
        share.add_materials(&mut history);
    }
    let steps = history.get("steps").and_then(Value::as_array);
    let unread = steps
        .into_iter()
        .flatten()
        .filter(|step| step.pointer("/operation/kind").and_then(Value::as_str) == Some("unread"));
    let mut manifest = json!({
        "schema": HANDOVER,
        "dutchman": env!("CARGO_PKG_VERSION"),
        "name": model.name,
        "source": {"format": format_id},
        "units": {"length": "mm", "angle": "rad"},
        "history": HISTORY,
        "steps": {"total": steps.map_or(0, Vec::len), "unread": unread.count()},
    });
    // The shape is the module's check and its fallback, but a file of sketches has none.
    match dutchman_solidcraft::restate_step(model, report) {
        Ok(step) => {
            module_shape::describe_bodies(&mut history, Some(step.as_str()));
            write(&out.join(SHAPE), step.as_bytes())?;
            set(&mut manifest, "shape", json!(SHAPE));
        }
        Err(err) => {
            module_shape::describe_bodies(&mut history, None);
            set(&mut manifest, "shape", Value::Null);
            set(&mut manifest, "shape_missing", json!(err.to_string()));
        }
    }
    // A withheld history is not the part's own, and neither are the shapes after its steps.
    let written = if share.owned {
        step_shapes::add(model, &mut history, out)
    } else {
        None
    };
    if let Some(written) = written {
        set(&mut manifest, "step_shapes", json!({"written": written}));
    }
    write_json(&out.join(HISTORY), &history)?;
    // Last, so a folder with a manifest is a complete one.
    write_json(&out.join(MANIFEST), &manifest)?;
    Ok(manifest)
}

fn set(manifest: &mut Value, key: &str, value: Value) {
    if let Some(fields) = manifest.as_object_mut() {
        fields.insert(key.to_owned(), value);
    }
}

/// Makes the folder, and refuses one that already holds something.
fn prepare(out: &Path) -> Result<(), String> {
    let failed = |err: std::io::Error| format!("{}: {err}", out.display());
    std::fs::create_dir_all(out).map_err(failed)?;
    if std::fs::read_dir(out).map_err(failed)?.next().is_some() {
        return Err(format!(
            "{}: the folder is not empty and was left untouched. Choose another one.",
            out.display()
        ));
    }
    Ok(())
}

fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(value).map_err(|err| err.to_string())?;
    text.push('\n');
    write(path, text.as_bytes())
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    dutchman_core::safe_output::write(path, bytes, false)
        .map_err(|err| format!("{}: {err}", path.display()))
}
