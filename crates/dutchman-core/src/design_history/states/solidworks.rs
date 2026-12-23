//! What cadmpeg says it could not read of the states a SolidWorks part stores between its
//! features. Each of them is a whole model of its own: cadmpeg replays the file's saved marks to
//! it and leaves out one it can't replay. So a state is evidence unless cadmpeg gave up a part
//! of its geometry, found the marks by a guess, or the file says that it is out of date.

use std::collections::BTreeSet;

use cadmpeg_ir::design::evaluation::{Evaluation, EvaluationStatus, StateBase};

use super::StateIndex;
use crate::Loss;

/// The records that join features to states were found by counting, not named by the file.
const MARKS_INFERRED: &str = "sldprt/history.rollback-mark-class-inferred";

/// The states that are no evidence.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Unsound {
    /// None of them is evidence.
    all: bool,
    /// The evaluations whose geometry was read with a loss of any kind.
    lossy: BTreeSet<String>,
}

impl Unsound {
    /// Reads `losses`. The parts of an assembly report the same ids, so there a loss of one part
    /// can leave a sound state of another unused. It never makes an unsound one evidence.
    pub(super) fn read(losses: &[Loss]) -> Self {
        let mut read = Self::default();
        for loss in losses {
            let Some(code) = loss.code.as_deref() else {
                continue;
            };
            if !code.starts_with("sldprt/") {
                continue;
            }
            read.all |= code == MARKS_INFERRED;
            // cadmpeg leads a loss of a state with `Evaluation <id> (PMARK <mark>): `.
            read.lossy.extend(
                loss.detail
                    .split("Evaluation ")
                    .skip(1)
                    .filter_map(|text| text.split_once(" (PMARK "))
                    .map(|(id, _)| id.to_owned()),
            );
        }
        read
    }

    /// Whether the state `evaluation` holds is evidence.
    pub(super) fn sound(&self, index: &StateIndex<'_>, evaluation: &Evaluation) -> bool {
        // The states between features of a part that needs a rebuild are those of the last one.
        let outdated = index
            .ir
            .design
            .scopes
            .iter()
            .filter(|scope| scope.definition == evaluation.scope)
            .flat_map(|scope| &scope.current)
            .any(|current| current.status != EvaluationStatus::Current);
        if self.all || outdated {
            return false;
        }
        // cadmpeg reports a loss once, at the latest state with the geometry. An earlier state
        // that changes no record holds the same geometry.
        let mut seen = BTreeSet::new();
        let mut at = Some(evaluation);
        while let Some(evaluation) = at {
            if self.lossy.contains(evaluation.id.as_str()) || !seen.insert(evaluation.id.as_str()) {
                return false;
            }
            at = evaluation
                .content
                .as_ref()
                .filter(|content| {
                    content.delta.removed.is_empty()
                        && crate::ir_retain::identities(&content.delta.records).is_empty()
                })
                .and_then(|content| match &content.base {
                    StateBase::Evaluation(base) => index.evaluations.ids.get(base.as_str()),
                    _ => None,
                })
                .copied();
        }
        true
    }
}
