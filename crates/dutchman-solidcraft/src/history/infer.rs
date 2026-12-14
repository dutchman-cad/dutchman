//! Selections the source does not record, inferred by measuring candidates in SolidCraft.
//!
//! Two plausible readings of an unresolved sketch pick come first, each admitted by the
//! source body check as soon as one passes. When neither does, every region of the sketch
//! the pick can name is rebuilt in SolidCraft and measured against the source; the one
//! candidate that matches is kept, and a tie or no match keeps the refusal.

use dutchman_core::time::Instant;
use std::time::Duration;

use super::{describe, map_feature, profile, stored_body_centers, Context, History, Mapped};
use dutchman_core::{Inferred, InferredAgainst, InferredSelection, Report, Severity};
use serde_json::{json, Value};

/// What measuring one candidate's replay against the source found.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Fit {
    /// It matches within the check's tolerances.
    Matches(Measure),
    /// It replays, and does not match.
    Differs(String),
    /// It could not be measured (no SolidCraft, a timeout, nothing stored to compare with).
    Unknown,
}

/// How a matching candidate was measured.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Measure {
    pub(crate) against: InferredAgainst,
    /// The candidate's solid and the source's compared directly, when asked for and possible.
    pub(crate) deviation: Option<crate::verify::Deviation>,
}

/// The measurement the writer supplies: the existing body comparison (body count, box,
/// volume and area against the source's final shape, or the centres of the bodies the source
/// stores after the feature). `final_state` means no later active feature builds geometry, so
/// the final source is also this feature's state; `compare` also loads the source's solid
/// beside the replay, when it has one body, for the distance between their surfaces.
pub(crate) trait Host {
    /// Compare the complete candidate state with its own stored result, including surfaces.
    fn result_fit(&mut self, _feature: &Value, _prefix: &History, _budget: Duration) -> Fit {
        Fit::Unknown
    }

    /// Volume of the uniquely bound stored result body, measured by the kernel.
    fn result_volume(&mut self, _feature: &Value, _budget: Duration) -> Option<f64> {
        None
    }

    /// Complete final-body measurements and a surface comparison for every body.
    fn extent_fit(&mut self, _prefix: &History, _budget: Duration) -> Fit {
        Fit::Unknown
    }

    fn fit(
        &mut self,
        prefix: &History,
        stored: Option<&[crate::verify::StoredBody]>,
        final_state: bool,
        compare: bool,
    ) -> Fit;

    /// Measure with one remaining budget shared by every evaluator call for this candidate.
    fn fit_bounded(
        &mut self,
        prefix: &History,
        stored: Option<&[crate::verify::StoredBody]>,
        final_state: bool,
        _budget: Duration,
    ) -> Fit {
        self.fit(prefix, stored, final_state, true)
    }

    /// Count SolidCraft's regions within the feature's remaining discovery budget.
    /// Centroids alone cannot prove selections for these regions.
    fn regions(&mut self, _prefix: &History, _sketch: u64, _budget: Duration) -> Option<usize> {
        None
    }
}

/// Planning measures nothing: every candidate is unknown, so the refusal stands.
pub(crate) struct Unmeasured;

impl Host for Unmeasured {
    fn fit(
        &mut self,
        _: &History,
        _: Option<&[crate::verify::StoredBody]>,
        _: bool,
        _: bool,
    ) -> Fit {
        Fit::Unknown
    }
}

/// The measuring host, as the mapper takes it.
pub(crate) type Check<'a> = dyn Host + 'a;

const UNCONFIRMED: &str =
    "its inferred profile region could not be confirmed by the source body check";

/// Regions measured for one feature, at most. Each costs one SolidCraft replay of the history
/// up to the feature; the pull request that set this gives the measurements.
pub(crate) const MAX_CANDIDATES: usize = 24;

/// The time discovering, mapping and measuring candidates of one feature may take,
/// beyond which the feature keeps its refusal.
pub(crate) const MEASURE_BUDGET: Duration = Duration::from_secs(120);
pub(super) const EXTENT_PLANES: usize = 8;

/// None means the ordinary mapping applies. Every trial has its own mapping state and
/// report, so a refused candidate cannot leave names, parameters, or helper sketches behind.
pub(super) fn map(
    feature: &Value,
    ctx: &mut Context,
    report: &mut Report,
    history: &mut History,
    params: &[Value],
    final_state: bool,
    check: &mut Check<'_>,
) -> Option<Result<Mapped, String>> {
    if final_state {
        if let Some(found) = circular_start(feature, ctx, report, history, params, check) {
            return Some(found);
        }
    }
    let spatial = ctx.target_version >= crate::SolidCraftVersion::V0_44_0
        && super::operation_kind(feature) == Some("extrude")
        && super::operation(feature)
            .pointer("/profile/kind")
            .and_then(Value::as_str)
            == Some("spatial_sketch_profiles");
    // A join that leaves the source with as many bodies as before merged nothing into its
    // output: the extrude targets exactly that body, as the source's body list shows. Without
    // the target, SolidCraft joins every body the profile touches.
    if !final_state && !spatial {
        if let Some(targets) = unchanged_join_targets(feature, ctx, history) {
            if let Some(trial) =
                Trial::map(feature, Some(&targets), ctx, history, params, &mut None)
            {
                *ctx = trial.ctx;
                history.features = trial.preceding;
                report.append(trial.notes);
                report.push_coded(
                    Severity::Info,
                    describe(feature),
                    "history/body-scope-confirmed",
                    "The source's body list confirmed the extrude's target body: the join merged no other body into it",
                );
                return Some(Ok(Mapped::Feature(trial.mapped)));
            }
        }
    }
    let scope = body_scope(feature, ctx).filter(|_| final_state);
    let first = if spatial {
        vec![feature.clone()]
    } else {
        candidates(feature, ctx)
    };
    let unconfirmed = if spatial {
        "its planar 3D sketch profile has not been confirmed against the source body"
    } else {
        UNCONFIRMED
    };
    let inferred_profile = !spatial && !first.is_empty();
    if first.is_empty() && scope.is_none() {
        return None;
    }
    let candidates = if first.is_empty() {
        vec![feature.clone()]
    } else {
        first
    };
    let mut stored = stored_body_centers(feature);
    if inferred_profile && !final_state {
        if let Some(centers) = stored.as_mut() {
            // Candidate admission precedes checkpoint insertion: load the stored
            // topology's measures here too, before the first fit can accept it.
            super::stored_body_faces(feature, ctx, centers);
        }
    }
    let mut mapping_failure = None;
    let mut tried = 0usize;
    let mut difference = None;
    // Only final-source comparison can establish every participant in a scope.
    let trials: Vec<_> = scope
        .iter()
        .flat_map(|targets| {
            candidates
                .iter()
                .map(move |candidate| (candidate, Some(targets)))
        })
        .chain(
            candidates
                .iter()
                .filter(|_| inferred_profile || spatial)
                .map(|candidate| (candidate, None)),
        )
        .collect();
    for (candidate, targets) in trials {
        let Some(trial) = Trial::map(
            candidate,
            targets,
            ctx,
            history,
            params,
            &mut mapping_failure,
        ) else {
            continue;
        };
        if inferred_profile && candidates.len() == 1 && trial.ctx.profile_exact {
            let mapped = trial.admit(
                ctx,
                history,
                report,
                Measure {
                    against: InferredAgainst::OriginalShape,
                    deviation: None,
                },
                1,
                1,
            );
            report.push_coded(Severity::Degraded, describe(feature),
                "history/profile-region-inferred",
                "Dutchman inferred the profile region; its straight boundary matches the stored end cap within tolerance");
            return Some(Ok(mapped));
        }
        tried += 1;
        let measure = match check.fit(&trial.prefix, stored.as_deref(), final_state, false) {
            Fit::Matches(measure) => measure,
            Fit::Differs(why) => {
                difference = Some(why);
                continue;
            }
            Fit::Unknown => continue,
        };
        if spatial {
            if targets.is_some() {
                report.push_coded(
                    Severity::Info,
                    describe(feature),
                    "history/body-scope-confirmed",
                    "The source body check confirmed the extrude's selected target bodies",
                );
            }
            *ctx = trial.ctx;
            ctx.profile_unverified = false;
            history.features = trial.preceding;
            report.append(trial.notes);
            report.push(Severity::Info, describe(feature), "its planar 3D sketch profile is written as a separate planar sketch; the source body check confirmed it");
            return Some(Ok(Mapped::Feature(trial.mapped)));
        }
        let mapped = if inferred_profile {
            trial.admit(ctx, history, report, measure, tried, 1)
        } else {
            *ctx = trial.ctx;
            history.features = trial.preceding;
            report.append(trial.notes);
            Mapped::Feature(trial.mapped)
        };
        if targets.is_some() {
            report.push_coded(
                Severity::Info,
                describe(feature),
                "history/body-scope-confirmed",
                "The source body check confirmed the extrude's selected target bodies",
            );
        }
        if inferred_profile {
            report.push_coded(
            Severity::Degraded,
            describe(feature),
            "history/profile-region-inferred",
            "Dutchman inferred the profile region from the sketch selection; the source body check confirmed it",
        );
        }
        return Some(Ok(mapped));
    }
    // Scope trials cannot replace ordinary mapping without confirmation.
    if !inferred_profile && !spatial {
        return None;
    }
    // Existing admissions take precedence. Recovery may add a mapped feature,
    // but its ambiguity or unavailable evidence must never veto a legacy match.
    let measured_failure = if !spatial {
        match measured(feature, ctx, report, history, params, final_state, check) {
            Some(Ok(mapped)) => return Some(Ok(mapped)),
            Some(Err(why)) => Some(why),
            None => None,
        }
    } else {
        None
    };
    if !spatial {
        if let Some(candidate) = super::profile_evidence::declared(feature, ctx) {
            if let Some(trial) = Trial::map(&candidate, None, ctx, history, params, &mut None) {
                *ctx = trial.ctx;
                history.features = trial.preceding;
                report.append(trial.notes);
                report.push_coded(
                    Severity::Degraded,
                    describe(feature),
                    "history/profile-selection-confirmed",
                    "The design explicitly states this profile's sketch or bounding curves",
                );
                return Some(Ok(Mapped::Feature(trial.mapped)));
            }
        }
        if let Some(found) = source_confirmed(feature, ctx, report, history, params, check) {
            return Some(found);
        }
        if super::profile_evidence::no_intermediate_shapes(feature, ctx) {
            return Some(Err(
                super::profile_evidence::NO_INTERMEDIATE_SHAPES.to_owned()
            ));
        }
    }
    if let Some(why) = measured_failure {
        return Some(Err(why));
    }
    if let Some(why) = difference.filter(|why| {
        inferred_profile && !final_state && (why.contains("volume") || why.contains("face count"))
    }) {
        let reason = format!("{unconfirmed}: {why}");
        report.push_coded(
            Severity::Degraded,
            describe(feature),
            "history/profile-region-inferred",
            &reason,
        );
        return Some(Err(reason));
    }
    Some(Err(if tried > 0 {
        if inferred_profile && super::profile_evidence::result(feature, ctx).is_none() {
            format!(
                "{unconfirmed}: {}",
                super::profile_evidence::missing_states(feature, ctx)
            )
        } else {
            unconfirmed.to_owned()
        }
    } else {
        mapping_failure.unwrap_or_else(|| unconfirmed.to_owned())
    }))
}

/// Enumerate source regions even at intermediate features. Whole-carrier readings
/// are only the fallback when loop regions cannot be enumerated.
fn source_candidates(
    feature: &Value,
    ctx: &Context,
    history: &History,
    params: &[Value],
) -> Vec<Value> {
    let first = candidates(feature, ctx);
    if first.is_empty() {
        return first;
    }
    match regions(
        feature,
        ctx,
        history,
        params,
        &mut Unmeasured,
        Instant::now(),
    ) {
        Some(Ok(regions)) => regions,
        _ => first,
    }
}

fn source_confirmed(
    feature: &Value,
    ctx: &mut Context,
    report: &mut Report,
    history: &mut History,
    params: &[Value],
    check: &mut Check<'_>,
) -> Option<Result<Mapped, String>> {
    let states = super::profile_evidence::states(feature, ctx);
    let no_result = super::profile_evidence::result(feature, ctx).is_none();
    let using_final = no_result
        || super::profile_evidence::result_basis(feature, ctx) == Some("unchanged final bodies");
    if no_result && !(states.input.is_some() && states.final_unchanged) {
        return None;
    }
    let started = Instant::now();
    // Multiple stored contours need a complete candidate universe. A carrier
    // boundary alone cannot disambiguate duplicate or unsupported loop regions.
    if unresolved(feature, ctx)?.iter().any(|(_, selection)| {
        selection
            .pointer("/value/sketch")
            .and_then(Value::as_str)
            .is_some_and(|sketch| profile::profile_count(ctx, sketch) > 1)
    }) && !matches!(
        regions(feature, ctx, history, params, &mut Unmeasured, started),
        Some(Ok(_))
    ) {
        return None;
    }
    let candidates = source_candidates(feature, ctx, history, params);
    if candidates.is_empty() {
        return None;
    }
    let volume = check.result_volume(feature, MEASURE_BUDGET);
    let mut matches = Vec::new();
    let mut incomplete = false;
    for candidate in &candidates {
        if started.elapsed() >= MEASURE_BUDGET {
            return Some(Err(deadline_reason()));
        }
        let evidence = super::profile_evidence::inspect(candidate, ctx, volume);
        if evidence.confirmed {
            matches.push(candidate);
            continue;
        }
        // A kernel comparison of the complete stored state also covers curved
        // profiles and intermediate joins/cuts without guessing a body delta.
        if evidence.boundary_fraction.is_some() || evidence.volume_ratio.is_some() {
            continue;
        }
        let Some(trial) = Trial::map(candidate, None, ctx, history, params, &mut None) else {
            continue;
        };
        let remaining = MEASURE_BUDGET.saturating_sub(started.elapsed());
        match check.result_fit(feature, &trial.prefix, remaining) {
            Fit::Matches(measure) if measure.deviation.is_some_and(|d| d.within()) => {
                matches.push(candidate)
            }
            Fit::Differs(_) => {}
            _ => incomplete = true,
        }
    }
    if matches.len() > 1 {
        return Some(Err(
            "its inferred profile is ambiguous: several candidate regions match its stored result"
                .to_owned(),
        ));
    }
    if started.elapsed() >= MEASURE_BUDGET {
        return Some(Err(deadline_reason()));
    }
    if incomplete {
        return None;
    }
    let [candidate] = matches.as_slice() else {
        return None;
    };
    let trial = Trial::map(candidate, None, ctx, history, params, &mut None)?;
    if started.elapsed() >= MEASURE_BUDGET {
        return Some(Err(deadline_reason()));
    }
    let mapped = trial.admit(
        ctx,
        history,
        report,
        Measure {
            against: if using_final {
                InferredAgainst::OriginalShape
            } else {
                InferredAgainst::StoredBodies
            },
            deviation: None,
        },
        candidates.len(),
        1,
    );
    ctx.profile_unverified = false;
    report.push_coded(Severity::Degraded, describe(feature), "history/profile-region-inferred",
        "Dutchman inferred a unique profile region from evaluated source geometry: matching sweep caps, Pappus volume, or input-state replay");
    Some(Ok(mapped))
}

/// Probe every unresolved selection independently, including features behind a blocker.
/// Only enums, booleans, counts and dimensionless measurements leave this function.
pub(crate) fn probe(model: &dutchman_core::Model, check: &mut Check<'_>) -> Value {
    let Ok(document) = dutchman_core::ir_wire::to_value(&model.ir) else {
        return json!({"error":"model unavailable"});
    };
    let wire = document.get("model").unwrap_or(&Value::Null);
    let mut ctx =
        Context::new(wire).with_geometry(document.get("geometry").unwrap_or(&Value::Null));
    ctx.source = Some(model);
    ctx.design = document.get("design").unwrap_or(&Value::Null);
    let mut history = History::default();
    let mut rows = Vec::new();
    let mut features: Vec<_> = ctx.arena("features").iter().collect();
    features.sort_by_key(|feature| feature.get("ordinal").and_then(Value::as_u64));
    for feature in features {
        if feature.get("suppressed").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let kind = super::operation_kind(feature).unwrap_or("other");
        if kind == "sketch" || kind.starts_with("datum") {
            if let Ok(Mapped::Feature(mapped)) = map_feature(
                feature,
                &mut ctx,
                &mut Report::default(),
                &mut history.features,
            ) {
                history.features.push(mapped);
            }
            continue;
        }
        if !matches!(kind, "extrude" | "revolve") {
            continue;
        }
        let candidates = source_candidates(feature, &ctx, &history, &[]);
        if candidates.is_empty() {
            continue;
        }
        let volume = check.result_volume(feature, MEASURE_BUDGET);
        let started = Instant::now();
        let evidence: Vec<_> = candidates
            .iter()
            .map(|candidate| {
                let evidence = super::profile_evidence::inspect(candidate, &ctx, volume);
                let mut row = serde_json::to_value(&evidence).unwrap_or(Value::Null);
                let step = if evidence.confirmed {
                    "source evidence matches"
                } else if let Some(trial) =
                    Trial::map(candidate, None, &ctx, &history, &[], &mut None)
                {
                    let remaining = MEASURE_BUDGET.saturating_sub(started.elapsed());
                    if remaining.is_zero() {
                        "probe time allowance exhausted"
                    } else {
                        match check.result_fit(feature, &trial.prefix, remaining) {
                            Fit::Matches(_) => "complete stored result matches",
                            Fit::Unknown => "stored result replay unavailable",
                            Fit::Differs(why) => body_check_step(&why),
                        }
                    }
                } else {
                    "candidate cannot be mapped in the probe context"
                };
                if let Some(fields) = row.as_object_mut() {
                    fields.insert("body_check_step".to_owned(), json!(step));
                }
                row
            })
            .collect();
        let evaluation_read =
            dutchman_core::evaluation_states::around_in(ctx.design, ctx.model, feature);
        let lookup = evaluation_read
            .as_ref()
            .map(|_| "available")
            .unwrap_or_else(|reason| reason.as_str());
        let evaluations = evaluation_read.as_ref().ok();
        let scope_diagnostics =
            dutchman_core::evaluation_states::scope_diagnostics(ctx.design, ctx.model, feature);
        let evaluation_counts = dutchman_core::evaluation_states::feature_counts(ctx.design,ctx.model,feature).ok();
        let states = super::profile_evidence::states(feature, &ctx);
        rows.push(json!({"kind":kind,"candidate_regions":candidates.len(),"candidates":evidence,
            "evaluations":evaluations,"evaluation_lookup":lookup,"scope_diagnostics":scope_diagnostics,"evaluation_counts":evaluation_counts,"input_state":states.input.is_some(),
            "result_state":super::profile_evidence::result_basis(feature,&ctx),"final_unchanged":states.final_unchanged,
            "explicit_profile":super::profile_evidence::declared(feature,&ctx).is_some(),
            "source_gap":super::profile_evidence::no_intermediate_shapes(feature,&ctx)}));
    }
    let parts: Vec<_> = model.assembly.as_ref().into_iter().flat_map(|assembly|assembly.parts.iter()).enumerate()
        .map(|(index,part)|json!({"part":index,
            "evaluation_inventory":dutchman_core::evaluation_states::inventory(&part.ir,&Value::Null)})).collect();
    json!({"evaluation_inventory":dutchman_core::evaluation_states::inventory(&model.ir,ctx.design),
        "part_evaluation_inventories":parts,"features":rows})
}

fn body_check_step(reason: &str) -> &'static str {
    if reason.contains("volume") {
        "volume mismatch"
    } else if reason.contains("area") {
        "area mismatch"
    } else if reason.contains("face count") {
        "face count mismatch"
    } else if reason.contains("surface") {
        "surface boundary mismatch"
    } else if reason.contains("bod") {
        "body count, box or center mismatch"
    } else {
        "stored result replay differs"
    }
}

fn circular_start(
    feature: &Value,
    ctx: &mut Context,
    report: &mut Report,
    history: &mut History,
    params: &[Value],
    check: &mut Check<'_>,
) -> Option<Result<Mapped, String>> {
    let started = Instant::now();
    let candidates = super::faces::circular_start_candidates(feature, ctx)?;
    let mut trials = Vec::new();
    let chosen = choose_extent_candidate(
        candidates.len(),
        started,
        MEASURE_BUDGET,
        |index, remaining| {
            let candidate = candidates.get(index)?;
            let mut failure = None;
            let trial = Trial::map(candidate, None, ctx, history, params, &mut failure);
            let fit = trial.as_ref().map(|trial| {
                let remaining = remaining.min(MEASURE_BUDGET.saturating_sub(started.elapsed()));
                if remaining.is_zero() {
                    Fit::Unknown
                } else {
                    check.extent_fit(&trial.prefix, remaining)
                }
            });
            trials.push(trial);
            fit
        },
    )?;
    let index = match chosen {
        Ok(index) => index,
        Err(why) => return Some(Err(why)),
    };
    let trial = trials.get_mut(index)?.take()?;
    *ctx = trial.ctx;
    history.features = trial.preceding;
    report.append(trial.notes);
    if index != 0 {
        ctx.measured = Some("starting face");
        report.push_coded(
            Severity::Degraded,
            describe(feature),
            "history/extent-face-inferred",
            format!("The decoded starting face disagrees with the source checkpoint; Dutchman inferred a unique planar starting face from {} candidates by comparing every replayed body and its surfaces with the source", candidates.len()),
        );
    }
    Some(Ok(Mapped::Feature(trial.mapped)))
}

fn choose_extent_candidate(
    count: usize,
    started: Instant,
    budget: Duration,
    mut measure: impl FnMut(usize, Duration) -> Option<Fit>,
) -> Option<Result<usize, String>> {
    let mut winner = None;
    let mut matches = 0usize;
    for index in 0..count {
        let remaining = budget.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Some(Err(
                "its circular starting face inference exceeded the shared 120 s deadline"
                    .to_owned(),
            ));
        }
        let fit = match measure(index, remaining) {
            None if index == 0 => return None,
            None => return Some(Err("its circular starting face could not be inferred: a candidate input plane could not be mapped".to_owned())),
            Some(Fit::Matches(measure)) if !measure.deviation.is_some_and(|d| d.max.is_finite() && d.size.is_finite() && d.faces.is_some_and(|(a,b)| a > 0 && b > 0) && d.within()) => Fit::Unknown,
            Some(fit) => fit,
        };
        if started.elapsed() >= budget {
            return Some(Err(
                "its circular starting face inference exceeded the shared 120 s deadline"
                    .to_owned(),
            ));
        }
        match fit {
            Fit::Unknown if index == 0 => return None,
            Fit::Unknown => return Some(Err("its circular starting face could not be inferred: a candidate input plane could not be measured, so no match is shown to be unique".to_owned())),
            Fit::Matches(_) if index == 0 => return Some(Ok(0)),
            Fit::Matches(_) => { matches += 1; winner = Some(index); }
            Fit::Differs(_) if index == 0 && count > EXTENT_PLANES => {
                return Some(Err("inferring a circular starting face from more than eight input planes is not supported yet".to_owned()));
            }
            Fit::Differs(_) => {}
        }
    }
    if matches != 1 {
        return Some(Err(if matches == 0 {
            "its circular starting face could not be inferred: no candidate input plane matches the source checkpoint"
        } else {
            "its circular starting face could not be inferred: several candidate input planes match the source checkpoint"
        }.to_owned()));
    }
    Some(Ok(winner?))
}

/// One candidate mapped on a copy of the mapping state, with the history it would end.
struct Trial<'a> {
    ctx: Context<'a>,
    notes: Report,
    preceding: Vec<Value>,
    mapped: Value,
    prefix: History,
}

impl<'a> Trial<'a> {
    fn map(
        candidate: &Value,
        targets: Option<&Vec<String>>,
        ctx: &Context<'a>,
        history: &History,
        params: &[Value],
        mapping_failure: &mut Option<String>,
    ) -> Option<Self> {
        let mut trial = ctx.clone();
        trial.profile_exact = false;
        let mut notes = Report::default();
        let mut preceding = history.features.clone();
        let mut mapped = match map_feature(candidate, &mut trial, &mut notes, &mut preceding) {
            Ok(Mapped::Feature(mapped)) => mapped,
            Err(why) => {
                mapping_failure.get_or_insert(why);
                return None;
            }
            Ok(_) => return None,
        };
        if let (Some(targets), Some(fields)) = (targets, mapped.as_object_mut()) {
            fields.insert("targets".to_owned(), json!(targets));
            // A split extrude must apply both sweeps to the same confirmed scope.
            for extra in &mut trial.extra {
                if extra.get("type").and_then(Value::as_str) == Some("extrude")
                    && matches!(
                        extra.get("operation").and_then(Value::as_str),
                        Some("join" | "cut")
                    )
                {
                    if let Some(fields) = extra.as_object_mut() {
                        fields.insert("targets".to_owned(), json!(targets));
                    }
                }
            }
        }
        let name = trial.unique_name(&mapped, preceding.iter());
        if let Some(fields) = mapped.as_object_mut() {
            fields.insert("name".to_owned(), json!(name));
        }
        let mut prefix = history.clone();
        prefix.features = preceding.clone();
        prefix.features.extend(trial.extra.iter().cloned());
        prefix.features.push(mapped.clone());
        prefix.params = params.to_vec();
        prefix.next_id = trial.next_id;
        prefix.looks = trial.looks.clone();
        prefix.default_bodies = trial.default_bodies.clone();
        super::params::unsigned_dimensions(&mut prefix, &trial);
        prefix.sheet_rules = trial
            .sheet_rules
            .iter()
            .map(super::sheet::SheetRule::value)
            .collect();
        Some(Trial {
            ctx: trial,
            notes,
            preceding,
            mapped,
            prefix,
        })
    }

    /// Keep this candidate: its mapping state becomes the mapping's, and the feature is
    /// reported as inferred.
    fn admit(
        self,
        ctx: &mut Context<'a>,
        history: &mut History,
        report: &mut Report,
        measure: Measure,
        candidates: usize,
        matches: usize,
    ) -> Mapped {
        *ctx = self.ctx;
        ctx.inferred = Some(Inferred {
            selection: InferredSelection::ProfileRegion,
            candidates,
            matches,
            against: measure.against,
            deviation_nm: measure.deviation.and_then(|d| nanometres(d.max)),
        });
        history.features = self.preceding;
        report.append(self.notes);
        Mapped::Feature(self.mapped)
    }
}

/// A distance in whole nanometres, so the report compares equal.
pub(crate) fn nanometres(mm: f64) -> Option<u64> {
    let nm = (mm * 1e6).round();
    // Bounded first, so the conversion cannot saturate.
    (nm.is_finite() && (0.0..1e15).contains(&nm)).then_some(nm as u64)
}

/// Measure every region the pick can name, and keep the only one that matches: within the
/// check's tolerances and, where the solids were compared, the surface distance allowed. Of
/// several, only one with as many faces as the source's solid; otherwise it is a tie.
/// `None` when the feature has no such regions, so the earlier refusal stands.
fn measured(
    feature: &Value,
    ctx: &mut Context,
    report: &mut Report,
    history: &mut History,
    params: &[Value],
    final_state: bool,
    check: &mut Check<'_>,
) -> Option<Result<Mapped, String>> {
    let stored = stored_body_centers(feature);
    // Stored body centres cannot prove an unrecorded region's shape. New measured
    // selections require the source's final solid; the earlier two readings stay unchanged.
    if !final_state {
        return None;
    }
    let started = Instant::now();
    let features = match discover(started, MEASURE_BUDGET, |_| {
        regions(feature, ctx, history, params, check, started)
    })? {
        Ok(features) => features,
        Err(why) => return Some(Err(why)),
    };
    // Inspect every discovered candidate before admitting a boundary match. A tie
    // remains a refusal, even when each candidate has the same area.
    let mut exact = Vec::new();
    for candidate in &features {
        if started.elapsed() >= MEASURE_BUDGET {
            return Some(Err(deadline_reason()));
        }
        if let Some(trial) = Trial::map(candidate, None, ctx, history, params, &mut None) {
            if trial.ctx.profile_exact {
                exact.push(trial);
            }
        }
    }
    if exact.len() > 1 {
        return Some(Err(
            "its inferred profile is ambiguous: several candidate regions match the stored end cap"
                .to_owned(),
        ));
    }
    if let Some(trial) = exact.pop() {
        let mapped = trial.admit(
            ctx,
            history,
            report,
            Measure {
                against: InferredAgainst::OriginalShape,
                deviation: None,
            },
            features.len(),
            1,
        );
        report.push_coded(Severity::Degraded, describe(feature),
            "history/profile-region-inferred",
            "Dutchman inferred the profile region; its straight boundary matches the stored end cap within tolerance");
        return Some(Ok(mapped));
    }
    let total = features.len();
    let mut found: Vec<(Trial, Measure)> = Vec::new();
    let mut measured = 0usize;
    let mut unknown = false;
    // The refusal of the candidate that passed the most checks, and how far it got.
    let mut difference: Option<(u8, String)> = None;
    let mut keep = |stage: u8, why: String| {
        if difference.as_ref().is_none_or(|(best, _)| stage >= *best) {
            difference = Some((stage, why));
        }
    };
    let mut mapping_failure = None;
    for candidate in &features {
        if started.elapsed() >= MEASURE_BUDGET {
            return Some(Err(format!(
                "its profile region could not be inferred: measuring {measured} of {total} \
                 candidate regions took the {} s allowed",
                MEASURE_BUDGET.as_secs()
            )));
        }
        let Some(trial) = Trial::map(candidate, None, ctx, history, params, &mut mapping_failure)
        else {
            continue;
        };
        let remaining = MEASURE_BUDGET.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Some(Err(deadline_reason()));
        }
        measured += 1;
        let fit = check.fit_bounded(&trial.prefix, stored.as_deref(), final_state, remaining);
        if started.elapsed() >= MEASURE_BUDGET {
            return Some(Err(deadline_reason()));
        }
        match fit {
            Fit::Matches(measure) if measure.deviation.is_none_or(|d| d.within()) => {
                found.push((trial, measure));
            }
            Fit::Differs(why) => keep(crate::verify::mismatch_stage(&why), why),
            Fit::Matches(measure) => {
                if let Some(deviation) = measure.deviation {
                    let faces = match deviation.faces {
                        Some((got, want)) => format!("; face count is {got}, the source’s {want}"),
                        None => String::new(),
                    };
                    let why = format!(
                        "the candidate surface differs by {:.6} mm over a {:.6} mm body{faces}",
                        deviation.max, deviation.size
                    );
                    keep(crate::verify::SURFACE_STAGE, why);
                }
            }
            // Nothing measured at all (planning, or no SolidCraft): the earlier refusal stands.
            Fit::Unknown if measured == 1 => return None,
            Fit::Unknown => unknown = true,
        }
    }
    if started.elapsed() >= MEASURE_BUDGET {
        return Some(Err(deadline_reason()));
    }
    if unknown {
        return Some(Err(
            "its profile region could not be inferred: some candidate regions could not be \
             measured in SolidCraft, so no match is shown to be the only one"
                .to_owned(),
        ));
    }
    let matches = found.len();
    if matches > 1 {
        // Several candidates with the same body measures: only a face count that alone
        // agrees with the source's solid tells them apart.
        found.retain(|(_, measure)| {
            measure
                .deviation
                .and_then(|d| d.faces)
                .is_some_and(|(replayed, source)| replayed == source)
        });
        if found.len() != 1 {
            return Some(Err(format!(
                "its profile region could not be inferred: {matches} of {total} candidate \
                 regions match the source equally"
            )));
        }
    }
    let Some((trial, measure)) = found.pop() else {
        return Some(Err(if measured == 0 {
            mapping_failure.unwrap_or_else(|| UNCONFIRMED.to_owned())
        } else {
            let reason = format!(
                "its profile region could not be inferred: none of {measured} candidate regions \
                 matches the source"
            );
            match difference {
                Some((_, why)) => format!("{reason}; closest candidate: {why}"),
                None => reason,
            }
        }));
    };
    let against = match measure.against {
        InferredAgainst::OriginalShape => "the source's final shape",
        InferredAgainst::StoredBodies => "the bodies the source stores after it",
    };
    let mapped = trial.admit(ctx, history, report, measure, measured, matches);
    ctx.measured = Some("profile region");
    report.push_coded(
        Severity::Degraded,
        describe(feature),
        "history/profile-region-measured",
        format!(
            "Dutchman inferred the profile region by rebuilding {measured} candidate regions in \
             SolidCraft; it is the only one that matches {against}"
        ),
    );
    Some(Ok(mapped))
}

fn deadline_reason() -> String {
    "its profile region could not be inferred: region discovery and candidate measurements exhausted the feature's time allowance".to_owned()
}

/// Start discovery on the same clock as mapping and measurements; discard late answers even
/// when a host does not respect its supplied timeout. Kept separate to exercise short budgets.
fn discover<T>(
    started: Instant,
    budget: Duration,
    inspect: impl FnOnce(Duration) -> Option<Result<T, String>>,
) -> Option<Result<T, String>> {
    let remaining = budget.saturating_sub(started.elapsed());
    if remaining.is_zero() {
        return Some(Err(deadline_reason()));
    }
    let result = inspect(remaining);
    if started.elapsed() >= budget {
        return Some(Err(deadline_reason()));
    }
    result
}

/// The regions an unresolved native pick can name, as features selecting them: every choice of
/// as many loop regions as the pick has selections (one or two), the whole sketch aside, which
/// the first two readings already tried. `None` when the feature has no single unresolved
/// sketch pick whose sketch's loops alone bound its regions; the reason when there are more
/// regions than are measured.
fn regions(
    feature: &Value,
    ctx: &Context,
    history: &History,
    params: &[Value],
    check: &mut Check<'_>,
    started: Instant,
) -> Option<Result<Vec<Value>, String>> {
    let refs = unresolved(feature, ctx)?;
    let [(path, selection)] = refs.as_slice() else {
        return None;
    };
    let sketch = selection.pointer("/value/sketch")?.as_str()?;
    let picks = selection.pointer("/value/selections")?.as_array()?.len();
    if !(1..=2).contains(&picks) {
        return None;
    }
    let row = ctx.row("sketches", sketch)?;
    let entities = profile::sketch_entities(ctx, sketch);
    let Some(loops) = super::crossing::loop_regions(row, &entities) else {
        // Other curves divide the source loops. SolidCraft reports centroids, which may
        // select a different region (an annulus and its inner disc share one), so refuse.
        return solidcraft_regions(sketch, ctx, history, params, check, started);
    };
    let count = loops.len();
    if count <= picks {
        return None;
    }
    let choices = match choices(count, picks) {
        Ok(choices) => choices,
        Err(why) => return Some(Err(why)),
    };
    let mut features = Vec::new();
    let mut seen: Vec<Vec<usize>> = Vec::new();
    for choice in choices {
        // Under even-odd nesting a union of regions is the loops in an odd number of them.
        let mut taken: Vec<usize> = Vec::new();
        for region in choice.iter().filter_map(|&index| loops.get(index)) {
            for &member in region {
                if let Some(at) = taken.iter().position(|&loop_index| loop_index == member) {
                    taken.remove(at);
                } else {
                    taken.push(member);
                }
            }
        }
        taken.sort_unstable();
        if taken.is_empty() || taken.len() == count || seen.contains(&taken) {
            continue;
        }
        let mut candidate = feature.clone();
        let slot = candidate.pointer_mut(path)?;
        *slot = json!({"kind": "sketch_profiles", "value": {"sketch": sketch, "profiles": taken}});
        seen.push(taken);
        features.push(candidate);
    }
    (!features.is_empty()).then_some(Ok(features))
}

/// Every choice of `picks` (one or two) of `count` regions, or the reason when there are more
/// than are measured.
fn choices(count: usize, picks: usize) -> Result<Vec<Vec<usize>>, String> {
    // Reject before allocating or enumerating a file-controlled number of combinations.
    let total = if picks == 1 {
        Some(count)
    } else {
        count.checked_mul(count.saturating_sub(1)).map(|n| n / 2)
    };
    if total.is_none_or(|total| total > MAX_CANDIDATES) {
        return Err(format!(
            "its profile region could not be inferred: its sketch has more than the \
             {MAX_CANDIDATES} candidate regions measured"
        ));
    }
    let mut choices: Vec<Vec<usize>> = Vec::new();
    if picks == 1 {
        choices.extend((0..count).map(|a| vec![a]));
    } else {
        for a in 0..count {
            for b in a + 1..count {
                choices.push(vec![a, b]);
            }
        }
    }
    Ok(choices)
}

/// Refuse discovery without a proven selection for every region. Do not deduplicate
/// centroid points: equal points need not identify equal regions.
fn solidcraft_regions(
    sketch: &str,
    ctx: &Context,
    history: &History,
    params: &[Value],
    check: &mut Check<'_>,
    started: Instant,
) -> Option<Result<Vec<Value>, String>> {
    let id = ctx.sketches.get(sketch)?.feature;
    let mut prefix = history.clone();
    prefix.params = params.to_vec();
    prefix.next_id = ctx.next_id;
    prefix.looks = ctx.looks.clone();
    prefix.default_bodies = ctx.default_bodies.clone();
    super::params::unsigned_dimensions(&mut prefix, ctx);
    prefix.sheet_rules = ctx
        .sheet_rules
        .iter()
        .map(super::sheet::SheetRule::value)
        .collect();
    let remaining = MEASURE_BUDGET.saturating_sub(started.elapsed());
    if remaining.is_zero() {
        return Some(Err(deadline_reason()));
    }
    let count = check.regions(&prefix, id, remaining)?;
    Some(Err(format!(
        "its profile region could not be inferred: the sketch has {count} regions without \
         proven interior selections; region centroids do not prove a unique selection"
    )))
}

/// The feature's unresolved sketch picks: each one's JSON pointer and its selection. `None`
/// when it has none, or a pick names no earlier mapped sketch.
fn unresolved(feature: &Value, ctx: &Context) -> Option<Vec<(String, Value)>> {
    fn visit(
        value: &Value,
        path: String,
        depth: usize,
        ctx: &Context,
        refs: &mut Vec<(String, Value)>,
    ) -> Option<()> {
        // The supported loft has at most fifty sections. Do not expand unbounded selections.
        if depth > 32 || refs.len() > 50 {
            return None;
        }
        if value.get("kind").and_then(Value::as_str) == Some("sketch_selection") {
            if profile::profile(Some(value), ctx).is_ok() {
                return Some(());
            }
            let sketch = value.pointer("/value/sketch")?.as_str()?;
            ctx.sketches.get(sketch)?;
            if value.pointer("/value/selections")?.as_array()?.len() > 10_000 {
                return None;
            }
            refs.push((path, value.clone()));
            return Some(());
        }
        match value {
            Value::Object(fields) => {
                for (key, child) in fields {
                    visit(
                        child,
                        format!("{path}/{}", key.replace('~', "~0").replace('/', "~1")),
                        depth + 1,
                        ctx,
                        refs,
                    )?;
                }
            }
            Value::Array(values) => {
                for (index, child) in values.iter().enumerate() {
                    visit(child, format!("{path}/{index}"), depth + 1, ctx, refs)?;
                }
            }
            _ => {}
        }
        Some(())
    }
    let mut refs = Vec::new();
    visit(
        feature.get("definition").unwrap_or(&Value::Null),
        "/definition".to_owned(),
        0,
        ctx,
        &mut refs,
    )?;
    (!refs.is_empty()).then_some(refs)
}

/// CADIR extrudes carry modified body identities in their outputs, but no participant
/// operand. Try those identities as targets only when every one is already named. A join's
/// outputs need not name every consumed input, so even resolved identities require replay
/// against the source state before this candidate can be used. Never interpret native ids.
fn body_scope(feature: &Value, ctx: &Context) -> Option<Vec<String>> {
    if !crate::VersionGate::ScopedBodies.supported(ctx.target_version)
        || super::operation_kind(feature) != Some("extrude")
        || !matches!(
            super::operation(feature).get("op").and_then(Value::as_str),
            Some("join" | "cut" | "intersect")
        )
        || ctx.named_bodies.len() < 2
    {
        return None;
    }
    let outputs = feature.get("outputs")?.as_array()?;
    if outputs.is_empty() {
        return None;
    }
    // A multi-target join may consume names. CADIR outputs do not establish which name
    // survives each union, so leave those to the ordinary checked mapping.
    if outputs.len() > 1
        && super::operation(feature).get("op").and_then(Value::as_str) == Some("join")
    {
        return None;
    }
    let selection = json!({"kind": "bodies", "value": outputs});
    super::modify::body_names(feature, &selection, ctx).ok()
}

/// The one body a join extrude's output names, when the source stores as many bodies right
/// after it as right before it, so the join consumed none. `None` when either state is not
/// stored, or the join has several outputs.
fn unchanged_join_targets(
    feature: &Value,
    ctx: &Context,
    history: &History,
) -> Option<Vec<String>> {
    if super::operation(feature).get("op").and_then(Value::as_str) != Some("join") {
        return None;
    }
    let targets = body_scope(feature, ctx).filter(|targets| targets.len() == 1)?;
    let after = stored_body_centers(feature)?;
    let before = history.stored_bodies_at_end()?;
    (after.len() == before.len()).then_some(targets)
}

/// Try the selected neutral curve identities first, then the whole carrier sketch. Native
/// strings are opaque: only exact matches to mapped entity ids can supply curve identities.
/// There are at most two trials, including when a loft has several unresolved sections.
fn candidates(feature: &Value, ctx: &Context) -> Vec<Value> {
    let Some(refs) = unresolved(feature, ctx) else {
        return Vec::new();
    };
    let mut readings = Vec::new();
    for (path, selection) in refs {
        let Some(sketch) = selection.pointer("/value/sketch").and_then(Value::as_str) else {
            return Vec::new();
        };
        let (Some(ids), Some(mapped)) = (
            selection
                .pointer("/value/selections")
                .and_then(Value::as_array),
            ctx.sketches.get(sketch),
        ) else {
            return Vec::new();
        };
        let whole = json!({"kind": "sketch", "value": sketch});
        let selected_ids: Vec<&Value> = ids
            .iter()
            .filter(|id| id.as_str().is_some_and(|id| mapped.curve(id).is_some()))
            .collect();
        let selected = if !selected_ids.is_empty() {
            json!({"kind": "sketch_entities", "value": {"sketch": sketch, "entities": selected_ids}})
        } else {
            whole.clone()
        };
        readings.push((path, selected, whole));
    }
    let mut out = Vec::new();
    for whole in [false, true] {
        let mut candidate = feature.clone();
        for (path, selected, all) in &readings {
            let Some(slot) = candidate.pointer_mut(path) else {
                return Vec::new();
            };
            *slot = if whole { all } else { selected }.clone();
        }
        if !out.contains(&candidate) {
            out.push(candidate);
        }
    }
    out
}

/// Blend edges whose proof failed, inferred when the blend is the last feature that builds
/// geometry: each combination of nearby rebuilt edges ([`super::blend::candidates`]) is
/// written and the complete replay measured against the source's final shape. The one that
/// matches is kept, as for profile regions. `None` keeps the proof's refusal: the blend is not
/// last, or no candidate edges are near enough.
pub(super) fn edges(
    history: &History,
    at: usize,
    source: usize,
    pending: &super::blend::Pending,
    bodies: &crate::verify::ReplayedBodies,
    measure: &mut dyn FnMut(&History, Duration) -> Fit,
) -> Option<Result<(Vec<super::blend::Selection>, Inferred), String>> {
    let last = history
        .features
        .iter()
        .skip(at.saturating_add(1))
        .all(|feature| feature.get("type").and_then(Value::as_str) == Some("sketch"));
    if !last {
        return None;
    }
    let candidates = super::blend::candidates(pending, bodies, MAX_CANDIDATES)?;
    let total = candidates.len();
    let started = Instant::now();
    let mut found = Vec::new();
    let mut unknown = false;
    for (index, selections) in candidates.into_iter().enumerate() {
        if started.elapsed() >= MEASURE_BUDGET {
            return Some(Err(format!(
                "its edges could not be inferred: measuring {index} of {total} candidate edge \
                 selections took the {} s allowed",
                MEASURE_BUDGET.as_secs()
            )));
        }
        let mut trial = history.clone();
        if super::split_blend(&mut trial, at, source, selections.clone()).is_err() {
            continue;
        }
        match measure(&trial, MEASURE_BUDGET.saturating_sub(started.elapsed())) {
            Fit::Matches(measure) if measure.deviation.is_none_or(|d| d.within()) => {
                found.push((selections, measure));
            }
            Fit::Matches(_) | Fit::Differs(_) => {}
            Fit::Unknown if index == 0 => return None,
            Fit::Unknown => unknown = true,
        }
    }
    if unknown {
        return Some(Err(
            "its edges could not be inferred: some candidate edge selections could not be \
             measured in SolidCraft, so no match is shown to be the only one"
                .to_owned(),
        ));
    }
    let matches = found.len();
    if matches > 1 {
        found.retain(|(_, measure)| {
            measure
                .deviation
                .and_then(|d| d.faces)
                .is_some_and(|(replayed, source)| replayed == source)
        });
        if found.len() != 1 {
            return Some(Err(format!(
                "its edges could not be inferred: {matches} of {total} candidate edge \
                 selections match the source equally"
            )));
        }
    }
    let Some((selections, measure)) = found.pop() else {
        return Some(Err(format!(
            "its edges could not be inferred: none of {total} candidate edge selections \
             matches the source"
        )));
    };
    Some(Ok((
        selections,
        Inferred {
            selection: InferredSelection::Edges,
            candidates: total,
            matches,
            against: measure.against,
            deviation_nm: measure.deviation.and_then(|d| nanometres(d.max)),
        },
    )))
}

#[cfg(test)]
mod tests {
    use super::{choices, choose_extent_candidate, discover, Fit, Measure, MAX_CANDIDATES};
    use dutchman_core::time::Instant;
    use std::time::Duration;

    fn extent_match() -> Fit {
        Fit::Matches(Measure {
            against: dutchman_core::InferredAgainst::OriginalShape,
            deviation: Some(crate::verify::Deviation {
                max: 0.0,
                size: 1.0,
                faces: Some((6, 6)),
            }),
        })
    }

    #[test]
    fn extent_inference_requires_a_unique_completely_measured_candidate() {
        let fits = [
            Fit::Differs("source differs".to_owned()),
            extent_match(),
            Fit::Differs("source differs".to_owned()),
        ];
        let mut measured = 0;
        let result = choose_extent_candidate(
            fits.len(),
            Instant::now(),
            Duration::from_secs(1),
            |index, budget| {
                assert!(!budget.is_zero() && budget <= Duration::from_secs(1));
                measured += 1;
                fits.get(index).cloned()
            },
        );
        assert_eq!(result, Some(Ok(1)));
        assert_eq!(measured, fits.len());
        for last in [extent_match(), Fit::Unknown] {
            let fits = [
                Fit::Differs("source differs".to_owned()),
                extent_match(),
                last,
            ];
            let result = choose_extent_candidate(
                fits.len(),
                Instant::now(),
                Duration::from_secs(1),
                |index, _| fits.get(index).cloned(),
            );
            assert!(result.unwrap().is_err());
        }
    }

    #[test]
    fn extent_inference_preserves_a_confirmed_reference_and_never_renews_a_deadline() {
        let result =
            choose_extent_candidate(2, Instant::now(), Duration::from_secs(1), |index, _| {
                assert_eq!(index, 0);
                Some(extent_match())
            });
        assert_eq!(result, Some(Ok(0)));
        let result =
            choose_extent_candidate(9, Instant::now(), Duration::from_secs(1), |index, _| {
                assert_eq!(index, 0);
                Some(extent_match())
            });
        assert_eq!(result, Some(Ok(0)));
        let result =
            choose_extent_candidate(9, Instant::now(), Duration::from_secs(1), |index, _| {
                assert_eq!(index, 0);
                Some(Fit::Differs("source differs".to_owned()))
            });
        assert!(result.unwrap().unwrap_err().contains("eight input planes"));
        assert_eq!(
            choose_extent_candidate(2, Instant::now(), Duration::from_secs(1), |_, _| Some(
                Fit::Unknown
            )),
            None
        );
        let result = choose_extent_candidate(2, Instant::now(), Duration::ZERO, |_, _| {
            panic!("expired extent inference started")
        });
        assert!(result.unwrap().unwrap_err().contains("deadline"));
        let result =
            choose_extent_candidate(1, Instant::now(), Duration::from_millis(10), |_, _| {
                std::thread::sleep(Duration::from_millis(20));
                Some(extent_match())
            });
        assert!(result.unwrap().unwrap_err().contains("deadline"));
    }

    #[test]
    fn extent_inference_refuses_incomplete_surface_evidence() {
        for deviation in [
            None,
            Some(crate::verify::Deviation {
                max: 0.0,
                size: 1.0,
                faces: None,
            }),
            Some(crate::verify::Deviation {
                max: 0.0,
                size: 1.0,
                faces: Some((0, 6)),
            }),
            Some(crate::verify::Deviation {
                max: 1.0,
                size: 1.0,
                faces: Some((6, 6)),
            }),
        ] {
            let fits = [
                Fit::Differs("source differs".to_owned()),
                Fit::Matches(Measure {
                    against: dutchman_core::InferredAgainst::OriginalShape,
                    deviation,
                }),
            ];
            let result = choose_extent_candidate(
                fits.len(),
                Instant::now(),
                Duration::from_secs(1),
                |index, _| fits.get(index).cloned(),
            );
            assert!(result.unwrap().is_err());
        }
    }

    #[test]
    fn delayed_region_discovery_cannot_renew_the_feature_budget_or_admit_a_late_result() {
        let budget = Duration::from_millis(10);
        let started = Instant::now();
        let result = discover(started, budget, |remaining| {
            assert!(remaining <= budget && !remaining.is_zero());
            std::thread::sleep(Duration::from_millis(20));
            Some(Ok(vec!["candidate"]))
        });
        assert!(result.unwrap().unwrap_err().contains("time allowance"));
        // A new discovery on the same feature cannot start after the allowance is spent.
        let result = discover::<()>(started, budget, |_| panic!("expired discovery started"));
        assert!(result.unwrap().is_err());
    }

    #[test]
    fn region_discovery_receives_only_the_remaining_feature_budget() {
        let budget = Duration::from_millis(100);
        let started = Instant::now() - Duration::from_millis(25);
        let result = discover(started, budget, |remaining| {
            assert!(remaining <= Duration::from_millis(75));
            Some(Ok(()))
        });
        assert_eq!(result, Some(Ok(())));
    }

    #[test]
    fn oversized_region_sets_are_refused_before_enumeration() {
        assert_eq!(choices(MAX_CANDIDATES, 1).unwrap().len(), MAX_CANDIDATES);
        assert!(choices(MAX_CANDIDATES + 1, 1).is_err());
        assert_eq!(choices(7, 2).unwrap().len(), 21);
        assert!(choices(8, 2).is_err());
        assert!(choices(usize::MAX, 1).is_err());
        assert!(choices(usize::MAX, 2).is_err());
    }
}
