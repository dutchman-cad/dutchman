//! What Dutchman hands to a module that writes another program's files: a folder with a
//! manifest, the feature history, and the final shape. The contract is docs/module-history.md.

use std::path::{Path, PathBuf};

use dutchman_core::design_history::handover;
use dutchman_core::{Error, Format, Report};
use serde_json::{json, Value};

/// The schema name of the folder's manifest.
pub const HANDOVER: &str = "dutchman.handover/1";

/// The file names in the folder.
const MANIFEST: &str = "manifest.json";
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
    #[command(verbatim_doc_comment)]
    Export {
        /// The design file to read.
        #[arg(verbatim_doc_comment)]
        input: PathBuf,
        /// The folder to write. It must be empty or not exist yet.
        #[arg(long, value_name = "DIR")]
        #[arg(verbatim_doc_comment)]
        out: PathBuf,
    },
}

/// Runs the command and returns what to print.
pub fn run(command: &Command) -> Result<String, String> {
    match &command.action {
        Action::Export { input, out } => {
            let manifest = export(input, out)?;
            let count = |state: &str| manifest.pointer(state).and_then(Value::as_u64).unwrap_or(0);
            Ok(format!(
                "Wrote {}: {} steps, {} of them not readable yet.",
                out.display(),
                count("/steps/total"),
                count("/steps/unread"),
            ))
        }
    }
}

/// Reads `input` and writes the folder a module gets for it. Returns the manifest.
pub fn export(input: &Path, out: &Path) -> Result<Value, String> {
    let format = Format::from_path(input).ok_or_else(|| {
        Error::UnknownFormat {
            path: input.to_path_buf(),
        }
        .to_string()
    })?;
    prepare(out)?;
    let mut report = Report::default();
    let model = dutchman_core::read(format, input, &mut report).map_err(|err| err.to_string())?;
    if model.assembly.is_some() {
        return Err(
            "this is an assembly, and handing assemblies to a module is not supported yet. Use one of its part files."
                .to_owned(),
        );
    }
    if model.openscad.is_some() {
        return Err("handing an OpenSCAD script to a module is not supported yet.".to_owned());
    }
    let history = handover::history(&model.ir, format.id(), &model.name, &report);
    let steps = history.get("steps").and_then(Value::as_array);
    let unread = steps
        .into_iter()
        .flatten()
        .filter(|step| step.pointer("/operation/kind").and_then(Value::as_str) == Some("unread"));
    let mut manifest = json!({
        "schema": HANDOVER,
        "dutchman": env!("CARGO_PKG_VERSION"),
        "name": model.name,
        "source": {"format": format.id()},
        "units": {"length": "mm", "angle": "rad"},
        "history": HISTORY,
        "steps": {"total": steps.map_or(0, Vec::len), "unread": unread.count()},
    });
    // The shape is the module's check and its fallback, but a file of sketches has none.
    match dutchman_solidcraft::restate_step(&model, &mut report) {
        Ok(step) => {
            write(&out.join(SHAPE), step.as_bytes())?;
            set(&mut manifest, "shape", json!(SHAPE));
        }
        Err(err) => {
            set(&mut manifest, "shape", Value::Null);
            set(&mut manifest, "shape_missing", json!(err.to_string()));
        }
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
