//! Assemble the script. A design's data is embedded as escaped literals, never as code.
use dutchman_core::Error;
use dutchman_solidcraft::saved::{Finished, SavedParameter};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub(crate) const CORE: &str = include_str!("runtime/core.py");
pub(crate) const MORE: &str = include_str!("runtime/more.py");

pub(crate) const MAX_ROWS: usize = 10_000;
pub(crate) const MAX_PARAMETERS: usize = 10_000;
const MAX_SKETCH_ITEMS: usize = 100_000;
/// The finished shape is left out of a script beyond this size.
pub(crate) const MAX_STEP_BYTES: usize = 256 << 20;
const MAX_DATA_BYTES: usize = 64 << 20;
/// The most STEP text of all imported bodies together. Beyond it the text is left out and every
/// import refused, so that the rest of the script stays within its limit.
pub(crate) const MAX_IMPORT_BYTES: usize = 24 << 20;

/// Extrude settings the runtime refuses, so the report can say so before the script runs.
const REFUSED_EXTENTS: [&str; 10] = [
    "symmetric_offset",
    "second_follows_first",
    "from_level",
    "pick_clamped",
    "from_curved_level",
    "picked_placements",
    "to_ref",
    "from_ref",
    "to2_ref",
    "extend_to_face",
];

pub(crate) fn quoted(text: &str) -> Result<String, Error> {
    serde_json::to_string(text).map_err(|error| Error::Encode(error.to_string()))
}

/// Fixed scientific formatting preserves even very small model coordinates.
fn json_text(value: &Value, depth: usize) -> Result<String, Error> {
    if depth > 64 {
        return Err(Error::Encode(
            "script data exceeds the nesting limit".to_owned(),
        ));
    }
    Ok(match value {
        Value::Number(n) if n.is_f64() => {
            let number = n
                .as_f64()
                .ok_or_else(|| Error::Encode("script number is not finite".to_owned()))?;
            format!("{number:.17e}")
        }
        Value::Array(rows) => {
            let rows = rows
                .iter()
                .map(|row| json_text(row, depth + 1))
                .collect::<Result<Vec<_>, _>>()?;
            format!("[{}]", rows.join(","))
        }
        Value::Object(fields) => {
            let fields = fields
                .iter()
                .map(|(key, value)| {
                    Ok(format!("{}:{}", quoted(key)?, json_text(value, depth + 1)?))
                })
                .collect::<Result<Vec<_>, Error>>()?;
            format!("{{{}}}", fields.join(","))
        }
        other => other.to_string(),
    })
}

pub(crate) fn data(value: &Value) -> Result<String, Error> {
    let text = json_text(value, 0)?;
    if text.len() > MAX_DATA_BYTES {
        return Err(Error::Encode(
            "a history this large is not supported yet in Fusion output".to_owned(),
        ));
    }
    Ok(format!("json.loads({})", quoted(&text)?))
}

/// The step types a runtime source registers a handler for.
fn registered(source: &str) -> impl Iterator<Item = &str> {
    source.lines().filter_map(|line| {
        let (kind, _) = line.strip_prefix("HANDLERS['")?.split_once('\'')?;
        Some(kind)
    })
}

pub(crate) fn handled(kind: &str) -> bool {
    registered(CORE).chain(registered(MORE)).any(|k| k == kind)
}

/// Why the script will not build `row`, when that is known before it runs. `imports` says whether
/// the design's imported files fit into the script, as [`imports_fit`] finds.
pub(crate) fn refusal(row: &Value, imports: bool) -> Option<String> {
    let kind = row.get("type").and_then(Value::as_str).unwrap_or("unknown");
    if !handled(kind) {
        return Some(format!(
            "{kind} steps are not supported yet in Fusion output"
        ));
    }
    if kind == "sketch"
        && ["points", "curves", "constraints"].iter().any(|key| {
            row.get("sketch")
                .and_then(|sketch| sketch.get(*key))
                .and_then(Value::as_array)
                .is_some_and(|items| items.len() > MAX_SKETCH_ITEMS)
        })
    {
        return Some("the sketch exceeds the script's size limit".to_owned());
    }
    if kind == "import" {
        // A stored file that was not read back keeps its blob name.
        if row.get("step_blob").is_some() {
            return Some("the imported file could not be read from the design".to_owned());
        }
        if !imports {
            return Some("the imported files are too large to put into the script".to_owned());
        }
    }
    if kind == "extrude" {
        let extent = row.get("extent");
        let set = |key: &str| {
            extent
                .and_then(|extent| extent.get(key))
                .is_some_and(|value| !matches!(value, Value::Null | Value::Bool(false)))
        };
        if let Some(key) = REFUSED_EXTENTS.iter().find(|key| set(key)) {
            return Some(format!(
                "the extrude setting \"{key}\" is not supported yet in Fusion output"
            ));
        }
    }
    None
}

fn imported_text(row: &Value) -> Option<&str> {
    let import = row.get("type").and_then(Value::as_str) == Some("import");
    import.then(|| row.get("step")?.as_str()).flatten()
}

/// Whether the STEP text of every import in `rows` fits into one script.
pub(crate) fn imports_fit<'a>(rows: impl IntoIterator<Item = &'a Value>) -> bool {
    let total = rows
        .into_iter()
        .filter_map(imported_text)
        .fold(0_usize, |total, text| total.saturating_add(text.len()));
    total <= MAX_IMPORT_BYTES
}

/// The rows as the script holds them: without the imported STEP text when it does not fit.
pub(crate) fn within_limit(rows: &[Value]) -> Vec<Value> {
    let fit = imports_fit(rows);
    rows.iter()
        .map(|row| {
            let mut row = row.clone();
            if !fit && imported_text(&row).is_some() {
                if let Some(fields) = row.as_object_mut() {
                    fields.remove("step");
                }
            }
            row
        })
        .collect()
}

/// The whole script: the runtime, then this design's data and its entry point.
pub(crate) fn script(
    name: &str,
    rows: &[Value],
    parameters: &[SavedParameter],
    stop: Option<(&str, &str, Option<usize>)>,
    step: Option<&str>,
    finished: Option<&Finished>,
) -> Result<String, Error> {
    if rows.len() > MAX_ROWS || parameters.len() > MAX_PARAMETERS {
        return Err(Error::Encode(
            "a history this large is not supported yet in Fusion output".to_owned(),
        ));
    }
    let parameters: Vec<Value> = parameters
        .iter()
        .map(|p| {
            json!({"name": p.name, "expression": p.expression, "unit": p.unit,
                   "value": p.value, "model": p.model})
        })
        .collect();
    let design = json!({
        "name": name,
        "rows": within_limit(rows),
        "parameters": parameters,
        // `row` is where a refusal known here stops; without one the stop follows the rows.
        "stop": stop.map(|(step, why, row)| json!({"step": step, "why": why, "row": row})),
    });
    let expected = finished.map(expected);
    let mut script = String::from("\n\nDESIGN = ");
    script.push_str(&data(&design)?);
    script.push_str("\nFINISHED_STEP = ");
    match step {
        Some(step) => script.push_str(&quoted(step)?),
        None => script.push_str("None"),
    }
    script.push_str("\nEXPECTED = ");
    match expected {
        Some(expected) => script.push_str(&data(&expected)?),
        None => script.push_str("None"),
    }
    script.push_str(
        "\n\n\ndef run(context):\n    run_rebuild(context, DESIGN, FINISHED_STEP, EXPECTED)\n",
    );
    Ok(identified(&format!("{CORE}\n{MORE}\n"), &script))
}

/// The measures the script compares its result with.
pub(crate) fn expected(finished: &Finished) -> Value {
    let steps: Vec<Value> = finished
        .steps
        .iter()
        .map(|step| {
            json!({"id": step.id, "name": step.name, "bodies": step.bodies,
                   "volume_mm3": step.volume_mm3, "bbox_mm": step.bbox_mm,
                   "center_mm": step.center_mm})
        })
        .collect();
    json!({"volume_mm3": finished.volume_mm3, "area_mm2": finished.area_mm2,
           "bbox_mm": finished.bbox_mm, "center_mm": finished.center_mm,
           "bodies": finished.bodies, "faces": finished.faces, "steps": steps})
}

/// The script with its id on a line of its own: the SHA-256 of everything but that line.
pub(crate) fn identified(head: &str, tail: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(head.as_bytes());
    hash.update(tail.as_bytes());
    let id: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    format!("{head}DUTCHMAN_SCRIPT_ID = '{id}'\n{tail}")
}
