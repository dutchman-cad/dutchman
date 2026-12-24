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

/// The hash of the bytes that were opened, and the answer.
type Opened = ([u8; 32], Value);

/// The answer the last opening check of a conversion got, with the hash of the bytes it opened.
/// Only an answer without a failed step is kept.
#[derive(Clone, Debug, Default)]
pub(crate) struct LastOpening(Arc<Mutex<Option<Opened>>>);

impl LastOpening {
    pub(crate) fn keep(&self, design: &[u8], answer: Value) {
        if let Ok(mut last) = self.0.lock() {
            *last = Some((Sha256::digest(design).into(), answer));
        }
    }

    /// The answer, when it was for exactly these bytes.
    pub(crate) fn of(&self, design: &[u8]) -> Option<Value> {
        let hash: [u8; 32] = Sha256::digest(design).into();
        let last = self.0.lock().ok()?.take()?;
        (last.0 == hash).then_some(last.1)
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
        let builds = report.outcome().is_some_and(|outcome| {
            outcome.features.iter().any(|feature| {
                !feature.output.ids.is_empty()
                    && !matches!(feature.kind.as_str(), "sketch" | "spatial_sketch")
                    && !feature.kind.starts_with("datum")
            })
        });
        let allowance = self.opening_timeout.unwrap_or(self.timeout);
        let started = dutchman_core::time::Instant::now();
        let _checking = progress.map(|p| {
            p.step(
                StepKind::Checking,
                Some("saved design"),
                Some(allowance),
                Some(crate::work::TRANSPORT_STOP),
            )
        });
        let mut step = "saved design".to_owned();
        let mut failed: Vec<FailedStep> = Vec::new();
        let mut from_build = false;
        let mut empty = false;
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
            let known = opening
                .of(bytes)
                .filter(|_| cli.answers_alike() && !may_import(bytes));
            let result = match known {
                Some(answer) => {
                    from_build = true;
                    answer
                }
                None => cli
                    .first_opening(bytes, time, "saved design opening")
                    .map_err(|why| limit_reason(why, started.elapsed()))?,
            };
            failed = failed_steps(&result);
            empty = has_bodies(model) && shows_no_body(&result);
            accepted(&result)?;
            if rolls {
                for chunk in features.chunks_mut(BATCH) {
                    step = format!(
                        "checkpoint batch starting at {}",
                        chunk
                            .first()
                            .and_then(|f| f.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or("checkpoint")
                    );
                    if let Some(why) = verifier.memory_refusal() {
                        return Err(format!("memory limit: {why}"));
                    }
                    let remaining = remaining(allowance, started)?;
                    let mut script = Vec::new();
                    for feature in chunk.iter() {
                        let id = feature
                            .get("output_ids")
                            .and_then(Value::as_array)
                            .and_then(|ids| ids.last())
                            .and_then(Value::as_u64)
                            .ok_or_else(|| "the saved feature has no checkpoint id".to_owned())?;
                        script.push(json!({"command":"timeline.roll_to","params":{"feature":id}}));
                        script
                            .push(json!({"command":"document.inspect","params":{"measure":true}}));
                    }
                    let results = cli
                        .run(bytes, &script, remaining, "saved design checkpoints")
                        .map_err(|why| limit_reason(why, started.elapsed()))?;
                    if results.len() != script.len() {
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
        if empty {
            crate::missing::left_out(model, report);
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
            "status":if incomplete.is_some() {"incomplete"} else {"complete"},
            "opening":if from_build {"from_build"} else {"own"},
            "step":step,"reason":incomplete,"checked":checked,"not_checked":total_features.saturating_sub(checked),"features":features}),
        );
    }
}

/// Whether the written design may hold a body that SolidCraft imports. The names of an
/// archive's files are not compressed, so a design with such a body always says so here.
fn may_import(design: &[u8]) -> bool {
    const BLOBS: &[u8] = b"blobs/";
    design.windows(BLOBS.len()).any(|part| part == BLOBS)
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

/// Whether the part has bodies with faces that the written design should show.
fn has_bodies(model: &dutchman_core::Model) -> bool {
    let geometry = &model.ir.geometry;
    !geometry.bodies.is_empty() && !geometry.faces.is_empty()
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
