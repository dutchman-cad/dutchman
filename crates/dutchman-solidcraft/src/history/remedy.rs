//! What to write in place of a face deletion SolidCraft refused.
//!
//! A source may take more faces off a body than were picked: where the faces around the gap
//! cannot close it, their neighbors go too. SolidCraft refuses such a pick. The states the source
//! stores before and after the step show which faces went, so the step is written once more with
//! all of them. When SolidCraft can't close that gap either, the body stored right after the step
//! stands in for it ([`super::base::freeze_changed`]). Both rest on stored states alone: without
//! them the history stops at the step, as it did.

use std::collections::{BTreeMap, BTreeSet};

use dutchman_core::design_history::states::StateIndex;
use dutchman_core::{FeatureOutcome, FeatureStatus, Model};

/// How a refused step is written instead.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Remedy {
    /// With every face the stored states show it removed, not only the picked ones.
    RemovedFaces,
    /// As the body stored right after it, for this reason.
    StoredBody(String),
}

/// The remedies of a design's refused steps, by source feature id.
pub(crate) type Remedies = BTreeMap<String, Remedy>;

/// Steps remedied in one design, at most. Each remedy maps and replays the history again.
pub(crate) const MAX_REMEDIES: usize = 24;

/// The step a history stops at because SolidCraft refused it, and the next remedy to try for it:
/// its source row, its source feature id, and the remedy. `None` when the history stops for
/// another reason, or every remedy the stored states allow was `tried`.
///
/// `part` is a part of an assembly, whose history never continues from a stored body.
pub(crate) fn next(
    model: &Model,
    features: &[FeatureOutcome],
    tried: &BTreeSet<(String, Remedy)>,
    part: bool,
) -> Option<(usize, String, Remedy)> {
    let (row, step) = features
        .iter()
        .enumerate()
        .find(|(_, step)| step.status == FeatureStatus::Blocked)?;
    let reason = step.reason.as_deref()?;
    if step.kind != "delete_face" || !refused_in_replay(reason) {
        return None;
    }
    let id = step.source_id.as_deref()?;
    let states = StateIndex::new(&model.ir);
    let untried = |remedy: Remedy| {
        let attempt = (id.to_owned(), remedy);
        (!tried.contains(&attempt)).then(|| (row, attempt.0, attempt.1))
    };
    // One removed face is the picked one, which SolidCraft has already refused.
    let widened = states
        .removed_faces(id)
        .filter(|faces| faces.len() > 1)
        .and_then(|_| untried(Remedy::RemovedFaces));
    if widened.is_some() {
        return widened;
    }
    if part || model.assembly.is_some() || states.changed_body(id).is_err() {
        return None;
    }
    let refusal = dutchman_core::clean_refusal(reason);
    untried(Remedy::StoredBody(refusal))
}

/// Whether `reason` is SolidCraft's own refusal of a step it replayed.
fn refused_in_replay(reason: &str) -> bool {
    reason
        .strip_prefix("feature \"")
        .is_some_and(|rest| rest.contains("\" failed:"))
}

/// Whether a history written with `remedy` keeps the step of row `row`: rebuilt and measured
/// against the source, or kept as the body stored after it. Without `compared`, no check says
/// which steps match, so more faces than were picked are not taken on trust.
pub(crate) fn holds(
    features: &[FeatureOutcome],
    row: usize,
    remedy: &Remedy,
    compared: bool,
) -> bool {
    features.get(row).is_some_and(|step| match remedy {
        Remedy::RemovedFaces => {
            compared && step.status == FeatureStatus::Mapped && !step.body_unchecked
        }
        Remedy::StoredBody(_) => step.status == FeatureStatus::Frozen,
    })
}
