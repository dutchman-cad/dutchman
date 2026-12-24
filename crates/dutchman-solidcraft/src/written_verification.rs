//! Deadline-limited checking of an immutable, already constructed archive.
use std::time::Duration;

use dutchman_core::{Check, CheckLimit, FailedStep, Report, Severity, StepKind, UncheckedSteps};
use serde_json::{json, Value};

use crate::{SolidCraftWriter, Verification};

// One launch checks up to 64 source features, preserving completed batches if a
// later launch reaches a limit. This is the existing rollback batch bound.
const BATCH: usize = crate::verify::checkpoints::LIMIT;
const MAX_FEATURES: usize = 100_000;
/// The most failed steps that get a loss of their own; the count names them all.
const NAMED_LOSSES: usize = 100;

impl SolidCraftWriter {
    pub(crate) fn verify_written(
        &self,
        model: &dutchman_core::Model,
        bytes: &[u8],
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
        // Why it isn't known whether the design opens the same on another computer.
        let mut unconfirmed: Option<String> = None;
        let mut empty = Vec::new();
        let result = (|| -> Result<(), String> {
            if let Some(why) = verifier.memory_refusal() {
                return Err(format!("memory limit: {why}"));
            }
            let cli = available.map_err(|why| limit_reason(why.to_string()))?;
            // The whole design first: only this shows whether every step rebuilds, so the time
            // must not be spent on the single steps before it.
            step = "saved design opening".to_owned();
            if let Some(why) = verifier.memory_refusal() {
                return Err(format!("memory limit: {why}"));
            }
            // On a first opening: SolidCraft keeps an imported body in its store even when its
            // own check refused it, and takes it from there without the check later.
            let rolls = cli.supports_measured_rollbacks() && !features.is_empty();
            let opened = cli
                .first_opening(
                    bytes,
                    remaining(allowance, started)?,
                    "saved design opening",
                )
                .map_err(limit_reason);
            match opened {
                // It may compute every imported body again. The steps then still get checked.
                Err(why) if rolls && why.starts_with("time limit") => unconfirmed = Some(why),
                opened => {
                    let result = opened?;
                    failed = failed_steps(&result);
                    if shows_no_body(&result) {
                        empty = shown_parts(model);
                    }
                    accepted(&result)?;
                }
            }
            if rolls {
                // The steps have a time of their own, whatever the opening took.
                started = dutchman_core::time::Instant::now();
                drop(checking.take());
                checking = announce();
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
                        .map_err(limit_reason)?;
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
        if let Some(outcome) = report.outcome_mut().filter(|_| !why.is_empty()) {
            outcome.check = match &outcome.check {
                Check::Partial(previous) => Check::Partial(format!("{previous}; {why}")),
                Check::Flattened(previous) => Check::Flattened(format!("{previous}; {why}")),
                Check::Differs(previous) => Check::Differs(format!("{previous}; {why}")),
                _ => Check::Unverified(why.clone()),
            };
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
            "step":step,"reason":(!why.is_empty()).then_some(why),"checked":checked,"not_checked":total_features.saturating_sub(checked),"features":features}),
        );
    }
}

fn remaining(
    allowance: Duration,
    started: dutchman_core::time::Instant,
) -> Result<Duration, String> {
    allowance
        .checked_sub(started.elapsed())
        .filter(|time| !time.is_zero())
        .ok_or_else(|| "time limit reached".to_owned())
}

fn limit_reason(why: String) -> String {
    let lower = why.to_ascii_lowercase();
    if lower.contains("memory") {
        format!("memory limit: {why}")
    } else if lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("time limit")
    {
        format!("time limit: {why}")
    } else {
        why
    }
}

/// The parts whose bodies the written design should show: each part that an assembly shows, at any
/// depth, or else the model itself. A design of sketches alone can store a sheet that is no body
/// of it and that no file could hold.
fn shown_parts(model: &dutchman_core::Model) -> Vec<&dutchman_core::Model> {
    let mut found = Vec::new();
    if let Some(assembly) = &model.assembly {
        let placed: std::collections::BTreeSet<usize> = assembly
            .placements
            .iter()
            .filter(|placement| !placement.hidden)
            .map(|placement| placement.part)
            .collect();
        let parts = placed.iter().filter_map(|part| assembly.parts.get(*part));
        found.extend(parts.flat_map(shown_parts));
    }
    let geometry = &model.ir.geometry;
    let own = !geometry.bodies.is_empty() && !geometry.faces.is_empty();
    if found.is_empty() && own && !crate::sketches_only(model) {
        found.push(model);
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
