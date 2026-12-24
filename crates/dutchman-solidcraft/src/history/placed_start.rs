//! A hole that starts away from its profile sketch, at points the source states. SolidCraft
//! moves a free start onto the first face along the axis, so each such hole is written
//! `from_position`. SolidCraft refuses that where the start already lies on a face; there the
//! plain hole starts at the stated point. Only its replay tells which of the two applies.
//!
//! A hole at sketch points starts on its sketch plane, inside the material too, and SolidCraft
//! drills it against the sketch normal there. Where a Solid Edge hole drills along the normal
//! and no earlier step proves the material side, its replay tells whether it needs `flip`.

use std::collections::BTreeSet;

use dutchman_core::{Report, Severity};
use serde_json::{json, Value};

use super::hole_sides::{edges, made, vector, Side};
use super::sketch::V3;
use super::{describe, extrude, hole, name, Context, History, Mapping, Replayed};

/// Marks a written hole whose start, or drilled side, is still to be settled.
pub(super) const PENDING: &str = "_placed_start";
/// The words of SolidCraft's refusal of `from_position` for a start on a face.
const ON_A_FACE: &str = "already on a face";
const NEWER: &str = "a hole that starts away from its sketch needs SolidCraft 0.60 or newer; choose a newer target to keep this feature editable";
const PLACEMENT: &str = "a hole that starts away from its sketch needs stated positions, drilling directions, and target; not supported yet for this placement";
const BEHIND: &str =
    "its start lies on a face, and from there SolidCraft drills behind it; not supported yet";
const WRONG_SIDE: &str = "SolidCraft drills it against its stated direction from its sketch plane, and `flip` does not turn it; not supported yet";

/// Whether the hole starts at its stated points, wherever the body's faces are. Only the Solid
/// Edge reader places a hole that way; other readers' placed positions are entry points.
pub(super) fn applies(feature: &Value, definition: &Value) -> bool {
    feature
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| id.starts_with("solidedge:"))
        && definition.get("placements").is_some_and(Value::is_array)
        && ["profile", "face", "start", "both_sides"]
            .iter()
            .all(|key| definition.get(*key).is_none_or(Value::is_null))
}

/// Writes one hole for each position: SolidCraft takes `from_position` for one point only. The
/// holes before the last go to `ctx.extra`; the last keeps the source name.
pub(super) fn map(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    report: &mut Report,
) -> Result<Value, String> {
    if ctx.target_version < crate::SolidCraftVersion::V0_60_0 {
        return Err(NEWER.to_owned());
    }
    let placements = definition
        .get("placements")
        .and_then(Value::as_array)
        .filter(|rows| rows.len() <= 4096)
        .ok_or(PLACEMENT)?;
    if definition.get("infer_target_face").and_then(Value::as_bool) == Some(true)
        || placements
            .iter()
            .any(|row| row.get("kind").and_then(Value::as_str) != Some("directed"))
    {
        return Err(PLACEMENT.to_owned());
    }
    let (last, earlier) = placements.split_last().ok_or(PLACEMENT)?;
    let label = name(feature).unwrap_or("Hole");
    for (index, placement) in earlier.iter().enumerate() {
        let proofs = ctx.blends.len();
        let mut row = one(feature, definition, placement, ctx, report)?;
        if let Some(fields) = row.as_object_mut() {
            let number = index.saturating_add(1);
            fields.insert(
                "name".to_owned(),
                json!(format!("{label} (position {number})")),
            );
        }
        let proofs = proofs..ctx.blends.len();
        extrude::prove_next_extra(ctx, proofs);
        ctx.extra.push(row);
    }
    let row = one(feature, definition, last, ctx, report)?;
    if !earlier.is_empty() {
        report.push(
            Severity::Info,
            describe(feature),
            "it starts away from its sketch at several points, so Dutchman wrote one hole for each point",
        );
    }
    Ok(row)
}

/// The hole at `placement`.
fn one(
    feature: &Value,
    definition: &Value,
    placement: &Value,
    ctx: &mut Context,
    report: &mut Report,
) -> Result<Value, String> {
    let mut single = definition.clone();
    single
        .as_object_mut()
        .ok_or(PLACEMENT)?
        .insert("placements".to_owned(), json!([placement]));
    let mut row = hole::map(feature, &single, ctx, report)?;
    let fields = row.as_object_mut().ok_or(PLACEMENT)?;
    // `to` would move the end, and SolidCraft does not take it with `from_position`.
    if fields.contains_key("to") || fields.contains_key("points") {
        return Err(PLACEMENT.to_owned());
    }
    fields.insert("from_position".to_owned(), Value::Bool(true));
    fields.insert(PENDING.to_owned(), Value::Bool(true));
    Ok(row)
}

fn id_of(row: &Value) -> Option<u64> {
    row.get("id").and_then(Value::as_u64)
}

/// The ids of the holes still to be settled, with their private marks removed.
pub(super) fn take(mapping: &mut Mapping) -> BTreeSet<u64> {
    let mut pending = BTreeSet::new();
    if let Ok(history) = &mut mapping.result {
        for row in &mut history.features {
            let id = id_of(row);
            let marked = row
                .as_object_mut()
                .and_then(|fields| fields.remove(PENDING))
                .is_some();
            if let Some(id) = id.filter(|_| marked) {
                pending.insert(id);
            }
        }
    }
    pending
}

/// Settles the start of each pending hole on SolidCraft's replay, in timeline order. A hole
/// whose replay gives no answer stays pending. Returns the holes that cannot stay.
pub(super) fn settle(
    mapping: &mut Mapping,
    pending: &mut BTreeSet<u64>,
    replay: &mut impl FnMut(&History, &[u64], bool) -> Replayed,
) -> Vec<(u64, String)> {
    let mut stops = Vec::new();
    let Ok(history) = &mut mapping.result else {
        return stops;
    };
    for at in 0..history.features.len() {
        let Some(id) = history
            .features
            .get(at)
            .and_then(id_of)
            .filter(|id| pending.contains(id))
        else {
            continue;
        };
        match settle_one(history, at, id, replay) {
            Ok(false) => {}
            Ok(true) => {
                pending.remove(&id);
            }
            Err(why) => {
                pending.remove(&id);
                stops.push((id, why));
            }
        }
    }
    stops
}

/// The holes that no replay settled, with why they cannot stay.
pub(super) fn unsettled(pending: BTreeSet<u64>) -> impl Iterator<Item = (u64, String)> {
    pending.into_iter().map(|id| {
        let why = "no SolidCraft replay shows where the hole starts and which side it drills to";
        (id, why.to_owned())
    })
}

/// Whether the hole `id` at `at` is settled; `Ok(false)` when the replay gives no answer.
fn settle_one(
    history: &mut History,
    at: usize,
    id: u64,
    replay: &mut impl FnMut(&History, &[u64], bool) -> Replayed,
) -> Result<bool, String> {
    let Some(row) = history.features.get(at) else {
        return Ok(false);
    };
    let own = format!(
        "feature \"{}\" failed there",
        row.get("name").and_then(Value::as_str).unwrap_or("?")
    );
    let (position, direction) = (vector(row.get("position")), vector(row.get("direction")));
    if row.get("points").is_some() {
        let (Some(position), Some(direction)) = (position, direction) else {
            return Err(WRONG_SIDE.to_owned());
        };
        return settle_side(history, at, id, &own, (position, direction), replay);
    }
    let Some(step) = replay(history, &[id], false)
        .ok()
        .and_then(|mut steps| steps.pop())
    else {
        return Ok(false);
    };
    let why = match step {
        Ok(_) => return Ok(true),
        // An earlier step failed; this hole has not been tried.
        Err(why) if !why.starts_with(&own) => return Ok(false),
        Err(why) => why,
    };
    if !why.contains(ON_A_FACE) {
        return Err(format!(
            "SolidCraft refused the hole at its stated start: {why}"
        ));
    }
    let (Some(position), Some(direction), Some(before)) = (
        position,
        direction,
        at.checked_sub(1)
            .and_then(|before| history.features.get(before))
            .and_then(id_of),
    ) else {
        return Err(BEHIND.to_owned());
    };
    set_from_position(history, at, false);
    let steps = replay(history, &[before, id], false).ok();
    match steps.as_deref() {
        Some([Ok(before), Ok(after)]) => {
            let before = edges(before, position, direction);
            let after = edges(after, position, direction);
            if made(&before, &after, Side::Against) {
                Err(BEHIND.to_owned())
            } else {
                Ok(true)
            }
        }
        _ => {
            set_from_position(history, at, true);
            Ok(false)
        }
    }
}

/// Settles the side of the hole `id` at sketch points: `flip` where the replay shows it
/// drilled against its stated direction.
fn settle_side(
    history: &mut History,
    at: usize,
    id: u64,
    own: &str,
    (position, direction): (V3, V3),
    replay: &mut impl FnMut(&History, &[u64], bool) -> Replayed,
) -> Result<bool, String> {
    let Some(before) = at
        .checked_sub(1)
        .and_then(|before| history.features.get(before))
        .and_then(id_of)
    else {
        return Err(WRONG_SIDE.to_owned());
    };
    // The sides the hole made edges on, against and along its direction.
    let mut drilled = |history: &History| -> Result<Option<(bool, bool)>, String> {
        let Ok(mut steps) = replay(history, &[before, id], false) else {
            return Ok(None);
        };
        match (steps.pop(), steps.pop()) {
            (Some(Ok(after)), Some(Ok(before))) => {
                let before = edges(&before, position, direction);
                let after = edges(&after, position, direction);
                Ok(Some((
                    made(&before, &after, Side::Against),
                    made(&before, &after, Side::Along),
                )))
            }
            (Some(Err(why)), _) if why.starts_with(own) => Err(format!(
                "SolidCraft refused the hole at its sketch points: {why}"
            )),
            _ => Ok(None),
        }
    };
    match drilled(history)? {
        None => return Ok(false),
        Some((false, _)) => return Ok(true),
        Some((true, _)) => {}
    }
    set_flip(history, at, true);
    match drilled(history) {
        Ok(Some((false, true))) => Ok(true),
        Ok(Some(_)) => Err(WRONG_SIDE.to_owned()),
        Ok(None) => {
            set_flip(history, at, false);
            Ok(false)
        }
        Err(why) => Err(why),
    }
}

fn set_flip(history: &mut History, at: usize, flip: bool) {
    let points = history
        .features
        .get_mut(at)
        .and_then(|row| row.get_mut("points"))
        .and_then(Value::as_object_mut);
    if let Some(fields) = points {
        if flip {
            fields.insert("flip".to_owned(), Value::Bool(true));
        } else {
            fields.remove("flip");
        }
    }
}

fn set_from_position(history: &mut History, at: usize, from_position: bool) {
    if let Some(fields) = history.features.get_mut(at).and_then(Value::as_object_mut) {
        if from_position {
            fields.insert("from_position".to_owned(), Value::Bool(true));
        } else {
            fields.remove("from_position");
        }
    }
}

#[cfg(test)]
mod tests;
