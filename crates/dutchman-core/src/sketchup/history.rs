//! Sketches and extrusions for bodies that are outlines pushed along one direction.
//!
//! A SketchUp file holds faces and no steps, so these are worked out from the shape: the reader finds
//! the outlines, as [`dutchman_skp::Slabs`], when a history is asked for. They go into the design
//! layer of the neutral model, where every other format states its history, so that the writers
//! rebuild them and compare the result with the stored shape the same way.
//!
//! What the reader says is checked against the body here too: the outlines have to enclose the volume
//! of the stored shape, and every step has to touch what is there before it. A part with a body that
//! fails keeps its shape, without a history.
//!
//! The scopes that hold the steps are those of [`super::wires`], so that a part with drawn lines and
//! a history has both in one.

mod steps;
mod write;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::document::Design;
use cadmpeg_ir::CadIr;
use dutchman_skp::Document;

use super::{Definitions, HISTORY_LEFT_OUT, HISTORY_WORKED_OUT};
use crate::{Report, Severity};
use steps::Plan;

/// The steps that make the bodies of each definition, in order, by the number of the definition.
pub(super) type Steps = BTreeMap<usize, Vec<FeatureId>>;

/// The definition that was written for a part.
pub(super) struct Origin {
    /// Its place in the model's list of definitions, and that of its part in the file.
    pub(super) definition: usize,
    pub(super) part: usize,
    /// For each of its bodies, the true cylinders it was written with, each by the first of its
    /// faces, or nothing for one that is not solid.
    pub(super) bodies: Vec<Option<BTreeSet<usize>>>,
}

/// Bounds for the whole file. The parts after them keep their shape without a history.
const MOST_STEPS: usize = 1_000;
const MOST_SIDES: usize = 100_000;

/// Adds a history to every definition that can have one, and states the scopes of the design.
/// Returns the design as it is without a history, in case that fails the checks, or nothing when no
/// definition has one.
pub(super) fn file(
    ir: &mut CadIr,
    document: &Document,
    written: &Definitions,
    report: &mut Report,
) -> Option<Design> {
    // So far, the design holds the drawn lines only.
    let drawn = ir.design.clone();
    let steps = add(ir, document, written, report);
    written.drawings.file(ir, &written.list, &steps);
    if steps.is_empty() {
        return None;
    }
    let whole = std::mem::replace(&mut ir.design, drawn);
    written.drawings.file(ir, &written.list, &Steps::new());
    let mut plain = std::mem::replace(&mut ir.design, whole);
    plain.finalize();
    Some(plain)
}

/// Adds the features of every definition whose bodies all have slabs that fit them, and says which
/// steps each has.
fn add(ir: &mut CadIr, document: &Document, written: &Definitions, report: &mut Report) -> Steps {
    let (parts, without) = plans(document, &written.origins);
    let with = parts.len();
    let steps = match write::write(ir, &written.list, &parts) {
        Ok(steps) => steps,
        Err(why) => {
            report.push_coded(
                Severity::Info,
                "history",
                HISTORY_LEFT_OUT,
                format!("the sketches and extrusions worked out from the shape are left out, and the shape is complete: {why}"),
            );
            return Steps::new();
        }
    };
    if with > 0 {
        let (parts, their) = if with == 1 {
            ("part has", "its shape")
        } else {
            ("parts have", "their shapes")
        };
        report.push_coded(
            Severity::Info,
            "history",
            HISTORY_WORKED_OUT,
            format!(
                "{with} {parts} sketches and extrusions that were worked out from {their} and are not in the file, as SketchUp stores no steps. You can change the depth of each extrusion and the radius of each circle; other sizes have no dimension"
            ),
        );
    }
    if without > 0 {
        let parts = if without == 1 {
            "part keeps its shape without a history, as not all of it is"
        } else {
            "parts keep their shapes without a history, as not all of each is"
        };
        report.push_coded(
            Severity::Info,
            "history",
            HISTORY_LEFT_OUT,
            format!(
                "{without} {parts} solid and made of outlines pushed along one direction, more than one body has several levels, or it is too large to work out"
            ),
        );
    }
    steps
}

/// Whether every step after the first of a body can be joined to that body alone. Such a step joins
/// all bodies there are, so only the body that is made first can have any.
fn can_join(plans: &[Plan]) -> bool {
    plans.iter().filter(|plan| plan.steps.len() > 1).count() <= 1
}

/// The plans for the bodies of each definition that has one for all of them, by its number, and how
/// many definitions with bodies have none.
fn plans(document: &Document, origins: &[Origin]) -> (Vec<(usize, Vec<Plan>)>, usize) {
    let (mut steps_left, mut sides_left) = (MOST_STEPS, MOST_SIDES);
    let mut parts = Vec::new();
    let mut without = 0_usize;
    for origin in origins.iter().filter(|origin| !origin.bodies.is_empty()) {
        let bodies = document.parts.get(origin.part).map(|part| &part.bodies);
        let bodies = bodies.filter(|bodies| bodies.len() == origin.bodies.len());
        let plans = bodies.and_then(|bodies| {
            let mut plans = Vec::with_capacity(bodies.len());
            for (body, cylinders) in bodies.iter().zip(&origin.bodies) {
                let (cylinders, slabs) = (cylinders.as_ref()?, body.slabs.as_ref()?);
                // Taken off before the work, as a body that fails costs as much as one that
                // does not.
                sides_left = sides_left.checked_sub(steps::sides(slabs)?)?;
                let plan = steps::plan(body, slabs, cylinders)?;
                steps_left = steps_left.checked_sub(plan.steps.len())?;
                plans.push(plan);
            }
            can_join(&plans).then_some(plans)
        });
        match plans {
            Some(plans) => parts.push((origin.definition, plans)),
            None => without += 1,
        }
    }
    (parts, without)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;
