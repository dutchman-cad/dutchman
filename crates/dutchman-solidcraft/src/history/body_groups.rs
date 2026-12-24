//! Bodies one step made together, which the source does not tell apart.
//!
//! An extrude or revolve can make several new bodies at once. The source states their ids, and
//! nothing states which of the solids has which id. A later Combine that takes all of them does
//! not have to know: it gives the same result for every order of their names. Where another step
//! picks one of them, [`super::made_together`] asks a SolidCraft replay, and a group whose bodies
//! it tells apart is dissolved.

use serde_json::Value;

use super::{extrude, operation, operation_kind, Context};

/// Bodies one step can make that are still told apart by later selections.
const MAX_GROUP: usize = 256;

/// The bodies of one step that no name is bound to yet.
#[derive(Clone)]
pub(super) struct Group {
    /// The CADIR id of the step that made them.
    step: String,
    /// (CADIR body id, the name one of the step's solids has).
    members: Vec<(String, String)>,
}

impl Group {
    pub(super) fn names(&self) -> impl Iterator<Item = &String> {
        self.members.iter().map(|(_, name)| name)
    }

    /// Whether these are the bodies of the step with the CADIR id `step`.
    pub(super) fn is_of(&self, step: &str) -> bool {
        self.step == step
    }

    /// The name held back for the body `id`.
    pub(super) fn name_of(&self, id: &str) -> Option<&String> {
        self.members
            .iter()
            .find(|(member, _)| member == id)
            .map(|(_, name)| name)
    }

    /// Whether no later step needs to know which body is which: until a Combine uses all of them
    /// up, every step that picks any of them is a Combine that takes them all.
    pub(super) fn needs_no_order(&self, ctx: &Context) -> bool {
        let ids: Vec<&str> = self.members.iter().map(|(id, _)| id.as_str()).collect();
        let picked = ids.iter().copied().collect();
        let ordinal = |row: &Value| row.get("ordinal").and_then(Value::as_u64);
        let own = ctx.row("features", &self.step).and_then(ordinal);
        let mut later: Vec<&Value> = ctx
            .arena("features")
            .iter()
            .filter(|row| {
                ordinal(row) > own && super::made_together::mentions(operation(row), &picked)
            })
            .collect();
        later.sort_by_key(|row| ordinal(row));
        for row in later {
            let combine = operation(row);
            if operation_kind(row) != Some("combine") || use_of(combine, &ids) != Use::Whole {
                return false;
            }
            if !keeps_tools(combine) {
                return true;
            }
        }
        true
    }
}

/// How a Combine uses the bodies of one group.
#[derive(Debug, PartialEq)]
enum Use {
    Untouched,
    /// All of them, in a way that no order of their names changes.
    Whole,
    Part,
    /// All of them, with one as the target of an operation that treats the target on its own.
    Target,
}

fn use_of(combine: &Value, members: &[&str]) -> Use {
    let ids = |side: &str| -> Vec<&str> {
        combine
            .pointer(&format!("/operands/{side}/value/bodies"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    };
    let (target, tools) = (ids("target"), ids("tools"));
    let used = members
        .iter()
        .filter(|id| target.contains(id) || tools.contains(id))
        .count();
    if used == 0 {
        return Use::Untouched;
    }
    if used < members.len() {
        return Use::Part;
    }
    let union = combine.get("op").and_then(Value::as_str) == Some("join") && !keeps_tools(combine);
    if members.iter().any(|id| target.contains(id)) && !union {
        return Use::Target;
    }
    Use::Whole
}

fn keeps_tools(combine: &Value) -> bool {
    combine.get("keep_tools").and_then(Value::as_bool) == Some(true)
}

/// Whether a Combine after `feature` takes all of `bodies` together.
fn taken_later(feature: &Value, bodies: &[&str], ctx: &Context) -> bool {
    let Some(own) = feature.get("ordinal").and_then(Value::as_u64) else {
        return false;
    };
    ctx.arena("features").iter().any(|row| {
        row.get("ordinal")
            .and_then(Value::as_u64)
            .is_some_and(|ordinal| ordinal > own)
            && operation_kind(row) == Some("combine")
            && use_of(operation(row), bodies) == Use::Whole
    })
}

/// Names for the several new bodies of an extrude or revolve, held back from every selection
/// until a Combine takes them all. `None`, which leaves them unnamed, when no later step does.
pub(super) fn form(feature: &Value, bodies: &[&str], ctx: &mut Context) -> Option<Vec<String>> {
    let step = feature.get("id").and_then(Value::as_str)?;
    if !matches!(operation_kind(feature), Some("extrude" | "revolve"))
        || !(2..=MAX_GROUP).contains(&bodies.len())
        || !taken_later(feature, bodies, ctx)
    {
        return None;
    }
    let mut members: Vec<(String, String)> = Vec::with_capacity(bodies.len());
    for &id in bodies {
        let kept = ctx.row("bodies", id);
        let free = |name: &str| {
            !ctx.body_name_taken(name) && !members.iter().any(|(_, given)| given == name)
        };
        let name = kept
            .and_then(|row| row.get("name"))
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty() && free(name))
            .map(str::to_owned)
            .or_else(|| {
                (1..)
                    .map(|next| format!("Body {next}"))
                    .find(|candidate| free(candidate))
            })?;
        if let Some(look) = kept
            .and_then(|row| row.get("color"))
            .and_then(extrude::look)
        {
            ctx.looks.insert(name.clone(), look);
        }
        members.push((id.to_owned(), name));
    }
    let names = members.iter().map(|(_, name)| name.clone()).collect();
    ctx.body_groups.push(Group {
        step: step.to_owned(),
        members,
    });
    Some(names)
}

/// Binds the names of every group `combine` takes whole, so that its operands resolve. A
/// Combine that takes a group in part, or singles one of its bodies out, is refused.
pub(super) fn release(combine: &Value, ctx: &mut Context) -> Result<(), String> {
    for group in std::mem::take(&mut ctx.body_groups) {
        let (used, count) = {
            let ids: Vec<&str> = group.members.iter().map(|(id, _)| id.as_str()).collect();
            (use_of(combine, &ids), ids.len())
        };
        let by = ctx
            .feature_names
            .get(&group.step)
            .map_or("an earlier step", String::as_str)
            .to_owned();
        match used {
            Use::Untouched => ctx.body_groups.push(group),
            Use::Part => {
                return Err(format!(
                    "it selects some of the {count} bodies {by} made together, and the source does not say which is which, nor did a SolidCraft replay show it"
                ))
            }
            Use::Target => {
                return Err(format!(
                    "its target is one of the {count} bodies {by} made together, and the source does not say which is which, nor did a SolidCraft replay show it"
                ))
            }
            Use::Whole => {
                for (id, name) in group.members {
                    if ctx.row("bodies", &id).is_some() {
                        ctx.named_bodies.push((id.clone(), name.clone()));
                    }
                    ctx.generated_bodies.push(((group.step.clone(), id), name));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use serde_json::json;

    fn operand(state: &str, bodies: &[&str]) -> Value {
        json!({"kind": "historical", "value": {"state": state, "bodies": bodies}})
    }

    fn definition(op: &str, keep: bool, target: &str, tools: &[&str]) -> Value {
        json!({"operands": {"target": operand("s", &[target]), "tools": operand("s", tools)},
            "op": op, "keep_tools": keep})
    }

    /// An extrude making one body, one making the bodies `a`, `b` and `c` at once, and a Combine
    /// of `combine`. The final model keeps `a`.
    fn model(combine: Value) -> Value {
        let step = |id: &str, ordinal: u64, kind: &str, value: Value| {
            json!({"id": id, "ordinal": ordinal, "name": id,
                "definition": {"kind": "operation", "value": {"kind": kind, "value": value}}})
        };
        let result = |by: &str, bodies: &[&str]| {
            let members: Vec<Value> = bodies
                .iter()
                .map(|id| json!({"kind": "body", "id": id}))
                .collect();
            json!({"id": format!("r:{by}"), "output_of": by, "members": members})
        };
        json!({
            "features": [step("one", 1, "extrude", json!({})),
                step("many", 2, "extrude", json!({})), step("mix", 3, "combine", combine)],
            "bodies": [{"id": "a", "name": "Lid"}],
            "feature_result_topologies": [result("one", &["o"]),
                result("many", &["a", "b", "c"])],
            "feature_input_topologies": [
                {"id": "s", "input_of": "mix", "bodies": ["o", "a", "b", "c"]}]})
    }

    /// The history up to the Combine, and the names of the second extrude's bodies.
    fn made(model: &Value) -> (Context<'_>, Option<Vec<String>>) {
        let mut ctx = Context::testing(model);
        ctx.target_version = crate::SolidCraftVersion::V0_69_0;
        let mut names = None;
        for id in ["one", "many"] {
            ctx.feature_names.insert(id.into(), id.into());
            names = extrude::body_names(
                &model["features"][usize::from(id == "many")],
                &mut ctx,
                "new_body",
            );
        }
        (ctx, names)
    }

    fn combine(model: &Value, ctx: &mut Context) -> Result<Value, String> {
        let definition = &model["features"][2]["definition"]["value"]["value"];
        super::super::modify::combine(&json!({"id": "mix", "ordinal": 3}), definition, ctx)
    }

    #[test]
    fn a_join_of_every_body_of_one_step_needs_no_order_of_their_names() {
        let model = model(definition("join", false, "b", &["a", "o", "c"]));
        let (mut ctx, names) = made(&model);
        assert_eq!(names.unwrap(), ["Lid", "Body 2", "Body 3"]);
        // Until the Combine, no name is bound and no later step can take one.
        assert!(ctx.unnamed() && !ctx.unnamed_bodies);
        assert!(ctx.body_name_taken("Body 3"));
        let out = combine(&model, &mut ctx).unwrap();
        assert_eq!(out["target"], "Body 2");
        assert_eq!(out["tools"], json!(["Lid", "Body 1", "Body 3"]));
        assert!(!ctx.unnamed());
        let left: Vec<&str> = ctx
            .generated_bodies
            .iter()
            .map(|(_, name)| name.as_str())
            .collect();
        assert_eq!(left, ["Body 2"]);
    }

    #[test]
    fn a_cut_with_every_body_of_one_step_as_tools_needs_no_order_either() {
        for keep in [false, true] {
            let model = model(definition("cut", keep, "o", &["a", "b", "c"]));
            let (mut ctx, _) = made(&model);
            let out = combine(&model, &mut ctx).unwrap();
            assert_eq!(out["tools"], json!(["Lid", "Body 2", "Body 3"]));
            // Kept tools are as hard to tell apart as before.
            assert_eq!(ctx.unnamed(), keep);
            assert!(ctx.named_bodies.is_empty());
        }
    }

    #[test]
    fn bodies_no_later_combine_takes_together_stay_unnamed() {
        for definition in [
            definition("join", false, "o", &["a", "b"]),
            definition("cut", false, "a", &["b", "c"]),
            definition("join", true, "a", &["b", "c"]),
        ] {
            let model = model(definition);
            let (mut ctx, names) = made(&model);
            assert_eq!(names, None);
            assert!(ctx.unnamed_bodies);
            let reason = combine(&model, &mut ctx).unwrap_err();
            assert!(
                reason.contains("it picks one of the 3 bodies many made together"),
                "{reason}"
            );
        }
    }

    #[test]
    fn a_combine_that_singles_a_body_of_a_group_out_is_refused() {
        let model = model(definition("join", false, "a", &["b", "c"]));
        for (definition, why) in [
            (
                definition("join", false, "o", &["a"]),
                "it selects some of the 3 bodies many",
            ),
            (
                definition("cut", false, "a", &["b", "c"]),
                "its target is one of the 3 bodies many",
            ),
        ] {
            let (mut ctx, _) = made(&model);
            let reason = release(&definition, &mut ctx).unwrap_err();
            assert!(reason.starts_with(why), "{reason}");
        }
        // A Combine of other bodies leaves the group as it is.
        let (mut ctx, _) = made(&model);
        release(&definition("join", false, "o", &["x"]), &mut ctx).unwrap();
        assert_eq!(ctx.body_groups.len(), 1);
    }
}
