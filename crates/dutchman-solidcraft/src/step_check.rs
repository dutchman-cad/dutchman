//! Compares every kept step that changes a body with the solid the source stores right after
//! it, and cuts the history before the first that differs.
//!
//! The finished shape cannot do this: a partial history ends in the imported final shape, and
//! later features can hide an earlier wrong one.
use std::collections::BTreeMap;

use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use dutchman_core::{FeatureStatus, Model, Report, Severity, ShapeCheck};
use serde_json::Value;

use crate::verify::steps::{self, Solid, StepShape};
use crate::{history, through_last, Live, SolidCraftWriter};

/// The last feature each kept source row that builds or changes a body emitted, by row: the
/// source states its bodies only after the whole row.
fn steps_of(history: &history::History) -> BTreeMap<usize, u64> {
    history
        .features
        .iter()
        .filter(|feature| {
            !matches!(
                feature.get("type").and_then(Value::as_str),
                Some("sketch" | "import")
            ) && feature.get("suppressed").and_then(Value::as_bool) != Some(true)
        })
        .filter_map(|feature| {
            let id = feature.get("id").and_then(Value::as_u64)?;
            Some((*history.sources.get(&id)?, id))
        })
        .collect()
}

/// The solids the source stores right after its feature `source_id`, when it stores exactly
/// one current state of them for the configuration being converted.
fn stored_solids(ir: &cadmpeg_ir::CadIr, source_id: &str) -> Option<Vec<Solid>> {
    let mut found = ir.design.evaluations.iter().filter(|evaluation| {
        evaluation.content.is_some()
            && matches!(&evaluation.of,
                Evaluated::State(Position::After(Member::Feature(feature)))
                    if feature.as_str() == source_id)
            && ir.design.scopes.iter().any(|scope| {
                scope.definition == evaluation.scope
                    && scope.active_configuration == evaluation.configuration
            })
    });
    let evaluation = found.next()?;
    // A state known only by a source reference may bind finished geometry to an earlier
    // body, which would fail a right step.
    if found.next().is_some()
        || evaluation.native_ref.is_some()
        || !matches!(evaluation.status, EvaluationStatus::Current)
    {
        return None;
    }
    let limits = cadmpeg_core::decode::ResourceLimits::default();
    let state = ir.resolved_evaluation_state(&evaluation.id, &limits).ok()?;
    if !state.poses().is_empty() || !state.instance_bodies().is_empty() {
        return None;
    }
    let mut empty = cadmpeg_ir::CadIr::empty();
    empty.tolerances = ir.tolerances;
    steps::measure_state(state.records().clone(), empty)
}

impl SolidCraftWriter {
    /// Marks each kept step's [`ShapeCheck`] and, when one differs from its stored solid,
    /// cuts the history before it. Returns whether it did. A step with no stored solid, or
    /// that cannot be measured on either side, stops nothing.
    pub(crate) fn check_steps(
        &self,
        model: &Model,
        mapping: &mut history::Mapping,
        step: &str,
        report: &mut Report,
        progress: Option<&dutchman_core::Progress<'_>>,
    ) -> bool {
        let Ok(history) = &mapping.result else {
            return false;
        };
        let rows = steps_of(history);
        for row in rows.keys() {
            if let Some(feature) = mapping.features.get_mut(*row) {
                feature.shape_check = Some(ShapeCheck::NotCompared);
            }
        }
        // Without SolidCraft there is no rebuilt solid to measure.
        let Ok(cli) = self.selected_evaluator(&self.verification) else {
            return false;
        };
        if !cli.supports_measured_rollbacks() || self.memory_refusal().is_some() {
            return false;
        }
        let _measuring = progress.map(|p| p.measuring());
        let mut stored = Vec::new();
        for (&row, &id) in &rows {
            let Some(feature) = mapping.features.get(row) else {
                continue;
            };
            // A base body written as the design ends, and all built on it, hold later
            // changes that the state stored at this point does not.
            if feature.final_body {
                break;
            }
            if feature.reapplied || feature.status != FeatureStatus::Mapped {
                continue;
            }
            if let Some(solids) = feature
                .source_id
                .as_deref()
                .and_then(|source| stored_solids(&model.ir, source))
            {
                stored.push((row, id, solids));
            }
        }
        if stored.is_empty() || self.memory_refusal().is_some() {
            return false;
        }
        let ids: Vec<u64> = stored.iter().map(|(_, id, _)| *id).collect();
        let prefix = through_last(history, &ids);
        // The check that follows reports a history that cannot be written.
        let Ok(design) = self.history_design(
            model,
            prefix.as_ref().unwrap_or(history),
            step,
            Live::History,
            false,
        ) else {
            return false;
        };
        let rebuilt = steps::rolled_back(cli.as_ref(), self.timeout, &design, &ids);
        let mut unchanged = steps::unchanged_steps(history, &rows, &stored, &rebuilt);
        for (row, id, solids) in stored {
            let Some(inspected) = rebuilt.get(&id) else {
                continue;
            };
            // Asked first: a small change is within what the comparison allows.
            let shape = unchanged
                .remove(&row)
                .map_or_else(|| steps::compare(&solids, inspected), StepShape::Differs);
            match shape {
                StepShape::Equal => {
                    if let Some(feature) = mapping.features.get_mut(row) {
                        feature.shape_check = Some(ShapeCheck::Equal);
                        // The stored solid proves the region that was chosen.
                        feature.profile_unverified = false;
                    }
                }
                StepShape::Differs(reason) => {
                    let name = mapping
                        .features
                        .get(row)
                        .and_then(|feature| feature.name.as_deref())
                        .unwrap_or("Unnamed step");
                    report.push_coded(
                        Severity::Degraded,
                        model.name.as_str(),
                        "history/body-mismatch",
                        format!("{name}: {reason}"),
                    );
                    history::shorten(mapping, row, reason);
                    if let Some(feature) = mapping.features.get_mut(row) {
                        feature.shape_check = Some(ShapeCheck::Differs);
                    }
                    return true;
                }
                StepShape::NotCompared => {}
            }
        }
        false
    }
}
