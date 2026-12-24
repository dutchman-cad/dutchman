//! A hole the source drills to both sides of its sketch plane, written as two holes at the same
//! points, one for each side.
//!
//! SolidCraft picks the side of a sketch-point hole itself, and `flip` takes the other one. When
//! material lies on both sides, only a replay shows which side it picked, so the replay settles
//! the two flips before anything later is proven on these holes.
//!
//! A hole at sketch points that ends at a stated point, to both sides or not, has one side that
//! reaches the point. SolidCraft refuses the other one, so [`settle_ends`] turns such a hole.

use std::collections::BTreeSet;
use std::ops::Range;

use dutchman_core::{FeatureStatus, Report, Severity};
use serde_json::{json, Value};

use super::sketch::{dot, number, V3};
use super::{describe, extrude, face_profile, hole, name, Context, History, Mapping, Replayed};
use crate::tolerances::FACE_POSITION_MM as NEAR;

const MALFORMED: &str = "its hole to both sides is malformed";
const NEWER: &str = "a hole to both sides of its sketch needs SolidCraft 0.69 or newer; choose a newer target to keep this feature editable";
const DEPTH: &str = "a hole of fixed depth to both sides of its sketch is not supported yet: the file does not settle how the depth divides between the two sides";
const NEXT: &str = "a hole to the next face on both sides of its sketch needs one flat bore with complete stored cylindrical walls of one length at all its points; not supported yet without that proof";
const UNSETTLED: &str = "its hole to both sides has an entry form or a thread, and no replay shows which side SolidCraft drills it on";
const ENTRY: &str = "a counterbore or countersink on a hole to both sides is not supported yet here: SolidCraft does not start it at the sketch plane on the stated side";

/// Maps a hole marked `both_sides`. The hole on the stated side goes to `ctx.extra`, which is
/// written first; the hole on the other side is returned and keeps the source name.
pub(super) fn map(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    report: &mut Report,
) -> Result<Value, String> {
    if definition.get("both_sides").and_then(Value::as_bool) != Some(true) {
        return Err(MALFORMED.to_owned());
    }
    if !crate::VersionGate::HoleBothSides.supported(ctx.target_version) {
        return Err(NEWER.to_owned());
    }
    let flagged = |key: &str| definition.get(key).and_then(Value::as_bool) == Some(true);
    let undirected = definition
        .get("placements")
        .and_then(Value::as_array)
        .is_some_and(|rows| {
            rows.iter()
                .any(|row| row.get("kind").and_then(Value::as_str) != Some("directed"))
        });
    if undirected || flagged("prove_design_entry") || flagged("infer_target_face") {
        return Err("a hole to both sides of its sketch needs a stated drilling direction and a stated target; not supported yet for this placement".to_owned());
    }
    match definition.pointer("/extent/kind").and_then(Value::as_str) {
        Some("through_all") => {
            let pair = Pair::map(feature, definition, ctx, report)?;
            pair.write(feature, definition, ctx, report)
        }
        Some("to_first") => next_faces(feature, definition, ctx, report),
        None => Err("its hole extent is not resolved".to_owned()),
        Some("unresolved") => Err("its hole end condition is not supported yet: the source decoder did not resolve its termination; keep the imported shape".to_owned()),
        Some("blind") => Err(DEPTH.to_owned()),
        Some(_) => Err("a hole to both sides of its sketch that ends at a chosen face, point, or shape is not supported yet".to_owned()),
    }
}

/// The two holes, before they are written.
struct Pair {
    /// The hole on the stated side, with the entry form and thread of the source.
    stated: Value,
    /// The plain bore on the other side.
    other: Value,
    position: V3,
    direction: V3,
    /// The proofs of the stated hole in `ctx.blends`.
    proofs: Range<usize>,
}

impl Pair {
    /// Maps a through-all definition as the ordinary one-sided hole and adds its other side.
    fn map(
        feature: &Value,
        definition: &Value,
        ctx: &mut Context,
        report: &mut Report,
    ) -> Result<Self, String> {
        let earlier = ctx.blends.len();
        let stated = hole::map(feature, definition, ctx, report)?;
        let proofs = earlier..ctx.blends.len();
        let position = vector(stated.get("position")).ok_or(MALFORMED)?;
        let direction = vector(stated.get("direction")).ok_or(MALFORMED)?;
        let mut other = stated.clone();
        let id = ctx.id();
        let fields = other.as_object_mut().ok_or(MALFORMED)?;
        for key in ["thread", "hand", "thread_class", "thread_depth"] {
            fields.remove(key);
        }
        fields.insert("id".to_owned(), json!(id));
        fields.insert("direction".to_owned(), json!(opposite(direction)));
        fields.insert("hole".to_owned(), json!({"type": "simple"}));
        flip(&mut other);
        Ok(Self {
            stated,
            other,
            position,
            direction,
            proofs,
        })
    }

    fn write(
        mut self,
        feature: &Value,
        definition: &Value,
        ctx: &mut Context,
        report: &mut Report,
    ) -> Result<Value, String> {
        let label = name(feature).unwrap_or("Hole");
        let plain = self.stated.pointer("/hole/type").and_then(Value::as_str) == Some("simple")
            && self.stated.get("thread").is_none();
        if let Some(fields) = self.stated.as_object_mut() {
            fields.insert("name".to_owned(), json!(format!("{label} (first side)")));
        }
        extrude::prove_next_extra(ctx, self.proofs);
        if definition.get("infer_target_body").and_then(Value::as_bool) == Some(true) {
            ctx.blends.push(face_profile::inferred_hole_body(
                self.position,
                opposite(self.direction),
            )?);
        }
        ctx.extra.push(self.stated);
        let mut note =
            "it drills to both sides of its sketch, so Dutchman wrote one hole for each side"
                .to_owned();
        if !plain {
            note.push_str(
                "; only the side that the source states has its entry form and its thread",
            );
        }
        report.push(Severity::Info, describe(feature), note);
        Ok(self.other)
    }
}

/// A hole to the next face on each side: every side ends where the stored walls of the finished
/// bore end. A side without a wall drilled nothing and gets no hole.
fn next_faces(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    report: &mut Report,
) -> Result<Value, String> {
    let text = |pointer: &str| definition.pointer(pointer).and_then(Value::as_str);
    if text("/shape/construction/value/kind/kind") != Some("simple")
        || text("/bottom/kind") == Some("angled")
        || text("/start/kind") == Some("datum")
        || text("/face/kind") == Some("datum")
    {
        return Err(NEXT.to_owned());
    }
    let radius = number(definition.pointer("/shape/diameter")).ok_or(NEXT)? / 2.0;
    // Written like a hole through all, then ended at the proven points.
    let mut through = definition.clone();
    through
        .as_object_mut()
        .ok_or(MALFORMED)?
        .insert("extent".to_owned(), json!({"kind": "through_all"}));
    let mut pair = Pair::map(feature, &through, ctx, report)?;
    let mut depths = None;
    let body = hole::StoredBody::new(ctx.geometry).ok_or(NEXT)?;
    let places =
        hole::places(pair.stated.get("points"), pair.position, definition, ctx).ok_or(MALFORMED)?;
    for place in places {
        let found = hole::stored_first_depths(&body, place, pair.direction, radius).ok_or(NEXT)?;
        let first = *depths.get_or_insert(found);
        if !same_depth(first.0, found.0) || !same_depth(first.1, found.1) {
            return Err(NEXT.to_owned());
        }
    }
    let (along, against) = depths.ok_or(NEXT)?;
    let end = |depth: f64| {
        let mut at = pair.position;
        for (at, step) in at.iter_mut().zip(pair.direction) {
            *at += step * depth;
        }
        json!(at)
    };
    // An end point keeps the depth measured from the sketch plane, wherever the bore starts.
    let ends = (along.map(end), against.map(|depth| end(-depth)));
    let set = |row: &mut Value, end: Value| {
        if let Some(fields) = row.as_object_mut() {
            fields.insert("to".to_owned(), end);
        }
    };
    report.push(
        Severity::Info,
        describe(feature),
        hole::first_face_note(feature, ctx),
    );
    let one_side = "it drills to both sides of its sketch, but the original shape has no bore on one side, so Dutchman wrote one hole";
    match ends {
        (Some(along), Some(against)) => {
            set(&mut pair.stated, along);
            set(&mut pair.other, against);
            pair.write(feature, definition, ctx, report)
        }
        (Some(along), None) => {
            set(&mut pair.stated, along);
            report.push(Severity::Info, describe(feature), one_side);
            Ok(pair.stated)
        }
        (None, Some(against)) => {
            set(&mut pair.other, against);
            report.push(Severity::Info, describe(feature), one_side);
            Ok(pair.other)
        }
        (None, None) => Err(NEXT.to_owned()),
    }
}

fn same_depth(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() <= NEAR,
        (None, None) => true,
        _ => false,
    }
}

pub(super) fn vector(value: Option<&Value>) -> Option<V3> {
    let [x, y, z] = value?.as_array()?.as_slice() else {
        return None;
    };
    Some([x.as_f64()?, y.as_f64()?, z.as_f64()?])
}

fn opposite(direction: V3) -> V3 {
    direction.map(|part| 0.0 - part)
}

/// Turns a sketch-point hole to the other side of its sketch. A hole placed by its position
/// and direction has no side control and follows its direction.
fn flip(hole: &mut Value) {
    let Some(points) = hole.get_mut("points").and_then(Value::as_object_mut) else {
        return;
    };
    if points.get("flip").and_then(Value::as_bool) == Some(true) {
        points.remove("flip");
    } else {
        points.insert("flip".to_owned(), json!(true));
    }
}

/// Records the two holes in the features written for a source hole from `before` on.
pub(super) fn note(history: &mut History, before: usize) {
    let holes: Vec<u64> = history
        .features
        .iter()
        .skip(before)
        .filter(|row| row.get("type").and_then(Value::as_str) == Some("hole"))
        .filter_map(|row| row.get("id").and_then(Value::as_u64))
        .collect();
    if let [stated, other] = holes.as_slice() {
        history.hole_sides.insert(*other, *stated);
    }
}

/// The words of SolidCraft's refusal of an end point behind the hole.
const END_BEHIND: &str = "To object is not ahead of the hole";
const NO_SIDE: &str = "SolidCraft finds its stated end behind the hole both with and without `flip`: from its sketch plane neither setting drills toward the end at every sketch point; not supported yet";

/// A hole that cannot stay: its feature id and why.
type Stop = (u64, String);

/// Turns each hole at sketch points whose stated end SolidCraft's replay finds behind it, and
/// keeps the turn only where the replay then accepts the hole. A hole whose replay gives no
/// answer stays as written. Returns the holes that cannot stay.
pub(super) fn settle_ends(
    mapping: &mut Mapping,
    replay: &mut impl FnMut(&History, &[u64], bool) -> Replayed,
) -> Vec<Stop> {
    let mut stops = Vec::new();
    let Ok(history) = &mut mapping.result else {
        return stops;
    };
    for at in 0..history.features.len() {
        let Some(row) = history.features.get(at) else {
            continue;
        };
        if row.get("points").is_none() || row.get("to").is_none() {
            continue;
        }
        let (Some(id), Some(name)) = (
            row.get("id").and_then(Value::as_u64),
            row.get("name").and_then(Value::as_str),
        ) else {
            continue;
        };
        let own = format!("feature \"{name}\" failed there");
        // SolidCraft's answer on this hole: `None` when an earlier step fails or nothing
        // answers, and so the hole was not tried.
        let mut tried = |history: &History| -> Option<Result<(), String>> {
            match replay(history, &[id], false).ok()?.pop()? {
                Ok(_) => Some(Ok(())),
                Err(why) if why.starts_with(&own) => Some(Err(why)),
                Err(_) => None,
            }
        };
        if !matches!(tried(history), Some(Err(why)) if why.contains(END_BEHIND)) {
            continue;
        }
        if let Some(row) = history.features.get_mut(at) {
            flip(row);
        }
        let turned = tried(history);
        if matches!(turned, Some(Ok(()))) {
            continue;
        }
        if let Some(row) = history.features.get_mut(at) {
            flip(row);
        }
        if let Some(Err(why)) = turned {
            let why = if why.contains(END_BEHIND) {
                NO_SIDE.to_owned()
            } else {
                format!("SolidCraft refuses the hole turned toward its stated end: {why}")
            };
            stops.push((id, why));
        }
    }
    stops
}

/// Settles which side each hole of a pair drills, on SolidCraft's replay. A pair whose replay
/// fails stays listed in [`History::hole_sides`]. Returns the first pair that cannot stay.
pub(super) fn settle(
    mapping: &mut Mapping,
    replay: &mut impl FnMut(&History, &[u64], bool) -> Replayed,
) -> Option<Stop> {
    let Ok(history) = &mut mapping.result else {
        return None;
    };
    let mut stop = None;
    for (other, stated) in std::mem::take(&mut history.hole_sides) {
        match settle_pair(history, stated, other, replay) {
            Ok(true) => {}
            Ok(false) => {
                history.hole_sides.insert(other, stated);
            }
            Err(why) => {
                stop.get_or_insert((other, why));
            }
        }
    }
    stop
}

/// Whether the pair is settled; `Ok(false)` when the replay gives no answer.
fn settle_pair(
    history: &mut History,
    stated: u64,
    other: u64,
    replay: &mut impl FnMut(&History, &[u64], bool) -> Replayed,
) -> Result<bool, String> {
    let id_of = |row: &Value| row.get("id").and_then(Value::as_u64);
    let Some(at) = history
        .features
        .iter()
        .position(|row| id_of(row) == Some(stated))
    else {
        return Ok(true);
    };
    let Some(before) = at
        .checked_sub(1)
        .and_then(|before| history.features.get(before))
        .and_then(id_of)
    else {
        return Ok(true);
    };
    let Some(row) = history.features.get(at) else {
        return Ok(true);
    };
    let (Some(position), Some(direction), Some(_)) = (
        vector(row.get("position")),
        vector(row.get("direction")),
        row.get("points"),
    ) else {
        return Ok(true);
    };
    let entry_form = matches!(
        row.pointer("/hole/type").and_then(Value::as_str),
        Some("counterbore" | "countersink")
    );
    let turn = |history: &mut History, id: u64| {
        if let Some(row) = history
            .features
            .iter_mut()
            .find(|row| id_of(row) == Some(id))
        {
            flip(row);
        }
    };
    let mut look = |history: &History| -> Option<[BTreeSet<Edge>; 3]> {
        let steps = replay(history, &[before, stated, other], false).ok()?;
        let [before, stated, other] = steps.as_slice() else {
            return None;
        };
        let edges = |step: &Result<crate::verify::Replay, String>| {
            step.as_ref()
                .ok()
                .map(|step| edges(step, position, direction))
        };
        Some([edges(before)?, edges(stated)?, edges(other)?])
    };
    let only_wrong = |seen: &[BTreeSet<Edge>; 3]| {
        let [before, stated, _] = seen;
        made(before, stated, Side::Against) && !made(before, stated, Side::Along)
    };

    let Some(mut seen) = look(history) else {
        return Ok(false);
    };
    if only_wrong(&seen) {
        turn(history, stated);
        turn(history, other);
        match look(history) {
            Some(turned) if !only_wrong(&turned) => seen = turned,
            _ => {
                turn(history, stated);
                turn(history, other);
            }
        }
    }
    let [body, first, both] = &seen;
    if entry_form && made(body, first, Side::Against) {
        return Err(ENTRY.to_owned());
    }
    // The second hole can only change the body on its own side. When it changes nothing, that
    // side is empty, or SolidCraft drilled the first side again.
    if first == both {
        turn(history, other);
        let changed = look(history).is_some_and(|[_, first, both]| first != both);
        if !changed {
            turn(history, other);
        }
    }
    Ok(true)
}

/// The first pair still unsettled whose stated side matters: it has an entry form or a thread,
/// and SolidCraft may drill it on the other side. A plain pair drills both sides either way.
pub(super) fn unsettled(mapping: &Mapping) -> Option<Stop> {
    let history = mapping.result.as_ref().ok()?;
    history
        .hole_sides
        .iter()
        .find(|(_, stated)| {
            history
                .features
                .iter()
                .find(|row| row.get("id").and_then(Value::as_u64) == Some(**stated))
                .is_some_and(|row| {
                    row.get("thread").is_some()
                        || row.pointer("/hole/type").and_then(Value::as_str) != Some("simple")
                })
        })
        .map(|(other, _)| (*other, UNSETTLED.to_owned()))
}

/// Where an edge lies from the sketch plane, seen along the stated drilling direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Side {
    Along,
    Against,
    /// On the plane, or on both sides of it.
    Plane,
}

/// An edge by its place in nanometers, with the side it lies on.
pub(super) type Edge = (Side, [i64; 10]);

pub(super) fn edges(replay: &crate::verify::Replay, position: V3, direction: V3) -> BTreeSet<Edge> {
    let height = |point: V3| dot(point, direction) - dot(position, direction);
    #[allow(clippy::cast_possible_truncation)]
    let rounded = |value: f64| (value * 1e6).round() as i64;
    replay
        .bodies
        .iter()
        .flat_map(|(_, edges)| edges)
        .map(|edge| {
            let heights = [edge.start, edge.mid, edge.end].map(height);
            let side = if heights.iter().all(|height| *height > NEAR) {
                Side::Along
            } else if heights.iter().all(|height| *height < -NEAR) {
                Side::Against
            } else {
                Side::Plane
            };
            let (start, end) = (edge.start.map(rounded), edge.end.map(rounded));
            let [[a, b, c], [d, e, f]] = [start.min(end), start.max(end)];
            let [g, h, i] = edge.mid.map(rounded);
            (side, [a, b, c, d, e, f, g, h, i, rounded(edge.length)])
        })
        .collect()
}

/// Whether a step made an edge that lies wholly on `side`. An edge it only cut short ends at
/// the plane.
pub(super) fn made(before: &BTreeSet<Edge>, after: &BTreeSet<Edge>, side: Side) -> bool {
    after.difference(before).any(|(lies, _)| *lies == side)
}

/// Ends the history at a pair that cannot stay.
pub(super) fn stop_at(mapping: &mut Mapping, stop: Option<Stop>) {
    let (Some((id, why)), Ok(history)) = (stop, &mapping.result) else {
        return;
    };
    let kept = history
        .features
        .iter()
        .any(|row| row.get("id").and_then(Value::as_u64) == Some(id));
    let Some(source) = history.sources.get(&id).copied().filter(|_| kept) else {
        return;
    };
    let mut subject = "hole feature".to_owned();
    if let Some(outcome) = mapping.features.get_mut(source) {
        outcome.status = FeatureStatus::Blocked;
        outcome.reason = Some(why.clone());
        if let Some(name) = &outcome.name {
            subject = format!("feature \"{name}\"");
        }
    }
    super::shorten(mapping, source, format!("{subject}: {why}"));
}

#[cfg(test)]
#[path = "hole_sides/tests.rs"]
pub(super) mod tests;
