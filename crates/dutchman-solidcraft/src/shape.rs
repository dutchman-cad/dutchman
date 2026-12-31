//! Compares the solids SolidCraft opens with what the source file says of their volume.
//!
//! The other checks compare a history with our own import of the same geometry, so a face that
//! was trimmed wrongly while reading is wrong on both sides. This one goes by a second
//! statement of the shape in the source, and only when that statement is reliable.

use dutchman_core::{
    MissingGeometry, Model, Report, Severity, ShapeSource, SourceShape, SourceSolid, Stage,
    VolumeDifference,
};

use crate::tolerances::{POSITION_DIAGONAL_RELATIVE, POSITION_MIN_MM};
use crate::verify::{Opened, Solid};
use crate::{missing, GEOMETRY, VOLUME_TOLERANCE};

/// The result has a solid whose volume clearly differs from the source's.
const DIFFERS: &str = "geometry/volume-differs";
/// Nothing in the source is reliable enough to compare the volume with.
const NOT_COMPARED: &str = "geometry/shape-not-compared";
/// The display mesh and the result differ in size, so either could be wrong.
const OTHER_SIZE: &str = "geometry/mesh-size-differs";

const OTHER_SIZE_WHY: &str = "its display mesh has another size than the converted solid, so \
    the mesh may be older than the model; check the size of the result";

const OTHER_COUNT: &str =
    "SolidCraft opens another number of solids than the file's display mesh shows";

/// What a comparison finds.
#[derive(Debug, PartialEq)]
enum Found {
    Same,
    Differs(Vec<VolumeDifference>),
    NotCompared(String),
    OtherSize,
}

/// Compares the solids of a part, as `opened`, with the volumes its source gives. A part that
/// already lacks something is reported as that: its volume is off for a known reason.
pub(crate) fn compare(model: &Model, opened: &Opened, report: &mut Report) {
    if model.ir.geometry.bodies.is_empty() || !missing::whole(model, opened, report) {
        return;
    }
    // A part that is already smaller than its display mesh says so: one message is enough, and
    // a volume record would take its place.
    let record = missing::record(model);
    if report.missing_geometry().any(|known| {
        known.same_part(&record) && (known.preview_size.is_some() || known.preview_area.is_some())
    }) {
        return;
    }
    let found = match SourceShape::of(model, report) {
        Ok(source) => judge(&source, &opened.solids),
        Err(why) => Found::NotCompared(why),
    };
    match found {
        Found::Same => {}
        Found::Differs(volumes) => {
            differs(model, volumes, report);
        }
        Found::NotCompared(why) => not_compared(report, &why),
        Found::OtherSize => report.push_coded_at(
            Stage::SolidCraft,
            Severity::Info,
            GEOMETRY,
            OTHER_SIZE,
            format!("the shape was not compared with the source file: {OTHER_SIZE_WHY}"),
        ),
    }
}

/// Reports each of `volumes` and records them as what the part lacks. Another part of the same
/// name and counts shares the record, so its volumes stay in it.
fn differs(model: &Model, volumes: Vec<VolumeDifference>, report: &mut Report) {
    for volume in &volumes {
        report.push_coded_at(
            Stage::SolidCraft,
            Severity::Degraded,
            GEOMETRY,
            DIFFERS,
            format!(
                "{}; compare it with your source before using it",
                volume.words(&format!("\"{}\"", model.name))
            ),
        );
    }
    let record = missing::record(model);
    let mut all = report
        .missing_geometry()
        .find(|known| known.same_part(&record))
        .map(|known| known.volumes.clone())
        .unwrap_or_default();
    all.extend(volumes);
    report.record_missing_geometry(MissingGeometry {
        volumes: all,
        ..record
    });
}

/// Compares a part of an assembly, opened by itself, with its `source`. Returns why it stays
/// uncompared, if it does. A part already reported as lacking something is left at that.
pub(crate) fn compare_part(
    model: &Model,
    opened: &Opened,
    source: &SourceShape,
    mirrored: bool,
    report: &mut Report,
) -> Option<String> {
    let record = missing::record(model);
    if report
        .missing_geometry()
        .any(|known| known.same_part(&record) && known.volumes.is_empty())
    {
        return None;
    }
    if !missing::whole(model, opened, report) {
        return Some("SolidCraft opens less of it by itself than was read".to_owned());
    }
    match judge(source, &opened.solids) {
        // The part is right, but that says nothing of the copy written for a reflection.
        Found::Same => mirrored
            .then(|| "its mirrored copy could not be matched with it in the assembly".to_owned()),
        Found::Differs(volumes) => {
            differs(model, volumes, report);
            None
        }
        Found::NotCompared(why) => Some(why),
        Found::OtherSize => Some(OTHER_SIZE_WHY.to_owned()),
    }
}

/// What [`settle`] looks for of one part of an assembly.
#[derive(Clone, Copy)]
pub(crate) struct Sought<'a> {
    /// Its source volumes, when it has them.
    pub source: Option<&'a SourceShape>,
    /// How often it is placed, and how many of those placements turn its box.
    pub placed: usize,
    pub turned: usize,
    /// Its source bodies.
    pub bodies: usize,
}

/// Which parts of an assembly its opened `solids` already show right. A part is settled when
/// there is a solid of its volume for each of its solids in each placement, and no part that
/// lacks one could claim the same solid. The solid must have its box too, except where there
/// is no box to compare: for a turned placement, and for the stated volume of a single body.
pub(crate) fn settle(parts: &[Sought<'_>], solids: &[Solid]) -> Vec<bool> {
    let mut demands = Vec::new();
    for (part, sought) in parts.iter().enumerate() {
        let Some(source) = sought.source.filter(|_| sought.placed > 0) else {
            continue;
        };
        // One stated volume for several bodies says nothing of each solid.
        if source.source == ShapeSource::StatedVolume && sought.bodies != 1 {
            continue;
        }
        for wanted in &source.solids {
            let turned = match wanted.sides {
                Some(_) => sought.turned.min(sought.placed),
                None => sought.placed,
            };
            for (units, boxed) in [(sought.placed - turned, true), (turned, false)] {
                if units == 0 {
                    continue;
                }
                let candidates: Vec<usize> = solids
                    .iter()
                    .enumerate()
                    .filter(|(_, solid)| {
                        (!boxed || same_size(wanted, solid))
                            && difference(source.source, wanted, solid.volume, solid.slack)
                                .is_none()
                    })
                    .map(|(slot, _)| slot)
                    .collect();
                demands.push(Demand {
                    part,
                    boxed,
                    units,
                    candidates,
                });
            }
        }
    }
    // Boxed demands first: they have fewer candidates to choose from.
    demands.sort_by_key(|demand| !demand.boxed);
    let mut owners = vec![None; solids.len()];
    let mut doubted = vec![false; demands.len()];
    for (demand, wanted) in demands.iter().enumerate() {
        if !(0..wanted.units).all(|_| claim(demand, &demands, &mut owners)) {
            if let Some(doubt) = doubted.get_mut(demand) {
                *doubt = true;
            }
        }
    }
    // Which of two parts lacks a solid both could claim cannot be told, so doubt spreads to
    // every demand that shares a candidate, and to the other solids of its part.
    let mut wanting: Vec<Vec<usize>> = vec![Vec::new(); solids.len()];
    let mut of_part: Vec<Vec<usize>> = vec![Vec::new(); parts.len()];
    for (demand, wanted) in demands.iter().enumerate() {
        for &slot in &wanted.candidates {
            if let Some(list) = wanting.get_mut(slot) {
                list.push(demand);
            }
        }
        if let Some(list) = of_part.get_mut(wanted.part) {
            list.push(demand);
        }
    }
    let mut spread: Vec<usize> = doubted
        .iter()
        .enumerate()
        .filter_map(|(demand, doubt)| doubt.then_some(demand))
        .collect();
    let mut followed = vec![false; solids.len()];
    while let Some(wanted) = spread.pop().and_then(|demand| demands.get(demand)) {
        let mut next: Vec<usize> = of_part.get(wanted.part).cloned().unwrap_or_default();
        for &slot in &wanted.candidates {
            if let (Some(followed), Some(list)) = (followed.get_mut(slot), wanting.get(slot)) {
                if !std::mem::replace(followed, true) {
                    next.extend(list);
                }
            }
        }
        for demand in next {
            if let Some(doubt) = doubted.get_mut(demand) {
                if !std::mem::replace(doubt, true) {
                    spread.push(demand);
                }
            }
        }
    }
    of_part
        .iter()
        .map(|own| !own.is_empty() && own.iter().all(|&d| doubted.get(d) == Some(&false)))
        .collect()
}

/// One source solid of a part, wanted once for each placement.
struct Demand {
    part: usize,
    /// Whether its candidates must have its box.
    boxed: bool,
    units: usize,
    /// The opened solids that could be it.
    candidates: Vec<usize>,
}

/// Gives `demand` one more solid, moving other demands to other candidates of theirs where
/// that frees one. `owners` says which demand has each solid.
fn claim(demand: usize, demands: &[Demand], owners: &mut [Option<usize>]) -> bool {
    let Some(own) = demands.get(demand) else {
        return false;
    };
    if let Some(&slot) = own
        .candidates
        .iter()
        .find(|&&slot| owners.get(slot) == Some(&None))
    {
        if let Some(owner) = owners.get_mut(slot) {
            *owner = Some(demand);
        }
        return true;
    }
    // Breadth first: who asked for each solid, and which solid each demand would give up.
    let mut asked: Vec<Option<usize>> = vec![None; owners.len()];
    let mut gives: Vec<Option<usize>> = vec![None; demands.len()];
    let mut queue = vec![demand];
    let mut next = 0;
    while let Some(&from) = queue.get(next) {
        next += 1;
        let Some(wanted) = demands.get(from) else {
            continue;
        };
        for &slot in &wanted.candidates {
            let Some(asker) = asked.get_mut(slot).filter(|asker| asker.is_none()) else {
                continue;
            };
            *asker = Some(from);
            match owners.get(slot).copied().flatten() {
                Some(owner) => {
                    let unseen = owner != demand && gives.get(owner) == Some(&None);
                    if let Some(gives) = gives.get_mut(owner).filter(|_| unseen) {
                        *gives = Some(slot);
                        queue.push(owner);
                    }
                }
                None => {
                    let mut free = Some(slot);
                    while let Some(slot) = free {
                        let taker = asked.get(slot).copied().flatten();
                        if let Some(owner) = owners.get_mut(slot) {
                            *owner = taker;
                        }
                        free = taker.and_then(|taker| gives.get(taker).copied().flatten());
                    }
                    return true;
                }
            }
        }
    }
    false
}

/// The most parts one reason names.
const NAMED: usize = 20;

/// The parts of an assembly that were compared with nothing, by the reason.
#[derive(Default)]
pub(crate) struct Uncompared(Vec<(String, Vec<String>)>);

impl Uncompared {
    pub(crate) fn add(&mut self, name: &str, why: impl Into<String>) {
        let why = why.into();
        let name = name.to_owned();
        match self.0.iter_mut().find(|(known, _)| *known == why) {
            Some((_, names)) => names.push(name),
            None => self.0.push((why, vec![name])),
        }
    }

    /// Says all of it in one note.
    pub(crate) fn report(self, report: &mut Report) {
        let count: usize = self.0.iter().map(|(_, names)| names.len()).sum();
        if count == 0 {
            return;
        }
        let groups: Vec<String> = self
            .0
            .iter()
            .map(|(why, names)| {
                let mut said = names
                    .iter()
                    .take(NAMED)
                    .map(|name| format!("\"{name}\""))
                    .collect::<Vec<_>>()
                    .join(", ");
                if names.len() > NAMED {
                    said.push_str(&format!(" and {} more", names.len() - NAMED));
                }
                format!("{said}: {why}")
            })
            .collect();
        let parts = if count == 1 {
            "1 part was".to_owned()
        } else {
            format!("{count} parts were")
        };
        report.push_coded_at(
            Stage::SolidCraft,
            Severity::Info,
            GEOMETRY,
            NOT_COMPARED,
            format!(
                "the shape of {parts} not compared with the source file: {}",
                groups.join("; ")
            ),
        );
    }
}

/// Says that nothing was compared, for a part whose source has a volume to compare with.
pub(crate) fn skipped(model: &Model, report: &mut Report, why: &str) {
    if SourceShape::of(model, report).is_ok() {
        not_compared(report, why);
    }
}

/// Says that the volume was compared with nothing, and why.
pub(crate) fn not_compared(report: &mut Report, why: &str) {
    report.push_coded_at(
        Stage::SolidCraft,
        Severity::Info,
        GEOMETRY,
        NOT_COMPARED,
        format!("the shape was not compared with the source file: {why}"),
    );
}

fn judge(source: &SourceShape, solids: &[Solid]) -> Found {
    // One volume stated for the whole part covers its solids however many there are.
    if source.source == ShapeSource::StatedVolume {
        let [stated] = source.solids.as_slice() else {
            return Found::NotCompared("the file states several volumes for its solids".to_owned());
        };
        let written = solids.iter().map(|solid| solid.volume).sum();
        let slack = solids.iter().map(|solid| solid.slack).sum();
        return match difference(source.source, stated, written, slack) {
            Some(volume) => Found::Differs(vec![volume]),
            None => Found::Same,
        };
    }
    if source.solids.len() != solids.len() {
        return Found::NotCompared(OTHER_COUNT.to_owned());
    }
    let Ok(pairs) = pairs(source, solids) else {
        return Found::OtherSize;
    };
    let volumes: Vec<_> = pairs
        .into_iter()
        .filter_map(|(wanted, solid)| difference(source.source, wanted, solid.volume, solid.slack))
        .collect();
    if volumes.is_empty() {
        Found::Same
    } else {
        Found::Differs(volumes)
    }
}

/// Each solid that a display mesh shows with the opened one it is, or why they can't be paired.
pub(crate) fn pairs<'a>(
    source: &'a SourceShape,
    solids: &'a [Solid],
) -> Result<Vec<(&'a SourceSolid, &'a Solid)>, &'static str> {
    if source.solids.len() != solids.len() {
        return Err(OTHER_COUNT);
    }
    let mut free: Vec<&Solid> = solids.iter().collect();
    let mut pairs = Vec::with_capacity(solids.len());
    for wanted in &source.solids {
        // SolidCraft does not keep the order or the names of imported solids. Of those with
        // the same box, the nearest volume is the one that raises no false alarm.
        let nearest = free
            .iter()
            .enumerate()
            .filter(|(_, solid)| same_size(wanted, solid))
            .min_by(|(_, a), (_, b)| {
                (a.volume - wanted.volume)
                    .abs()
                    .total_cmp(&(b.volume - wanted.volume).abs())
            })
            .map(|(slot, _)| slot);
        pairs.push((wanted, free.remove(nearest.ok_or(OTHER_SIZE_WHY)?)));
    }
    Ok(pairs)
}

/// Whether both boxes have the same sides, in any direction: the result can be turned.
fn same_size(wanted: &SourceSolid, solid: &Solid) -> bool {
    let (Some((wanted, error)), Some(sides)) = (wanted.sides, solid.sides) else {
        return false;
    };
    let diagonal = sides.iter().map(|side| side * side).sum::<f64>().sqrt();
    // Either end of a side may be off by what a replay's box may.
    let allowed = 2.0 * (POSITION_DIAGONAL_RELATIVE * diagonal).max(POSITION_MIN_MM) + error;
    wanted
        .iter()
        .zip(sides)
        .all(|(wanted, side)| (wanted - side).abs() <= allowed)
}

/// The difference between a written volume and the source's, when it is more than the check of
/// a replay allows and what the source's own number can be off by.
fn difference(
    from: ShapeSource,
    source: &SourceSolid,
    written: f64,
    slack: f64,
) -> Option<VolumeDifference> {
    ((written - source.volume).abs() > allowed(source, written, slack)).then(|| VolumeDifference {
        body: source.name.clone(),
        written,
        source: source.volume,
        from,
    })
}

/// How far a written volume may be from the source's for the same solid.
pub(crate) fn allowed(source: &SourceSolid, written: f64, slack: f64) -> f64 {
    (VOLUME_TOLERANCE * written.max(source.volume)).max(slack) + source.error
}

#[cfg(test)]
#[path = "shape_tests.rs"]
pub(crate) mod tests;
