//! The one body a Boolean changes, where its source leaves the target list unread and only the
//! stored state before the step says which body it is.
//!
//! The projection names that body as the step's `proven_target`. While the history holds one body,
//! the Boolean is written without a list, which changes that body. While it holds more, the body
//! becomes the step's target list, which each mapper resolves and writes as it does any other. A
//! Boolean without a list would change every body, so a body that can't be named refuses the step.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use super::{
    base, end_bodies, extrude, modify, operation, operation_kind, targets, Context, Joins,
};

const FIELD: &str = "proven_target";

/// What a stored state lists beside its bodies when it leaves some of them out.
const LEFT_OUT: &str = "dutchman:omitted-state-bodies";

const UNNAMED: &str = "it changes one body, as the state stored before it shows, but the rebuilt \
    design holds more than one body at this step and we can't tell which of them it is, so this \
    is not supported yet";

/// `feature` with the target its mapper is to write, or `None` when it carries no proven one.
/// `preceding` holds the steps written so far.
pub(super) fn settle(
    feature: &Value,
    ctx: &Context,
    preceding: &[Value],
) -> Result<Option<Value>, String> {
    let definition = operation(feature);
    let Some(body) = definition.get(FIELD).and_then(Value::as_str) else {
        return Ok(None);
    };
    // A join with no body before it makes the first body, so there is nothing to choose from.
    let first = !ctx.builds
        && ["/op", "/shape/op", "/result/operation"]
            .iter()
            .find_map(|at| definition.pointer(at))
            .and_then(Value::as_str)
            == Some("join");
    let list = if first || one_live_body(feature, body, ctx, preceding) {
        None
    } else if !ctx.unnamed() && preceding.iter().any(leaves_a_body_unnamed) {
        // The one named body isn't the only one here, so it can't stand for the stored one
        // without a proof of its own.
        let mut known = ctx.clone();
        known.unnamed_bodies = true;
        Some(target_list(feature, body, &known)?)
    } else {
        Some(target_list(feature, body, ctx)?)
    };
    Ok(Some(with_list(feature, list.as_ref())))
}

/// `feature` with `list` in place of the proven target, in each of its sweeps.
fn with_list(feature: &Value, list: Option<&Value>) -> Value {
    let mut settled = feature.clone();
    let at = match feature.pointer("/definition/kind").and_then(Value::as_str) {
        Some("post_process") => "/definition/value/operation/value",
        _ => "/definition/value/value",
    };
    let replace = |fields: &mut Map<String, Value>| {
        if let (Some(_), Some(list)) = (fields.remove(FIELD), list) {
            fields.insert("targets".to_owned(), list.clone());
        }
    };
    if let Some(fields) = settled.pointer_mut(at).and_then(Value::as_object_mut) {
        for sweep in fields
            .get_mut("additional_sweeps")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(fields) = sweep.get_mut("value").and_then(Value::as_object_mut) {
                replace(fields);
            }
        }
        replace(fields);
    }
    settled
}

/// The target list that names `body` alone, in the form that resolves to one written body.
fn target_list(feature: &Value, body: &str, ctx: &Context) -> Result<Value, String> {
    let mut states = ctx.implicit_input_states(feature);
    let state = states.next().filter(|_| states.next().is_none());
    let held = state
        .and_then(|state| state.get("bodies"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let listed = json!({"kind": "historical", "value": {
        "state": state.and_then(|state| state.get("id")), "bodies": [body]}});
    let refused = || match modify::made_together(feature, &listed, ctx) {
        Some(which) => format!("{UNNAMED}: {which}"),
        None => UNNAMED.to_owned(),
    };
    // A join onto a pattern's copy could be written without its list.
    if modify::picks_a_pattern_copy(feature, &listed, ctx) {
        return Err(refused());
    }
    let lists_from = if operation_kind(feature) == Some("sweep") {
        crate::SolidCraftVersion::V0_60_0
    } else {
        crate::SolidCraftVersion::V0_69_0
    };
    if ctx.target_version < lists_from {
        // The mapper says which version a target list needs.
        return Ok(listed);
    }
    let one = |list: &Value| {
        targets::names(feature, list, ctx)
            .ok()
            .filter(|names| names.len() == 1)
    };
    if one(&listed).is_some() {
        return Ok(listed);
    }
    // What a state of several bodies is matched by: the history slot, or the step that made it.
    if let Some([(Some(id), _)]) = modify::slot_bodies(feature, held, &listed, ctx).as_deref() {
        let list = json!({"kind": "bodies", "value": [id]});
        if one(&list).is_some() {
            return Ok(list);
        }
    }
    let made = modify::made_bodies(feature, held, &listed, ctx);
    if let Some([(_, name)]) = made.as_deref() {
        let step = ctx
            .generated_bodies
            .iter()
            .find(|((_, local), _)| local == body)
            .map(|((step, _), _)| step.as_str())
            .or_else(|| modify::maker(feature, body, ctx));
        let list = json!({"kind": "generated", "value": {
            "bodies": [{"feature": step, "local_id": body}]}});
        if one(&list).is_some_and(|names| names.first() == Some(name)) {
            return Ok(list);
        }
    }
    Err(refused())
}

/// Whether the history holds only one body that the step can change, or none.
///
/// A body that an earlier step parted counts once, because its pieces have one name here. The
/// state before the step can't show the other piece: it is the state after the step before, and
/// one that lists two bodies proves no target. The comparison of the replay, body by body, finds
/// a step that changed both pieces.
fn one_live_body(feature: &Value, body: &str, ctx: &Context, preceding: &[Value]) -> bool {
    let named = named_bodies(feature, body, ctx);
    if !ctx.unnamed() && !preceding.iter().any(leaves_a_body_unnamed) {
        return named <= 1;
    }
    named == 0
        && ctx.untold_steps.is_empty()
        && ctx.body_groups.is_empty()
        && one_unnamed_body(preceding)
}

/// Whether a written step made a body of its own and doesn't say its name. The mapping state
/// doesn't note that for a contour flange, or for an import whose shapes can't be told apart.
fn leaves_a_body_unnamed(row: &Value) -> bool {
    row.get("body_names").is_none()
        && matches!(
            row.get("type").and_then(Value::as_str),
            Some("sheet_base" | "sheet_contour" | "import")
        )
}

/// How many bodies the names given so far stand for. Bodies that an earlier step made one of
/// count once, although each keeps its name here. A Boolean of solids leaves sheets alone.
fn named_bodies(feature: &Value, body: &str, ctx: &Context) -> usize {
    let mut by_name: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let named = ctx
        .named_bodies
        .iter()
        .map(|(id, name)| (id.as_str(), name.as_str()));
    let generated = ctx
        .generated_bodies
        .iter()
        .map(|((_, id), name)| (id.as_str(), name.as_str()));
    for (id, name) in named.chain(generated) {
        let sheet = id != body
            && ctx
                .row("bodies", id)
                .and_then(|row| row.get("kind"))
                .and_then(Value::as_str)
                == Some("sheet");
        if !sheet {
            by_name.entry(name).or_default().insert(id);
        }
    }
    let mut live: Vec<BTreeSet<&str>> = by_name.into_values().collect();
    if live.len() < 2 {
        return live.len();
    }
    for same in made_one(feature, ctx) {
        let (one, mut rest): (Vec<_>, Vec<_>) =
            live.into_iter().partition(|ids| !ids.is_disjoint(&same));
        if !one.is_empty() {
            rest.push(one.into_iter().flatten().chain(same).collect());
        }
        live = rest;
    }
    live.len()
}

/// The identities that stand for one body after each step before `feature`: bodies a join made
/// one of, or a body that a step changed and that has a new identity since. Read only off the
/// stored states: a body counts as gone where the state after the step and every later one up
/// to `feature` leave it out.
fn made_one<'a>(feature: &Value, ctx: &Context<'a>) -> Vec<BTreeSet<&'a str>> {
    let ordinal = |row: &Value| row.get("ordinal").and_then(Value::as_u64);
    let Some(own) = ordinal(feature) else {
        return Vec::new();
    };
    let strings = |state: &'a Value| -> BTreeSet<&'a str> {
        let bodies = state.get("bodies").and_then(Value::as_array);
        bodies
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    };
    let mut before: BTreeMap<(u64, &str), (&Value, BTreeSet<&str>)> = BTreeMap::new();
    for state in ctx.arena("feature_input_topologies") {
        let Some(step) = state.get("input_of").and_then(Value::as_str) else {
            continue;
        };
        let Some(row) = ctx.row("features", step) else {
            continue;
        };
        let runs = row.get("suppressed").and_then(Value::as_bool) != Some(true);
        let Some(at) = ordinal(row).filter(|at| *at <= own && runs) else {
            continue;
        };
        if state.get("selection_at").is_none() {
            before
                .entry((at, step))
                .or_insert_with(|| (row, BTreeSet::new()))
                .1
                .extend(strings(state));
        }
    }
    let mut after: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for state in ctx.arena("feature_result_topologies") {
        if let (Some(step), true) = (
            state.get("output_of").and_then(Value::as_str),
            state.get("bodies").is_some_and(Value::is_array),
        ) {
            after.entry(step).or_default().extend(strings(state));
        }
    }
    let steps: Vec<_> = before.into_iter().collect();
    // The last step whose input holds each body.
    let mut last: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, (_, (_, held))) in steps.iter().enumerate() {
        last.extend(held.iter().map(|body| (*body, index)));
    }
    let mut same = Vec::new();
    for (index, pair) in steps.windows(2).enumerate() {
        let [((at, step), (row, held)), (_, (_, next))] = pair else {
            continue;
        };
        if *at >= own {
            break;
        }
        let result = after.get(step).unwrap_or(next);
        // Where a state leaves bodies out, a missing one proves nothing.
        if held.contains(LEFT_OUT) || result.contains(LEFT_OUT) {
            continue;
        }
        let gone: BTreeSet<&str> = held
            .iter()
            .copied()
            .filter(|body| !result.contains(body) && last.get(body) == Some(&index))
            .collect();
        if gone.is_empty() {
            continue;
        }
        let new: Vec<&str> = result.difference(held).copied().collect();
        if ctx.joins(row) == Joins::Stated {
            let Some(changed) = changed_by(row, held) else {
                continue;
            };
            if !gone.is_subset(&changed) {
                continue;
            }
            let kept = changed.difference(&gone).copied().next();
            let into = match (kept, new.as_slice()) {
                (Some(kept), _) => kept,
                (None, [new]) => *new,
                _ => continue,
            };
            same.push(gone.into_iter().chain([into]).collect());
        } else if let (true, 1, [new]) = (only_changes(row), gone.len(), new.as_slice()) {
            same.push(gone.into_iter().chain([*new]).collect());
        }
    }
    same
}

/// Those of the bodies `held` before a join that it can change: the listed ones, or all of them.
fn changed_by<'a>(row: &Value, held: &BTreeSet<&'a str>) -> Option<BTreeSet<&'a str>> {
    let definition = operation(row);
    let Some(list) = definition
        .get("targets")
        .or_else(|| definition.get("scoped_targets"))
    else {
        return Some(held.clone());
    };
    let listed: BTreeSet<&str> = list
        .pointer("/value/bodies")
        .or_else(|| list.get("value"))?
        .as_array()?
        .iter()
        .map(|body| body.as_str().or_else(|| body.get("local_id")?.as_str()))
        .collect::<Option<_>>()?;
    Some(
        held.iter()
            .copied()
            .filter(|body| listed.contains(body))
            .collect(),
    )
}

/// Whether the step in `row` changes bodies and makes none.
fn only_changes(row: &Value) -> bool {
    let definition = operation(row);
    match operation_kind(row) {
        Some("hole" | "fillet" | "chamfer" | "shell" | "draft" | "thread") => true,
        Some(_) => ["/op", "/shape/op", "/result/operation"]
            .iter()
            .filter_map(|at| definition.pointer(at))
            .any(|op| matches!(op.as_str(), Some("cut" | "intersect"))),
        None => false,
    }
}

/// Whether every step written so far acts on the one body that the first of them made, where
/// that body has no name.
fn one_unnamed_body(preceding: &[Value]) -> bool {
    let acting: Vec<Value> = preceding
        .iter()
        .filter_map(|row| {
            let field = |key: &str| row.get(key).and_then(Value::as_str);
            match field("type").unwrap_or_default() {
                "hole" | "fillet" | "chamfer" => Some(row.clone()),
                kind if end_bodies::KEEPS_COUNT.contains(&kind)
                    || end_bodies::CAN_PART.contains(&kind) =>
                {
                    None
                }
                // A Boolean of solids leaves surface bodies alone.
                "surface_extrude" | "surface_revolve" | "surface_sweep" | "surface_loft"
                | "surface_offset" => None,
                // An import of one body makes it as a sheet's base does.
                "import"
                    if row
                        .get(base::BODIES)
                        .and_then(Value::as_array)
                        .is_some_and(|bodies| bodies.len() == 1) =>
                {
                    Some(json!({"type": "sheet_base", "name": field("name")}))
                }
                // A solid of any form makes or changes a body as an extrusion does.
                "loft" | "sweep" | "coil" | "sphere" | "torus" | "box" | "cylinder" | "cone" => {
                    Some(json!({"type": "extrude", "name": field("name"),
                        "operation": field("operation")}))
                }
                _ => Some(row.clone()),
            }
        })
        .collect();
    extrude::unnamed_seed(&acting, false)
}

#[cfg(test)]
mod tests;
