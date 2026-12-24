//! Faces of other components that an extrude starts or ends at, as the Fusion reader states them.
//!
//! The pick names the occurrence that holds the face and states the face's surface in the
//! coordinates of its own component. Only the slice of a part knows where that component is, so
//! it puts the surface into the part ([`placed_pick`]) and the projection takes it from there.
//! A pick no slice placed stops its step: its surface would lie in the wrong coordinates.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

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
}

const START_PLACE: &str = "start place";
const END_PLACE: &str = "end place";
const START_FACE: &str = "start face";
const END_FACE: &str = "end face";

/// What the loss says of a step's limits, with the text up to it, which ends with the step.
fn doubt(code: &str, message: &str) -> Option<(String, Vec<&'static str>)> {
    match code {
        "f3d/feature.design-operand-omitted" => {
            let (about, operands) = message.split_once(": the design operation does not state ")?;
            let found: Vec<&str> = operands
                .trim_end_matches('.')
                .split(", ")
                .filter_map(|operand| match operand {
                    "the stored placement of the component of the start face" => Some(START_PLACE),
                    "the stored placement of the component of a target of the extent" => {
                        Some(END_PLACE)
                    }
                    _ => None,
                })
                .collect();
            Some((about.to_owned(), found))
        }
        "f3d/feature.face-recipe-own-name-assumed" => [
            (": the extent starts at face ", START_FACE),
            (": a side of the extent ends at face ", END_FACE),
        ]
        .into_iter()
        .find_map(|(text, doubt)| {
            let (about, _) = message.split_once(text)?;
            Some((about.to_owned(), vec![doubt]))
        }),
        _ => None,
    }
}

/// Keeps on each extrude of the document what the decode's `losses` say of its limits.
pub(crate) fn record(ir: &mut CadIr, losses: &[LossNote]) {
    let found: Vec<(String, Vec<&str>)> = losses
        .iter()
        .filter_map(|note| doubt(&note.code.to_string(), &note.message))
        .filter(|(_, found)| !found.is_empty())
        .collect();
    if found.is_empty() {
        return;
    }
    for feature in &mut ir.design.features {
        let FeatureOperation::Extrude(extrude) = &mut feature.definition.operation else {
            continue;
        };
        let doubts: Vec<&str> = found
            .iter()
            .filter(|(about, _)| {
                about
                    .strip_suffix(feature.id.as_str())
                    .is_some_and(|before| before.ends_with("feature "))
            })
            .flat_map(|(_, doubts)| doubts.iter().copied())
            .collect();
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
    }
}

/// Takes everything stated beside the picks out of an `operation` whose picks are placed.
pub(crate) fn forget(operation: &mut Value) {
    for (settings, keys) in [
        (
            "native_options",
            &[START_PLACEMENT, END_PLACEMENTS[0], END_PLACEMENTS[1]][..],
        ),
        ("source_settings", &[DOUBTS][..]),
    ] {
        if let Some(fields) = operation.get_mut(settings).and_then(Value::as_object_mut) {
            for key in keys {
                fields.remove(*key);
            }
        }
    }
}

/// Why the step stops whose `operation` still states another place for a face it starts or ends
/// at: no slice has put that face into the part.
pub(super) fn refusal(operation: &Value) -> Option<&'static str> {
    let options = operation.get("native_options").and_then(Value::as_object);
    let states = |key: &str| options.is_some_and(|options| options.contains_key(key));
    let doubts = doubts(operation);
    (states(START_PLACEMENT)
        || END_PLACEMENTS.iter().any(|key| states(key))
        || doubts.start_place
        || doubts.end_place)
        .then_some("it starts or ends at a face of another component, or of another copy of its own, whose place in this part isn't known; this is not supported yet")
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
    fn the_losses_of_a_step_say_which_limit_is_open() {
        let mut ir = design_only(
            vec![
                feature(1, "Block", extrude(1, Some(blind(5.0)), new_body())),
                feature(2, "Other", extrude(1, Some(blind(5.0)), new_body())),
            ],
            vec![square_sketch(1, 1)],
            None,
        );
        let id = feature_id(1);
        record(
            &mut ir,
            &[
                loss(
                    "feature.design-operand-omitted",
                    format!("feature {id}: the design operation does not state the taper, the stored placement of the component of a target of the extent."),
                ),
                loss(
                    "feature.face-recipe-own-name-assumed",
                    format!("feature {id}: the extent starts at face 4 of state 3 of BREP stream a.smbh by the names of the first prefix operand of its recipe."),
                ),
                loss(
                    "feature.face-recipe-own-name-assumed",
                    "Extrude termination 9 selects preceding face 4.".to_owned(),
                ),
            ],
        );
        let of = |at: usize| {
            let row = serde_json::to_value(&ir.design.features[at].definition).unwrap();
            row["operation"]["value"].clone()
        };
        let expected = Doubts {
            end_place: true,
            start_face: true,
            ..Doubts::default()
        };
        assert_eq!(doubts(&of(0)), expected);
        assert_eq!(doubts(&of(1)), Doubts::default());
        // The place has to be settled first, and then nothing of it is left.
        assert!(refusal(&of(0)).is_some());
        assert_eq!(refusal(&of(1)), None);
        let mut settled = of(0);
        settled["native_options"][END_PLACEMENTS[1]] = json!({});
        forget(&mut settled);
        assert_eq!(settled, of(1));
    }
}
