//! Rebuild scripts using Fusion's public Python scripting API. No Autodesk code is linked.
mod assembly;
mod generate;

use std::collections::BTreeMap;
use std::io::Write;

use dutchman_core::{
    Check, Error, FeatureOutcome, FeatureStatus, Mode, Model, Outcome, Report, Severity, Writer,
};
use dutchman_solidcraft::saved::{Finished, SavedParameter};
use dutchman_solidcraft::MappedHistory;
use serde_json::Value;

/// The output report's format identifier.
pub const FORMAT: &str = "fusion-script/1";

const RUN: &str =
    "run the script in Fusion; it compares the result with the original and says what differs";

/// Writes a self-contained script, including the finished shape for steps it cannot build.
#[derive(Clone, Debug, Default)]
pub struct FusionWriter {
    import_only: bool,
}

/// The finished shape a script carries: its STEP text, and its measures when they are known.
struct Shape<'a> {
    step: &'a str,
    measures: Option<&'a Finished>,
}

impl FusionWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn import_only(mut self, enabled: bool) -> Self {
        self.import_only = enabled;
        self
    }

    /// Writes the script for a mapped history, such as one read from a saved design.
    pub fn write_history(
        &self,
        name: &str,
        mapping: &MappedHistory,
        parameters: &[SavedParameter],
        finished: Option<&Finished>,
        out: &mut dyn Write,
        report: &mut Report,
    ) -> Result<(), Error> {
        if self.import_only {
            report.mark_history_not_asked();
        }
        let shape = finished.map(|finished| Shape {
            step: &finished.step,
            measures: Some(finished),
        });
        self.emit(name, mapping, parameters, shape, out, report)
    }

    fn emit(
        &self,
        name: &str,
        mapping: &MappedHistory,
        parameters: &[SavedParameter],
        shape: Option<Shape<'_>>,
        out: &mut dyn Write,
        report: &mut Report,
    ) -> Result<(), Error> {
        let shape = shape.filter(|shape| {
            let fits = shape.step.len() <= generate::MAX_STEP_BYTES;
            if !fits {
                report.push(
                    Severity::Degraded,
                    name,
                    "the finished shape is too large to embed in the script",
                );
            }
            fits
        });
        // A history that cannot be mapped still has its sketches, built for reference.
        let (rows, mut blocked): (&[Value], Option<String>) = match &mapping.features {
            _ if self.import_only => (&[], Some("geometry only was requested".to_owned())),
            Ok(rows) => (rows, None),
            Err(why) => (&mapping.sketches, Some(why.clone())),
        };
        if rows.len() > generate::MAX_ROWS {
            return Err(Error::Encode(
                "a history this large is not supported yet in Fusion output".to_owned(),
            ));
        }
        // The first row known not to build; the script stops there.
        let active = |row: &Value| row.get("suppressed").and_then(Value::as_bool) != Some(true);
        let imports = generate::imports_fit(rows);
        let first = rows.iter().enumerate().find_map(|(index, row)| {
            let why = active(row)
                .then(|| generate::refusal(row, imports))
                .flatten()?;
            let step = row.get("name").and_then(Value::as_str).unwrap_or("step");
            Some((index, step.to_owned(), why))
        });
        let built: Vec<Value> = rows
            .iter()
            .take(first.as_ref().map_or(rows.len(), |(index, ..)| *index))
            .filter(|row| active(row))
            .cloned()
            .collect();
        let mut features = mapping.outcomes.clone();
        let why = first
            .as_ref()
            .map(|(_, _, why)| why.clone())
            .or_else(|| blocked.clone());
        if let Some(why) = &why {
            mark(&mut features, &built, why, shape.is_some());
        }
        // A refusal made here is passed on, so the script stops at the same row.
        let stop = match &first {
            Some((index, step, why)) => Some((step.clone(), why.clone(), Some(*index))),
            None => blocked.take().map(|why| {
                let step = first_blocked(&features).unwrap_or(name).to_owned();
                (step, why, None)
            }),
        };
        let rebuilt = !built.is_empty();
        if !rebuilt && shape.is_none() {
            let why = why.unwrap_or_else(|| "there is no history".to_owned());
            return Err(Error::Encode(format!(
                "Fusion output has no step to build and no finished shape: {why}"
            )));
        }
        let bodies = built
            .iter()
            .any(|row| row.get("type").and_then(Value::as_str) != Some("sketch"));
        let tail = if shape.is_some() {
            "the finished shape is imported there"
        } else {
            "no finished shape is available"
        };
        let stopped = why.as_ref().map(|why| {
            let step = first
                .as_ref()
                .map(|(_, step, _)| step.as_str())
                .or_else(|| first_blocked(&features))
                .unwrap_or(name);
            format!("history stopped at feature \"{step}\": {why}; {tail}")
        });
        let (mode, check) = match stopped {
            Some(_) if self.import_only => (
                Mode::Import,
                Check::NotApplicable("parts kept as embedded STEP geometry".to_owned()),
            ),
            Some(stop) if bodies => (
                Mode::PartialHistory,
                Check::Partial(format!("{stop}; {RUN}")),
            ),
            Some(stop) => (Mode::Import, Check::Flattened(stop)),
            None if rebuilt => (Mode::History, Check::Unverified(RUN.to_owned())),
            None => (
                Mode::Import,
                Check::NotApplicable("parts kept as embedded STEP geometry".to_owned()),
            ),
        };
        let script = generate::script(
            name,
            rows,
            parameters,
            stop.as_ref()
                .map(|(step, why, row)| (step.as_str(), why.as_str(), *row)),
            shape.as_ref().map(|shape| shape.step),
            shape.as_ref().and_then(|shape| shape.measures),
        )?;
        for feature in &features {
            if let Some(reason) = &feature.reason {
                report.push(
                    Severity::Info,
                    feature.name.as_deref().unwrap_or(&feature.kind),
                    reason,
                );
            }
        }
        report.set_outcome(Outcome {
            mode,
            check,
            features,
        });
        out.write_all(script.as_bytes())
            .map_err(|error| Error::Encode(format!("cannot write the Fusion script: {error}")))
    }
}

fn first_blocked(features: &[FeatureOutcome]) -> Option<&str> {
    features
        .iter()
        .find(|feature| feature.status == FeatureStatus::Blocked)
        .map(|feature| feature.name.as_deref().unwrap_or(&feature.kind))
}

/// Say for each mapped step whether the script builds it or the finished shape stands for it.
/// `built` holds the rows before the stop, in the outcomes' timeline order.
fn mark(features: &mut [FeatureOutcome], built: &[Value], why: &str, shape: bool) {
    let mut rows = built.iter().peekable();
    let text = |row: &Value, key: &str| row.get(key).and_then(Value::as_str).map(str::to_owned);
    let mut stopped = false;
    for feature in features {
        if feature.status != FeatureStatus::Mapped {
            continue;
        }
        // A loft can put helper sketch rows before its own row.
        if feature.kind != "sketch" {
            while rows.peek().is_some_and(|row| {
                text(row, "type").as_deref() == Some("sketch") && text(row, "name") != feature.name
            }) {
                let _ = rows.next();
            }
        }
        // Sketches kept for reference are matched past a feature that stopped the history.
        let retained = (!stopped || feature.kind == "sketch")
            && rows.peek().is_some_and(|row| {
                text(row, "type").as_deref() == Some(feature.kind.as_str())
                    || (feature.name.is_some() && text(row, "name") == feature.name)
            });
        if retained {
            let _ = rows.next();
        } else {
            stopped = true;
            feature.status = FeatureStatus::Blocked;
            feature.reason = Some(if shape {
                format!("imported as the finished shape: {why}")
            } else {
                format!("not built: {why}")
            });
        }
    }
}

/// The mapper's parameter values as the parameters the script creates.
fn parameters(values: &BTreeMap<String, String>) -> Vec<SavedParameter> {
    values
        .iter()
        .map(|(name, value)| {
            let unit = ["mm", "deg", "rad", "in", "cm", "m"]
                .into_iter()
                .find(|unit| {
                    value
                        .strip_suffix(unit)
                        .is_some_and(|number| number.ends_with(' '))
                })
                .unwrap_or("");
            SavedParameter {
                name: name.clone(),
                expression: value.clone(),
                unit: unit.to_owned(),
                value: None,
                model: false,
                comment: String::new(),
            }
        })
        .collect()
}

impl Writer for FusionWriter {
    fn extension(&self) -> &'static str {
        "py"
    }

    fn write(&self, model: &Model, out: &mut dyn Write, report: &mut Report) -> Result<(), Error> {
        if self.import_only {
            report.mark_history_not_asked();
        }
        if model.assembly.is_some() {
            return Err(Error::Encode(
                "assemblies are not supported yet in Fusion output; convert to SolidCraft or FreeCAD instead"
                    .to_owned(),
            ));
        }
        let step = dutchman_solidcraft::restate_step(model, report)?;
        let mut mapping_report = Report::default();
        let mapping = dutchman_solidcraft::mapped_history(model, &mut mapping_report);
        if mapping.features.is_ok() && !self.import_only {
            report.append(mapping_report);
        }
        let parameters = parameters(&mapping.parameter_values);
        // The script measures the imported STEP itself for the values to compare with.
        let shape = Shape {
            step: &step,
            measures: None,
        };
        self.emit(&model.name, &mapping, &parameters, Some(shape), out, report)
    }
}

#[cfg(test)]
mod tests;
