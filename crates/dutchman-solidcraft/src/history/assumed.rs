//! Steps that the decoder read on an assumption of its own.
//!
//! cadmpeg states such a step like any other and says what it assumed in a loss. The step is
//! mapped, but the reading is no evidence: the bodies the source stores after the step, after a
//! later one, or at the end have to match the replay ([`super::late_join`]). Else the history
//! stops at it. Assumed picks of a profile or a face are checked by [`super::base::assumed_pick`].
//!
//! Only readings that cadmpeg 0.7.12 did not give count here. Where it left the step unread, the
//! history stopped before too, so a stop loses nothing. A loss about a reading that was always
//! given, with or without a word, changes nothing. These are:
//!
//! - `feature.extrude-opposed-normal-assumed`, `feature.extrude-target-candidate-assumed`,
//!   `feature.extrude-wall-block-unparsed`, `feature.extrude-start-offset-direction-assumed`
//! - `feature.extrude-face-extend-assumed`: the option it is about was read as before. Where it
//!   takes the faces beside the picked one, Dutchman's own reading below has to be proved
//! - `feature.profile-coincident-*-assumed` and `feature.extrude-profile-group-union-assumed`, but
//!   for a profile over several sketches
//! - `feature.hole-edge-fraction-assumed` (the hole's own point is stated as before) and
//!   `feature.hole-through-all-assumed`
//! - `feature.sphere-*-assumed`, `feature.box-*-assumed`, `feature.cylinder-bodies-unparsed`,
//!   `feature.torus-local-frame-assumed`, `feature.torus-placement-frame-assumed`,
//!   `feature.torus-position-assumed`
//! - `feature.selection-sketch-or-body-assumed`, `feature.loft-merge-flag-assumed` (it parts
//!   faces only), `feature.fillet-run-flag-unread`, `history.edge-first-name-assumed`,
//!   `history.edge-selection-updated-edge-assumed`
//! - `feature.sheet-metal-settings-*-assumed`, which name a record and no step
//! - `feature.draft-sides-assumed`
//! - `feature.hole-start-face-assumed`, but for the face the step replaces. The other text covers
//!   holes that were left unread before as well, and does not tell them apart.
//!
//! One reading is Dutchman's own: an extrude that ends at a face and the faces beside it is
//! written with the picked face alone. It has to be proved in the same way.
//!
//! Where one code covers old and new readings, the known text of the old one is what exempts it.
//! A text that cadmpeg words anew therefore counts.
//!
//! `feature.sheet-metal-rule-relief-assumed` is left out for another reason: no relief of a
//! Fusion rule is built, and the options such a rule keeps already make the sheet need the
//! complete replay (`unread_sheet_options`). Threads are written without cutting the body, so
//! no comparison can show what was assumed of one. Nor can one show a K-factor, which the report
//! names instead ([`k_factor`]).

use dutchman_core::Loss;
use serde_json::Value;

use super::base;

const REGION: &str = "which region of its sketch it uses";
const DIRECTION: &str = "in which direction it runs";
const END: &str = "where it ends";
const PLACE: &str = "where it stands";
const MIRROR: &str = "at which plane it mirrors";
const FACE_END: &str = "at which face it starts or ends";
const PATH: &str = "how its copies are spaced";
const BEND: &str = "the bend values of its sheet";
const AXIS: &str = "about which axis it turns";
const PICKS: &str = "which faces or edges it takes";

/// A loss about a step, with what decides whether its reading is a new one.
struct Said<'a> {
    detail: &'a str,
    /// The step's operation, as the design states it.
    operation: &'a Value,
    written: Written,
}

/// What the step was written as.
#[derive(Clone, Copy, Default)]
pub(super) struct Written {
    /// It can meet more than one body.
    pub several: bool,
    /// It is a sweep with an orientation of its own.
    pub oriented: bool,
}

/// What `dutchman-core` sets on an extrude that the source ends at a face and the faces beside it,
/// and that is written with the picked face alone.
const NEIGHBORS_LEFT_OUT: &str = "neighbors_left_out";

const LINK_LENGTH: &str = "/geometry.body-link-length-assumed";
const RULE_VALUES: &str = "/feature.sheet-metal-rule-values-assumed";
const OWNER_POSITION: &str = "/scope.owner-position-assumed";

type IsNew = fn(&Said) -> bool;

const ALWAYS: IsNew = |_| true;

/// Losses that name the step they are about, by its id or by the id of its source record, what
/// the decoder assumed, and when that reading is a new one.
const NAMED: [(&str, &str, IsNew); 42] = [
    // Picks in one sketch were read as their union before, picks in several sketches were not.
    (
        "/feature.extrude-profile-group-union-assumed",
        REGION,
        |said| !said.detail.contains("multiple same-sketch region operands"),
    ),
    // Curves that lie on one another were read before, but not in a profile over several sketches.
    (
        "/feature.profile-coincident-direction-assumed",
        REGION,
        |said| {
            !said
                .detail
                .contains("depends on the member flags of an edge of coincident curves")
        },
    ),
    ("/feature.profile-lengthened-line-assumed", REGION, ALWAYS),
    ("/feature.profile-parts-outline-assumed", REGION, ALWAYS),
    // Regions that were never compared are the ones stated before. The others can hold further
    // picked regions, and nothing says whether they do.
    (
        "/feature.profile-transition-region-assumed",
        REGION,
        |said| {
            !said
                .detail
                .contains("reached a work cap, so they are not compared")
        },
    ),
    // The side of a thin wall was read by the same rule before, without a word.
    ("/feature.extrude-profile-member-assumed", REGION, |said| {
        !said.detail.contains("the wall location is read as")
    }),
    ("/feature.profile-changed-curve-assumed", REGION, ALWAYS),
    (
        "/feature.extrude-direction-by-caps-assumed",
        DIRECTION,
        ALWAYS,
    ),
    // The stored reversal gave the direction before as well.
    (
        "/feature.extrude-target-direction-assumed",
        DIRECTION,
        |said| !said.detail.contains("by its stored direction reversal"),
    ),
    ("/feature.revolve-axis-sense-assumed", DIRECTION, ALWAYS),
    ("/feature.hole-direction-control-assumed", DIRECTION, ALWAYS),
    // Such a hole had no start face before.
    ("/feature.hole-start-face-assumed", FACE_END, |said| {
        said.detail
            .contains("is replaced by its transition with a face on the same surface")
    }),
    // Such a draft was read as not flipped before, which its file contradicts.
    (
        "/feature.draft-earlier-control-assumed",
        "which way its faces tilt",
        ALWAYS,
    ),
    ("/feature.mirror-plane-frame-assumed", MIRROR, ALWAYS),
    ("/feature.mirror-plane-stored-frame-assumed", MIRROR, ALWAYS),
    ("/feature.mirror-plane-result-assumed", MIRROR, ALWAYS),
    // The others state the stored numbers, as before.
    ("/feature.direction-frame-assumed", DIRECTION, |said| {
        !said
            .detail
            .contains("is stated as stored, in the frame of the component that owns the feature")
    }),
    (
        "/feature.extrude-same-side-shape-assumed",
        "how its taper or its wall runs",
        ALWAYS,
    ),
    (
        "/feature.extrude-tool-taper-assumed",
        "which way it tapers",
        ALWAYS,
    ),
    // One-sided and two-sided distances beside such a word were read before. A symmetric
    // distance, and a thin wall behind the word, were not.
    (
        "/feature.extrude-opaque-distance-word-assumed",
        END,
        |said| {
            !said
                .detail
                .contains("reads the stored blind distance with an unspecified word")
                || said
                    .operation
                    .pointer("/value/span/kind")
                    .and_then(Value::as_str)
                    == Some("symmetric")
        },
    ),
    ("/feature.extrude-side-control-assumed", END, ALWAYS),
    ("/feature.extrude-shape-target-ordinal-assumed", END, ALWAYS),
    // SolidCraft ends at the nearest place where nothing is stated.
    (
        "/feature.extrude-target-word-assumed",
        "at which place of its target it ends",
        |said| {
            let sides = said.detail.matches("target word ").count();
            sides == 0 || said.detail.matches("selects the nearest place").count() != sides
        },
    ),
    // Without the feature's name this code is about the pick of an operand.
    (base::OWN_NAME_ASSUMED, FACE_END, ALWAYS),
    // The one body of a part is drilled with or without its name.
    (
        "/feature.hole-participant-body-unverified",
        "which bodies it drills",
        |said| said.written.several,
    ),
    // Any other cylinder with a support frame carries this code too, and was read before.
    ("/feature.cylinder-local-frame-assumed", PLACE, |said| {
        ![
            "uses the referenced support frame as its base frame",
            "composes its scope-local matrix after the referenced support",
        ]
        .iter()
        .any(|known| said.detail.contains(known))
    }),
    ("/feature.torus-placement-flags-assumed", PLACE, ALWAYS),
    (
        "/feature.consumed-body-slot-assumed",
        "which of its picks no longer exist",
        ALWAYS,
    ),
    (
        "/feature.sweep-rail-turn-assumed",
        "how its section turns along the rail",
        // Without one, the sweep is the one written while the orientation was unstated.
        |said| said.written.oriented,
    ),
    // Free ends are what a loft without a stated condition has.
    (
        "/feature.loft-end-condition-assumed",
        "how its ends leave their sections",
        |said| conditioned(said.operation),
    ),
    (
        "/feature.rib-wall-control-assumed",
        "how its wall grows",
        ALWAYS,
    ),
    ("/feature.path-pattern-settings-frame-assumed", PATH, ALWAYS),
    (
        "/feature.path-pattern-start-placement-assumed",
        PATH,
        ALWAYS,
    ),
    ("/feature.contour-rule-radius-assumed", BEND, ALWAYS),
    // Its sketch is not in the file. The end faces it makes are read as its profile.
    ("/feature.extrude-profile-cap-assumed", REGION, ALWAYS),
    // Such a ring did not close before.
    ("/feature.profile-line-direction-assumed", REGION, ALWAYS),
    // The settings of such an extrude were not read before.
    ("/feature.extrude-prefix-byte-assumed", END, ALWAYS),
    // The face it ends at is lost, and was not read before.
    ("/feature.extrude-end-from-stored-face-assumed", END, ALWAYS),
    ("/feature.revolve-axis-transition-assumed", AXIS, ALWAYS),
    ("/feature.revolve-axis-stored-line-assumed", AXIS, ALWAYS),
    // A pick with such a slot stayed unread before.
    ("/feature.working-body-slot-assumed", PICKS, ALWAYS),
    // Not an assumption of the decoder: the file selects more than the picks it could state, and
    // a blend is written from those.
    ("/feature.operand-set-incomplete", PICKS, ALWAYS),
];

/// Whether a section of a loft states how the loft leaves it, other than freely, or the
/// sections can't be read.
fn conditioned(operation: &Value) -> bool {
    let sections = operation
        .pointer("/value/sections")
        .and_then(Value::as_array);
    sections.is_none_or(|sections| {
        sections
            .iter()
            .filter_map(|section| section.pointer("/value/condition"))
            .any(|condition| {
                !condition.is_null()
                    && !matches!(
                        condition.get("kind").and_then(Value::as_str),
                        Some("free" | "default" | "sharp")
                    )
            })
    })
}

/// Whether `loss` says that a face an extrude starts or ends at was newly taken by its name. A
/// Delete Face can be meant as well, which its text doesn't tell.
///
/// Several faces kept from before are told by their list. One face kept although a stored cap
/// agrees with another has the text of a newly taken one, so it counts.
fn takes_a_limit(loss: &Loss) -> bool {
    coded(loss, base::OWN_NAME_ASSUMED)
        && !loss.detail.contains(" selects preceding faces [")
        // This one names its extrude.
        && !loss.detail.contains(base::EXTENT_SIDE)
}

/// Losses that name a record of the source and no step. Any step that can hold such a record
/// counts as read on the assumption.
fn unnamed(operation: &Value, losses: &Losses<'_>) -> Option<&'static str> {
    match operation.get("kind").and_then(Value::as_str)? {
        "extrude" => {
            let kind = |path: &str| operation.pointer(path).and_then(Value::as_str);
            let at_object = kind("/value/origin/kind") == Some("faces")
                || ["start", "end"]
                    .iter()
                    .any(|side| kind(&format!("/value/span/{side}/kind")) == Some("to_geometry"));
            (at_object && losses.any(takes_a_limit)).then_some(FACE_END)
        }
        "pattern" => (losses.any(|loss| coded(loss, LINK_LENGTH))
            && base::named_picks(operation, "body"))
        .then_some("which body it repeats"),
        // The thickness of a newer rule was read from the same place before.
        "sheet_metal" => {
            let rule = operation.pointer("/value/kind/value/rule")?.as_str()?;
            losses
                .any(|loss| {
                    coded(loss, RULE_VALUES)
                        && !loss
                            .detail
                            .contains("The thickness, in a record version above 1, of")
                        && names(loss, rule)
                })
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

/// The losses that can say anything here, told by their codes alone, so that no step searches the
/// texts of all the others.
pub(super) struct Losses<'a>(Vec<&'a Loss>);

impl<'a> Losses<'a> {
    pub(super) fn of(losses: &'a [Loss]) -> Self {
        let other = [LINK_LENGTH, RULE_VALUES, OWNER_POSITION];
        let known = |loss: &&Loss| {
            NAMED
                .iter()
                .map(|(suffix, _, _)| *suffix)
                .chain(other)
                .any(|suffix| coded(loss, suffix))
        };
        Self(losses.iter().filter(known).collect())
    }

    fn any(&self, is: impl Fn(&Loss) -> bool) -> bool {
        self.0.iter().any(|loss| is(loss))
    }
}

/// Whether `loss` holds `id` as a word. cadmpeg puts the insertion into every id of an inserted
/// design, in its texts as in the model, so two designs never share one.
fn names(loss: &Loss, id: &str) -> bool {
    loss.subject == id
        || loss
            .detail
            .split_whitespace()
            .any(|word| word.trim_end_matches(|c: char| c.is_ascii_punctuation()) == id)
}

/// The design's own row of `feature`.
fn stated<'a>(feature: &Value, design: &'a Value) -> Option<&'a Value> {
    let id = feature.get("id").and_then(Value::as_str)?;
    design
        .get("features")?
        .as_array()?
        .iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(id))
}

/// Whether `loss` names the step `row`, by its id or by the id of its source record.
fn about(loss: &Loss, row: &Value) -> bool {
    ["id", "native_ref"]
        .iter()
        .filter_map(|key| row.get(*key).and_then(Value::as_str))
        .any(|id| names(loss, id))
}

/// What was newly assumed to read `feature`, by the decoder or by Dutchman, or `None` when
/// nothing says so.
pub(super) fn reading(
    feature: &Value,
    design: &Value,
    losses: &Losses<'_>,
    written: Written,
) -> Option<&'static str> {
    let row = stated(feature, design)?;
    let operation = row.pointer("/definition/operation")?;
    if row.get(NEIGHBORS_LEFT_OUT).and_then(Value::as_bool) == Some(true) {
        return Some(FACE_END);
    }
    let own: Vec<&&Loss> = losses.0.iter().filter(|loss| about(loss, row)).collect();
    NAMED
        .iter()
        .find(|(suffix, _, is_new)| {
            own.iter().any(|loss| {
                coded(loss, suffix)
                    && is_new(&Said {
                        detail: &loss.detail,
                        operation,
                        written,
                    })
            })
        })
        .map(|(_, what, _)| *what)
        .or_else(|| unnamed(operation, losses))
}

/// Whether the decoder took the component of `feature` from its place in the file or from the
/// bodies it changes, because the file names none.
pub(super) fn owner(feature: &Value, design: &Value, losses: &Losses<'_>) -> bool {
    losses.any(|loss| coded(loss, OWNER_POSITION))
        && stated(feature, design)
            .is_some_and(|row| losses.any(|loss| coded(loss, OWNER_POSITION) && about(loss, row)))
}

/// Whether the decoder assumed the K-factor of the sheet `feature` makes or bends. It changes
/// the flat pattern alone, so no comparison of the folded body says anything of it.
pub(super) fn k_factor(feature: &Value, design: &Value, losses: &Losses<'_>) -> bool {
    let of_rule = |loss: &Loss| coded(loss, RULE_VALUES) && loss.detail.contains("K factor");
    losses.any(of_rule)
        && stated(feature, design)
            .and_then(|row| {
                row.pointer("/definition/operation/value/kind/value/rule")?
                    .as_str()
            })
            .is_some_and(|rule| losses.any(|loss| of_rule(loss) && names(loss, rule)))
}

#[cfg(test)]
#[path = "assumed/tests.rs"]
mod tests;
