//! Faces of other components that an extrude starts or ends at, as the Fusion reader states them.
//!
//! The pick names the occurrence that holds the face and states the face's surface in the
//! coordinates of its own component. Only the slice of a part knows where that component is, so
//! it puts the surface into the part ([`placed_pick`]) and the projection takes it from there.
//! A pick no slice placed stops its step: its surface would lie in the wrong coordinates.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::chained_ends;

/// Where the component of the face was in the extrude's component at the pick, when that is not
/// where it is now: for a start, and for the end of either side.
pub(crate) const START_PLACEMENT: &str = "f3d:StartFacePlacement";
pub(crate) const END_PLACEMENTS: [&str; 2] =
    ["f3d:Side1TargetPlacement", "f3d:Side2TargetPlacement"];

/// Where [`record`] keeps what the reader could not settle.
const DOUBTS: &str = "dutchman:limit_doubts";
/// The name of a pick whose surface is in the part's coordinates.
const PLACED: &str = "face placed in the part";

/// What the reader could not settle of the faces a step starts or ends at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Doubts {
    /// Where the component was at the pick, for a start and for the ends.
    pub start_place: bool,
    pub end_place: bool,
    /// Which face it is: the reader took it by its name alone.
    pub start_face: bool,
    pub end_face: bool,
    /// Whether the place stated at the pick is one in the step's own component.
    pub start_owner: bool,
    pub end_owner: bool,
}

const START_PLACE: &str = "start place";
const END_PLACE: &str = "end place";
const START_FACE: &str = "start face";
const END_FACE: &str = "end face";
const START_OWNER: &str = "start owner";
const END_OWNER: &str = "end owner";

/// What the reader calls a start and an end whose stated place it couldn't show to be in the
/// component of the step.
const HOLDERS: [&str; 2] = [
    "the component that holds the start face",
    "the component that holds a target of the extent",
];

/// What a loss can leave open of a limit.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Place,
    Face,
    Owner,
}

/// What a loss leaves open of a step's limits.
struct Open<'a> {
    message: &'a str,
    /// Each with the limit it is about, as [`side_of`] reads it.
    parts: Vec<(Part, Option<bool>)>,
}

/// Reads a loss. The code decides what is open. Only the operands that an operation leaves
/// unstated share one code, and one text can list several. So there an operand has to be one of
/// the [`HOLDERS`] or a placement, and not that of the profile, which has rules of its own, and it
/// alone says which limit is meant: the others can be about another one.
fn read<'a>(code: &str, message: &'a str) -> Option<Open<'a>> {
    let parts = match code {
        // The faces of a profile share the code. They are no limit.
        "f3d/feature.face-recipe-own-name-assumed"
            if side_of(message).is_none() && words(message).any(|word| word == "profile") =>
        {
            return None
        }
        "f3d/feature.face-recipe-own-name-assumed"
        | "f3d/feature.extrude-target-direction-assumed" => vec![(Part::Face, side_of(message))],
        "f3d/feature.design-operand-omitted" => {
            let operands = message
                .split_once(" does not state ")
                .map_or(message, |(_, operands)| operands);
            let operands = operands.trim_end_matches('.').split(", ");
            let parts = operands.filter_map(|operand| {
                let part = if HOLDERS.contains(&operand) {
                    Part::Owner
                } else if operand.contains("placement")
                    && !operand.contains("profile")
                    && !operand.contains("ketch")
                {
                    Part::Place
                } else {
                    return None;
                };
                Some((part, side_of(operand)))
            });
            parts.collect()
        }
        _ => return None,
    };
    (!parts.is_empty()).then_some(Open { message, parts })
}

/// The words of a loss, without the punctuation after them.
fn words(message: &str) -> impl Iterator<Item = &str> {
    message
        .split_whitespace()
        .map(|word| word.trim_end_matches(|c: char| c.is_ascii_punctuation()))
}

/// Whether a text is about the start, `true`, or about an end. Only its words say so. `None` when
/// that names neither or both.
fn side_of(message: &str) -> Option<bool> {
    let start = words(message).any(|word| matches!(word, "start" | "starts"));
    let end = words(message).any(|word| matches!(word, "end" | "ends" | "target" | "targets"));
    (start != end).then_some(start)
}

/// The faces an extrude starts or ends at.
#[derive(Clone, Copy, Default)]
struct Sides {
    /// How many there are at the start and at the ends, and how many of them name the component
    /// they lie in.
    start: (usize, usize),
    end: (usize, usize),
}

impl Sides {
    fn of(operation: &Value) -> Self {
        let picks = |at: &str| {
            let picks = operation
                .pointer(at)
                .and_then(|at| at.get("picks"))
                .and_then(chained_ends::named)
                .unwrap_or_default();
            let named = picks
                .iter()
                .filter(|pick| pick.get("context").is_some_and(|value| !value.is_null()));
            (
                usize::from(!picks.is_empty()),
                usize::from(named.count() > 0),
            )
        };
        let (first, second) = (
            picks("/span/start/value/target"),
            picks("/span/end/value/target"),
        );
        Self {
            start: picks("/origin/value/faces"),
            end: (
                first.0.saturating_add(second.0),
                first.1.saturating_add(second.1),
            ),
        }
    }

    fn at(&self, start: bool) -> (usize, usize) {
        if start {
            self.start
        } else {
            self.end
        }
    }
}

/// Keeps on each extrude of the document what the decode's `losses` say of its limits.
pub(crate) fn record(ir: &mut CadIr, losses: &[LossNote]) {
    let found: Vec<Open<'_>> = losses
        .iter()
        .filter_map(|note| read(&note.code.to_string(), note.message.as_str()))
        .collect();
    if found.is_empty() {
        return;
    }
    // The losses by every word in them: one of these is the step.
    let mut by_word: HashMap<&str, BTreeSet<usize>> = HashMap::new();
    for (at, open) in found.iter().enumerate() {
        for word in words(open.message) {
            by_word.entry(word).or_default().insert(at);
        }
    }
    for feature in &mut ir.design.features {
        let Some(about) = by_word.get(feature.id.as_str()) else {
            continue;
        };
        let FeatureOperation::Extrude(extrude) = &mut feature.definition.operation else {
            continue;
        };
        let about: Vec<&Open<'_>> = about.iter().filter_map(|at| found.get(*at)).collect();
        let Ok(operation) = serde_json::to_value(&*extrude) else {
            continue;
        };
        let doubts = doubts_of(&Sides::of(&operation), &about);
        if doubts.is_empty() {
            continue;
        }
        if let Ok(setting) = serde_json::from_value::<NativeOptions>(json!({
            DOUBTS: {"kind": "text", "value": {"kind": "literal", "value": doubts.join(", ")}}
        })) {
            extrude.source_settings.extend(setting);
        }
    }
}

/// What the losses `about` a step leave open of the faces on its `sides`.
fn doubts_of(sides: &Sides, about: &[&Open<'_>]) -> Vec<&'static str> {
    let mut doubts = Vec::new();
    for open in about {
        for (part, side) in &open.parts {
            for (start, place_doubt, face_doubt, owner_doubt) in [
                (true, START_PLACE, START_FACE, START_OWNER),
                (false, END_PLACE, END_FACE, END_OWNER),
            ] {
                let (faces, named) = sides.at(start);
                let held = match (part, *side) {
                    // A face that names no component can still lie in another copy of its own.
                    (Part::Place, Some(side)) => side == start,
                    // Without a side it can be about every face, so that no doubt is lost.
                    (Part::Place, None) => faces > 0,
                    (Part::Face | Part::Owner, side) => {
                        named > 0 && side.is_none_or(|side| side == start)
                    }
                };
                let doubt = match part {
                    Part::Place => place_doubt,
                    Part::Face => face_doubt,
                    Part::Owner => owner_doubt,
                };
                if held && !doubts.contains(&doubt) {
                    doubts.push(doubt);
                }
            }
        }
    }
    doubts
}

/// What [`record`] kept on the step whose `operation` this is.
pub(crate) fn doubts(operation: &Value) -> Doubts {
    let text = operation
        .get("source_settings")
        .and_then(|settings| settings.get(DOUBTS))
        .and_then(|setting| setting.pointer("/value/value"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let held = |doubt: &str| text.split(", ").any(|held| held == doubt);
    Doubts {
        start_place: held(START_PLACE),
        end_place: held(END_PLACE),
        start_face: held(START_FACE),
        end_face: held(END_FACE),
        start_owner: held(START_OWNER),
        end_owner: held(END_OWNER),
    }
}

/// Takes what is stated of the placed limits out of an `operation`: of its start, of its ends.
/// What is left makes [`refusal`] stop the step.
pub(crate) fn forget(operation: &mut Value, start: bool, end: bool) {
    let mut left = doubts(operation);
    if start {
        (left.start_place, left.start_face, left.start_owner) = (false, false, false);
        if let Some(options) = options_of(operation) {
            options.remove(START_PLACEMENT);
        }
    }
    if end {
        (left.end_place, left.end_face, left.end_owner) = (false, false, false);
        if let Some(options) = options_of(operation) {
            for key in END_PLACEMENTS {
                options.remove(key);
            }
        }
    }
    let left: Vec<&str> = [
        (left.start_place, START_PLACE),
        (left.end_place, END_PLACE),
        (left.start_face, START_FACE),
        (left.end_face, END_FACE),
        (left.start_owner, START_OWNER),
        (left.end_owner, END_OWNER),
    ]
    .into_iter()
    .filter_map(|(held, doubt)| held.then_some(doubt))
    .collect();
    let settings = operation
        .get_mut("source_settings")
        .and_then(Value::as_object_mut);
    if let Some(settings) = settings {
        if left.is_empty() {
            settings.remove(DOUBTS);
        } else if let Some(text) = settings
            .get_mut(DOUBTS)
            .and_then(|setting| setting.pointer_mut("/value/value"))
        {
            *text = json!(left.join(", "));
        }
    }
}

fn options_of(operation: &mut Value) -> Option<&mut serde_json::Map<String, Value>> {
    operation.get_mut("native_options")?.as_object_mut()
}

/// Whether the file says of the ends that a component was elsewhere at the pick, or can have been.
fn end_moved(operation: &Value) -> bool {
    let options = operation.get("native_options").and_then(Value::as_object);
    doubts(operation).end_place
        || options
            .is_some_and(|options| END_PLACEMENTS.iter().any(|key| options.contains_key(*key)))
}

/// The same of the start.
fn start_moved(operation: &Value) -> bool {
    doubts(operation).start_place
        || operation
            .get("native_options")
            .is_some_and(|options| options.get(START_PLACEMENT).is_some())
}

const UNPLACED: &str = "it starts or ends at a face of another component, or of another copy of its own, whose place in this part isn't known; this is not supported yet";

/// Why the step stops whose `operation` still states another place for a face it starts or ends
/// at: no slice has put that face into the part.
pub(super) fn refusal(operation: &Value) -> Option<&'static str> {
    (end_moved(operation) || start_moved(operation)).then_some(UNPLACED)
}

/// Why none of the faces of `operation` can be placed: the file states another place, or an open
/// one, for a face that names no component. With another face of the step beside it that does,
/// nothing says which of the two is meant.
pub(crate) fn unmatched(operation: &Value) -> Option<&'static str> {
    let sides = Sides::of(operation);
    let alone = |(faces, named): (usize, usize)| named == 0 || named < faces;
    (start_moved(operation) && alone(sides.start) || end_moved(operation) && alone(sides.end))
        .then_some(UNPLACED)
}

/// A selection of the one face that lies on `surface`, which is in the coordinates of the part
/// whose component is `own`.
pub(crate) fn placed_pick(surface: &Value, own: &str) -> Value {
    json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [{
        "target": {"kind": "native", "value": {}},
        // Keeps the pick from being taken for a face of the part that lies on the same surface.
        "context": {"kind": "definition", "value": {"definition": own}},
        "native": {"codec": "dutchman", "value": {"kind": "text", "value": PLACED}},
        "witness": {"curves": [], "surface": surface}}]}})
}

/// The surface of a [`placed_pick`].
pub(super) fn placed(selection: &Value) -> Option<&Value> {
    let [pick] = selection.pointer("/picks/value")?.as_array()?.as_slice() else {
        return None;
    };
    let native = pick.get("native")?;
    (native.get("codec")?.as_str()? == "dutchman"
        && native.pointer("/value/value")?.as_str()? == PLACED)
        .then(|| pick.pointer("/witness/surface"))
        .flatten()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use cadmpeg_ir::report::loss::{LossTaxonomy, NamespacedLossKind};

    use super::super::tests::{
        blind, design_only, extrude, feature, feature_id, new_body, square_sketch,
    };
    use super::*;

    fn loss(code: &str, message: String) -> LossNote {
        let code = NamespacedLossKind::new_owned(
            "f3d".to_owned(),
            code.to_owned(),
            LossTaxonomy::GeometryNotTransferred,
        );
        LossNote::new(code.unwrap(), message)
    }

    #[test]
    fn a_face_picked_with_its_neighbors_counts_as_a_face() {
        let mut selection = face(true);
        selection["picks"] = json!({"kind": "rule", "value": {"terms": [{
            "rule": {"kind": "explicit"}, "seeds": selection["picks"]["value"],
            "propagation": {"kind": "connected", "value": {}}}]}});
        let operation =
            json!({"span": {"end": {"kind": "to_geometry", "value": {"target": selection}}}});
        assert_eq!(Sides::of(&operation).end, (1, 1));
    }

    /// A pick of a face, of another component when `elsewhere`.
    fn face(elsewhere: bool) -> Value {
        let mut pick = json!({"target": {"kind": "native", "value": {}},
            "native": {"codec": "f3d", "value": {"kind": "integers", "value": [7]}}});
        if elsewhere {
            pick["context"] = json!({"kind": "occurrence", "value": []});
        }
        json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [pick]}})
    }

    /// The operation of a step after a decode with the loss `code` that goes on with `text`. It
    /// ends at a face, of another component when `end`, and starts at one when `start` says of
    /// which kind.
    fn after(code: &str, text: &str, start: Option<bool>, end: bool) -> Value {
        let mut step = extrude(
            1,
            Some(json!({"kind": "between", "start": {"kind": "at_origin"},
                "end": {"kind": "to_geometry", "value": {"target": face(end)}}})),
            new_body(),
        );
        if let Some(elsewhere) = start {
            step["value"]["origin"] = json!({"kind": "faces", "value": {"faces": face(elsewhere)}});
        }
        let mut ir = design_only(
            vec![
                feature(1, "Block", step),
                feature(2, "Other", extrude(1, Some(blind(5.0)), new_body())),
            ],
            vec![square_sketch(1, 1)],
            None,
        );
        record(&mut ir, &[loss(code, text.replace("STEP", &feature_id(1)))]);
        let of = |at: usize| {
            let row = serde_json::to_value(&ir.design.features[at].definition).unwrap();
            row["operation"]["value"].clone()
        };
        assert_eq!(doubts(&of(1)), Doubts::default());
        of(0)
    }

    const OWN_NAME: &str = "feature.face-recipe-own-name-assumed";
    const DIRECTION: &str = "feature.extrude-target-direction-assumed";
    const OMITTED: &str = "feature.design-operand-omitted";
    const TARGET: &str = "feature STEP: the design operation does not state the taper, the stored placement of the component of a target of the extent.";

    #[test]
    fn the_code_of_a_loss_opens_a_limit_and_its_text_only_says_which() {
        for (code, text, start, end) in [
            (
                OWN_NAME,
                "feature STEP: the extent starts at face 4 of state 3.",
                true,
                false,
            ),
            (
                OWN_NAME,
                "feature STEP: a side of the extent ends at face 4.",
                false,
                true,
            ),
            (
                DIRECTION,
                "Extrude STEP travels to its target in another component.",
                false,
                true,
            ),
            (
                OWN_NAME,
                "feature STEP: the profile selects the faces [4] of state 3 by the names of its recipes; they lie in another component.",
                false,
                false,
            ),
            // Any other wording leaves both open, and never none.
            (OWN_NAME, "feature STEP: worded in another way.", true, true),
            (
                DIRECTION,
                "STEP: its target and its start plane are not read.",
                true,
                true,
            ),
            // Of another step.
            (
                OWN_NAME,
                "Extrude termination 9 selects preceding face 4.",
                false,
                false,
            ),
        ] {
            let expected = Doubts {
                start_face: start,
                end_face: end,
                ..Doubts::default()
            };
            assert_eq!(
                doubts(&after(code, text, Some(true), true)),
                expected,
                "{text}"
            );
            // It is not about a step whose faces are all its own.
            let own = after(code, text, Some(false), false);
            assert_eq!(doubts(&own), Doubts::default(), "{text}");
        }
    }

    #[test]
    fn an_open_placement_stops_a_step_until_that_limit_is_placed() {
        for elsewhere in [true, false] {
            let mut open = after(OMITTED, TARGET, None, elsewhere);
            assert!(doubts(&open).end_place && !doubts(&open).start_place);
            assert!(refusal(&open).is_some());
            // Only a face that names its component can be placed.
            assert_eq!(unmatched(&open).is_none(), elsewhere);
            open["native_options"][END_PLACEMENTS[1]] = json!({});
            forget(&mut open, true, false);
            assert!(refusal(&open).is_some());
            forget(&mut open, false, true);
            assert_eq!((refusal(&open), doubts(&open)), (None, Doubts::default()));
        }
        let text = "feature STEP: the design operation does not state a placement.";
        let unknown = doubts(&after(OMITTED, text, Some(true), true));
        assert!(unknown.start_place && unknown.end_place);
        // Beside a face of another component it can be about the other one too.
        let beside = after(OMITTED, text, Some(true), false);
        assert!(unmatched(&beside).is_some());
        // It counts for a face that names no component as well.
        assert!(doubts(&after(OMITTED, text, None, false)).end_place);
        // The place of the profile has rules of its own.
        for operand in [
            "the stored placement of the component of the profile",
            "the taper",
        ] {
            let text = format!("feature STEP: the design operation does not state {operand}.");
            assert_eq!(
                doubts(&after(OMITTED, &text, None, true)),
                Doubts::default()
            );
        }
    }

    #[test]
    fn a_place_stated_for_a_face_without_a_component_is_kept_beside_a_placed_one() {
        // The start is a face of another component, the end one of another copy of the step's own.
        let mut step = after(OMITTED, "nothing", Some(true), false);
        assert_eq!(unmatched(&step), None);
        step["native_options"][END_PLACEMENTS[0]] = json!({});
        assert!(unmatched(&step).is_some());
        forget(&mut step, true, false);
        assert!(refusal(&step).is_some());
    }

    #[test]
    fn a_placement_listed_with_other_operands_says_itself_which_limit_it_is_of() {
        const END: &str = "the stored placement of the component of a target of the extent";
        const START: &str = "the stored placement of the component of the start face";
        for (operands, start, end) in [
            (format!("the start offset, {END}"), false, true),
            (format!("{END}, the start offset"), false, true),
            (format!("the side of a target offset, {START}"), true, false),
            (format!("{START}, {END}"), true, true),
            (
                "the start offset, the side of a target offset".to_owned(),
                false,
                false,
            ),
        ] {
            let text = format!("feature STEP: the design operation does not state {operands}.");
            // Also where no face of the step names a component.
            for elsewhere in [true, false] {
                let step = after(OMITTED, &text, Some(elsewhere), elsewhere);
                let expected = Doubts {
                    start_place: start,
                    end_place: end,
                    ..Doubts::default()
                };
                assert_eq!(doubts(&step), expected, "{text}");
                assert_eq!(refusal(&step).is_some(), start || end, "{text}");
            }
        }
    }

    #[test]
    fn a_place_stated_for_the_start_belongs_to_the_start_alone() {
        let mut step = after(OMITTED, "nothing", Some(true), true);
        step["native_options"][START_PLACEMENT] = json!({});
        assert_eq!(unmatched(&step), None);
        forget(&mut step, false, true);
        assert!(refusal(&step).is_some());
        forget(&mut step, true, false);
        assert_eq!(refusal(&step), None);
        // A start in another copy of the step's own component.
        let mut own = after(OMITTED, "nothing", Some(false), true);
        own["native_options"][START_PLACEMENT] = json!({});
        assert!(unmatched(&own).is_some() && refusal(&own).is_some());
    }
}
