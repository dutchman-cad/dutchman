//! Bodies one step made together, which the source does not tell apart.
//!
//! An extrude or revolve can make several new bodies at once. The source states their ids, and
//! nothing states which of the solids has which id. A later Combine that takes all of them and
//! keeps none does not have to know: it gives the same result for every order of their names.
//! A history without that Combine would leave the names on solids picked at random, so it takes
//! them back ([`History::unname_body_groups`]).

use dutchman_core::{Report, Severity};
use serde_json::{json, Value};

use super::{extrude, operation, operation_kind, Context, History};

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
}

/// The names a history gives the bodies of one group, and the Combine that makes their order
/// not matter.
#[derive(Clone, Debug)]
pub(crate) struct GroupNames {
    names: Vec<String>,
    /// The source states a name or a color for one of the bodies.
    stated: bool,
    /// The SolidCraft id of the Combine that takes them all.
    combine: Option<u64>,
}

/// The bodies a Combine selects, as (target, tools).
fn operands(combine: &Value) -> (Vec<&str>, Vec<&str>) {
    let ids = |side: &str| -> Vec<&str> {
        combine
            .pointer(&format!("/operands/{side}/value/bodies"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    };
    (ids("target"), ids("tools"))
}

fn touches(combine: &Value, members: &[&str]) -> bool {
    let (target, tools) = operands(combine);
    members
        .iter()
        .any(|id| target.contains(id) || tools.contains(id))
}

/// Whether `combine` takes all of `members`, keeps none of its tools, and treats them alike:
/// they are all tools, or all part of one union.
fn consumes(combine: &Value, members: &[&str]) -> bool {
    let (target, tools) = operands(combine);
    let keeps_tools = combine.get("keep_tools").and_then(Value::as_bool) == Some(true);
    let union = combine.get("op").and_then(Value::as_str) == Some("join");
    !keeps_tools
        && members
            .iter()
            .all(|id| tools.contains(id) || (union && target.contains(id)))
}

/// Whether the first Combine after `feature` to select any of `bodies` consumes them all. One
/// that is suppressed, or past the rollback bar, does not run and does not count.
fn taken_later(feature: &Value, bodies: &[&str], ctx: &Context) -> bool {
    let ordinal = |row: &Value| row.get("ordinal").and_then(Value::as_u64);
    let Some(own) = ordinal(feature) else {
        return false;
    };
    ctx.arena("features")
        .iter()
        .filter(|row| {
            ordinal(row).is_some_and(|at| at > own && ctx.rolled_back.is_none_or(|bar| at < bar))
                && row.get("suppressed").and_then(Value::as_bool) != Some(true)
                && operation_kind(row) == Some("combine")
                && touches(operation(row), bodies)
        })
        .min_by_key(|row| ordinal(row))
        .is_some_and(|row| consumes(operation(row), bodies))
}

/// Names for the several new bodies of an extrude or revolve, held back from every selection
/// until a Combine consumes them all. `None`, which leaves them unnamed, when no later step does.
pub(super) fn form(feature: &Value, bodies: &[&str], ctx: &mut Context) -> Option<Vec<String>> {
    let step = feature.get("id").and_then(Value::as_str)?;
    if !matches!(operation_kind(feature), Some("extrude" | "revolve"))
        || !(2..=MAX_GROUP).contains(&bodies.len())
        || !taken_later(feature, bodies, ctx)
    {
        return None;
    }
    let mut members: Vec<(String, String)> = Vec::with_capacity(bodies.len());
    let mut stated = false;
    for &id in bodies {
        let kept = ctx.row("bodies", id);
        let free = |name: &str| {
            !ctx.body_name_taken(name) && !members.iter().any(|(_, given)| given == name)
        };
        let source_name = kept
            .and_then(|row| row.get("name"))
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty());
        stated |= source_name.is_some();
        let name = source_name
            .filter(|name| free(name))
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
            stated = true;
        }
        members.push((id.to_owned(), name));
    }
    let names: Vec<String> = members.iter().map(|(_, name)| name.clone()).collect();
    ctx.group_names.push(GroupNames {
        names: names.clone(),
        stated,
        combine: None,
    });
    ctx.body_groups.push(Group {
        step: step.to_owned(),
        members,
    });
    Some(names)
}

/// Binds the names of every group `combine` consumes, so that its operands resolve, and gives
/// back the names of those groups. Any other group stays held back.
pub(super) fn release(combine: &Value, ctx: &mut Context) -> Vec<Vec<String>> {
    let mut released = Vec::new();
    for group in std::mem::take(&mut ctx.body_groups) {
        let consumed = {
            let ids: Vec<&str> = group.members.iter().map(|(id, _)| id.as_str()).collect();
            consumes(combine, &ids)
        };
        if !consumed {
            ctx.body_groups.push(group);
            continue;
        }
        released.push(group.names().cloned().collect());
        for (id, name) in group.members {
            if ctx.row("bodies", &id).is_some() {
                ctx.named_bodies.push((id.clone(), name.clone()));
            }
            ctx.generated_bodies.push(((group.step.clone(), id), name));
        }
    }
    released
}

/// Records that the SolidCraft Combine `id` consumes the groups named `released`.
pub(super) fn consumed_by(released: &[Vec<String>], id: Option<u64>, ctx: &mut Context) {
    for group in &mut ctx.group_names {
        if released.contains(&group.names) {
            group.combine = id;
        }
    }
}

impl History {
    /// Takes back the names and colors of each group whose Combine the history does not hold: it
    /// failed, or the history stops before it. `report` gets a loss when the source states any of
    /// what is taken back.
    pub(super) fn unname_body_groups(&mut self, report: &mut Report) {
        let mut stated = false;
        for group in std::mem::take(&mut self.group_names) {
            let combined = self.features.iter().any(|feature| {
                feature.get("id").and_then(Value::as_u64) == group.combine
                    && feature.get("type").and_then(Value::as_str) == Some("combine")
            });
            if combined {
                self.group_names.push(group);
                continue;
            }
            let names = json!(group.names);
            let Some(maker) = self
                .features
                .iter_mut()
                .filter_map(Value::as_object_mut)
                .find(|feature| feature.get("body_names") == Some(&names))
            else {
                continue;
            };
            maker.remove("body_names");
            let of_group = |name: &str| group.names.iter().any(|given| given == name);
            self.looks.retain(|name, _| !of_group(name));
            self.hidden_bodies.retain(|name| !of_group(name));
            self.face_looks.retain(|face| {
                !face
                    .get("body")
                    .and_then(Value::as_str)
                    .is_some_and(of_group)
            });
            stated |= group.stated;
        }
        if stated {
            report.push_coded(
                Severity::Degraded,
                "history",
                "history/shared-body-names-left-out",
                "Bodies one step made together keep no source names or colors in the editable history: the source does not say which is which, and the history does not hold the Combine that takes them all",
            );
        }
    }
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

    /// An extrude making one body, one making the bodies `a`, `b`, and `c` at once, and a Combine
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
        assert_eq!(ctx.group_names[0].combine, out["id"].as_u64());
        let left: Vec<&str> = ctx
            .generated_bodies
            .iter()
            .map(|(_, name)| name.as_str())
            .collect();
        assert_eq!(left, ["Body 2"]);
    }

    #[test]
    fn a_combine_that_consumes_every_body_of_one_step_as_tools_needs_no_order_either() {
        for op in ["cut", "join", "intersect"] {
            let model = model(definition(op, false, "o", &["a", "b", "c"]));
            let (mut ctx, _) = made(&model);
            let out = combine(&model, &mut ctx).unwrap();
            assert_eq!(out["tools"], json!(["Lid", "Body 2", "Body 3"]));
            assert!(!ctx.unnamed());
            assert!(ctx.named_bodies.is_empty());
        }
    }

    /// Asserts that the bodies `a`, `b`, and `c` of `model` get no name, and that picking them
    /// is refused with their maker.
    fn stays_unnamed(model: &Value) {
        let (mut ctx, names) = made(model);
        assert_eq!(names, None);
        assert!(ctx.unnamed_bodies && ctx.body_groups.is_empty() && ctx.group_names.is_empty());
        let reason = combine(model, &mut ctx).unwrap_err();
        assert!(
            reason.contains("it picks one of the 3 bodies many made together"),
            "{reason}"
        );
    }

    #[test]
    fn bodies_no_combine_consumes_together_stay_unnamed() {
        for definition in [
            definition("join", false, "o", &["a", "b"]),
            definition("cut", false, "a", &["b", "c"]),
            definition("intersect", false, "a", &["b", "c"]),
            // Kept tools survive as bodies of their own, so their names would matter.
            definition("cut", true, "o", &["a", "b", "c"]),
            definition("join", true, "a", &["b", "c"]),
        ] {
            stays_unnamed(&model(definition));
        }
    }

    #[test]
    fn only_the_first_combine_that_selects_a_body_of_the_group_can_name_it() {
        for first in [
            definition("cut", true, "o", &["a", "b", "c"]),
            definition("join", false, "o", &["a"]),
        ] {
            let mut model = model(first);
            let mut later = model["features"][2].clone();
            later["id"] = json!("later");
            later["ordinal"] = json!(4);
            later["definition"]["value"]["value"] =
                definition("join", false, "o", &["a", "b", "c"]);
            model["features"].as_array_mut().unwrap().push(later);
            let (_, names) = made(&model);
            assert_eq!(names, None);
        }
    }

    #[test]
    fn a_combine_that_does_not_run_names_nothing() {
        let whole = definition("join", false, "o", &["a", "b", "c"]);
        let mut suppressed = model(whole.clone());
        suppressed["features"][2]["suppressed"] = json!(true);
        assert_eq!(made(&suppressed).1, None);

        let model = model(whole);
        let mut ctx = Context::testing(&model);
        ctx.rolled_back = Some(3);
        ctx.feature_names.insert("many".into(), "many".into());
        assert_eq!(
            extrude::body_names(&model["features"][1], &mut ctx, "new_body"),
            None
        );
    }

    #[test]
    fn a_revolve_names_its_bodies_around_names_already_taken() {
        let mut model = model(definition("join", false, "o", &["a", "b", "c"]));
        model["features"][1]["definition"]["value"]["kind"] = json!("revolve");
        let mut ctx = Context::testing(&model);
        ctx.named_bodies.push(("o".into(), "Lid".into()));
        let names = extrude::body_names(&model["features"][1], &mut ctx, "new_body");
        assert_eq!(names.unwrap(), ["Body 1", "Body 2", "Body 3"]);
    }

    #[test]
    fn a_failed_combine_leaves_the_group_held_back() {
        let model = model(definition("join", false, "o", &["a", "b", "c"]));
        let (mut ctx, _) = made(&model);
        let mut broken = model["features"][2]["definition"]["value"]["value"].clone();
        broken["op"] = json!("new_body");
        let source = json!({"id": "mix", "ordinal": 3});
        assert!(super::super::modify::combine(&source, &broken, &mut ctx).is_err());
        assert!(ctx.unnamed() && ctx.generated_bodies.len() == 1 && ctx.named_bodies.is_empty());
        assert_eq!(ctx.group_names[0].combine, None);
    }

    /// The names of the second extrude of [`model`], whose kept body is colored and hidden, as
    /// a history holding `features` carries them.
    fn history(features: Vec<Value>, stated: bool) -> History {
        let look = json!({"name": "#ff0000"});
        History {
            features,
            group_names: vec![GroupNames {
                names: vec!["Lid".into(), "Body 2".into()],
                stated,
                combine: Some(7),
            }],
            looks: [("Lid".to_owned(), look.clone()), ("Other".to_owned(), look)].into(),
            hidden_bodies: vec!["Lid".into(), "Other".into()],
            face_looks: vec![json!({"body": "Body 2"}), json!({"body": "Other"})],
            ..History::default()
        }
    }

    #[test]
    fn a_history_without_the_combine_takes_the_names_and_colors_back() {
        let maker = json!({"id": 3, "type": "extrude", "body_names": ["Lid", "Body 2"]});
        for stated in [true, false] {
            let mut cut = history(vec![maker.clone()], stated);
            let mut report = Report::default();
            cut.unname_body_groups(&mut report);
            assert_eq!(report.losses().len(), usize::from(stated));
            assert_eq!(cut.features[0].get("body_names"), None);
            assert_eq!(cut.looks.keys().collect::<Vec<_>>(), ["Other"]);
            assert_eq!(cut.hidden_bodies, ["Other"]);
            assert_eq!(cut.face_looks, [json!({"body": "Other"})]);
        }
        let combined = json!({"id": 7, "type": "combine"});
        let mut whole = history(vec![maker.clone(), combined], true);
        let mut report = Report::default();
        whole.unname_body_groups(&mut report);
        assert!(report.losses().is_empty());
        assert_eq!(whole.features[0], maker);
        assert_eq!(whole.looks.len(), 2);
        // A later cut of that history still takes them back.
        whole.features.pop();
        whole.unname_body_groups(&mut report);
        assert_eq!(report.losses().len(), 1);
    }

    #[test]
    fn a_body_a_step_only_changed_or_that_has_a_name_is_not_one_of_those_it_made_together() {
        let mut model = model(definition("join", false, "o", &["a", "b"]));
        model["feature_input_topologies"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "before", "input_of": "many", "bodies": ["c"]}));
        let selection = operand("s", &["a"]);
        let source = json!({"id": "mix", "ordinal": 3});
        let (mut ctx, _) = made(&model);
        let which = super::super::modify::made_together(&source, &selection, &ctx).unwrap();
        assert!(which.contains("one of the 2 bodies many"), "{which}");
        ctx.named_bodies.push(("a".into(), "Block".into()));
        assert_eq!(
            super::super::modify::made_together(&source, &selection, &ctx),
            None
        );
    }
}
