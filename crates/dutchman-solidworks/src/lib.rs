//! Rebuild macros for SolidWorks, written from Dutchman's mapped history in VBA against
//! SolidWorks' public API. No SolidWorks code is linked or run.
//!
//! Not supported yet: this writer is behind an off-by-default setting while it grows. It
//! rebuilds sketches on the XY, XZ and YZ origin planes and their extrusions (blind,
//! symmetric and two-sided, and through-all cuts) and full-turn or symmetric revolves about
//! an in-plane line, and refuses anything else rather than
//! writing a macro that rebuilds a different shape.
mod generate;

use dutchman_core::{Check, Error, Mode, Model, Outcome, Report, Severity, Writer};

/// The output report's format identifier.
pub const FORMAT: &str = "solidworks-macro/1";

/// Writes a VBA macro (`.swb`) that rebuilds a part's history in a new SolidWorks part.
#[derive(Clone, Debug, Default)]
pub struct SolidWorksWriter;

impl SolidWorksWriter {
    pub fn new() -> Self {
        Self
    }
}

fn refused(reason: impl std::fmt::Display) -> Error {
    Error::Encode(format!(
        "{reason}; convert to SolidCraft or FreeCAD to keep this design's history"
    ))
}

impl Writer for SolidWorksWriter {
    fn extension(&self) -> &'static str {
        "swb"
    }

    fn write(
        &self,
        model: &Model,
        out: &mut dyn std::io::Write,
        report: &mut Report,
    ) -> Result<(), Error> {
        if model.assembly.is_some() {
            return Err(refused(
                "assemblies are not supported yet in SolidWorks output",
            ));
        }
        match model.ir.geometry.bodies.len() {
            0 => {
                return Err(refused(
                    "SolidWorks output of a part with no body is not supported yet",
                ))
            }
            1 => {}
            _ => {
                return Err(refused(
                    "parts with more than one body are not supported yet in SolidWorks output",
                ));
            }
        }
        let mut mapping_report = Report::default();
        let mapping = dutchman_solidcraft::mapped_history(model, &mut mapping_report);
        let rows = mapping.features.map_err(|reason| {
            refused(format!(
                "rebuilding this history in SolidWorks is not supported yet ({reason})"
            ))
        })?;
        let (script, notes) =
            generate::macro_text(&rows, &mapping.parameter_values).map_err(refused)?;
        report.append(mapping_report);
        let features = mapping.outcomes;
        for feature in &features {
            if let Some(reason) = &feature.reason {
                report.push(
                    Severity::Info,
                    feature.name.as_deref().unwrap_or(&feature.kind),
                    reason,
                );
            }
        }
        for (subject, note) in notes {
            report.push(Severity::Info, subject, note);
        }
        report.set_outcome(Outcome {
            mode: Mode::History,
            check: Check::Unverified(
                "run the macro in SolidWorks; Dutchman does not check its result".to_owned(),
            ),
            features,
        });
        out.write_all(script.as_bytes())
            .map_err(|error| Error::Encode(format!("cannot write the SolidWorks macro: {error}")))
    }
}

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../test-support/golden.rs"]
mod golden_support;
#[cfg(test)]
mod tests;
