//! Source-step counts shared by mapping, assembly summaries, and reports.

use dutchman_core::{FeatureOutcome, FeatureStatus};

pub(crate) const UNCHANGED_REASON: &str = "changes no geometry in the source";
pub(crate) const SPLIT_FACE_REASON: &str = "Split Face left out: ";

/// Whether an omitted step still belongs in the source-step total. These are the
/// mapper's explicit omission reasons, not guesses from feature names or geometry.
/// Suppressed steps and every other omission retain their previous counting.
fn counted_left_out(status: FeatureStatus, reason: Option<&str>) -> bool {
    status == FeatureStatus::LeftOut
        && reason.is_some_and(|reason| {
            reason == UNCHANGED_REASON
                || reason.starts_with("changes no geometry in the source: ")
                || reason.starts_with(SPLIT_FACE_REASON)
        })
}

/// Reporting counts only. Completeness decisions exclude `counted_left_out` from
/// their denominator so an intentionally omitted step alone cannot change a verdict.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HistoryCounts {
    pub mapped: usize,
    pub total: usize,
    pub rebuilt: usize,
    pub needing: usize,
    pub reapplied: usize,
    pub unchecked: usize,
    pub counted_left_out: usize,
}

impl HistoryCounts {
    /// Count each source row once, regardless of how many target features it emits.
    pub fn of(features: &[FeatureOutcome]) -> Self {
        let mut counts = Self::default();
        for feature in features {
            let omitted = counted_left_out(feature.status, feature.reason.as_deref());
            if feature.status == FeatureStatus::LeftOut && !omitted {
                continue;
            }
            counts.total += 1;
            if omitted {
                counts.counted_left_out += 1;
            }
            if feature.status == FeatureStatus::NotNeeded {
                counts.mapped += 1;
                continue;
            }
            counts.needing += 1;
            if feature.status == FeatureStatus::Mapped {
                counts.mapped += 1;
                if feature.reapplied {
                    counts.reapplied += 1;
                } else {
                    counts.rebuilt += 1;
                    if feature.body_unchecked {
                        counts.unchecked += 1;
                    }
                }
            }
        }
        counts
    }
}
