//! `dutchman-summary`: an example Dutchman module that writes a plain text summary of a design.
//!
//! A module is a program named `dutchman-<name>`. Dutchman asks it two things:
//!
//! - `dutchman-summary info --json` says who it is and which files it writes.
//! - `dutchman-summary write <folder> --out <file> --json` reads the folder Dutchman made from a
//!   design (`dutchman module export` makes the same folder) and writes `<file>`.
//!
//! This one depends on nothing of Dutchman's: the folder is plain JSON, read with `serde_json`.

use std::path::Path;
use std::process::ExitCode;

use serde_json::{json, Value};

const NAME: &str = "summary";
/// The extension of the file this module writes.
const EXTENSION: &str = "txt";
/// The schemas this module reads and speaks. If a file says another one, say "update".
const INFO_SCHEMA: &str = "dutchman.module-info/1";
const HANDOVER_SCHEMA: &str = "dutchman.handover/1";
const HISTORY_SCHEMA: &str = "dutchman.history/1";
const WRITTEN_SCHEMA: &str = "dutchman.module-written/1";
/// The kinds of step this module knows. A kind it does not know is treated like `unread`, because
/// new kinds can appear within version 1 of the history.
const KNOWN_KINDS: &[&str] = &[
    "sketch",
    "extrude",
    "revolve",
    "fillet",
    "chamfer",
    "hole",
    "shell",
    "box",
    "cylinder",
    "cone",
    "sphere",
    "torus",
    "plane",
    "axis",
    "point",
    "stored_shape",
    "no_shape",
    "pattern",
    "mirror",
    "sheet_base",
    "sheet_edge_flange",
    "sheet_attached_plate",
    "sheet_bend",
    "combine",
    "split_body",
    "move_bodies",
    "delete_bodies",
];

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let reply = match args.next().as_deref() {
        Some("info") => Ok(info()),
        Some("write") => write(&args.collect::<Vec<_>>()),
        _ => Err("use `info --json` or `write FOLDER --out FILE --json`".to_owned()),
    };
    // Dutchman reads one JSON object from standard output, and shows `message` when `ok` is false.
    match reply {
        Ok(reply) => {
            println!("{reply}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            println!("{}", json!({"ok": false, "message": message}));
            ExitCode::FAILURE
        }
    }
}

/// Who this module is. `name` must be the one in the program's file name.
fn info() -> Value {
    json!({
        "schema": INFO_SCHEMA,
        "name": NAME,
        "display_name": "Summary",
        "version": env!("CARGO_PKG_VERSION"),
        "interface": 1,
        "extensions": [],
        "writes": [EXTENSION],
    })
}

/// Reads the folder and writes the summary. Returns the reply Dutchman reads.
fn write(args: &[String]) -> Result<Value, String> {
    let folder = args.first().ok_or("name the folder to read")?;
    let out = args
        .iter()
        .position(|arg| arg == "--out")
        .and_then(|at| args.get(at + 1))
        .ok_or("name the file to write with --out")?;
    let manifest = read_json(&Path::new(folder).join("manifest.json"), HANDOVER_SCHEMA)?;
    // The manifest names the history file; take a plain file name, never a path.
    let history_file = text(&manifest, "history");
    if history_file.is_empty() || history_file.contains(['/', '\\']) {
        return Err("the folder's manifest does not name a history file".to_owned());
    }
    let history = read_json(&Path::new(folder).join(history_file), HISTORY_SCHEMA)?;

    let mut summary = format!("Design: {}\n", text(&manifest, "name"));
    summary.push_str("Lengths are in millimeters and angles in radians.\n");
    let mut steps = Vec::new();
    let mut complete = true;
    summary.push_str("\nParameters\n");
    for parameter in list(&history, "parameters") {
        let unit = text(parameter, "unit");
        let unit = if unit == "none" { "" } else { unit };
        let name = text(parameter, "name");
        let value = parameter.get("value").unwrap_or(&Value::Null);
        summary.push_str(&format!("  {name} = {value} {unit}\n"));
    }
    summary.push_str("\nSteps\n");
    for (number, step) in list(&history, "steps").iter().enumerate() {
        let (id, name) = (text(step, "id"), text(step, "name"));
        let kind = step.pointer("/operation/kind").and_then(Value::as_str);
        // A step we can describe is `mapped`; one we can't is `dropped`, with the reason.
        let (outcome, reason) = match kind {
            Some("unread") | None => {
                let why = step.pointer("/operation/reason").and_then(Value::as_str);
                (
                    "dropped",
                    why.unwrap_or("Dutchman could not read this step"),
                )
            }
            Some(kind) if !KNOWN_KINDS.contains(&kind) => {
                ("dropped", "this module does not know this kind of step yet")
            }
            Some(_) => ("mapped", ""),
        };
        let does = kind.unwrap_or("unknown").replace('_', " ");
        summary.push_str(&format!("  {}. {name}: {does}\n", number + 1));
        if outcome == "dropped" {
            summary.push_str(&format!("     not read: {reason}\n"));
            complete = false;
        }
        let mut entry = json!({"id": id, "outcome": outcome});
        if let (false, Some(entry)) = (reason.is_empty(), entry.as_object_mut()) {
            entry.insert("reason".into(), json!(reason));
        }
        steps.push(entry);
    }
    summary.push_str("\nBodies\n");
    for body in list(&history, "bodies") {
        summary.push_str(&format!(
            "  {} ({})\n",
            text(body, "name"),
            text(body, "kind")
        ));
    }
    // Write only the file Dutchman asked for. It checks the folder and moves the file into place.
    std::fs::write(out, summary).map_err(|err| format!("{out}: {err}"))?;
    Ok(json!({
        "schema": WRITTEN_SCHEMA,
        "ok": true,
        // `kept` when every step is in the file, `partly` when some are, `none` for shape only.
        "history": if complete { "kept" } else { "partly" },
        "steps": steps,
        "notes": [{"severity": "Info", "message": "A summary is plain text and holds no geometry."}],
    }))
}

/// Reads a JSON file and checks the schema it says it has.
fn read_json(path: &Path, schema: &str) -> Result<Value, String> {
    let bytes = std::fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|err| format!("{}: not JSON: {err}", path.display()))?;
    let found = text(&value, "schema").to_owned();
    if found == schema {
        return Ok(value);
    }
    Err(format!(
        "{} says it is {found:?}, and this module reads {schema}. Update this module or Dutchman.",
        path.display()
    ))
}

/// A text field, or "" when it is missing.
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// A list field, or nothing when it is missing.
fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    let rows = value.get(key).and_then(Value::as_array);
    rows.map(Vec::as_slice).unwrap_or(&[])
}
