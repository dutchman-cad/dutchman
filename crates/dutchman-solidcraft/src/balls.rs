//! Ball faces that may cover the wrong side of their edges, against the file's display mesh.
//!
//! cadmpeg says when it writes a sphere with no loop round its axis, so that a reader may take
//! the other side. A history's check compares with an import of the same STEP text, which can be
//! wrong the same way. Only the mesh the file keeps can confirm such a face.

use dutchman_core::{
    BallFace, MissingGeometry, Model, Report, ShapeSource, SourceShape, UnconfirmedBalls,
};

use crate::tolerances::PREVIEW_AREA_RELATIVE;
use crate::verify::Solid;
use crate::{missing, shape, step};

/// The most ball faces of one part whose volumes are told apart: every combination is tried.
const MAX_BALLS: usize = 8;

/// The ball faces of `model` of which its STEP text may not state the side. cadmpeg counts
/// them without saying which they are, so one makes all of them doubtful.
pub(crate) fn doubtful(model: &Model) -> Vec<BallFace> {
    let balls = model.turned_ball_faces();
    if balls.is_empty() || step::states_ball_sides(model) {
        return Vec::new();
    }
    balls
}

/// Why the source does not confirm the side of `balls` on a part whose `solids` SolidCraft
/// opened; `None` when its display mesh does.
pub(crate) fn unconfirmed(
    balls: &[BallFace],
    source: Result<&SourceShape, &str>,
    solids: &[Solid],
) -> Option<String> {
    let source = match source {
        Ok(source) => source,
        Err(why) => return Some(why.to_owned()),
    };
    if source.source != ShapeSource::DisplayMesh {
        return Some("the file states a volume, but no area to go with it".to_owned());
    }
    let pairs = match shape::pairs(source, solids) {
        Ok(pairs) => pairs,
        Err(why) => return Some(why.to_owned()),
    };
    let mut widest = 0.0_f64;
    for (wanted, solid) in pairs {
        let allowed = shape::allowed(wanted, solid.volume, solid.slack);
        if (solid.volume - wanted.volume).abs() > allowed {
            return Some("its display mesh has another volume".to_owned());
        }
        let (Some(mesh), Some(written)) = (wanted.area, solid.area) else {
            return Some("SolidCraft gives no area to compare with its display mesh".to_owned());
        };
        if (written - mesh).abs() > mesh * PREVIEW_AREA_RELATIVE {
            return Some("its display mesh has another area".to_owned());
        }
        widest = widest.max(allowed);
    }
    // The right volume can be off by `widest` one way and a wrong one by as much the other way.
    (!told_apart(balls, 2.0 * widest))
        .then(|| "its display mesh is too coarse to show the difference".to_owned())
}

/// Whether taking the wrong side of any of `balls` changes the volume by more than `limit`.
/// Such a face can add its ball or take it away, so several can cancel out.
fn told_apart(balls: &[BallFace], limit: f64) -> bool {
    if balls.len() > MAX_BALLS {
        return false;
    }
    let mut changes = vec![(0.0_f64, false)];
    for ball in balls {
        let volume = ball.volume();
        changes = changes
            .into_iter()
            .flat_map(|(sum, wrong)| [(sum, wrong), (sum + volume, true), (sum - volume, true)])
            .collect();
    }
    changes
        .into_iter()
        .all(|(sum, wrong)| !wrong || sum.abs() > limit)
}

/// Records that nothing confirms the side of `balls`: the part is then not complete, whatever
/// the check of its history says.
pub(crate) fn record(model: &Model, balls: Vec<BallFace>, why: String, report: &mut Report) {
    let record = missing::record(model);
    let known = report
        .missing_geometry()
        .find(|known| known.same_part(&record))
        .cloned()
        .unwrap_or(record);
    report.record_missing_geometry(MissingGeometry {
        balls: Some(UnconfirmedBalls { faces: balls, why }),
        ..known
    });
}

#[cfg(test)]
#[path = "balls_tests.rs"]
mod tests;
