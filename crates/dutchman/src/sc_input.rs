//! A saved SolidCraft design as the input: the way back out. Off unless
//! [`crate::features::sc_input`] says otherwise.

use std::cell::OnceCell;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use dutchman_core::{Error, Report, Severity, Writer};
use dutchman_freecad::FreeCadWriter;
use dutchman_fusion::FusionWriter;
use dutchman_solidcraft::saved::{
    self, Finished, SavedDesign, SavedLooks, SavedParameter, SavedPart, SavedPlacement,
};
use dutchman_solidcraft::MappedHistory;
use dutchman_solidworks::SolidWorksWriter;
use serde_json::Value;

use crate::{json, ConvertOptions, OutputFormat};

mod fusion_parts;
mod solidworks_parts;

/// The largest design file read.
const MAX_INPUT: u64 = 256 << 20;

/// Whether `input` is named as a SolidCraft design.
pub(crate) fn is_design(input: &Path) -> bool {
    input
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("sc") || extension.eq_ignore_ascii_case("solidcraft")
        })
}

/// The largest number of components measured one by one.
const MAX_MEASURED_PARTS: usize = 100;

/// `--part` as the command line takes it: a number, or, while saved designs are read, the name
/// of a component.
pub fn part_arg(text: &str) -> Result<String, std::num::ParseIntError> {
    match text.parse::<usize>() {
        Err(error) if !crate::features::sc_input() => Err(error),
        _ => Ok(text.to_owned()),
    }
}

/// The number of the part `wanted` names in `input`.
pub fn part_number(input: &Path, wanted: &str) -> Result<usize, String> {
    if crate::features::sc_input() && is_design(input) {
        let bytes = bytes_of(input).map_err(|error| error.to_string())?;
        return saved::read(&bytes)
            .map_err(|error| error.to_string())?
            .part_number(wanted);
    }
    wanted
        .parse()
        .map_err(|_| "--part takes a part number for this input".to_owned())
}

fn bytes_of(input: &Path) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    std::fs::File::open(input)
        .and_then(|file| file.take(MAX_INPUT + 1).read_to_end(&mut bytes))
        .map_err(|source| Error::Io {
            path: input.to_path_buf(),
            source,
        })?;
    Ok(bytes)
}

/// What stops a conversion before the design is read.
fn refusal(options: &ConvertOptions) -> Option<&'static str> {
    match options.to {
        OutputFormat::Freecad => {}
        OutputFormat::Fusion => {
            if !crate::features::fusion_script() {
                return Some("converting a SolidCraft design to Fusion is not supported yet");
            }
        }
        OutputFormat::Solidcraft => {
            return Some(
                "this is already a SolidCraft design; choose --to freecad to convert it out of SolidCraft",
            )
        }
        OutputFormat::Fcstd => {
            return Some("converting a SolidCraft design to a FreeCAD document is not supported yet")
        }
        OutputFormat::Dxf => {
            return Some("converting a SolidCraft design to DXF is not supported yet")
        }
        OutputFormat::Solidworks => {
            if !crate::features::solidworks_macro() {
                return Some("converting a SolidCraft design to SolidWorks is not supported yet");
            }
        }
    }
    if options.verify {
        return Some("--verify is not supported yet for a SolidCraft design");
    }
    if options
        .part
        .is_some_and(|part| part.children || part.stop_at_feature.is_some())
    {
        return Some(
            "--with-children and --stop-at-feature are not supported yet for a SolidCraft design",
        );
    }
    None
}

/// A design file, and what SolidCraft has said about it, so that it is not asked twice.
struct DesignFile<'a> {
    bytes: &'a [u8],
    finished: OnceCell<Result<Finished, String>>,
    resolved: OnceCell<saved::Resolved>,
}

impl<'a> DesignFile<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            finished: OnceCell::new(),
            resolved: OnceCell::new(),
        }
    }

    /// The finished shape of the whole design.
    fn finished(&self, options: &ConvertOptions) -> Result<Finished, String> {
        self.finished
            .get_or_init(|| finished_shape(self.bytes, options))
            .clone()
    }

    /// The geometry saved with the design. A macro of the finished shape alone needs none.
    fn resolved(&self, options: &ConvertOptions) -> saved::Resolved {
        if options.import_only {
            return saved::Resolved::default();
        }
        self.resolved
            .get_or_init(|| resolved_geometry(self.bytes, options))
            .clone()
    }
}

/// The reader's note for a design with joints.
const NO_JOINTS: &str = "joints are not carried over";

/// The reader's notes for what only the FreeCAD macro carries.
const LOOKS_NOTES: [&str; 2] = [
    "appearances are not carried over",
    "materials are not carried over",
];

/// The design's looks for a FreeCAD macro, with each body measured when SolidCraft can.
fn looks_of(
    design: &SavedDesign,
    bytes: &[u8],
    options: &ConvertOptions,
    report: &mut Report,
) -> Arc<SavedLooks> {
    let mut looks = design.looks.clone();
    if looks.needs_measuring() {
        if let Ok(cli) = usable(options) {
            let timeout = Duration::from_secs(options.verify_timeout);
            if let Err(why) = saved::locate_looks(&cli, bytes, &mut looks, timeout) {
                looks = design.looks.clone();
                report.push(
                    Severity::Degraded,
                    "appearances",
                    format!("SolidCraft could not say where the colored faces are: {why}. Saved points are used instead"),
                );
            }
        }
    }
    if looks.has_colors() {
        report.push(
            Severity::Info,
            "appearances",
            "colors and opacity show when the macro runs in the FreeCAD window; run without a window, they are kept only as document properties",
        );
    }
    for note in &looks.notes {
        report.push(Severity::Degraded, "appearances", note.as_str());
    }
    Arc::new(looks)
}

/// Converts `input` and returns the `dutchman.convert/1` report.
pub(crate) fn convert(
    input: &Path,
    output: &Path,
    options: &ConvertOptions,
    replace: bool,
) -> Value {
    let failed = |message: &str| json::failure(json::CONVERT, json::input(input), message);
    if let Some(message) = refusal(options) {
        return failed(message);
    }
    if let Err(message) = crate::check_output_is_not_input(input, output) {
        return failed(&message);
    }
    dutchman_core::activity::record(&dutchman_core::activity::Event::Read { path: input });
    let mut report = match written(input, output, options, replace) {
        Ok((path, report)) => crate::convert_success(input, &path, &report),
        Err(err) => json::error(json::CONVERT, json::input(input), &err),
    };
    json::conversion_choices(&mut report, input, options);
    report
}

fn written(
    input: &Path,
    output: &Path,
    options: &ConvertOptions,
    replace: bool,
) -> Result<(std::path::PathBuf, Report), Error> {
    let io = |path: &Path| {
        let path = path.to_path_buf();
        move |source| Error::Io { path, source }
    };
    if !output
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case(options.to.extension()))
    {
        return Err(Error::WrongOutputExtension {
            path: output.to_path_buf(),
            expected: options.to.extension(),
        });
    }
    if !replace && output.exists() {
        return Err(Error::OutputExists {
            path: output.to_path_buf(),
        });
    }
    let bytes = bytes_of(input)?;
    let design = saved::read(&bytes)?;
    let file = DesignFile::new(&bytes);
    let mut report = Report::default();
    // The FreeCAD macro of the whole design joins its components itself.
    let joins = options.to == OutputFormat::Freecad
        && !options.import_only
        && options.part.is_none()
        && !design.parts.is_empty()
        && !design.assembly.is_empty();
    for note in &design.notes {
        if (joins && note == NO_JOINTS)
            || (options.to == OutputFormat::Freecad && LOOKS_NOTES.contains(&note.as_str()))
        {
            continue;
        }
        report.push(Severity::Degraded, "design", note.as_str());
    }
    let looks = (options.to == OutputFormat::Freecad)
        .then(|| looks_of(&design, &bytes, options, &mut report));
    let in_place = matches!(design.parts.as_slice(), [only] if only.stands_in_place());
    let script = if let Some(selection) = options.part {
        let part = selection
            .number
            .checked_sub(1)
            .and_then(|index| design.parts.get(index))
            .ok_or_else(|| Error::Assembly(design.no_part(&selection.number.to_string())))?;
        one_part(part, &file, options, looks.as_ref(), &mut report)?
    } else if options.to == OutputFormat::Fusion && !one_fusion_history(&design, &bytes) {
        if options.import_only {
            // Geometry only: the whole finished shape, as it is.
            whole(&design, &file, options, looks.as_ref(), &mut report)?
        } else {
            Written {
                script: fusion_parts::every_part(&design, &file, options, &mut report)?,
                companions: Vec::new(),
            }
        }
    } else if options.to == OutputFormat::Solidworks
        && !options.import_only
        && solidworks_parts::needed(&design)
    {
        solidworks_parts::every_part(&design, &file, options, &mut report)?
    } else if !joins && (in_place || design.parts.is_empty()) {
        whole(&design, &file, options, looks.as_ref(), &mut report)?
    } else if options.to == OutputFormat::Freecad {
        // Every component apart, also a single one in place that joints hold to the design.
        Written {
            script: every_part(&design, &file, options, looks.as_ref(), &mut report)?,
            companions: Vec::new(),
        }
    } else if design.parts.len() == 1 {
        // One component that stands elsewhere: its history says why it comes in whole.
        whole(&design, &file, options, looks.as_ref(), &mut report)?
    } else {
        return Err(Error::Assembly(
            "assemblies are not supported yet in this output; choose one part with --part, or convert to FreeCAD instead"
                .to_owned(),
        ));
    };
    dutchman_core::write_companions(output, script.companions)?;
    let script = script.script;
    dutchman_core::safe_output::set_retire(crate::retire_to_trash);
    let path =
        dutchman_core::safe_output::write_new(output, &script, replace).map_err(io(output))?;
    Ok((path, report))
}

fn without_finished(report: &mut Report, why: &str) {
    report.push(
        Severity::Degraded,
        "finished shape",
        format!("{why}. Without it, steps that cannot be rebuilt cannot come in as the finished shape, and nothing that is rebuilt is compared with it"),
    );
}

/// The script of one history, and the files that go beside it.
struct Written {
    script: Vec<u8>,
    companions: Vec<(String, Vec<u8>)>,
}

/// Whether a Fusion script holds the design as one history built in the design itself: its
/// steps are in one component, which stands once, unmoved, and in no other component. Any
/// other design gets a component of its own for each history, placed where it stands.
fn one_fusion_history(design: &SavedDesign, bytes: &[u8]) -> bool {
    match design.parts.as_slice() {
        [] => true,
        [only] => {
            only.stands_in_place()
                && !saved::tree(bytes, &[only.component])
                    .is_ok_and(|tree| tree.components.len() > 1)
        }
        _ => false,
    }
}

/// One history, written for the target the conversion asks for.
fn one_history(
    name: &str,
    mut mapping: MappedHistory,
    parameters: &[SavedParameter],
    finished: Option<&Finished>,
    file: &DesignFile<'_>,
    options: &ConvertOptions,
    report: &mut Report,
) -> Result<Written, Error> {
    let mut script = Vec::new();
    let mut companions = Vec::new();
    if options.to == OutputFormat::Solidworks {
        if options.import_only {
            report.mark_history_not_asked();
            mapping.features = Err("geometry only was requested".to_owned());
        }
        let writer = SolidWorksWriter::new();
        writer.write_history(name, &mapping, parameters, finished, &mut script, report)?;
        companions = writer.companion_files(&script)?;
    } else if options.to == OutputFormat::Fusion {
        FusionWriter::new()
            .import_only(options.import_only)
            .write_history(name, &mapping, parameters, finished, &mut script, report)?;
    } else {
        FreeCadWriter::new()
            .import_only(options.import_only)
            .resolved(file.resolved(options))
            .write_history(name, &mapping, parameters, finished, &mut script, report)?;
    }
    Ok(Written { script, companions })
}

/// The whole design as one history.
fn whole(
    design: &SavedDesign,
    file: &DesignFile<'_>,
    options: &ConvertOptions,
    looks: Option<&Arc<SavedLooks>>,
    report: &mut Report,
) -> Result<Written, Error> {
    let (mapping, parameters) = design
        .history()
        .ok_or_else(|| Error::Decode("this design has no features to convert".to_owned()))?;
    let finished = file
        .finished(options)
        .map_err(|why| without_finished(report, &why))
        .ok();
    let mut written = one_history(
        &design.name,
        mapping,
        &parameters,
        finished.as_ref(),
        file,
        options,
        report,
    )?;
    if let Some(looks) = looks {
        let places: Vec<(u64, usize, &SavedPlacement)> = design
            .parts
            .iter()
            .flat_map(|part| {
                part.placements
                    .iter()
                    .enumerate()
                    .map(|(index, placement)| (part.component, index, placement))
            })
            .collect();
        // A single component keeps its name; several come in as one shape.
        let component = match design.parts.as_slice() {
            [only] if only.component != 0 => Some(only.name.as_str()),
            _ => None,
        };
        FreeCadWriter::new().looks(Arc::clone(looks)).append_looks(
            &mut written.script,
            &places,
            true,
            component,
        )?;
    }
    Ok(written)
}

/// One component in its own coordinates, as `--part` asks.
fn one_part(
    part: &SavedPart,
    file: &DesignFile<'_>,
    options: &ConvertOptions,
    looks: Option<&Arc<SavedLooks>>,
    report: &mut Report,
) -> Result<Written, Error> {
    let finished = part_shape(file.bytes, part, options)
        .map_err(|why| without_finished(report, &why))
        .ok();
    let mut written = one_history(
        &part.name,
        part.mapping.clone(),
        &part.parameters,
        finished.as_ref(),
        file,
        options,
        report,
    )?;
    if let Some(looks) = looks {
        // The part is built in its own coordinates, and shows as its first place does.
        let places: Vec<(u64, usize, &SavedPlacement)> = part
            .placements
            .first()
            .map(|placement| (part.component, 0, placement))
            .into_iter()
            .collect();
        let component = (part.component != 0).then_some(part.name.as_str());
        FreeCadWriter::new().looks(Arc::clone(looks)).append_looks(
            &mut written.script,
            &places,
            false,
            component,
        )?;
    }
    Ok(written)
}

/// Whether a part has nothing but sketches, so there is no shape of it to build.
fn only_sketches(part: &SavedPart) -> bool {
    part.mapping.features.as_ref().is_ok_and(|rows| {
        rows.iter()
            .all(|row| row.get("type").and_then(Value::as_str) == Some("sketch"))
    })
}

/// The finished shape of the design and of each placed part, when the parts add up to it.
fn measured_parts(
    parts: &[&SavedPart],
    file: &DesignFile<'_>,
    options: &ConvertOptions,
) -> Result<(Finished, Vec<Option<Finished>>), String> {
    let whole = file.finished(options)?;
    if parts.len() > MAX_MEASURED_PARTS {
        return Err("more than 100 components are not measured one by one yet".to_owned());
    }
    let shapes = parts
        .iter()
        .map(|part| {
            if part.placements.is_empty() {
                Ok(None)
            } else {
                part_shape(file.bytes, part, options).map(Some)
            }
        })
        .collect::<Result<Vec<Option<Finished>>, String>>()?;
    let placed: Vec<(&Finished, usize)> = shapes
        .iter()
        .zip(parts)
        .filter_map(|(shape, part)| Some((shape.as_ref()?, part.placements.len())))
        .collect();
    if !saved::parts_add_up(&whole, &placed) {
        return Err("the components do not add up to the finished shape".to_owned());
    }
    Ok((whole, shapes))
}

/// Every component, each placed where the design has it. When a component cannot be shown to
/// be what the design holds, the whole finished shape comes in instead.
fn every_part(
    design: &SavedDesign,
    file: &DesignFile<'_>,
    options: &ConvertOptions,
    looks: Option<&Arc<SavedLooks>>,
    report: &mut Report,
) -> Result<Vec<u8>, Error> {
    let parts: Vec<&SavedPart> = design
        .parts
        .iter()
        .filter(|part| !only_sketches(part))
        .collect();
    if parts.len() < design.parts.len() {
        report.push(
            Severity::Degraded,
            "design",
            "components that hold only sketches are not carried over; convert one with --part",
        );
    }
    if parts.is_empty() {
        not_joined(design, options, report);
        return whole(design, file, options, looks, report).map(|written| written.script);
    }
    let measured = measured_parts(&parts, file, options).map(|(_, shapes)| shapes);
    let (shapes, unmeasured) = match measured {
        Ok(shapes) => (shapes, None),
        Err(why) => (vec![None; parts.len()], Some(why)),
    };
    let pairs: Vec<(&SavedPart, Option<&Finished>)> = parts
        .iter()
        .zip(&shapes)
        .map(|(part, shape)| (*part, shape.as_ref()))
        .collect();
    let mut writer = FreeCadWriter::new()
        .import_only(options.import_only)
        .resolved(file.resolved(options));
    if let Some(looks) = looks {
        writer = writer.looks(Arc::clone(looks));
    }
    // Without a finished shape of the design, the components stand only when every step of
    // each one is rebuilt. With it, each has to be measured, or the whole shape comes in.
    let has_cli = dutchman_solidcraft::usable_cli(&options.verification()).is_ok();
    if unmeasured.is_none() || !has_cli {
        let mut script = Vec::new();
        let mut own = Report::default();
        let mut assembly = design.assembly.clone();
        if !assembly.joints.is_empty() && !options.import_only {
            let asked = dutchman_solidcraft::usable_cli(&options.verification())
                .map_err(|why| why.to_string())
                .and_then(|cli| {
                    let timeout = Duration::from_secs(options.verify_timeout);
                    saved::joint_frames(&cli, file.bytes, timeout, &mut assembly)
                });
            if let Err(why) = asked {
                own.push(
                    Severity::Degraded,
                    "joints",
                    format!("SolidCraft could not say where the joints stand: {why}"),
                );
            }
        }
        match writer.write_assembly(&design.name, &assembly, &pairs, &mut script, &mut own) {
            Ok(()) => {
                if let Some(why) = unmeasured {
                    without_finished(report, &why);
                }
                if let Some(outcome) = own.outcome().cloned() {
                    if options.import_only {
                        report.mark_history_not_asked();
                    }
                    report.append(own);
                    report.set_outcome(outcome);
                }
                return Ok(script);
            }
            Err(error) if !has_cli => return Err(error),
            Err(error) => {
                report.push(Severity::Degraded, "components", error.to_string());
            }
        }
    } else if let Some(why) = unmeasured {
        report.push(
            Severity::Degraded,
            "components",
            format!("{why}, so the design comes in as one finished shape"),
        );
    }
    not_joined(design, options, report);
    whole(design, file, options, looks, report).map(|written| written.script)
}

/// The geometry saved with the design, worked out again by SolidCraft when the file lacks it.
fn resolved_geometry(design: &[u8], options: &ConvertOptions) -> saved::Resolved {
    match usable(options) {
        Ok(cli) => saved::resolved_with(&cli, design, Duration::from_secs(options.verify_timeout)),
        Err(_) => saved::resolved(design),
    }
}

/// Says that the joints are lost when the design comes in as one history.
fn not_joined(design: &SavedDesign, options: &ConvertOptions, report: &mut Report) {
    if !options.import_only && !design.assembly.is_empty() {
        report.push(Severity::Degraded, "design", NO_JOINTS);
    }
}

fn usable(options: &ConvertOptions) -> Result<std::path::PathBuf, String> {
    dutchman_solidcraft::usable_cli(&options.verification())
        .map_err(|why| format!("no finished shape: {why}"))
}

fn finished_shape(design: &[u8], options: &ConvertOptions) -> Result<Finished, String> {
    saved::finished(
        &usable(options)?,
        design,
        Duration::from_secs(options.verify_timeout),
    )
    .map_err(|why| format!("SolidCraft could not export the finished shape: {why}"))
}

fn part_shape(
    design: &[u8],
    part: &SavedPart,
    options: &ConvertOptions,
) -> Result<Finished, String> {
    saved::finished_part(
        &usable(options)?,
        design,
        part.component,
        Duration::from_secs(options.verify_timeout),
    )
    .map_err(|why| {
        format!(
            "SolidCraft could not build component {:?} alone: {why}",
            part.name
        )
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dutchman_core::PartSearch;

    use super::*;
    use crate::features::{with_fusion_script, with_sc_input, with_solidworks_macro};

    #[test]
    fn several_components_make_one_fusion_script() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("pair.sc");
        // Without a SolidCraft command line, the components are built with nothing to compare.
        let design = br#"{"format": "solidcraft/98", "name": "Pair", "features": [
            {"id": 1, "name": "A", "type": "sphere", "center": [0, 0, 0], "radius": "5 mm"},
            {"id": 2, "name": "B", "type": "sphere", "component": 3, "center": [0, 0, 0],
             "radius": "2 mm"}],
            "components": [{"id": 3, "name": "Knob", "parent": 0}]}"#;
        std::fs::write(&input, design).unwrap();
        let output = dir.path().join("pair.py");
        with_sc_input(true, || {
            with_fusion_script(true, || {
                let report = crate::convert_options_with_observer(
                    &input,
                    &output,
                    &options(OutputFormat::Fusion),
                    false,
                    &PartSearch::default(),
                    &|_| {},
                    None,
                );
                assert_eq!(report["ok"], true, "{report}");
            });
        });
        let script = std::fs::read_to_string(&output).unwrap();
        assert!(script.contains("run_assembly(context, DESIGN"));
        assert!(script.contains("Knob"));
    }

    #[test]
    fn part_of_a_design_converts_to_fusion() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("pair.sc");
        let design = br#"{"format": "solidcraft/98", "name": "Pair", "features": [
            {"id": 1, "name": "Ball", "type": "sphere", "center": [0, 0, 0], "radius": "5 mm"},
            {"id": 2, "name": "Bead", "type": "sphere", "component": 3, "center": [0, 0, 0],
             "radius": "2 mm"}],
            "components": [{"id": 3, "name": "Knob", "parent": 0}]}"#;
        std::fs::write(&input, design).unwrap();
        let output = dir.path().join("knob.py");
        with_sc_input(true, || {
            with_fusion_script(true, || {
                let number = part_number(&input, "Knob").unwrap();
                let options = ConvertOptions {
                    part: Some(dutchman_core::PartSelection {
                        number,
                        children: false,
                        stop_at_feature: None,
                    }),
                    ..options(OutputFormat::Fusion)
                };
                let report = crate::convert_options_with_observer(
                    &input,
                    &output,
                    &options,
                    false,
                    &PartSearch::default(),
                    &|_| {},
                    None,
                );
                assert_eq!(report["ok"], true, "{report}");
            });
        });
        let script = std::fs::read_to_string(&output).unwrap();
        assert!(script.contains("Bead") && !script.contains("Ball"));
    }

    #[test]
    fn fusion_components_are_used_only_where_one_history_does_not_hold() {
        const HERE: &str = "[[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]]";
        const MOVED: &str = "[[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,5,0,1]]";
        let dir = tempfile::tempdir().unwrap();
        // The components and occurrences of a design whose one ball is in component 3, or in
        // the design itself.
        let script = |name: &str, component: u64, occurrences: &str| {
            let design = format!(
                r#"{{"format": "solidcraft/98", "name": "One", "features": [
                {{"id": 1, "name": "Ball", "type": "sphere", "component": {component},
                  "center": [0, 0, 0], "radius": "5 mm"}}],
                "components": [{{"id": 2, "name": "Holder", "parent": 0}},
                               {{"id": 3, "name": "Knob", "parent": 0}}],
                "occurrences": [{occurrences}]}}"#
            );
            let input = dir.path().join(format!("{name}.sc"));
            std::fs::write(&input, design).unwrap();
            let output = dir.path().join(format!("{name}.py"));
            with_sc_input(true, || {
                with_fusion_script(true, || {
                    let report = run(&input, &output, OutputFormat::Fusion);
                    assert_eq!(report["ok"], true, "{report}");
                });
            });
            std::fs::read_to_string(&output).unwrap()
        };
        let place = |id: u64, component: u64, parent: u64, transform: &str| {
            format!(
                r#"{{"id": {id}, "component": {component}, "parent": {parent},
                "name": "o{id}", "transform": {transform}}}"#
            )
        };
        let assembled = |script: String| script.contains("run_assembly(context, DESIGN");

        assert!(!assembled(script("root", 0, "")));
        assert!(!assembled(script("direct", 3, &place(1, 3, 0, HERE))));
        assert!(assembled(script("moved", 3, &place(1, 3, 0, MOVED))));
        let twice = [place(1, 3, 0, HERE), place(2, 3, 0, MOVED)].join(",");
        assert!(assembled(script("twice", 3, &twice)));
        let nested = [place(1, 2, 0, HERE), place(2, 3, 2, HERE)].join(",");
        assert!(assembled(script("nested", 3, &nested)));
    }

    fn options(to: OutputFormat) -> ConvertOptions {
        ConvertOptions {
            to,
            no_verify: true,
            ..ConvertOptions::default()
        }
    }

    fn run(input: &Path, output: &Path, to: OutputFormat) -> Value {
        crate::convert_options_with_observer(
            input,
            output,
            &options(to),
            false,
            &PartSearch::default(),
            &|_| {},
            None,
        )
    }

    #[test]
    fn designs_are_told_by_either_extension() {
        for name in ["a.sc", "a.SC", "a.solidcraft"] {
            assert!(is_design(Path::new(name)), "{name}");
        }
        assert!(!is_design(Path::new("a.step")));
    }

    #[test]
    fn a_design_converts_only_with_the_setting_on() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("block.sc");
        let design = br#"{"format": "solidcraft/98", "name": "Block", "features": [
            {"id": 1, "name": "Ball", "type": "sphere", "center": [0, 0, 0], "radius": "5 mm"}]}"#;
        std::fs::write(&input, design).unwrap();
        let output = dir.path().join("block.FCMacro");

        with_sc_input(false, || {
            assert_eq!(run(&input, &output, OutputFormat::Freecad)["ok"], false);
        });
        assert!(!output.exists());

        with_sc_input(true, || {
            let refused = run(
                &input,
                &dir.path().join("copy.sc"),
                OutputFormat::Solidcraft,
            );
            assert!(refused["error"]["message"]
                .as_str()
                .unwrap()
                .contains("already a SolidCraft design"));
            let report = run(&input, &output, OutputFormat::Freecad);
            assert_eq!(report["output"]["format"], dutchman_freecad::FORMAT);
        });
        assert!(std::fs::read_to_string(&output).unwrap().contains("Ball"));

        let script = dir.path().join("block.py");
        let to_fusion = || run(&input, &script, OutputFormat::Fusion);
        with_sc_input(true, || {
            assert_eq!(with_fusion_script(false, to_fusion)["ok"], false);
            assert!(!script.exists());
            let report = with_fusion_script(true, to_fusion);
            assert_eq!(report["output"]["format"], dutchman_fusion::FORMAT);
        });
        assert!(std::fs::read_to_string(&script).unwrap().contains("Ball"));

        let macro_file = dir.path().join("block.swb");
        let to_solidworks = || run(&input, &macro_file, OutputFormat::Solidworks);
        with_sc_input(true, || {
            assert_eq!(with_solidworks_macro(false, to_solidworks)["ok"], false);
            assert!(!macro_file.exists());
            let report = with_solidworks_macro(true, to_solidworks);
            assert_eq!(report["output"]["format"], dutchman_solidworks::FORMAT);
        });
        assert!(std::fs::read_to_string(&macro_file)
            .unwrap()
            .contains("Ball"));
    }

    #[test]
    fn a_design_with_components_is_one_solidworks_macro() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("pair.sc");
        let design = br#"{"format": "solidcraft/98", "name": "Pair", "features": [
            {"id": 1, "name": "A", "type": "sphere", "center": [0, 0, 0], "radius": "5 mm"},
            {"id": 2, "name": "B", "type": "sphere", "component": 3, "center": [0, 0, 0],
             "radius": "2 mm"}],
            "components": [{"id": 3, "name": "Knob", "parent": 0}],
            "occurrences": [{"id": 1, "component": 3, "parent": 0, "name": "Knob:1"}]}"#;
        std::fs::write(&input, design).unwrap();
        let macro_file = dir.path().join("pair.swb");
        with_sc_input(true, || {
            let report =
                with_solidworks_macro(true, || run(&input, &macro_file, OutputFormat::Solidworks));
            assert_eq!(report["output"]["format"], dutchman_solidworks::FORMAT);
        });
        let script = std::fs::read_to_string(&macro_file).unwrap();
        assert!(script.contains("Sub BuildAssembly()"), "{script}");
    }

    #[test]
    fn part_takes_a_name_or_a_number_of_a_design() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("pair.sc");
        let design = br#"{"format": "solidcraft/98", "name": "Pair", "features": [
            {"id": 1, "name": "A", "type": "sphere", "center": [0, 0, 0], "radius": "5 mm"},
            {"id": 2, "name": "B", "type": "sphere", "component": 3, "center": [0, 0, 0],
             "radius": "2 mm"}],
            "components": [{"id": 3, "name": "Knob", "parent": 0}]}"#;
        std::fs::write(&input, design).unwrap();
        with_sc_input(false, || {
            assert!(part_arg("Knob").is_err());
            assert!(part_number(&input, "Knob").is_err());
        });
        with_sc_input(true, || {
            assert_eq!(part_number(&input, "Knob"), Ok(2));
            assert_eq!(part_number(&input, "1"), Ok(1));
            let missing = part_number(&input, "Lid").unwrap_err();
            assert!(missing.contains("there is no part Lid: this design has 2 parts"));
        });
    }
}
