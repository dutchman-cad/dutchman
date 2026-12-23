//! Compares every kept step that changes a body with the solid the source stores right after
//! it, and cuts the history before the first that differs.
//!
//! The finished shape cannot do this: a partial history ends in the imported final shape, and
//! later features can hide an earlier wrong one.
use std::collections::BTreeMap;

use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use dutchman_core::time::Instant;
use dutchman_core::{
    FeatureOutcome, FeatureStatus, Model, Report, Severity, ShapeCheck, NO_STORED_SOLID,
    UNPROVEN_STORED_STATE,
};
use serde_json::Value;

use crate::verify::steps::{self, Measures, StepShape};
use crate::{history, through_last, Live, SolidCraftWriter};

const NO_SINGLE_STATE: &str = "the file stores no single current solid for this step";
const BASE_FINAL: &str = "a base feature holds its body as the design ends";
const REAPPLIED: &str = "the feature re-applies to a body that already holds its result";
const IMPORTED: &str = "the step is an imported body";
const ROLLED_BACK: &str = "the step is past the rollback bar";
const NO_CLI: &str = "SolidCraft was not available to check the step";
const NO_ROLLBACKS: &str = "this SolidCraft cannot measure each step here";
const NO_MEMORY: &str = "there is not enough memory to compare the steps";
const NOT_WRITTEN: &str = "the steps could not be written for SolidCraft";

/// A step to compare: the last feature its row emitted, and the state stored after it.
type Step = (u64, EvaluationId);

/// Whether a source feature of this kind builds or changes a body.
pub(crate) fn changes_bodies(kind: &str) -> bool {
    !kind.starts_with("datum")
        && !matches!(
            kind,
            "sketch" | "spatial_sketch" | "tree_node" | "reference_image" | "cosmetic_thread"
        )
}

/// Each kept source row that builds or changes a body, in order, with what to compare it by
/// or why there is nothing to compare. `stored` gives the state the file stores after a
/// source feature.
fn plan(
    history: &history::History,
    features: &[FeatureOutcome],
    stored: impl Fn(&str) -> Result<EvaluationId, &'static str>,
) -> Vec<(usize, Result<Step, &'static str>)> {
    let live = history.live_features().len();
    // By row: whether a feature of it is live, and the last live one that is no import.
    let mut rows = BTreeMap::<usize, (bool, Option<u64>)>::new();
    for (index, feature) in history.features.iter().enumerate() {
        let kind = feature.get("type").and_then(Value::as_str);
        if kind == Some("sketch")
            || feature.get("suppressed").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        let Some(id) = feature.get("id").and_then(Value::as_u64) else {
            continue;
        };
        let Some(&row) = history.sources.get(&id) else {
            continue;
        };
        let entry = rows.entry(row).or_default();
        if index < live {
            entry.0 = true;
            if kind != Some("import") {
                entry.1 = Some(id);
            }
        }
    }
    let rows: Vec<_> = rows
        .into_iter()
        .filter_map(|(row, emitted)| {
            let feature = features.get(row)?;
            let body = feature.status == FeatureStatus::Mapped && changes_bodies(&feature.kind);
            let state = feature
                .source_id
                .as_deref()
                .map_or(Err(NO_STORED_SOLID), &stored);
            body.then_some((row, feature, emitted, state))
        })
        .collect();
    // A file with no state that could ever be compared says only that, row by row.
    let comparable = rows.iter().any(
        |row| !matches!(row.3, Err(why) if why == NO_STORED_SOLID || why == UNPROVEN_STORED_STATE),
    );
    // A base body written as the design ends, and all built on it, hold later changes that
    // a state stored before them does not.
    let base_final = features.iter().any(|feature| feature.final_body);
    rows.into_iter()
        .map(|(row, feature, (live, last), state)| {
            let step = if let (false, Err(why)) = (comparable, &state) {
                Err(*why)
            } else if base_final {
                Err(BASE_FINAL)
            } else if !live {
                Err(ROLLED_BACK)
            } else if feature.reapplied {
                Err(REAPPLIED)
            } else {
                match last {
                    None => Err(IMPORTED),
                    Some(id) => state.map(|state| (id, state)),
                }
            };
            (row, step)
        })
        .collect()
}

/// The state the source stores right after its feature `source_id`, when it stores exactly
/// one current one for the configuration being converted and it holds every body.
fn stored_state(ir: &cadmpeg_ir::CadIr, source_id: &str) -> Result<EvaluationId, &'static str> {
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
    let evaluation = found.next().ok_or(NO_STORED_SOLID)?;
    if found.next().is_some() || !matches!(evaluation.status, EvaluationStatus::Current) {
        return Err(NO_SINGLE_STATE);
    }
    // A SolidWorks state is the whole partition at that point. A Fusion state can omit
    // bodies, and a FreeCAD state is made of one Body's shape, so comparing either with the
    // whole rebuilt design could fail a right step.
    let whole = ir
        .source
        .as_ref()
        .is_some_and(|source| source.format() == "sldprt");
    if !whole || evaluation.native_ref.is_some() {
        return Err(UNPROVEN_STORED_STATE);
    }
    Ok(evaluation.id.clone())
}

fn mark(mapping: &mut history::Mapping, row: usize, check: ShapeCheck) {
    if let Some(feature) = mapping.features.get_mut(row) {
        feature.shape_check = Some(check);
    }
}

/// Says how many of the kept `features` were not compared, when some step of the file was
/// or could have been. A step whose stored state is not proven whole is not counted.
pub(crate) fn note_uncompared(features: &[FeatureOutcome], model: &Model, report: &mut Report) {
    let could = features.iter().any(|feature| {
        feature.shape_check.is_some_and(|check| {
            !matches!(check, ShapeCheck::NotCompared(why)
                if why == NO_STORED_SOLID || why == UNPROVEN_STORED_STATE)
        })
    });
    let count = features
        .iter()
        .filter(|feature| {
            feature.status == FeatureStatus::Mapped
                && matches!(feature.shape_check, Some(ShapeCheck::NotCompared(why))
                    if why != UNPROVEN_STORED_STATE)
        })
        .count();
    if could && count > 0 {
        report.push_coded(
            Severity::Info,
            model.name.as_str(),
            "history/steps-not-compared",
            format!(
                "{count} kept feature{} not compared with the solids the file stores after \
                 each step",
                if count == 1 { " was" } else { "s were" }
            ),
        );
    }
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
        let planned = plan(history, &mapping.features, |source| {
            stored_state(&model.ir, source)
        });
        let mut wanted = Vec::new();
        for (row, found) in planned {
            match found {
                Ok((id, state)) => wanted.push((row, id, state)),
                Err(why) => mark(mapping, row, ShapeCheck::NotCompared(why)),
            }
        }
        if wanted.is_empty() {
            return false;
        }
        let rows: Vec<usize> = wanted.iter().map(|(row, ..)| *row).collect();
        let all = |mapping: &mut history::Mapping, why: &'static str| {
            for &row in &rows {
                mark(mapping, row, ShapeCheck::NotCompared(why));
            }
        };
        all(mapping, NO_CLI);
        // Without SolidCraft there is no rebuilt solid to measure.
        let Ok(cli) = self.selected_evaluator(&self.verification) else {
            return false;
        };
        if !cli.supports_measured_rollbacks() {
            all(mapping, NO_ROLLBACKS);
            return false;
        }
        if self.memory_refusal().is_some() {
            all(mapping, NO_MEMORY);
            return false;
        }
        let _measuring = progress.map(|p| p.measuring());
        // One allowance for all the steps: the stored solids and the rebuilt ones.
        let deadline = Instant::now() + self.timeout;
        // The stored solids take at most half, so that there is time to rebuild the steps.
        let measure_by = Instant::now() + self.timeout / 2;
        let limits = cadmpeg_core::decode::ResourceLimits::default();
        let mut memo = Measures::default();
        let mut stored = Vec::new();
        for (row, id, state) in wanted {
            let solids = if Instant::now() >= measure_by {
                Err(steps::OUT_OF_TIME)
            } else {
                match model.ir.resolved_evaluation_state(&state, &limits) {
                    Ok(state) if state.poses().is_empty() && state.instance_bodies().is_empty() => {
                        steps::measure_state(state.records(), model.ir.tolerances, &mut memo)
                    }
                    _ => Err(steps::UNMEASURED),
                }
            };
            match solids {
                Ok(solids) => stored.push((row, id, solids)),
                Err(why) => mark(mapping, row, ShapeCheck::NotCompared(why)),
            }
        }
        if stored.is_empty() {
            return false;
        }
        if self.memory_refusal().is_some() {
            all(mapping, NO_MEMORY);
            return false;
        }
        let ids: Vec<u64> = stored.iter().map(|(_, id, _)| *id).collect();
        let Ok(history) = &mapping.result else {
            return false;
        };
        let prefix = through_last(history, &ids);
        // The check that follows reports a history that cannot be written.
        let Ok(design) = self.history_design(
            model,
            prefix.as_ref().unwrap_or(history),
            step,
            Live::History,
            false,
        ) else {
            for (row, ..) in stored {
                mark(mapping, row, ShapeCheck::NotCompared(NOT_WRITTEN));
            }
            return false;
        };
        let rebuilt = steps::rolled_back(cli.as_ref(), self.timeout, deadline, &design, &ids);
        let mut unchanged = steps::unchanged_steps(history, &mapping.features, &stored, &rebuilt);
        for (row, id, solids) in stored {
            // Asked first: a small change is within what the comparison allows.
            let shape = match (unchanged.remove(&row), rebuilt.get(&id)) {
                (Some(why), _) => StepShape::Differs(why),
                (None, Some(Ok(inspected))) => steps::compare(&solids, inspected),
                (None, Some(Err(why))) => StepShape::NotCompared(*why),
                (None, None) => StepShape::NotCompared(steps::NO_ANSWER),
            };
            match shape {
                StepShape::Equal => mark(mapping, row, ShapeCheck::Equal),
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
                    mark(mapping, row, ShapeCheck::Differs);
                    return true;
                }
                StepShape::NotCompared(why) => mark(mapping, row, ShapeCheck::NotCompared(why)),
            }
        }
        false
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(source: &str, final_body: bool) -> FeatureOutcome {
        FeatureOutcome {
            source_id: Some(source.to_owned()),
            selected_face_ids: Vec::new(),
            fillet_order_evidence: None,
            blend_diagnostics: Vec::new(),
            output: Default::default(),
            name: None,
            kind: "extrude".to_owned(),
            status: FeatureStatus::Mapped,
            reason: None,
            ordinal: None,
            variant: None,
            profile_unverified: false,
            body_unchecked: false,
            shape_check: None,
            reapplied: false,
            final_body,
            inferred: None,
        }
    }

    fn history(types: &[&str]) -> history::History {
        history::History {
            features: types
                .iter()
                .enumerate()
                .map(|(id, kind)| json!({"id": id, "type": kind}))
                .collect(),
            sources: (0..types.len()).map(|row| (row as u64, row)).collect(),
            ..Default::default()
        }
    }

    fn state(source: &str) -> Result<EvaluationId, &'static str> {
        EvaluationId::mint(format!("test:design:evaluation#{source}")).map_err(|_| NO_STORED_SOLID)
    }

    fn reasons(planned: Vec<(usize, Result<Step, &'static str>)>) -> Vec<Option<&'static str>> {
        planned.into_iter().map(|(_, step)| step.err()).collect()
    }

    #[test]
    fn a_base_body_held_as_the_design_ends_leaves_every_step_uncompared() {
        // The base feature is written as an import, and a later step is an ordinary one.
        let history = history(&["import", "extrude"]);
        let plain = [row("1", false), row("2", false)];
        assert_eq!(
            reasons(plan(&history, &plain, state)),
            [Some(IMPORTED), None]
        );
        let held = [row("1", true), row("2", false)];
        assert_eq!(
            reasons(plan(&history, &held, state)),
            [Some(BASE_FINAL), Some(BASE_FINAL)]
        );
        // With nothing stored, that is all that is said.
        assert_eq!(
            reasons(plan(&history, &held, |_| Err(NO_STORED_SOLID))),
            [Some(NO_STORED_SOLID), Some(NO_STORED_SOLID)]
        );
    }

    #[test]
    fn a_file_with_no_provable_state_says_so_on_every_row() {
        let history = history(&["import", "extrude"]);
        let rows = [row("1", true), row("2", false)];
        assert_eq!(
            reasons(plan(&history, &rows, |_| Err(UNPROVEN_STORED_STATE))),
            [Some(UNPROVEN_STORED_STATE), Some(UNPROVEN_STORED_STATE)]
        );
    }

    #[test]
    fn the_note_counts_only_steps_that_could_be_compared() {
        let model = Model {
            ir: cadmpeg_ir::CadIr::empty(),
            name: "part".to_owned(),
            fidelity: None,
            source_file: None,
            assembly: None,
            source_step: None,
            merge_bodies: false,
            openscad: None,
            configuration_geometry: Default::default(),
        };
        let noted = |checks: &[ShapeCheck]| {
            let rows: Vec<_> = checks
                .iter()
                .map(|&check| {
                    let mut row = row("1", false);
                    row.shape_check = Some(check);
                    row
                })
                .collect();
            let mut report = Report::default();
            note_uncompared(&rows, &model, &mut report);
            report.losses().first().map(|loss| loss.detail.clone())
        };
        let unproven = ShapeCheck::NotCompared(UNPROVEN_STORED_STATE);
        let none = ShapeCheck::NotCompared(NO_STORED_SOLID);
        assert_eq!(noted(&[unproven, none]), None);
        assert_eq!(noted(&[ShapeCheck::Equal, unproven]), None);
        let detail = noted(&[ShapeCheck::Equal, unproven, none]).unwrap();
        assert!(detail.starts_with("1 kept feature was"), "{detail}");
    }

    #[test]
    fn a_step_past_the_rollback_bar_is_not_compared() {
        let mut history = history(&["extrude", "extrude"]);
        history.marker = Some(1);
        let rows = [row("1", false), row("2", false)];
        assert_eq!(
            reasons(plan(&history, &rows, state)),
            [None, Some(ROLLED_BACK)]
        );
    }
}
