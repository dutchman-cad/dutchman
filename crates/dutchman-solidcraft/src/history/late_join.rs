//! An open profile join in the middle of a history, where the source stores no body after it.
//!
//! The region such a join adds can also fill a hole or a gap, so only the source's bodies prove
//! it. The first later step with stored bodies, or else the finished body, compares the join
//! together with every step up to there. An extrude whose end only the source's bodies can prove
//! waits in the same way. So does a step the decoder read on an assumption ([`super::assumed`]),
//! which the bodies stored right after it can prove as well. Only those prove an assumed face
//! pick: a face on the other side can leave a whole body that measures almost the same.

use std::collections::BTreeMap;

use dutchman_core::{FeatureStatus, Severity};
use serde_json::Value;

use super::{assumed, extrude, infer::Fit, next_end, shorten, History, Mapping, ResultCheck};

/// The most comparisons first made for the steps read on an assumption. With more such steps
/// than this, neighbors share the comparison of the last of them, and are told apart only
/// when it fails.
const READINGS: usize = 8;

const UNPROVEN: &str =
    "an open profile join is not proved against the recorded result or final solid; not supported yet";

/// Why nothing speaks for a step of a history that stops later.
const NOTHING_STORED: &str =
    "the history stops at a later step, and the bodies the file stores around this one are missing or not known closely enough to compare";

/// Why nothing speaks for an assumed face pick.
const NOT_STORED: &str =
    "the file stores nothing right after the step that is known closely enough to compare";
const NOT_SETTLED: &str =
    "the bodies the file stores right after the step could not be compared closely enough";

/// A step that a later comparison has to prove.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Late {
    /// The source feature as the report names it.
    subject: String,
    /// Why it stops without a proof, for an extrude that ends at a stated place, and the least
    /// volume between that place and the other one.
    place: Option<(&'static str, f64)>,
    /// What the decoder assumed to read the step.
    reading: Option<&'static str>,
    /// Whether the step waits for its reading alone.
    only_read: bool,
    /// What the report says of the step once it is proven.
    note: Option<String>,
}

impl Late {
    pub(super) fn new(subject: &str, place: Option<(&'static str, f64)>) -> Self {
        Self {
            subject: subject.to_owned(),
            place,
            reading: None,
            only_read: false,
            note: None,
        }
    }

    /// The same step, with what `earlier` says was assumed to read it.
    pub(super) fn after(self, earlier: Option<&Self>) -> Self {
        Self {
            reading: earlier.and_then(|earlier| earlier.reading),
            ..self
        }
    }

    /// A step for which the decoder assumed `reading`. Its own stored bodies can prove it.
    pub(super) fn assumed(subject: &str, reading: &'static str) -> Self {
        Self {
            reading: Some(reading),
            only_read: true,
            ..Self::new(subject, None)
        }
    }

    /// The same step, with what the report says of it once it is proven.
    pub(super) fn noting(self, note: Option<String>) -> Self {
        Self { note, ..self }
    }

    /// Whether only the state stored right after the step can prove it.
    fn is_pick(&self) -> bool {
        self.reading == Some(assumed::PICKED)
    }

    pub(super) fn is_assumed(&self) -> bool {
        self.reading.is_some()
    }

    /// The reason against a step that has no proof because of `why`.
    fn without(&self, why: &str) -> String {
        Unproven::Because(why.to_owned()).reason(&self.unproven())
    }

    fn unproven(&self) -> String {
        let refusal = self.place.map_or(UNPROVEN, |(refusal, _)| refusal);
        match self.reading {
            None => refusal.to_owned(),
            Some(reading) if self.only_read => format!(
                "the file doesn't say for certain {reading}, and the result doesn't confirm how it was read; not supported yet"
            ),
            Some(reading) => {
                format!("{refusal} (the file also doesn't say for certain {reading})")
            }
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

/// What the state stored right after a step says of how the decoder read it.
enum Own {
    Confirms,
    /// None is stored, or it isn't known closely enough to compare.
    Silent,
    /// The step left something else, or nothing that could be told from another reading.
    Refutes(Unproven),
}

/// Whether the source stores bodies after the step `id` that a replay can be compared with.
fn can_be_compared(history: &History, id: u64) -> bool {
    history.comparable.contains(&id) || history.volumes_after(id).is_some()
}

type Compared = BTreeMap<(Option<u64>, Option<(&'static str, u64)>, bool), Option<Unproven>>;

/// The comparisons made so far, each once.
struct Comparisons<'a, R> {
    ids: &'a [u64],
    /// Whether the finished body speaks for these steps. Not when the history stops later.
    finished: bool,
    result: &'a mut R,
    made: Compared,
}

impl<R: FnMut(&mut History, u64, bool, ResultCheck) -> Result<Fit, String>> Comparisons<'_, R> {
    /// Why the bodies stored after the step `witness`, or else the finished body, prove nothing
    /// of the step `id`.
    fn unproven(
        &mut self,
        history: &mut History,
        (id, late): (u64, &Late),
        witness: Option<u64>,
    ) -> Option<Unproven> {
        let read = late.reading.is_some();
        let (check, finished) = match late.place {
            Some((_, volume)) => (ResultCheck::Place(volume), ResultCheck::Place(volume)),
            // Centers alone show no pocket of another depth or on another side.
            None if read => (ResultCheck::Reading, ResultCheck::Reading),
            None => (ResultCheck::Shape, ResultCheck::NextCut),
        };
        let place = late
            .place
            .map(|(refusal, volume)| (refusal, volume.to_bits()));
        let result = &mut *self.result;
        let finished_speaks = self.finished;
        let last = self.ids.last();
        self.made
            .entry((witness, place, read))
            .or_insert_with(|| {
                let mut found = None;
                if let Some(step) = witness {
                    let place = if step == id {
                        "after the step"
                    } else {
                        "after a later step"
                    };
                    found = match result(history, step, false, check) {
                        // Stored, and yet not to be compared.
                        Ok(Fit::Unknown) => None,
                        fit => Some(Unproven::of(fit, place)),
                    };
                }
                found.unwrap_or_else(|| match last {
                    Some(last) if finished_speaks => Unproven::of(
                        result(history, *last, true, finished),
                        "with the finished body",
                    ),
                    _ => Some(Unproven::Because(NOTHING_STORED.to_owned())),
                })
            })
            .clone()
    }

    /// The first of the steps `group`, read on an assumption, that nothing confirms, and why.
    /// One comparison after the last of them speaks for all. When it fails, halving the group
    /// finds the step.
    fn first_unconfirmed(
        &mut self,
        history: &mut History,
        group: &[(u64, Late)],
    ) -> Option<(u64, Late, String)> {
        let mut group = group;
        let (last, late) = group.last()?;
        let mut witness = self.witness(history, *last);
        let mut why = self.unproven(history, (*last, late), witness)?;
        // The group's comparison fails with `why`, and everything before the group is confirmed.
        while group.len() > 1 && !matches!(why, Unproven::Exhausted(_)) {
            let (first, rest) = group.split_at(group.len() / 2);
            let (last, late) = first.last()?;
            let earlier = self.witness(history, *last);
            // The same comparison tells nothing apart.
            if earlier == witness {
                break;
            }
            match self.unproven(history, (*last, late), earlier) {
                None => group = rest,
                Some(reason) => (group, witness, why) = (first, earlier, reason),
            }
        }
        let (id, late) = group.first()?.clone();
        let why = why.reason(&late.unproven());
        Some((id, late, why))
    }

    /// What the state stored right after the step `id` says of how it was read.
    fn own_state(&mut self, history: &mut History, id: u64) -> Own {
        match (self.result)(history, id, false, ResultCheck::OwnState) {
            Ok(Fit::Unknown) => Own::Silent,
            fit => Unproven::of(fit, "after the step").map_or(Own::Confirms, Own::Refutes),
        }
    }

    /// The first step from `id` on whose bodies the source stores with their volumes.
    fn witness(&self, history: &History, id: u64) -> Option<u64> {
        self.ids
            .iter()
            .copied()
            .skip_while(|step| *step != id)
            .find(|step| can_be_compared(history, *step))
    }
}

/// Keeps each step of [`History::late_joins`] that the bodies stored after a later step prove,
/// or else the finished body. Steps that share a comparison stay or go together: the history
/// stops at the first of them. Steps read on an assumption are told apart where they can be.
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
    type Steps = Vec<(u64, Late)>;
    let waiting: Steps = ids
        .iter()
        .filter_map(|id| Some((*id, joins.get(id).filter(|late| !late.only_read)?.clone())))
        .collect();
    let mut comparisons = Comparisons {
        ids: &ids,
        finished: history.stop.is_none(),
        result,
        made: BTreeMap::new(),
    };
    // What a step did shows best right after it: a later one can remove a mistake again. Only a
    // step whose own state says nothing is left to the bodies after later steps, or at the end.
    let mut refuted = None;
    let mut silent = Steps::new();
    for id in &ids {
        let Some(late) = joins.get(id).filter(|late| late.reading.is_some()) else {
            continue;
        };
        match comparisons.own_state(history, *id) {
            Own::Confirms => {}
            Own::Silent | Own::Refutes(Unproven::Exhausted(_))
                if late.is_pick() && !history.comparable.contains(id) =>
            {
                refuted = Some((*id, late.clone(), late.without(NOT_STORED)));
                break;
            }
            Own::Silent if late.is_pick() => {
                refuted = Some((*id, late.clone(), late.without(NOT_SETTLED)));
                break;
            }
            Own::Silent if late.only_read => silent.push((*id, late.clone())),
            // The proof it needs anyway decides below.
            Own::Silent => {}
            // No state is stored that could speak for the step, so nothing is missed. Time is kept
            // for what decides then.
            Own::Refutes(Unproven::Exhausted(_)) if !history.comparable.contains(id) => {
                if late.only_read {
                    silent.push((*id, late.clone()));
                }
            }
            Own::Refutes(why) => {
                refuted = Some((*id, late.clone(), why.reason(&late.unproven())));
                break;
            }
        }
    }
    // What comes after a wrong step says nothing of the ones before it.
    if let Some(at) = refuted
        .as_ref()
        .and_then(|(wrong, _, _)| ids.iter().position(|id| id == wrong))
    {
        comparisons.ids = ids.get(..at).unwrap_or(&ids);
        comparisons.finished = false;
    }
    let stop = waiting.into_iter().find_map(|(id, late)| {
        let witness = comparisons
            .ids
            .iter()
            .copied()
            .skip_while(|step| *step != id)
            .skip(1)
            .find(|later| {
                if late.place.is_some() {
                    history.volumes_after(*later).is_some()
                } else if late.reading.is_some() {
                    can_be_compared(history, *later)
                } else {
                    next_end::stored_volumes(history, *later)
                }
            });
        let why = comparisons
            .unproven(history, (id, &late), witness)?
            .reason(&late.unproven());
        Some((id, late, why))
    });
    let unconfirmed = silent
        .chunks(silent.len().div_ceil(READINGS).max(1))
        .find_map(|group| comparisons.first_unconfirmed(history, group));
    // The history stops at the first of them.
    let at = |stop: &(u64, Late, String)| ids.iter().position(|id| *id == stop.0);
    let stop = [refuted, stop, unconfirmed]
        .into_iter()
        .flatten()
        .min_by_key(at);
    for id in ids
        .iter()
        .take(stop.as_ref().and_then(at).unwrap_or(ids.len()))
    {
        if let Some((late, note)) = joins
            .get(id)
            .and_then(|late| Some((late, late.note.as_ref()?)))
        {
            mapping.notes.push_coded(
                Severity::Info,
                late.subject.clone(),
                "history/delete-face-more-faces",
                note.clone(),
            );
        }
    }
    let Some((id, late, why)) = stop else {
        return;
    };
    let source = history.sources.get(&id).copied();
    let reason = format!("{}: {why}", late.subject);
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
