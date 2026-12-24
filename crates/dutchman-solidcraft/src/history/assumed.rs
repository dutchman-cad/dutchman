//! Steps that the decoder read on an assumption of its own.
//!
//! cadmpeg states such a step like any other and says what it assumed in a loss. The step is
//! mapped, but the reading is no evidence: the bodies the source stores after the step, after a
//! later one, or at the end have to match the replay ([`super::late_join`]). Else the history
//! stops at it. Assumed picks of a profile or a face are checked by [`super::base::assumed_pick`].

use dutchman_core::Loss;
use serde_json::Value;

use super::base;

const REGION: &str = "which region of its sketch it uses";
const DIRECTION: &str = "in which direction it runs";
const END: &str = "where it ends";
const PLACE: &str = "where it stands";
const FACE_END: &str = "at which face it ends";
const PATH: &str = "how its copies are spaced";
const BEND: &str = "the bend values of its sheet";
const EDGE: &str = "which edge it uses";

/// Losses that name the step they are about, by its id or by the id of its source record, and
/// what the decoder assumed.
///
/// Left out, because the loss changes nothing a body could show or leaves the step unread:
/// `feature.fillet-set-flag-assumed` (both readings give one solid),
/// `feature.base-feature-state-body-assumed` (the body is taken from the stored state itself),
/// and those of threads, which are written without cutting the body.
const NAMED: [(&str, &str); 38] = [
    ("/feature.profile-lengthened-line-assumed", REGION),
    ("/feature.profile-parts-outline-assumed", REGION),
    ("/feature.profile-transition-region-assumed", REGION),
    ("/feature.profile-coincident-direction-assumed", REGION),
    ("/feature.profile-coincident-circle-piece-assumed", REGION),
    ("/feature.extrude-profile-member-assumed", REGION),
    ("/feature.extrude-direction-by-caps-assumed", DIRECTION),
    ("/feature.extrude-opposed-normal-assumed", DIRECTION),
    ("/feature.extrude-target-direction-assumed", DIRECTION),
    ("/feature.revolve-axis-sense-assumed", DIRECTION),
    ("/feature.direction-frame-assumed", DIRECTION),
    (
        "/feature.extrude-same-side-shape-assumed",
        "how its taper or its wall runs",
    ),
    ("/feature.extrude-tool-taper-assumed", "which way it tapers"),
    (
        "/feature.extrude-wall-block-unparsed",
        "that it has no thin wall",
    ),
    ("/feature.extrude-opaque-distance-word-assumed", END),
    ("/feature.extrude-side-control-assumed", END),
    ("/feature.extrude-shape-target-ordinal-assumed", END),
    (
        "/feature.extrude-target-word-assumed",
        "at which place of its target it ends",
    ),
    // Without the feature's name this code is about the pick of an operand.
    (base::OWN_NAME_ASSUMED, FACE_END),
    ("/feature.hole-edge-fraction-assumed", PLACE),
    (
        "/feature.hole-participant-body-unverified",
        "which bodies it drills",
    ),
    ("/feature.cylinder-local-frame-assumed", PLACE),
    ("/feature.cylinder-bodies-unparsed", "which body it changes"),
    ("/feature.torus-local-frame-assumed", PLACE),
    ("/feature.torus-placement-flags-assumed", PLACE),
    ("/feature.torus-placement-frame-assumed", PLACE),
    ("/feature.torus-position-assumed", "its diameter"),
    (
        "/feature.consumed-body-slot-assumed",
        "which of its picks no longer exist",
    ),
    (
        "/feature.selection-sketch-or-body-assumed",
        "whether it picks a sketch or a part of a body",
    ),
    (
        "/feature.sweep-rail-turn-assumed",
        "how its section turns along the rail",
    ),
    (
        "/feature.loft-end-condition-assumed",
        "how its ends leave their sections",
    ),
    (
        "/feature.loft-merge-flag-assumed",
        "whether it merges tangent faces",
    ),
    ("/feature.rib-wall-control-assumed", "how its wall grows"),
    (
        "/feature.fillet-run-flag-unread",
        "that a setting of it changes nothing",
    ),
    ("/feature.path-pattern-settings-frame-assumed", PATH),
    ("/feature.path-pattern-start-placement-assumed", PATH),
    ("/feature.contour-rule-radius-assumed", BEND),
    ("/feature.bend-line-owner-order-assumed", BEND),
];

/// Losses that name a record of the source and no step. Any step that can hold such a record
/// counts as read on the assumption.
fn unnamed(operation: &Value, losses: &[Loss]) -> Option<&'static str> {
    let lost = |suffix: &str| losses.iter().any(|loss| coded(loss, suffix));
    match operation.get("kind").and_then(Value::as_str)? {
        "extrude" => {
            let at_object = ["start", "end"].iter().any(|side| {
                operation
                    .pointer(&format!("/value/span/{side}/kind"))
                    .and_then(Value::as_str)
                    == Some("to_geometry")
            });
            let assumed = lost("/feature.extrude-target-candidate-assumed")
                || losses.iter().any(base::own_name_of_an_end);
            (at_object && assumed).then_some(FACE_END)
        }
        "sweep" | "loft" => (lost("/history.edge-first-name-assumed")
            && base::named_picks(operation, "edge"))
        .then_some(EDGE),
        "pattern" => (lost("/geometry.body-link-length-assumed")
            && base::named_picks(operation, "body"))
        .then_some("which body it repeats"),
        "sheet_metal" => {
            if lost("/history.edge-selection-updated-edge-assumed")
                && base::named_picks(operation, "edge")
            {
                return Some(EDGE);
            }
            [
                "/feature.sheet-metal-rule-values-assumed",
                "/feature.sheet-metal-settings-mask-order-assumed",
                "/feature.sheet-metal-settings-slot-role-assumed",
            ]
            .iter()
            .any(|suffix| lost(suffix))
            .then_some(BEND)
        }
        _ => None,
    }
}

fn coded(loss: &Loss, suffix: &str) -> bool {
    loss.code
        .as_deref()
        .is_some_and(|code| code.starts_with("f3d/") && code.ends_with(suffix))
}

/// What the decoder assumed to read `feature`, or `None` when it reports nothing of it.
pub(super) fn reading(feature: &Value, design: &Value, losses: &[Loss]) -> Option<&'static str> {
    let id = feature.get("id").and_then(Value::as_str)?;
    let row = design
        .get("features")?
        .as_array()?
        .iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(id))?;
    let record = row.get("native_ref").and_then(Value::as_str);
    let names = |loss: &Loss| {
        loss.subject == id
            || loss
                .detail
                .split_whitespace()
                .map(|word| word.trim_end_matches(|c: char| c.is_ascii_punctuation()))
                .any(|word| word == id || Some(word) == record)
    };
    let own: Vec<&Loss> = losses.iter().filter(|loss| names(loss)).collect();
    NAMED
        .iter()
        .find(|(suffix, _)| own.iter().any(|loss| coded(loss, suffix)))
        .map(|(_, what)| *what)
        .or_else(|| unnamed(row.pointer("/definition/operation")?, losses))
}

#[cfg(test)]
#[path = "assumed/tests.rs"]
mod tests;
