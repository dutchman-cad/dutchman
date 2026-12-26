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
fn options_json(options: &ConvertOptions, _report: &Value, folder: &Path) -> Result<Value, String> {
    // Exhaustive on purpose: every new option needs a link-record decision here.
    let ConvertOptions {
        to,
        preset,
        import_only: _,    // Recorded in the effective history choice below.
        no_sketches: _,    // Recorded in the effective sketches choice below.
        no_joints: _,      // Recorded in the effective joints choice below.
        part_positions: _, // Recorded through effective_part_positions, including the alias.
        stored_placements: _,
        stand_up: _, // Recorded through stand_up_choice, including keep-axes.
        no_stand_up: _,
        solidcraft_version: _, // Record the resolved target, even when it was automatic.
        part,
        project,
        search,
        layers,
        file_layers: _, // write_for_report folds this input's choices into layers first.
        copper,
        board_bodies,
        board_mask,
        board_variant,
        models_dir,
        no_memory_check,
        board_bodies_explicit: _, // Desktop settings provenance, not a conversion choice.
        threads: _,               // Worker scheduling is chosen for the current machine.
        diagnostics_threads: _,   // Current front-end concurrency, not design intent.
        telemetry_entry: _,       // Attribution and diagnostics belong to the current run.
        telemetry_fusion_inputs: _,
        diagnostics: _,
        diagnostics_default: _,
        diagnostics_salt: _,
        solidcraft: _, // Verification uses the current app/Sync context and installed CLI.
        no_verify: _,
        verify: _,
        verify_timeout: _,
        freecad_timeout: _,
        write_replay: _,   // Optional sidecar, not part of the written design.
        no_link_record: _, // A conversion without a record cannot be synchronized.
        replace: _,        // Sync stages and publishes the existing output itself.
        no_clobber: _,
    } = options;
    let choices = options.choices();
    let target = options
        .solidcraft_version
        .unwrap_or_else(|| {
            dutchman_solidcraft::SolidCraftVersion::detected(&options.verification())
        })
        .to_string();
    let project = project
        .as_deref()
        .map(|path| source_path(folder, path))
        .transpose()?;
    let search = search
        .iter()
        .map(|path| source_path(folder, path))
        .collect::<Result<Vec<_>, _>>()?;
    let mut recorded = json!({
        "to": match to {
            OutputFormat::Solidcraft => "solidcraft",
            OutputFormat::Freecad => "freecad",
            OutputFormat::Fcstd => "fcstd",
            OutputFormat::Dxf => "dxf",
            OutputFormat::Solidworks => "solidworks",
        },
        "preset": preset.name(),
        "history": choices.history,
        "sketches": choices.sketches,
        "joints": choices.joints,
        "part_positions": options.effective_part_positions().name(),
        "stand_up": options.stand_up_choice(),
        "solidcraft_version": target,
        "part": part.map(|part| json!({
            "number": part.number,
            "children": part.children,
            "stop_at_feature": part.stop_at_feature,
        })),
        "project": project,
        "search": search,
        "layers": layers,
    });
    let defaults = ConvertOptions::default();
    if let Some(fields) = recorded.as_object_mut() {
        // Leave default conversions byte for byte as before, including other formats.
        if *copper != defaults.copper {
            fields.insert("copper".to_owned(), json!(copper.name()));
        }
        if *board_bodies != defaults.board_bodies {
            fields.insert("board_bodies".to_owned(), json!(board_bodies.name()));
        }
        if *board_mask != defaults.board_mask {
            fields.insert("board_mask".to_owned(), json!(board_mask.name()));
        }
        if let Some(variant) = board_variant {
            fields.insert("board_variant".to_owned(), json!(variant));
        }
        if let Some(path) = models_dir {
            fields.insert("models_dir".to_owned(), json!(source_path(folder, path)?));
        }
        if *no_memory_check {
            fields.insert("no_memory_check".to_owned(), json!(true));
        }
    }
    Ok(recorded)
}

/// Missing choices keep the older behavior; present choices must be understood, including
/// their JSON type, rather than silently changing the design on a later conversion.
fn recorded_text<'a>(recorded: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    recorded
        .get(key)
        .map(|value| value.as_str().ok_or_else(|| unreadable_option(key, value)))
        .transpose()
}

fn unreadable_option(key: &str, value: &Value) -> String {
    format!("Cannot read options.{key} value {value} in the link record; convert the source file again to recreate the link record")
}

fn recorded_choice<T: std::str::FromStr>(recorded: &Value, key: &str) -> Result<Option<T>, String> {
    recorded_text(recorded, key)?
        .map(|name| {
            name.parse()
                .map_err(|_| unreadable_option(key, &json!(name)))
        })
        .transpose()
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
    if let Some(copper) = recorded_choice(recorded, "copper")? {
        options.copper = copper;
    }
    if let Some(bodies) = recorded_choice(recorded, "board_bodies")? {
        options.board_bodies = bodies;
    }
    if let Some(mask) = recorded_choice(recorded, "board_mask")? {
        options.board_mask = mask;
    }
    options.board_variant = recorded_text(recorded, "board_variant")?.map(str::to_owned);
    if let Some(value) = recorded.get("no_memory_check") {
        options.no_memory_check = value
            .as_bool()
            .ok_or_else(|| unreadable_option("no_memory_check", value))?;
    }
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
    match flag("stand_up") {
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
    options.models_dir = recorded_text(recorded, "models_dir")?.map(folder_path);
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

    fn legacy_options() -> Value {
        json!({
            "to": "solidcraft", "preset": "standard",
            "history": true, "sketches": true, "joints": true,
            "part_positions": "smart", "stand_up": null,
            "solidcraft_version": "0.44.1", "part": null,
            "project": null, "search": [], "layers": [],
        })
    }

    fn board_round_trip(options: &ConvertOptions, folder: &Path) -> (Value, ConvertOptions) {
        let value = options_json(options, &json!({}), folder).unwrap();
        let restored = options_from_record(&json!({"options": value}), folder).unwrap();
        (value, restored)
    }

    #[test]
    fn board_options_defaults_leave_the_serialized_options_unchanged() {
        let options = ConvertOptions {
            solidcraft_version: Some("0.44.1".parse().unwrap()),
            ..Default::default()
        };
        let (value, _) = board_round_trip(&options, Path::new("."));
        assert_eq!(
            serde_json::to_vec(&value).unwrap(),
            serde_json::to_vec(&legacy_options()).unwrap()
        );
    }

    #[test]
    fn board_options_missing_in_older_records_restore_defaults() {
        let options =
            options_from_record(&json!({"options": legacy_options()}), Path::new(".")).unwrap();
        let defaults = ConvertOptions::default();
        assert_eq!(options.copper, defaults.copper);
        assert_eq!(options.board_bodies, defaults.board_bodies);
        assert_eq!(options.board_mask, defaults.board_mask);
        assert_eq!(options.board_variant, defaults.board_variant);
        assert_eq!(options.models_dir, defaults.models_dir);
        assert_eq!(options.no_memory_check, defaults.no_memory_check);
    }

    #[test]
    fn board_options_copper_round_trip() {
        let options = ConvertOptions {
            copper: dutchman_core::CopperLayers::All,
            solidcraft_version: Some("0.44.1".parse().unwrap()),
            ..Default::default()
        };
        let (mut value, restored) = board_round_trip(&options, Path::new("."));
        assert_eq!(
            value.as_object_mut().unwrap().remove("copper"),
            Some(json!("all"))
        );
        assert_eq!(value, legacy_options());
        assert_eq!(restored.copper, options.copper);
    }

    #[test]
    fn board_options_bodies_round_trip() {
        for bodies in [
            dutchman_core::BoardBodies::Standard,
            dutchman_core::BoardBodies::None,
        ] {
            let options = ConvertOptions {
                board_bodies: bodies,
                solidcraft_version: Some("0.44.1".parse().unwrap()),
                ..Default::default()
            };
            let (mut value, restored) = board_round_trip(&options, Path::new("."));
            assert_eq!(
                value.as_object_mut().unwrap().remove("board_bodies"),
                Some(json!(bodies.name()))
            );
            assert_eq!(value, legacy_options());
            assert_eq!(restored.board_bodies, bodies);
        }
    }

    #[test]
    fn board_options_mask_round_trip() {
        let options = ConvertOptions {
            board_mask: dutchman_core::BoardMask::Flat,
            solidcraft_version: Some("0.44.1".parse().unwrap()),
            ..Default::default()
        };
        let (mut value, restored) = board_round_trip(&options, Path::new("."));
        assert_eq!(
            value.as_object_mut().unwrap().remove("board_mask"),
            Some(json!("flat"))
        );
        assert_eq!(value, legacy_options());
        assert_eq!(restored.board_mask, options.board_mask);
    }

    #[test]
    fn board_options_variant_round_trip() {
        let options = ConvertOptions {
            board_variant: Some("Assembly B".to_owned()),
            solidcraft_version: Some("0.44.1".parse().unwrap()),
            ..Default::default()
        };
        let (mut value, restored) = board_round_trip(&options, Path::new("."));
        assert_eq!(
            value.as_object_mut().unwrap().remove("board_variant"),
            Some(json!("Assembly B"))
        );
        assert_eq!(value, legacy_options());
        assert_eq!(restored.board_variant, options.board_variant);
    }

    #[test]
    fn board_options_models_directory_round_trip_and_relocation() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("out");
        let options = ConvertOptions {
            models_dir: Some(dir.path().join("models")),
            solidcraft_version: Some("0.44.1".parse().unwrap()),
            ..Default::default()
        };
        let (mut value, restored) = board_round_trip(&options, &folder);
        assert_eq!(value["models_dir"], "../models");
        assert_eq!(
            normal(restored.models_dir.as_deref().unwrap()),
            normal(options.models_dir.as_deref().unwrap())
        );
        let moved = dir.path().join("moved/out");
        let relocated = options_from_record(&json!({"options": value}), &moved).unwrap();
        assert_eq!(
            normal(relocated.models_dir.as_deref().unwrap()),
            normal(&dir.path().join("moved/models"))
        );
        value.as_object_mut().unwrap().remove("models_dir");
        assert_eq!(value, legacy_options());
    }

    #[test]
    fn board_options_models_directory_can_stay_absolute() {
        let folder = std::path::absolute(".").unwrap();
        // A different top-level folder shares only the root (and a drive on Windows).
        let root = folder.ancestors().last().unwrap();
        let models = root.join("board-models");
        let options = ConvertOptions {
            models_dir: Some(models.clone()),
            solidcraft_version: Some("0.44.1".parse().unwrap()),
            ..Default::default()
        };
        let (value, restored) = board_round_trip(&options, &folder);
        assert_eq!(value["models_dir"], json!(models));
        assert_eq!(restored.models_dir, options.models_dir);
    }

    #[test]
    fn board_options_reject_unknown_choices_and_wrong_types_with_recovery_advice() {
        for field in [
            "copper",
            "board_bodies",
            "board_mask",
            "board_variant",
            "models_dir",
            "no_memory_check",
        ] {
            let mut values = vec![Value::Null, json!(17), json!([]), json!({}), json!(false)];
            if matches!(
                field,
                "copper" | "board_bodies" | "board_mask" | "no_memory_check"
            ) {
                values.push(json!("future-choice"));
            }
            for value in values {
                if field == "no_memory_check" && value.is_boolean() {
                    continue;
                }
                let record = json!({"options": {field: value}});
                let error = options_from_record(&record, Path::new(".")).unwrap_err();
                assert!(error.contains(&format!("options.{field}")), "{error}");
                assert!(error.contains("convert the source file again"), "{error}");
            }
        }
    }

    #[test]
    fn board_options_memory_policy_round_trip() {
        let options = ConvertOptions {
            no_memory_check: true,
            solidcraft_version: Some("0.44.1".parse().unwrap()),
            ..Default::default()
        };
        let (mut value, restored) = board_round_trip(&options, Path::new("."));
        assert_eq!(
            value.as_object_mut().unwrap().remove("no_memory_check"),
            Some(json!(true))
        );
        assert_eq!(value, legacy_options());
        assert!(restored.no_memory_check);
    }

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
