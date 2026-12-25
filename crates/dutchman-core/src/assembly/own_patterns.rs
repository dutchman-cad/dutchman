//! Patterns whose stored result lies in the component that a part is written from.
//!
//! Where a pattern's copies cannot be proven identical, a part's history takes the bodies the
//! states store for it. The states of a part's slice name no owners, so what the whole design
//! says of them is noted on the slice before its history is mapped.

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{PatternMethod, PatternSeeds};
use cadmpeg_ir::CadIr;

use super::stored_states::Index;

const ATTRIBUTE: &str = "dutchman.patterns-of-own-bodies";

/// Whether `operation` is a pattern whose copies may differ from what it repeats.
pub(super) fn adjusts(operation: &FeatureOperation) -> bool {
    matches!(operation, FeatureOperation::Pattern(pattern)
    if matches!(&pattern.seeds, PatternSeeds::Features {
        method: Some(PatternMethod::Adjust { .. }), ..
    }))
}

/// Notes on `slice`, the part of the component `own`, its patterns that change and add only
/// bodies of that component, as `index` read them from the whole design. The step has to be the
/// component's own too: a state gives a body the owner it has last, which can be a later one.
pub(super) fn record(slice: &mut CadIr, index: &Index, own: &str) {
    let steps: BTreeSet<&str> = slice
        .design
        .features
        .iter()
        .filter(|feature| {
            feature.component.as_ref().map(|id| id.as_str()) == Some(own)
                && index
                    .pattern_owners
                    .get(feature.id.as_str())
                    .is_some_and(|owner| owner == own)
        })
        .map(|feature| feature.id.as_str())
        .collect();
    if steps.is_empty() {
        return;
    }
    let (Some(key), Ok(value)) = (
        NonBlankString::new(ATTRIBUTE),
        serde_json::to_string(&steps),
    ) else {
        return;
    };
    if let Some(source) = slice.source.as_mut() {
        source.attributes.insert(key, value);
    }
}

/// Whether [`record`] noted `step` on `ir`.
pub(crate) fn recorded(ir: &CadIr, step: &str) -> bool {
    ir.source
        .as_ref()
        .and_then(|source| source.attributes.get(&NonBlankString::new(ATTRIBUTE)?))
        .and_then(|value| serde_json::from_str::<BTreeSet<String>>(value).ok())
        .is_some_and(|steps| steps.contains(step))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use serde_json::{json, Value};

    use super::*;
    use crate::design_history::states::StateIndex;
    use crate::design_history::tests::{
        blind, construction, design_only, extrude, feature, feature_id, new_body, square_sketch,
        xyz, FIRST_TIMELINE,
    };

    const SCOPE: &str = "test:design:product-definition#1";
    const PART: &str = "test:design:product-definition#part";
    const OTHER: &str = "test:design:product-definition#other";

    /// A block and a pattern of it by `method`, a step of `PART`, that changes the block and adds
    /// a copy. Neither is in the finished design. The states give the bodies `owners`, if any.
    fn patterned(method: &str, owners: Option<[&str; 2]>) -> CadIr {
        let number = |value: Value| json!({"kind": "literal", "value": value});
        let method = match method {
            "adjust" => json!({"kind": "adjust", "value": {}}),
            other => json!({"kind": other}),
        };
        let pattern = json!({"kind": "pattern", "value": {
            "seeds": {"kind": "features", "method": method, "features": {"at": {"kind": "input"},
                "picks": {"kind": "named", "value": [
                    {"target": {"kind": "feature_result", "value": feature_id(1)}}]}}},
            "layout": {"kind": "linear", "value": {"first": {
                "direction": construction(xyz([1.0, 0.0, 0.0])),
                "run": {"increments": [], "spacing": {"kind": "pitch", "value":
                    {"count": number(json!(2)), "pitch": number(json!(20.0))}}}}}},
            "instances": {"kind": "implicit", "value": []},
            "native_options": {}, "source_settings": {}}});
        let ir = design_only(
            vec![
                feature(1, "Base", extrude(1, Some(blind(5.0)), new_body())),
                feature(2, "Pattern", pattern),
            ],
            vec![square_sketch(1, 1)],
            None,
        );
        let mut wire = crate::ir_wire::to_value(&ir).unwrap();
        for id in [PART, OTHER] {
            let parts = wire["model"]["product_definitions"].as_array_mut().unwrap();
            parts.push(
                json!({"id": id, "storage": {"kind": "embedded"}, "bom_properties": {},
                "bodies": [], "occurrences": [], "instance_bodies": []}),
            );
        }
        wire["design"]["features"][1]["component"] = json!(PART);
        wire["source"] =
            json!({"identity": {"kind": "unclassified", "format": "f3d"}, "attributes": {}});
        let block = |name: &str| -> Value {
            let text = wire["geometry"].to_string();
            serde_json::from_str(&text.replace("synthetic:cube:", name)).unwrap()
        };
        let before = block("synthetic:seed:");
        let mut after = before.clone();
        after["bodies"][0]["name"] = json!("Changed");
        for (arena, rows) in block("synthetic:copy:").as_object().unwrap() {
            if let (Some(all), Some(rows)) = (after[arena].as_array_mut(), rows.as_array()) {
                all.extend(rows.clone());
            }
        }
        let state = |n: u32, records: &Value, owners: Value| {
            json!({"id": format!("test:design:evaluation#{n}"), "scope": SCOPE,
                "status": "current", "of": {"kind": "state", "value": {"kind": "after",
                    "value": {"kind": "feature", "value": feature_id(n)}}},
                "content": {"base": {"kind": "empty"}, "delta": {"records": records,
                    "removed": [], "names": [], "owners": owners, "members": {},
                    "instance_bodies": [], "poses": []}}})
        };
        let [seed, copy] = ["synthetic:seed:body#0", "synthetic:copy:body#0"];
        let (first, second) = owners.map_or((json!({}), json!({})), |[of_seed, of_copy]| {
            (
                json!({seed: of_seed}),
                json!({seed: of_seed, copy: of_copy}),
            )
        });
        wire["design"]["evaluations"] = json!([state(1, &before, first), state(2, &after, second)]);
        crate::ir_wire::from_str(&wire.to_string()).unwrap()
    }

    /// The part `PART` cut out of `ir`, as far as its history and states go: they name no owners.
    fn slice() -> CadIr {
        let wire = crate::ir_wire::to_value(&patterned("adjust", None)).unwrap();
        let text = wire.to_string().replace(
            &json!(FIRST_TIMELINE).to_string(),
            "\"dutchman:slice:container#timeline\"",
        );
        let ir = crate::ir_wire::from_str(&text).unwrap();
        assert!(crate::assembly::is_slice(&ir.design) && ir.source.is_some());
        ir
    }

    #[test]
    fn a_part_takes_a_pattern_result_that_the_whole_design_shows_to_be_its_own() {
        let step = feature_id(2);
        let index = |method, owners| Index::new(&patterned(method, Some(owners))).unwrap();
        for (method, owners, own, takes) in [
            ("adjust", [PART, PART], PART, true),
            // The bodies, or one of them, are another component's.
            ("adjust", [OTHER, OTHER], PART, false),
            ("adjust", [PART, OTHER], PART, false),
            // The step is another component's.
            ("adjust", [OTHER, OTHER], OTHER, false),
            // Identical copies need no stored result.
            ("identical", [PART, PART], PART, false),
        ] {
            let mut slice = slice();
            record(&mut slice, &index(method, owners), own);
            assert_eq!(recorded(&slice, &step), takes, "{method} {owners:?} {own}");
            let states = StateIndex::new(&slice);
            let change = states.rewritten(&step).unwrap();
            assert_eq!(change.results.len(), 2);
            assert_eq!(states.stays_in_component(&step, &change).is_ok(), takes);
        }
    }
}
