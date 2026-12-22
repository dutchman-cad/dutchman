//! A saved SolidCraft design as the input: the way back out. Off unless
//! [`crate::features::sc_input`] says otherwise.

use std::io::Read;
use std::path::Path;
use std::time::Duration;

use dutchman_core::{Error, Report, Severity, Writer};
use dutchman_freecad::FreeCadWriter;
use dutchman_fusion::FusionWriter;
use dutchman_solidcraft::saved::{self, Finished};
use dutchman_solidworks::SolidWorksWriter;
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
    if options.part.is_some() {
        return Some("--part is not supported yet for a SolidCraft design");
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
    let mut bytes = Vec::new();
    std::fs::File::open(input)
        .and_then(|file| file.take(MAX_INPUT + 1).read_to_end(&mut bytes))
        .map_err(io(input))?;
    let design = saved::read(&bytes)?;
    let (mut mapping, parameters) = design
        .history()
        .ok_or_else(|| Error::Decode("this design has no features to convert".to_owned()))?;

    let mut report = Report::default();
    for note in &design.notes {
        report.push(Severity::Degraded, "design", note.as_str());
    }
    let finished = match finished_shape(&bytes, options) {
        Ok(finished) => Some(finished),
        Err(why) => {
            report.push(
                Severity::Degraded,
                "finished shape",
                format!("{why}. Without it, steps that cannot be rebuilt cannot come in as the finished shape, and nothing that is rebuilt is compared with it"),
            );
            None
        }
    };
    let mut script = Vec::new();
    let mut companions = Vec::new();
    if options.to == OutputFormat::Solidworks {
        if options.import_only {
            report.mark_history_not_asked();
            mapping.features = Err("geometry only was requested".to_owned());
        }
        let writer = SolidWorksWriter::new();
        writer.write_history(
            &design.name,
            &mapping,
            &parameters,
            finished.as_ref(),
            &mut script,
            &mut report,
        )?;
        companions = writer.companion_files(&script)?;
    } else if options.to == OutputFormat::Fusion {
        FusionWriter::new()
            .import_only(options.import_only)
            .write_history(
                &design.name,
                &mapping,
                &parameters,
                finished.as_ref(),
                &mut script,
                &mut report,
            )?;
    } else {
        FreeCadWriter::new()
            .import_only(options.import_only)
            .write_history(
                &design.name,
                &mapping,
                &parameters,
                finished.as_ref(),
                &mut script,
                &mut report,
            )?;
    }
    dutchman_core::write_companions(output, companions)?;
    dutchman_core::safe_output::set_retire(crate::retire_to_trash);
    let path =
        dutchman_core::safe_output::write_new(output, &script, replace).map_err(io(output))?;
    Ok((path, report))
}

fn finished_shape(design: &[u8], options: &ConvertOptions) -> Result<Finished, String> {
    let cli = dutchman_solidcraft::usable_cli(&options.verification())
        .map_err(|why| format!("no finished shape: {why}"))?;
    saved::finished(&cli, design, Duration::from_secs(options.verify_timeout))
        .map_err(|why| format!("SolidCraft could not export the finished shape: {why}"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dutchman_core::PartSearch;

    use super::*;
    use crate::features::{with_fusion_script, with_sc_input, with_solidworks_macro};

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
}
