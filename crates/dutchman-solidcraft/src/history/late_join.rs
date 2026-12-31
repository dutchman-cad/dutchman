//! An open profile join in the middle of a history, where the source stores no body after it.
//!
//! The region such a join adds can also fill a hole or a gap, so only the source's bodies prove
//! it. The first later step with stored bodies, or else the finished body, compares the join
//! together with every step up to there. Where the history stops before either, the faces the
//! join makes must be faces of the finished body ([`walls`]).

use std::collections::BTreeMap;

use dutchman_core::FeatureStatus;
use serde_json::Value;

use super::{extrude, infer::Fit, next_end, shorten, History, Mapping, ResultCheck};

pub(crate) mod walls;

const UNPROVEN: &str =
    "an open profile join is not proved against the recorded result or final solid; not supported yet";

fn id_of(feature: &Value) -> Option<u64> {
    feature.get("id").and_then(Value::as_u64)
}

/// Whether the step at `at` is an open profile join that nothing proves where it stands.
pub(super) fn waits(history: &History, at: usize) -> bool {
    history.features.get(at).is_some_and(|feature| {
        feature.get("operation").and_then(Value::as_str) == Some("join")
            && feature.get(extrude::OUTSIDE_BOUNDS).is_none()
            && feature.get(extrude::SEVERAL_RESULT).is_none()
            && id_of(feature).is_some_and(|id| {
                !history.stored_bodies.contains_key(&id)
                    && !history.stored_results.contains_key(&id)
            })
    })
}

fn refusal(fit: Result<Fit, String>, place: &str) -> Option<String> {
    match fit {
        Ok(Fit::Matches(_)) => None,
        Ok(Fit::Exhausted(why)) => Some(why),
        Ok(Fit::Differs(why)) => Some(format!("{UNPROVEN}: compared {place}: {why}")),
        Ok(Fit::Unknown) => Some(format!("{UNPROVEN}: result verification is unavailable")),
        Err(why) => Some(format!("{UNPROVEN}: {why}")),
    }
}

/// Keeps each join of [`History::late_joins`] that the bodies stored after a later step prove,
/// or else the finished body. Joins that share a comparison stay or go together: the history
/// stops at the first of them. A history that stops before the finished body keeps each join
/// whose own faces the finished body has.
pub(super) fn prove(
    mapping: &mut Mapping,
    result: &mut impl FnMut(&mut History, u64, bool, ResultCheck) -> Result<Fit, String>,
) {
    let Ok(history) = &mut mapping.result else {
        return;
    };
    let joins = std::mem::take(&mut history.late_joins);
    if joins.is_empty() {
        return;
    }
    let ids: Vec<u64> = history.features.iter().filter_map(id_of).collect();
    let waiting: Vec<(u64, String, Option<u64>)> = ids
        .iter()
        .enumerate()
        .filter_map(|(at, id)| {
            let subject = joins.get(id)?.clone();
            let witness = ids
                .iter()
                .skip(at.saturating_add(1))
                .copied()
                .find(|later| next_end::stored_volumes(history, *later));
            Some((*id, subject, witness))
        })
        .collect();
    let mut compared: BTreeMap<Option<u64>, Option<String>> = BTreeMap::new();
    let stop = waiting.into_iter().find_map(|(id, subject, witness)| {
        let why = if witness.is_none() && history.stop.is_some() {
            refusal(
                result(history, id, false, ResultCheck::FinishedFaces),
                "with the faces of the finished body",
            )
            .map(|why| {
                format!("{why}; the file stores no body at this step or a later one, and the history stops at a later step")
            })
        } else {
            compared
                .entry(witness)
                .or_insert_with(|| match (witness, ids.last()) {
                    (Some(step), _) => refusal(
                        result(history, step, false, ResultCheck::Shape),
                        "after a later step",
                    ),
                    (None, Some(last)) => refusal(
                        result(history, *last, true, ResultCheck::NextCut),
                        "with the finished body",
                    ),
                    (None, None) => Some(format!("{UNPROVEN}: the history holds no step")),
                })
                .clone()
        }?;
        Some((history.sources.get(&id).copied(), subject, why))
    });
    let Some((source, subject, why)) = stop else {
        return;
    };
    let reason = format!("{subject}: {why}");
    let Some(source) = source else {
        mapping.result = Err(reason);
        return;
    };
    if let Some(outcome) = mapping.features.get_mut(source) {
        outcome.status = FeatureStatus::Blocked;
        outcome.reason = Some(why);
    }
    shorten(mapping, source, reason);
}

#[cfg(test)]
#[path = "late_join/tests.rs"]
mod tests;
