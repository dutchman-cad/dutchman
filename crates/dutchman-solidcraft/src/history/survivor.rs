//! Which body is left of the bodies one step joins.
//!
//! A join that meets several bodies makes one of them. The source says which one stays: its
//! stored state after the step still holds that body, and later steps can pick it. SolidCraft
//! asks each body of the step's `targets` in turn, or every body from the oldest on when the step
//! names none, whether the new material meets it, and keeps the first that does. Where that is
//! another one, a later step that picks the body would name one that is gone, so then the step
//! names its bodies with the one that stays in front. A target the material does not meet stays
//! as it is. Where no later step picks the body, the join is left as it is.
//!
//! In place of a join without targets, such a list has to name every body. Bodies a step made
//! together have no names when no later step picks one ([`super::made_together`]). If all of them
//! end in the join, it does not matter which is which, so they get names in any order once a
//! replay shows that the join then leaves the bodies the source has after it ([`Named`]).

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::made_together::{self, picked_later, Allowed};
use super::{infer, Context, History};

/// Most bodies before a join that are looked at.
const MAX_BODIES: usize = 256;

/// Puts the body the source keeps first among the targets of the join `feature`, which was just
/// written as the features of `history` from `first` on, and `waits` for a proof or not. The step is left as it is when it is no
/// single join, when SolidCraft keeps that body anyway, when no later step picks it, or when a
/// body has no proven name.
pub(super) fn keep(
    feature: &Value,
    first: usize,
    waits: bool,
    ctx: &mut Context,
    history: &mut History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) {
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
    let listed = row.get("targets");
    let earlier = history.features.get(..first).unwrap_or_default();
    let targets = match in_order(feature, listed, earlier, &[], ctx) {
        Some(targets) => targets,
        None if listed.is_none() => {
            let Some(named) = Named::find(feature, first, waits, history, params, ctx, check)
            else {
                return;
            };
            for (row, given) in history.features.iter_mut().zip(named.rows) {
                *row = given;
            }
            // The join uses these bodies up. As live names they would stop a later step that
            // takes the one body there is.
            ctx.spent_names
                .extend(named.bodies.into_iter().map(|(_, name)| name));
            named.targets
        }
        None => return,
    };
    if let Some(fields) = history.features.get_mut(at).and_then(Value::as_object_mut) {
        fields.insert("targets".to_owned(), json!(targets));
    }
}

/// (CADIR body id, the name it gets).
type Given = Vec<(String, String)>;

/// Names for the bodies without one that a join of every body takes in, and its targets.
struct Named {
    /// The features before the join, those that make the bodies stating the names.
    rows: Vec<Value>,
    bodies: Given,
    targets: Vec<String>,
}

impl Named {
    /// `None` unless a later step picks the body that stays, SolidCraft would keep another one,
    /// and a replay shows the names right. After the join, the bodies it uses up are gone and all
    /// others are left. If the join `waits` for a proof, the replay ends before it and has to
    /// have all the bodies it takes.
    fn find(
        feature: &Value,
        first: usize,
        waits: bool,
        history: &History,
        params: &[Value],
        ctx: &Context,
        check: &mut infer::Check<'_>,
    ) -> Option<Self> {
        if ctx.nameless.is_empty() {
            return None;
        }
        let earlier = history.features.get(..first)?;
        let held = held_bodies(feature, ctx)?;
        let step = feature.get("id")?.as_str()?;
        let states = ctx.states()?;
        let gone = states.proven_consumed(step)?;
        let stays: BTreeSet<&str> = held
            .iter()
            .copied()
            .filter(|id| !gone.contains(*id) && !states.unchanged_by(step, id))
            .collect();
        // Nothing asks for the name of the body that stays: the join is right without a list.
        if !picked_later(feature, &stays, ctx) {
            return None;
        }
        // A feature that already uses SolidCraft's own name for a body would lose it.
        if !history.unstated_operands().is_empty() {
            return None;
        }
        let stated = history.stated_bodies();
        let (rows, bodies) = Self::name(earlier, &held, &gone, &stated, ctx)?;
        let targets = in_order(feature, None, &rows, &bodies, ctx)?;
        // A sheet beside the solids has no name to look for.
        if targets.len() != held.len() {
            return None;
        }
        if check.assumes_match() {
            let steps = made_together::steps_picking(feature, &stays, ctx);
            let ids = steps.into_iter().filter_map(|row| row.get("id")?.as_str());
            check.assumed_keeps(ids.map(str::to_owned).collect());
        } else {
            let mut tried = history.clone();
            for (row, named) in tried.features.iter_mut().zip(&rows) {
                row.clone_from(named);
            }
            if waits {
                let builds =
                    |row: &Value| row.get("type").and_then(Value::as_str) != Some("sketch");
                let last = rows.iter().rposition(builds)?;
                tried.features.truncate(last.saturating_add(1));
            } else {
                let join = tried.features.last_mut()?.as_object_mut()?;
                join.insert("targets".to_owned(), json!(targets));
            }
            // The targets that stay come first, then those the join uses up.
            let used = held.iter().filter(|id| gone.contains(**id)).count();
            let used = stays.len()..stays.len().saturating_add(used);
            let left: Vec<&String> = targets
                .iter()
                .enumerate()
                .filter(|(at, _)| waits || !used.contains(at))
                .map(|(_, name)| name)
                .collect();
            let prefix = infer::prefix(&tried, ctx, params);
            let id = prefix.features.last()?.get("id")?.as_u64()?;
            let replay = check.rebuilt(&prefix, id, Allowed::Joins).ok()?;
            let has = |name: &&String| replay.bodies.iter().any(|(body, _)| body == *name);
            if replay.bodies.len() != left.len() || !left.iter().all(has) {
                return None;
            }
        }
        Some(Self {
            rows,
            bodies,
            targets,
        })
    }

    /// The features `earlier` and the bodies they name now. `None` when there are no such
    /// bodies, or when one of a step's bodies is not taken in by the join: then it matters which.
    /// None gets a name of `stated`, those the features state. The body of such a name may be used
    /// up by now, but the features up to there would find two of that name. They use no other
    /// names, as [`Self::find`] has checked.
    fn name(
        earlier: &[Value],
        held: &BTreeSet<&str>,
        gone: &BTreeSet<String>,
        stated: &BTreeSet<String>,
        ctx: &Context,
    ) -> Option<(Vec<Value>, Given)> {
        let mut rows = earlier.to_vec();
        let mut bodies: Given = Vec::new();
        for made in &ctx.nameless {
            if !made.bodies.iter().any(|id| held.contains(id.as_str())) {
                continue;
            }
            if !made
                .bodies
                .iter()
                .all(|id| held.contains(id.as_str()) && gone.contains(id))
            {
                return None;
            }
            let mut names = Vec::with_capacity(made.bodies.len());
            for id in &made.bodies {
                let name = made_together::numbered(|name| {
                    !ctx.body_name_taken(name)
                        && !stated.contains(name)
                        && !made_together::source_name(name, ctx)
                        && !bodies.iter().any(|(_, given)| given == name)
                })?;
                names.push(name.clone());
                bodies.push((id.clone(), name));
            }
            rows.iter_mut()
                .find(|row| row.get("id").and_then(Value::as_u64) == Some(made.row))?
                .as_object_mut()?
                .insert("body_names".to_owned(), json!(names));
        }
        (!bodies.is_empty()).then_some((rows, bodies))
    }
}

/// The bodies the one stored input state of `feature` holds. `None` past [`MAX_BODIES`], before
/// any work on them.
fn held_bodies<'a>(feature: &Value, ctx: &Context<'a>) -> Option<BTreeSet<&'a str>> {
    let mut states = ctx.implicit_input_states(feature);
    let (state, None) = (states.next()?, states.next()) else {
        return None;
    };
    let held = state.get("bodies")?.as_array()?;
    (held.len() <= MAX_BODIES)
        .then(|| held.iter().map(Value::as_str).collect())
        .flatten()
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
/// that a later step picks would lose its name, or nothing proves another order. `given` holds
/// names for bodies that have none yet.
fn in_order(
    feature: &Value,
    targets: Option<&Value>,
    earlier: &[Value],
    given: &[(String, String)],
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
        let name = name.or_else(|| {
            let mut given = given.iter();
            let found = given.find(|(id, _)| body.as_str() == Some(id.as_str()));
            found.map(|(_, name)| name.clone())
        });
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
    // The join maps without the names, so they are not worth it where SolidCraft may be right.
    if now.is_none() && !given.is_empty() {
        return None;
    }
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
/// is not known to be the whole body of a step: the pieces of a body stand next to it.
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
        .map(|body| Some((made.iter().position(|name| *name == body.0)?, body.clone())))
        .collect::<Option<Vec<_>>>()?;
    placed.sort_by_key(|(at, _)| *at);
    Some(placed.into_iter().map(|(_, body)| body).collect())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use crate::history::face_profile::carried::tests::{replay, Block};
    use crate::history::made_together::tests::{step, stored, write, LEFT, RIGHT};

    const LOW: &str = "synthetic:low:body#0";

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
        keep(
            &model["features"][1],
            1,
            false,
            &mut ctx,
            &mut history,
            &[],
            &mut infer::Unmeasured,
        );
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

    const UP: &str = "synthetic:up:body#0";

    /// SolidCraft, which makes the blocks of each feature at these X positions, in this order, and
    /// joins them if the history ends with a join. It answers `joins` times about joins.
    struct Blocks {
        made: Vec<Vec<f64>>,
        joins: usize,
        /// How often it was asked to tell bodies apart, and about a join.
        asked: [usize; 2],
        /// Whether the join keeps the last of its targets in place of the first.
        keeps_last: bool,
    }

    impl Blocks {
        fn replay(&self, prefix: &History, after: u64) -> Result<crate::verify::Replay, String> {
            assert_eq!(prefix.features.last().unwrap()["id"], after);
            let mut bodies: Vec<(String, [Block<'_>; 1])> = Vec::new();
            for (row, made) in prefix.features.iter().zip(&self.made) {
                for (at, x) in made.iter().enumerate() {
                    let name = row["body_names"][at].as_str().map(str::to_owned);
                    bodies.push((
                        name.unwrap_or_else(|| format!("Own {}", bodies.len())),
                        [("", [*x, 0.0, 0.0], [x + 10.0, 10.0, 10.0])],
                    ));
                }
            }
            let targets = &prefix.features.last().unwrap()["targets"];
            if let Some(targets) = targets.as_array() {
                let has = |target: &Value| bodies.iter().any(|(name, _)| target == name.as_str());
                if !targets.iter().all(has) {
                    return Err("unknown body".to_owned());
                }
                let kept = if self.keeps_last {
                    targets.last()
                } else {
                    targets.first()
                };
                bodies.retain(|(name, _)| {
                    let own = json!(name);
                    kept == Some(&own) || !targets.contains(&own)
                });
            }
            let bodies: Vec<(&str, &[Block<'_>])> = bodies
                .iter()
                .map(|(name, block)| (name.as_str(), block.as_slice()))
                .collect();
            Ok(replay(&bodies))
        }
    }

    impl infer::Host for Blocks {
        fn fit(
            &mut self,
            _: &History,
            _: Option<&[crate::verify::StoredBody]>,
            _: bool,
            _: bool,
        ) -> infer::Fit {
            infer::Fit::Unknown
        }

        fn rebuilt(
            &mut self,
            prefix: &History,
            after: u64,
            allowed: Allowed,
        ) -> Result<crate::verify::Replay, String> {
            if allowed == Allowed::Joins {
                self.asked[1] += 1;
                self.joins = self.joins.checked_sub(1).ok_or("used up")?;
            } else {
                self.asked[0] += 1;
            }
            self.replay(prefix, after)
        }
    }

    fn blocks() -> Blocks {
        Blocks {
            made: vec![vec![-50.0, 50.0], vec![100.0, 200.0]],
            joins: 1,
            asked: [0, 0],
            keeps_last: false,
        }
    }

    /// A plan: it takes every replay as given, and keeps the steps that depend on one.
    #[derive(Default)]
    struct Plan {
        picks: Vec<String>,
        keeps: Vec<String>,
    }

    impl infer::Host for Plan {
        fn assumes_match(&self) -> bool {
            true
        }

        fn assumed_picks(&mut self, steps: Vec<String>) {
            self.picks.extend(steps);
        }

        fn assumed_keeps(&mut self, steps: Vec<String>) {
            self.keeps.extend(steps);
        }

        fn fit(
            &mut self,
            _: &History,
            _: Option<&[crate::verify::StoredBody]>,
            _: bool,
            _: bool,
        ) -> infer::Fit {
            infer::Fit::Unknown
        }
    }

    fn extrude_row(n: usize, value: Value) -> Value {
        json!({"id": step(n), "ordinal": n, "definition": {
            "kind": "operation", "value": {"kind": "extrude", "value": value}}})
    }

    /// Step 1 makes the left and right blocks together, and step 2 the low and upper ones. Step 3
    /// joins every body, after which the source holds `after`, and step 4 picks `picked`. The
    /// names of the bodies of steps 1 and 2, and the targets of step 3. `between` is written
    /// before step 3, and `change` changes the model.
    fn whole(
        after: &[(&str, f64)],
        picked: &[&str],
        host: &mut infer::Check<'_>,
        between: &[Value],
        change: impl Fn(&mut Value),
    ) -> [Value; 3] {
        whole_waiting(false, after, picked, host, between, change)
    }

    /// [`whole`], where the join `waits` for a proof or not.
    fn whole_waiting(
        waits: bool,
        after: &[(&str, f64)],
        picked: &[&str],
        host: &mut infer::Check<'_>,
        between: &[Value],
        change: impl Fn(&mut Value),
    ) -> [Value; 3] {
        let first = [("left", -50.0), ("right", 50.0)];
        let [left, right] = first;
        let source = stored(&[
            (1, &first),
            (2, &[left, right, ("low", 100.0), ("up", 200.0)]),
            (3, after),
        ]);
        let all = [LEFT, RIGHT, LOW, UP];
        let mut model = json!({"features": [extrude_row(1, json!({})), extrude_row(2, json!({})),
                extrude_row(3, json!({"op": "join", "every_input_body": true})),
                extrude_row(4, json!({"bodies": picked}))],
            "feature_input_topologies": [
                {"id": "in", "input_of": step(3), "bodies": all, "solid_bodies": all}]});
        change(&mut model);
        let mut ctx = Context::testing(&model);
        ctx.set_source(&source);
        ctx.target_version = crate::SolidCraftVersion::V0_69_0;
        let mut history = History::default();
        for n in [1, 2] {
            write(n, &model, &mut ctx, &mut history, host);
        }
        history.features.extend(between.iter().cloned());
        let at = history.features.len();
        history
            .features
            .push(json!({"id": 3, "type": "extrude", "operation": "join"}));
        let join = &model["features"][2];
        keep(join, at, waits, &mut ctx, &mut history, &[], host);
        let of = |at: usize, key: &str| history.features[at][key].clone();
        let rows = [of(0, "body_names"), of(1, "body_names"), of(at, "targets")];
        // No later body gets a name that was given.
        assert_eq!(ctx.body_name_taken("Body 3"), !rows[1].is_null());
        rows
    }

    /// The rows where the join names every body.
    fn all_named() -> [Value; 3] {
        [
            json!(["Body 1", "Body 2"]),
            json!(["Body 3", "Body 4"]),
            // Step 4 finds the right block as "Body 2", so that one has to stay.
            json!(["Body 2", "Body 1", "Body 3", "Body 4"]),
        ]
    }

    #[test]
    fn a_join_of_every_body_names_the_ones_no_step_picks_to_keep_the_right_one() {
        let mut host = blocks();
        let rows = whole(&[GROWN], &[RIGHT], &mut host, &[], |_| {});
        assert_eq!(rows, all_named());
        // Its replay is none of those that tell bodies apart.
        assert_eq!(host.asked, [1, 1]);
    }

    #[test]
    fn the_replay_shows_which_body_the_join_leaves() {
        let together = [json!(["Body 1", "Body 2"]), Value::Null, Value::Null];
        // SolidCraft keeps another body. A join that waits for a proof is not replayed itself.
        for (waits, expected) in [(false, together), (true, all_named())] {
            let mut host = blocks();
            host.keeps_last = true;
            let rows = whole_waiting(waits, &[GROWN], &[RIGHT], &mut host, &[], |_| {});
            assert_eq!(rows, expected, "{waits}");
            assert_eq!(host.asked, [1, 1]);
        }
    }

    #[test]
    fn a_plan_says_which_steps_need_the_body_a_join_keeps() {
        let mut plan = Plan::default();
        let rows = whole(&[GROWN], &[RIGHT], &mut plan, &[], |_| {});
        assert_eq!(rows, all_named());
        assert_eq!(plan.keeps, [step(4)]);
        // SolidCraft keeps the left block by itself.
        let mut plan = Plan::default();
        let rows = whole(&[("left", -40.0)], &[LEFT], &mut plan, &[], |_| {});
        assert_eq!(rows[2], Value::Null);
        assert_eq!((plan.picks, plan.keeps), (vec![step(4)], vec![]));
    }

    #[test]
    fn a_join_of_every_body_is_not_changed_without_need_or_proof() {
        let together = [json!(["Body 1", "Body 2"]), Value::Null, Value::Null];
        let none = || [Value::Null, Value::Null, Value::Null];
        let run = |after: &[(&str, f64)], picked: &[&str], mut host: Blocks| {
            let rows = whole(after, picked, &mut host, &[], |_| {});
            (rows, host.asked)
        };
        // SolidCraft keeps the left block by itself, and is not asked.
        let left = [("left", -40.0)];
        assert_eq!(run(&left, &[LEFT], blocks()), (together.clone(), [1, 0]));
        // No later step picks the block that stays.
        assert_eq!(run(&[GROWN], &[], blocks()), (none(), [0, 0]));
        // The low block stays as it was, so it matters which of the two it is.
        let beside = [GROWN, REST];
        assert_eq!(run(&beside, &[RIGHT], blocks()), (together.clone(), [1, 0]));
        // The allowance is used up, or the replay fails.
        let mut spent = blocks();
        spent.joins = 0;
        assert_eq!(run(&[GROWN], &[RIGHT], spent), (together.clone(), [1, 1]));
        // It has another number of bodies.
        for made in [vec![100.0], vec![100.0, 200.0, 300.0]] {
            let mut other = blocks();
            other.made[1] = made;
            assert_eq!(run(&[GROWN], &[RIGHT], other), (together.clone(), [1, 1]));
        }
    }

    #[test]
    fn a_join_of_every_body_needs_one_state_of_solids_before_it() {
        let states = "feature_input_topologies";
        let missing = |model: &mut Value| model[states] = json!([]);
        let twice = |model: &mut Value| {
            let state = model[states][0].clone();
            model[states].as_array_mut().unwrap().push(state);
        };
        let sheet =
            |model: &mut Value| model[states][0]["solid_bodies"] = json!([LEFT, RIGHT, LOW]);
        let changes: [&dyn Fn(&mut Value); 3] = [&missing, &twice, &sheet];
        for change in changes {
            let mut host = blocks();
            let rows = whole(&[GROWN], &[RIGHT], &mut host, &[], change);
            assert_eq!(rows[1..], [Value::Null, Value::Null]);
            assert_eq!(host.asked, [1, 0]);
        }
    }

    #[test]
    fn a_name_solidcraft_gave_and_a_step_uses_is_not_changed() {
        let fillet = [json!({"id": 9, "type": "fillet", "body": "Own 3"})];
        let mut host = blocks();
        let rows = whole(&[GROWN], &[RIGHT], &mut host, &fillet, |_| {});
        assert_eq!(rows[1..], [Value::Null, Value::Null]);
        assert_eq!(host.asked, [1, 0]);
        // A plan does not promise it either.
        let mut plan = Plan::default();
        let rows = whole(&[GROWN], &[RIGHT], &mut plan, &fillet, |_| {});
        assert_eq!(rows[1..], [Value::Null, Value::Null]);
        assert!(plan.keeps.is_empty());
        // One a step states itself is no such name.
        let stated = [json!({"id": 9, "type": "fillet", "body": "Body 1"})];
        let rows = whole(&[GROWN], &[RIGHT], &mut blocks(), &stated, |_| {});
        assert_eq!(rows[1], json!(["Body 3", "Body 4"]));
    }

    #[test]
    fn too_many_bodies_before_a_join_are_not_looked_at() {
        let held = |count: usize| {
            let bodies: Vec<String> = (0..count).map(|n| format!("body#{n}")).collect();
            let model = json!({"feature_input_topologies": [
                {"id": "in", "input_of": step(3), "bodies": bodies}]});
            let found = held_bodies(&extrude_row(3, json!({})), &Context::testing(&model));
            found.map(|held| held.len())
        };
        assert_eq!(held(MAX_BODIES), Some(MAX_BODIES));
        assert_eq!(held(MAX_BODIES + 1), None);
    }

    /// Step 1 makes the left and right blocks together, step 2 the low one, written as `low`, and
    /// step 3, after the features `between`, joins them all into the low one. Then `check` sees
    /// what step 4, which picks the low block, starts from.
    fn joined_into_the_last(
        low: &Value,
        between: &[Value],
        check: impl FnOnce(&mut Context, &[Value], &Blocks),
    ) {
        let first = [("left", -50.0), ("right", 50.0)];
        let [left, right] = first;
        let source = stored(&[
            (1, &first),
            (2, &[left, right, ("low", 100.0)]),
            (3, &[("low", 90.0)]),
        ]);
        let all = [LEFT, RIGHT, LOW];
        let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let point = |x: f64, y: f64| json!({"x": x, "y": y, "z": 10.0});
        let edges: Vec<Value> = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .enumerate()
            .map(|(at, (a, b))| {
                json!({"edge": format!("side{at}"), "faces": ["top"],
                    "start": point(a[0], a[1]), "end": point(b[0], b[1]),
                    "interior": point((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0)})
            })
            .collect();
        let model = json!({"features": [extrude_row(1, json!({})), extrude_row(2, json!({})),
                extrude_row(3, json!({"op": "join", "every_input_body": true})),
                extrude_row(4, json!({"bodies": [LOW]}))],
            "feature_result_topologies": [{"id": "made", "output_of": step(2),
                "members": [{"kind": "body", "id": LOW}]}],
            "feature_input_topologies": [
                {"id": "in", "input_of": step(3), "bodies": all, "solid_bodies": all},
                {"id": "then", "input_of": step(4), "bodies": [LOW], "faces": ["top"],
                    "edge_geometry": edges}]});
        let mut ctx = Context::testing(&model);
        ctx.set_source(&source);
        ctx.target_version = crate::SolidCraftVersion::V0_69_0;
        let mut history = History::default();
        let mut host = blocks();
        host.made = vec![vec![-50.0, 50.0], vec![100.0]];
        for n in [1, 2] {
            write(n, &model, &mut ctx, &mut history, &mut host);
        }
        assert_eq!(history.features[1]["body_names"], json!(["Body 1"]));
        if !low.is_null() {
            history.features[1] = low.clone();
        }
        history.features.extend(between.iter().cloned());
        let at = history.features.len();
        history
            .features
            .push(json!({"id": 3, "type": "extrude", "operation": "join"}));
        let join = &model["features"][2];
        keep(join, at, false, &mut ctx, &mut history, &[], &mut host);
        check(&mut ctx, &history.features, &host);
    }

    #[test]
    fn a_step_on_the_one_body_left_after_the_join_still_finds_it() {
        joined_into_the_last(&Value::Null, &[], |ctx, rows, _| {
            assert_eq!(rows[0]["body_names"], json!(["Body 2", "Body 3"]));
            assert_eq!(rows[2]["targets"], json!(["Body 1", "Body 2", "Body 3"]));
            assert!(ctx.body_name_taken("Body 2") && ctx.body_name_taken("Body 3"));
            // Neither states a body, so each needs one live name.
            let feature = json!({"id": step(4), "name": "Next"});
            let faces = json!({"kind": "historical",
                "value": {"state": "then", "faces": ["top"]}});
            let shell = json!({"removed_faces": faces, "thickness": 1.0, "outward": false});
            let shell = crate::history::shell::map(&feature, &shell, ctx, rows).unwrap();
            assert_eq!(shell["body"], "Body 1");
            let offset = json!({"faces": faces, "motion": {"kind": "offset", "distance": 1.0}});
            let offset = crate::history::move_face::map(&feature, &offset, ctx, rows).unwrap();
            assert_eq!(offset["body"], "Body 1");
        });
    }

    #[test]
    fn a_body_named_at_a_join_gets_no_name_an_earlier_step_used_up() {
        // The tool is gone before the join, but both its steps come after step 1.
        let between = [
            json!({"id": 8, "type": "extrude", "operation": "new_body",
                "body_names": ["Body 2"]}),
            json!({"id": 9, "type": "combine", "target": "Body 1", "tools": ["Body 2"],
                "operation": "cut", "keep_tools": false}),
        ];
        joined_into_the_last(&Value::Null, &between, |ctx, rows, _| {
            assert!(!ctx.body_name_taken("Body 2"));
            assert_eq!(rows[0]["body_names"], json!(["Body 3", "Body 4"]));
            assert_eq!(rows[4]["targets"], json!(["Body 1", "Body 3", "Body 4"]));
        });
    }

    #[test]
    fn a_join_stays_as_it_is_where_the_body_solidcraft_keeps_is_not_known() {
        // The order in which the steps made the bodies says nothing of a sheet metal base.
        let base = json!({"id": 2, "type": "sheet_base", "body_names": ["Body 1"]});
        joined_into_the_last(&base, &[], |_, rows, host| {
            assert_eq!(rows[0].get("body_names"), None);
            assert_eq!(rows[2].get("targets"), None);
            assert_eq!(host.asked, [0, 0]);
        });
    }
}
