//! A script for a design with several components: each history is built in a Fusion component
//! of its own, and the component is placed wherever the design has it.
use std::io::Write;

use dutchman_core::{Check, Error, Mode, Outcome, Report, Severity};
use dutchman_solidcraft::saved::{Finished, SavedPart, SavedTree};
use serde_json::{json, Value};

use super::{first_blocked, generate, mark, FusionWriter, RUN};

const ASSEMBLY: &str = include_str!("runtime/assembly.py");

const TOO_LARGE: &str = "a history this large is not supported yet in Fusion output";

/// One component's share of the script.
struct Built<'a> {
    part: &'a SavedPart,
    finished: Option<&'a Finished>,
    /// Indices into the script's rows.
    rows: Vec<usize>,
    stop: Value,
}

impl FusionWriter {
    /// Writes a script that builds every component. `parts` are the components with solid
    /// steps, each with its own finished shape when it is known, and `whole` is the finished
    /// shape of the design.
    pub fn write_parts(
        &self,
        name: &str,
        parts: &[(&SavedPart, Option<&Finished>)],
        tree: &SavedTree,
        whole: Option<&Finished>,
        out: &mut dyn Write,
        report: &mut Report,
    ) -> Result<(), Error> {
        let parameters = parts
            .first()
            .map(|(part, _)| part.parameters.clone())
            .ok_or_else(|| Error::Encode("there is no component to build".to_owned()))?;
        if parts.iter().any(|(part, _)| part.parameters != parameters) {
            return Err(Error::Encode(
                "components with parameters of their own are not supported yet in Fusion output"
                    .to_owned(),
            ));
        }
        // Each row once: a sketch that two components use is one step of the design.
        let mut rows: Vec<Value> = Vec::new();
        let mut built = Vec::new();
        let mut features = Vec::new();
        let mut stopped_at = None;
        let mut any_rebuilt = false;
        let mut any_solid = false;
        let imports = generate::imports_fit(
            parts
                .iter()
                .filter_map(|(part, _)| part.mapping.features.as_ref().ok())
                .flatten(),
        );
        for (part, finished) in parts {
            let (own, mut blocked): (&[Value], Option<String>) = match &part.mapping.features {
                Ok(rows) => (rows, None),
                Err(why) => (&part.mapping.sketches, Some(why.clone())),
            };
            let first = own.iter().enumerate().find_map(|(index, row)| {
                if row.get("suppressed").and_then(Value::as_bool) == Some(true) {
                    return None;
                }
                let why = generate::refusal(row, imports)?;
                let step = row.get("name").and_then(Value::as_str).unwrap_or("step");
                Some((index, step.to_owned(), why))
            });
            let before: Vec<Value> = own
                .iter()
                .take(first.as_ref().map_or(own.len(), |(index, ..)| *index))
                .filter(|row| row.get("suppressed").and_then(Value::as_bool) != Some(true))
                .cloned()
                .collect();
            let mut outcomes = part.mapping.outcomes.clone();
            let why = first
                .as_ref()
                .map(|(_, _, why)| why.clone())
                .or_else(|| blocked.clone());
            if let Some(why) = &why {
                mark(&mut outcomes, &before, why, finished.is_some());
            }
            let stop = match &first {
                Some((index, step, why)) => json!({"step": step, "why": why, "row": index}),
                None => blocked.take().map_or(Value::Null, |why| {
                    let step = first_blocked(&outcomes).unwrap_or(&part.name);
                    json!({"step": step, "why": why, "row": null})
                }),
            };
            if before.is_empty() && finished.is_none() {
                let why = why.unwrap_or_else(|| "there is no history".to_owned());
                return Err(Error::Encode(format!(
                    "Fusion output has no step to build and no finished shape for component {:?}: {why}",
                    part.name
                )));
            }
            any_rebuilt |= !before.is_empty();
            any_solid |= before
                .iter()
                .any(|row| row.get("type").and_then(Value::as_str) != Some("sketch"));
            if let Some(why) = why {
                stopped_at.get_or_insert_with(|| {
                    format!(
                        "history of component {:?} stopped: {why}; {}",
                        part.name,
                        if finished.is_some() {
                            "its finished shape is imported there"
                        } else {
                            "no finished shape of it is available"
                        }
                    )
                });
            }
            for mut outcome in outcomes {
                if parts.len() > 1 {
                    outcome.name = Some(format!(
                        "{}: {}",
                        part.name,
                        outcome.name.as_deref().unwrap_or(&outcome.kind)
                    ));
                }
                features.push(outcome);
            }
            let indices = own
                .iter()
                .map(|row| {
                    let found = rows.iter().position(|known| known == row);
                    found.unwrap_or_else(|| {
                        rows.push(row.clone());
                        rows.len() - 1
                    })
                })
                .collect();
            built.push(Built {
                part,
                finished: *finished,
                rows: indices,
                stop,
            });
        }
        if rows.len() > generate::MAX_ROWS {
            return Err(Error::Encode(TOO_LARGE.to_owned()));
        }
        let script = assembly_script(name, &rows, &built, tree, whole, report)?;
        for feature in &features {
            if let Some(reason) = &feature.reason {
                report.push(
                    Severity::Info,
                    feature.name.as_deref().unwrap_or(&feature.kind),
                    reason,
                );
            }
        }
        let (mode, check) = match stopped_at {
            Some(stop) if any_solid => (
                Mode::PartialHistory,
                Check::Partial(format!("{stop}; {RUN}")),
            ),
            Some(stop) => (Mode::Import, Check::Flattened(stop)),
            None if any_rebuilt => (Mode::History, Check::Unverified(RUN.to_owned())),
            None => (
                Mode::Import,
                Check::NotApplicable("parts kept as embedded STEP geometry".to_owned()),
            ),
        };
        report.set_outcome(Outcome {
            mode,
            check,
            features,
        });
        out.write_all(script.as_bytes())
            .map_err(|error| Error::Encode(format!("cannot write the Fusion script: {error}")))
    }
}

/// The finished shapes' STEP texts that fit in one script, the design's own given up first.
fn fitting<'a>(
    name: &str,
    built: &[Built<'a>],
    whole: Option<&'a Finished>,
    report: &mut Report,
) -> (Vec<Option<&'a str>>, Option<&'a str>) {
    let mut room = generate::MAX_STEP_BYTES;
    let mut fit = |step: &'a str, what: &str| -> Option<&'a str> {
        if step.len() > room {
            report.push(
                Severity::Degraded,
                what,
                "the finished shape is too large to embed in the script",
            );
            return None;
        }
        room -= step.len();
        Some(step)
    };
    let parts = built
        .iter()
        .map(|b| b.finished.and_then(|f| fit(&f.step, &b.part.name)))
        .collect();
    let whole = whole.and_then(|whole| fit(&whole.step, name));
    (parts, whole)
}

fn literal(step: Option<&str>) -> Result<String, Error> {
    step.map_or_else(|| Ok("None".to_owned()), generate::quoted)
}

fn assembly_script(
    name: &str,
    rows: &[Value],
    built: &[Built<'_>],
    tree: &SavedTree,
    whole: Option<&Finished>,
    report: &mut Report,
) -> Result<String, Error> {
    let parameters: Vec<Value> = built
        .first()
        .map(|b| b.part.parameters.iter())
        .into_iter()
        .flatten()
        .map(|p| {
            json!({"name": p.name, "expression": p.expression, "unit": p.unit,
                   "value": p.value, "model": p.model})
        })
        .collect();
    if parameters.len() > generate::MAX_PARAMETERS {
        return Err(Error::Encode(TOO_LARGE.to_owned()));
    }
    let parts: Vec<Value> = built
        .iter()
        .map(|b| {
            json!({"component": b.part.component, "name": b.part.name, "rows": b.rows,
                   "stop": b.stop,
                   "expected": b.finished.map(generate::expected)})
        })
        .collect();
    let components: Vec<Value> = tree
        .components
        .iter()
        .map(|component| {
            let places: Vec<Value> = component
                .occurrences
                .iter()
                .map(|o| json!({"parent": o.parent, "transform": o.transform}))
                .collect();
            json!({"id": component.id, "name": component.name, "occurrences": places})
        })
        .collect();
    let design = json!({"name": name, "rows": generate::within_limit(rows),
                        "parameters": parameters,
                        "parts": parts, "components": components});
    let (steps, whole_step) = fitting(name, built, whole, report);
    let mut script = String::from("\n\nDESIGN = ");
    script.push_str(&generate::data(&design)?);
    script.push_str("\nPART_STEPS = [");
    for step in steps {
        script.push_str(&literal(step)?);
        script.push_str(", ");
    }
    script.push_str("]\nFINISHED_STEP = ");
    script.push_str(&literal(whole_step)?);
    script.push_str("\nEXPECTED = ");
    match whole {
        Some(whole) => script.push_str(&generate::data(&generate::expected(whole))?),
        None => script.push_str("None"),
    }
    script.push_str(
        "\n\n\ndef run(context):\n    run_assembly(context, DESIGN, PART_STEPS, FINISHED_STEP, EXPECTED)\n",
    );
    let head = format!("{}\n{}\n{ASSEMBLY}\n", generate::CORE, generate::MORE);
    Ok(generate::identified(&head, &script))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use dutchman_solidcraft::saved;

    use super::*;

    const DESIGN: &[u8] = br#"{"format": "solidcraft/98", "name": "Pair", "features": [
        {"id": 1, "name": "A", "type": "sphere", "center": [0, 0, 0], "radius": "D / 2"},
        {"id": 2, "name": "B", "type": "sphere", "component": 3, "center": [0, 0, 0],
         "radius": "D / 4"}],
        "params": [{"name": "D", "expr": "8 mm", "unit": "mm"}],
        "components": [{"id": 3, "name": "Knob", "parent": 0}]}"#;

    #[test]
    fn each_component_is_in_the_script_once_with_its_rows() {
        let design = saved::read(DESIGN).unwrap();
        let parts: Vec<(&SavedPart, Option<&Finished>)> =
            design.parts.iter().map(|part| (part, None)).collect();
        let tree = saved::tree(DESIGN, &[0, 3]).unwrap();
        let (mut out, mut report) = (Vec::new(), Report::default());
        FusionWriter::new()
            .write_parts("Pair", &parts, &tree, None, &mut out, &mut report)
            .unwrap();
        let script = String::from_utf8(out).unwrap();
        assert!(script.contains("run_assembly(context, DESIGN, PART_STEPS"));
        assert!(script.contains("PART_STEPS = [None, None, ]"));
        assert!(script.contains("DUTCHMAN_SCRIPT_ID = '"));
        let line = script
            .lines()
            .find_map(|line| line.strip_prefix("DESIGN = json.loads("))
            .and_then(|line| line.strip_suffix(')'))
            .unwrap();
        let data: Value =
            serde_json::from_str(&serde_json::from_str::<String>(line).unwrap()).unwrap();
        assert_eq!(data["rows"].as_array().map(Vec::len), Some(2));
        assert_eq!(data["parameters"].as_array().map(Vec::len), Some(1));
        assert_eq!(data["parts"][1]["rows"], json!([1]));
        assert_eq!(data["components"][0]["name"], "Knob");
        assert_eq!(report.outcome().unwrap().features.len(), 2);
    }
}
