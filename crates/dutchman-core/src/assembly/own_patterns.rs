//! Patterns whose stored result lies in the component that a part is written from.
//!
//! Where a pattern's copies cannot be proven identical, a part's history takes the bodies the
//! states store for it. The states of a part's slice name no owners, so what the whole design
//! says of them is noted on the slice before its history is mapped.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{PatternMethod, PatternSeeds};
use cadmpeg_ir::CadIr;

use super::stored_states::Index;
use crate::design_history::states::StateIndex;

const ATTRIBUTE: &str = "dutchman.patterns-of-own-bodies";

/// Whether `operation` is a pattern whose copies may differ from what it repeats.
pub(super) fn adjusts(operation: &FeatureOperation) -> bool {
    matches!(operation, FeatureOperation::Pattern(pattern)
    if matches!(&pattern.seeds, PatternSeeds::Features {
        method: Some(PatternMethod::Adjust { .. }), ..
    }))
}

/// The bodies a pattern changes and adds, all of one component.
pub(super) struct Changed {
    pub owner: String,
    pub bodies: BTreeSet<String>,
}

impl StateIndex<'_> {
    /// What the pattern `step` changes and adds, when the states give all of it to one component.
    pub(super) fn patterned(&self, step: &str) -> Option<Changed> {
        let change = self.rewritten(step).ok()?;
        let owner = self.sole_component(step, &change)?;
        let made = change.results.into_iter().map(|(id, _)| id);
        Some(Changed {
            owner,
            bodies: change.replaced.into_iter().chain(made).collect(),
        })
    }
}

/// Notes on `slice`, the part of the component `own`, the bodies its patterns change and add, as
/// `index` read them from `source`, the whole design. Only for patterns whose bodies are all that
/// component's. The step has to be its own in `source` too, where no step is adopted yet: a state
/// gives a body the owner it has last, which can be a later one.
pub(super) fn record(slice: &mut CadIr, source: &CadIr, index: &Index, own: &str) {
    let kept: BTreeSet<&str> = slice
        .design
        .features
        .iter()
        .map(|feature| feature.id.as_str())
        .collect();
    let steps: BTreeMap<&str, &BTreeSet<String>> = source
        .design
        .features
        .iter()
        .filter(|feature| kept.contains(feature.id.as_str()))
        .filter(|feature| feature.component.as_ref().map(|id| id.as_str()) == Some(own))
        .filter_map(|feature| {
            let changed = index.patterned.get(feature.id.as_str())?;
            (changed.owner == own).then_some((feature.id.as_str(), &changed.bodies))
        })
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

/// The bodies [`record`] noted for `step` on `ir`.
pub(crate) fn recorded(ir: &CadIr, step: &str) -> BTreeSet<String> {
    ir.source
        .as_ref()
        .and_then(|source| source.attributes.get(&NonBlankString::new(ATTRIBUTE)?))
        .and_then(|value| serde_json::from_str::<BTreeMap<String, BTreeSet<String>>>(value).ok())
        .and_then(|mut steps| steps.remove(step))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use serde_json::{json, Value};

    use super::*;
    use crate::design_history::tests::{
        blind, construction, design_only, extrude, feature, feature_id, native, new_body,
        square_sketch, xyz, FIRST_TIMELINE,
    };

    const SCOPE: &str = "test:design:product-definition#1";
    const PART: &str = "test:design:product-definition#part";
    const OTHER: &str = "test:design:product-definition#other";

    /// A block and a pattern of it by `method`, a step of `PART`, that changes the block and adds
    /// a copy. Neither is in the finished design. The states give the bodies `owners`, if any.
    fn patterned(method: &str, owners: Option<[&str; 2]>) -> CadIr {
        followed(method, owners, None)
    }

    /// [`patterned`], with the native timeline item `last` after the pattern.
    fn followed(method: &str, owners: Option<[&str; 2]>, last: Option<&str>) -> CadIr {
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
        let mut steps = vec![
            feature(1, "Base", extrude(1, Some(blind(5.0)), new_body())),
            feature(2, "Pattern", pattern),
        ];
        steps.extend(last.map(|kind| feature(3, "Last", native(kind))));
        let ir = design_only(steps, vec![square_sketch(1, 1)], None);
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
        after["bodies"][0]["transform"] = json!([
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ]);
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
    /// With `foreign`, its state after the pattern also holds a body that a step of another part
    /// made in between, as a slice without that step has it.
    fn slice(foreign: bool) -> CadIr {
        let mut wire = crate::ir_wire::to_value(&patterned("adjust", None)).unwrap();
        if foreign {
            let text = wire["geometry"].to_string();
            let more: Value =
                serde_json::from_str(&text.replace("synthetic:cube:", "synthetic:foreign:"))
                    .unwrap();
            let records = &mut wire["design"]["evaluations"][1]["content"]["delta"]["records"];
            for (arena, rows) in more.as_object().unwrap() {
                if let (Some(all), Some(rows)) = (records[arena].as_array_mut(), rows.as_array()) {
                    all.extend(rows.clone());
                }
            }
        }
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
            for foreign in [false, true] {
                let whole = patterned(method, Some(owners));
                let mut slice = slice(foreign);
                // What a step adopted from another component looks like in the slice.
                slice.design.features[1].component = serde_json::from_value(json!(own)).unwrap();
                record(&mut slice, &whole, &Index::new(&whole).unwrap(), own);
                let noted = recorded(&slice, &step).len();
                assert_eq!(
                    noted,
                    if takes { 2 } else { 0 },
                    "{method} {owners:?} {own}"
                );
                let states = StateIndex::new(&slice);
                let change = states.rewritten(&step).unwrap();
                assert_eq!(change.results.len(), if foreign { 3 } else { 2 });
                let stays = states.stays_in_component(&step, &change);
                assert_eq!(stays.is_ok(), takes && !foreign, "{stays:?}");
            }
        }
    }

    #[test]
    fn an_owner_the_reader_assumed_or_a_later_step_gave_makes_no_pattern_result_a_parts_own() {
        use crate::design_history::states::Doubts;
        let step = feature_id(2);
        let copy = "synthetic:copy:body#0";
        let assumed = format!("scope {SCOPE}: the states after its timeline items give the bodies {copy} of x/BREP.1.smbh the owner {PART} of the current bodies of that history; the file states no owner for them.");
        let code = "f3d/history.state-owner-assumed";
        for (last, loss, takes) in [
            (None, None, true),
            (None, Some(assumed.clone()), false),
            // The same loss of a design merged into this one names bodies of that one.
            (
                None,
                Some(format!("xref Bracket: {}", assumed.replace(copy, "x"))),
                true,
            ),
            // The states name the last owner, which this item can have made it.
            (Some("f3d:BodyToComponent"), None, false),
            (Some("f3d:NewComponent"), None, true),
        ] {
            let mut report = crate::Report::default();
            if let Some(detail) = &loss {
                report.push_coded(crate::Severity::Info, "history", code, detail.as_str());
            }
            let whole = followed("adjust", Some([PART, PART]), last);
            let index = Index::doubting(&whole, &Doubts::read(report.losses(), &whole)).unwrap();
            let mut slice = slice(false);
            record(&mut slice, &whole, &index, PART);
            let noted = recorded(&slice, &step).len();
            assert_eq!(noted, if takes { 2 } else { 0 }, "{last:?} {loss:?}");
        }
    }
}
