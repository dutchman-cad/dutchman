//! The tools a Fusion design's CAM data holds, written through the same mapping as a library.
//!
//! cadmpeg decodes the design's Manufacture documents into the `cam_tools` and `cam_operations`
//! records of `native.f3d`: each tool is a list of named values. This module restates those
//! values as the entries of a Fusion tool library, which [`super::map`] then maps; it reads no
//! file bytes and has no mapping of its own. Two spellings of a value occur: the attributes of a
//! tool's `nc` and `body` elements (`body.flute-length`, in the tool's unit) and named
//! parameters (`tool_fluteLength`, in millimeters).
//!
//! What the records do not give cannot be carried: a description, material, or holder shape
//! kept in an element of its own. The report says so.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use cadmpeg_ir::CadIr;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::{convert_entries, Contents, Converted};
use crate::report::{Report, Severity};
use crate::Format;

/// The most tools read from one design.
const MAX_TOOLS: usize = 5000;

/// The cadmpeg losses that say a tool, or a value of one, may be missing.
const READER_LOSSES: [&str; 3] = [
    "f3d/cam.document-unreadable",
    "f3d/cam.tool-unreadable",
    "f3d/cam.parameter-unit-unread",
];

/// What to do when a design gives no tools.
const EXPORT_ADVICE: &str =
    "Export the tool library from Fusion (.tools) and convert that instead.";

/// What converting a design's tools gave.
#[derive(Debug)]
pub struct Design {
    /// The mapping's result, with the design's own notes in its report.
    pub converted: Converted,
    /// Why nothing was written, when `converted.text` is `None`.
    pub nothing: Option<String>,
}

#[derive(Deserialize)]
struct Tool {
    id: String,
    #[serde(default)]
    number: Option<String>,
    #[serde(default)]
    tool_type: Option<String>,
    #[serde(default)]
    vendor: Option<String>,
    #[serde(default)]
    product: Option<String>,
    #[serde(default)]
    parameters: Vec<Parameter>,
    #[serde(default)]
    holder: Vec<Parameter>,
    source: Source,
}

#[derive(Deserialize)]
struct Operation {
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    parameters: Vec<Parameter>,
    source: Source,
}

#[derive(Deserialize)]
struct Parameter {
    name: String,
    value: String,
    #[serde(default)]
    unit: Option<String>,
}

#[derive(Deserialize)]
struct Source {
    member: String,
    start: u64,
}

/// Reads the Fusion design (`.f3d` or `.f3z`) at `input` and converts the tools its CAM data
/// holds.
pub fn convert_design_path(input: &Path) -> Result<Design, String> {
    let format = Format::from_path(input)
        .filter(|f| matches!(f, Format::FusionArchive | Format::FusionMultiDocument))
        .ok_or("only a Fusion design (.f3d or .f3z) holds CAM tools")?;
    let mut decode = Report::default();
    let model = crate::decode_file(
        format,
        input,
        &mut decode,
        None,
        crate::CopperLayers::Outer,
        Default::default(),
        Default::default(),
        None,
        None,
        &[],
    )
    .map_err(|err| err.to_string())?;
    convert_design(&model.ir, &decode)
}

/// Converts the tools of a design already decoded; `decode` is the report of that read.
fn convert_design(ir: &CadIr, decode: &Report) -> Result<Design, String> {
    let (mut tools, mut operations) = (Vec::new(), Vec::new());
    let (mut setups, mut documents) = (0, 0);
    if let Some(native) = ir.native.namespace("f3d") {
        tools = native
            .arena_as::<Tool>("cam_tools")
            .map_err(|err| format!("cannot read the design's CAM tools: {err}"))?;
        operations = native
            .arena_as::<Operation>("cam_operations")
            .map_err(|err| format!("cannot read the design's CAM operations: {err}"))?;
        for (name, rows) in native.arenas() {
            match name.as_str() {
                "cam_setups" => setups = rows.len(),
                "cam_tool_documents" => documents = rows.len(),
                _ => {}
            }
        }
    }
    Ok(build(tools, operations, setups, documents, decode))
}

fn build(
    mut tools: Vec<Tool>,
    mut operations: Vec<Operation>,
    setups: usize,
    documents: usize,
    decode: &Report,
) -> Design {
    let at = |s: &Source| (s.member.clone(), s.start);
    tools.sort_by_cached_key(|t| at(&t.source));
    operations.sort_by_cached_key(|o| at(&o.source));
    let found = tools.len();
    tools.truncate(MAX_TOOLS);

    let mut by_tool: BTreeMap<&str, Vec<&Operation>> = BTreeMap::new();
    for operation in &operations {
        if let Some(id) = &operation.tool {
            by_tool.entry(id.as_str()).or_default().push(operation);
        }
    }

    let mut entries: Vec<Map<String, Value>> = Vec::new();
    let mut presets: Vec<Vec<Value>> = Vec::new();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut counts = Counts::default();
    for tool in &tools {
        let runs = by_tool
            .get(tool.id.as_str())
            .map(Vec::as_slice)
            .unwrap_or_default();
        let entry = entry(tool, runs);
        // The same tool stored twice (another setup document, a linked design) is one tool.
        let key = Value::Object(entry.fields.clone()).to_string();
        if let Some(&at) = seen.get(&key) {
            counts.duplicates += 1;
            if let Some(own) = presets.get_mut(at) {
                for preset in entry.presets {
                    if !own.contains(&preset) {
                        own.push(preset);
                    }
                }
            }
            continue;
        }
        counts.unit_unstated += usize::from(entry.unit_unstated);
        counts.millimeters_assumed += usize::from(entry.millimeters_assumed);
        counts.from_operations += usize::from(entry.from_operations);
        counts.unnamed += usize::from(!entry.fields.contains_key("description"));
        seen.insert(key, entries.len());
        entries.push(entry.fields);
        presets.push(entry.presets);
    }

    let contents = Contents {
        tools: entries
            .into_iter()
            .zip(presets)
            .map(|(mut fields, presets)| {
                if !presets.is_empty() {
                    fields.insert("start-values".into(), json!({"presets": presets}));
                }
                (String::new(), Value::Object(fields))
            })
            .collect(),
        holders: 0,
    };
    let mut converted = convert_entries(&contents, "design tool");
    counts.report(&mut converted.report);
    if found > MAX_TOOLS {
        converted.report.push_coded(
            Severity::Dropped,
            "tools",
            "camtools/design.too-many-tools",
            format!("The design holds {found} tools; only the first {MAX_TOOLS} were read."),
        );
    }
    let mut unreadable_document = false;
    for loss in decode.losses() {
        let Some(code) = loss.code.as_deref() else {
            continue;
        };
        if READER_LOSSES.contains(&code) {
            unreadable_document |= code == "f3d/cam.document-unreadable";
            converted.report.push_coded_at(
                loss.stage,
                loss.severity,
                loss.subject.clone(),
                code,
                loss.detail.clone(),
            );
        }
    }

    let nothing = if converted.text.is_some() {
        None
    } else if converted.tools_read > 0 {
        Some(format!(
            "none of the {} tools in the design can be written to a .camtools (CamCraft refuses an empty library); the losses say why",
            converted.tools_read
        ))
    } else if setups == 0 && operations.is_empty() && documents == 0 && !unreadable_document {
        Some("this design has no CAM data (nothing from the Manufacture workspace), so it has no tools to convert".to_owned())
    } else {
        Some(format!(
            "this design has CAM data (setups: {setups}; operations: {}), but no tool in it could be read. {EXPORT_ADVICE}",
            operations.len()
        ))
    };
    Design { converted, nothing }
}

/// What the design's records left to assume, counted across its tools.
#[derive(Default)]
struct Counts {
    duplicates: usize,
    unit_unstated: usize,
    millimeters_assumed: usize,
    from_operations: usize,
    unnamed: usize,
}

impl Counts {
    fn report(&self, report: &mut Report) {
        let tools = |n: usize| format!("{n} {}", if n == 1 { "tool" } else { "tools" });
        if self.unit_unstated > 0 {
            report.push_coded(
                Severity::Degraded,
                "tools",
                "camtools/design.unit-assumed",
                format!("The design states no unit for {}: read as millimeters. Check the sizes in CamCraft.", tools(self.unit_unstated)),
            );
        }
        if self.millimeters_assumed > 0 {
            report.push_coded(
                Severity::Degraded,
                "tools",
                "camtools/design.unit-assumed",
                format!("Some sizes or feeds of {} in inches state no unit of their own: read as millimeters. Check them in CamCraft.", tools(self.millimeters_assumed)),
            );
        }
        if self.from_operations > 0 {
            report.push_coded(
                Severity::Info,
                "tools",
                "camtools/design.cutting-data-from-operations",
                format!("Spindle speed and feed of {} come from the machining operations that use them; the first operation gives the values written.", tools(self.from_operations)),
            );
        }
        if self.duplicates > 0 {
            report.push_coded(
                Severity::Info,
                "tools",
                "camtools/design.duplicate-tools",
                format!(
                    "The design stores {} more than once with the same data; each is written once.",
                    if self.duplicates == 1 {
                        "a tool"
                    } else {
                        "some tools"
                    }
                ),
            );
        }
        if self.unnamed > 0 {
            report.push_coded(
                Severity::Info,
                "tools",
                "camtools/design.not-read",
                format!("{} named from type and size: a design's description, tool material, and holder shape are not all readable yet. To carry them, export the tool library from Fusion (.tools) and convert that.", tools(self.unnamed)),
            );
        }
    }
}

/// One design tool restated as a library entry.
struct Entry {
    /// Everything but the cutting data.
    fields: Map<String, Value>,
    presets: Vec<Value>,
    unit_unstated: bool,
    millimeters_assumed: bool,
    from_operations: bool,
}

/// A value as a library states it: a number, a flag, or text.
fn scalar(text: &str) -> Value {
    if let Ok(number) = text.trim().parse::<f64>() {
        if number.is_finite() {
            return json!(number);
        }
    }
    match text.trim() {
        "true" | "yes" => Value::Bool(true),
        "false" | "no" => Value::Bool(false),
        _ => Value::String(text.to_owned()),
    }
}

fn is_holder(name: &str) -> bool {
    name.starts_with("holder.") || name.starts_with("holder_")
}

/// The named parameters that are library geometry: parameter, geometry field, whether a length.
const GEOMETRY: [(&str, &str, bool); 14] = [
    ("tool_diameter", "DC", true),
    ("tool_fluteLength", "LCF", true),
    ("tool_bodyLength", "LB", true),
    ("tool_overallLength", "OAL", true),
    ("tool_shaftDiameter", "SFDM", true),
    ("tool_cornerRadius", "RE", true),
    ("tool_taperAngle", "TA", false),
    ("tool_tipAngle", "SIG", false),
    ("tool_threadPitch", "TP", true),
    ("tool_threadProfileAngle", "thread-profile-angle", false),
    ("tool_numberOfFlutes", "NOF", false),
    ("tool_shoulderDiameter", "shoulder-diameter", true),
    ("tool_shoulderLength", "shoulder-length", true),
    ("tool_tipDiameter", "tip-diameter", true),
];

/// A speed or feed in `parameters`: `(rpm, cutting feed, plunge feed)` in mm/min.
fn cutting(parameters: &[Parameter]) -> (Option<f64>, Option<f64>, Option<f64>) {
    let read = |name: &str, unit: &str| {
        parameters
            .iter()
            .find(|p| p.name == name)
            .filter(|p| p.unit.as_deref().is_none_or(|u| u == unit))
            .and_then(|p| p.value.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
    };
    (
        read("tool_spindleSpeed", "rpm"),
        read("tool_feedCutting", "mm/min"),
        read("tool_feedPlunge", "mm/min"),
    )
}

/// A library preset from a speed and feeds, the feeds in the tool's unit (`per_mm` millimeters
/// each); `None` when there is neither.
fn preset(name: &str, parameters: &[Parameter], per_mm: f64) -> Option<Value> {
    let (rpm, feed, plunge) = cutting(parameters);
    if rpm.is_none() && feed.is_none() && plunge.is_none() {
        return None;
    }
    let mut preset = Map::new();
    preset.insert("name".into(), json!(name));
    if let Some(rpm) = rpm {
        preset.insert("n".into(), json!(rpm));
    }
    if let Some(feed) = feed {
        preset.insert("v_f".into(), json!(feed / per_mm));
    }
    if let Some(plunge) = plunge {
        preset.insert("v_f_plunge".into(), json!(plunge / per_mm));
    }
    Some(Value::Object(preset))
}

#[allow(clippy::too_many_lines)]
fn entry(tool: &Tool, operations: &[&Operation]) -> Entry {
    let stated = tool
        .parameters
        .iter()
        .find(|p| p.name == "tool.unit" || p.name == "tool_unit")
        .map(|p| p.value.trim().to_ascii_lowercase())
        .filter(|u| !u.is_empty());
    let unit_unstated = stated.is_none();
    let unit = stated.unwrap_or_else(|| "millimeters".to_owned());
    // Millimeters in one of the tool's units; the mapping refuses a unit that is neither.
    let per_mm = if matches!(unit.as_str(), "inches" | "inch" | "in") {
        25.4
    } else {
        1.0
    };

    let mut fields = Map::new();
    let (mut geometry, mut post, mut holder) = (Map::new(), Map::new(), Map::new());
    let mut millimeters_assumed = false;
    fields.insert("unit".into(), json!(unit));
    if let Some(kind) = &tool.tool_type {
        fields.insert("type".into(), json!(kind));
    }

    // The attribute spelling first, so a named parameter for the same value replaces it.
    let mut taken: BTreeSet<&str> = BTreeSet::new();
    for p in &tool.parameters {
        if !taken.insert(p.name.as_str()) {
            continue;
        }
        if let Some(key) = p.name.strip_prefix("body.") {
            geometry.insert(key.into(), scalar(&p.value));
        } else if let Some(key) = p.name.strip_prefix("nc.") {
            let key = if key == "live-tool" { "live" } else { key };
            post.insert(key.into(), scalar(&p.value));
        }
    }
    for p in tool
        .parameters
        .iter()
        .filter(|p| is_holder(&p.name))
        .chain(&tool.holder)
    {
        let key = p
            .name
            .strip_prefix("holder.")
            .or_else(|| p.name.strip_prefix("holder_"))
            .unwrap_or(&p.name);
        holder
            .entry(key.to_owned())
            .or_insert_with(|| scalar(&p.value));
    }
    for p in &tool.parameters {
        let name = p.name.as_str();
        if let Some(&(_, key, length)) = GEOMETRY.iter().find(|(n, _, _)| *n == name) {
            let mut value = scalar(&p.value);
            if length && per_mm != 1.0 {
                if let Some(mm) = value.as_f64() {
                    millimeters_assumed |= p.unit.is_none() && mm != 0.0;
                    value = json!(mm / per_mm);
                }
            }
            geometry.insert(key.into(), value);
            continue;
        }
        match name {
            "tool_description" => {
                if !p.value.trim().is_empty() {
                    fields.insert("description".into(), json!(p.value));
                }
            }
            "tool_comment" => {
                post.insert("comment".into(), json!(p.value));
            }
            "tool_productLink" => {
                fields.insert("product-link".into(), json!(p.value));
            }
            "tool_material" => {
                fields.insert("BMC".into(), json!(p.value));
            }
            // Read above, from the record's own fields, or as cutting data.
            "tool_type" | "tool_unit" | "tool_number" | "tool_vendor" | "tool_productId"
            | "tool_spindleSpeed" | "tool_feedCutting" | "tool_feedPlunge" | "tool.unit"
            | "tool.type" | "tool.guid" | "tool.id" | "tool.version" | "tool.number" => {}
            _ if name.starts_with("body.") || name.starts_with("nc.") || is_holder(name) => {}
            // Kept under its own name so the mapping reports it as not carried.
            _ => {
                fields.entry(name).or_insert_with(|| scalar(&p.value));
            }
        }
    }
    if let Some(number) = &tool.number {
        post.insert("number".into(), scalar(number));
    }
    if let Some(vendor) = &tool.vendor {
        fields.insert("vendor".into(), json!(vendor));
    }
    if let Some(product) = &tool.product {
        fields.insert("product-id".into(), json!(product));
    }
    for (key, section) in [
        ("geometry", geometry),
        ("post-process", post),
        ("holder", holder),
    ] {
        if !section.is_empty() {
            fields.insert(key.into(), Value::Object(section));
        }
    }

    // The tool's own cutting data; without any, what its operations run it at.
    let mut presets: Vec<Value> = preset("tool", &tool.parameters, per_mm)
        .into_iter()
        .collect();
    let mut from_operations = false;
    let mut used: &[Parameter] = &[];
    if presets.is_empty() {
        let mut runs: Vec<(Option<f64>, Option<f64>, Option<f64>)> = Vec::new();
        for operation in operations {
            let run = cutting(&operation.parameters);
            if runs.contains(&run) {
                continue;
            }
            let name = operation.name.as_deref().unwrap_or("operation");
            if let Some(found) = preset(name, &operation.parameters, per_mm) {
                runs.push(run);
                presets.push(found);
                used = &operation.parameters;
            }
        }
        from_operations = !presets.is_empty();
    } else {
        used = &tool.parameters;
    }
    if per_mm != 1.0 {
        millimeters_assumed |= used.iter().any(|p| {
            matches!(p.name.as_str(), "tool_feedCutting" | "tool_feedPlunge") && p.unit.is_none()
        });
    }

    Entry {
        fields,
        presets,
        unit_unstated,
        millimeters_assumed: millimeters_assumed && !unit_unstated,
        from_operations,
    }
}

#[cfg(test)]
mod tests;
