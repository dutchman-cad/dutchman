//! The link record written beside a converted design: which source file, and which of its bytes,
//! the output was converted from, and how.
//!
//! `<output stem>.link.json` lets a later run tell that the source changed (`dutchman sync`,
//! the desktop app's "changed since last convert" list) and lets SolidCraft find the source
//! again. It is written by the same code that writes the design, whichever way the conversion
//! was started.

use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use serde_json::{json, Value};

use crate::{watch, ConvertOptions, OutputFormat};

/// The record's schema.
pub const SCHEMA: &str = "dutchman.link/1";

/// Where the record of the design `output` is written: its file name with `.link.json` in place
/// of its suffix.
pub fn path_for(output: &Path) -> PathBuf {
    output.with_extension("link.json")
}

/// What a source file was when its conversion began. Taken before converting, so a file saved
/// while the conversion runs is seen as changed afterwards and not recorded as converted.
#[derive(Clone, Debug)]
pub struct Source {
    sha256: Option<String>,
    size: Option<u64>,
    modified: Option<SystemTime>,
    /// When the file was read: a save in the same second as `modified` can leave size and time
    /// as they were, so a stamp is only trusted when it is older than this by a margin.
    read_at: SystemTime,
}

impl Source {
    /// Reads `path`. What cannot be read (or is not one file) is left out of the record.
    pub fn read(path: &Path) -> Self {
        // A file over the input limit is refused by the conversion; hashing it first would only
        // make a refusal wait on reading gigabytes.
        let hashable = std::fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && meta.len() <= dutchman_core::MAX_INPUT_BYTES);
        Self::with_digest(path, hashable.then(|| watch::hash(path).ok()).flatten())
    }

    /// `path` with a digest already taken of its bytes.
    pub fn with_digest(path: &Path, sha256: impl Into<Option<String>>) -> Self {
        let meta = std::fs::metadata(path).ok().filter(|meta| meta.is_file());
        Self {
            sha256: sha256.into().filter(|_| meta.is_some()),
            size: meta.as_ref().map(std::fs::Metadata::len),
            modified: meta.and_then(|meta| meta.modified().ok()),
            read_at: SystemTime::now(),
        }
    }

    /// A source whose size and time `meta` gave, taken before `sha256` was.
    pub fn with_metadata(sha256: String, meta: &std::fs::Metadata) -> Self {
        Self {
            sha256: Some(sha256),
            size: Some(meta.len()),
            modified: meta.modified().ok(),
            read_at: SystemTime::now(),
        }
    }
}

/// Whether `meta`, the source as it is now, has the size and time `record` names, and those were
/// taken long enough after the file was last saved that a later save could not share them.
/// `true` lets a caller skip reading the whole file.
pub fn stamp_unchanged(record: &Value, meta: &std::fs::Metadata) -> bool {
    let Some(source) = record.get("source") else {
        return false;
    };
    let (Some(size), Some(modified), Some(read_at)) = (
        source.get("size").and_then(Value::as_u64),
        source.get("modified").and_then(Value::as_str),
        source.get("read_at").and_then(Value::as_str),
    ) else {
        return false;
    };
    let Ok(now) = meta.modified() else {
        return false;
    };
    let margin = std::time::Duration::from_secs(2);
    size == meta.len()
        && modified == rfc3339(now)
        && now
            .checked_add(margin)
            .is_some_and(|safe| rfc3339(safe).as_str() <= read_at)
}

/// The source as it is before converting, unless no record will be written.
pub(crate) fn snapshot(input: &Path, options: &ConvertOptions) -> Option<Source> {
    (!options.no_link_record).then(|| Source::read(input))
}

/// Writes the record of a successful conversion beside its output and names it in `report`
/// (`link_record`, the file name); a record that cannot be written is reported as
/// `link_record_error`. A failed conversion, or one that wrote no file, leaves any existing
/// record as it was.
pub(crate) fn write_for_report(
    input: &Path,
    output: &Path,
    options: &ConvertOptions,
    source: Option<&Source>,
    report: &mut Value,
) {
    if options.no_link_record
        || report.get("ok").and_then(Value::as_bool) != Some(true)
        || !output.is_file()
    {
        return;
    }
    let owned;
    let source = match source {
        Some(source) => source,
        None => {
            owned = Source::read(input);
            &owned
        }
    };
    let path = path_for(output);
    let mut options = options.clone();
    if let Some(layers) = options.file_layers.get(input) {
        options.layers = layers.clone();
    }
    note_newly_stood_up(input, &path, &options, report);
    let result = record(input, output, &options, report, source)
        .and_then(|record| write_file(&path, &record).map(|()| path));
    if let Some(fields) = report.as_object_mut() {
        match result {
            Ok(path) => {
                let name = path.file_name().map(|name| name.to_string_lossy());
                fields.insert("link_record".to_owned(), json!(name));
            }
            Err(why) => {
                fields.insert("link_record_error".to_owned(), json!(why));
            }
        }
    }
}

/// Writes `record` to `path` atomically.
pub fn write_file(path: &Path, record: &Value) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(record).map_err(|err| err.to_string())?;
    text.push('\n');
    watch::atomic_write(path, text.as_bytes())
        .map_err(|err| format!("cannot write {}: {err}", path.display()))?;
    crate::from_solidcraft::remember(path);
    Ok(())
}

/// The record of `output`, converted from `input` (as it was, `source`) with `options`.
pub fn record(
    input: &Path,
    output: &Path,
    options: &ConvertOptions,
    report: &Value,
    source: &Source,
) -> Result<Value, String> {
    let output_digest = watch::hash(output)
        .map_err(|err| format!("cannot read {} to record it: {err}", output.display()))?;
    let folder = std::path::absolute(output)
        .map_err(|err| err.to_string())?
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let file_name = output
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or("the output has no file name")?;
    let mut dutchman = json!({"version": crate::BUILD_VERSION});
    if let (Some(commit), Some(fields)) =
        (crate::identity::stated_commit(), dutchman.as_object_mut())
    {
        fields.insert("commit".to_owned(), json!(commit));
    }
    let mut source_fields = json!({
            "path": source_path(&folder, input)?,
            "original_path": std::path::absolute(input).map_err(|e| e.to_string())?,
            "url": if crate::sync::is_onshape(input) {
                fetch_url(input)
            } else { None },
            "sha256": source.sha256,
            "size": source.size,
            "modified": source.modified.map(rfc3339),
            "read_at": rfc3339(source.read_at),
    });
    // The other files a tscircuit board was built from, when the module listed them.
    if let (Some(inputs), Some(fields)) = (
        crate::inputs::recorded(input, report),
        source_fields.as_object_mut(),
    ) {
        fields.insert("inputs".to_owned(), inputs);
    }
    Ok(json!({
        "schema": SCHEMA,
        "source": source_fields,
        "output": {"file": file_name, "sha256": output_digest},
        "dutchman": dutchman,
        "cadmpeg": {"version": crate::anon::CADMPEG_VERSION},
        "options": options_json(options, report, &folder)?,
        "converted_at": rfc3339(SystemTime::now()),
    }))
}

/// The options that change what is written, and the folders part files are searched in (named
/// like the source: relative to `folder`, else absolute), so a later run can convert the same way.
fn options_json(options: &ConvertOptions, report: &Value, folder: &Path) -> Result<Value, String> {
    let choices = options.choices();
    let target = options
        .solidcraft_version
        .unwrap_or_else(|| {
            dutchman_solidcraft::SolidCraftVersion::detected(&options.verification())
        })
        .to_string();
    let project = options
        .project
        .as_deref()
        .map(|path| source_path(folder, path))
        .transpose()?;
    let search = options
        .search
        .iter()
        .map(|path| source_path(folder, path))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({
        "to": match options.to {
            OutputFormat::Solidcraft => "solidcraft",
            OutputFormat::Freecad => "freecad",
            OutputFormat::Fcstd => "fcstd",
            OutputFormat::Dxf => "dxf",
            OutputFormat::Solidworks => "solidworks",
        },
        "preset": options.preset.name(),
        "history": choices.history,
        "sketches": choices.sketches,
        "joints": choices.joints,
        "part_positions": options.effective_part_positions().name(),
        // What was done, so that an update (also by an older Dutchman) keeps it, and what
        // was asked for.
        "stand_up": applied_orientation(options, report),
        "stand_up_asked": options.stand_up_choice(),
        // What the source stated, so that a later conversion knows whether it can turn.
        "up_axis": report
            .pointer("/up_axis/found")
            .and_then(Value::as_str)
            .unwrap_or("unknown"),
        "solidcraft_version": target,
        "part": options.part.map(|part| json!({
            "number": part.number,
            "children": part.children,
            "stop_at_feature": part.stop_at_feature,
        })),
        "project": project,
        "search": search,
        "layers": options.layers,
    }))
}

/// What can be said, before a conversion writes over a design, about it turning upright.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StandUpWarning {
    /// The source is known to be Y-up, so the new design stands up.
    pub certain: bool,
    /// The design being replaced is known to lie on the file's axes.
    pub lying: bool,
}

impl StandUpWarning {
    /// The line that says it about the design `name`.
    pub fn sentence(self, name: &str) -> String {
        const KEEP: &str = "convert with --keep-axes";
        match (self.certain, self.lying) {
            (true, true) => format!(
                "{name} lies on the file's axes and will stand up, because its source is \
                 Y-up. To keep it lying, {KEEP}"
            ),
            (true, false) => format!(
                "{name} will stand up, because its source is Y-up. An earlier conversion may \
                 have left it lying; to keep it that way, {KEEP}"
            ),
            (false, true) => format!(
                "{name} lies on the file's axes and will stand up if its source says it is \
                 Y-up. To keep it lying, {KEEP}"
            ),
            (false, false) => format!(
                "{name} may stand up: it is not recorded which way it stands, and a Y-up \
                 source is now stood up. To keep the file's axes, {KEEP}"
            ),
        }
    }
}

/// Whether converting `input` over the Dutchman design at `output` may turn it upright, to be
/// said before anything is written. `None` when it cannot, or when that design already stands.
/// The source is not read: `certain` is `false` where only reading it can tell.
pub fn stand_up_warning(
    input: &Path,
    output: &Path,
    options: &ConvertOptions,
) -> Option<StandUpWarning> {
    use dutchman_core::Format;
    if options.stand_up_choice().is_some()
        || options.to != OutputFormat::Solidcraft
        || !output.is_file()
    {
        return None;
    }
    let format = Format::from_path(input)?;
    let by_convention = match format {
        Format::SolidWorksPart | Format::SolidWorksAssembly => true,
        Format::FusionArchive | Format::FusionMultiDocument => false,
        _ => return None,
    };
    let manifest_or_convention =
        || dutchman_core::earlier_auto_stands_up(input, options.project.as_deref());
    let record = previous_record(&path_for(output));
    let (earlier, found) = match &record {
        Some(record) => {
            let recorded = record.get("options")?;
            if recorded
                .get("to")
                .and_then(Value::as_str)
                .is_some_and(|to| to != "solidcraft")
            {
                return None;
            }
            let stood_up = recorded.get("stand_up").and_then(Value::as_bool);
            let found = recorded.get("up_axis").and_then(Value::as_str);
            // Kept lying automatically because the source then stated no Y, and nothing
            // readable without decoding says it does now.
            let automatic = recorded.get("stand_up_asked") == Some(&Value::Null);
            if stood_up == Some(false)
                && automatic
                && matches!(found, Some("z" | "unknown"))
                && manifest_or_convention() != Some(true)
            {
                return None;
            }
            (stood_up.or_else(manifest_or_convention), found)
        }
        // Without a record, only a design Dutchman made has an earlier orientation.
        None => {
            crate::mark::read(output)?;
            (None, None)
        }
    };
    if earlier == Some(true) {
        return None;
    }
    Some(StandUpWarning {
        certain: by_convention || found == Some("y") || manifest_or_convention() == Some(true),
        lying: earlier == Some(false),
    })
}

/// The link record at `path`, when there is one that reads.
fn previous_record(path: &Path) -> Option<Value> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

/// Says so in `report` when an automatic conversion stood up a design whose record, at `path`,
/// has it lying down.
fn note_newly_stood_up(input: &Path, path: &Path, options: &ConvertOptions, report: &mut Value) {
    if options.stand_up_choice().is_some()
        || options.to != OutputFormat::Solidcraft
        || applied_orientation(options, report) != Some(true)
    {
        return;
    }
    let Some(previous) = previous_record(path) else {
        return;
    };
    if previous.pointer("/options/to").and_then(Value::as_str) != Some("solidcraft") {
        return;
    }
    let stood_up = previous
        .pointer("/options/stand_up")
        .and_then(Value::as_bool)
        .or_else(|| dutchman_core::earlier_auto_stands_up(input, options.project.as_deref()));
    if stood_up != Some(false) {
        return;
    }
    let Some(summary) = report
        .pointer("/up_axis/summary")
        .and_then(Value::as_str)
        .map(|summary| {
            format!(
                "{summary}. The design this replaces was lying on the file's axes; to keep it \
                 that way, convert with --keep-axes --replace"
            )
        })
    else {
        return;
    };
    set_orientation_summary(report, &summary);
}

/// Puts `summary` where `report` states what was done about the up axis.
fn set_orientation_summary(report: &mut Value, summary: &str) {
    if let Some(up) = report.get_mut("up_axis").and_then(Value::as_object_mut) {
        up.insert("summary".to_owned(), json!(summary));
    }
    let losses = report.get_mut("losses").and_then(Value::as_array_mut);
    for loss in losses.into_iter().flatten() {
        if loss.get("subject").and_then(Value::as_str) == Some("orientation") {
            if let Some(fields) = loss.as_object_mut() {
                fields.insert("message".to_owned(), json!(summary));
                fields.insert("summary".to_owned(), json!(summary));
            }
        }
    }
}

/// Whether the conversion that made `report` stood the design up. A writer that doesn't orient
/// designs leaves what was asked.
pub(crate) fn applied_orientation(options: &ConvertOptions, report: &Value) -> Option<bool> {
    match report.pointer("/up_axis/applied").and_then(Value::as_str) {
        Some("stood_up") => Some(true),
        Some("kept_axes") => Some(false),
        // A report says nothing only when nothing stated an axis and the choice was automatic.
        _ => options
            .stand_up_choice()
            .or((options.to == OutputFormat::Solidcraft).then_some(false)),
    }
}

/// For an update of a design: unless `options` ask for an orientation, gives them the one the
/// design already has, as `record` says. A record that doesn't say was written when automatic
/// orientation didn't read the file's own up axis, and its answer is the one repeated. `true`
/// when `options` were changed.
pub(crate) fn keep_orientation(
    options: &mut ConvertOptions,
    record: &Value,
    source: &Path,
) -> bool {
    if options.stand_up_choice().is_some() || options.to != OutputFormat::Solidcraft {
        return false;
    }
    let recorded = record.pointer("/options/stand_up").and_then(Value::as_bool);
    let earlier = dutchman_core::earlier_auto_stands_up(source, options.project.as_deref());
    let stands_up = match (recorded, earlier) {
        (Some(true), _) => true,
        // A format with no up axis: automatic keeps its axes, with nothing to report.
        (_, None) => return false,
        (Some(false), Some(_)) => false,
        (None, Some(earlier)) => earlier,
    };
    options.stand_up = stands_up;
    options.no_stand_up = !stands_up;
    true
}

/// Whether `record` was written before records said which orientation was applied.
fn predates_orientation(record: &Value) -> bool {
    record
        .pointer("/options/stand_up")
        .and_then(Value::as_bool)
        .is_none()
        && record.pointer("/options/stand_up_asked").is_none()
}

/// Whether an update of the circuit board `record` describes has to be converted again, stood
/// up: `report`, of the automatic conversion just made, shows that the version that wrote the
/// record stood it up.
pub(crate) fn board_was_stood_up(options: &ConvertOptions, record: &Value, report: &Value) -> bool {
    options.stand_up_choice().is_none()
        && options.to == OutputFormat::Solidcraft
        && predates_orientation(record)
        && report.get("ok").and_then(Value::as_bool) == Some(true)
        && report
            .get("losses")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|loss| {
                loss.get("subject").and_then(Value::as_str)
                    == Some(dutchman_core::BOARD_ORIENTATION)
            })
}

/// How to stand up a design that an update left lying down.
pub(crate) const STAND_UP_BY_CONVERTING: &str =
    "convert the source again to this output with --stand-up --replace";

/// The same for a design `watch` published, which `watch` alone may replace.
pub(crate) const STAND_UP_BY_WATCHING: &str =
    "move its published design out of the output folder, then save the source again: watch \
     converts it anew, which stands it up";

/// Rewrites the report of a conversion whose orientation [`keep_orientation`] chose: nobody
/// asked for it with a flag, and a Y-up design left lying down needs to be told how to stand it.
pub(crate) fn explain_kept_orientation(report: &mut Value, stand_up_by: &str) {
    let Some(up) = report.get_mut("up_axis").and_then(Value::as_object_mut) else {
        return;
    };
    let stood_up = up.get("applied").and_then(Value::as_str) == Some("stood_up");
    let lying_y_up = up.get("found").and_then(Value::as_str) == Some("y") && !stood_up;
    up.insert("mode".to_owned(), json!("auto"));
    let mut summary = if stood_up {
        "Stood up, as this design already was".to_owned()
    } else {
        "Kept the file's axes, as this design already was".to_owned()
    };
    if lying_y_up {
        summary.push_str(". Its source says it is Y-up: to stand it up, ");
        summary.push_str(stand_up_by);
    }
    set_orientation_summary(report, &summary);
}

/// The report's explanation when an update left a Y-up design lying down.
pub(crate) fn lying_down_note(report: &Value) -> Option<String> {
    let up = report.get("up_axis")?;
    let is = |key: &str, value: &str| up.get(key).and_then(Value::as_str) == Some(value);
    (is("mode", "auto") && is("found", "y") && is("applied", "kept_axes"))
        .then(|| up.get("summary").and_then(Value::as_str))
        .flatten()
        .map(str::to_owned)
}

/// The options `record` was converted with, to convert its source again the same way. Folders it
/// names relatively are taken from `folder`, the record's own folder.
pub fn options_from_record(record: &Value, folder: &Path) -> Result<ConvertOptions, String> {
    use clap::ValueEnum;
    let recorded = record.get("options").ok_or("the record has no options")?;
    let text = |key: &str| recorded.get(key).and_then(Value::as_str);
    let flag = |key: &str| recorded.get(key).and_then(Value::as_bool);
    let mut options = ConvertOptions {
        to: match text("to") {
            Some("solidcraft") | None => OutputFormat::Solidcraft,
            Some("freecad") => OutputFormat::Freecad,
            Some("fcstd") => OutputFormat::Fcstd,
            Some("solidworks") => OutputFormat::Solidworks,
            Some("dxf") => return Err("DXF pages cannot be kept up to date".to_owned()),
            Some(other) => return Err(format!("unknown output format {other:?} in the record")),
        },
        ..ConvertOptions::default()
    };
    if let Some(value) = recorded.get("layers") {
        options.layers = serde_json::from_value(value.clone())
            .map_err(|e| format!("Could not read layer mappings: {e}"))?;
    }
    if let Some(name) = text("preset") {
        options.preset = crate::choices::Preset::from_str(name, true)
            .map_err(|_| format!("unknown preset {name:?} in the record"))?;
    }
    // A switch is only needed where it narrows the preset.
    let preset = crate::choices::Choices::of(options.preset);
    options.import_only = preset.history && flag("history") == Some(false);
    options.no_sketches = preset.sketches && flag("sketches") == Some(false);
    options.no_joints = preset.joints && flag("joints") == Some(false);
    if let Some(name) = text("part_positions") {
        options.part_positions = name.parse()?;
    }
    // Older records hold only the choice, in `stand_up`.
    let asked = match recorded.get("stand_up_asked") {
        Some(asked) => asked.as_bool(),
        None => flag("stand_up"),
    };
    match asked {
        Some(true) => options.stand_up = true,
        Some(false) => options.no_stand_up = true,
        None => {}
    }
    if let Some(version) = text("solidcraft_version") {
        // Older default conversions recorded the report's display minor, without a patch.
        options.solidcraft_version = Some(
            if version.split('.').count() == 2 {
                format!("{version}.0")
            } else {
                version.to_owned()
            }
            .parse()
            .map_err(|err| format!("cannot read SolidCraft version {version:?} in the record: {err}; convert the source file again to recreate the link record"))?,
        );
    }
    let folder_path = |name: &str| {
        let path = Path::new(name);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            folder.join(path)
        }
    };
    options.project = text("project").map(folder_path);
    options.search = recorded
        .get("search")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(folder_path)
        .collect();
    options.part = recorded
        .get("part")
        .filter(|part| part.is_object())
        .map(|part| {
            Ok::<_, String>(dutchman_core::PartSelection {
                number: part
                    .get("number")
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or("the record's part has no number")?,
                children: part.get("children").and_then(Value::as_bool) == Some(true),
                stop_at_feature: part
                    .get("stop_at_feature")
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok()),
            })
        })
        .transpose()?;
    Ok(options)
}

/// `source` as the record names it: relative to `folder` (the output's folder) with `/`
/// separators when the two share more than the root, otherwise absolute.
fn source_path(folder: &Path, source: &Path) -> Result<String, String> {
    let source = std::path::absolute(source).map_err(|err| err.to_string())?;
    Ok(relative(folder, &source).unwrap_or_else(|| source.to_string_lossy().into_owned()))
}

fn relative(folder: &Path, target: &Path) -> Option<String> {
    let from: Vec<Component<'_>> = normal(folder);
    let to: Vec<Component<'_>> = normal(target);
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    // Only a root (or a drive) in common: a relative path would name the whole machine.
    let root = from
        .iter()
        .take_while(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
        .count();
    if shared <= root {
        return None;
    }
    let mut parts: Vec<String> = vec!["..".to_owned(); from.len().saturating_sub(shared)];
    parts.extend(
        to.iter()
            .skip(shared)
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    Some(parts.join("/"))
}

/// The components of an absolute path, `.` and `..` already applied.
fn normal(path: &Path) -> Vec<Component<'_>> {
    let mut parts: Vec<Component<'_>> = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(parts.last(), Some(Component::Normal(_))) {
                    parts.pop();
                }
            }
            other => parts.push(other),
        }
    }
    parts
}

/// `time` as an RFC 3339 UTC timestamp, to the second.
pub(crate) fn rfc3339(time: SystemTime) -> String {
    let seconds = match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        Err(before) => -i64::try_from(before.duration().as_secs()).unwrap_or(i64::MAX),
    };
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days.saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

fn fetch_url(input: &Path) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(input.with_extension("onshape-source-url")).ok()?;
    let mut url = String::new();
    file.take(8193).read_to_string(&mut url).ok()?;
    if url.len() > 8192 {
        return None;
    }
    crate::onshape::DocumentUrl::parse(&url, None).ok()?;
    Some(url)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[cfg(windows)]
    #[test]
    fn source_on_another_drive_stays_absolute() {
        assert_eq!(
            source_path(Path::new(r"C:\converted"), Path::new(r"D:\cad\part.f3d")).unwrap(),
            r"D:\cad\part.f3d"
        );
    }

    #[test]
    fn a_file_over_the_input_limit_is_not_hashed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("huge.step");
        std::fs::File::create(&path)
            .unwrap()
            .set_len(dutchman_core::MAX_INPUT_BYTES + 1)
            .unwrap();
        let source = Source::read(&path);
        assert_eq!(source.sha256, None);
        assert_eq!(source.size, Some(dutchman_core::MAX_INPUT_BYTES + 1));
    }

    #[test]
    fn timestamps_are_rfc_3339_utc() {
        let at = |seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        assert_eq!(rfc3339(at(0)), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(at(951_782_400)), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339(at(1_700_000_000)), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn paths_are_relative_when_they_share_more_than_the_root() {
        let rel = |a: &str, b: &str| relative(Path::new(a), Path::new(b));
        assert_eq!(rel("/work/out", "/work/in/a.f3d").unwrap(), "../in/a.f3d");
        assert_eq!(rel("/work/out", "/work/out/a.f3d").unwrap(), "a.f3d");
        assert_eq!(rel("/work/out", "/other/a.f3d"), None);
        assert_eq!(rel("/work/out", "/work/out/x/../a.f3d").unwrap(), "a.f3d");
    }

    fn stored(options: &ConvertOptions, applied: &str) -> Value {
        let report = json!({"up_axis": {"applied": applied}});
        json!({"options": options_json(options, &report, Path::new(".")).unwrap()})
    }

    #[test]
    fn a_record_holds_what_was_done_and_what_was_asked() {
        let record = stored(&ConvertOptions::default(), "stood_up");
        assert_eq!(record["options"]["stand_up"], true);
        assert_eq!(record["options"]["stand_up_asked"], Value::Null);
        // Converting with the recorded choices stays automatic; an update keeps what was done.
        let mut options = options_from_record(&record, Path::new(".")).unwrap();
        assert_eq!(options.stand_up_choice(), None);
        assert!(keep_orientation(&mut options, &record, Path::new("a.f3d")));
        assert_eq!(options.stand_up_choice(), Some(true));
    }

    #[test]
    fn an_update_of_an_older_record_does_not_start_reading_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let record = json!({"options": {"to": "solidcraft", "stand_up": null}});
        for (name, expected) in [
            ("part.f3d", Some(false)),
            ("part.sldprt", Some(true)),
            ("part.step", None),
        ] {
            let mut options = options_from_record(&record, dir.path()).unwrap();
            keep_orientation(&mut options, &record, &dir.path().join(name));
            assert_eq!(options.stand_up_choice(), expected, "{name}");
        }
    }

    #[test]
    fn an_explicit_choice_wins_over_what_the_design_has() {
        let record = json!({"options": {"stand_up": false}});
        let mut options = ConvertOptions {
            stand_up: true,
            ..ConvertOptions::default()
        };
        assert!(!keep_orientation(&mut options, &record, Path::new("a.f3d")));
        assert_eq!(options.stand_up_choice(), Some(true));
        // An older record's bool was the choice.
        let restored = options_from_record(&record, Path::new(".")).unwrap();
        assert_eq!(restored.stand_up_choice(), Some(false));
    }

    #[test]
    fn only_a_board_an_older_record_describes_is_stood_up_again() {
        let report = json!({"ok": true, "losses": [
            {"subject": dutchman_core::BOARD_ORIENTATION, "message": "kept"},
        ]});
        let automatic = ConvertOptions::default();
        let older = json!({"options": {"to": "solidcraft", "stand_up": null}});
        assert!(board_was_stood_up(&automatic, &older, &report));
        assert!(board_was_stood_up(&automatic, &Value::Null, &report));
        for record in [
            json!({"options": {"stand_up": false}}),
            json!({"options": {"stand_up": null, "stand_up_asked": null}}),
        ] {
            assert!(
                !board_was_stood_up(&automatic, &record, &report),
                "{record}"
            );
        }
        let asked = ConvertOptions {
            no_stand_up: true,
            ..ConvertOptions::default()
        };
        assert!(!board_was_stood_up(&asked, &older, &report));
        let plain = json!({"ok": true, "losses": []});
        assert!(!board_was_stood_up(&automatic, &older, &plain));
    }

    #[test]
    fn a_new_conversion_says_when_it_stands_up_a_lying_design() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.link.json");
        let input = dir.path().join("a.f3d");
        std::fs::write(
            &path,
            r#"{"options": {"to": "solidcraft", "stand_up": null}}"#,
        )
        .unwrap();
        let converted = json!({
            "up_axis": {"applied": "stood_up", "summary": "Stood up"},
            "losses": [{"subject": "orientation", "message": "Stood up"}],
        });
        let mut report = converted.clone();
        note_newly_stood_up(&input, &path, &ConvertOptions::default(), &mut report);
        for pointer in ["/up_axis/summary", "/losses/0/message"] {
            let text = report.pointer(pointer).and_then(Value::as_str).unwrap();
            assert!(text.contains("--keep-axes --replace"), "{text}");
        }
        // Asked for, or already standing: nothing to add.
        let asked = ConvertOptions {
            stand_up: true,
            ..ConvertOptions::default()
        };
        let mut report = converted.clone();
        note_newly_stood_up(&input, &path, &asked, &mut report);
        assert_eq!(report, converted);
        std::fs::write(
            &path,
            r#"{"options": {"to": "solidcraft", "stand_up": true}}"#,
        )
        .unwrap();
        note_newly_stood_up(&input, &path, &ConvertOptions::default(), &mut report);
        assert_eq!(report, converted);
    }

    #[test]
    fn a_design_about_to_turn_is_warned_of_before_the_conversion() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("a.sc");
        let link = path_for(&output);
        let fusion = dir.path().join("a.f3d");
        let solidworks = dir.path().join("a.sldprt");
        let automatic = ConvertOptions::default();
        let warning = |input: &Path| stand_up_warning(input, &output, &automatic);
        // Nothing is there, and then something Dutchman did not make.
        assert_eq!(warning(&fusion), None);
        std::fs::write(&output, b"not a design").unwrap();
        assert_eq!(warning(&fusion), None);
        let record = |options: &Value| {
            std::fs::write(&link, json!({"options": options}).to_string()).unwrap();
        };
        let expect = |certain, lying| Some(StandUpWarning { certain, lying });
        // Kept lying by choice, and by an update of an older record.
        record(&json!({"to": "solidcraft", "stand_up": false}));
        assert_eq!(warning(&fusion), expect(false, true));
        assert_eq!(warning(&solidworks), expect(true, true));
        record(&json!({"stand_up": false, "stand_up_asked": null, "up_axis": "y"}));
        assert_eq!(warning(&fusion), expect(true, true));
        // An older record that does not say: Fusion lay, SolidWorks stood by convention.
        record(&json!({"to": "solidcraft", "stand_up": null}));
        assert_eq!(warning(&fusion), expect(false, true));
        assert_eq!(warning(&solidworks), None);
        for quiet in [
            json!({"stand_up": true}),
            json!({"to": "step", "stand_up": null}),
            json!({"stand_up": false, "stand_up_asked": null, "up_axis": "z"}),
        ] {
            record(&quiet);
            assert_eq!(warning(&fusion), None, "{quiet}");
        }
        // A format that states no up axis, a choice made, and another kind of output.
        record(&json!({"stand_up": false}));
        assert_eq!(warning(&dir.path().join("a.step")), None);
        for options in [
            ConvertOptions {
                no_stand_up: true,
                ..ConvertOptions::default()
            },
            ConvertOptions {
                stand_up: true,
                ..ConvertOptions::default()
            },
            ConvertOptions {
                to: OutputFormat::Freecad,
                ..ConvertOptions::default()
            },
        ] {
            assert_eq!(stand_up_warning(&fusion, &output, &options), None);
        }
    }

    #[test]
    fn every_warning_names_the_way_to_keep_the_design_lying() {
        for certain in [false, true] {
            for lying in [false, true] {
                let line = StandUpWarning { certain, lying }.sentence("a.sc");
                assert!(line.starts_with("a.sc "), "{line}");
                assert!(line.contains("--keep-axes"), "{line}");
                assert_eq!(line.contains("will stand up"), certain || lying, "{line}");
            }
        }
    }

    #[test]
    fn a_design_left_lying_down_is_told_how_to_stand_up() {
        let mut report = json!({
            "up_axis": {"found": "y", "applied": "kept_axes", "mode": "keep_axes",
                        "summary": "Kept the file's axes as asked (--keep-axes)"},
            "losses": [{"subject": "orientation", "message": "as asked"}],
        });
        assert_eq!(lying_down_note(&report), None);
        explain_kept_orientation(&mut report, STAND_UP_BY_CONVERTING);
        let note = lying_down_note(&report).unwrap();
        assert!(note.contains("--stand-up --replace"), "{note}");
        assert!(!note.contains("as asked"), "{note}");
        assert_eq!(report["losses"][0]["message"], note.as_str());
    }

    #[test]
    fn the_record_sits_beside_the_output() {
        assert_eq!(
            path_for(Path::new("/o/part.sc")),
            Path::new("/o/part.link.json")
        );
    }
}

#[cfg(test)]
mod layer_tests {
    #[test]
    fn layer_mapping_round_trip() {
        let folder = std::path::Path::new(".");
        let options = crate::ConvertOptions {
            layers: vec!["purpose:CourtyardTop=silkscreen-top".parse().unwrap()],
            ..Default::default()
        };
        let value = super::options_json(&options, &serde_json::json!({}), folder).unwrap();
        let restored =
            super::options_from_record(&serde_json::json!({"options": value}), folder).unwrap();
        assert_eq!(restored.layers, options.layers);
    }
}
