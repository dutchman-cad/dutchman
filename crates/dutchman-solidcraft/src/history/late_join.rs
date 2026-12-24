//! An open profile join in the middle of a history, where the source stores no body after it.
//!
//! The region such a join adds can also fill a hole or a gap, so only the source's bodies prove
//! it. The first later step with stored bodies, or else the finished body, compares the join
//! together with every step up to there. An extrude whose end only the source's bodies can prove
//! waits in the same way. So does a step the decoder read on an assumption ([`super::assumed`]),
//! which the bodies stored right after it can prove as well.

use std::collections::BTreeMap;

use dutchman_core::FeatureStatus;
use serde_json::Value;

use super::{extrude, infer::Fit, next_end, shorten, History, Mapping, ResultCheck};

/// The most comparisons made for the steps read on an assumption. With more such steps than
/// this, neighbours share the comparison of the last of them.
const READINGS: usize = 8;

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
    /// What the decoder assumed to read the step, for one that waits for that reason alone.
    reading: Option<&'static str>,
}

impl Late {
    pub(super) fn new(subject: &str, place: Option<(&'static str, f64)>) -> Self {
        Self {
            subject: subject.to_owned(),
            place,
            reading: None,
        }
    }

    /// A step for which the decoder assumed `reading`. Its own stored bodies can prove it.
    pub(super) fn assumed(subject: &str, reading: &'static str) -> Self {
        Self {
            reading: Some(reading),
            ..Self::new(subject, None)
        }
    }

    fn unproven(&self) -> String {
        match (self.place, self.reading) {
            (Some((refusal, _)), _) => refusal.to_owned(),
            (None, Some(reading)) => format!(
                "the file doesn't say for certain {reading}, and the result doesn't confirm how it was read; not supported yet"
            ),
            (None, None) => UNPROVEN.to_owned(),
        }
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

/// Why a comparison proves nothing.
#[derive(Clone)]
enum Unproven {
    /// The work allowance ran out, which says nothing of the step.
    Exhausted(String),
    Because(String),
}

impl Unproven {
    /// Why the comparison `fit`, made `place`, proves nothing. `None` when it proves the step.
    fn of(fit: Result<Fit, String>, place: &str) -> Option<Self> {
        match fit {
            Ok(Fit::Matches(_)) => None,
            Ok(Fit::Exhausted(why)) => Some(Self::Exhausted(why)),
            Ok(Fit::Differs(why)) => Some(Self::Because(format!("compared {place}: {why}"))),
            Ok(Fit::Unknown) => Some(Self::Because(
                "result verification is unavailable".to_owned(),
            )),
            Err(why) => Some(Self::Because(why)),
        }
    }

    /// The reason for a step that `unproven` is the reason against.
    fn reason(self, unproven: &str) -> String {
        match self {
            Self::Exhausted(why) => why,
            Self::Because(why) => format!("{unproven}: {why}"),
        }
    }
}

/// Whether the source stores the bodies after this step with their volumes, in the place where
/// the comparison looks for them.
fn compares(history: &History, id: u64) -> bool {
    if history.stored_bodies.contains_key(&id) {
        next_end::stored_volumes(history, id)
    } else {
        history.volumes_after(id).is_some()
    }
}

/// The step after which each step that waits for its reading alone is compared at the earliest:
/// itself, or the last of the neighbours it shares a comparison with.
fn readings(joins: &BTreeMap<u64, Late>, ids: &[u64]) -> BTreeMap<u64, u64> {
    let waiting: Vec<u64> = ids
        .iter()
        .copied()
        .filter(|id| joins.get(id).is_some_and(|late| late.reading.is_some()))
        .collect();
    waiting
        .chunks(waiting.len().div_ceil(READINGS).max(1))
        .filter_map(|group| Some((group, *group.last()?)))
        .flat_map(|(group, last)| group.iter().map(move |id| (*id, last)))
        .collect()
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
    let readings = readings(&joins, &ids);
    let waiting: Vec<(u64, Late, Option<u64>)> = ids
        .iter()
        .enumerate()
        .filter_map(|(at, id)| {
            let late = joins.get(id)?.clone();
            if let Some(from) = readings.get(id) {
                let witness = ids
                    .iter()
                    .copied()
                    .skip_while(|later| later != from)
                    .find(|later| compares(history, *later));
                return Some((*id, late, witness));
            }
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
    type Compared = BTreeMap<(Option<u64>, Option<(&'static str, u64)>), Option<Unproven>>;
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
                (Some(step), _) => Unproven::of(
                    result(history, step, false, check),
                    if step == id { "after the step" } else { "after a later step" },
                ),
                (None, Some(last)) if history.stop.is_none() => Unproven::of(
                    result(history, *last, true, finished),
                    "with the finished body",
                ),
                _ => Some(Unproven::Because(
                    "the file stores no body at this step or a later one, and the history stops at a later step"
                        .to_owned(),
                )),
            })
            .clone()?
            .reason(&unproven);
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
