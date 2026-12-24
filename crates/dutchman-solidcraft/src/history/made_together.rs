//! Bodies one step made together, told apart on SolidCraft's replay.
//!
//! A step can make several bodies at once. The source gives each an id, and SolidCraft names its
//! solids in an order of its own, so nothing the step states says which solid has which id.
//! When a later step picks one of these bodies, the history up to the step that made them is
//! replayed right after that step is written ([`tell_apart`]). The source stores the bodies as
//! the step left them, so the replay can show which solid each of them is
//! ([`carried::stored_body`]). The names are put in that order before any later step is mapped,
//! measured or proven, so none of them works with a guessed name.
//!
//! A body the replay does not show keeps what it had without this: its name, where the step's
//! outputs give it one, or none. Without a SolidCraft to ask, that holds for every body.
//!
//! Bodies that only a Combine of all of them uses need no order ([`super::body_groups`]) and no
//! replay. Their names stay held back in their group when a replay does not show all of them.

use std::collections::BTreeSet;
use std::time::Duration;

use dutchman_core::time::Instant;
use serde_json::{json, Value};

use super::face_profile::carried;
use super::{extrude, infer, operation, operation_kind, Context, History};
use crate::verify::Replay;
use crate::work::Budget;

/// Most bodies one step may make together to be told apart.
const MAX_BODIES: usize = 64;

/// Most replays that tell bodies apart, for one history. They have this allowance to themselves.
const MAX_REPLAYS: usize = 16;

/// The time those of one history may take together: what measuring the profiles of a sketch gets.
const TIME: Duration = infer::MEASURE_BUDGET;

/// The replays made to tell bodies apart. A design is mapped several times, mostly with the same
/// steps, so each is kept with what it replayed. The allowance is that of one mapping, and a
/// kept replay uses it up as its first run did: every mapping of the same steps ends the same.
pub(crate) struct Rebuilds {
    known: Vec<Rebuild>,
    asked: usize,
    spent: Duration,
    work: Budget,
}

struct Rebuild {
    features: Vec<Value>,
    params: Vec<Value>,
    sheet_rules: Vec<Value>,
    replay: Option<Replay>,
    took: Duration,
}

impl Default for Rebuilds {
    fn default() -> Self {
        Self {
            known: Vec::new(),
            asked: 0,
            spent: Duration::ZERO,
            work: Self::work(),
        }
    }
}

impl Rebuilds {
    fn work() -> Budget {
        Budget::calls(TIME, "bodies made together")
    }

    /// Gives the next history the whole allowance.
    pub(crate) fn start(&mut self) {
        self.asked = 0;
        self.spent = Duration::ZERO;
        self.work = Self::work();
    }

    /// The replay of `prefix`, from `run` unless it is known. `run` gets the calls and the time
    /// that are left. `None` past the allowance.
    pub(crate) fn of(
        &mut self,
        prefix: &History,
        run: impl FnOnce(&Budget, Duration) -> Option<Replay>,
    ) -> Option<Replay> {
        let left = TIME.saturating_sub(self.spent);
        if self.asked >= MAX_REPLAYS || left.is_zero() {
            return None;
        }
        self.asked = self.asked.saturating_add(1);
        let known = self.known.iter().find(|known| {
            known.features == prefix.features
                && known.params == prefix.params
                && known.sheet_rules == prefix.sheet_rules
        });
        if let Some(known) = known {
            self.spent = self.spent.saturating_add(known.took);
            return known.replay.clone();
        }
        let started = Instant::now();
        let replay = run(&self.work, left);
        let took = started.elapsed();
        self.spent = self.spent.saturating_add(took);
        self.known.push(Rebuild {
            features: prefix.features.clone(),
            params: prefix.params.clone(),
            sheet_rules: prefix.sheet_rules.clone(),
            replay: replay.clone(),
            took,
        });
        replay
    }
}

/// One body the step made.
struct Made {
    id: String,
    /// The name it has, or is to get.
    name: String,
    /// Whether later steps can already use that name.
    bound: bool,
    /// Whether the name is held back in the step's group.
    held: bool,
    /// The solid it is, by position among those the step makes.
    solid: Option<usize>,
}

/// Whether `value` holds one of `ids` anywhere.
pub(super) fn mentions(value: &Value, ids: &BTreeSet<&str>) -> bool {
    match value {
        Value::String(text) => ids.contains(text.as_str()),
        Value::Array(values) => values.iter().any(|value| mentions(value, ids)),
        Value::Object(fields) => fields.values().any(|value| mentions(value, ids)),
        _ => false,
    }
}

/// Whether a step after `feature` picks one of `ids`.
fn picked_later(feature: &Value, ids: &BTreeSet<&str>, ctx: &Context) -> bool {
    let ordinal = |row: &Value| row.get("ordinal").and_then(Value::as_u64);
    let Some(own) = ordinal(feature) else {
        return false;
    };
    !ids.is_empty()
        && ctx
            .arena("features")
            .iter()
            .any(|row| ordinal(row).is_some_and(|at| at > own) && mentions(operation(row), ids))
}

/// Whether the source calls a body of the finished design `name`, so that no other may get it.
fn source_name(name: &str, ctx: &Context) -> bool {
    ctx.arena("bodies")
        .iter()
        .any(|row| row.get("name").and_then(Value::as_str) == Some(name))
}

/// The ids of the steps after `feature` that pick a body of `made` which only now gets a name.
fn picks(feature: &Value, made: &[Made], ctx: &Context) -> Vec<String> {
    let ids: BTreeSet<&str> = made
        .iter()
        .filter(|body| !body.bound && body.solid.is_some())
        .map(|body| body.id.as_str())
        .collect();
    let ordinal = |row: &Value| row.get("ordinal").and_then(Value::as_u64);
    let own = ordinal(feature);
    ctx.arena("features")
        .iter()
        .filter(|row| ordinal(row) > own && mentions(operation(row), &ids))
        .filter_map(|row| row.get("id")?.as_str())
        .map(str::to_owned)
        .collect()
}

/// The first "Body N" for which `free` holds.
fn numbered(free: impl Fn(&str) -> bool) -> Option<String> {
    (1..)
        .map(|next| format!("Body {next}"))
        .find(|candidate| free(candidate))
}

/// Names the bodies `feature` made together after the solids they are, when a later step picks
/// one of them. `feature` was just written as the last of `history`'s features, the first of
/// them at `first`; `unnamed` is whether a body made before it has no name.
pub(super) fn tell_apart(
    feature: &Value,
    first: usize,
    unnamed: bool,
    ctx: &mut Context,
    history: &mut History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) {
    if ctx.target_version < crate::SolidCraftVersion::V0_69_0
        || !matches!(
            operation_kind(feature),
            Some("extrude" | "revolve" | "loft" | "sweep")
        )
    {
        return;
    }
    // One feature has to make all the bodies, or its names are not one list.
    let mut written = history
        .features
        .iter()
        .skip(first)
        .filter(|row| row.get("type").and_then(Value::as_str) != Some("sketch"));
    let (Some(maker), None) = (written.next(), written.next()) else {
        return;
    };
    if maker.get("operation").and_then(Value::as_str) != Some("new_body") {
        return;
    }
    let given: Vec<String> = maker
        .get("body_names")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let step = feature
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let group = ctx.body_groups.iter().find(|group| group.is_of(step));
    if group.is_some_and(|group| group.needs_no_order(ctx)) {
        return;
    }
    let grouped = group.is_some();
    let Some(mut made) = made(feature, &given, ctx) else {
        return;
    };
    let open: BTreeSet<&str> = made
        .iter()
        .filter(|body| !body.bound)
        .map(|body| body.id.as_str())
        .collect();
    let all: BTreeSet<&str> = made.iter().map(|body| body.id.as_str()).collect();
    let opens = picked_later(feature, &open, ctx);
    if !opens && !picked_later(feature, &all, ctx) {
        return;
    }
    // The solids called by the names the step has now come first, as they do now.
    let mut trial = given.clone();
    trial.extend(
        made.iter()
            .map(|body| &body.name)
            .filter(|name| !given.contains(name))
            .cloned(),
    );
    let Some(state) = ctx.states().and_then(|states| states.bodies_after(step)) else {
        return;
    };
    let assumed = check.assumes_match();
    if assumed {
        // Only a body that a replay could show may count as shown.
        for body in &mut made {
            body.solid = trial
                .iter()
                .position(|name| *name == body.name)
                .filter(|_| carried::can_be_found(&state, &body.id));
        }
    } else {
        find(&state, &trial, &mut made, ctx, history, params, check);
    }
    // A group is taken apart as a whole, or left for a Combine of all its bodies.
    if made.iter().all(|body| body.solid.is_none())
        || (grouped && made.iter().any(|body| body.solid.is_none()))
    {
        return;
    }
    // A step whose picked bodies all have a name keeps its names, unless one is on another solid.
    let moved = made.iter().any(|body| {
        body.bound
            && body
                .solid
                .is_some_and(|solid| given.get(solid) != Some(&body.name))
    });
    if !opens && !moved {
        return;
    }
    if assumed {
        check.assumed_picks(picks(feature, &made, ctx));
    }
    let Some(names) = in_order(&mut made, &trial, ctx) else {
        return;
    };
    let Some(fields) = history.features.last_mut().and_then(Value::as_object_mut) else {
        return;
    };
    fields.insert("body_names".to_owned(), json!(names));
    bind(feature, &made, unnamed, ctx);
}

/// The bodies `feature` made, each with the name it has among those `given` to the step, or a
/// free one. `None` when the stored states show no several bodies, or the names don't fit them.
fn made(feature: &Value, given: &[String], ctx: &Context) -> Option<Vec<Made>> {
    let step = feature.get("id").and_then(Value::as_str)?;
    let ids = ctx.states()?.proven_new_bodies(step)?;
    if !(2..=MAX_BODIES).contains(&ids.len()) {
        return None;
    }
    let mut made: Vec<Made> = Vec::with_capacity(ids.len());
    for id in ids {
        let known = ctx
            .named_bodies
            .iter()
            .find(|(known, _)| *known == id)
            .map(|(_, name)| name.clone());
        let free = |name: &str| {
            !ctx.body_name_taken(name)
                && !given.iter().any(|taken| taken == name)
                && !made.iter().any(|body| body.name == name)
        };
        let bound = known.is_some();
        let kept = ctx
            .body_groups
            .iter()
            .find(|group| group.is_of(step))
            .and_then(|group| group.name_of(&id))
            .filter(|_| !bound)
            .cloned();
        let held = kept.is_some();
        let name = known
            .or(kept)
            .or_else(|| {
                ctx.row("bodies", &id)?
                    .get("name")?
                    .as_str()
                    .filter(|name| !name.trim().is_empty() && free(name))
                    .map(str::to_owned)
            })
            .or_else(|| numbered(|name| free(name) && !source_name(name, ctx)))?;
        made.push(Made {
            id,
            name,
            bound,
            held,
            solid: None,
        });
    }
    // Every name the step has must be that of one of these bodies.
    given
        .iter()
        .all(|name| {
            let mut own = made
                .iter()
                .filter(|body| (body.bound || body.held) && body.name == *name);
            own.next().is_some() && own.next().is_none()
        })
        .then_some(made)
        .filter(|made| {
            let named = made.iter().filter(|body| body.bound || body.held);
            named.count() == given.len()
        })
}

/// Finds the solid of each body of the stored `state` after the step on the replay of the history
/// up to it, the step's solids called `trial`. Two bodies found on one solid prove nothing about either.
fn find(
    state: &Value,
    trial: &[String],
    made: &mut [Made],
    ctx: &Context,
    history: &History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) {
    let mut prefix = infer::prefix(history, ctx, params);
    let Some(fields) = prefix.features.last_mut().and_then(Value::as_object_mut) else {
        return;
    };
    fields.insert("body_names".to_owned(), json!(trial));
    let Some(id) = fields.get("id").and_then(Value::as_u64) else {
        return;
    };
    let Some(replay) = check.rebuilt(&prefix, id) else {
        return;
    };
    let solids: Vec<Option<usize>> = made
        .iter()
        .map(|body| {
            let name = carried::stored_body(state, &body.id, &replay)?;
            trial.iter().position(|given| given == name)
        })
        .collect();
    for (body, solid) in made.iter_mut().zip(&solids) {
        let shared = solids.iter().filter(|other| *other == solid).count() > 1;
        body.solid = solid.filter(|_| !shared);
    }
}

/// The names of the step's solids in their order: each solid that was found gets the name of its
/// body. The name of a body that was not found stays where `trial` has it, unless a found body
/// is there; then it goes to a solid that is left. A body that was not found and had no name
/// leaves its source name out, because it could be on the wrong solid.
fn in_order(made: &mut [Made], trial: &[String], ctx: &Context) -> Option<Vec<String>> {
    let places: Vec<Option<usize>> = made
        .iter()
        .map(|body| trial.iter().position(|name| *name == body.name))
        .collect();
    for at in 0..made.len() {
        let taken: Vec<String> = made.iter().map(|body| body.name.clone()).collect();
        let body = made.get_mut(at)?;
        if !body.bound && body.solid.is_none() {
            body.name = numbered(|name| {
                !ctx.body_name_taken(name)
                    && !source_name(name, ctx)
                    && !taken.iter().any(|taken| taken == name)
            })?;
        }
    }
    let mut names: Vec<Option<String>> = vec![None; made.len()];
    for body in made.iter() {
        if let Some(solid) = body.solid {
            *names.get_mut(solid)? = Some(body.name.clone());
        }
    }
    let mut moved = Vec::new();
    for (body, place) in made.iter().zip(places) {
        if body.solid.is_none() {
            let slot = names.get_mut(place?)?;
            if slot.is_none() {
                *slot = Some(body.name.clone());
            } else {
                moved.push(body.name.clone());
            }
        }
    }
    let mut moved = moved.into_iter();
    names
        .into_iter()
        .map(|name| name.or_else(|| moved.next()))
        .collect()
}

/// Lets later steps use the names of the bodies that were found.
fn bind(feature: &Value, made: &[Made], unnamed: bool, ctx: &mut Context) {
    let Some(step) = feature.get("id").and_then(Value::as_str) else {
        return;
    };
    for body in made
        .iter()
        .filter(|body| !body.bound && body.solid.is_some())
    {
        if let Some(row) = ctx.row("bodies", &body.id) {
            if let Some(look) = row.get("color").and_then(extrude::look) {
                ctx.looks.insert(body.name.clone(), look);
            }
            ctx.named_bodies.push((body.id.clone(), body.name.clone()));
        }
        ctx.generated_bodies
            .push(((step.to_owned(), body.id.clone()), body.name.clone()));
    }
    if made.iter().all(|body| body.bound || body.solid.is_some()) {
        ctx.unnamed_bodies = unnamed;
        ctx.body_groups.retain(|group| !group.is_of(step));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use crate::history::face_profile::carried::tests::{replay, Block};
    use crate::testing::{cube, design_feature, designed, native_operation};

    const LEFT: &str = "synthetic:left:body#0";
    const RIGHT: &str = "synthetic:right:body#0";

    fn step(n: usize) -> String {
        format!("test:design:feature#{n}")
    }

    /// A design of two steps that each make two blocks, 10 mm a side: `left` and `right`, then
    /// `low` and `up`. The states after both are stored.
    fn blocks() -> dutchman_core::Model {
        let mut source = designed(
            cube(),
            (1..=4)
                .map(|n| design_feature(n, &format!("Step {n}"), native_operation()))
                .collect(),
            vec![],
            vec![],
        );
        let mut wire = dutchman_core::ir_wire::to_value(&source.ir).unwrap();
        let scope = wire["design"]["scopes"][0]["definition"].clone();
        let block = cadmpeg_ir::examples::unit_cube().unwrap();
        let block = serde_json::to_value(&block.geometry).unwrap();
        let add = |records: &mut Value, name: &str, x: f64| {
            let own = format!("synthetic:{name}:");
            let text = block.to_string().replace("synthetic:cube:", &own);
            let mut more: Value = serde_json::from_str(&text).unwrap();
            more["bodies"][0]["transform"] = json!([
                [1.0, 0.0, 0.0, x],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0]
            ]);
            for (arena, rows) in more.as_object().unwrap() {
                if let (Some(all), Some(rows)) = (records[arena].as_array_mut(), rows.as_array()) {
                    all.extend(rows.clone());
                }
            }
        };
        let mut records = block.clone();
        for rows in records.as_object_mut().unwrap().values_mut() {
            *rows = json!([]);
        }
        add(&mut records, "left", -50.0);
        add(&mut records, "right", 50.0);
        let first = records.clone();
        add(&mut records, "low", 100.0);
        add(&mut records, "up", 200.0);
        wire["design"]["evaluations"] =
            json!([(1, first), (2, records)].map(|(n, records)| json!({
                "id": format!("test:design:evaluation#{n}"), "scope": scope, "status": "current",
                "of": {"kind": "state", "value": {"kind": "after",
                    "value": {"kind": "feature", "value": step(n)}}},
                "content": {"base": {"kind": "empty"}, "delta": {"records": records, "removed": [],
                    "names": [], "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}
            })));
        *source.ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
        source
    }

    /// The rows of [`blocks`]: the step `n` lists `outputs`, and a later step picks `picked`.
    fn rows(outputs: &[&str], picked: &[&str]) -> Value {
        let row = |n: usize, outputs: &[&str], bodies: &[&str]| {
            json!({"id": step(n), "ordinal": n, "outputs": outputs, "definition": {
                "kind": "operation", "value": {"kind": "extrude", "value": {"bodies": bodies}}}})
        };
        let bodies: Vec<Value> = outputs
            .iter()
            .map(|id| json!({"id": id, "name": "Kept"}))
            .collect();
        json!({"features": [row(1, outputs, &[]), row(2, &[], &[]), row(3, &[], picked)],
            "bodies": bodies})
    }

    /// Rebuilds the solids of the last feature in the order of their X positions here, called
    /// what that feature calls them, and counts the replays.
    struct Solids(Vec<f64>, usize);

    impl infer::Host for Solids {
        fn fit(
            &mut self,
            _: &History,
            _: Option<&[crate::verify::StoredBody]>,
            _: bool,
            _: bool,
        ) -> infer::Fit {
            infer::Fit::Unknown
        }

        fn rebuilt(&mut self, prefix: &History, after: u64) -> Option<Replay> {
            self.1 += 1;
            let last = prefix.features.last().unwrap();
            assert_eq!(last["id"], after);
            let blocks: Vec<[Block<'_>; 1]> = self
                .0
                .iter()
                .map(|x| [("", [*x, 0.0, 0.0], [x + 10.0, 10.0, 10.0])])
                .collect();
            let bodies: Vec<(&str, &[Block<'_>])> = blocks
                .iter()
                .enumerate()
                .map(|(at, block)| (last["body_names"][at].as_str().unwrap(), block.as_slice()))
                .collect();
            Some(replay(&bodies))
        }
    }

    /// Writes the step `n` of `model` as an extrude and tells its bodies apart.
    fn write(
        n: usize,
        model: &Value,
        ctx: &mut Context,
        history: &mut History,
        check: &mut infer::Check<'_>,
    ) -> Value {
        let feature = &model["features"][n - 1];
        let first = history.features.len();
        let unnamed = ctx.unnamed_bodies;
        let names = extrude::body_names(feature, ctx, "new_body");
        let mut made = json!({"id": n, "type": "extrude", "operation": "new_body"});
        if let Some(names) = names {
            made["body_names"] = json!(names);
        }
        history.features.push(made);
        tell_apart(feature, first, unnamed, ctx, history, &[], check);
        history.features[first]["body_names"].clone()
    }

    fn context<'a>(source: &'a dutchman_core::Model, model: &'a Value) -> Context<'a> {
        let mut ctx = Context::testing(model);
        ctx.set_source(source);
        ctx.target_version = crate::SolidCraftVersion::V0_69_0;
        ctx
    }

    /// The name a later step finds the body `id` by.
    fn name(ctx: &Context, id: &str) -> Option<String> {
        let named = ctx.named_bodies.iter().map(|(known, name)| (known, name));
        let made = ctx
            .generated_bodies
            .iter()
            .map(|((_, known), name)| (known, name));
        let mut found = named
            .chain(made)
            .filter(|(known, _)| *known == id)
            .map(|(_, name)| name.clone());
        found.next()
    }

    #[test]
    fn bodies_made_together_get_the_names_of_the_solids_they_are() {
        let source = blocks();
        let model = rows(&[], &[RIGHT]);
        for (solids, names) in [
            ([-50.0, 50.0], ["Body 1", "Body 2"]),
            ([50.0, -50.0], ["Body 2", "Body 1"]),
        ] {
            let mut ctx = context(&source, &model);
            let mut check = Solids(solids.to_vec(), 0);
            let written = write(1, &model, &mut ctx, &mut History::default(), &mut check);
            assert_eq!(written, json!(names));
            assert_eq!(name(&ctx, LEFT).unwrap(), "Body 1");
            assert_eq!(name(&ctx, RIGHT).unwrap(), "Body 2");
            assert!(!ctx.unnamed_bodies);
        }
    }

    #[test]
    fn a_name_the_step_gives_now_stays_and_only_a_contradicted_one_moves() {
        let source = blocks();
        // The outputs name the left body alone; the right one is picked too.
        let model = rows(&[LEFT], &[LEFT, RIGHT]);
        for (solids, names) in [
            (vec![-50.0, 50.0], json!(["Kept", "Body 1"])),
            (vec![50.0, -50.0], json!(["Body 1", "Kept"])),
            // The left body is not found, and the only other solid is not the right one.
            (vec![-30.0, 50.0], json!(["Kept", "Body 1"])),
        ] {
            let mut ctx = context(&source, &model);
            let mut check = Solids(solids, 0);
            let written = write(1, &model, &mut ctx, &mut History::default(), &mut check);
            assert_eq!(written, names);
            assert_eq!(name(&ctx, LEFT).unwrap(), "Kept");
            assert_eq!(name(&ctx, RIGHT).unwrap(), "Body 1");
        }
        // Without a pick of the unnamed body, a name on the right solid changes nothing.
        let model = rows(&[LEFT], &[LEFT]);
        for (solids, names) in [
            ([-50.0, 50.0], json!(["Kept"])),
            ([50.0, -50.0], json!(["Body 1", "Kept"])),
        ] {
            let mut ctx = context(&source, &model);
            let mut check = Solids(solids.to_vec(), 0);
            let written = write(1, &model, &mut ctx, &mut History::default(), &mut check);
            assert_eq!(written, names);
        }
    }

    #[test]
    fn without_a_replay_every_body_keeps_what_it_has() {
        let source = blocks();
        for (outputs, names, unnamed) in [
            (vec![LEFT], json!(["Kept"]), false),
            (vec![], Value::Null, true),
        ] {
            let model = rows(&outputs, &[LEFT, RIGHT]);
            let mut ctx = context(&source, &model);
            let mut check = infer::Unmeasured;
            let written = write(1, &model, &mut ctx, &mut History::default(), &mut check);
            assert_eq!(written, names);
            assert_eq!(name(&ctx, LEFT).is_some(), !unnamed);
            assert_eq!(name(&ctx, RIGHT), None);
            assert_eq!(ctx.unnamed_bodies, unnamed);
        }
    }

    #[test]
    fn a_solid_that_fits_no_body_names_none() {
        let source = blocks();
        let model = rows(&[], &[LEFT, RIGHT]);
        // One solid of the two is somewhere else, then both.
        for (solids, right) in [([-30.0, 50.0], Some("Body 2")), ([-30.0, 30.0], None)] {
            let mut ctx = context(&source, &model);
            let mut check = Solids(solids.to_vec(), 0);
            write(1, &model, &mut ctx, &mut History::default(), &mut check);
            assert_eq!(name(&ctx, LEFT), None);
            assert_eq!(name(&ctx, RIGHT).as_deref(), right);
            assert!(ctx.unnamed_bodies);
        }
    }

    #[test]
    fn each_step_is_told_apart_before_the_next_is_written() {
        let source = blocks();
        let (low, up) = ("synthetic:low:body#0", "synthetic:up:body#0");
        let model = rows(&[], &[RIGHT, low]);
        let mut ctx = context(&source, &model);
        let mut history = History::default();
        let mut check = Solids(vec![50.0, -50.0], 0);
        write(1, &model, &mut ctx, &mut history, &mut check);
        check.0 = vec![200.0, 100.0];
        write(2, &model, &mut ctx, &mut history, &mut check);
        assert_eq!(check.1, 2);
        assert_eq!(
            history.features[0]["body_names"],
            json!(["Body 2", "Body 1"])
        );
        assert_eq!(
            history.features[1]["body_names"],
            json!(["Body 4", "Body 3"])
        );
        for (id, expected) in [
            (LEFT, "Body 1"),
            (RIGHT, "Body 2"),
            (low, "Body 3"),
            (up, "Body 4"),
        ] {
            assert_eq!(name(&ctx, id).unwrap(), expected);
        }
    }

    #[test]
    fn a_step_whose_bodies_no_later_step_picks_is_not_replayed() {
        let source = blocks();
        let model = rows(&[], &["another body"]);
        let mut ctx = context(&source, &model);
        let mut check = Solids(vec![-50.0, 50.0], 0);
        let written = write(1, &model, &mut ctx, &mut History::default(), &mut check);
        assert_eq!((written, check.1), (Value::Null, 0));
        assert!(ctx.unnamed_bodies);
    }

    fn asked(features: Value, params: Value) -> History {
        History {
            features: features.as_array().unwrap().clone(),
            params: params.as_array().unwrap().clone(),
            ..History::default()
        }
    }

    #[test]
    fn every_mapping_has_the_whole_allowance_and_finds_the_kept_replays() {
        let mut rebuilds = Rebuilds::default();
        let runs = std::cell::Cell::new(0);
        let run = |_: &Budget, _: Duration| {
            runs.set(runs.get() + 1);
            Some(Replay::default())
        };
        let step = |n: usize| asked(json!([{"id": n}]), json!([]));
        for _ in 0..2 {
            rebuilds.start();
            for n in 0..MAX_REPLAYS {
                assert!(rebuilds.of(&step(n), run).is_some());
            }
            assert!(rebuilds.of(&step(MAX_REPLAYS), run).is_none());
            assert_eq!(runs.get(), MAX_REPLAYS);
        }
        // A later mapping with other steps, or other parameters, is replayed anew.
        rebuilds.start();
        assert!(rebuilds.of(&step(MAX_REPLAYS), run).is_some());
        let other = asked(json!([{"id": 0}]), json!([{"name": "d1"}]));
        assert!(rebuilds.of(&other, run).is_some());
        assert_eq!(runs.get(), MAX_REPLAYS + 2);
    }

    #[test]
    fn the_replays_of_one_history_share_their_calls_and_their_time() {
        let mut rebuilds = Rebuilds::default();
        let step = |n: usize| asked(json!([{"id": n}]), json!([]));
        rebuilds.of(&step(0), |work, time| {
            assert_eq!(time, TIME);
            while work.charge().is_ok() {}
            None
        });
        rebuilds.of(&step(1), |work, time| {
            assert!(time <= TIME && work.charge().is_err());
            None
        });
        rebuilds.spent = TIME;
        assert!(rebuilds
            .of(&step(2), |_, _| Some(Replay::default()))
            .is_none());
        rebuilds.start();
        assert!(rebuilds
            .of(&step(2), |work, _| work
                .charge()
                .ok()
                .map(|()| Replay::default()))
            .is_some());
    }

    #[test]
    fn a_name_that_was_not_found_keeps_its_place() {
        let model = json!({});
        let ctx = Context::testing(&model);
        let body = |id: &str, name: &str, bound: bool, solid: Option<usize>| Made {
            id: id.to_owned(),
            name: name.to_owned(),
            bound,
            held: false,
            solid,
        };
        let trial = ["P", "Q", "C"].map(str::to_owned);
        // The bodies come by their ids, where 10 is before 9.
        for (solid, names) in [(2, ["P", "Q", "C"]), (0, ["C", "Q", "P"])] {
            let mut made = [
                body("b#10", "Q", true, None),
                body("b#9", "P", true, None),
                body("c#1", "C", false, Some(solid)),
            ];
            assert_eq!(in_order(&mut made, &trial, &ctx).unwrap(), names);
        }
    }

    /// The rows of [`blocks`] with a step that picks `picked`, and then a join of both bodies of
    /// the first step.
    fn joined_later(picked: &[&str]) -> Value {
        let mut model = rows(&[], picked);
        let body =
            |id: &str| json!({"kind": "historical", "value": {"state": "s", "bodies": [id]}});
        model["features"].as_array_mut().unwrap().push(json!({
            "id": step(4), "ordinal": 4, "outputs": [], "definition": {"kind": "operation",
                "value": {"kind": "combine", "value": {"op": "join", "keep_tools": false,
                    "operands": {"target": body(LEFT), "tools": body(RIGHT)}}}}}));
        let member = |id: &str| json!({"kind": "body", "id": id});
        model["feature_result_topologies"] = json!([{"id": "r", "output_of": step(1),
            "members": [member(LEFT), member(RIGHT)]}]);
        model
    }

    #[test]
    fn a_combine_of_all_the_bodies_needs_no_replay_and_a_pick_before_it_does() {
        let source = blocks();
        let names = json!(["Body 1", "Body 2"]);
        for (picked, solids, asked, written) in [
            (vec![], [50.0, -50.0], 0, names.clone()),
            (vec![LEFT], [50.0, -50.0], 1, json!(["Body 2", "Body 1"])),
            // One of the two is not shown: the Combine can still take both.
            (vec![LEFT], [-50.0, 30.0], 1, names),
        ] {
            let model = joined_later(&picked);
            let mut ctx = context(&source, &model);
            let mut check = Solids(solids.to_vec(), 0);
            let found = write(1, &model, &mut ctx, &mut History::default(), &mut check);
            assert_eq!(check.1, asked);
            let apart = found == json!(["Body 2", "Body 1"]);
            assert_eq!(found, written);
            assert_eq!(name(&ctx, LEFT).is_some(), apart);
            assert_eq!(ctx.body_groups.is_empty(), apart);
            assert_eq!(ctx.unnamed(), !apart);
        }
    }

    #[test]
    fn a_new_name_is_not_that_of_another_body_of_the_source() {
        let source = blocks();
        let mut model = rows(&[], &[LEFT, RIGHT]);
        model["bodies"] = json!([{"id": "later", "name": "Body 1"}]);
        let mut ctx = context(&source, &model);
        let mut check = Solids(vec![-50.0, 50.0], 0);
        let written = write(1, &model, &mut ctx, &mut History::default(), &mut check);
        assert_eq!(written, json!(["Body 2", "Body 3"]));
    }

    /// Takes every candidate without measuring, and keeps the steps that depend on it.
    struct Planned(Vec<String>);

    impl infer::Host for Planned {
        fn assumes_match(&self) -> bool {
            true
        }

        fn assumed_picks(&mut self, steps: Vec<String>) {
            self.0.extend(steps);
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

    #[test]
    fn a_plan_says_which_steps_need_the_replay() {
        let source = blocks();
        let model = rows(&[], &[RIGHT]);
        let mut ctx = context(&source, &model);
        let mut check = Planned(Vec::new());
        write(1, &model, &mut ctx, &mut History::default(), &mut check);
        assert_eq!(name(&ctx, RIGHT).unwrap(), "Body 2");
        assert_eq!(check.0, [step(3)]);
    }

    #[test]
    fn a_body_without_a_flat_face_can_not_be_found() {
        let corner = |x: f64, y: f64| json!({"x": x, "y": y, "z": 0.0});
        let edge = |a: Value, b: Value, mid: Value| json!({"edge": "e", "faces": ["f"], "start": a, "end": b, "interior": mid});
        let state = |kind: &str| {
            json!({"face_owners": [{"face": "f", "body": "b"}],
                "face_geometry": [{"face": "f", "surface": {"kind": kind}}],
                "edge_geometry": [
                    edge(corner(0.0, 0.0), corner(4.0, 0.0), corner(2.0, 0.0)),
                    edge(corner(4.0, 0.0), corner(0.0, 4.0), corner(2.0, 2.0)),
                    edge(corner(0.0, 4.0), corner(0.0, 0.0), corner(0.0, 2.0))]})
        };
        assert!(carried::can_be_found(&state("plane"), "b"));
        assert!(!carried::can_be_found(&state("plane"), "other"));
        // Two tori of one revolve have only this kind of face.
        assert!(!carried::can_be_found(&state("torus"), "b"));
    }
}
