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
    if model.ir.geometry.bodies.is_empty() || !missing::whole(model, opened) {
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
            report.record_missing_geometry(MissingGeometry { volumes, ..record });
        }
        Found::NotCompared(why) => not_compared(report, &why),
        Found::OtherSize => report.push_coded_at(
            Stage::SolidCraft,
            Severity::Info,
            GEOMETRY,
            OTHER_SIZE,
            "the shape was not compared with the source file: its display mesh has another size \
             than the converted solid, so the mesh may be older than the model; check the size \
             of the result",
        ),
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
        return Found::NotCompared(
            "SolidCraft opens another number of solids than the file's display mesh shows"
                .to_owned(),
        );
    }
    let mut free: Vec<&Solid> = solids.iter().collect();
    let mut volumes = Vec::new();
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
        let Some(slot) = nearest else {
            return Found::OtherSize;
        };
        let solid = free.remove(slot);
        volumes.extend(difference(source.source, wanted, solid.volume, solid.slack));
    }
    if volumes.is_empty() {
        Found::Same
    } else {
        Found::Differs(volumes)
    }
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
    let allowed = (VOLUME_TOLERANCE * written.max(source.volume)).max(slack) + source.error;
    ((written - source.volume).abs() > allowed).then(|| VolumeDifference {
        body: source.name.clone(),
        written,
        source: source.volume,
        from,
    })
}

#[cfg(test)]
#[path = "shape_tests.rs"]
mod tests;
