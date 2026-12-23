//! Fillets and chamfers that the Fusion reader states in part.
//!
//! The reader writes such a step with what it read and names what it left out only in a loss
//! note. Two of those gaps leave a step that looks complete: entities that a selection takes
//! and its listed picks do not state one by one, and a tangency weight that no edge set
//! received. Each could be rebuilt as a smaller or a differently shaped blend, so the step is
//! refused instead.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner, ParameterValue};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

const CODE: &str = "f3d/feature.design-operand-omitted";

/// Why a blend stops when its reader could not state what its selection takes.
pub const BLEND_SELECTION_UNREAD: &str =
    "its selection takes entities that its listed picks do not state one by one, \
                     and the file's reader could not state them, which is not supported yet";
/// Why a fillet stops when its reader gave a tangency weight to none of its edge sets.
pub const BLEND_WEIGHT_UNREAD: &str =
    "it states a tangency weight that the file's reader gave to none of its edge \
                      sets, which is not supported yet";

/// What the reader's note says it left out of a feature: the feature's id and the operands.
/// The note of a component of an archive starts with `xref <label>: ` or
/// `archive member <path>: `. The id after it is the component's own, so only its step matches.
fn left_out(message: &str) -> Option<(&str, Vec<&str>)> {
    let (head, operands) = message.split_once(": the design operation does not state ")?;
    let id = match head.strip_prefix("feature ") {
        Some(id) => id,
        None if head.starts_with("xref ") || head.starts_with("archive member ") => {
            head.rsplit_once(": feature ")?.1
        }
        None => return None,
    };
    Some((id, operands.trim_end_matches('.').split(", ").collect()))
}

/// Whether every tangency weight that `feature` owns is 1, which rounds as no weight does.
/// Not so where it owns none that can be read.
fn weights_are_circular(parameters: &[DesignParameter], feature: &str) -> bool {
    let role: CodecName = cadmpeg_ir::codec_name!("f3d:role");
    let mut weights = parameters
        .iter()
        .filter(|parameter| {
            matches!(&parameter.owner, Some(ParameterOwner::Feature(id)) if id.as_str() == feature)
                && matches!(
                    parameter.source_settings.get(&role),
                    Some(NativeOption::Text(Dimension::Literal(name)))
                        if name.as_str() == "TangencyWeight"
                )
        })
        .peekable();
    weights.peek().is_some()
        && weights.all(|parameter| {
            matches!(&parameter.value, Some(ParameterValue::Number(value))
                if (value.get() - 1.0).abs() <= f64::EPSILON)
        })
}

/// Records on each fillet and chamfer that `losses` show to be stated in part why the history
/// must not rebuild it.
pub(crate) fn record(ir: &mut CadIr, losses: &[LossNote]) {
    let gaps: Vec<(&str, Vec<&str>)> = losses
        .iter()
        .filter(|note| note.code.to_string() == CODE)
        .filter_map(|note| left_out(&note.message))
        .collect();
    if gaps.is_empty() {
        return;
    }
    let parameters = &ir.design.parameters;
    for feature in &mut ir.design.features {
        let id = feature.id.as_str();
        // The reader can write several notes for one step.
        let operands: Vec<&str> = gaps
            .iter()
            .filter(|(named, _)| *named == id)
            .flat_map(|(_, operands)| operands.iter().copied())
            .collect();
        let edges = operands.contains(&"the entities that a group selects");
        let weight = operands
            .iter()
            .any(|what| matches!(*what, "a tangency weight" | "the tangency weight of a set"))
            && !weights_are_circular(parameters, id);
        let settings = match &mut feature.definition.operation {
            FeatureOperation::Fillet(fillet) => &mut fillet.source_settings,
            FeatureOperation::Chamfer(chamfer) => &mut chamfer.source_settings,
            _ => continue,
        };
        let reason = if edges {
            BLEND_SELECTION_UNREAD
        } else if weight {
            BLEND_WEIGHT_UNREAD
        } else {
            continue;
        };
        let Some(reason) = cadmpeg_core::text::NonBlankString::new(reason) else {
            continue;
        };
        settings.insert(
            cadmpeg_ir::codec_name!("dutchman:projection_refusal"),
            NativeOption::Text(Dimension::Literal(reason)),
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::{left_out, record, BLEND_SELECTION_UNREAD, BLEND_WEIGHT_UNREAD};
    use cadmpeg_ir::report::loss::{LossNote, LossTaxonomy, NamespacedLossKind};
    use cadmpeg_ir::CadIr;
    use serde_json::{json, Value};

    const ROUND: &str = "f3d:design:feature#1";
    const BEVEL: &str = "f3d:design:feature#2";
    const FIRST: &str = "f3d:first@design:feature#1";
    const SECOND: &str = "f3d:second@design:feature#1";

    fn literal(value: Value) -> Value {
        json!({"kind": "literal", "value": value})
    }

    fn design(weight: Option<f64>) -> CadIr {
        let mut wire = crate::ir_wire::to_value(&CadIr::empty()).unwrap();
        let blend = json!({"sets": [], "native_options": {}, "source_settings": {},
            "controls": {"corners": [], "limits": [], "transitions": []}});
        wire["design"]["features"] = json!([
            {"id": ROUND, "name": "Round",
                "definition": {"operation": {"kind": "fillet", "value": blend}}},
            {"id": BEVEL, "name": "Bevel",
                "definition": {"operation": {"kind": "chamfer", "value": blend}}}
        ]);
        if let Some(weight) = weight {
            wire["design"]["parameters"] = json!([{
                "id": "f3d:design:parameter#1", "scope": "f3d:product:definition#1",
                "owner": {"kind": "feature", "value": ROUND},
                "definition": {"kind": "driven"},
                "value": {"kind": "number", "value": weight},
                "native_options": {},
                "source_settings": {"f3d:role":
                    {"kind": "text", "value": literal(json!("TangencyWeight"))}}
            }]);
        }
        crate::ir_wire::from_str(&wire.to_string()).unwrap()
    }

    fn note(feature: &str, what: &str) -> LossNote {
        prefixed("", feature, what)
    }

    fn prefixed(prefix: &str, feature: &str, what: &str) -> LossNote {
        LossNote::new(
            NamespacedLossKind::new_owned(
                "f3d".to_owned(),
                "feature.design-operand-omitted".to_owned(),
                LossTaxonomy::GeometryNotTransferred,
            )
            .unwrap(),
            format!("{prefix}feature {feature}: the design operation does not state {what}."),
        )
    }

    fn refusals(ir: &CadIr) -> Vec<Option<String>> {
        serde_json::to_value(&ir.design.features)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                row.pointer(
                    "/definition/operation/value/source_settings/dutchman:projection_refusal/value/value",
                )
                .and_then(Value::as_str)
                .map(str::to_owned)
            })
            .collect()
    }

    #[test]
    fn a_blend_whose_selection_is_read_in_part_is_refused() {
        let mut ir = design(None);
        record(
            &mut ir,
            &[note(
                BEVEL,
                "the side of a set, the entities that a group selects",
            )],
        );
        assert_eq!(
            refusals(&ir),
            [None, Some(BLEND_SELECTION_UNREAD.to_owned())]
        );
    }

    #[test]
    fn a_fillet_with_an_unassigned_weight_is_refused_unless_every_weight_is_one() {
        for (weight, refused) in [(None, true), (Some(0.7), true), (Some(1.0), false)] {
            let mut ir = design(weight);
            record(&mut ir, &[note(ROUND, "a tangency weight")]);
            assert_eq!(
                refusals(&ir),
                [refused.then(|| BLEND_WEIGHT_UNREAD.to_owned()), None]
            );
        }
    }

    /// Two components of an archive whose features have the same id in their own files, and
    /// the root file's feature of that id.
    fn components() -> CadIr {
        let mut wire = crate::ir_wire::to_value(&CadIr::empty()).unwrap();
        let blend = json!({"sets": [], "native_options": {}, "source_settings": {},
            "controls": {"corners": [], "limits": [], "transitions": []}});
        wire["design"]["features"] = Value::Array(
            [ROUND, FIRST, SECOND]
                .iter()
                .map(|id| {
                    json!({"id": id, "name": "Round",
                        "definition": {"operation": {"kind": "fillet", "value": blend}}})
                })
                .collect(),
        );
        crate::ir_wire::from_str(&wire.to_string()).unwrap()
    }

    #[test]
    fn a_note_of_a_linked_component_stops_only_its_step() {
        let mut ir = components();
        record(
            &mut ir,
            &[prefixed(
                "xref Arm: left: ",
                SECOND,
                "the entities that a group selects",
            )],
        );
        assert_eq!(
            refusals(&ir),
            [None, None, Some(BLEND_SELECTION_UNREAD.to_owned())]
        );
    }

    #[test]
    fn a_note_of_an_archive_member_stops_only_its_step() {
        let mut ir = components();
        record(
            &mut ir,
            &[prefixed(
                "archive member parts/arm.f3d: ",
                FIRST,
                "the entities that a group selects",
            )],
        );
        assert_eq!(
            refusals(&ir),
            [None, Some(BLEND_SELECTION_UNREAD.to_owned()), None]
        );
    }

    #[test]
    fn every_note_of_a_step_is_read_in_either_order() {
        const SIDE: &str = "the side of a set";
        const ENTITIES: &str = "the entities that a group selects";
        let stopped = Some(BLEND_SELECTION_UNREAD.to_owned());
        for notes in [[SIDE, ENTITIES], [ENTITIES, SIDE]] {
            let mut ir = design(None);
            record(&mut ir, &notes.map(|what| note(BEVEL, what)));
            assert_eq!(refusals(&ir), [None, stopped.clone()]);

            // Both notes of one component, beside a feature of the same id in another.
            let mut ir = components();
            record(
                &mut ir,
                &notes.map(|what| prefixed("xref a: ", SECOND, what)),
            );
            assert_eq!(refusals(&ir), [None, None, stopped.clone()]);
        }
        // One note in each component: only the one that names the entities stops.
        for flip in [false, true] {
            let mut notes = [
                prefixed("xref a: ", FIRST, SIDE),
                prefixed("xref b: ", SECOND, ENTITIES),
            ];
            if flip {
                notes.reverse();
            }
            let mut ir = components();
            record(&mut ir, &notes);
            assert_eq!(refusals(&ir), [None, None, stopped.clone()]);
        }
    }

    #[test]
    fn other_gaps_leave_the_blend_to_its_own_checks() {
        let mut ir = design(None);
        record(&mut ir, &[note(BEVEL, "the side of a set")]);
        assert_eq!(refusals(&ir), [None, None]);
        assert!(left_out("a different note").is_none());
    }
}
