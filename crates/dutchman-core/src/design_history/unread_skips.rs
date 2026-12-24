//! Patterns that leave out instances the Fusion reader could not name.
//!
//! The reader then states the pattern with all its instances. The feature itself only says that
//! something is unstated, and the loss of that feature says it is a suppressed instance.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use serde_json::json;

const CODE: &str = "f3d/feature.design-operand-omitted";
const OPERAND: &str = "a suppressed instance";
const REASON: &str = "it skips instances, but which ones could not be read, so a copy would appear where the design has none; not supported yet";

/// The text of a loss up to its operands, which ends with the feature, when a suppressed
/// instance is among them.
fn about(message: &str) -> Option<&str> {
    let (about, operands) = message.split_once(": the design operation does not state ")?;
    operands
        .trim_end_matches('.')
        .split(", ")
        .any(|operand| operand == OPERAND)
        .then_some(about)
}

/// Refuses on the document each pattern that the decode's `losses` say has such an instance.
pub(crate) fn record(ir: &mut CadIr, losses: &[LossNote]) {
    let found: Vec<&str> = losses
        .iter()
        .filter(|note| note.code.to_string() == CODE)
        .filter_map(|note| about(&note.message))
        .collect();
    if found.is_empty() {
        return;
    }
    let Ok(refusal) = serde_json::from_value::<NativeOptions>(json!({
        "dutchman:projection_refusal":
            {"kind": "text", "value": {"kind": "literal", "value": REASON}}
    })) else {
        return;
    };
    for feature in &mut ir.design.features {
        let named = found.iter().any(|about| {
            about
                .strip_suffix(feature.id.as_str())
                .is_some_and(|before| before.ends_with("feature "))
        });
        if let (true, FeatureOperation::Pattern(pattern)) =
            (named, &mut feature.definition.operation)
        {
            pattern.source_settings.extend(refusal.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use cadmpeg_ir::report::loss::{LossNote, LossTaxonomy, NamespacedLossKind};
    use serde_json::{json, Value};

    use super::super::tests::{
        blind, design_only, extrude, feature, feature_id, new_body, square_sketch,
    };
    use super::REASON;
    use crate::Report;

    fn omitted(message: String) -> LossNote {
        LossNote::new(
            NamespacedLossKind::new_owned(
                "f3d".to_owned(),
                "feature.design-operand-omitted".to_owned(),
                LossTaxonomy::GeometryNotTransferred,
            )
            .unwrap(),
            message,
        )
    }

    /// Whether a pattern of `layout` still maps after a decode with the loss `message`.
    fn maps(layout: &Value, message: String) -> bool {
        let seeds = json!({"kind": "features", "features": {"at": {"kind": "input"},
            "picks": {"kind": "named", "value": [
                {"target": {"kind": "feature_result", "value": feature_id(1)}}]}}});
        let pattern = json!({"kind": "pattern", "value": {"seeds": seeds, "layout": layout,
            "instances": {"kind": "implicit", "value": []},
            "native_options": {}, "source_settings": {}}});
        let mut ir = design_only(
            vec![
                feature(1, "Block", extrude(1, Some(blind(5.0)), new_body())),
                feature(2, "Pattern", pattern),
            ],
            vec![square_sketch(1, 1)],
            None,
        );
        super::record(&mut ir, &[omitted(message)]);
        let mut report = Report::default();
        let _ = super::super::project(&ir, &mut report);
        let refused = report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains(REASON));
        let wire = crate::ir_wire::to_value(&ir).unwrap();
        let mapped = wire["model"]["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["definition"]["value"]["kind"] == "pattern");
        assert_ne!(mapped, refused, "{report:?}");
        mapped
    }

    #[test]
    fn a_pattern_with_a_skipped_instance_nobody_could_name_is_refused() {
        let xyz = |v: [f64; 3]| json!({"x": v[0], "y": v[1], "z": v[2]});
        let stated = |resolved: Value| json!({"inputs": [], "after": [], "resolved_in": {}, "resolved": resolved});
        let run = json!({"increments": [], "spacing": {"kind": "pitch", "value": {
            "count": {"kind": "literal", "value": 4},
            "pitch": {"kind": "literal", "value": 1.5}}}});
        let circular = json!({"kind": "circular", "value": {"angular": run,
            "axis": stated(json!({"origin": xyz([0.0; 3]), "direction": xyz([0.0, 0.0, 1.0])}))}});
        let linear = json!({"kind": "linear", "value": {"first":
            {"direction": stated(xyz([1.0, 0.0, 0.0])), "run": run}}});
        let pattern = feature_id(2);
        let says = |about: &str, operands: &str| {
            format!("{about}: the design operation does not state {operands}.")
        };
        for layout in [&circular, &linear] {
            for (about, operands) in [
                (format!("feature {pattern}"), "a suppressed instance"),
                (
                    format!("feature {pattern}"),
                    "the seeds, a suppressed instance, a suppressed instance",
                ),
                (
                    format!("xref Arm: feature {pattern}"),
                    "a suppressed instance",
                ),
            ] {
                assert!(!maps(layout, says(&about, operands)), "{about}: {operands}");
            }
            // Other operands, and other features, leave the pattern as it was.
            for (about, operands) in [
                (
                    format!("feature {pattern}"),
                    "the sides of the angular run, the stitch tolerance",
                ),
                (format!("feature {pattern}0"), "a suppressed instance"),
                (
                    format!("feature {}", feature_id(1)),
                    "a suppressed instance",
                ),
            ] {
                assert!(maps(layout, says(&about, operands)), "{about}: {operands}");
            }
        }
    }
}
