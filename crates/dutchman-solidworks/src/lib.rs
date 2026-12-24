//! Rebuild macros for SolidWorks, written from Dutchman's mapped history in VBA against
//! SolidWorks' public API. No SolidWorks code is linked or run.
//!
//! Not supported yet: this writer is behind an off-by-default setting while it grows.
//! `docs/solidworks-macro-validation.md` lists the steps it writes. It refuses anything else
//! rather than writing a macro that rebuilds a different shape.
//! [`SolidWorksWriter::write_history`] instead ends the history at such a step and brings in
//! the finished shape from a STEP file beside the macro.
mod assemble;
mod assembly;
mod bodies;
mod curves;
mod datum;
mod dome;
mod edges;
mod expr;
mod extrusion;
mod faces;
mod features;
mod generate;
mod history;
mod lower;
mod multi;
mod paths;
mod planes;
mod regions;
mod relations;
mod revolution;
mod shaped;
mod sketching;
mod spacing;
mod splines;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use dutchman_core::{
    Check, Error, FeatureOutcome, FeatureStatus, Mode, Model, Outcome, Report, Severity, Writer,
};
use dutchman_solidcraft::saved::{Finished, SavedParameter, SavedPart};
use dutchman_solidcraft::MappedHistory;

/// The output report's format identifier.
pub const FORMAT: &str = "solidworks-macro/1";

/// Writes a VBA macro (`.swb`) that rebuilds a part's history in a new SolidWorks part.
#[derive(Clone, Debug, Default)]
pub struct SolidWorksWriter {
    /// STEP files written macros read, by file name.
    companions: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
}

/// A file name of safe characters, without an ending.
fn file_stem(name: &str) -> String {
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
    match stem.trim() {
        "" => "part".to_owned(),
        stem => stem.to_owned(),
    }
}

/// Marks a step and every step after it as not rebuilt.
fn block(features: &mut [FeatureOutcome], step: &str, id: Option<&str>, reason: &str) {
    // By its id where it has one: another step may have the same name.
    let first = features
        .iter()
        .position(|feature| id.is_some() && feature.source_id.as_deref() == id)
        .or_else(|| {
            features
                .iter()
                .position(|feature| feature.name.as_deref() == Some(step))
        })
        .unwrap_or(0);
    for (number, feature) in features.iter_mut().enumerate().skip(first) {
        feature.status = FeatureStatus::Blocked;
        if number == first {
            feature.reason = Some(reason.to_owned());
        }
    }
}

/// A file name of safe characters that is its own for each shape.
fn step_file_name(name: &str, kind: &str, step: &str) -> String {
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
    format!("{stem}-{kind}-{}.step", content_hash(step))
}

/// FNV-1a.
pub(crate) fn content_hash(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("{hash:016x}")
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
        let step_file = finished.map(|finished| step_file_name(name, "finished", &finished.step));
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
            assemble::build(&rows, &values, &equations, rescue.as_ref(), None).map_err(refused)?;
        let mut features = mapping.outcomes.clone();
        if let Some((step, reason)) = &written.stopped {
            let reason = match &mapping.features {
                Ok(_) => reason,
                Err(reason) => reason,
            };
            block(&mut features, step, written.stopped_id.as_deref(), reason);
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
        let mut files = written.files;
        if let (Some(finished), Some(step_file)) = (finished, step_file) {
            files.push((step_file, finished.step.clone().into_bytes()));
        }
        self.keep(files);
        Ok(())
    }

    /// Writes one macro for a design with several components: each of `parts` is built as a
    /// part file from its own steps, then put in an assembly wherever the design has it, fixed.
    /// With a part's finished shape, its history ends at a step that cannot be rebuilt and the
    /// shape comes in from STEP; without it, every step has to be rebuilt. `whole` is the
    /// finished shape of the design, which the assembly is compared with.
    pub fn write_parts(
        &self,
        name: &str,
        parts: &[(&SavedPart, Option<&Finished>)],
        whole: Option<&Finished>,
        out: &mut dyn std::io::Write,
        report: &mut Report,
    ) -> Result<(), Error> {
        let Some((first, _)) = parts.first() else {
            return Err(refused("there is no component to build"));
        };
        let mut values = BTreeMap::new();
        for (part, _) in parts {
            values.extend(part.mapping.parameter_values.clone());
        }
        for parameter in first.parameters.iter() {
            values
                .entry(parameter.name.clone())
                .or_insert_with(|| parameter.expression.clone());
        }
        if parts
            .iter()
            .any(|(part, _)| part.parameters != first.parameters)
        {
            return Err(refused(
                "components with parameters of their own are not supported yet in SolidWorks output",
            ));
        }
        let equations = relations::Equations::new(&first.parameters, &values);
        let mut files = Vec::new();
        let components: Vec<assembly::Component<'_>> = parts
            .iter()
            .map(|(part, finished)| {
                let stem = file_stem(&format!("{name}-{}", part.name));
                let step_file = finished.map(|finished| {
                    let file = step_file_name(&stem, "finished", &finished.step);
                    files.push((file.clone(), finished.step.clone().into_bytes()));
                    file
                });
                assembly::Component {
                    part,
                    finished: *finished,
                    stem,
                    step_file,
                }
            })
            .collect();
        let stem = file_stem(name);
        let written = assembly::build(&components, whole, (name, &stem), &values, &equations)
            .map_err(refused)?;
        let mut features = Vec::new();
        let (mut stopped, mut rebuilt) = (false, false);
        for ((part, finished), laid) in parts.iter().zip(&written.laid) {
            rebuilt |= laid.ends.last().is_some_and(|end| *end > laid.first);
            let mut outcomes = part.mapping.outcomes.clone();
            if let Some((step, reason)) = &laid.stopped {
                stopped = true;
                block(&mut outcomes, step, laid.stopped_id.as_deref(), reason);
                report.push(
                    Severity::Degraded,
                    format!("{}: {step}", part.name),
                    format!(
                        "the SolidWorks macro's history of this component ends before this step, and it brings in the finished shape from STEP: {reason}"
                    ),
                );
            }
            if finished.is_none() {
                report.push(
                    Severity::Info,
                    part.name.as_str(),
                    "the macro does not compare this component: there is no finished shape of it",
                );
            }
            features.extend(outcomes.into_iter().map(|mut outcome| {
                outcome.name = Some(format!(
                    "{}: {}",
                    part.name,
                    outcome.name.as_deref().unwrap_or(&outcome.kind)
                ));
                outcome
            }));
        }
        for (subject, note) in written.notes {
            report.push(Severity::Info, subject, note);
        }
        report.push(
            Severity::Info,
            "assembly",
            "each component is a part file, fixed in one assembly where the design has it; joints and the nesting of components are not carried over",
        );
        let mode = match (rebuilt, stopped) {
            (false, _) => Mode::Import,
            (true, true) => Mode::PartialHistory,
            (true, false) => Mode::History,
        };
        let check = if stopped {
            Check::Partial(
                "the history is not complete; run the macro in SolidWorks to check its result"
                    .to_owned(),
            )
        } else {
            Check::Unverified(
                "run the macro in SolidWorks; Dutchman does not check its result".to_owned(),
            )
        };
        report.set_outcome(Outcome {
            mode,
            check,
            features,
        });
        out.write_all(written.text.as_bytes()).map_err(|error| {
            Error::Encode(format!("cannot write the SolidWorks macro: {error}"))
        })?;
        files.extend(written.files);
        self.keep(files);
        Ok(())
    }

    /// Holds the STEP files of a macro for [`Writer::companion_files`].
    fn keep(&self, files: Vec<(String, Vec<u8>)>) {
        self.companions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(files);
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
        // The converted geometry itself, which the macro measures in SolidWorks to compare with.
        // Where it cannot be restated, the macro says that nothing was compared.
        let original = dutchman_solidcraft::restate_step(model, &mut Report::default())
            .ok()
            .map(|step| (step_file_name(&model.name, "original", &step), step));
        let written = assemble::build(
            &rows,
            &mapping.parameter_values,
            &relations::Equations::default(),
            None,
            original
                .as_ref()
                .map(|(step_file, _)| assemble::Original { step_file })
                .as_ref(),
        )
        .map_err(refused)?;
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
        for (subject, note) in written.notes {
            report.push(Severity::Info, subject, note);
        }
        report.set_outcome(Outcome {
            mode: Mode::History,
            check: Check::Unverified(
                "run the macro in SolidWorks; Dutchman does not check its result".to_owned(),
            ),
            features,
        });
        out.write_all(written.text.as_bytes()).map_err(|error| {
            Error::Encode(format!("cannot write the SolidWorks macro: {error}"))
        })?;
        let mut files = written.files;
        files.extend(original.map(|(step_file, step)| (step_file, step.into_bytes())));
        self.keep(files);
        Ok(())
    }
}

#[cfg(test)]
mod assembly_tests;
#[cfg(test)]
mod kinds_tests;
#[cfg(test)]
mod made_tests;
#[cfg(test)]
mod more_tests;
#[cfg(test)]
mod multi_tests;
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod saved_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod vba_tests;
