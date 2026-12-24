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

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::face_profile::carried;
use super::{extrude, infer, operation, operation_kind, Context, History};
use crate::verify::Replay;

/// Most bodies one step may make together to be told apart.
const MAX_BODIES: usize = 64;

/// Most replays that tell bodies apart, for one history. They have this allowance to themselves.
const MAX_REPLAYS: usize = 16;

/// The replays made to tell bodies apart. A design is mapped several times, mostly with the same
/// steps, so each is kept with the features it replayed.
#[derive(Default)]
pub(crate) struct Rebuilds(Vec<(Vec<Value>, Option<Replay>)>);

impl Rebuilds {
    /// The replay of `features`, from `run` unless it is known. `None` past the allowance.
    pub(crate) fn of(
        &mut self,
        features: &[Value],
        run: impl FnOnce() -> Option<Replay>,
    ) -> Option<Replay> {
        if let Some((_, replay)) = self.0.iter().find(|(known, _)| known == features) {
            return replay.clone();
        }
        if self.0.len() >= MAX_REPLAYS {
            return None;
        }
        let replay = run();
        self.0.push((features.to_vec(), replay.clone()));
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
    /// The solid it is, by position among those the step makes.
    solid: Option<usize>,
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
    if check.assumes_match() {
        for body in &mut made {
            body.solid = trial.iter().position(|name| *name == body.name);
        }
    } else {
        find(feature, &trial, &mut made, ctx, history, params, check);
    }
    if made.iter().all(|body| body.solid.is_none()) {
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
    let Some(names) = in_order(&mut made, ctx) else {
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
        let name = known
            .or_else(|| {
                ctx.row("bodies", &id)?
                    .get("name")?
                    .as_str()
                    .filter(|name| !name.trim().is_empty() && free(name))
                    .map(str::to_owned)
            })
            .or_else(|| numbered(free))?;
        made.push(Made {
            id,
            name,
            bound,
            solid: None,
        });
    }
    // Every name the step has must be that of one of these bodies.
    given
        .iter()
        .all(|name| {
            let mut own = made.iter().filter(|body| body.bound && body.name == *name);
            own.next().is_some() && own.next().is_none()
        })
        .then_some(made)
        .filter(|made| made.iter().filter(|body| body.bound).count() == given.len())
}

/// Finds the solid of each body on the replay of the history up to the step, its solids called
/// `trial`. Two bodies found on one solid prove nothing about either.
fn find(
    feature: &Value,
    trial: &[String],
    made: &mut [Made],
    ctx: &Context,
    history: &History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) {
    let state = feature
        .get("id")
        .and_then(Value::as_str)
        .and_then(|step| ctx.states()?.bodies_after(step));
    let Some(state) = state else {
        return;
    };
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
            let name = carried::stored_body(&state, &body.id, &replay)?;
            trial.iter().position(|given| given == name)
        })
        .collect();
    for (body, solid) in made.iter_mut().zip(&solids) {
        let shared = solids.iter().filter(|other| *other == solid).count() > 1;
        body.solid = solid.filter(|_| !shared);
    }
}

/// The names of the step's solids in their order: each solid that was found gets the name of its
/// body. The others get the names left, in the order of the bodies; a body that was not found and
/// had no name leaves its source name out, because it could be on the wrong solid.
fn in_order(made: &mut [Made], ctx: &Context) -> Option<Vec<String>> {
    for at in 0..made.len() {
        let taken: Vec<String> = made.iter().map(|body| body.name.clone()).collect();
        let body = made.get_mut(at)?;
        if !body.bound && body.solid.is_none() {
            body.name = numbered(|name| {
                !ctx.body_name_taken(name) && !taken.iter().any(|taken| taken == name)
            })?;
        }
    }
    let mut left = made
        .iter()
        .filter(|body| body.solid.is_none())
        .map(|body| &body.name);
    (0..made.len())
        .map(|solid| {
            made.iter()
                .find(|body| body.solid == Some(solid))
                .map(|body| &body.name)
                .or_else(|| left.next())
                .cloned()
        })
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

    #[test]
    fn the_replays_are_kept_and_have_an_allowance_of_their_own() {
        let mut rebuilds = Rebuilds::default();
        let runs = std::cell::Cell::new(0);
        let mut ask = |n: usize| {
            rebuilds.of(&[json!({"id": n})], || {
                runs.set(runs.get() + 1);
                Some(Replay::default())
            })
        };
        for n in 0..MAX_REPLAYS {
            assert!(ask(n).is_some() && ask(n).is_some());
        }
        assert!(ask(MAX_REPLAYS).is_none());
        assert!(ask(0).is_some());
        assert_eq!(runs.get(), MAX_REPLAYS);
    }
}
