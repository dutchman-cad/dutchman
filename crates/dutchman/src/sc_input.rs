//! A saved SolidCraft design as the input: the way back out. Off unless
//! [`crate::features::sc_input`] says otherwise.

use std::io::Read;
use std::path::Path;
use std::time::Duration;

use dutchman_core::{Error, Report, Severity};
use dutchman_freecad::FreeCadWriter;
use dutchman_solidcraft::saved::{self, Finished, SavedDesign, SavedPart};
use serde_json::Value;

use crate::{json, ConvertOptions, OutputFormat};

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
            return Some("converting a SolidCraft design to SolidWorks is not supported yet")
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
        .is_some_and(|extension| extension.eq_ignore_ascii_case("FCMacro"))
    {
        return Err(Error::WrongOutputExtension {
            path: output.to_path_buf(),
            expected: "FCMacro",
        });
    }
    if !replace && output.exists() {
        return Err(Error::OutputExists {
            path: output.to_path_buf(),
        });
    }
    let bytes = bytes_of(input)?;
    let design = saved::read(&bytes)?;
    let mut report = Report::default();
    for note in &design.notes {
        report.push(Severity::Degraded, "design", note.as_str());
    }
    let writer = FreeCadWriter::new().import_only(options.import_only);
    let in_place = matches!(design.parts.as_slice(), [only] if only.stands_in_place());
    let script = if let Some(selection) = options.part {
        let part = selection
            .number
            .checked_sub(1)
            .and_then(|index| design.parts.get(index))
            .ok_or_else(|| Error::Assembly(design.no_part(&selection.number.to_string())))?;
        one_part(&writer, part, &bytes, options, &mut report)?
    } else if in_place || design.parts.is_empty() {
        whole(&writer, &design, &bytes, options, &mut report)?
    } else if options.to == OutputFormat::Freecad {
        every_part(&writer, &design, &bytes, options, &mut report)?
    } else {
        return Err(Error::Assembly(
            "assemblies are not supported yet in this output; choose one part with --part, or convert to FreeCAD instead"
                .to_owned(),
        ));
    };
    dutchman_core::safe_output::set_retire(crate::retire_to_trash);
    let path =
        dutchman_core::safe_output::write_new(output, &script, replace).map_err(io(output))?;
    Ok((path, report))
}

fn without_finished(report: &mut Report, why: &str) {
    report.push(
        Severity::Degraded,
        "finished shape",
        format!(
            "{why}. Without it, steps that cannot be rebuilt cannot come in as the finished shape"
        ),
    );
}

/// The whole design as one history.
fn whole(
    writer: &FreeCadWriter,
    design: &SavedDesign,
    bytes: &[u8],
    options: &ConvertOptions,
    report: &mut Report,
) -> Result<Vec<u8>, Error> {
    let (mapping, parameters) = design
        .history()
        .ok_or_else(|| Error::Decode("this design has no features to convert".to_owned()))?;
    let finished = finished_shape(bytes, options)
        .map_err(|why| without_finished(report, &why))
        .ok();
    let mut script = Vec::new();
    writer.write_history(
        &design.name,
        &mapping,
        &parameters,
        finished.as_ref(),
        &mut script,
        report,
    )?;
    Ok(script)
}

/// One component in its own coordinates, as `--part` asks.
fn one_part(
    writer: &FreeCadWriter,
    part: &SavedPart,
    bytes: &[u8],
    options: &ConvertOptions,
    report: &mut Report,
) -> Result<Vec<u8>, Error> {
    let finished = part_shape(bytes, part, options)
        .map_err(|why| without_finished(report, &why))
        .ok();
    let mut script = Vec::new();
    writer.write_history(
        &part.name,
        &part.mapping,
        &part.parameters,
        finished.as_ref(),
        &mut script,
        report,
    )?;
    Ok(script)
}

/// Whether a part has nothing but sketches, so there is no shape of it to build.
fn only_sketches(part: &SavedPart) -> bool {
    part.mapping.features.as_ref().is_ok_and(|rows| {
        rows.iter()
            .all(|row| row.get("type").and_then(Value::as_str) == Some("sketch"))
    })
}

/// Every component, each placed where the design has it. When a component cannot be shown to
/// be what the design holds, the whole finished shape comes in instead.
fn every_part(
    writer: &FreeCadWriter,
    design: &SavedDesign,
    bytes: &[u8],
    options: &ConvertOptions,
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
        return whole(writer, design, bytes, options, report);
    }
    let measured = finished_shape(bytes, options).and_then(|whole| {
        if parts.len() > MAX_MEASURED_PARTS {
            return Err("more than 100 components are not measured one by one yet".to_owned());
        }
        let shapes = parts
            .iter()
            .map(|part| {
                if part.placements.is_empty() {
                    Ok(None)
                } else {
                    part_shape(bytes, part, options).map(Some)
                }
            })
            .collect::<Result<Vec<Option<Finished>>, String>>()?;
        let placed: Vec<(&Finished, usize)> = shapes
            .iter()
            .zip(&parts)
            .filter_map(|(shape, part)| Some((shape.as_ref()?, part.placements.len())))
            .collect();
        if !saved::parts_add_up(&whole, &placed) {
            return Err("the components do not add up to the finished shape".to_owned());
        }
        Ok(shapes)
    });
    let (shapes, unmeasured) = match measured {
        Ok(shapes) => (shapes, None),
        Err(why) => (vec![None; parts.len()], Some(why)),
    };
    let pairs: Vec<(&SavedPart, Option<&Finished>)> = parts
        .iter()
        .zip(&shapes)
        .map(|(part, shape)| (*part, shape.as_ref()))
        .collect();
    // Without a finished shape of the design, the components stand only when every step of
    // each one is rebuilt. With it, each has to be measured, or the whole shape comes in.
    let has_cli = dutchman_solidcraft::usable_cli(&options.verification()).is_ok();
    if unmeasured.is_none() || !has_cli {
        let mut script = Vec::new();
        let mut own = Report::default();
        match writer.write_parts(&pairs, &mut script, &mut own) {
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
    whole(writer, design, bytes, options, report)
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
    use crate::features::with_sc_input;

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
