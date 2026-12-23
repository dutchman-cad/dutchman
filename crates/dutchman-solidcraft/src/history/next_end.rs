//! A cut to the next face, tried as a cut through everything and kept only on proof.
//!
//! The two are the same cut when the swept region leaves the material once and meets nothing
//! behind it. The source does not say so. The bodies it stores after the step can, and so can
//! its finished body once every later step is rebuilt.

use dutchman_core::{FeatureStatus, Severity};
use serde_json::{json, Value};

use super::{extrude, infer::Fit, shorten, Context, History, Mapping, ResultCheck};

/// Marks an extrude whose next-face ends were written as through all. The history mapper takes
/// it off and records the feature in [`History::next_ends`].
pub(crate) const NEXT_RESULT: &str = "_next_result";

const JOIN: &str = "a join to the next face is not supported yet without stored input face geometry: the first face it meets is not known, and a join through everything would add material past that face";
const NEWER: &str = "a cut to the next face without a stored first face requires SolidCraft 0.60 or newer; choose a newer target to keep this feature editable";
const STOPPED: &str = "its end at the next face is not supported yet here: only the finished body can show that nothing lies behind the first face, and the history stops at a later step";
const KEPT: &str = "The cut ends at the next face in the source and now runs through everything, which gives the same shape here. The link to the next face is not kept: material added behind the cut later is cut too";

const SIDES: [&str; 3] = ["side", "first", "second"];

fn ends_next(definition: &Value) -> bool {
    SIDES.iter().any(|side| {
        definition
            .pointer(&format!("/extent/{side}/termination/kind"))
            .and_then(Value::as_str)
            == Some("through_next")
    })
}

/// The definition of a next-face cut with those ends as through all, when nothing stored
/// gives its first face. `None` when the ordinary mapping applies.
pub(super) fn as_through_all(
    feature: &Value,
    definition: &Value,
    ctx: &Context,
) -> Result<Option<Value>, String> {
    if !ends_next(definition) {
        return Ok(None);
    }
    let states = ctx.arena("feature_input_topologies");
    if states.len() > 10_000 {
        return Ok(None);
    }
    let stated = states
        .iter()
        .any(|state| state.get("input_of") == feature.get("id"));
    match definition.get("op").and_then(Value::as_str) {
        Some("join") if !stated => return Err(JOIN.to_owned()),
        // A stored input proves the first face over the drawn profile only, not over the
        // region of an open or outside cut.
        Some("cut") if !stated || extrude::cuts_a_region(definition) => {}
        _ => return Ok(None),
    }
    if definition.get("solid").and_then(Value::as_bool) == Some(false) {
        return Ok(None);
    }
    if ctx.target_version < crate::SolidCraftVersion::V0_60_0 {
        return Err(NEWER.to_owned());
    }
    let mut all = definition.clone();
    for side in SIDES {
        if let Some(termination) = all.pointer_mut(&format!("/extent/{side}/termination")) {
            if termination.get("kind").and_then(Value::as_str) == Some("through_next") {
                *termination = json!({"kind": "through_all"});
            }
        }
    }
    Ok(Some(all))
}

/// Why a cut whose result differs from the source stops. `others` says that more steps follow,
/// so the difference can also be one of theirs.
pub(super) fn differs(why: &str, others: bool) -> String {
    if why.starts_with("feature \"") {
        return unmeasured(why);
    }
    let cause = if others {
        "other material lies behind the first face, or another step differs"
    } else {
        "other material lies behind the first face"
    };
    format!("its end at the next face is not supported yet here: as a cut through everything, its result differs from the source, so {cause}: {why}")
}

fn unmeasured(why: &str) -> String {
    format!("its end at the next face is not supported yet here: the result of a cut through everything could not be compared with the source: {why}")
}

fn refusal(fit: &Result<Fit, String>, others: bool) -> Option<String> {
    match fit {
        Ok(Fit::Matches(_)) => None,
        Ok(Fit::Differs(why)) => Some(differs(why, others)),
        Ok(Fit::Exhausted(why)) => Some(why.clone()),
        Ok(Fit::Unknown) => Some(unmeasured("result verification is unavailable")),
        Err(why) => Some(unmeasured(why)),
    }
}

/// Whether the source stores the bodies after this step with their volumes. Centers alone
/// cannot show a small cut through a second wall.
fn stored_volumes(history: &History, id: u64) -> bool {
    history
        .stored_bodies
        .get(&id)
        .is_some_and(|bodies| !bodies.is_empty() && bodies.iter().all(|b| b.volume.is_some()))
}

/// Keeps each cut of [`History::next_ends`] that the bodies stored after it prove, or else the
/// finished body, and stops the history at the first one that nothing proves. It runs after
/// the other proofs, so the comparison with the finished body has every later step resolved.
/// All cuts share that one comparison.
pub(super) fn prove(
    mapping: &mut Mapping,
    result: &mut impl FnMut(&mut History, u64, bool, ResultCheck) -> Result<Fit, String>,
) {
    let Ok(history) = &mut mapping.result else {
        return;
    };
    let ends = std::mem::take(&mut history.next_ends);
    if ends.is_empty() {
        return;
    }
    let id_of = |feature: &Value| feature.get("id").and_then(Value::as_u64);
    let builds = |feature: &Value| {
        !matches!(
            feature.get("type").and_then(Value::as_str),
            Some("sketch" | "plane" | "axis" | "point")
        )
    };
    let cuts: Vec<(u64, String, bool)> = history
        .features
        .iter()
        .enumerate()
        .filter_map(|(at, feature)| {
            let id = id_of(feature)?;
            let mut later = history.features.iter().skip(at.saturating_add(1));
            Some((id, ends.get(&id)?.clone(), later.any(builds)))
        })
        .collect();
    let last = history.features.last().and_then(id_of);
    let mut finished: Option<Result<Fit, String>> = None;
    let mut stop = None;
    for (id, subject, others) in cuts {
        let why = if stored_volumes(history, id) {
            refusal(&result(history, id, false, ResultCheck::NextCut), false)
        } else if history.stop.is_some() {
            Some(STOPPED.to_owned())
        } else {
            let fit = finished.get_or_insert_with(|| match last {
                Some(last) => result(history, last, true, ResultCheck::NextCut),
                None => Err("the history has no step to compare".to_owned()),
            });
            refusal(fit, others)
        };
        let Some(why) = why else {
            mapping
                .notes
                .push_coded(Severity::Info, subject, "history/next-end-as-all", KEPT);
            continue;
        };
        stop = Some((history.sources.get(&id).copied(), subject, why));
        break;
    }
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
#[path = "next_end/tests.rs"]
mod tests;
