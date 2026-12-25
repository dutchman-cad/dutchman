//! An open profile join in the middle of a history, where the source stores no body after it.
//!
//! The region such a join adds can also fill a hole or a gap, so only the source's bodies prove
//! it. The first later step with stored bodies, or else the finished body, compares the join
//! together with every step up to there. An extrude whose end only the source's bodies can prove
//! waits in the same way.

use std::collections::BTreeMap;

use dutchman_core::FeatureStatus;
use serde_json::Value;

use super::{extrude, infer::Fit, next_end, shorten, History, Mapping, ResultCheck};

const UNPROVEN: &str =
    "an open profile join is not proved against the recorded result or final solid; not supported yet";

/// A step that a later comparison has to prove.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Late {
    /// The source feature as the report names it.
    subject: String,
    /// Why it stops without a proof, for an extrude that ends at a stated place, and the least
    /// volume between that place and the other one.
    place: Option<(&'static str, f64)>,
}

impl Late {
    pub(super) fn new(subject: &str, place: Option<(&'static str, f64)>) -> Self {
        Self {
            subject: subject.to_owned(),
            place,
        }
    }

    fn unproven(&self) -> &'static str {
        self.place.map_or(UNPROVEN, |(refusal, _)| refusal)
    }
}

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

/// Why the comparison `fit`, made `place`, does not prove a step that `unproven` is the reason
/// against.
fn refusal(fit: Result<Fit, String>, place: &str, unproven: &str) -> Option<String> {
    match fit {
        Ok(Fit::Matches(_)) => None,
        Ok(Fit::Exhausted(why)) => Some(why),
        Ok(Fit::Differs(why)) => Some(format!("{unproven}: compared {place}: {why}")),
        Ok(Fit::Unknown) => Some(format!("{unproven}: result verification is unavailable")),
        Err(why) => Some(format!("{unproven}: {why}")),
    }
}

/// Keeps each step of [`History::late_joins`] that the bodies stored after a later step prove,
/// or else the finished body. Steps that share a comparison stay or go together: the history
/// stops at the first of them.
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
    let waiting: Vec<(u64, Late, Option<u64>)> = ids
        .iter()
        .enumerate()
        .filter_map(|(at, id)| {
            let late = joins.get(id)?.clone();
            let witness = ids
                .iter()
                .skip(at.saturating_add(1))
                .copied()
                .find(|later| {
                    if late.place.is_some() {
                        history.volumes_after(*later).is_some()
                    } else {
                        next_end::stored_volumes(history, *later)
                    }
                });
            Some((*id, late, witness))
        })
        .collect();
    type Compared = BTreeMap<(Option<u64>, Option<(&'static str, u64)>), Option<String>>;
    let mut compared: Compared = BTreeMap::new();
    let stop = waiting.into_iter().find_map(|(id, late, witness)| {
        let unproven = late.unproven();
        let (check, finished) = match late.place {
            Some((_, volume)) => (ResultCheck::Place(volume), ResultCheck::Place(volume)),
            None => (ResultCheck::Shape, ResultCheck::NextCut),
        };
        let place = late.place.map(|(refusal, volume)| (refusal, volume.to_bits()));
        let why = compared
            .entry((witness, place))
            .or_insert_with(|| match (witness, ids.last()) {
                (Some(step), _) => refusal(
                    result(history, step, false, check),
                    "after a later step",
                    unproven,
                ),
                (None, Some(last)) if history.stop.is_none() => refusal(
                    result(history, *last, true, finished),
                    "with the finished body",
                    unproven,
                ),
                _ => Some(format!(
                    "{unproven}: the file stores no body at this step or a later one, and the history stops at a later step"
                )),
            })
            .clone()?;
        Some((history.sources.get(&id).copied(), late.subject, why))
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
