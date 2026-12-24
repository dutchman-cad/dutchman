//! What the report says of steps that take a face which can lie in another copy of their own
//! component. An interim guard, to go with [`dutchman_core::faces_of_own_copies`].

use std::collections::BTreeSet;

use dutchman_core::{Check, FeatureOutcome, FeatureStatus, Report, Severity};

use crate::{history, verify};

/// Names each rebuilt step of `steps` whose result no check confirms.
pub(crate) fn report(
    part: &str,
    steps: &BTreeSet<String>,
    mapping: &history::Mapping,
    checked: Option<&verify::Outcome>,
    partial: Option<&Check>,
    report: &mut Report,
) {
    let Ok(history) = &mapping.result else {
        return;
    };
    // A whole history is compared at its end, and a partial one step by step.
    let compared = if history.stop.is_some() {
        matches!(partial, Some(Check::Partial(_)))
    } else {
        matches!(checked, Some(verify::Outcome::Matches))
    };
    for step in unconfirmed(steps, &mapping.features, compared) {
        report.push_coded(
            Severity::Degraded,
            "components",
            "history/foreign-plane-unsure",
            format!(
                "{part}: {} starts or ends at a face of its own component, which the design holds more than once; the file doesn't say in which copy the face lies, and nothing confirms that it is the step's own; check where the step is",
                step.name.as_deref().unwrap_or("a step")
            ),
        );
    }
}

/// The rebuilt ones of `steps` that no check confirms. `compared` says whether the history was
/// compared with the source at all; then each step says whether it was left out of that.
fn unconfirmed<'a>(
    steps: &BTreeSet<String>,
    rows: &'a [FeatureOutcome],
    compared: bool,
) -> Vec<&'a FeatureOutcome> {
    rows.iter()
        .filter(|row| {
            row.status == FeatureStatus::Mapped
                && row.source_id.as_ref().is_some_and(|id| steps.contains(id))
                && !(compared && !row.body_unchecked)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_rebuilt_step_that_no_check_confirms_is_named() {
        let row = |id: &str, status: FeatureStatus, body_unchecked: bool| FeatureOutcome {
            source_id: Some(id.to_owned()),
            selected_face_ids: Vec::new(),
            fillet_order_evidence: None,
            blend_diagnostics: Vec::new(),
            output: Default::default(),
            name: Some(id.to_owned()),
            kind: "extrude".to_owned(),
            status,
            reason: None,
            ordinal: None,
            variant: None,
            profile_unverified: false,
            body_unchecked,
            reapplied: false,
            final_body: false,
            inferred: None,
            stated: None,
        };
        let rows = [
            row("confirmed", FeatureStatus::Mapped, false),
            row("unchecked", FeatureStatus::Mapped, true),
            row("stopped", FeatureStatus::Blocked, true),
            row("other", FeatureStatus::Mapped, true),
        ];
        let steps: BTreeSet<String> = ["confirmed", "unchecked", "stopped"]
            .map(str::to_owned)
            .into();
        let named = |compared: bool| -> Vec<&str> {
            unconfirmed(&steps, &rows, compared)
                .into_iter()
                .filter_map(|row| row.name.as_deref())
                .collect()
        };
        assert_eq!(named(true), ["unchecked"]);
        assert_eq!(named(false), ["confirmed", "unchecked"]);
    }
}
