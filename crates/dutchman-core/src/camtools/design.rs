//! The tools a Fusion design's CAM data holds, written through the same mapping as a library.
//!
//! cadmpeg decodes the design's Manufacture documents into the `cam_tools` and `cam_operations`
//! records of `native.f3d`: each tool is a list of named values. This module restates those
//! values as the entries of a Fusion tool library, which [`super::map`] then maps; it reads no
//! file bytes and has no mapping of its own. Two spellings of a value occur: the attributes of a
//! tool's `body` element (`body.flute-length`, in the tool's unit) and named parameters
//! (`tool_fluteLength`, in millimeters).
//!
//! These numbers drive machines, so only a value whose name and unit are confirmed is used (the
//! [`CONFIRMED`] table, and the three cutting values in [`cutting`]). Every other value is
//! reported as not carried, and a tool that needs one is not written.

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

/// The most operations read from one design.
const MAX_OPERATIONS: usize = 50_000;

/// The cadmpeg losses that say a tool, or a value of one, may be missing or wrong.
const READER_LOSSES: [&str; 9] = [
    "f3d/cam.document-unreadable",
    "f3d/cam.tool-unreadable",
    "f3d/cam.operation-unreadable",
    "f3d/cam.record-form-unread",
    "f3d/cam.parameter-unit-unread",
    "f3d/cam.tool-unit-assumed",
    "f3d/cam.tool-unit-unread",
    "f3d/cam.tool-number-reference-assumed",
    AMBIGUOUS_REFERENCE,
];

/// cadmpeg's loss for a tool reference that names more than one tool.
const AMBIGUOUS_REFERENCE: &str = "f3d/cam.tool-reference-last-assumed";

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
    /// Nothing was written because the design has no CAM data at all.
    pub no_cam_data: bool,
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
    /// The XML the value was read from, which tells a holder's parameter from the cutter's.
    #[serde(default)]
    native_xml: String,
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

#[allow(clippy::too_many_lines)]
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
    let (found, found_operations) = (tools.len(), operations.len());
    tools.truncate(MAX_TOOLS);
    operations.truncate(MAX_OPERATIONS);

    // A tool id stated twice in one document leaves it open which tool an operation ran. (One
    // record listed twice, as for a design placed twice, is one tool.)
    let mut ids: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
    for tool in &tools {
        if let Some(id) = first(&tool.parameters, "tool.id") {
            ids.entry((tool.source.member.as_str(), id.value.as_str()))
                .or_default()
                .insert(tool.id.as_str());
        }
    }
    let repeated = |tool: &Tool| {
        first(&tool.parameters, "tool.id").is_some_and(|id| {
            ids.get(&(tool.source.member.as_str(), id.value.as_str()))
                .is_some_and(|records| records.len() > 1)
        })
    };
    // cadmpeg says a reference was ambiguous and no record shows which: trust no operation.
    let distrust_all = decode
        .losses()
        .iter()
        .any(|l| l.code.as_deref() == Some(AMBIGUOUS_REFERENCE))
        && !tools.iter().any(&repeated);

    let mut by_tool: BTreeMap<&str, Vec<&Operation>> = BTreeMap::new();
    for operation in &operations {
        if let Some(id) = &operation.tool {
            by_tool.entry(id.as_str()).or_default().push(operation);
        }
    }

    // The same tool stored twice (another setup document, a linked design) is one tool, and
    // every copy's operations count towards its cutting data.
    let mut groups: Vec<Group<'_>> = Vec::new();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut counts = Counts::default();
    for tool in &tools {
        let entry = entry(tool);
        let key = Value::Object(entry.fields.clone()).to_string();
        let at = *seen.entry(key).or_insert_with(|| {
            groups.push(Group {
                entry,
                copies: Vec::new(),
                operations: Vec::new(),
                ambiguous: false,
            });
            groups.len() - 1
        });
        let Some(group) = groups.get_mut(at) else {
            continue;
        };
        group.copies.push(tool);
        let runs = by_tool
            .get(tool.id.as_str())
            .map(Vec::as_slice)
            .unwrap_or_default();
        if distrust_all || repeated(tool) {
            group.ambiguous |= !runs.is_empty();
        } else {
            group.operations.extend_from_slice(runs);
        }
    }

    let mut entries: Vec<Value> = Vec::new();
    let mut refused = 0;
    let mut notes = Report::default();
    for group in groups {
        counts.duplicates += usize::from(group.copies.len() > 1);
        counts.ambiguous += usize::from(group.ambiguous);
        let subject = group.entry.subject();
        if let Some(why) = group.entry.missing() {
            refused += 1;
            notes.push_coded(
                Severity::Dropped,
                subject,
                "camtools/design.tool-not-written",
                format!("Not written to the .camtools: {why}. {EXPORT_ADVICE}"),
            );
            continue;
        }
        counts.unit_unstated += usize::from(group.entry.unit_unstated);
        counts.unnamed += usize::from(!group.entry.fields.contains_key("description"));
        entries.push(with_cutting(group, &subject, &mut counts, &mut notes));
    }

    let contents = Contents {
        tools: entries
            .into_iter()
            .map(|fields| (String::new(), fields))
            .collect(),
        holders: 0,
    };
    let mut converted = convert_entries(&contents, "design tool");
    converted.tools_read += refused;
    for loss in notes.losses() {
        converted.report.push_coded_at(
            loss.stage,
            loss.severity,
            loss.subject.clone(),
            loss.code.as_deref().unwrap_or("camtools/design.not-read"),
            loss.detail.clone(),
        );
    }
    counts.report(&mut converted.report);
    if found > MAX_TOOLS {
        converted.report.push_coded(
            Severity::Dropped,
            "tools",
            "camtools/design.too-many-tools",
            format!("The design holds {found} tools; only the first {MAX_TOOLS} were read."),
        );
    }
    if found_operations > MAX_OPERATIONS {
        converted.report.push_coded(
            Severity::Degraded,
            "operations",
            "camtools/design.too-many-operations",
            format!("The design holds {found_operations} operations; only the first {MAX_OPERATIONS} were read for cutting data."),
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

    let no_cam_data = converted.tools_read == 0
        && setups == 0
        && found_operations == 0
        && documents == 0
        && !unreadable_document;
    let nothing = if converted.text.is_some() {
        None
    } else if converted.tools_read > 0 {
        Some(format!(
            "none of the {} tools in the design can be written to a .camtools (CamCraft refuses an empty library); the losses say why",
            converted.tools_read
        ))
    } else if no_cam_data {
        Some("this design has no CAM data (nothing from the Manufacture workspace), so it has no tools to convert".to_owned())
    } else {
        Some(format!(
            "this design has CAM data (setups: {setups}; operations: {found_operations}), but no tool in it could be read. {EXPORT_ADVICE}"
        ))
    };
    Design {
        converted,
        nothing,
        no_cam_data,
    }
}

/// The copies of one tool, and the operations that run any of them.
struct Group<'a> {
    entry: Entry,
    copies: Vec<&'a Tool>,
    operations: Vec<&'a Operation>,
    ambiguous: bool,
}

/// What the design's records left unsaid, counted across its tools.
#[derive(Default)]
struct Counts {
    duplicates: usize,
    unit_unstated: usize,
    from_operations: usize,
    incomplete: usize,
    ambiguous: usize,
    unnamed: usize,
}

impl Counts {
    fn report(&self, report: &mut Report) {
        let tools = |n: usize| format!("{n} {}", if n == 1 { "tool" } else { "tools" });
        let mut note = |n: usize, severity: Severity, code: &str, detail: String| {
            if n > 0 {
                report.push_coded(severity, "tools", code, detail);
            }
        };
        note(
            self.unit_unstated,
            Severity::Degraded,
            "camtools/design.unit-assumed",
            format!("The design states no unit for {}: sizes stored on the tool itself are not read, and sizes from named values are millimeters. Check them in CamCraft.", tools(self.unit_unstated)),
        );
        note(
            self.from_operations,
            Severity::Info,
            "camtools/design.cutting-data-from-operations",
            format!("Spindle speed and feed of {} come from the machining operations that use them: the first one, in the order stored, that states all the tool needs.", tools(self.from_operations)),
        );
        note(
            self.incomplete,
            Severity::Degraded,
            "camtools/design.cutting-data-incomplete",
            format!("The speed and feed of {} are incomplete or state no usable unit, so none of them are used: placeholders are written. Set real values in CamCraft.", tools(self.incomplete)),
        );
        note(
            self.ambiguous,
            Severity::Degraded,
            "camtools/design.ambiguous-operations",
            format!("A tool reference in the design names more than one tool, so the operations of {} are not used for speed and feed.", tools(self.ambiguous)),
        );
        note(
            self.duplicates,
            Severity::Info,
            "camtools/design.duplicate-tools",
            format!("The design stores {} more than once with the same sizes; each is written once, with its speed and feed chosen across the copies.", tools(self.duplicates)),
        );
        note(
            self.unnamed,
            Severity::Info,
            "camtools/design.not-read",
            format!("{} named from type and size: a design's description, tool material, and holder shape are not all readable yet. To carry them, export the tool library from Fusion (.tools) and convert that.", tools(self.unnamed)),
        );
    }
}

/// One design tool restated as a library entry, without its cutting data.
struct Entry {
    fields: Map<String, Value>,
    /// The tool's type word, lowercase.
    kind: String,
    number: Option<String>,
    /// Millimeters in one of the tool's units.
    per_mm: f64,
    unit_unstated: bool,
    /// Whether a feed with no unit of its own is per minute, as the tool states.
    per_minute: bool,
}

impl Entry {
    /// What a report calls this tool.
    fn subject(&self) -> String {
        if let Some(name) = self.fields.get("description").and_then(Value::as_str) {
            return format!("tool \"{name}\"");
        }
        match &self.number {
            Some(number) => format!("design tool number {number} ({})", self.kind),
            None => format!("design tool ({})", self.kind),
        }
    }

    /// Why the mapping would have to guess a size this tool needs, if it would.
    fn missing(&self) -> Option<String> {
        const NO_ANGLE: &str =
            "is not read, because the convention the design stores it in is not confirmed";
        let what =
            match self.kind.as_str() {
                "drill" | "center drill" | "spot drill" => "its point angle",
                "chamfer mill" | "tapered mill" => "its taper angle",
                "counter sink" => "its countersink angle",
                "dovetail mill" => "its flank angle",
                "thread mill" | "turning threading" => "its thread profile angle",
                "turning grooving" | "turning form" => return Some(
                    "its blade width is not read, because its name in a design is not confirmed"
                        .to_owned(),
                ),
                "tap right hand" | "tap left hand"
                    if self
                        .fields
                        .get("geometry")
                        .and_then(|g| g.get("TP"))
                        .and_then(Value::as_f64)
                        .is_none_or(|p| p <= 0.0) =>
                {
                    return Some("it states no thread pitch with a confirmed unit".to_owned())
                }
                _ => return None,
            };
        Some(format!("{what} {NO_ANGLE}"))
    }
}

/// What a value measures.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Quantity {
    Length,
    Count,
}

/// The sizes confirmed by name and unit, from what cadmpeg reads or from a real design: named
/// parameter (millimeters), `body` attribute (the tool's unit), library field.
const CONFIRMED: [(&str, Option<&str>, &str, Quantity); 10] = [
    (
        "tool_diameter",
        Some("body.diameter"),
        "DC",
        Quantity::Length,
    ),
    (
        "tool_fluteLength",
        Some("body.flute-length"),
        "LCF",
        Quantity::Length,
    ),
    (
        "tool_bodyLength",
        Some("body.body-length"),
        "LB",
        Quantity::Length,
    ),
    (
        "tool_overallLength",
        Some("body.overall-length"),
        "OAL",
        Quantity::Length,
    ),
    (
        "tool_shaftDiameter",
        Some("body.shaft-diameter"),
        "SFDM",
        Quantity::Length,
    ),
    (
        "tool_cornerRadius",
        Some("body.corner-radius"),
        "RE",
        Quantity::Length,
    ),
    (
        "tool_shoulderLength",
        Some("body.shoulder-length"),
        "shoulder-length",
        Quantity::Length,
    ),
    ("tool_tipDiameter", None, "tip-diameter", Quantity::Length),
    ("tool_threadPitch", None, "TP", Quantity::Length),
    (
        "tool_numberOfFlutes",
        Some("body.number-of-flutes"),
        "NOF",
        Quantity::Count,
    ),
];

/// Cutting values with no place in the file, named in the report when an operation sets them.
const NOT_CARRIED: [&str; 9] = [
    "tool_feedRamp",
    "tool_feedEntry",
    "tool_feedExit",
    "tool_feedRetract",
    "tool_feedPerRevolution",
    "tool_feedPerTooth",
    "tool_rampSpindleSpeed",
    "tool_surfaceSpeed",
    "tool_coolant",
];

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

/// The first value of a name.
fn first<'a>(parameters: &'a [Parameter], name: &str) -> Option<&'a Parameter> {
    parameters.iter().find(|p| p.name == name)
}

/// The tool's parameters without its holder's: cadmpeg lists a holder's values under the tool
/// too, so one occurrence is taken out for each.
fn cutter(tool: &Tool) -> Vec<&Parameter> {
    let mut holder: Vec<&Parameter> = tool.holder.iter().filter(|p| !is_holder(&p.name)).collect();
    // From the end: the holder's element follows the cutter's own values.
    let mut own: Vec<&Parameter> = tool
        .parameters
        .iter()
        .rev()
        .filter(|p| {
            let held = holder.iter().position(|h| {
                h.name == p.name && h.value == p.value && h.native_xml == p.native_xml
            });
            if let Some(at) = held {
                holder.swap_remove(at);
            }
            held.is_none() && !is_holder(&p.name)
        })
        .collect();
    own.reverse();
    own
}

/// The speed and feeds one operation, or the tool itself, states, in mm/min.
#[derive(Clone, Copy, PartialEq)]
struct Cutting {
    rpm: Option<f64>,
    feed: Option<f64>,
    plunge: Option<f64>,
}

/// Reads a speed and feeds. A feed counts when it states mm/min, or states no unit and the tool
/// says its feeds are per minute.
fn cutting(parameters: &[Parameter], per_minute: bool) -> Cutting {
    let read = |name: &str, unit: &str, unstated: bool| {
        first(parameters, name)
            .filter(|p| p.unit.as_deref().map_or(unstated, |u| u == unit))
            .and_then(|p| p.value.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
    };
    Cutting {
        rpm: read("tool_spindleSpeed", "rpm", true),
        feed: read("tool_feedCutting", "mm/min", per_minute),
        plunge: read("tool_feedPlunge", "mm/min", per_minute),
    }
}

impl Cutting {
    /// Whether this is all a tool of this type needs. A plunge feed never stands in for a
    /// cutting feed; a tap's feed follows from its pitch.
    fn complete(self, kind: &str) -> bool {
        match kind {
            "plasma cutter" | "water jet cutter" => self.feed.is_some(),
            "tap right hand" | "tap left hand" => self.rpm.is_some(),
            _ => self.rpm.is_some() && self.feed.is_some(),
        }
    }

    /// A library preset, its feeds in the tool's unit (`per_mm` millimeters each).
    fn preset(self, name: &str, kind: &str, per_mm: f64) -> Value {
        let mut preset = Map::new();
        preset.insert("name".into(), json!(name));
        if let Some(rpm) = self.rpm {
            preset.insert("n".into(), json!(rpm));
        }
        if !kind.starts_with("tap ") {
            if let Some(feed) = self.feed {
                preset.insert("v_f".into(), json!(feed / per_mm));
            }
            if let Some(plunge) = self.plunge {
                preset.insert("v_f_plunge".into(), json!(plunge / per_mm));
            }
        }
        Value::Object(preset)
    }

    fn words(self) -> String {
        let mut parts = Vec::new();
        if let Some(rpm) = self.rpm {
            parts.push(format!("spindle {rpm} rpm"));
        }
        if let Some(feed) = self.feed {
            parts.push(format!("feed {feed} mm/min"));
        }
        parts.join(", ")
    }
}

/// The entry with its one preset: the tool's own cutting data when complete, else that of the
/// first operation whose data is.
fn with_cutting(group: Group<'_>, subject: &str, counts: &mut Counts, notes: &mut Report) -> Value {
    let Group {
        mut entry,
        copies,
        operations,
        ..
    } = group;
    let runs = copies
        .iter()
        .map(|t| (None, t.parameters.as_slice()))
        .chain(operations.iter().map(|o| {
            let name = o.name.as_deref().unwrap_or("operation");
            (Some(name), o.parameters.as_slice())
        }));
    let runs: Vec<(Option<&str>, &[Parameter], Cutting)> = runs
        .map(|(name, p)| (name, p, cutting(p, entry.per_minute)))
        .collect();
    let written = runs.iter().find(|(_, _, c)| c.complete(&entry.kind));

    // Values the file does not take, from whatever gave the written ones; without any, from
    // everything that states some.
    let sources: Vec<&[Parameter]> = match written {
        Some(&(_, parameters, _)) => vec![parameters],
        None => runs.iter().map(|&(_, p, _)| p).collect(),
    };
    let unused: &[&str] = if written.is_some() {
        &[]
    } else {
        &["tool_spindleSpeed", "tool_feedCutting", "tool_feedPlunge"]
    };
    for parameters in sources {
        for name in NOT_CARRIED.iter().chain(unused) {
            if let Some(p) = first(parameters, name) {
                entry
                    .fields
                    .entry(format!("cutting.{name}"))
                    .or_insert_with(|| scalar(&p.value));
            }
        }
    }

    let stated = |name: &str| {
        runs.iter()
            .any(|(_, p, _)| first(p, name).is_some_and(|v| scalar(&v.value) != json!(0.0)))
    };
    let Some(&(from, _, values)) = written else {
        counts.incomplete += usize::from(
            ["tool_spindleSpeed", "tool_feedCutting", "tool_feedPlunge"]
                .into_iter()
                .any(stated),
        );
        return Value::Object(entry.fields);
    };
    counts.from_operations += usize::from(from.is_some());
    let others = runs
        .iter()
        .filter(|(_, _, c)| c.complete(&entry.kind) && *c != values)
        .count();
    if others > 0 {
        let source = from.map_or_else(
            || "the tool itself".to_owned(),
            |name| format!("operation \"{name}\""),
        );
        notes.push_coded(
            Severity::Degraded,
            subject.to_owned(),
            "camtools/design.operations-differ",
            format!(
                "This tool runs at different speeds or feeds in the design. Written: {}, from {source}; the other settings ({others}) are not carried.",
                values.words()
            ),
        );
    }
    let preset = values.preset(from.unwrap_or("tool"), &entry.kind, entry.per_mm);
    entry
        .fields
        .insert("start-values".into(), json!({"presets": [preset]}));
    Value::Object(entry.fields)
}

#[allow(clippy::too_many_lines)]
fn entry(tool: &Tool) -> Entry {
    let own = cutter(tool);
    let value = |name: &str| own.iter().find(|p| p.name == name).map(|p| p.value.trim());
    let stated = value("tool.unit")
        .or_else(|| value("tool_unit"))
        .map(str::to_ascii_lowercase)
        .filter(|u| !u.is_empty());
    let unit_unstated = stated.is_none();
    let unit = stated.unwrap_or_else(|| "millimeters".to_owned());
    // The mapping refuses a unit that is neither.
    let per_mm = if matches!(unit.as_str(), "inches" | "inch" | "in") {
        25.4
    } else {
        1.0
    };
    let per_minute = value("motion.feed-mode") == Some("per-minute");
    let kind = tool
        .tool_type
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();

    let mut fields = Map::new();
    let (mut geometry, mut post, mut holder) = (Map::new(), Map::new(), Map::new());
    fields.insert("unit".into(), json!(unit));
    if let Some(kind) = &tool.tool_type {
        fields.insert("type".into(), json!(kind));
    }

    // Only the first value of a name counts.
    let mut taken: BTreeSet<&str> = BTreeSet::new();
    // The attribute spelling first, so a named parameter for the same size replaces it.
    let (attributes, named): (Vec<&Parameter>, Vec<&Parameter>) =
        own.iter().copied().partition(|p| p.name.contains('.'));
    for p in attributes {
        let name = p.name.as_str();
        if !taken.insert(name) {
            continue;
        }
        let confirmed = CONFIRMED.iter().find(|(_, a, _, _)| *a == Some(name));
        if let Some(&(_, _, key, quantity)) = confirmed {
            // Without the tool's unit, an attribute's length is a bare number.
            if quantity == Quantity::Count || !unit_unstated {
                geometry.insert(key.into(), scalar(&p.value));
                continue;
            }
        }
        if let Some(key) = name.strip_prefix("nc.") {
            let key = if key == "live-tool" { "live" } else { key };
            post.insert(key.into(), scalar(&p.value));
        } else if name.starts_with("body.") {
            fields.insert(name.into(), scalar(&p.value));
        }
    }
    for p in named {
        let name = p.name.as_str();
        if !taken.insert(name) {
            continue;
        }
        if let Some(&(_, _, key, quantity)) = CONFIRMED.iter().find(|(n, _, _, _)| *n == name) {
            let number = scalar(&p.value).as_f64();
            let value = match (quantity, p.unit.as_deref()) {
                (Quantity::Count, None) => number,
                (Quantity::Length, None | Some("mm")) => number.map(|mm| mm / per_mm),
                _ => None,
            };
            match value {
                Some(value) => {
                    geometry.insert(key.into(), json!(value));
                }
                None => {
                    fields.insert(name.into(), scalar(&p.value));
                }
            }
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
            | "tool_spindleSpeed" | "tool_feedCutting" | "tool_feedPlunge" => {}
            _ if NOT_CARRIED.contains(&name) => {}
            // Kept under its own name so the mapping reports it as not carried.
            _ => {
                fields.insert(name.into(), scalar(&p.value));
            }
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

    Entry {
        fields,
        kind,
        number: tool.number.clone(),
        per_mm,
        unit_unstated,
        per_minute,
    }
}

#[cfg(test)]
mod tests;
