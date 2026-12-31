//! Which bodies a whole history ends with, read off the steps it writes.
//!
//! SolidCraft's replay decides this where it runs. Where no check decides, a history that ends
//! with fewer bodies than the source states must not replace the source's shape, and a body the
//! history rebuilt must not take over the hidden state of a body it was joined with.

use std::collections::BTreeSet;

use serde_json::Value;

use super::{base, Context};

/// What the steps of a whole history say of its last bodies.
#[derive(Default)]
pub(super) struct End {
    /// Why the history cannot hold every body the source ends with.
    pub(super) short: Option<String>,
    /// Bodies a join changed, while the source ends with a visible body that no step is known
    /// to have made: each may be that body.
    pub(super) unclear: BTreeSet<String>,
}

/// Steps that change bodies or build none, and never add one.
pub(super) const KEEPS_COUNT: [&str; 10] = [
    "sketch",
    "fillet",
    "chamfer",
    "move",
    "split_face",
    "sheet_flange",
    "sheet_fold",
    "sheet_unfold",
    "sheet_corner_join",
    "datum_plane",
];

/// Steps that take material away or move faces, and so can part a body in two.
pub(super) const CAN_PART: [&str; 8] = [
    "hole",
    "thread",
    "shell",
    "draft",
    "emboss",
    "offset_face",
    "transform_face",
    "delete_face",
];

fn names<'a>(feature: &'a Value, key: &str) -> Option<Vec<&'a str>> {
    let names: Vec<&str> = match feature.get(key)? {
        Value::String(name) => vec![name.as_str()],
        Value::Array(names) => names.iter().map(Value::as_str).collect::<Option<_>>()?,
        _ => return None,
    };
    (!names.is_empty()).then_some(names)
}

/// The bodies each stored result of `step` lists.
fn stored_bodies<'a>(step: &str, ctx: &Context<'a>) -> Vec<Vec<&'a str>> {
    ctx.arena("feature_result_topologies")
        .iter()
        .filter(|state| state.get("output_of").and_then(Value::as_str) == Some(step))
        .map(|state| {
            state
                .get("members")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|member| member.get("kind").and_then(Value::as_str) == Some("body"))
                .filter_map(|member| member.get("id").and_then(Value::as_str))
                .collect()
        })
        .collect()
}

/// The bodies the source says `step` made: the final ones bound to it, which nothing changes
/// later, and those its one stored result lists beside them.
fn stated_bodies<'a>(step: &str, ctx: &Context<'a>) -> Vec<&'a str> {
    let stored = stored_bodies(step, ctx);
    if stored.len() > 1 {
        return Vec::new();
    }
    let mut made: Vec<&str> = ctx
        .row("features", step)
        .and_then(|row| row.get("outputs"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    for id in stored.into_iter().flatten() {
        if !made.contains(&id) {
            made.push(id);
        }
    }
    made
}

/// Reads the bodies `features` end with against the ones the source states. `step_of` gives
/// the source step a written feature comes from. It claims nothing where a step may make a
/// body that neither a name nor the step's stored result states.
pub(super) fn read<'a, 's>(
    features: &[Value],
    step_of: impl Fn(&Value) -> Option<&'s str>,
    ctx: &Context<'a>,
) -> End {
    // Where the source still lists a body that a step of its own uses up or removes, that is its
    // own contradiction, and no body goes missing here.
    let finals: Vec<&Value> = ctx
        .arena("bodies")
        .iter()
        .filter(|body| {
            matches!(
                body.get("kind").and_then(Value::as_str),
                Some("solid" | "sheet")
            ) && body.get("id").and_then(Value::as_str).is_some_and(|id| {
                !ctx.unwritten_bodies.contains(id)
                    && !ctx.removed_bodies.contains(id)
                    && !ctx.combined_bodies.contains(id)
            })
        })
        .collect();
    // A step that makes bodies without a name for each: those its stored result lists beyond
    // the named ones stand for the rest.
    let unnamed = |feature: &Value| -> Vec<&'a str> {
        if feature.get("operation").and_then(Value::as_str) != Some("new_body") {
            return Vec::new();
        }
        let made = names(feature, "body_names").unwrap_or_default();
        let stated = step_of(feature)
            .map(|step| stated_bodies(step, ctx))
            .unwrap_or_default();
        let more = stated.len().saturating_sub(made.len());
        let named = |id: &str| {
            ctx.named_bodies
                .iter()
                .any(|(known, name)| known == id && made.contains(&name.as_str()))
        };
        stated
            .into_iter()
            .filter(|id| !named(id))
            .take(more)
            .collect()
    };
    let mut bound: BTreeSet<&str> = ctx
        .named_bodies
        .iter()
        .map(|(id, _)| id.as_str())
        .chain(ctx.generated_bodies.iter().map(|((_, id), _)| id.as_str()))
        .collect();
    for id in features.iter().flat_map(&unnamed) {
        bound.insert(id);
    }
    let mut loose = finals
        .iter()
        .filter(|body| {
            body.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| !bound.contains(id))
        })
        .peekable();
    // A join that lists several bodies need not make them one. It counts as doing so only where
    // the source ends with a body that no step is known to have made.
    let merges = loose.peek().is_some();
    let visible = loose.any(|body| body.get("visible").and_then(Value::as_bool) != Some(false));

    // The final bodies the source hides, by the name or the id that stands for each here.
    let conceals = |id: &str| {
        ctx.row("bodies", id)
            .and_then(|body| body.get("visible"))
            .and_then(Value::as_bool)
            == Some(false)
    };
    let mut hidden: BTreeSet<&str> = ctx
        .named_bodies
        .iter()
        .filter(|(id, _)| conceals(id))
        .map(|(_, name)| name.as_str())
        .collect();
    for id in features.iter().flat_map(&unnamed) {
        if conceals(id) {
            hidden.insert(id);
        }
    }

    let mut live: BTreeSet<&str> = BTreeSet::new();
    let mut joined: BTreeSet<&str> = BTreeSet::new();
    let mut counted = true;
    // Whether the count rests on a join that need not have met every body it could.
    let mut assumed = false;
    // Only the source's stored result shows that a step which can part a body left one.
    let leaves_one = |feature: &Value| {
        step_of(feature).is_some_and(
            |step| matches!(stored_bodies(step, ctx).as_slice(), [bodies] if bodies.len() == 1),
        )
    };
    // Copies of a step that makes a body are bodies too.
    let repeats_a_body = |feature: &Value| {
        names(feature, "features").is_some_and(|seeds| {
            seeds.iter().any(|seed| {
                !features.iter().any(|made| {
                    made.get("name").and_then(Value::as_str) == Some(*seed)
                        && made.get("operation").and_then(Value::as_str) != Some("new_body")
                        && made.get("body_names").is_none()
                })
            })
        })
    };
    for feature in features {
        if feature.get("suppressed").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let kind = feature.get("type").and_then(Value::as_str).unwrap_or("");
        let made = names(feature, "body_names");
        match (kind, feature.get("operation").and_then(Value::as_str)) {
            ("import", _) => {
                let held: Vec<&str> =
                    made.unwrap_or_else(|| base::finished_bodies(feature).collect());
                counted &= !held.is_empty();
                live.extend(held);
            }
            ("remove", _) => match names(feature, "bodies") {
                Some(gone) => live.retain(|name| !gone.contains(name)),
                None => counted = false,
            },
            ("combine", operation) => {
                let target = names(feature, "target");
                if operation == Some("cut") || operation == Some("intersect") {
                    counted &= leaves_one(feature);
                } else {
                    joined.extend(target.iter().flatten());
                }
                match names(feature, "tools") {
                    Some(_) if feature.get("keep_tools").and_then(Value::as_bool) == Some(true) => {
                        counted = false;
                    }
                    Some(tools) => live.retain(|name| !tools.contains(name)),
                    None => counted = false,
                }
            }
            // With nothing to join, the new solid is a body of its own.
            (_, Some("join")) if live.is_empty() => live.extend(made.unwrap_or_else(|| vec![""])),
            (_, Some("join")) => {
                let listed = names(feature, "targets");
                let targets = listed
                    .clone()
                    .unwrap_or_else(|| live.iter().copied().collect());
                joined.extend(&targets);
                if merges {
                    for gone in targets.iter().skip(1) {
                        assumed |= live.remove(gone);
                    }
                } else if listed.is_none() && live.iter().any(|name| !hidden.contains(name)) {
                    // The source still ends with every one of these bodies. It left the ones
                    // it hides out of the join, and SolidCraft joins every body the new solid
                    // meets where no target is named.
                    let before = live.len();
                    live.retain(|name| !hidden.contains(name));
                    assumed |= live.len() < before;
                }
            }
            (_, Some("cut" | "intersect")) => counted &= leaves_one(feature),
            (kind, None) if made.is_none() && KEEPS_COUNT.contains(&kind) => {}
            (kind, None) if made.is_none() && CAN_PART.contains(&kind) => {
                counted &= leaves_one(feature);
            }
            // One plane can cut a body into more pieces than the step names.
            ("split", _) => {
                counted = false;
                live.extend(made.into_iter().flatten());
            }
            // Copies can also stand apart from the body they are added to.
            ("pattern" | "mirror", None)
                if made.is_none()
                    && (feature.get("bodies").is_none()
                        || feature.get("combine").and_then(Value::as_bool) == Some(true)) =>
            {
                counted &= leaves_one(feature) && !repeats_a_body(feature);
            }
            _ => match made {
                Some(made) => {
                    live.extend(made);
                    live.extend(unnamed(feature));
                }
                None => {
                    let made = unnamed(feature);
                    counted &= !made.is_empty();
                    live.extend(made);
                }
            },
        }
    }
    let short = (counted && live.len() < finals.len()).then(|| {
        format!(
            "the source ends with {}, but the rebuilt steps {} {}",
            crate::count(finals.len(), "body", "bodies"),
            if assumed {
                "may end with only"
            } else {
                "end with"
            },
            live.len()
        )
    });
    End {
        short,
        unclear: if visible {
            joined.into_iter().map(str::to_owned).collect()
        } else {
            BTreeSet::new()
        },
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use serde_json::json;

    fn body(id: &str, visible: bool) -> Value {
        json!({"id": id, "kind": "solid", "visible": visible})
    }

    fn end(model: &Value, named: &[(&str, &str)], features: &[Value]) -> End {
        let mut ctx = Context::testing(model);
        ctx.named_bodies = named
            .iter()
            .map(|(id, name)| ((*id).to_owned(), (*name).to_owned()))
            .collect();
        read(features, |_| None, &ctx)
    }

    fn strips() -> Value {
        json!({"id": 1, "type": "extrude", "operation": "new_body", "body_names": ["A", "B"]})
    }

    #[test]
    fn a_join_takes_no_hidden_state_only_where_it_may_be_the_shown_body() {
        let join = json!({"id": 2, "type": "extrude", "operation": "join"});
        let model = json!({"bodies": [body("plate", true), body("strip", false)]});
        let read = end(
            &model,
            &[("strip", "A"), ("gone", "B")],
            &[strips(), join.clone()],
        );
        assert_eq!(
            read.unclear,
            BTreeSet::from(["A".to_owned(), "B".to_owned()])
        );
        assert!(read.short.is_some());
        // A join onto the other body only leaves the hidden one what it was.
        let mut listed = join.clone();
        listed["targets"] = json!(["B"]);
        let read = end(
            &model,
            &[("strip", "A"), ("gone", "B")],
            &[strips(), listed],
        );
        assert_eq!(read.unclear, BTreeSet::from(["B".to_owned()]));
        assert_eq!(read.short, None);
        // Every final body has a step's name, so nothing is unclear. A join that names no
        // target takes the hidden one with it, and one onto the other body leaves both.
        let named = [("strip", "A"), ("plate", "B")];
        let read = end(&model, &named, &[strips(), join.clone()]);
        assert!(read.unclear.is_empty() && read.short.is_some());
        let mut listed = join.clone();
        listed["targets"] = json!(["B"]);
        let read = end(&model, &named, &[strips(), listed]);
        assert!(read.unclear.is_empty() && read.short.is_none());
        // Two shown bodies can stay apart, so such a join says nothing of them.
        let shown = json!({"bodies": [body("plate", true), body("strip", true)]});
        assert!(end(&shown, &named, &[strips(), join]).short.is_none());
    }

    #[test]
    fn steps_whose_bodies_are_not_known_claim_nothing() {
        let model = json!({"bodies": [body("a", true), body("b", true), body("c", true)]});
        let named = [("a", "A"), ("b", "B")];
        assert!(end(&model, &named, &[strips()]).short.is_some());
        for step in [
            json!({"type": "extrude", "operation": "new_body"}),
            json!({"type": "pattern", "bodies": ["A"], "combine": false}),
            json!({"type": "split", "target": "A"}),
            json!({"type": "import"}),
            json!({"type": "a step of a later release"}),
        ] {
            assert_eq!(
                end(&model, &named, &[strips(), step.clone()]).short,
                None,
                "{step}"
            );
        }
        // A step written suppressed makes nothing.
        let late = json!({"type": "extrude", "operation": "new_body", "suppressed": true,
            "body_names": ["C"]});
        assert!(end(&model, &named, &[strips(), late]).short.is_some());
    }

    #[test]
    fn a_split_can_leave_more_pieces_than_it_names() {
        // One plane cuts two posts off a plate.
        let model = json!({"bodies": [body("a", true), body("b", true), body("c", true)]});
        let block = json!({"type": "extrude", "operation": "new_body", "body_names": ["A"]});
        let split = json!({"type": "split", "target": "A", "body_names": ["A", "B"]});
        let named = [("a", "A"), ("b", "B")];
        assert_eq!(end(&model, &named, &[block, split]).short, None);
    }

    #[test]
    fn a_join_with_nothing_before_it_makes_a_body() {
        let coil = json!({"type": "coil", "operation": "join"});
        let one = json!({"bodies": [body("a", true)]});
        assert_eq!(end(&one, &[], std::slice::from_ref(&coil)).short, None);
        // A second join adds to that body.
        assert_eq!(end(&one, &[], &[coil.clone(), coil.clone()]).short, None);
        let two = json!({"bodies": [body("a", true), body("b", true)]});
        assert!(end(&two, &[], &[coil]).short.is_some());
    }

    #[test]
    fn a_combine_and_a_removal_take_bodies_away() {
        let model = json!({"bodies": [body("a", true), body("b", true)]});
        // The step takes the name of the body it uses up away.
        let named = [("a", "A")];
        for (step, combines) in [
            (
                json!({"type": "combine", "target": "A", "tools": ["B"], "operation": "join"}),
                true,
            ),
            (json!({"type": "remove", "bodies": ["B"]}), false),
        ] {
            let steps = [strips(), step];
            assert_eq!(
                end(&model, &named, &steps).short.as_deref(),
                Some("the source ends with 2 bodies, but the rebuilt steps end with 1")
            );
            // Where that is the source's second body, the source contradicts its own step.
            let mut ctx = Context::testing(&model);
            ctx.named_bodies = vec![("a".to_owned(), "A".to_owned())];
            let spent = if combines {
                &mut ctx.combined_bodies
            } else {
                &mut ctx.removed_bodies
            };
            spent.insert("b".to_owned());
            assert_eq!(read(&steps, |_| None, &ctx).short, None);
        }
        let kept = json!({"type": "combine", "target": "A", "tools": ["B"], "keep_tools": true});
        assert_eq!(end(&model, &named, &[strips(), kept]).short, None);
    }

    /// Reads steps whose names are the ids of their source steps too.
    fn end_with_states(model: &Value, features: &[Value]) -> End {
        let mut ctx = Context::testing(model);
        ctx.named_bodies = vec![("a".to_owned(), "A".to_owned())];
        let ids: Vec<(Value, String)> = features
            .iter()
            .filter_map(|step| Some((step.clone(), step.get("name")?.as_str()?.to_owned())))
            .collect();
        read(
            features,
            |feature| {
                ids.iter()
                    .find(|(step, _)| step == feature)
                    .map(|(_, id)| id.as_str())
            },
            &ctx,
        )
    }

    #[test]
    fn a_step_that_can_part_a_body_counts_only_with_its_stored_result() {
        let block = json!({"name": "Block", "type": "extrude", "operation": "new_body",
            "body_names": ["A"]});
        for step in [
            json!({"name": "S", "type": "extrude", "operation": "cut"}),
            json!({"name": "S", "type": "extrude", "operation": "intersect"}),
            json!({"name": "S", "type": "hole"}),
            json!({"name": "S", "type": "shell"}),
            json!({"name": "S", "type": "emboss"}),
            json!({"name": "S", "type": "delete_face"}),
            json!({"name": "S", "type": "pattern", "bodies": ["A"], "combine": true}),
        ] {
            let steps = [block.clone(), step.clone()];
            let bodies = [body("a", true), body("b", true)];
            let mut model = json!({"bodies": bodies});
            // Both pieces are the source's two bodies.
            assert_eq!(end_with_states(&model, &steps).short, None, "{step}");
            let state = |ids: &[&str]| {
                let members: Vec<Value> = ids
                    .iter()
                    .map(|id| json!({"kind": "body", "id": id}))
                    .collect();
                json!({"output_of": "S", "members": members})
            };
            model["feature_result_topologies"] = json!([state(&["a", "b"])]);
            assert_eq!(end_with_states(&model, &steps).short, None, "{step}");
            // The source shows that this step left one body.
            model["feature_result_topologies"] = json!([state(&["a"])]);
            assert_eq!(
                end_with_states(&model, &steps).short.as_deref(),
                Some("the source ends with 2 bodies, but the rebuilt steps end with 1"),
                "{step}"
            );
            model["feature_result_topologies"] = json!([state(&["a"]), state(&["a"])]);
            assert_eq!(end_with_states(&model, &steps).short, None, "{step}");
        }
        let model = json!({"bodies": [body("a", true), body("b", true)]});
        let parted = json!({"name": "S", "type": "combine", "operation": "cut", "target": "A",
            "tools": ["B"]});
        assert_eq!(
            end_with_states(&model, &[strips(), parted.clone()]).short,
            None
        );
    }

    #[test]
    fn copies_of_a_step_that_makes_a_body_are_bodies() {
        let mut model = json!({"bodies": [body("a", true), body("b", true), body("c", true)]});
        let block = json!({"name": "Block", "type": "extrude", "operation": "new_body",
            "body_names": ["A"]});
        for kind in ["pattern", "mirror"] {
            for seed in ["Block", "Not there"] {
                let copies = json!({"name": "S", "type": kind, "features": [seed]});
                let steps = [block.clone(), copies];
                model["feature_result_topologies"] = json!([]);
                assert_eq!(end_with_states(&model, &steps).short, None);
                model["feature_result_topologies"] =
                    json!([{"output_of": "S", "members": [{"kind": "body", "id": "a"}]}]);
                assert_eq!(end_with_states(&model, &steps).short, None);
            }
        }
    }

    #[test]
    fn a_body_the_stored_result_lists_counts_without_a_name() {
        let block = json!({"name": "Block", "type": "extrude", "operation": "new_body",
            "body_names": ["A"]});
        let join = json!({"name": "Join", "type": "extrude", "operation": "join"});
        let mut model = json!({"bodies": [body("a", false), body("b", true)]});
        model["feature_result_topologies"] = json!([{"output_of": "Block", "members": [
            {"kind": "body", "id": "a"}, {"kind": "body", "id": "gone"}]}]);
        assert_eq!(
            end_with_states(&model, std::slice::from_ref(&block)).short,
            None
        );
        assert_eq!(
            end_with_states(&model, &[block, join]).short.as_deref(),
            Some("the source ends with 2 bodies, but the rebuilt steps may end with only 1")
        );
    }
}
