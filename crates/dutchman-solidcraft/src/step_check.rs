//! What SolidWorks files add to the step-by-step check, and how every kept step that builds a
//! body says whether it was compared.
//!
//! The comparison itself is the one of stored states ([`SolidCraftWriter::walk_states`]). It
//! runs on a Fusion history that is kept in part. A SolidWorks state is the whole part, so its
//! history is checked whole or in part, before the finished shape decides anything.
use std::collections::BTreeMap;
use std::time::Duration;

use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use dutchman_core::design_history::states::measures::{whole_step, Memo, StoredStep};
use dutchman_core::time::Instant;
use dutchman_core::{
    FeatureOutcome, FeatureStatus, Loss, Model, Report, Severity, ShapeCheck, NO_STORED_SOLID,
};
use serde_json::Value;

use crate::verify::states::Agreement;
use crate::{history, SolidCraftEvaluator, SolidCraftWriter};

const UNPROVEN: &str =
    "it is not proven that the stored state of this kind of file holds every body";
const FUSION_IN_PART: &str =
    "a Fusion step is compared only in a history kept in part, where its stored state can be read";
const FRAGMENT: &str =
    "the part is a slice of a file, whose stored solids can hold other parts too";
const CLASS_INFERRED: &str =
    "the reader inferred which records mark the file's stored states, so they are not proven";
const NO_BATCH: &str = "SolidCraft could not measure the steps in one run";
const NO_SINGLE_STATE: &str = "the file stores no single current solid for this step";
const BASE_FINAL: &str = "a base feature holds its body as the design ends";
const REAPPLIED: &str = "the feature re-applies to a body that already holds its result";
const IMPORTED: &str = "the step is an imported body";
const ROLLED_BACK: &str = "the step is past the rollback bar";
const NO_CLI: &str = "SolidCraft was not available to check the step";
const NO_MEMORY: &str = "there is not enough memory to compare the steps";
const UNMEASURED: &str = "the stored solid could not be measured";
const NO_ANSWER: &str = "the stored and rebuilt bodies could not be compared";
const OUT_OF_TIME: &str = "the time allowed for comparing steps ran out";
const LOOSE: &str = "nothing differs, but not closely enough to call it equal";
const UNSURE_DIFFERENCE: &str = "the difference does not count: the stored state may be short";

/// The reader's note that it chose the class of a SolidWorks file's marks by guesswork.
const INFERRED_CODE: &str = "sldprt/history.rollback-mark-class-inferred";

/// Whether the marks behind the stored states of the part `name` were so chosen. A loss that
/// names another part's file says nothing about this one.
pub(crate) fn class_inferred(losses: &[Loss], name: &str) -> bool {
    let own = format!("xref {name}: ");
    losses.iter().any(|loss| {
        loss.code.as_deref() == Some(INFERRED_CODE)
            && (!loss.detail.starts_with("xref ") || loss.detail.starts_with(&own))
    })
}

/// What limits the comparison of a history's stored states.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bound {
    /// No launch runs past this.
    pub(crate) deadline: Instant,
    /// Whether a step that one launch for many cannot answer gets a launch of its own.
    pub(crate) singles: bool,
}

/// Says of the steps at `unbatched` that no launch asked about them.
pub(crate) fn unbatched(checks: &mut Checks, steps: &[(u64, usize)], unbatched: &[usize]) {
    for (row, check) in checks {
        if unbatched
            .iter()
            .any(|&at| steps.get(at).is_some_and(|step| step.1 == *row))
        {
            *check = ShapeCheck::NotCompared(NO_BATCH);
        }
    }
}

/// How steps compared, by source row.
pub(crate) type Checks = Vec<(usize, ShapeCheck)>;

pub(crate) fn mark(mapping: &mut history::Mapping, checks: &[(usize, ShapeCheck)]) {
    for &(row, check) in checks {
        if let Some(feature) = mapping.features.get_mut(row) {
            feature.shape_check = Some(check);
        }
    }
}

/// Takes from a result that rebuilds no history what was said of its steps: it has none to
/// check, and inspection says nothing of them either. A step that differed still says why.
pub(crate) fn drop_unrebuilt(features: &mut [FeatureOutcome]) {
    for feature in features {
        if feature.shape_check != Some(ShapeCheck::Differs) {
            feature.shape_check = None;
        }
    }
}

/// The kept rows whose step is equal to its stored state.
pub(crate) fn equal_rows(mapping: &history::Mapping) -> impl Iterator<Item = usize> + '_ {
    mapping
        .features
        .iter()
        .enumerate()
        .filter(|(_, feature)| {
            feature.status == FeatureStatus::Mapped
                && feature.shape_check == Some(ShapeCheck::Equal)
        })
        .map(|(row, _)| row)
}

/// Whether every body step of `history` that stores body centers was already compared with its
/// stored state and none differed, so that rolling back once more to compare the centers would
/// ask the same question.
pub(crate) fn all_compared(features: &[FeatureOutcome], history: &history::History) -> bool {
    let row = |feature: &Value| history.sources.get(&feature.get("id")?.as_u64()?).copied();
    let body = || {
        history
            .features
            .iter()
            .filter(|feature| feature.get("type").and_then(Value::as_str) != Some("sketch"))
    };
    let centered: history::Confirmed = body()
        .filter(|feature| {
            feature
                .get("id")
                .and_then(Value::as_u64)
                .is_some_and(|id| history.stored_bodies.contains_key(&id))
        })
        .filter_map(row)
        .collect();
    !centered.is_empty()
        && body().all(|feature| {
            row(feature).is_some_and(|row| {
                centered.contains(&row)
                    && matches!(
                        features.get(row).and_then(|feature| feature.shape_check),
                        Some(ShapeCheck::Equal | ShapeCheck::NotCompared(LOOSE))
                    )
            })
        })
}

/// The source rows up to the last one compared equal: each kept one stays in the history.
pub(crate) fn held_rows(mapping: &history::Mapping) -> history::Confirmed {
    equal_rows(mapping)
        .last()
        .map_or_else(Default::default, |last| (0..=last).collect())
}

/// What the report says of each of `steps` that has a stored state. `differs` is the step the
/// history stops for.
pub(crate) fn checks(
    steps: &[(u64, usize)],
    stored: &BTreeMap<usize, StoredStep>,
    agreements: &[Agreement],
    differs: Option<usize>,
) -> Checks {
    steps
        .iter()
        .zip(agreements)
        .enumerate()
        .filter(|(_, ((_, row), _))| stored.contains_key(row))
        .map(|(at, ((_, row), agreement))| {
            let check = match agreement {
                Agreement::Matches { shape: true } => ShapeCheck::Equal,
                Agreement::Matches { shape: false } | Agreement::Compatible => {
                    ShapeCheck::NotCompared(LOOSE)
                }
                Agreement::Unknown => ShapeCheck::NotCompared(NO_ANSWER),
                Agreement::Differs(_) if differs == Some(at) => ShapeCheck::Differs,
                Agreement::Differs(_) => ShapeCheck::NotCompared(UNSURE_DIFFERENCE),
            };
            (*row, check)
        })
        .collect()
}

/// An evaluator whose launches all end by `deadline`.
#[derive(Debug)]
pub(crate) struct Until<'a> {
    pub(crate) evaluator: &'a dyn SolidCraftEvaluator,
    pub(crate) deadline: Instant,
}

impl Until<'_> {
    fn left(&self, timeout: Duration) -> Result<Duration, String> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            Err(OUT_OF_TIME.to_owned())
        } else {
            Ok(left.min(timeout))
        }
    }
}

impl SolidCraftEvaluator for Until<'_> {
    fn supports_measured_rollbacks(&self) -> bool {
        self.evaluator.supports_measured_rollbacks()
    }
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.evaluator.evaluate(design, self.left(timeout)?, label)
    }
    fn measure(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.evaluator.measure(design, self.left(timeout)?, label)
    }
    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.evaluator
            .run(design, commands, self.left(timeout)?, label)
    }
}

/// A step to compare: the last feature its row emitted, and the state stored after it.
type Step = (u64, EvaluationId);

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
            let body = feature.status == FeatureStatus::Mapped
                && !feature.kind.starts_with("datum")
                && !matches!(
                    feature.kind.as_str(),
                    "sketch"
                        | "spatial_sketch"
                        | "tree_node"
                        | "reference_image"
                        | "cosmetic_thread"
                );
            let state = feature
                .source_id
                .as_deref()
                .map_or(Err(NO_STORED_SOLID), &stored);
            body.then_some((row, feature, emitted, state))
        })
        .collect();
    // A base body written as the design ends, and all built on it, hold later changes that
    // a state stored before them does not.
    let base_final = features.iter().any(|feature| feature.final_body);
    rows.into_iter()
        .map(|(row, feature, (live, last), state)| {
            let step = match state {
                Err(why) => Err(why),
                Ok(_) if base_final => Err(BASE_FINAL),
                Ok(_) if !live => Err(ROLLED_BACK),
                Ok(_) if feature.reapplied => Err(REAPPLIED),
                Ok(state) => last.map(|id| (id, state)).ok_or(IMPORTED),
            };
            (row, step)
        })
        .collect()
}

/// The state the source stores right after its feature `source_id`, when it stores exactly
/// one current one for the configuration being converted and it is known to hold every body.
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
    match ir.source.as_ref().map(|source| source.format()) {
        // A SolidWorks state is the whole partition at that point.
        Some("sldprt") => {}
        // Which Fusion states say enough is decided where they are compared.
        Some("f3d") => return Err(FUSION_IN_PART),
        _ => return Err(UNPROVEN),
    }
    if found.next().is_some() || !matches!(evaluation.status, EvaluationStatus::Current) {
        return Err(NO_SINGLE_STATE);
    }
    if evaluation.native_ref.is_some() {
        return Err(UNPROVEN);
    }
    Ok(evaluation.id.clone())
}

impl SolidCraftWriter {
    /// Says of each kept step why it is not compared, and compares the steps of a SolidWorks
    /// history with their stored solids, cutting it where one differs. Returns whether it did.
    /// A Fusion history that is kept in part is compared later, which overwrites what is said
    /// here. `inferred`: [`class_inferred`].
    pub(crate) fn check_steps(
        &self,
        model: &Model,
        mapping: &mut history::Mapping,
        step: &str,
        report: &mut Report,
        inferred: bool,
        progress: Option<&dutchman_core::Progress<'_>>,
    ) -> bool {
        let Ok(history) = &mapping.result else {
            return false;
        };
        let whole = history.stop.is_none();
        let planned = plan(history, &mapping.features, |source| {
            let state = stored_state(&model.ir, source)?;
            if model.ir.fragment {
                Err(FRAGMENT)
            } else if inferred {
                Err(CLASS_INFERRED)
            } else {
                Ok(state)
            }
        });
        let mut wanted = Vec::new();
        let mut said = Checks::new();
        for (row, found) in planned {
            match found {
                Ok((_, state)) => {
                    wanted.push((row, state));
                    said.push((row, ShapeCheck::NotCompared(NO_CLI)));
                }
                Err(why) => said.push((row, ShapeCheck::NotCompared(why))),
            }
        }
        mark(mapping, &said);
        if wanted.is_empty() {
            return false;
        }
        // Without SolidCraft there is no rebuilt solid to compare with.
        let Ok(cli) = self.selected_evaluator(&self.verification) else {
            return false;
        };
        let all = |why| -> Checks {
            wanted
                .iter()
                .map(|(row, _)| (*row, ShapeCheck::NotCompared(why)))
                .collect()
        };
        // A whole history passes its other checks without this one, so it costs at most one
        // launch for many steps, never one a step.
        if whole && !cli.supports_measured_rollbacks() {
            mark(mapping, &all(NO_BATCH));
            return false;
        }
        if self.memory_refusal().is_some() {
            mark(mapping, &all(NO_MEMORY));
            return false;
        }
        let _measuring = progress.map(|p| p.measuring());
        // One allowance for all the steps, a quarter of the part's time limit for a whole
        // history. The stored solids take at most half, so that there is time to rebuild.
        let allowance = if whole {
            self.timeout / 4
        } else {
            self.timeout
        };
        let bound = Bound {
            deadline: Instant::now() + allowance,
            singles: !whole,
        };
        let measure_by = Instant::now() + allowance / 2;
        let limits = cadmpeg_core::decode::ResourceLimits::default();
        let mut memo = Memo::default();
        let mut stored = BTreeMap::new();
        for (row, state) in &wanted {
            let measured = if Instant::now() >= measure_by {
                Err(OUT_OF_TIME)
            } else {
                match model.ir.resolved_evaluation_state(state, &limits) {
                    Ok(state) if state.poses().is_empty() && state.instance_bodies().is_empty() => {
                        whole_step(&model.ir, state.records(), &mut memo)
                    }
                    _ => Err(UNMEASURED),
                }
            };
            match measured {
                Ok(measured) => {
                    stored.insert(*row, measured);
                    mark(mapping, &[(*row, ShapeCheck::NotCompared(NO_ANSWER))]);
                }
                Err(why) => mark(mapping, &[(*row, ShapeCheck::NotCompared(why))]),
            }
        }
        self.compare_steps(model, mapping, stored, step, report, bound)
    }

    /// Compares the replay after each step of the history with the bodies `stored` for its row,
    /// and cuts the history where one differs. Returns whether it did.
    fn compare_steps(
        &self,
        model: &Model,
        mapping: &mut history::Mapping,
        stored: BTreeMap<usize, StoredStep>,
        step: &str,
        report: &mut Report,
        bound: Bound,
    ) -> bool {
        let Ok(history) = &mut mapping.result else {
            return false;
        };
        history.stored_states = stored;
        let (walk, mut found) = self.walk_states(model, history, step, Some(bound));
        // Cutting the history changes none of the steps before the cut: they are compared once.
        history.stored_states.clear();
        if Instant::now() >= bound.deadline {
            for (_, check) in &mut found {
                if matches!(*check, ShapeCheck::NotCompared(why) if why == NO_ANSWER || why == NO_BATCH)
                {
                    *check = ShapeCheck::NotCompared(OUT_OF_TIME);
                }
            }
        }
        mark(mapping, &found);
        let Some((row, reason)) = walk.stop else {
            return false;
        };
        report.push_coded(
            Severity::Degraded,
            model.name.as_str(),
            "history/body-mismatch",
            &reason,
        );
        history::shorten(mapping, row, reason);
        true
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
    fn a_step_is_equal_only_on_a_confirmed_match_and_differs_only_where_the_history_stops() {
        let steps = [(1, 0), (2, 1), (3, 2), (4, 3), (5, 4)];
        let stored = [0, 1, 2, 3]
            .into_iter()
            .map(|row| (row, StoredStep::default()))
            .collect();
        let differs = || Agreement::Differs("box".to_owned());
        let agreements = [
            Agreement::Matches { shape: true },
            Agreement::Matches { shape: false },
            differs(),
            differs(),
            Agreement::Unknown,
        ];
        assert_eq!(
            checks(&steps, &stored, &agreements, Some(3)),
            [
                (0, ShapeCheck::Equal),
                (1, ShapeCheck::NotCompared(LOOSE)),
                (2, ShapeCheck::NotCompared(UNSURE_DIFFERENCE)),
                (3, ShapeCheck::Differs),
            ]
        );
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

    /// Rebuilds a 10 mm cube after every step, but half of one after the step `wrong`.
    #[derive(Debug, Default)]
    struct Rebuilds {
        batch: bool,
        wrong: u64,
        launches: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    fn cube(height: f64) -> Value {
        json!({"bodies": [{"volume_mm3": 100.0 * height, "center_of_mass": [5.0, 5.0, height / 2.0],
            "bbox": {"min": [0, 0, 0], "max": [10, 10, height]}}], "timeline": []})
    }

    impl SolidCraftEvaluator for Rebuilds {
        fn supports_measured_rollbacks(&self) -> bool {
            self.batch
        }
        fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
            self.launches
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(cube(10.0))
        }
        fn run(
            &self,
            _: &[u8],
            commands: &[Value],
            _: Duration,
            label: &str,
        ) -> Result<Vec<Value>, String> {
            self.launches
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if label != "checkpoints" {
                return Err("not asked of this evaluator".to_owned());
            }
            Ok(commands
                .iter()
                .step_by(2)
                .flat_map(|roll| {
                    let wrong = roll["params"]["feature"].as_u64() == Some(self.wrong);
                    [json!({"ok": true}), cube(if wrong { 5.0 } else { 10.0 })]
                })
                .collect())
        }
    }

    /// A whole history of three steps, the first with a profile SolidCraft has to confirm,
    /// and the 10 mm cube stored after each.
    fn whole_history() -> (Model, String, history::Mapping, BTreeMap<usize, StoredStep>) {
        use dutchman_core::design_history::states::measures::{MeasuredBody, StoredBox};
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../dutchman-core/tests/fixtures/generated_unit_cube.f3d");
        let model = dutchman_core::read(
            dutchman_core::Format::FusionArchive,
            &path,
            &mut Report::default(),
        )
        .unwrap();
        let step = crate::step::restate(&model, &mut Report::default()).unwrap();
        let mut steps = history::History {
            next_id: 4,
            ..Default::default()
        };
        for id in 1..=3 {
            steps
                .features
                .push(json!({"id": id, "type": "extrude", "name": format!("Edit {id}")}));
            steps.sources.insert(id, id as usize - 1);
        }
        steps.unconfirmed.insert(1);
        let writer = writer(Rebuilds::default());
        let mut mapping = history::map(&model, &mut Report::default(), writer.resolved_version());
        mapping.features = ["1", "2", "3"].map(|source| row(source, false)).to_vec();
        mapping.result = Ok(steps);
        let bounds = ([0.0; 3], [10.0; 3]);
        let stored = StoredStep {
            bodies: vec![MeasuredBody {
                id: "test:brep:body#1".to_owned(),
                bounds: Some(StoredBox {
                    outer: bounds,
                    inner: Some(bounds),
                }),
                faces: None,
                volume: Some((1000.0, 0.0)),
                centroid: Some(([5.0; 3], 0.0)),
                pieces: 1,
                as_it_ends: false,
            }],
            counted: true,
            complete: true,
            may_be_short: false,
        };
        let stored = (0..3).map(|row| (row, stored.clone())).collect();
        (model, step, mapping, stored)
    }

    fn writer(evaluator: Rebuilds) -> SolidCraftWriter {
        SolidCraftWriter::default()
            .target_version(Some(crate::SolidCraftVersion::default()))
            .evaluator(std::sync::Arc::new(evaluator))
    }

    fn shape_checks(mapping: &history::Mapping) -> Vec<Option<ShapeCheck>> {
        mapping.features.iter().map(|row| row.shape_check).collect()
    }

    #[test]
    fn a_difference_at_the_last_step_keeps_the_equal_steps_before_it() {
        let (model, step, mut mapping, stored) = whole_history();
        let writer = writer(Rebuilds {
            batch: true,
            wrong: 3,
            ..Rebuilds::default()
        });
        let bound = Bound {
            deadline: Instant::now() + writer.timeout,
            singles: false,
        };
        assert!(writer.compare_steps(
            &model,
            &mut mapping,
            stored,
            &step,
            &mut Report::default(),
            bound,
        ));
        let check = writer
            .partial(
                &model,
                &mut mapping,
                &step,
                None,
                &mut Report::default(),
                None,
            )
            .unwrap();
        assert!(matches!(check, crate::Check::Partial(_)), "{check:?}");
        // The first edit's profile is unconfirmed, and no body centers confirm it.
        assert_eq!(mapping.result.as_ref().unwrap().features.len(), 2);
        assert_eq!(
            shape_checks(&mapping),
            [
                Some(ShapeCheck::Equal),
                Some(ShapeCheck::Equal),
                Some(ShapeCheck::Differs)
            ]
        );
        assert_eq!(
            mapping
                .features
                .iter()
                .map(|row| row.status)
                .collect::<Vec<_>>(),
            [
                FeatureStatus::Mapped,
                FeatureStatus::Mapped,
                FeatureStatus::Blocked
            ]
        );
    }

    #[test]
    fn steps_are_not_compared_past_the_deadline_or_without_a_batch() {
        for (batch, late, why) in [(true, true, OUT_OF_TIME), (false, false, NO_BATCH)] {
            let (model, step, mut mapping, stored) = whole_history();
            let launches = std::sync::Arc::default();
            let writer = writer(Rebuilds {
                batch,
                wrong: 3,
                launches: std::sync::Arc::clone(&launches),
            });
            let wait = if late { Duration::ZERO } else { writer.timeout };
            let bound = Bound {
                deadline: Instant::now() + wait,
                singles: false,
            };
            assert!(!writer.compare_steps(
                &model,
                &mut mapping,
                stored,
                &step,
                &mut Report::default(),
                bound,
            ));
            assert_eq!(
                shape_checks(&mapping),
                [Some(ShapeCheck::NotCompared(why)); 3]
            );
            assert_eq!(launches.load(std::sync::atomic::Ordering::SeqCst), 0);
        }
    }
}
