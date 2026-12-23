//! Rebuild macros for SolidWorks, written from Dutchman's mapped history in VBA against
//! SolidWorks' public API. No SolidWorks code is linked or run.
//!
//! Not supported yet: this writer is behind an off-by-default setting while it grows. It
//! rebuilds sketches on origin, offset, and custom planes with their relations and dimensions,
//! extrusions, revolves, primitives, combined bodies, fillets, chamfers, shells, drafts, holes,
//! patterns, and mirrors, and refuses anything else rather than writing a macro that rebuilds
//! a different shape. [`SolidWorksWriter::write_history`] instead ends the history at such a
//! step and brings in the finished shape from a STEP file beside the macro.
mod assemble;
mod expr;
mod extrusion;
mod features;
mod generate;
mod history;
mod lower;
mod planes;
mod regions;
mod relations;
mod revolution;
mod sketching;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use dutchman_core::{Check, Error, FeatureStatus, Mode, Model, Outcome, Report, Severity, Writer};
use dutchman_solidcraft::saved::{Finished, SavedParameter};
use dutchman_solidcraft::MappedHistory;

/// The output report's format identifier.
pub const FORMAT: &str = "solidworks-macro/1";

/// Writes a VBA macro (`.swb`) that rebuilds a part's history in a new SolidWorks part.
#[derive(Clone, Debug, Default)]
pub struct SolidWorksWriter {
    /// STEP files written macros read, by file name.
    companions: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
}

/// A file name of safe characters that is its own for each finished shape.
fn step_file_name(name: &str, step: &str) -> String {
    let stem: String = name
        .chars()
        .take(48)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    // FNV-1a.
    let hash = step.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("{stem}-finished-{hash:016x}.step")
}

impl SolidWorksWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Writes a macro for a mapped history. With `finished`, a step that cannot be rebuilt ends
    /// the history there, the macro brings in the finished shape from a STEP file that
    /// [`Writer::companion_files`] returns, and it checks its result against that shape.
    pub fn write_history(
        &self,
        name: &str,
        mapping: &MappedHistory,
        parameters: &[SavedParameter],
        finished: Option<&Finished>,
        out: &mut dyn std::io::Write,
        report: &mut Report,
    ) -> Result<(), Error> {
        let rows = match &mapping.features {
            Ok(rows) => rows.clone(),
            Err(reason) if finished.is_none() => {
                return Err(refused(format!(
                    "rebuilding this history in SolidWorks is not supported yet ({reason})"
                )))
            }
            // A history the macro cannot read at all: it only imports the finished shape.
            Err(_) => vec![serde_json::json!({"type": "history", "name": "the design history"})],
        };
        let mut values = mapping.parameter_values.clone();
        for parameter in parameters {
            values
                .entry(parameter.name.clone())
                .or_insert_with(|| parameter.expression.clone());
        }
        let equations = relations::Equations::new(parameters, &values);
        let step_file = finished.map(|finished| step_file_name(name, &finished.step));
        let unread = mapping.features.as_ref().err().map(|reason| {
            let steps: Vec<history::Step> = mapping
                .outcomes
                .iter()
                .filter(|outcome| outcome.status != FeatureStatus::LeftOut)
                .map(|outcome| history::Step {
                    id: outcome.source_id.as_ref().and_then(|id| id.parse().ok()),
                    name: outcome.name.clone().unwrap_or_else(|| outcome.kind.clone()),
                })
                .collect();
            (steps, reason.clone())
        });
        let rescue = finished
            .zip(step_file.as_deref())
            .map(|(finished, step_file)| history::Rescue {
                finished,
                step_file,
                design: name,
                unread,
            });
        let written =
            assemble::build(&rows, &values, &equations, rescue.as_ref()).map_err(refused)?;
        let mut features = mapping.outcomes.clone();
        if let Some((step, reason)) = &written.stopped {
            let reason = match &mapping.features {
                Ok(_) => reason,
                Err(reason) => reason,
            };
            let first = features
                .iter()
                .position(|feature| feature.name.as_deref() == Some(step.as_str()))
                .unwrap_or(0);
            for (number, feature) in features.iter_mut().enumerate().skip(first) {
                feature.status = FeatureStatus::Blocked;
                if number == first {
                    feature.reason = Some(reason.clone());
                }
            }
            report.push(
                Severity::Degraded,
                step.as_str(),
                format!(
                    "the SolidWorks macro's history ends before this step, and it brings in the finished shape from STEP: {reason}"
                ),
            );
        }
        for (subject, note) in written.notes {
            report.push(Severity::Info, subject, note);
        }
        let (mode, check) = match &written.stopped {
            None => (
                Mode::History,
                Check::Unverified(
                    "run the macro in SolidWorks; Dutchman does not check its result".to_owned(),
                ),
            ),
            Some(_) => (
                if written.rebuilt == 0 {
                    Mode::Import
                } else {
                    Mode::PartialHistory
                },
                Check::Partial(
                    "the history is not complete; run the macro in SolidWorks to check its result"
                        .to_owned(),
                ),
            ),
        };
        report.set_outcome(Outcome {
            mode,
            check,
            features,
        });
        out.write_all(written.text.as_bytes()).map_err(|error| {
            Error::Encode(format!("cannot write the SolidWorks macro: {error}"))
        })?;
        if let (Some(finished), Some(step_file)) = (finished, step_file) {
            self.companions
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(step_file, finished.step.clone().into_bytes());
        }
        Ok(())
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

    fn companion_files(&self, encoded: &[u8]) -> Result<Vec<(String, Vec<u8>)>, Error> {
        Ok(self
            .companions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(name, _)| {
                encoded
                    .windows(name.len())
                    .any(|window| window == name.as_bytes())
            })
            .map(|(name, bytes)| (name.clone(), bytes.clone()))
            .collect())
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
mod more_tests;
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod saved_tests;
#[cfg(test)]
mod tests;
