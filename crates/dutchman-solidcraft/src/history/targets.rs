//! The bodies a Boolean feature changes, when its source names only some of them.
//!
//! SolidCraft keeps such a list as the feature's `targets`, or for a solid primitive, which has no
//! list of its own, as the feature's `participants`. Without either it changes every body of the
//! component, so a list that cannot be named here refuses the feature.

use serde_json::{json, Value};

use super::Context;

/// The names of the bodies `definition` lists as Boolean targets, or `None` when it lists none.
/// Call it before the mapper writes or changes any feature.
pub(super) fn listed(
    feature: &Value,
    definition: &Value,
    ctx: &Context,
) -> Result<Option<Vec<String>>, String> {
    let Some(selection) = definition.get("targets") else {
        return Ok(None);
    };
    if ctx.target_version < crate::SolidCraftVersion::V0_69_0 {
        return Err("its named target bodies need SolidCraft 0.69 or newer; choose a newer target to keep this feature editable".to_owned());
    }
    names(feature, selection, ctx)
        .map(Some)
        .map_err(|reason| format!("its target bodies could not be mapped: {reason}"))
}

/// The names of the selected bodies. An input state can hold a body under the identity an
/// earlier feature already named; every other member resolves through its history slot.
pub(super) fn names(
    feature: &Value,
    selection: &Value,
    ctx: &Context,
) -> Result<Vec<String>, String> {
    let held = (selection.get("kind").and_then(Value::as_str) == Some("historical"))
        .then(|| selection.pointer("/value/bodies").and_then(Value::as_array))
        .flatten()
        .filter(|bodies| {
            bodies.iter().all(|body| {
                ctx.named_bodies
                    .iter()
                    .any(|(id, _)| body.as_str() == Some(id.as_str()))
            })
        });
    let names = match held {
        Some(bodies) => {
            super::modify::body_names(feature, &json!({"kind": "bodies", "value": bodies}), ctx)
        }
        None => super::modify::body_names(feature, selection, ctx),
    }?;
    let distinct: std::collections::BTreeSet<&String> = names.iter().collect();
    if distinct.len() != names.len() {
        return Err("it selects one body twice".to_owned());
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two bodies in history slots 1 and 2, before the feature `consumer`.
    fn model() -> Value {
        json!({"features": [
            {"id": "seed-a", "ordinal": 1, "outputs": ["a"],
                "source_properties": {"affected_bodies": "1"}},
            {"id": "seed-b", "ordinal": 2, "outputs": ["b"],
                "source_properties": {"affected_bodies": "2"}}],
            "feature_input_topologies": [
                {"id": "input", "input_of": "consumer", "bodies": ["held:1", "held:2"]},
                {"id": "same", "input_of": "consumer", "bodies": ["a", "b"]}]})
    }

    fn context(model: &Value) -> Context<'_> {
        let mut ctx = Context::testing(model);
        ctx.target_version = crate::SolidCraftVersion::V0_69_0;
        ctx.builds = true;
        ctx.named_bodies
            .extend([("a".into(), "Body A".into()), ("b".into(), "Body B".into())]);
        ctx
    }

    fn consumer() -> Value {
        json!({"id": "consumer", "ordinal": 3, "name": "Consumer"})
    }

    fn list(state: &str, bodies: &[&str]) -> Value {
        json!({"kind": "historical", "value": {"state": state, "bodies": bodies}})
    }

    type Map = fn(&Value, &Value, &mut Context) -> Result<Value, String>;

    /// Every mapper whose feature takes a list, with a definition and the field it writes.
    fn mappers() -> Vec<(&'static str, Map, Value, &'static str)> {
        let origin = json!({"x": 0.0, "y": 0.0, "z": 0.0});
        let up = json!({"x": 0.0, "y": 0.0, "z": 1.0});
        let placement = json!([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ]);
        let turn = std::f64::consts::TAU;
        vec![
            (
                "sphere",
                super::super::primitive::sphere as Map,
                json!({"center": origin, "radius": 2.0, "op": "cut"}),
                "participants",
            ),
            (
                "torus",
                super::super::primitive::torus as Map,
                json!({"center": origin, "axis": up, "major_radius": 5.0, "minor_radius": 1.0,
                    "op": "cut"}),
                "participants",
            ),
            (
                "box",
                super::super::primitive::block as Map,
                json!({"dimensions": [1.0, 2.0, 3.0], "placement": placement, "op": "cut"}),
                "participants",
            ),
            (
                "cylinder",
                super::super::primitive::placed as Map,
                json!({"solid": {"kind": "cylinder", "height": 4.0, "angle": turn, "radius": 1.0},
                    "placement": placement, "op": "cut"}),
                "participants",
            ),
            (
                "cone",
                super::super::primitive::placed as Map,
                json!({"solid": {"kind": "cone", "height": 4.0, "angle": turn, "radius1": 2.0,
                    "radius2": 1.0}, "placement": placement, "op": "cut"}),
                "participants",
            ),
            (
                "coil",
                super::super::primitive::coil as Map,
                json!({"construction": {
                    "placement": {"kind": "explicit", "origin": origin, "axis": up,
                        "radial": {"x": 1.0, "y": 0.0, "z": 0.0}},
                    "diameter": 20.0,
                    "extent": {"kind": "revolutions_pitch", "revolutions": 2.0, "pitch": 5.0},
                    "section": {"kind": "circular", "diameter": 2.0},
                    "section_placement": "center", "clockwise": true, "taper": 0.0},
                    "result": {"kind": "boolean", "operation": "cut"}}),
                "targets",
            ),
        ]
    }

    #[test]
    fn a_listed_body_is_the_only_one_the_feature_changes() {
        let model = model();
        for (kind, map, definition, field) in mappers() {
            for selection in [list("input", &["held:2"]), list("same", &["b"])] {
                let mut scoped = definition.clone();
                scoped["targets"] = selection;
                let written = map(&consumer(), &scoped, &mut context(&model)).unwrap();
                assert_eq!(written["type"], kind);
                assert_eq!(written["operation"], "cut");
                assert_eq!(written[field], json!(["Body B"]), "{kind}");
            }
            // Without a list the feature changes every body, as before.
            let written = map(&consumer(), &definition, &mut context(&model)).unwrap();
            assert!(written.get("targets").is_none(), "{kind}");
            assert!(written.get("participants").is_none(), "{kind}");
        }
    }

    #[test]
    fn a_body_without_a_name_refuses_the_feature_and_writes_nothing() {
        let model = model();
        for (kind, map, definition, _) in mappers() {
            for bodies in [&["held:3"][..], &["held:1", "held:3"][..]] {
                let mut scoped = definition.clone();
                scoped["targets"] = list("input", bodies);
                let mut ctx = context(&model);
                let next = ctx.next_id;
                let reason = map(&consumer(), &scoped, &mut ctx).unwrap_err();
                assert!(
                    reason.starts_with("its target bodies could not be mapped: "),
                    "{kind}: {reason}"
                );
                assert_eq!(ctx.next_id, next, "{kind}");
            }
        }
    }

    /// A move keeps the body's name and a copy gets its own, so a later step that picks either
    /// finds it at its new place.
    #[test]
    fn a_pick_after_a_move_finds_the_moved_body_and_its_copy() {
        let model = json!({"features": [], "feature_input_topologies": [
            {"id": "input", "input_of": "consumer", "bodies": ["a", "b", "copy"]}]});
        let mut ctx = context(&model);
        let shift = |bodies: &str, copies: u64| {
            json!({"bodies": {"kind": "bodies", "value": [bodies]}, "copies": copies,
                "translation": {"x": 5.0, "y": 0.0, "z": 0.0}})
        };
        let mut report = dutchman_core::Report::default();
        for (step, definition) in [
            (json!({"id": "move", "outputs": ["a"]}), shift("a", 0)),
            (json!({"id": "copy", "outputs": ["copy"]}), shift("b", 1)),
        ] {
            super::super::move_body::map(&step, &definition, &mut ctx, &[], &mut report).unwrap();
        }
        for (picked, name) in [("a", "Body A"), ("b", "Body B"), ("copy", "Body B (2)")] {
            let found = names(&consumer(), &list("input", &[picked]), &ctx).unwrap();
            assert_eq!(found, [name]);
        }
    }

    #[test]
    fn an_older_target_refuses_a_list_by_version() {
        let model = model();
        for (kind, map, definition, _) in mappers() {
            let mut ctx = context(&model);
            ctx.target_version = crate::SolidCraftVersion::V0_52_0;
            assert!(map(&consumer(), &definition, &mut ctx).is_ok(), "{kind}");
            let mut scoped = definition.clone();
            scoped["targets"] = list("input", &["held:1"]);
            let reason = map(&consumer(), &scoped, &mut ctx).unwrap_err();
            assert!(
                reason.contains("need SolidCraft 0.69 or newer"),
                "{kind}: {reason}"
            );
        }
    }

    #[test]
    fn two_bodies_under_one_name_are_refused() {
        let model = model();
        let mut ctx = context(&model);
        let both = list("same", &["a", "b"]);
        assert_eq!(
            names(&consumer(), &both, &ctx).unwrap(),
            ["Body A", "Body B"]
        );
        for (_, name) in &mut ctx.named_bodies {
            *name = "Body".into();
        }
        assert!(names(&consumer(), &both, &ctx).is_err());
    }

    #[test]
    fn a_helical_sweep_checks_its_list_before_it_changes_the_history() {
        let model = model();
        let mut ctx = context(&model);
        let definition = json!({"op": "cut", "targets": list("input", &["held:3"]),
            "construction": {}});
        let reason = super::super::helix::map(
            &consumer(),
            &definition,
            &mut ctx,
            &mut dutchman_core::Report::default(),
            &mut [],
        )
        .unwrap_err();
        assert!(
            reason.contains("target bodies could not be mapped"),
            "{reason}"
        );
    }
}
