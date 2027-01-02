//! Deadline-limited checking of an immutable, already constructed archive.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dutchman_core::{Check, CheckLimit, FailedStep, Report, Severity, StepKind, UncheckedSteps};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{SolidCraftWriter, Verification};

// One launch checks up to 64 source features, preserving completed batches if a
// later launch reaches a limit. This is the existing rollback batch bound.
const BATCH: usize = crate::verify::checkpoints::LIMIT;
const MAX_FEATURES: usize = 100_000;
/// The most failed steps that get a loss of their own; the count names them all.
const NAMED_LOSSES: usize = 100;

/// The bytes that were opened, by their hash, and the answer.
#[derive(Clone, Debug)]
struct Opened {
    design: [u8; 32],
    /// The same design with the Parts library picture added, which no opening reads.
    pictured: Option<[u8; 32]>,
    answer: Value,
}

/// What the build's own opening says of a finished design.
#[derive(Debug, PartialEq)]
pub(crate) struct Built {
    pub(crate) answer: Value,
    /// Whether it was opened exactly as it is, and not before the picture was added.
    pub(crate) same: bool,
    /// How long the longest opening of the build took.
    pub(crate) took: Duration,
}

/// The answer the last opening check of a conversion got, with the hash of the bytes it opened.
/// Only an answer without a failed step is kept.
#[derive(Clone, Debug, Default)]
pub(crate) struct LastOpening {
    opened: Arc<Mutex<Option<Opened>>>,
    /// The longest opening of the conversion. A later one takes the bodies that an earlier one
    /// computed, so only the longest says what an opening from an empty store takes.
    longest: Arc<Mutex<Duration>>,
}

impl LastOpening {
    /// Notes that an opening of the build ran for `time`, whatever it answered.
    pub(crate) fn took(&self, time: Duration) {
        if let Ok(mut longest) = self.longest.lock() {
            *longest = time.max(*longest);
        }
    }

    pub(crate) fn keep(&self, design: &[u8], answer: Value) {
        if let Ok(mut last) = self.opened.lock() {
            *last = Some(Opened {
                design: Sha256::digest(design).into(),
                pictured: None,
                answer,
            });
        }
    }

    /// Notes that `pictured` is `design` with nothing but its picture added.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn picture_added(&self, design: &[u8], pictured: &[u8]) {
        let hash: [u8; 32] = Sha256::digest(design).into();
        if let Ok(mut last) = self.opened.lock() {
            if let Some(last) = last.as_mut().filter(|last| last.design == hash) {
                last.pictured = Some(Sha256::digest(pictured).into());
            }
        }
    }

    /// The answer, when it was for these bytes, with or without the picture.
    pub(crate) fn of(&self, design: &[u8]) -> Option<Built> {
        let hash: [u8; 32] = Sha256::digest(design).into();
        let last = self.opened.lock().ok()?.take()?;
        let same = last.design == hash;
        (same || last.pictured == Some(hash)).then_some(Built {
            answer: last.answer,
            same,
            took: self
                .longest
                .lock()
                .map_or(Duration::ZERO, |longest| *longest),
        })
    }
}

impl SolidCraftWriter {
    pub(crate) fn verify_written(
        &self,
        model: &dutchman_core::Model,
        bytes: &[u8],
        opening: &LastOpening,
        report: &mut Report,
        progress: Option<&dutchman_core::Progress<'_>>,
    ) {
        if crate::parameters_only(model) || crate::empty_assembly(model) {
            return;
        }
        if matches!(self.verification, Verification::Off) {
            return;
        }
        let mut verifier = self.clone();
        verifier.memory_skip = std::sync::Arc::new(std::sync::OnceLock::new());
        if let Some(initial) = self.memory_skip.get() {
            let _ = verifier.memory_skip.set(*initial);
        }
        let available = verifier.selected_evaluator(&verifier.verification);
        if matches!(&available, Err(crate::NoCli::NotFound(_)))
            && verifier.memory_refusal().is_none()
        {
            return;
        }
        let total_features = report.outcome().map_or(0, |outcome| {
            outcome
                .features
                .iter()
                .filter(|feature| !feature.output.ids.is_empty())
                .count()
        });
        let mut features: Vec<Value> = report
            .outcome()
            .into_iter()
            .flat_map(|outcome| &outcome.features)
            .filter(|feature| !feature.output.ids.is_empty())
            .take(MAX_FEATURES)
            .map(|feature| {
                json!({"source_id":feature.source_id,"name":feature.name,
                "output_ids":feature.output.ids,"status":"not_checked"})
            })
            .collect();
        // Sketches and datums build no body, so rolling back to each of them measures nothing of
        // its own. Opening the design replays them all and names one that fails, and a rollback
        // launch would compute the stored body once more only to say the same.
        let shapes: Vec<bool> = report
            .outcome()
            .into_iter()
            .flat_map(|outcome| &outcome.features)
            .filter(|feature| !feature.output.ids.is_empty())
            .map(|feature| changes_bodies(&feature.kind))
            .collect();
        let builds = shapes.contains(&true);
        let allowance = self.opening_timeout.unwrap_or(self.timeout);
        let mut started = dutchman_core::time::Instant::now();
        let announce = || {
            progress.map(|p| {
                p.step(
                    StepKind::Checking,
                    Some("saved design"),
                    Some(allowance),
                    Some(crate::work::TRANSPORT_STOP),
                )
            })
        };
        let mut checking = announce();
        let mut step = "saved design".to_owned();
        let mut failed: Vec<FailedStep> = Vec::new();
        let mut from_build = false;
        let mut empty = Vec::new();
        // Why it isn't known whether the design opens the same on another computer.
        let mut unconfirmed: Option<String> = None;
        let result = (|| -> Result<(), String> {
            if let Some(why) = verifier.memory_refusal() {
                return Err(format!("memory limit: {why}"));
            }
            let cli = available.map_err(|why| limit_reason(why.to_string(), started.elapsed()))?;
            let rolls = builds && cli.supports_measured_rollbacks();
            // The whole design first: only this shows whether every step rebuilds, so the time
            // must not be spent on the single steps before it.
            step = "saved design opening".to_owned();
            if let Some(why) = verifier.memory_refusal() {
                return Err(format!("memory limit: {why}"));
            }
            // A check without time left stays unfinished, also when an answer is at hand.
            let time = remaining(allowance, started)?;
            // The build's openings may have taken an imported body from SolidCraft's store,
            // where it is kept even when SolidCraft's check refused it.
            let built = opening.of(bytes);
            let steps_follow = rolls && !features.is_empty();
            let result = match built {
                // The file with its picture is opened by the check of its steps.
                Some(built) if (built.same || steps_follow) && cli.answers_alike(bytes) => {
                    from_build = true;
                    Some(built.answer)
                }
                // This opening computes every body again. Where the build's took longer than this
                // one may, asking would only run out of time.
                Some(built) if steps_follow && built.took > opening_limit(allowance) => {
                    unconfirmed = Some(format!(
                        "while it was built, SolidCraft took up to {:.0} s to open it, and the opening \
                         that would show it may take {:.0} s, so it was not started",
                        built.took.as_secs_f64().ceil(),
                        opening_limit(allowance).as_secs_f64()
                    ));
                    from_build = true;
                    Some(built.answer)
                }
                // The build saw every step rebuild. What is left to learn is whether another
                // computer sees the same, and that has a time of its own: the steps keep theirs.
                Some(built) if steps_follow => {
                    let opened = cli
                        .first_opening(bytes, opening_share(allowance), "saved design opening")
                        .map_err(|why| limit_reason(why, started.elapsed()));
                    started = dutchman_core::time::Instant::now();
                    drop(checking.take());
                    checking = announce();
                    match opened {
                        Err(why) if why.starts_with("time limit") => {
                            unconfirmed = Some(why);
                            from_build = true;
                            Some(built.answer)
                        }
                        opened => Some(opened?),
                    }
                }
                // The build has no answer for this design, so the opening gets the whole time.
                // The steps have the same again, whatever the opening took.
                _ => {
                    let opened = cli
                        .first_opening(bytes, time, "saved design opening")
                        .map_err(|why| limit_reason(why, started.elapsed()));
                    if steps_follow {
                        started = dutchman_core::time::Instant::now();
                        drop(checking.take());
                        checking = announce();
                    }
                    match opened {
                        Err(why) if steps_follow && why.starts_with("time limit") => {
                            unconfirmed = Some(why);
                            None
                        }
                        opened => Some(opened?),
                    }
                }
            };
            if let Some(result) = &result {
                failed = failed_steps(result);
                if shows_no_body(result) {
                    empty = shown_parts(model);
                }
                accepted(result)?;
            }
            if rolls {
                // Where SolidCraft keeps the design open for more questions, the batches after the
                // first take its opening. Side by side, each would compute every step again.
                let keeps = cli.keeps_openings();
                let workers = if keeps {
                    1
                } else {
                    self.checkpoint_workers(model, features.len().div_ceil(BATCH))
                };
                let mut opened = false;
                let mut chunks: Vec<(&mut [Value], &[bool])> = features
                    .chunks_mut(BATCH)
                    .zip(shapes.chunks(BATCH))
                    .collect();
                for window in chunks.chunks_mut(workers) {
                    step = window
                        .first()
                        .map_or_else(String::new, |(chunk, _)| batch_step(chunk));
                    if let Some(why) = verifier.memory_refusal() {
                        return Err(format!("memory limit: {why}"));
                    }
                    let remaining = remaining(allowance, started)?;
                    let scripts: Vec<_> = window
                        .iter()
                        .map(|(chunk, shapes)| rollbacks(chunk, shapes))
                        .collect();
                    let run = |script: &Result<Vec<Value>, String>| {
                        let script = script.as_ref().map_err(Clone::clone)?;
                        let label = "saved design checkpoints";
                        if keeps && opened {
                            cli.run_more(bytes, script, remaining, label)
                        } else {
                            cli.run(bytes, script, remaining, label)
                        }
                    };
                    let answers = match scripts.as_slice() {
                        [script] => vec![Some(run(script))],
                        scripts => {
                            dutchman_core::parallel::prepare_ordered(scripts, workers, |script| {
                                Ok::<_, String>(run(script))
                            })
                        }
                    };
                    opened = true;
                    // In the order of the steps: what a batch says counts only after the ones
                    // before it, as when they run one by one.
                    for ((chunk, _), answer) in window.iter_mut().zip(answers) {
                        step = batch_step(chunk);
                        let results = answer
                            .unwrap_or_else(|| Err("the evaluator stopped".to_owned()))
                            .map_err(|why| limit_reason(why, started.elapsed()))?;
                        if results.len() != chunk.len().saturating_mul(2) {
                            return Err("the evaluator did not return every checkpoint".to_owned());
                        }
                        for (feature, pair) in chunk.iter_mut().zip(results.as_chunks::<2>().0) {
                            for value in pair {
                                for one in failed_steps(value) {
                                    if !failed.contains(&one) {
                                        failed.push(one);
                                    }
                                }
                                accepted(value)?;
                            }
                            if let Some(fields) = feature.as_object_mut() {
                                fields.insert("status".to_owned(), json!("checked"));
                            }
                        }
                    }
                }
            } else {
                // Hosts without measured rollbacks can confirm the complete replay only.
                for feature in &mut features {
                    if let Some(fields) = feature.as_object_mut() {
                        fields.insert("status".to_owned(), json!("checked"));
                    }
                }
            }
            if total_features > MAX_FEATURES {
                return Err(format!(
                    "feature work limit reached after {MAX_FEATURES} source features"
                ));
            }
            Ok(())
        })();
        drop(checking);
        let limit = result.as_ref().err().map(|why| {
            if why.starts_with("time limit") {
                CheckLimit::Time
            } else if why.starts_with("memory limit") {
                CheckLimit::Memory
            } else {
                CheckLimit::Other
            }
        });
        let incomplete = result.err().map(|why| format!("Incomplete verification at {step}: {why}; the design was written as built; remaining features were not checked"));
        if let Some(why) = &incomplete {
            report.push_coded(
                Severity::Info,
                "verification",
                "verification/incomplete",
                why,
            );
        }
        // Before the failed steps are recorded: what they say about the check stands alone.
        let unconfirmed = unconfirmed.map(|why| {
            let steps = if incomplete.is_none() && failed.is_empty() {
                "; its steps were checked as they open here"
            } else {
                ""
            };
            format!("It isn't confirmed that this design opens the same on another computer: {why}{steps}")
        });
        if let Some(why) = &unconfirmed {
            report.push_coded(
                Severity::Info,
                "verification",
                "verification/opening-not-confirmed",
                why,
            );
        }
        let open: Vec<&str> = [&unconfirmed, &incomplete]
            .into_iter()
            .filter_map(|why| why.as_deref())
            .collect();
        let why = open.join("; ");
        if !why.is_empty() {
            report.revise_check(|check| match check {
                Check::Partial(previous) => Check::Partial(format!("{previous}; {why}")),
                Check::Flattened(previous) => Check::Flattened(format!("{previous}; {why}")),
                Check::Differs(previous) => Check::Differs(format!("{previous}; {why}")),
                _ => Check::Unverified(why.clone()),
            });
        }
        for one in failed.iter().take(NAMED_LOSSES) {
            report.push_coded(
                Severity::Degraded,
                &one.name,
                "verification/step-failed",
                format!(
                    "this step doesn't rebuild in the finished design: {}",
                    one.reason
                ),
            );
        }
        if !failed.is_empty() {
            report.record_failed_steps(failed);
        }
        if !empty.is_empty() {
            for part in empty {
                crate::missing::left_out(part, report);
            }
            report.record_opens_empty(true);
        }
        let checked = features
            .iter()
            .filter(|feature| feature.get("status").and_then(Value::as_str) == Some("checked"))
            .count();
        // A step that doesn't rebuild says more than how far the check came.
        report.record_unchecked_steps(limit.filter(|_| report.failed_steps().is_empty()).map(
            |limit| UncheckedSteps {
                count: total_features.saturating_sub(checked),
                total: total_features,
                limit,
            },
        ));
        report.record_verification_checks(
            json!({"subject":"saved design", "kind":"saved_design_replay",
            "status":if why.is_empty() {"complete"} else {"incomplete"},
            "opening":if unconfirmed.is_some() {"not_confirmed"} else if from_build {"from_build"} else {"own"},
            "step":step,"reason":(!why.is_empty()).then_some(why),"checked":checked,"not_checked":total_features.saturating_sub(checked),"features":features}),
        );
    }
}

impl SolidCraftWriter {
    /// How many batches of steps are checked at once. Each launch opens the whole design, so
    /// each needs the memory of one; without room for two they run one after the other.
    fn checkpoint_workers(&self, model: &dutchman_core::Model, batches: usize) -> usize {
        let needed = self.memory_budget.unwrap_or_else(|| {
            let (entities, bodies) =
                shown_parts(model)
                    .into_iter()
                    .fold((0u64, 0usize), |(entities, bodies), part| {
                        (
                            entities.saturating_add(dutchman_core::parts::entity_count(part)),
                            bodies.saturating_add(part.ir.geometry.bodies.len()),
                        )
                    });
            dutchman_core::parallel::part_peak_bytes(entities, bodies)
        });
        dutchman_core::parallel::workers_with_memory(
            self.threads,
            batches,
            needed,
            self.preparation_memory(),
        )
    }
}

/// How a batch of steps is named where its check stops.
fn batch_step(chunk: &[Value]) -> String {
    format!(
        "checkpoint batch starting at {}",
        chunk
            .first()
            .and_then(|feature| feature.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("checkpoint")
    )
}

/// Whether a step of this kind can change a body. Sketches and datums can't.
fn changes_bodies(kind: &str) -> bool {
    !matches!(kind, "sketch" | "spatial_sketch") && !kind.starts_with("datum")
}

/// The commands that roll the design back to each step of a batch and look at it there. After a
/// step that changes no body, the bodies are those of the step before, which were measured there
/// and are again after the next step that does: measuring them in between only takes time.
fn rollbacks(chunk: &[Value], shapes: &[bool]) -> Result<Vec<Value>, String> {
    let mut script = Vec::new();
    for (feature, &shape) in chunk.iter().zip(shapes) {
        let id = feature
            .get("output_ids")
            .and_then(Value::as_array)
            .and_then(|ids| ids.last())
            .and_then(Value::as_u64)
            .ok_or_else(|| "the saved feature has no checkpoint id".to_owned())?;
        script.push(json!({"command":"timeline.roll_to","params":{"feature":id}}));
        script.push(if shape {
            json!({"command":"document.inspect","params":{"measure":true}})
        } else {
            json!({"command":"document.inspect","params":{}})
        });
    }
    Ok(script)
}

/// The time of the opening that only asks whether another computer sees the same. With the grace
/// an opening gets beyond it, it takes at most half of what the check of the steps has.
fn opening_share(allowance: Duration) -> Duration {
    let half = allowance / 2;
    if allowance == Duration::MAX {
        allowance
    } else {
        half.saturating_sub(crate::evaluator::INSPECTION_TIME)
            .max(half / 2)
    }
}

/// The longest that opening can run: its share, with the grace an opening gets beyond it.
fn opening_limit(allowance: Duration) -> Duration {
    let share = opening_share(allowance);
    share.saturating_add(share.min(crate::evaluator::INSPECTION_TIME))
}

fn remaining(
    allowance: Duration,
    started: dutchman_core::time::Instant,
) -> Result<Duration, String> {
    allowance
        .checked_sub(started.elapsed())
        .filter(|time| !time.is_zero())
        .ok_or_else(|| limit_reason(crate::evaluator::ran_out(allowance), started.elapsed()))
}

/// `why`, with the limit that stopped the check `elapsed` after it started.
fn limit_reason(why: String, elapsed: Duration) -> String {
    if why.to_ascii_lowercase().contains("memory") {
        format!("memory limit: {why}")
    } else if crate::evaluator::out_of_time(&why) {
        format!(
            "time limit: {}",
            crate::evaluator::whole_check(why, elapsed)
        )
    } else {
        why
    }
}

/// The parts whose bodies the written design should show: each part that an assembly shows, at any
/// depth, or else the model itself. A design of sketches alone can store a sheet that is no body
/// of it and that no file could hold.
fn shown_parts(model: &dutchman_core::Model) -> Vec<&dutchman_core::Model> {
    // A part placed by several sub-assemblies is stored once, and looked at once.
    let mut seen = std::collections::HashSet::new();
    let mut found = Vec::new();
    let mut open = vec![model];
    while let Some(model) = open.pop() {
        if !seen.insert(std::ptr::from_ref(model)) {
            continue;
        }
        if let Some(assembly) = &model.assembly {
            let shown = assembly.placements.iter().filter(|placed| !placed.hidden);
            open.extend(shown.filter_map(|placed| assembly.parts.get(placed.part)));
        }
        let geometry = &model.ir.geometry;
        let own = !geometry.bodies.is_empty() && !geometry.faces.is_empty();
        if own && !crate::sketches_only(model) {
            found.push(model);
        }
    }
    // An assembly's own model can hold the bodies of its parts once more.
    if found.iter().any(|part| part.assembly.is_none()) {
        found.retain(|part| part.assembly.is_none());
    }
    found
}

/// Whether an evaluation says that the design has no body. One that lists none is no answer.
fn shows_no_body(value: &Value) -> bool {
    value
        .get("bodies")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty)
}

/// The active steps of an evaluation that SolidCraft says it can't rebuild.
fn failed_steps(value: &Value) -> Vec<FailedStep> {
    value
        .get("timeline")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| {
            !["rolled_back", "suppressed"]
                .iter()
                .any(|key| row.get(*key).and_then(Value::as_bool) == Some(true))
        })
        .filter_map(|row| {
            let reason = row.get("error").and_then(Value::as_str)?.trim();
            let name = row.get("name").and_then(Value::as_str);
            (!reason.is_empty()).then(|| FailedStep {
                name: name.unwrap_or("unnamed").to_owned(),
                reason: reason.to_owned(),
            })
        })
        .collect()
}

fn accepted(value: &Value) -> Result<(), String> {
    for key in ["error", "evaluation_failed"] {
        if let Some(why) = value.get(key).filter(|v| !v.is_null()) {
            return Err(format!("the evaluator could not complete the check: {why}"));
        }
    }
    if value.get("ok").and_then(Value::as_bool) == Some(false) {
        return Err("the evaluator refused the checkpoint".to_owned());
    }
    for row in value
        .get("timeline")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if row.get("rolled_back").and_then(Value::as_bool) == Some(true)
            || row.get("suppressed").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        if let Some(error) = row
            .get("error")
            .and_then(Value::as_str)
            .filter(|why| !why.is_empty())
        {
            return Err(format!(
                "feature {} did not replay: {error}",
                row.get("name").and_then(Value::as_str).unwrap_or("unnamed")
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_is_rolled_to_and_those_that_change_a_body_are_measured() {
        let kinds = ["sketch", "extrude", "spatial_sketch", "datum_plane", "hole"];
        let steps: Vec<Value> = (1..=kinds.len())
            .map(|id| json!({"output_ids": [100 + id, id]}))
            .collect();
        let shapes = kinds.map(changes_bodies);
        let script = rollbacks(&steps, &shapes).unwrap();
        let pairs = script.as_chunks::<2>().0;
        assert_eq!(script.len(), 2 * kinds.len());
        let rolled: Vec<_> = pairs
            .iter()
            .map(|pair| pair[0]["params"]["feature"].as_u64().unwrap())
            .collect();
        assert_eq!(rolled, [1, 2, 3, 4, 5]);
        assert!(pairs.iter().all(|pair| {
            pair[0]["command"] == "timeline.roll_to" && pair[1]["command"] == "document.inspect"
        }));
        let measured: Vec<_> = pairs
            .iter()
            .map(|pair| pair[1]["params"]["measure"] == true)
            .collect();
        assert_eq!(measured, [false, true, false, false, true]);
    }
}
