//! A cut to the next face, tried as a cut through everything and kept only on proof.
//!
//! The two are the same cut when the swept region leaves the material once and meets nothing
//! behind it. The source does not say so. The bodies it stores after the step can, and so can
//! its finished body once every later step is rebuilt. Without either, the body rebuilt before
//! the step can: SolidCraft's To Next ends every part of the profile where it first leaves the
//! material, so when it leaves the same volume as the cut through everything, nothing lies
//! behind.

use dutchman_core::{FeatureStatus, Severity};
use serde_json::{json, Value};

use super::{extrude, infer::Fit, shorten, Context, History, Mapping, ResultCheck};

/// Marks an extrude whose next-face ends were written as through all. The history mapper takes
/// it off and records the feature in [`History::next_ends`].
pub(crate) const NEXT_RESULT: &str = "_next_result";

const JOIN: &str = "a join to the next face is not supported yet without stored input face geometry: the first face it meets is not known, and a join through everything would add material past that face";
const NEWER: &str = "a cut to the next face without a stored first face requires SolidCraft 0.60 or newer; choose a newer target to keep this feature editable";
const STOPPED: &str = "its end at the next face is not supported yet here: the history stops at a later step, so the finished body cannot show that nothing lies behind the first face, and the body before the step does not show it either";
const KEPT: &str = "The cut ends at the next face in the source and now runs through everything, which gives the same shape here. The link to the next face is not kept: material added behind the cut later is cut too";

const GROUP_JOIN: &str = "a join of several sketches to the next face is not supported yet: the first face each sketch meets is not known";

/// SolidCraft's words when To Next starts before the first face, where Solid Edge's next face
/// cut goes on to the first stretch of material ahead.
const STARTS_OUTSIDE: &str = "the profile starts outside the bodies";

/// How far apart, in millimeters, the two starts that bracket the first face come.
const FIRST_FACE: f64 = 0.01;

/// The most cuts one step over several sketches may have here: each costs one replay.
pub(crate) const MAX_GROUP: usize = 32;

/// The share of the body's volume below which two volumes are the same number.
const SAME_VOLUME: f64 = 1e-9;

/// The share of the smallest cut that the cuts of a step may seem to overlap: SolidCraft
/// measures curved walls from meshes.
const OVERLAP: f64 = 0.01;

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
    run_through(&mut all);
    Ok(Some(all))
}

/// Writes the next-face ends of `definition` as through all.
fn run_through(definition: &mut Value) {
    for side in SIDES {
        if let Some(termination) = definition.pointer_mut(&format!("/extent/{side}/termination")) {
            if termination.get("kind").and_then(Value::as_str) == Some("through_next") {
                *termination = json!({"kind": "through_all"});
            }
        }
    }
}

/// Writes the cuts of one step over several sketches as through all, and says whether they end
/// at the next face. A stored input is not used: it gives the first faces before the step, and
/// the step as a whole needs a proof of its own.
pub(super) fn group_as_through_all(recipes: &mut [Value], ctx: &Context) -> Result<bool, String> {
    let mut found = false;
    for definition in recipes
        .iter_mut()
        .filter_map(|recipe| recipe.get_mut("value"))
        .filter(|definition| ends_next(definition))
    {
        if definition.get("op").and_then(Value::as_str) != Some("cut") {
            return Err(GROUP_JOIN.to_owned());
        }
        run_through(definition);
        found = true;
    }
    if found && ctx.target_version < crate::SolidCraftVersion::V0_60_0 {
        return Err(NEWER.to_owned());
    }
    Ok(found)
}

/// Records the cuts written from `before` on as one step, when they end at the next face.
pub(super) fn note_group(history: &mut History, before: usize) {
    let cuts: Vec<u64> = history
        .features
        .iter()
        .skip(before)
        .filter(|row| row.get("operation").and_then(Value::as_str) == Some("cut"))
        .filter_map(|row| row.get("id").and_then(Value::as_u64))
        .collect();
    if let Some(last) = cuts.last().copied() {
        if history.next_ends.contains_key(&last) {
            history.next_groups.insert(last, cuts);
        }
    }
}

/// Writes the cuts `cuts`, all of one step, to end at the next face instead of running through
/// everything. False, with nothing changed, when one of them is not a one-sided cut through
/// everything or the step has another cut: a split step's other side is not marked.
pub(crate) fn end_at_next(history: &mut History, cuts: &[u64]) -> bool {
    let id_of = |row: &Value| row.get("id").and_then(Value::as_u64);
    let is_cut = |row: &Value| row.get("operation").and_then(Value::as_str) == Some("cut");
    let step = cuts.first().and_then(|cut| history.sources.get(cut));
    let other = history.features.iter().any(|row| {
        is_cut(row)
            && id_of(row).is_some_and(|id| !cuts.contains(&id) && history.sources.get(&id) == step)
    });
    let one_sided = |row: &Value| {
        row.get("extent").is_some_and(|extent| {
            extent.get("through_all").and_then(Value::as_bool) == Some(true)
                && ["through_all2", "distance2", "to2"]
                    .iter()
                    .all(|key| extent.get(key).is_none())
                && extent.get("direction").and_then(Value::as_str) != Some("symmetric")
        })
    };
    let fits = |cut: &u64| {
        history
            .features
            .iter()
            .any(|row| id_of(row) == Some(*cut) && is_cut(row) && one_sided(row))
    };
    if step.is_none() || other || !cuts.iter().all(fits) {
        return false;
    }
    for row in &mut history.features {
        if !id_of(row).is_some_and(|id| cuts.contains(&id)) {
            continue;
        }
        if let Some(extent) = row.get_mut("extent").and_then(Value::as_object_mut) {
            extent.remove("through_all");
            extent.insert("to_next".to_owned(), Value::Bool(true));
        }
    }
    true
}

/// Writes the one-sided cut `cut` to start `offset` along its sketch normal, and to end at the
/// next face when `to_next`. False when the history has no such cut from its sketch plane.
pub(crate) fn start_at(history: &mut History, cut: u64, offset: f64, to_next: bool) -> bool {
    if to_next && !end_at_next(history, &[cut]) {
        return false;
    }
    let Some(extent) = history
        .features
        .iter_mut()
        .find(|row| row.get("id").and_then(Value::as_u64) == Some(cut))
        .and_then(|row| row.get_mut("extent"))
        .and_then(Value::as_object_mut)
    else {
        return false;
    };
    if extent.contains_key("start_offset") || extent.contains_key("from") {
        return false;
    }
    let offset = format!("{} mm", super::helpers::clean(offset));
    extent.insert("start_offset".to_owned(), Value::String(offset));
    true
}

/// Why a cut through everything does more than cut the first stretch of material ahead of its
/// sketch; `None` when it does no more. `whole` is the volume of each body it leaves, and
/// `reach` how far the bodies before it lie ahead. `cut` gives the volumes a cut leaves that
/// starts that far ahead, through everything or, with `true`, to the next face.
///
/// The farthest start that leaves `whole` lies just before the first face. From just past it,
/// To Next cuts only the stretch it starts in, so equal volumes show that nothing lies behind
/// that stretch, and a face that is not flat and square to the cut leaves them unequal.
pub(crate) fn first_stretch_differs(
    whole: &[f64],
    reach: f64,
    cut: &mut impl FnMut(f64, bool) -> Result<Result<Vec<f64>, String>, String>,
) -> Result<Option<String>, String> {
    let nothing = || {
        Ok(Some(
            "no first face was found ahead of the sketch".to_owned(),
        ))
    };
    if !(reach.is_finite() && reach > 0.0) {
        return nothing();
    }
    let (mut before, mut past) = (0.0, reach);
    while past - before > FIRST_FACE {
        let middle = before + (past - before) / 2.0;
        if material_differs(whole, &cut(middle, false)??).is_none() {
            before = middle;
        } else {
            past = middle;
        }
    }
    let through = cut(past, false)??;
    if material_differs(whole, &through).is_none() {
        return nothing();
    }
    Ok(match cut(past, true)? {
        Ok(next) => material_differs(&through, &next),
        Err(why) => Some(why),
    })
}

/// Why the body To Next leaves is not the one the cut through everything leaves, from the volume
/// of each body; `None` when they are the same. To Next removes a part of what the cut through
/// everything removes, so equal volumes are equal bodies.
pub(crate) fn material_differs(through: &[f64], next: &[f64]) -> Option<String> {
    let whole: f64 = through.iter().sum();
    let ended: f64 = next.iter().sum();
    let noise = (whole.abs() * SAME_VOLUME).max(crate::tolerances::NO_VOLUME_MM3);
    let same = through.len() == next.len() && (ended - whole).abs() <= noise;
    (!same).then(|| "material lies behind the first face".to_owned())
}

/// Why the cuts of one step do not each end at a face of their own; `None` when they do.
/// `whole` is the volume before the step, `alone` the name of each cut with the volume it
/// leaves as the only one, and `after` the volume all of them leave.
///
/// When no two cuts remove the same material, no cut can open a wall that another one needs,
/// so their order changes nothing.
pub(crate) fn group_differs(
    whole: f64,
    alone: &[(String, f64)],
    after: f64,
) -> Result<Option<String>, String> {
    let noise = (whole.abs() * SAME_VOLUME).max(crate::tolerances::NO_VOLUME_MM3);
    let mut sum = 0.0;
    let mut smallest = f64::INFINITY;
    for (cut, left) in alone {
        let removed = whole - left;
        if !removed.is_finite() {
            return Err(format!("\"{cut}\" leaves no measured volume"));
        }
        if removed <= noise {
            return Ok(Some(format!(
                "\"{cut}\" meets no material, so it has no next face to end at"
            )));
        }
        sum += removed;
        smallest = smallest.min(removed);
    }
    let shared = sum - (whole - after);
    let allowed = noise.max(smallest * OVERLAP);
    if !shared.is_finite() || shared < -allowed {
        return Err("the volumes its cuts remove do not add up".to_owned());
    }
    Ok((shared > allowed).then(|| {
        "two of its cuts remove the same material, so one cut can open the wall where another one ends, and the result depends on their order".to_owned()
    }))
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

/// Why the cuts of one step over several sketches stop, whatever the later comparison says.
fn group_refusal(fit: Result<Fit, String>) -> Option<String> {
    match fit {
        Ok(Fit::Differs(why)) => Some(format!(
            "its ends at the next face over several sketches are not supported yet here: {why}"
        )),
        other => refusal(&other, false),
    }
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
pub(super) fn stored_volumes(history: &History, id: u64) -> bool {
    history
        .stored_bodies
        .get(&id)
        .is_some_and(|bodies| !bodies.is_empty() && bodies.iter().all(|b| b.volume.is_some()))
}

/// Keeps each cut of [`History::next_ends`] that the bodies stored after it prove. Without
/// stored bodies the finished body proves it, or else the body before the step, and then the cut
/// is written to end at the next face. A sketch outside the bodies keeps the cut through
/// everything when nothing lies behind the first stretch of material ([`first_stretch_differs`]).
/// The history stops at the first one that nothing proves.
/// It runs after
/// the other proofs, so the comparison with the finished body has every later step resolved.
/// All cuts share that one comparison. The cuts of one step over several sketches are one entry:
/// they are compared once, after the last, and first each must meet a wall of its own.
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
        let group = history
            .next_groups
            .contains_key(&id)
            .then(|| result(history, id, false, ResultCheck::NextGroup))
            .and_then(group_refusal);
        let why = if group.is_some() {
            group
        } else if stored_volumes(history, id) {
            refusal(&result(history, id, false, ResultCheck::NextCut), false)
        } else {
            let why = if history.stop.is_some() {
                Some(STOPPED.to_owned())
            } else {
                let fit = finished.get_or_insert_with(|| match last {
                    Some(last) => result(history, last, true, ResultCheck::NextCut),
                    None => Err("the history has no step to compare".to_owned()),
                });
                refusal(fit, others)
            };
            if let Some(why) = why {
                let witness = result(history, id, false, ResultCheck::NextWitness);
                let cuts = history
                    .next_groups
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| vec![id]);
                match witness {
                    Ok(Fit::Matches(_)) if end_at_next(history, &cuts) => continue,
                    // To Next from the sketch cuts nothing here, so it is started at the
                    // first face. The cut stays written through everything.
                    Ok(Fit::Differs(shown))
                        if cuts.len() == 1 && shown.contains(STARTS_OUTSIDE) =>
                    {
                        match result(history, id, false, ResultCheck::NextStretch) {
                            Ok(Fit::Matches(_)) => None,
                            _ => Some(format!("{why} ({shown})")),
                        }
                    }
                    Ok(Fit::Differs(shown) | Fit::Exhausted(shown)) | Err(shown) => {
                        Some(format!("{why} ({shown})"))
                    }
                    _ => Some(why),
                }
            } else {
                None
            }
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
