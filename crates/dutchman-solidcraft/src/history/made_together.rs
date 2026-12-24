//! Bodies one step made together, told apart on SolidCraft's replay.
//!
//! A step can make several bodies at once. The source gives each an id, and SolidCraft names its
//! solids in an order of its own, so nothing the step states says which solid has which id. The
//! ids stay without a name ([`Group`]) until a later step picks one of the bodies. The source
//! stores the bodies that step starts from, so SolidCraft's replay just before it can show which
//! solid each of them is ([`super::face_profile::carried::solids`]). The names the first step
//! gives its solids are then put in the order that fits ([`settle`]), and every later step can
//! use them. If the replay does not show it, the history stops at the step that picks the body.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::face_profile::carried;
use super::{blend, extrude, operation, operation_kind, Context, History};

/// Most bodies one step may make together to be told apart.
const MAX_GROUP: usize = 64;

/// The bodies of one step that no name is bound to yet.
#[derive(Clone)]
pub(super) struct Group {
    /// The CADIR id of the step that made them.
    step: String,
    /// (CADIR body id, the name later steps are to call it by).
    members: Vec<(String, String)>,
}

impl Group {
    pub(super) fn names(&self) -> impl Iterator<Item = &String> {
        self.members.iter().map(|(_, name)| name)
    }
}

/// Names bound for the step being mapped, with the proofs that they are right.
#[derive(Clone)]
pub(super) struct Released {
    groups: Vec<Group>,
    proofs: Vec<blend::Pending>,
}

/// Whether `value` holds one of `ids` anywhere.
fn mentions(value: &Value, ids: &BTreeSet<&str>) -> bool {
    match value {
        Value::String(text) => ids.contains(text.as_str()),
        Value::Array(values) => values.iter().any(|value| mentions(value, ids)),
        Value::Object(fields) => fields.values().any(|value| mentions(value, ids)),
        _ => false,
    }
}

/// Names for the solids of a step that makes several bodies, when a later step picks one that
/// the step's outputs leave out. The ids get no name yet. `None` leaves the naming as it is.
pub(super) fn form(feature: &Value, ctx: &mut Context) -> Option<Vec<String>> {
    if !matches!(
        operation_kind(feature),
        Some("extrude" | "revolve" | "loft" | "sweep")
    ) || ctx.target_version < crate::SolidCraftVersion::V0_69_0
    {
        return None;
    }
    let step = feature.get("id").and_then(Value::as_str)?;
    let made = ctx.states()?.proven_new_bodies(step)?;
    let outputs: BTreeSet<&str> = feature
        .get("outputs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let left_out: BTreeSet<&str> = made
        .iter()
        .map(String::as_str)
        .filter(|id| !outputs.contains(id))
        .collect();
    let own = feature.get("ordinal").and_then(Value::as_u64)?;
    if !(2..=MAX_GROUP).contains(&made.len())
        || left_out.is_empty()
        || !ctx.arena("features").iter().any(|row| {
            row.get("ordinal")
                .and_then(Value::as_u64)
                .is_some_and(|ordinal| ordinal > own)
                && mentions(operation(row), &left_out)
        })
    {
        return None;
    }
    // A step can be mapped more than once before one mapping is kept.
    ctx.body_groups.retain(|group| group.step != step);
    let mut members: Vec<(String, String)> = Vec::with_capacity(made.len());
    for id in made {
        let free = |name: &str| {
            !ctx.body_name_taken(name) && !members.iter().any(|(_, given)| given == name)
        };
        let name = ctx
            .row("bodies", &id)
            .and_then(|row| row.get("name"))
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty() && free(name))
            .map(str::to_owned)
            .or_else(|| {
                (1..)
                    .map(|next| format!("Body {next}"))
                    .find(|candidate| free(candidate))
            })?;
        members.push((id, name));
    }
    let names = members.iter().map(|(_, name)| name.clone()).collect();
    ctx.body_groups.push(Group {
        step: step.to_owned(),
        members,
    });
    Some(names)
}

/// Binds the names of every group a body of which `feature` picks, before it is mapped. Its
/// proofs wait for [`queue`]: the names hold only with them.
pub(super) fn release(feature: &Value, ctx: &mut Context) {
    take_back(ctx);
    let definition = operation(feature);
    let picked = |group: &Group| {
        let ids = group.members.iter().map(|(id, _)| id.as_str()).collect();
        mentions(definition, &ids)
    };
    if !ctx.body_groups.iter().any(picked) {
        return;
    }
    let state = {
        let mut states = ctx.implicit_input_states(feature);
        match (states.next(), states.next()) {
            (Some(state), None) => state,
            _ => return,
        }
    };
    let state = ctx.whole(state);
    let held: BTreeSet<&str> = state
        .get("bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut released = Released {
        groups: Vec::new(),
        proofs: Vec::new(),
    };
    for group in std::mem::take(&mut ctx.body_groups) {
        let live: Vec<(String, String)> = group
            .members
            .iter()
            .filter(|(id, _)| held.contains(id.as_str()))
            .cloned()
            .collect();
        // An id that has a name already is no longer the body this step made.
        let known = live.iter().any(|(id, _)| {
            ctx.named_bodies.iter().any(|(other, _)| other == id)
                || ctx
                    .generated_bodies
                    .iter()
                    .any(|((_, other), _)| other == id)
        });
        let proof = (picked(&group) && !known)
            .then(|| carried::solids(&state, &live, group.names().cloned().collect()))
            .flatten();
        let Some(proof) = proof else {
            ctx.body_groups.push(group);
            continue;
        };
        for (id, name) in live {
            if let Some(row) = ctx.row("bodies", &id) {
                if let Some(look) = row.get("color").and_then(extrude::look) {
                    ctx.looks.insert(name.clone(), look);
                }
                ctx.named_bodies.push((id.clone(), name.clone()));
            }
            ctx.generated_bodies.push(((group.step.clone(), id), name));
        }
        released.groups.push(group);
        released.proofs.push(proof);
    }
    if !released.groups.is_empty() {
        ctx.released = Some(released);
    }
}

/// Unbinds the names of a step that was not written, so that no step uses them without proof.
fn take_back(ctx: &mut Context) {
    let Some(released) = ctx.released.take() else {
        return;
    };
    for group in released.groups {
        let own = |name: &String| group.names().any(|given| given == name);
        ctx.named_bodies.retain(|(_, name)| !own(name));
        ctx.generated_bodies.retain(|(_, name)| !own(name));
        ctx.body_groups.push(group);
    }
}

/// Queues the proofs of the names bound for a step, now that it is written. They run first, on
/// the bodies before `first`, the first feature the step is written as. `earlier` is the number
/// of proofs that were queued before the step.
pub(super) fn queue(
    ctx: &mut Context,
    earlier: usize,
    first: usize,
    outcome: usize,
    subject: &str,
) {
    let Some(released) = ctx.released.take() else {
        return;
    };
    for (index, mut proof) in released.proofs.into_iter().enumerate() {
        proof.feature = first;
        proof.outcome = outcome;
        subject.clone_into(&mut proof.subject);
        let at = earlier.saturating_add(index).min(ctx.blends.len());
        ctx.blends.insert(at, proof);
    }
}

/// Gives the names of the step whose solids are called `names` to the solids they belong to:
/// each pair of `found` holds the name a solid has and the name it is to have. The features
/// before `end` call the solids by the names they had until now, and `end` and later ones by
/// the bodies they are. Returns whether anything changed.
pub(super) fn settle(
    history: &mut History,
    end: usize,
    names: &[String],
    found: &[(String, String)],
) -> Result<bool, String> {
    const LOST: &str = "the step that made its body is not in the history before it";
    let earlier = history.features.get_mut(..end).ok_or(LOST)?;
    if maker(earlier, names).is_none() {
        return Err(LOST.to_owned());
    }
    let mut renamed: BTreeMap<&str, &str> = found
        .iter()
        .map(|(has, wanted)| (has.as_str(), wanted.as_str()))
        .collect();
    // The names of bodies that are gone by now go to the solids that are left.
    let mut free = names
        .iter()
        .map(String::as_str)
        .filter(|name| !found.iter().any(|(_, wanted)| wanted == name));
    for name in names {
        if !renamed.contains_key(name.as_str()) {
            renamed.insert(name, free.next().ok_or(LOST)?);
        }
    }
    if renamed.iter().all(|(has, wanted)| has == wanted) {
        return Ok(false);
    }
    super::rename_bodies_in(earlier, &|name| {
        renamed.get(name).map(|wanted| (*wanted).to_owned())
    });
    Ok(true)
}

/// The index of the feature that gives its solids exactly `names`.
fn maker(features: &[Value], names: &[String]) -> Option<usize> {
    features.iter().position(|feature| {
        feature
            .get("body_names")
            .and_then(Value::as_array)
            .is_some_and(|given| {
                given.len() == names.len()
                    && given
                        .iter()
                        .zip(names)
                        .all(|(given, name)| given.as_str() == Some(name))
            })
    })
}

/// Takes back the names of the step that calls its solids `names`, when nothing showed which is
/// which: a name of the source could be on the wrong solid. A feature that already works on one
/// of the solids needs a name for it, so then each source name gives way to a number.
pub(super) fn unname(features: &mut [Value], names: &[String]) {
    let Some(at) = maker(features, names) else {
        return;
    };
    let used =
        features
            .iter()
            .flat_map(super::order::references)
            .any(|reference| match reference {
                super::order::Reference::Body(name) => names.iter().any(|given| given == name),
                _ => false,
            });
    if !used {
        if let Some(fields) = features.get_mut(at).and_then(Value::as_object_mut) {
            fields.remove("body_names");
        }
        return;
    }
    let mut taken: BTreeSet<String> = features
        .iter()
        .filter_map(|feature| feature.get("body_names").and_then(Value::as_array))
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut renamed: BTreeMap<&str, String> = BTreeMap::new();
    for name in names.iter().filter(|name| !numbered(name)) {
        let free = (1..)
            .map(|next| format!("Body {next}"))
            .find(|candidate| !taken.contains(candidate));
        if let Some(free) = free {
            taken.insert(free.clone());
            renamed.insert(name, free);
        }
    }
    super::rename_bodies_in(features, &|name| renamed.get(name).cloned());
}

/// Whether `name` is one Dutchman gives a body the source leaves unnamed.
fn numbered(name: &str) -> bool {
    name.strip_prefix("Body ")
        .is_some_and(|number| number.parse::<u64>().is_ok())
}

/// [`unname`] for every group that no step was written for, at the end of the timeline.
pub(super) fn unname_rest(ctx: &mut Context, features: &mut [Value]) {
    take_back(ctx);
    for group in std::mem::take(&mut ctx.body_groups) {
        let names: Vec<String> = group.names().cloned().collect();
        unname(features, &names);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use crate::testing::{cube, design_feature, designed, native_operation};
    use serde_json::json;

    const LEFT: &str = "synthetic:left:body#0";
    const RIGHT: &str = "synthetic:right:body#0";
    const EXTRUDE: &str = "test:design:feature#1";
    const CUT: &str = "test:design:feature#2";

    /// A design whose first step makes two blocks, stored after it, and whose second step cuts.
    fn two_blocks() -> dutchman_core::Model {
        let mut source = designed(
            cube(),
            vec![
                design_feature(1, "Extrude", native_operation()),
                design_feature(2, "Cut", native_operation()),
            ],
            vec![],
            vec![],
        );
        let mut wire = dutchman_core::ir_wire::to_value(&source.ir).unwrap();
        let scope = wire["design"]["scopes"][0]["definition"].clone();
        let block = cadmpeg_ir::examples::unit_cube().unwrap();
        let block = serde_json::to_value(&block.geometry).unwrap().to_string();
        let at = |name: &str, x: f64| -> Value {
            let own = format!("synthetic:{name}:");
            let mut records: Value =
                serde_json::from_str(&block.replace("synthetic:cube:", &own)).unwrap();
            records["bodies"][0]["transform"] = json!([
                [1.0, 0.0, 0.0, x],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0]
            ]);
            records
        };
        let mut records = at("left", -50.0);
        for (arena, rows) in at("right", 50.0).as_object().unwrap() {
            if let (Some(all), Some(rows)) = (records[arena].as_array_mut(), rows.as_array()) {
                all.extend(rows.clone());
            }
        }
        wire["design"]["evaluations"] = json!([{
            "id": "test:design:evaluation#1", "scope": scope, "status": "current",
            "of": {"kind": "state", "value": {"kind": "after",
                "value": {"kind": "feature", "value": EXTRUDE}}},
            "content": {"base": {"kind": "empty"}, "delta": {"records": records, "removed": [],
                "names": [], "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}
        }]);
        *source.ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
        source
    }

    /// The history rows of [`two_blocks`]; the cut picks `target` from its input state.
    fn rows(source: &dutchman_core::Model, target: &str) -> Value {
        let states = dutchman_core::design_history::states::StateIndex::new(&source.ir);
        let input = states.input_topology(CUT).unwrap();
        let targets = json!({"kind": "historical",
            "value": {"state": input["id"], "bodies": [target]}});
        let row = |id: &str, ordinal: u64, definition: Value| {
            json!({"id": id, "ordinal": ordinal, "outputs": [], "definition": {
                "kind": "operation", "value": {"kind": "extrude", "value": definition}}})
        };
        json!({"features": [row(EXTRUDE, 0, json!({})),
                row(CUT, 1, json!({"op": "cut", "targets": targets}))],
            "bodies": [], "feature_input_topologies": [input]})
    }

    fn context<'a>(source: &'a dutchman_core::Model, model: &'a Value) -> Context<'a> {
        let mut ctx = Context::testing(model);
        ctx.set_source(source);
        ctx.target_version = crate::SolidCraftVersion::V0_69_0;
        ctx
    }

    fn picked(model: &Value, ctx: &Context) -> Result<Vec<String>, String> {
        let cut = &model["features"][1];
        super::super::modify::body_names(cut, &operation(cut)["targets"], ctx)
    }

    #[test]
    fn a_step_that_picks_a_body_made_together_gets_its_name_with_a_proof() {
        let source = two_blocks();
        for (target, name) in [(LEFT, "Body 1"), (RIGHT, "Body 2")] {
            let model = rows(&source, target);
            let mut ctx = context(&source, &model);
            let made = extrude::body_names(&model["features"][0], &mut ctx, "new_body");
            assert_eq!(made.unwrap(), ["Body 1", "Body 2"]);
            // No step can use the names yet, and none can take them.
            assert!(ctx.unnamed() && ctx.body_name_taken("Body 2"));
            assert!(picked(&model, &ctx).is_err());
            release(&model["features"][1], &mut ctx);
            assert_eq!(picked(&model, &ctx).unwrap(), [name]);
            assert!(!ctx.unnamed());
            queue(&mut ctx, 0, 3, 1, "the cut");
            let [proof] = ctx.blends.as_slice() else {
                panic!("{} proofs", ctx.blends.len());
            };
            assert_eq!((proof.feature, proof.outcome), (3, 1));
        }
    }

    #[test]
    fn a_step_that_is_not_written_leaves_the_bodies_without_names() {
        let source = two_blocks();
        let model = rows(&source, LEFT);
        let mut ctx = context(&source, &model);
        let names = extrude::body_names(&model["features"][0], &mut ctx, "new_body").unwrap();
        release(&model["features"][1], &mut ctx);
        // The cut was refused: the next step finds the bodies as they were before it.
        release(&json!({"id": "next"}), &mut ctx);
        assert!(ctx.unnamed() && ctx.generated_bodies.is_empty() && ctx.blends.is_empty());
        assert!(picked(&model, &ctx).is_err());
        // At the end the extrude loses the names nothing used.
        let mut features = vec![json!({"type": "extrude", "body_names": names})];
        unname_rest(&mut ctx, &mut features);
        assert!(features[0].get("body_names").is_none());
        assert!(ctx.body_groups.is_empty());
    }

    #[test]
    fn solids_a_kept_feature_works_on_lose_only_the_names_of_the_source() {
        let names = ["Lid", "Body 2"].map(str::to_owned);
        let mut features = vec![
            json!({"id": 1, "type": "extrude", "body_names": ["Body 1"]}),
            json!({"id": 2, "type": "extrude", "body_names": names}),
            json!({"id": 3, "type": "fillet", "body": "Lid"}),
        ];
        unname(&mut features, &names);
        assert_eq!(features[1]["body_names"], json!(["Body 3", "Body 2"]));
        assert_eq!(features[2]["body"], "Body 3");
    }

    #[test]
    fn bodies_no_later_step_picks_stay_as_they_were() {
        let source = two_blocks();
        let model = rows(&source, "another body");
        let mut ctx = context(&source, &model);
        assert_eq!(
            extrude::body_names(&model["features"][0], &mut ctx, "new_body"),
            None
        );
        assert!(ctx.unnamed_bodies && ctx.body_groups.is_empty());
    }

    #[test]
    fn a_name_of_a_body_that_is_gone_goes_to_a_solid_that_is_left() {
        let names = ["A", "B", "C"].map(str::to_owned);
        let mut history = History {
            features: vec![
                json!({"id": 1, "body_names": names}),
                json!({"id": 2, "bodies": ["C"]}),
                json!({"id": 3, "bodies": ["A"]}),
            ],
            ..History::default()
        };
        // Body `A` is the solid called `B` so far, and `B` the one called `A`.
        let found = [("B", "A"), ("A", "B")].map(|(has, is)| (has.to_owned(), is.to_owned()));
        assert_eq!(settle(&mut history, 2, &names, &found), Ok(true));
        assert_eq!(history.features[0]["body_names"], json!(["B", "A", "C"]));
        assert_eq!(history.features[1]["bodies"], json!(["C"]));
        assert_eq!(history.features[2]["bodies"], json!(["A"]));
        // Only `A` is left, and it is the solid called `C`.
        let names = ["B", "A", "C"].map(str::to_owned);
        let found = [("C".to_owned(), "A".to_owned())];
        assert_eq!(settle(&mut history, 2, &names, &found), Ok(true));
        assert_eq!(history.features[0]["body_names"], json!(["B", "C", "A"]));
        assert!(settle(&mut history, 0, &names, &[]).is_err());
    }
}
