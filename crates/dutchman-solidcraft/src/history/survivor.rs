//! Which body is left of the bodies one step joins.
//!
//! A join that meets several bodies makes one of them. The source says which one stays: its
//! stored state after the step still holds that body, and later steps can pick it. SolidCraft
//! asks each body of the step's `targets` in turn, or every body from the oldest on when the step
//! names none, whether the new material meets it, and keeps the first that does. Where that is
//! another one, a later step that picks the body would name one that is gone, so then the step
//! names its bodies with the one that stays in front. A target the material does not meet stays
//! as it is. Where no later step picks the body, the join is left as it is.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::made_together::picked_later;
use super::{Context, History};

/// Most bodies before a join that are looked at.
const MAX_BODIES: usize = 256;

/// Puts the body the source keeps first among the targets of the join `feature`, which was just
/// written as the features of `history` from `first` on. The step is left as it is when it is no
/// single join, when SolidCraft keeps that body anyway, when no later step picks it, or when a
/// body has no proven name.
pub(super) fn keep(feature: &Value, first: usize, ctx: &Context, history: &mut History) {
    if !crate::VersionGate::StoredBodyTargets.supported(ctx.target_version) {
        return;
    }
    let mut written = history
        .features
        .iter()
        .enumerate()
        .skip(first)
        .filter(|(_, row)| row.get("type").and_then(Value::as_str) != Some("sketch"));
    let (Some((at, row)), None) = (written.next(), written.next()) else {
        return;
    };
    let joins = row.get("operation").and_then(Value::as_str) == Some("join")
        && matches!(
            row.get("type").and_then(Value::as_str),
            Some("extrude" | "revolve" | "loft" | "sweep")
        );
    if !joins {
        return;
    }
    let earlier = history.features.get(..first).unwrap_or_default();
    let Some(targets) = in_order(feature, row.get("targets"), earlier, ctx) else {
        return;
    };
    if let Some(fields) = history.features.get_mut(at).and_then(Value::as_object_mut) {
        fields.insert("targets".to_owned(), json!(targets));
    }
}

/// What a join does to a body before it, as the states around the step show it.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// It takes other bodies in, and stays.
    Stays,
    /// It is part of another body after the step.
    Goes,
    /// It is the same before and after.
    Untouched,
}

/// The names of the bodies the join takes, those that take others in first. `None` when no body
/// that a later step picks would lose its name, or nothing proves another order.
fn in_order(
    feature: &Value,
    targets: Option<&Value>,
    earlier: &[Value],
    ctx: &Context,
) -> Option<Vec<String>> {
    let mut states = ctx.implicit_input_states(feature);
    let (state, None) = (states.next()?, states.next()) else {
        return None;
    };
    let rows = |key: &str| state.get(key).and_then(Value::as_array);
    let held = rows("bodies")?;
    if !(2..=MAX_BODIES).contains(&held.len()) {
        return None;
    }
    let step = feature.get("id")?.as_str()?;
    let states = ctx.states()?;
    let gone = states.proven_consumed(step)?;
    // Bodies that end in a new one leave none of them to put first.
    if gone.is_empty() || !states.proven_new_bodies(step)?.is_empty() {
        return None;
    }
    // Without targets SolidCraft joins solids only, and it can't join a sheet that is named.
    let solids = rows("solid_bodies")?;
    let (taken, others): (Vec<&Value>, Vec<&Value>) =
        held.iter().partition(|body| solids.contains(body));
    // The state lists as solids only those without a placement. A placed one, or a sheet, that
    // the join changed would be left out of it.
    let untouched = |body: &Value| {
        body.as_str()
            .is_some_and(|id| states.unchanged_by(step, id))
    };
    if !others.into_iter().all(untouched) {
        return None;
    }
    let is_gone = |body: &Value| body.as_str().is_some_and(|id| gone.contains(id));
    let names = super::modify::state_body_names(feature, state, &taken, ctx);
    let mut named: Vec<(String, Part)> = Vec::with_capacity(taken.len());
    let mut picked: BTreeSet<String> = BTreeSet::new();
    for (body, name) in taken.into_iter().zip(names) {
        let part = if is_gone(body) {
            Part::Goes
        } else if states.unchanged_by(step, body.as_str()?) {
            Part::Untouched
        } else {
            Part::Stays
        };
        match name {
            Some(name) if !named.iter().any(|(known, _)| *known == name) => {
                let ids: BTreeSet<&str> = body.as_str().into_iter().collect();
                if part == Part::Stays && picked_later(feature, &ids, ctx) {
                    picked.insert(name.clone());
                }
                named.push((name, part));
            }
            // With no targets the join takes this body too.
            None if targets.is_some() => {}
            _ => return None,
        }
    }
    let now: Option<Vec<(String, Part)>> = match targets {
        Some(list) => Some(
            list.as_array()?
                .iter()
                .map(|name| {
                    named
                        .iter()
                        .find(|(known, _)| name.as_str() == Some(known.as_str()))
                        .cloned()
                })
                .collect::<Option<Vec<_>>>()?,
        ),
        None => by_age(&named, earlier),
    };
    // SolidCraft's own order keeps the name of each body that stays and comes before those that go.
    let lost = match &now {
        Some(order) => order
            .iter()
            .skip_while(|(_, part)| *part != Part::Goes)
            .any(|(name, _)| picked.contains(name)),
        None => !picked.is_empty(),
    };
    if !lost {
        return None;
    }
    let taken = now.unwrap_or(named);
    let of = |wanted: Part| {
        let some = taken.iter().filter(move |(_, part)| *part == wanted);
        some.map(|(name, _)| name.clone()).collect::<Vec<_>>()
    };
    let (stays, goes) = (of(Part::Stays), of(Part::Goes));
    if stays.is_empty() || goes.is_empty() {
        return None;
    }
    Some([stays, goes, of(Part::Untouched)].concat())
}

/// `named` in the order in which the features `earlier` made the bodies. `None` when one of them
/// is not known to be the whole body of a step: the pieces of a body stand next to it. A name
/// made twice is that of the later body: the earlier one was gone by then.
fn by_age(named: &[(String, Part)], earlier: &[Value]) -> Option<Vec<(String, Part)>> {
    let made: Vec<&str> = earlier
        .iter()
        .filter(|row| {
            row.get("operation").and_then(Value::as_str) == Some("new_body")
                || row.get("type").and_then(Value::as_str) == Some("import")
        })
        .filter_map(|row| row.get("body_names").and_then(Value::as_array))
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut placed = named
        .iter()
        .map(|body| Some((made.iter().rposition(|name| *name == body.0)?, body.clone())))
        .collect::<Option<Vec<_>>>()?;
    placed.sort_by_key(|(at, _)| *at);
    Some(placed.into_iter().map(|(_, body)| body).collect())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use crate::history::made_together::tests::{step, stored, LEFT, RIGHT};

    const LOW: &str = "synthetic:low:body#0";

    #[test]
    fn a_body_made_anew_is_as_old_as_its_last_making() {
        let made = |name: &str| json!({"operation": "new_body", "body_names": [name]});
        let named = ["Lid", "Box"].map(|name| (name.to_owned(), Part::Stays));
        let order = |earlier: &[Value]| -> Vec<String> {
            let sorted = by_age(&named, earlier).unwrap();
            sorted.into_iter().map(|(name, _)| name).collect()
        };
        assert_eq!(order(&[made("Lid"), made("Box")]), ["Lid", "Box"]);
        assert_eq!(
            order(&[made("Lid"), made("Box"), made("Lid")]),
            ["Box", "Lid"]
        );
    }

    /// The targets of a join of three blocks, left, right and low, called "Body 1" to "Body 3"
    /// in the order they were made, after which the source holds `after`. A block that moved
    /// stands for one that grew. The step is written with `targets`, and a later one picks the
    /// right block.
    fn joined(after: &[(&str, f64)], targets: Value, change: impl Fn(&mut Context)) -> Value {
        joined_beside(after, targets, change, &[LEFT, RIGHT, LOW], RIGHT)
    }

    fn joined_beside(
        after: &[(&str, f64)],
        targets: Value,
        change: impl Fn(&mut Context),
        solids: &[&str],
        picked: &str,
    ) -> Value {
        let source = stored(&[
            (1, &[("left", -50.0), ("right", 50.0), ("low", 100.0)]),
            (2, after),
        ]);
        let row = |n: usize, bodies: &[&str]| {
            json!({"id": step(n), "ordinal": n, "definition": {
                "kind": "operation", "value": {"kind": "extrude", "value": {"bodies": bodies}}}})
        };
        let rows = [row(1, &[]), row(2, &[]), row(3, &[picked])];
        let model = json!({"features": rows, "feature_input_topologies": [
            {"id": "in", "input_of": step(2), "bodies": [LEFT, RIGHT, LOW],
                "solid_bodies": solids}]});
        let mut ctx = Context::testing(&model);
        ctx.set_source(&source);
        ctx.target_version = crate::SolidCraftVersion::V0_69_0;
        for (id, name) in [(LEFT, "Body 1"), (RIGHT, "Body 2"), (LOW, "Body 3")] {
            ctx.generated_bodies
                .push(((step(1), id.to_owned()), name.to_owned()));
        }
        change(&mut ctx);
        let mut join = json!({"id": 2, "type": "extrude", "operation": "join"});
        if !targets.is_null() {
            join["targets"] = targets;
        }
        let mut history = History::default();
        history
            .features
            .push(json!({"id": 1, "type": "extrude", "operation": "new_body",
            "body_names": ["Body 1", "Body 2", "Body 3"]}));
        history.features.push(join);
        keep(&model["features"][1], 1, &ctx, &mut history);
        history.features[1]["targets"].clone()
    }

    fn same(_: &mut Context) {}

    const GROWN: (&str, f64) = ("right", 40.0);
    const REST: (&str, f64) = ("low", 100.0);

    #[test]
    fn a_join_names_the_body_the_source_keeps_first() {
        // The right body takes the left one in, and the low one is not part of it.
        let turned = json!(["Body 2", "Body 1", "Body 3"]);
        assert_eq!(joined(&[GROWN, REST], Value::Null, same), turned);
        let pair = json!(["Body 1", "Body 2"]);
        assert_eq!(
            joined(&[GROWN, REST], pair, same),
            json!(["Body 2", "Body 1"])
        );
        // SolidCraft keeps the body made first, or named first, by itself.
        let grown_left = [("left", -40.0), REST];
        assert_eq!(joined(&grown_left, Value::Null, same), Value::Null);
        let named = json!(["Body 2", "Body 1"]);
        assert_eq!(joined(&[GROWN, REST], named.clone(), same), named);
    }

    #[test]
    fn a_join_whose_body_no_later_step_picks_is_not_changed() {
        // Not where the step picks the body that goes, or one the join does not touch.
        for picked in ["another body", LEFT, LOW] {
            for targets in [Value::Null, json!(["Body 1", "Body 2"])] {
                let all = [LEFT, RIGHT, LOW];
                let found = joined_beside(&[GROWN, REST], targets.clone(), same, &all, picked);
                assert_eq!(found, targets, "{picked}");
            }
        }
    }

    #[test]
    fn a_join_that_leaves_open_which_body_stays_is_not_changed() {
        let all = [("left", -50.0), ("right", 50.0), REST];
        // No body goes; two end in a new one; none of the others changed.
        for after in [&all[..], &[("new", 0.0), REST], &all[1..]] {
            assert_eq!(joined(after, Value::Null, same), Value::Null);
        }
        fn unnamed(ctx: &mut Context) {
            ctx.generated_bodies.pop();
        }
        fn older(ctx: &mut Context) {
            ctx.target_version = crate::SolidCraftVersion::V0_52_0;
        }
        assert_eq!(joined(&[GROWN, REST], Value::Null, unnamed), Value::Null);
        assert_eq!(joined(&[GROWN, REST], Value::Null, older), Value::Null);
    }

    #[test]
    fn a_sheet_beside_the_joined_solids_is_no_target() {
        let with =
            |solids: &[&str]| joined_beside(&[GROWN, REST], Value::Null, same, solids, RIGHT);
        assert_eq!(with(&[LEFT, RIGHT]), json!(["Body 2", "Body 1"]));
        // A sheet that goes was joined in a way SolidCraft does not join it.
        assert_eq!(with(&[RIGHT, LOW]), Value::Null);
        // A placed solid is not listed as one. The low one grows too, so it takes part.
        let both = [GROWN, ("low", 90.0)];
        let placed = joined_beside(&both, Value::Null, same, &[LEFT, RIGHT], RIGHT);
        assert_eq!(placed, Value::Null);
    }
}
