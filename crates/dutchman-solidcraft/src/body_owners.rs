//! Whether each step of a written assembly works on a body of its own part.
//!
//! SolidCraft names bodies itself in ways the writer cannot foresee, so the names it holds right
//! before a step are read back and compared. A step that would act on another part's body counts
//! as a step that doesn't rebuild.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::time::Duration;

use serde_json::{json, Value};

use crate::history::order::{references, repeated, Reference};
use crate::SolidCraftEvaluator;

/// Most steps whose bodies are read back.
const MAX_STEPS: usize = 4096;

/// What reading the names back showed.
pub(crate) enum Owners {
    /// Every step names a body of its own part.
    Own,
    /// The timeline rows of the steps that don't, each with why.
    Foreign(Vec<(Value, String)>),
    /// The names could not be read, and why.
    Unread(String),
}

/// Whether a step the design shows works on a body or repeats a step that it names. Without one
/// no step can act on another part. A design that can't be read counts as having one.
pub(crate) fn acts_by_name(bytes: &[u8]) -> bool {
    let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        return true;
    };
    let Ok(entry) = archive.by_name("document.json") else {
        return true;
    };
    let Ok(document) = serde_json::from_reader::<_, Value>(entry) else {
        return true;
    };
    let Some(features) = document.get("features").and_then(Value::as_array) else {
        return false;
    };
    let end = document
        .get("marker")
        .and_then(Value::as_u64)
        .and_then(|marker| usize::try_from(marker).ok())
        .unwrap_or(features.len());
    features.iter().take(end).any(|step| {
        step.get("suppressed").and_then(Value::as_bool) != Some(true)
            && (!worked_on(step).is_empty() || repeated(step).next().is_some())
    })
}

/// The names of the bodies `step` works on.
fn worked_on(step: &Value) -> Vec<&str> {
    references(step)
        .into_iter()
        .filter_map(|reference| match reference {
            Reference::Body(name) => Some(name),
            _ => None,
        })
        .chain(step.pointer("/face/body").and_then(Value::as_str))
        .collect()
}

/// `name` without its case and numbered suffixes, as two names SolidCraft could take for one.
fn stem(name: &str) -> String {
    let mut stem = name.to_lowercase();
    while let Some((base, _)) = stem
        .strip_suffix(')')
        .and_then(|name| name.rsplit_once(" ("))
        .filter(|(_, count)| count.parse::<u32>().is_ok())
    {
        stem = base.to_owned();
    }
    stem
}

/// Whether `name`, worked on by a step of component `part`, can only mean that part's body: the
/// part states it, no other states one like it, and the finished design holds no other.
fn certain(
    name: &str,
    part: Option<u64>,
    stated: &[(Option<u64>, &str)],
    finished: &[&str],
) -> bool {
    let like = stem(name);
    let mut alike = finished.iter().filter(|other| stem(other) == like);
    let only = alike.next().is_none_or(|first| *first == name) && alike.next().is_none();
    only && stated
        .iter()
        .any(|(owner, other)| *owner == part && *other == name)
        && stated
            .iter()
            .all(|(owner, other)| *owner == part || stem(other) != like)
}

/// Reads the body names of the design in `bytes` right before each step that names a body whose
/// name could mean another one. `finished` is the evaluation of the whole design. A design of
/// one component has no other part to hit.
pub(crate) fn check(
    cli: &dyn SolidCraftEvaluator,
    timeout: Duration,
    bytes: &[u8],
    finished: &Value,
) -> Owners {
    match read(cli, timeout, bytes, finished) {
        Ok(failures) if failures.is_empty() => Owners::Own,
        Ok(failures) => Owners::Foreign(failures),
        Err(why) => Owners::Unread(format!(
            "which part's bodies the steps work on could not be checked: {why}"
        )),
    }
}

fn read(
    cli: &dyn SolidCraftEvaluator,
    timeout: Duration,
    bytes: &[u8],
    finished: &Value,
) -> Result<Vec<(Value, String)>, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|err| err.to_string())?;
    let document: Value = serde_json::from_reader(
        archive
            .by_name("document.json")
            .map_err(|err| err.to_string())?,
    )
    .map_err(|err| err.to_string())?;
    let parts = document.get("components").and_then(Value::as_array);
    if parts.is_none_or(|parts| parts.len() < 2) {
        return Ok(Vec::new());
    }
    let Some(features) = document.get("features").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let id = |feature: &Value| feature.get("id").and_then(Value::as_u64);
    let component = |feature: &Value| feature.get("component").and_then(Value::as_u64);
    let made_in: BTreeMap<u64, Option<u64>> = features
        .iter()
        .filter_map(|feature| Some((id(feature)?, component(feature))))
        .collect();
    let stated: Vec<(Option<u64>, &str)> = features
        .iter()
        .flat_map(|feature| {
            let part = component(feature);
            let names = feature.get("body_names").and_then(Value::as_array);
            names
                .into_iter()
                .flatten()
                .filter_map(move |name| Some((part, name.as_str()?)))
        })
        .collect();
    // Parts that import bodies under names their import does not state.
    let unstated: Vec<Option<u64>> = features
        .iter()
        .filter(|feature| {
            feature.get("type").and_then(Value::as_str) == Some("import")
                && feature.get("suppressed").and_then(Value::as_bool) != Some(true)
                && feature.get("body_names").is_none()
        })
        .map(component)
        .collect();
    let finished: Vec<&str> = finished
        .get("bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|body| body.get("name").and_then(Value::as_str))
        .collect();
    // Steps past the rollback bar change nothing that is shown.
    let end = document
        .get("marker")
        .and_then(Value::as_u64)
        .and_then(|marker| usize::try_from(marker).ok())
        .unwrap_or(features.len());
    // Each step to ask about, with the feature the design stands at right before it.
    let steps: Vec<(u64, &Value)> = features
        .iter()
        .zip(features.iter().take(end).skip(1))
        .filter(|(_, step)| {
            step.get("suppressed").and_then(Value::as_bool) != Some(true)
                && worked_on(step).into_iter().any(|name| {
                    // Such an import can hold the name, while the part's own body is
                    // renamed with no trace of it: SolidCraft 0.69 calls it "Body1".
                    unstated.iter().any(|part| *part != component(step))
                        || !certain(name, component(step), &stated, &finished)
                })
        })
        .filter_map(|(before, step)| Some((id(before)?, step)))
        .collect();
    if steps.is_empty() {
        return Ok(Vec::new());
    }
    if steps.len() > MAX_STEPS {
        return Err(format!("more than {MAX_STEPS} steps name a body"));
    }
    let script: Vec<Value> = steps
        .iter()
        .flat_map(|(before, _)| {
            [
                json!({"command": "timeline.roll_to", "params": {"feature": before}}),
                json!({"command": "document.inspect", "params": {}}),
            ]
        })
        .collect();
    let results = cli.run(bytes, &script, timeout, "body names before each step")?;
    if results.len() != script.len() {
        return Err("SolidCraft did not answer for every step".to_owned());
    }
    let mut failures = Vec::new();
    for ((_, step), pair) in steps.iter().zip(results.chunks(2)) {
        let bodies = pair
            .get(1)
            .and_then(|seen| seen.get("bodies"))
            .and_then(Value::as_array)
            .ok_or_else(|| "SolidCraft listed no bodies".to_owned())?;
        for wanted in worked_on(step) {
            // SolidCraft compares names exactly, case included.
            let mut owners = Vec::new();
            for body in bodies {
                let Some(name) = body.get("name").and_then(Value::as_str) else {
                    continue;
                };
                if name != wanted {
                    continue;
                }
                let maker = body
                    .get("feature")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| "SolidCraft did not say what made a body".to_owned())?;
                owners.push(made_in.get(&maker).copied().flatten());
            }
            // A step of the whole design has no part; its name must mean one body.
            let own = match component(step) {
                Some(part) => owners.iter().all(|owner| *owner == Some(part)),
                None => owners.len() == 1,
            };
            if owners.is_empty() || !own {
                let row = json!({"id": step.get("id"), "name": step.get("name")});
                let why = format!(
                    "the body it names, \"{wanted}\", is not certainly a body of its own part"
                );
                failures.push((row, why));
                break;
            }
        }
    }
    Ok(failures)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::SolidCraftWriter;
    use dutchman_core::{Check, Mode, Report};

    /// Opens every design cleanly, and holds `bodies` before each step.
    #[derive(Debug)]
    struct Holding(Vec<Value>);

    impl SolidCraftEvaluator for Holding {
        fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
            Ok(json!({"bodies": [], "timeline": []}))
        }

        fn run(
            &self,
            _: &[u8],
            commands: &[Value],
            _: Duration,
            _: &str,
        ) -> Result<Vec<Value>, String> {
            Ok(commands.iter().map(|_| json!({"bodies": self.0})).collect())
        }
    }

    /// Two parts: the first imports a body, the second makes one and chamfers "Block".
    fn design() -> Vec<u8> {
        marked(3)
    }

    fn marked(marker: u64) -> Vec<u8> {
        crate::container::Container::empty()
            .finish(&json!({
                "marker": marker,
                "components": [{"id": 1}, {"id": 2}],
                "features": [
                    {"id": 10, "name": "Given", "type": "sketch", "component": 1},
                    {"id": 11, "name": "Block", "type": "extrude", "component": 2},
                    {"id": 12, "name": "Edge", "type": "chamfer", "component": 2,
                        "body": "Block"}
                ]
            }))
            .unwrap()
    }

    fn checked(bodies: Vec<Value>) -> (Check, usize) {
        let writer = SolidCraftWriter::new().evaluator(std::sync::Arc::new(Holding(bodies)));
        let mut report = Report::default();
        report.set_outcome(dutchman_core::Outcome {
            mode: Mode::History,
            check: Check::Verified,
            features: Vec::new(),
        });
        let bytes = writer.check_opening(design(), &mut report, None).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let document: Value =
            serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
        let steps = document["features"].as_array().unwrap().len();
        (report.outcome().unwrap().check.clone(), steps)
    }

    #[test]
    fn a_step_on_its_own_part_keeps_the_check() {
        let (check, steps) = checked(vec![json!({"name": "Block", "feature": 11})]);
        assert!(matches!(check, Check::Verified), "{check:?}");
        assert_eq!(steps, 3);
    }

    #[test]
    fn a_chamfer_on_the_wrong_part_is_removed_and_never_verified() {
        // The first part holds the name; SolidCraft renamed the second part's body.
        let (check, steps) = checked(vec![
            json!({"name": "Block", "feature": 10}),
            json!({"name": "Block (2)", "feature": 11}),
        ]);
        assert!(!matches!(check, Check::Verified), "{check:?}");
        assert_eq!(steps, 2);
    }

    #[test]
    fn a_name_that_differs_in_case_is_another_body() {
        let (check, steps) = checked(vec![
            json!({"name": "block", "feature": 10}),
            json!({"name": "Block", "feature": 11}),
        ]);
        assert!(matches!(check, Check::Verified), "{check:?}");
        assert_eq!(steps, 3);
    }

    #[test]
    fn only_a_name_that_could_mean_another_body_is_asked_about() {
        let stated = [(Some(2), "Block"), (Some(1), "Base")];
        assert!(certain("Block", Some(2), &stated, &["Block", "Base"]));
        // Gone by the end of the design.
        assert!(certain("Block", Some(2), &stated, &["Base"]));
        for finished in [
            &["Block", "block"][..],
            &["Block", "Block (2)"],
            &["Block (2)"],
        ] {
            assert!(
                !certain("Block", Some(2), &stated, finished),
                "{finished:?}"
            );
        }
        assert!(!certain("Base", Some(2), &stated, &[]));
    }

    #[test]
    fn steps_past_the_rollback_bar_are_not_asked_about() {
        let writer = SolidCraftWriter::new().evaluator(std::sync::Arc::new(Holding(vec![
            json!({"name": "Block", "feature": 10}),
        ])));
        let owners = check(
            writer
                .selected_evaluator(&writer.verification)
                .unwrap()
                .as_ref(),
            Duration::from_secs(1),
            &marked(2),
            &json!({"bodies": []}),
        );
        assert!(matches!(owners, Owners::Own));
    }

    #[test]
    fn a_step_that_repeats_a_named_step_acts_by_name() {
        let design = |suppressed: bool| {
            crate::container::Container::empty()
                .finish(&json!({
                    "components": [{"id": 1}, {"id": 2}],
                    "features": [
                        {"id": 10, "name": "Cut", "type": "extrude", "component": 1},
                        {"id": 11, "name": "Copy", "type": "mirror", "component": 2,
                            "features": ["Cut"], "suppressed": suppressed}
                    ]
                }))
                .unwrap()
        };
        assert!(acts_by_name(&design(false)));
        assert!(!acts_by_name(&design(true)));
    }

    #[test]
    fn names_that_cannot_be_read_are_not_verified() {
        let (check, steps) = checked(vec![json!({"name": "Block"})]);
        assert!(matches!(check, Check::Unverified(_)), "{check:?}");
        assert_eq!(steps, 3);
    }
}
