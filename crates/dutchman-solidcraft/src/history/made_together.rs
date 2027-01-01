//! Bodies one step made together, told apart on SolidCraft's replay.
//!
//! A step can make several bodies at once. The source gives each an id, and SolidCraft names its
//! solids in an order of its own, so nothing the step states says which solid has which id.
//! When a later step picks one of these bodies, the history up to the step that made them is
//! replayed right after that step is written ([`tell_apart`]). The source stores the bodies as
//! the step left them, so the replay can show which solid each of them is
//! ([`carried::stored_body`]). The names are put in that order before any later step is mapped,
//! measured or proven.
//!
//! A body the replay does not show keeps what it had without this: its name, where the step's
//! outputs give it one, or none. Without a SolidCraft to ask, that holds for every body. Where the
//! replay shows that the step's names are on the wrong solids, a body it does not show loses its
//! name ([`unbind`]), unless it is the only one left.
//!
//! A cut can also leave a body in several pieces. SolidCraft keeps the name of the body on one
//! of them and the step names the others, so a piece a later step picks is found the same way. The
//! source can keep the body on another piece, so that is asked too when a later step picks it.
//! A Split Body can leave several pieces on one side of its plane, which does not tell those apart.
//! When a later step picks a piece, each of them is found on such a replay too ([`tell_split`]).
//!
//! Bodies that only a Combine of all of them uses need no order ([`super::body_groups`]) and no
//! replay. Their names stay held back in their group when a replay does not show all of them.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use dutchman_core::time::Instant;
use serde_json::{json, Value};

use super::face_profile::carried;
use super::{body_groups, extrude, infer, operation, operation_kind, Context, History};
use crate::verify::Replay;
use crate::work::Budget;

/// Most bodies one step may make together to be told apart.
const MAX_BODIES: usize = 64;

/// Most replays that tell bodies apart, for one history. They have this allowance to themselves.
const MAX_REPLAYS: usize = 16;

/// Most replays that find the pieces of cuts and splits, for one history. They are allowed on top,
/// so that no step whose bodies are told apart goes without its replay because of them.
const MAX_PIECE_REPLAYS: usize = 8;

/// The time those of one history may take together: what measuring the profiles of a sketch gets.
const TIME: Duration = infer::MEASURE_BUDGET;

/// The time the replays of [`MAX_PIECE_REPLAYS`] may take together.
const PIECE_TIME: Duration = Duration::from_secs(60);

/// Most replays that show which piece of a cut body keeps its name, where later steps pick no other
/// piece, for one history. They are allowed on top too: most only confirm the name.
const MAX_KEPT_REPLAYS: usize = 4;

/// The time the replays of [`MAX_KEPT_REPLAYS`] may take together.
const KEPT_TIME: Duration = Duration::from_secs(30);

/// Why nothing was replayed, or no body shown, as the end of the reason a later step stops with.
pub(crate) const CHECKS_OFF: &str =
    "verification is turned off; turn it on so that a SolidCraft replay can show it";
pub(crate) const NOT_ASKED: &str = "only a SolidCraft replay while converting can show it";
const USED_UP: &str =
    "the SolidCraft replays allowed for telling such bodies apart ran out first, \
     and more of them are not supported yet";
const NOT_REBUILT: &str = "SolidCraft could not replay the history up to that step to show it";
const NOT_SHOWN: &str = "a SolidCraft replay did not show it either";
const NOT_YET: &str = "telling the bodies of that step apart is not supported yet";
const NAMED_PIECE: &str = "SolidCraft leaves the divided body's name on another piece than the \
     source does, and one of the two has a name of its own there, which is not supported yet";
const MOVED: &str = "SolidCraft leaves the divided body's name on another piece than the source \
     does, and the replay did not show which piece is the body itself";
const DIVIDED_GONE: &str = "the source keeps no piece as the divided body, and SolidCraft leaves \
     that body's name on a piece with a name of its own there, which is not supported yet";

/// Which allowance of a history a replay counts against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Allowed {
    /// That of the bodies one step made together.
    MadeTogether,
    /// That of the pieces of cuts and splits, and of bodies made together in a state too large to
    /// read whole.
    Pieces,
    /// That of the pieces that keep the names of cut bodies.
    Kept,
}

/// What is left of one allowance.
struct Allowance {
    most: usize,
    time: Duration,
    asked: usize,
    spent: Duration,
    work: Budget,
}

impl Allowance {
    fn new(most: usize, time: Duration) -> Self {
        Self {
            most,
            time,
            asked: 0,
            spent: Duration::ZERO,
            work: Budget::calls(time, "bodies made together"),
        }
    }
}

/// The replays made to tell bodies apart. A design is mapped several times, mostly with the same
/// steps, so each is kept with what it replayed. The allowance is that of one mapping, and a
/// kept replay uses it up as its first run did: every mapping of the same steps ends the same.
pub(crate) struct Rebuilds {
    known: Vec<Rebuild>,
    together: Allowance,
    pieces: Allowance,
    kept: Allowance,
}

struct Rebuild {
    features: Vec<Value>,
    params: Vec<Value>,
    sheet_rules: Vec<Value>,
    replay: Result<Replay, String>,
    took: Duration,
}

impl Default for Rebuilds {
    fn default() -> Self {
        Self {
            known: Vec::new(),
            together: Allowance::new(MAX_REPLAYS, TIME),
            pieces: Allowance::new(MAX_PIECE_REPLAYS, PIECE_TIME),
            kept: Allowance::new(MAX_KEPT_REPLAYS, KEPT_TIME),
        }
    }
}

impl Rebuilds {
    /// Gives the next history the whole allowance.
    pub(crate) fn start(&mut self) {
        self.together = Allowance::new(MAX_REPLAYS, TIME);
        self.pieces = Allowance::new(MAX_PIECE_REPLAYS, PIECE_TIME);
        self.kept = Allowance::new(MAX_KEPT_REPLAYS, KEPT_TIME);
    }

    /// The replay of `prefix`, from `run` unless it is known. `run` gets the calls and the time
    /// that are left of `allowed`. `Err` says why there is none, as past that allowance.
    pub(crate) fn of(
        &mut self,
        allowed: Allowed,
        prefix: &History,
        run: impl FnOnce(&Budget, Duration) -> Option<Replay>,
    ) -> Result<Replay, String> {
        let own = match allowed {
            Allowed::MadeTogether => &mut self.together,
            Allowed::Pieces => &mut self.pieces,
            Allowed::Kept => &mut self.kept,
        };
        let left = own.time.saturating_sub(own.spent);
        if own.asked >= own.most || left.is_zero() {
            return Err(USED_UP.to_owned());
        }
        own.asked = own.asked.saturating_add(1);
        let known = self.known.iter().find(|known| {
            known.features == prefix.features
                && known.params == prefix.params
                && known.sheet_rules == prefix.sheet_rules
        });
        if let Some(known) = known {
            own.spent = own.spent.saturating_add(known.took);
            return known.replay.clone();
        }
        let started = Instant::now();
        let replay = run(&own.work, left);
        let took = started.elapsed();
        own.spent = own.spent.saturating_add(took);
        let replay = replay.ok_or_else(|| {
            let used_up = own.spent >= own.time || own.work.refusal().is_some();
            let why = if used_up { USED_UP } else { NOT_REBUILT };
            why.to_owned()
        });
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

/// Whether a step after `feature` that is not suppressed picks one of `ids`.
pub(super) fn picked_later(feature: &Value, ids: &BTreeSet<&str>, ctx: &Context) -> bool {
    let ordinal = |row: &Value| row.get("ordinal").and_then(Value::as_u64);
    let Some(own) = ordinal(feature) else {
        return false;
    };
    // Read once for all steps: a design can have many.
    let last = ctx.last_picks.get_or_init(|| {
        let mut last = BTreeMap::new();
        for row in ctx.arena("features") {
            let live = row.get("suppressed").and_then(Value::as_bool) != Some(true);
            if let Some(at) = ordinal(row).filter(|_| live) {
                note_ids(operation(row), at, &mut last);
            }
        }
        last
    });
    ids.iter()
        .any(|id| last.get(*id).is_some_and(|picked| *picked > own))
}

/// Notes `at`, where it is later, for each text `value` holds anywhere.
fn note_ids<'a>(value: &'a Value, at: u64, last: &mut BTreeMap<&'a str, u64>) {
    match value {
        Value::String(text) => {
            let known = last.entry(text.as_str()).or_insert(at);
            *known = at.max(*known);
        }
        Value::Array(values) => values.iter().for_each(|value| note_ids(value, at, last)),
        Value::Object(fields) => fields.values().for_each(|value| note_ids(value, at, last)),
        _ => {}
    }
}

/// Whether the source calls a body of the finished design `name`, so that no other may get it.
pub(super) fn source_name(name: &str, ctx: &Context) -> bool {
    ctx.arena("bodies")
        .iter()
        .any(|row| row.get("name").and_then(Value::as_str) == Some(name))
}

/// The ids of the steps after `feature` that pick a body of `made` which only now gets a name.
/// A Combine of all the bodies of a group works without one.
fn picks(feature: &Value, made: &[Made], grouped: bool, ctx: &Context) -> Vec<String> {
    let all: Vec<&str> = made.iter().map(|body| body.id.as_str()).collect();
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
        .filter(|row| !grouped || !body_groups::takes_all(row, &all))
        .filter_map(|row| row.get("id")?.as_str())
        .map(str::to_owned)
        .collect()
}

/// The first "Body N" for which `free` holds.
pub(super) fn numbered(free: impl Fn(&str) -> bool) -> Option<String> {
    (1..)
        .map(|next| format!("Body {next}"))
        .find(|candidate| free(candidate))
}

/// Whether the bodies the step `feature` makes can be told apart.
fn told_apart(feature: &Value) -> bool {
    match operation_kind(feature) {
        Some("extrude" | "revolve" | "loft" | "sweep") => true,
        Some("pattern") => super::pattern::repeats_bodies(operation(feature)),
        Some("split_body") => super::of_fusion(feature),
        _ => false,
    }
}

/// Why nothing shows which of the bodies the step `step` made together is which.
pub(super) fn untold(step: &str, ctx: &Context) -> String {
    if !ctx.row("features", step).is_some_and(told_apart) {
        return NOT_YET.to_owned();
    }
    if ctx.target_version < crate::SolidCraftVersion::V0_69_0 {
        return "telling them apart needs SolidCraft 0.69 or newer; choose a newer target"
            .to_owned();
    }
    let why = ctx.untold.get(step);
    why.cloned().unwrap_or_else(|| NOT_YET.to_owned())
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
    if ctx.target_version < crate::SolidCraftVersion::V0_69_0 || !told_apart(feature) {
        return;
    }
    if operation_kind(feature) == Some("split_body") {
        return tell_split(feature, unnamed, ctx, history, params, check);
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
    // A pattern of bodies adds its copies as new bodies. SolidCraft has to make as many as the
    // source, or a solid without a name stays unnoticed.
    let copies = super::pattern::copies(maker);
    match maker.get("operation").and_then(Value::as_str) {
        Some("new_body") => {}
        None if copies.is_some() => {}
        Some("cut") if super::of_fusion(feature) => {
            return tell_pieces(feature, ctx, history, params, check)
        }
        _ => return,
    }
    let given: Vec<String> = maker
        .get("body_names")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        // The entry of a place a pattern skips.
        .filter(|name| !name.is_empty())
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
    if copies.is_some_and(|copies| copies != made.len()) {
        return;
    }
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
    let Some((state, allowed)) = stored_after(step, &all, ctx) else {
        return;
    };
    let assumed = check.assumes_match();
    // Whether the step makes as many solids as the source lists bodies.
    let mut complete = true;
    if assumed {
        // Only a body that a replay could show may count as shown.
        for body in &mut made {
            body.solid = trial
                .iter()
                .position(|name| *name == body.name)
                .filter(|_| carried::can_be_found(&state, &body.id));
        }
    } else {
        match find(
            &state, allowed, &trial, &mut made, ctx, history, params, check,
        ) {
            Ok(counted) => complete = counted,
            Err(why) => {
                ctx.untold.insert(step.to_owned(), why);
                return;
            }
        }
        if made.iter().any(|body| body.solid.is_none()) {
            ctx.untold.insert(step.to_owned(), NOT_SHOWN.to_owned());
        }
    }
    // A group is taken apart as a whole, or left for a Combine of all its bodies.
    if made.iter().all(|body| body.solid.is_none())
        || (grouped && made.iter().any(|body| body.solid.is_none()))
    {
        return;
    }
    // A step whose picked bodies all have a name keeps its names, unless one is on another solid.
    let contradicted = made.iter().any(|body| {
        body.solid.is_some_and(|solid| match given.get(solid) {
            Some(name) => !body.held && *name != body.name,
            None => body.bound,
        })
    });
    if !opens && !contradicted {
        return;
    }
    if assumed {
        check.assumed_picks(picks(feature, &made, grouped, ctx));
    }
    if contradicted {
        unbind(step, &mut made, complete, ctx);
    }
    if grouped {
        let pattern = operation_kind(feature) == Some("pattern");
        own_names(&mut made, pattern, ctx);
    }
    let Some(names) = in_order(&mut made, &trial, ctx) else {
        return;
    };
    let Some(maker) = history.features.last_mut() else {
        return;
    };
    let names = super::pattern::placed_names(maker, &names);
    let Some(fields) = maker.as_object_mut() else {
        return;
    };
    fields.insert("body_names".to_owned(), json!(names));
    bind(feature, &made, unnamed || !complete, ctx);
}

/// Names the pieces the cut `feature` left of a body, when a later step picks one that is a new
/// body in the source, or the cut body itself and SolidCraft leaves its name on another piece. The
/// cut was just written as the last of `history`'s features.
fn tell_pieces(
    feature: &Value,
    ctx: &mut Context,
    history: &mut History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) {
    let Some(step) = feature.get("id").and_then(Value::as_str) else {
        return;
    };
    let Some(new) = ctx
        .states()
        .and_then(|states| states.proven_new_bodies(step))
        .filter(|new| (1..=MAX_BODIES).contains(&new.len()))
    else {
        return;
    };
    let ids: BTreeSet<&str> = new.iter().map(String::as_str).collect();
    if new.iter().any(|id| known_name(id, ctx).is_some()) {
        return;
    }
    let wanted = with_cut_bodies(&ids, history, ctx);
    let picks_new = picked_later(feature, &ids, ctx);
    if !picks_new {
        // The bodies the source says it cuts, as the written cut can state none.
        let cut = stated_targets(step, ctx);
        let kept: BTreeSet<&str> = wanted
            .iter()
            .filter(|id| cut.as_ref().is_none_or(|cut| cut.contains(*id)))
            .copied()
            .collect();
        // Without a replay nothing says that the cut body's name is on another piece.
        if check.assumes_match() || !picked_later(feature, &kept, ctx) {
            return;
        }
    }
    let Some((state, _)) = stored_after(step, &wanted, ctx) else {
        return;
    };
    let mut trial: Vec<String> = Vec::with_capacity(new.len());
    for _ in &new {
        let Some(name) = numbered(|name| {
            !ctx.body_name_taken(name)
                && !source_name(name, ctx)
                && !trial.iter().any(|taken| taken == name)
        }) else {
            return;
        };
        trial.push(name);
    }
    let assumed = check.assumes_match();
    let places: Option<Vec<Piece>> = if assumed {
        // Only pieces that a replay could show may count as shown.
        new.iter()
            .all(|id| carried::can_be_found(&state, id))
            .then(|| (0..new.len()).map(Piece::Named).collect())
    } else {
        let allowed = if picks_new {
            Allowed::Pieces
        } else {
            Allowed::Kept
        };
        let cut = WrittenCut {
            step,
            state: &state,
            new: &new,
            trial: &trial,
            reached: &wanted,
        };
        match find_pieces(&cut, allowed, ctx, history, params, check) {
            Ok(places) => Some(places),
            Err((why, wrong)) => {
                misplace(&wrong, &why, ctx);
                ctx.untold.insert(step.to_owned(), why);
                return;
            }
        }
    };
    let Some(places) = places else {
        return;
    };
    // The cut bodies are the pieces SolidCraft takes them for, and no step picks another.
    if !picks_new && !places.iter().any(|at| matches!(at, Piece::Kept { .. })) {
        return;
    }
    let mut names = trial.clone();
    let mut made: Vec<Made> = Vec::with_capacity(new.len());
    let mut moved: Vec<(String, String)> = Vec::new();
    for (id, place) in new.iter().zip(places) {
        let stated = stated_name(id, ctx);
        let name = match place {
            Piece::Named(at) => {
                let name = stated
                    // SolidCraft may have given it to a body made before that has none here.
                    .filter(|name| {
                        !ctx.unnamed_bodies && !ctx.body_name_taken(name) && !names.contains(name)
                    })
                    .or_else(|| trial.get(at).cloned());
                let (Some(name), Some(slot)) = (name, names.get_mut(at)) else {
                    return;
                };
                slot.clone_from(&name);
                name
            }
            Piece::Kept { name, at } => {
                let Some(other) = trial.get(at).cloned() else {
                    return;
                };
                moved.push((name.clone(), other));
                name
            }
        };
        made.push(Made {
            id: id.clone(),
            name,
            bound: false,
            held: false,
            solid: Some(0),
        });
    }
    if assumed {
        check.assumed_picks(picks(feature, &made, false, ctx));
    }
    let Some(fields) = history.features.last_mut().and_then(Value::as_object_mut) else {
        return;
    };
    fields.insert("body_names".to_owned(), json!(names));
    // A body can have several ids, and all of them go with it.
    for (old, new) in moved {
        let named = ctx.named_bodies.iter_mut().map(|(_, name)| name);
        let made = ctx.generated_bodies.iter_mut().map(|(_, name)| name);
        for name in named.chain(made).filter(|name| **name == old) {
            name.clone_from(&new);
        }
        if let Some(look) = ctx.looks.remove(&old) {
            ctx.looks.insert(new.clone(), look);
        }
        if let Some(region) = ctx.imported_regions.remove(&old) {
            ctx.imported_regions.insert(new, region);
        }
    }
    let unnamed = ctx.unnamed_bodies;
    bind(feature, &made, unnamed, ctx);
}

/// The `new` bodies of the cut that `history` ends with, and those it cuts: SolidCraft can leave the
/// name of a cut body on a new piece. A cut that states no targets can reach every body.
fn with_cut_bodies<'c>(
    new: &BTreeSet<&'c str>,
    history: &History,
    ctx: &'c Context,
) -> BTreeSet<&'c str> {
    let targets = history.features.last().and_then(|cut| cut.get("targets"));
    let targets = targets.and_then(Value::as_array);
    let cuts = |name: &str| targets.is_none_or(|all| all.iter().any(|target| target == name));
    let named = ctx.named_bodies.iter().map(|(id, name)| (id, name));
    let made = ctx
        .generated_bodies
        .iter()
        .map(|((_, id), name)| (id, name));
    let cut = named.chain(made).filter(|(_, name)| cuts(name));
    cut.map(|(id, _)| id.as_str())
        .chain(new.iter().copied())
        .collect()
}

/// The CADIR ids of the bodies the source says the step `step` cuts, when it names all of them.
fn stated_targets<'c>(step: &str, ctx: &Context<'c>) -> Option<BTreeSet<&'c str>> {
    let rows = ctx.design.get("features")?.as_array()?;
    let row = rows
        .iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(step))?;
    let picks = row
        .pointer("/definition/operation/value/output/boolean/targets/picks")
        .filter(|picks| picks.get("kind").and_then(Value::as_str) == Some("named"))?;
    let mut bodies = BTreeSet::new();
    for pick in picks.get("value")?.as_array()? {
        let resolved = pick.get("resolved")?.as_array()?;
        if resolved.is_empty() {
            return None;
        }
        for one in resolved {
            if one.get("kind")?.as_str()? != "body" {
                return None;
            }
            bodies.insert(one.get("value")?.as_str()?);
        }
    }
    (!bodies.is_empty()).then_some(bodies)
}

/// Takes the names `wrong` from the bodies later steps would find by them: a replay showed each
/// on another piece. A later step that picks such a body stops, and says `why`. SolidCraft still
/// has a body of each name, so no later one may get it.
fn misplace(wrong: &[String], why: &str, ctx: &mut Context) {
    for name in wrong {
        let named = ctx.named_bodies.iter().map(|(id, known)| (id, known));
        let made = ctx
            .generated_bodies
            .iter()
            .map(|((_, id), known)| (id, known));
        let ids: BTreeSet<String> = named
            .chain(made)
            .filter(|(_, known)| *known == name)
            .map(|(id, _)| id.clone())
            .collect();
        ctx.named_bodies.retain(|(_, known)| known != name);
        ctx.generated_bodies.retain(|(_, known)| known != name);
        // No body of the source has this id.
        ctx.named_bodies.push((String::new(), name.clone()));
        ctx.looks.remove(name);
        ctx.unnamed_bodies = true;
        let why = if why == NAMED_PIECE { why } else { MOVED };
        ctx.misplaced
            .extend(ids.into_iter().map(|id| (id, why.to_owned())));
    }
}

/// Where a replay shows a piece of a cut body that is a new body in the source.
enum Piece {
    /// A piece the step names, by its place among those names.
    Named(usize),
    /// The piece that keeps the `name` of the cut body, which the source has as the piece the
    /// step names at `at`.
    Kept { name: String, at: usize },
}

/// A cut as it was just written, and the state the source stores after it.
struct WrittenCut<'a> {
    step: &'a str,
    state: &'a Value,
    /// The new bodies the cut left.
    new: &'a [String],
    /// What the cut calls them.
    trial: &'a [String],
    /// These bodies, and all the written cut can reach.
    reached: &'a BTreeSet<&'a str>,
}

/// Finds the pieces a cut left on one replay of the history up to it.
struct Finder<'a, 'c> {
    cut: &'a WrittenCut<'a>,
    replay: &'a Replay,
    ctx: &'a Context<'c>,
    /// Whether the replay has as many bodies as the source, one of each name the cut gives.
    complete: bool,
    /// What the cut left as it was, read when a piece is not found without it.
    left: std::cell::OnceCell<Option<Left>>,
}

/// What a cut left as it was of the one body it can reach.
struct Left {
    /// The name that body has here.
    name: String,
    /// The ids of its pieces after the cut.
    pieces: Vec<String>,
    /// The flat faces of the pieces that were there before the cut.
    faces: BTreeSet<String>,
}

impl<'a, 'c> Finder<'a, 'c> {
    fn new(cut: &'a WrittenCut<'a>, replay: &'a Replay, ctx: &'a Context<'c>) -> Self {
        let held = cut.state.get("bodies").and_then(Value::as_array);
        let has = |name: &String| replay.bodies.iter().any(|(body, _)| body == name);
        Finder {
            cut,
            replay,
            ctx,
            complete: held.is_some_and(|held| held.len() == replay.bodies.len())
                && cut.trial.iter().all(has),
            left: std::cell::OnceCell::new(),
        }
    }

    /// The name of the rebuilt body that the piece `id` is.
    fn find(&self, id: &str) -> Option<&'a String> {
        let state = self.cut.state;
        if let Some(name) = carried::stored_body(state, id, self.replay) {
            return Some(name);
        }
        // A replay with other bodies than the source shows too little for the rest.
        if !self.complete || !carried::faces_lost(state, id, self.replay) {
            return None;
        }
        let left = self.left.get_or_init(|| self.read()).as_ref()?;
        let pieces: Vec<&str> = left.pieces.iter().map(String::as_str).collect();
        let names: Vec<&String> = self.cut.trial.iter().chain([&left.name]).collect();
        let divided = carried::Divided {
            state,
            pieces: &pieces,
            untouched: &left.faces,
            names: &names,
        };
        divided.piece(id, self.replay)
    }

    /// `None` when the written cut can reach several bodies, as a piece of another one could then
    /// pass for a piece of this one, or when the states don't show that the pieces are all of it.
    fn read(&self) -> Option<Left> {
        let WrittenCut {
            step,
            state,
            new,
            reached,
            ..
        } = self.cut;
        let is_new = |id: &str| new.iter().any(|new| new == id);
        let mut names = BTreeSet::new();
        for id in reached.iter().filter(|id| !is_new(id)) {
            names.insert(known_name(id, self.ctx)?);
        }
        let (Some(name), 1) = (names.first(), names.len()) else {
            return None;
        };
        let called = |id: &str| known_name(id, self.ctx).is_some_and(|known| known == *name);
        let cut: Vec<&str> = held(state)?
            .into_iter()
            .filter(|id| !is_new(id) && called(id))
            .collect();
        if cut.len() > 1 {
            return None;
        }
        let pieces: Vec<&str> = new.iter().map(String::as_str).chain(cut).collect();
        let asked: BTreeSet<&str> = pieces
            .iter()
            .flat_map(|id| carried::flat_face_ids(state, id))
            .collect();
        let rows = self.ctx.states()?.untouched_faces(step, &asked);
        // All of them were faces of the one body the cut divided.
        let from: BTreeSet<&str> = rows.iter().map(|row| row.from.as_str()).collect();
        let (Some(from), 1) = (from.first(), from.len()) else {
            return None;
        };
        if !called(from) || cut_is_another(&pieces, new, from) {
            return None;
        }
        Some(Left {
            name: (*name).clone(),
            pieces: pieces.into_iter().map(str::to_owned).collect(),
            faces: rows.iter().map(|row| row.face.clone()).collect(),
        })
    }
}

/// Whether one of `pieces` that is not `new` is another body than `from`.
fn cut_is_another(pieces: &[&str], new: &[String], from: &str) -> bool {
    pieces
        .iter()
        .any(|id| *id != from && !new.iter().any(|new| new == id))
}

/// Finds each of the new bodies of the stored state after `cut` on the replay of the history up to
/// it, the pieces the step names called as it says. The replay counts against `allowed`. `Err`
/// says why, unless all of them are found, and gives the names of cut bodies that the replay shows
/// on one of the new bodies.
fn find_pieces(
    cut: &WrittenCut<'_>,
    allowed: Allowed,
    ctx: &Context,
    history: &History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) -> Result<Vec<Piece>, (String, Vec<String>)> {
    let refused = |why: &str| -> (String, Vec<String>) { (why.to_owned(), Vec::new()) };
    let mut prefix = infer::prefix(history, ctx, params);
    let fields = prefix.features.last_mut().and_then(Value::as_object_mut);
    let fields = fields.ok_or_else(|| refused(NOT_YET))?;
    fields.insert("body_names".to_owned(), json!(cut.trial));
    let id = fields
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| refused(NOT_YET))?;
    let replay = check
        .rebuilt(&prefix, id, allowed)
        .map_err(|why| refused(&why))?;
    let finder = Finder::new(cut, &replay, ctx);
    pieces_on(&finder).map_err(|why| {
        let on_new = cut.new.iter().filter_map(|id| finder.find(id));
        let wrong = on_new.filter(|name| !cut.trial.contains(name)).cloned();
        (why.to_owned(), wrong.collect())
    })
}

/// Where the replay shows each of the new bodies of the stored state. `Err` says why, unless
/// each is on a solid of its own that can have its name, and the replay has as many bodies as the
/// source.
fn pieces_on(finder: &Finder<'_, '_>) -> Result<Vec<Piece>, &'static str> {
    let (new, trial, ctx) = (finder.cut.new, finder.cut.trial, finder.ctx);
    let held = held(finder.cut.state).ok_or(NOT_YET)?;
    if !finder.complete {
        return Err(NOT_SHOWN);
    }
    let place = |name: &String| trial.iter().position(|given| given == name);
    let mut taken: BTreeSet<usize> = BTreeSet::new();
    let mut found: Vec<Piece> = Vec::with_capacity(new.len());
    for id in new {
        let name = finder.find(id).ok_or(NOT_SHOWN)?;
        let piece = match place(name) {
            Some(at) => Piece::Named(at),
            None => {
                let mut owners = held
                    .iter()
                    .filter(|id| known_name(id, ctx).is_some_and(|known| known == name));
                let (Some(body), None) = (owners.next(), owners.next()) else {
                    return Err(NOT_YET);
                };
                // Both keep the name the source has for them, so none may be on the other's.
                if has_stated_name(name, ctx) || stated_name(id, ctx).is_some() {
                    return Err(NAMED_PIECE);
                }
                let at = finder.find(body).and_then(place);
                Piece::Kept {
                    name: name.clone(),
                    at: at.ok_or(NOT_SHOWN)?,
                }
            }
        };
        let (Piece::Named(at) | Piece::Kept { at, .. }) = &piece;
        if !taken.insert(*at) {
            return Err(NOT_SHOWN);
        }
        found.push(piece);
    }
    Ok(found)
}

/// The name later steps find the body `id` by.
fn known_name<'c>(id: &str, ctx: &'c Context) -> Option<&'c String> {
    let named = ctx.named_bodies.iter().map(|(known, name)| (known, name));
    let made = ctx
        .generated_bodies
        .iter()
        .map(|((_, known), name)| (known, name));
    named
        .chain(made)
        .find(|(known, _)| known.as_str() == id)
        .map(|(_, name)| name)
}

/// Whether the source gives a name to the body called `name` here, under any of its ids.
fn has_stated_name(name: &str, ctx: &Context) -> bool {
    let named = ctx.named_bodies.iter().map(|(id, known)| (id, known));
    let made = ctx
        .generated_bodies
        .iter()
        .map(|((_, id), known)| (id, known));
    named
        .chain(made)
        .any(|(id, known)| known.as_str() == name && stated_name(id, ctx).is_some())
}

/// The state stored right after `step`. Of one too large to read whole, only the bodies `wanted`
/// have faces and edges. With it, what a replay to find the bodies a step made together counts
/// against: one for a state read in part takes none from the others.
fn stored_after(step: &str, wanted: &BTreeSet<&str>, ctx: &Context) -> Option<(Value, Allowed)> {
    let states = ctx.states()?;
    match states.bodies_after(step) {
        Some(state) => Some((state, Allowed::MadeTogether)),
        None => Some((states.wanted_bodies_after(step, wanted)?, Allowed::Pieces)),
    }
}

/// The ids of the bodies the stored `state` holds.
fn held(state: &Value) -> Option<Vec<&str>> {
    let bodies = state.get("bodies")?.as_array()?;
    bodies.iter().map(Value::as_str).collect()
}

/// The replay of the history up to its last feature, the bodies that feature adds called
/// `names`. `Err` says why there is none, as when it does not hold `count` bodies, one of each of
/// these names.
fn rebuilt_as(
    names: &[String],
    count: usize,
    ctx: &Context,
    history: &History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) -> Result<Replay, String> {
    let mut prefix = infer::prefix(history, ctx, params);
    let fields = prefix.features.last_mut().and_then(Value::as_object_mut);
    let fields = fields.ok_or(NOT_YET)?;
    fields.insert("body_names".to_owned(), json!(names));
    let id = fields.get("id").and_then(Value::as_u64).ok_or(NOT_YET)?;
    let replay = check.rebuilt(&prefix, id, Allowed::Pieces)?;
    let has = |name: &String| replay.bodies.iter().any(|(body, _)| body == name);
    if replay.bodies.len() != count || !names.iter().all(has) {
        return Err(NOT_SHOWN.to_owned());
    }
    Ok(replay)
}

/// Names the pieces the Split Body `feature` left, when a later step picks one and the side of
/// the plane it lies on did not name them ([`super::modify::split`]). SolidCraft makes each
/// connected piece a body, as the source does. The split was just written as the last of
/// `history`'s features. Either all pieces are found, or none gets a name.
fn tell_split(
    feature: &Value,
    unnamed: bool,
    ctx: &mut Context,
    history: &mut History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) {
    let definition = operation(feature);
    let Some((target, given)) = history.features.last().and_then(|split| {
        (split.get("type")?.as_str()? == "split").then_some(())?;
        let [given] = split.get("body_names")?.as_array()?.as_slice() else {
            return None;
        };
        let target = split.get("body")?.as_str()?;
        Some((target.to_owned(), given.as_str()?.to_owned()))
    }) else {
        return;
    };
    // A name still in use is that of a piece the split could name.
    if !super::modify::keeps_all(definition)
        || [&target, &given]
            .iter()
            .any(|name| ctx.body_name_taken(name))
    {
        return;
    }
    let Some(step) = feature.get("id").and_then(Value::as_str) else {
        return;
    };
    let Some(mut new) = ctx
        .states()
        .and_then(|states| states.proven_new_bodies(step))
        .filter(|new| new.len() <= MAX_BODIES)
    else {
        return;
    };
    let split = definition
        .get("targets")
        .and_then(super::modify::selected_id);
    let ids: BTreeSet<&str> = new.iter().map(String::as_str).chain(split).collect();
    if !picked_later(feature, &ids, ctx) {
        return;
    }
    let Some((state, _)) = stored_after(step, &ids, ctx) else {
        return;
    };
    let Some(held) = held(&state) else {
        return;
    };
    // One piece can keep the id of the body that was split. It comes first, else a piece without
    // a name in the source: without a replay the first is taken to keep the split body's name.
    new.sort_by_key(|id| stated_name(id, ctx).is_some());
    let split = split.filter(|id| held.contains(id) && !new.iter().any(|new| new == id));
    let count = held.len();
    let pieces: Vec<String> = split.map(str::to_owned).into_iter().chain(new).collect();
    if !(2..=MAX_BODIES).contains(&pieces.len()) {
        return;
    }
    // The split body's name stays on one piece, and the step names the others.
    let mut names = vec![target];
    // A name the source has for one piece may not end up on another.
    if !source_name(&given, ctx) {
        names.push(given.clone());
    }
    while names.len() < pieces.len() {
        let Some(name) = numbered(|name| {
            !ctx.body_name_taken(name)
                && !source_name(name, ctx)
                && !names.iter().any(|taken| taken == name)
        }) else {
            return;
        };
        names.push(name);
    }
    let assumed = check.assumes_match();
    let piece_at = |places: &[usize], place: usize| {
        let found = pieces.iter().zip(places).find(|(_, at)| **at == place);
        found.map(|(id, _)| id.as_str())
    };
    // Whether there was no replay left for the plane turned round.
    let mut used_up = false;
    let places: Option<Vec<usize>> = if assumed {
        // Only pieces that a replay could show may count as shown.
        pieces
            .iter()
            .all(|id| carried::can_be_found(&state, id))
            .then(|| (0..pieces.len()).collect())
    } else {
        let places = split_places(&state, count, &pieces, &names, ctx, history, params, check);
        match places {
            // SolidCraft keeps the name on the first piece in front of the plane, and the first
            // behind it comes next. Turned round, the plane cuts the same, and the two change
            // places.
            Ok(places)
                if split.is_some() && piece_at(&places, 1) == split && turn_plane(history) =>
            {
                let turned =
                    split_places(&state, count, &pieces, &names, ctx, history, params, check);
                used_up = matches!(&turned, Err(why) if why == USED_UP);
                let turned = turned.ok().filter(|places| piece_at(places, 0) == split);
                if turned.is_none() {
                    turn_plane(history);
                }
                Some(turned.unwrap_or(places))
            }
            Ok(places) => Some(places),
            Err(why) => {
                ctx.untold.insert(step.to_owned(), why);
                return;
            }
        }
    };
    let Some(places) = places else {
        return;
    };
    // The source's own names have to stay on their bodies: the piece that keeps the split body's
    // name can't take another, and the split may already be to call that body something else.
    let kept = piece_at(&places, 0);
    let moved = kept != split;
    let stated = |id: &&str| stated_name(id, ctx).is_some();
    let renamed = |target: &String| ctx.split_names.iter().any(|name| name.made == *target);
    if moved && (kept.iter().chain(&split).any(stated) || names.first().is_some_and(renamed)) {
        let why = match split {
            _ if used_up => USED_UP,
            Some(_) => NAMED_PIECE,
            None => DIVIDED_GONE,
        };
        ctx.untold.insert(step.to_owned(), why.to_owned());
        return;
    }
    let mut made: Vec<Made> = Vec::with_capacity(pieces.len());
    for (id, at) in pieces.iter().zip(places) {
        // SolidCraft may have given the name to a body made before that has none here.
        // What the split calls its first piece behind the plane is no new name.
        let own = stated_name(id, ctx).filter(|name| {
            at > 0
                && (!unnamed || (at == 1 && *name == given))
                && !ctx.body_name_taken(name)
                && !names.contains(name)
        });
        let Some(name) = names.get_mut(at) else {
            return;
        };
        if let Some(own) = own {
            *name = own;
        }
        made.push(Made {
            id: id.clone(),
            name: name.clone(),
            bound: false,
            held: false,
            solid: Some(at),
        });
    }
    if assumed {
        check.assumed_picks(picks(feature, &made, false, ctx));
    }
    let Some(fields) = history.features.last_mut().and_then(Value::as_object_mut) else {
        return;
    };
    fields.insert("body_names".to_owned(), json!(names.get(1..)));
    // What was noted for the split body goes with it.
    let body = made.iter().find(|body| Some(body.id.as_str()) == split);
    if let (true, Some(target), Some(body)) = (moved, names.first(), body) {
        if let Some(look) = ctx.looks.remove(target) {
            ctx.looks.insert(body.name.clone(), look);
        }
        if let Some(region) = ctx.imported_regions.remove(target) {
            ctx.imported_regions.insert(body.name.clone(), region);
        }
    }
    bind(feature, &made, unnamed, ctx);
}

/// Which of `names` each of the `pieces` of the stored `state` has on the replay of the history
/// up to the split it ends with: the first is the split body's own, the others are those the split
/// gives. `Err` says why, unless every piece is found, each under a name of its own, among `count`
/// bodies.
#[allow(clippy::too_many_arguments)]
fn split_places(
    state: &Value,
    count: usize,
    pieces: &[String],
    names: &[String],
    ctx: &Context,
    history: &History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) -> Result<Vec<usize>, String> {
    let replay = rebuilt_as(
        names.get(1..).unwrap_or_default(),
        count,
        ctx,
        history,
        params,
        check,
    )?;
    let place = |id: &String| {
        let name = carried::stored_body(state, id, &replay)?;
        names.iter().position(|known| known == name)
    };
    let places: Option<Vec<usize>> = pieces.iter().map(place).collect();
    places
        .filter(|places| places.iter().collect::<BTreeSet<_>>().len() == places.len())
        .ok_or_else(|| NOT_SHOWN.to_owned())
}

/// Turns the plane of the split that `history` ends with to face the other way. Whether it has one
/// to turn.
fn turn_plane(history: &mut History) -> bool {
    let plane = history
        .features
        .last_mut()
        .and_then(|split| split.pointer_mut("/plane/plane")?.as_object_mut());
    let Some(plane) = plane else {
        return false;
    };
    // Its normal is the cross product of the two.
    let (Some(x), Some(y)) = (plane.get("x_dir").cloned(), plane.get("y_dir").cloned()) else {
        return false;
    };
    plane.insert("x_dir".to_owned(), y);
    plane.insert("y_dir".to_owned(), x);
    true
}

/// The name the source gives the body `id` of the finished design.
fn stated_name(id: &str, ctx: &Context) -> Option<String> {
    ctx.row("bodies", id)?
        .get("name")?
        .as_str()
        .filter(|name| !name.trim().is_empty())
        .map(str::to_owned)
}

/// The bodies `feature` made, each with the name it has among those `given` to the step, or a
/// free one. `None` when the stored states show no several bodies, or the names don't fit them.
fn made(feature: &Value, given: &[String], ctx: &Context) -> Option<Vec<Made>> {
    let step = feature.get("id").and_then(Value::as_str)?;
    let ids = ctx.states()?.proven_new_bodies(step)?;
    if !(2..=MAX_BODIES).contains(&ids.len()) {
        return None;
    }
    let pattern = operation_kind(feature) == Some("pattern");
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
                    .filter(|name| !pattern || kept_by_pattern(name))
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
/// up to it, the step's solids called `trial`. Two bodies found on one solid prove nothing about
/// either. Returns whether the step made one solid for each name and no other. `Err` says why
/// there is no replay.
#[allow(clippy::too_many_arguments)]
fn find(
    state: &Value,
    allowed: Allowed,
    trial: &[String],
    made: &mut [Made],
    ctx: &Context,
    history: &History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) -> Result<bool, String> {
    let mut prefix = infer::prefix(history, ctx, params);
    let maker = prefix.features.last_mut().ok_or(NOT_YET)?;
    let names = super::pattern::placed_names(maker, trial);
    let fields = maker.as_object_mut().ok_or(NOT_YET)?;
    fields.insert("body_names".to_owned(), json!(names));
    let id = fields.get("id").and_then(Value::as_u64).ok_or(NOT_YET)?;
    let replay = check.rebuilt(&prefix, id, allowed)?;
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
    // A solid with a name that nothing gave is one more than the source lists.
    let rebuilt = || replay.bodies.iter().map(|(name, _)| name);
    Ok(trial
        .iter()
        .all(|name| rebuilt().filter(|known| *known == name).count() == 1)
        && rebuilt().all(|name| {
            trial.contains(name)
                || ctx.body_name_taken(name)
                || ctx.default_bodies.contains_key(name)
        }))
}

/// Takes the names back from the bodies the replay did not show, once it showed that the names
/// of the step `step` are on the wrong solids: nothing says any more where theirs belong. A single
/// one is the solid that is left, if there are as many solids as bodies.
fn unbind(step: &str, made: &mut [Made], complete: bool, ctx: &mut Context) {
    let lost = made.iter().filter(|body| body.solid.is_none()).count();
    if lost == 1 && complete {
        return;
    }
    for body in made
        .iter_mut()
        .filter(|body| body.bound && body.solid.is_none())
    {
        body.bound = false;
        ctx.named_bodies.retain(|(id, _)| *id != body.id);
        ctx.generated_bodies
            .retain(|((by, id), _)| by.as_str() != step || *id != body.id);
        ctx.looks.remove(&body.name);
        ctx.unnamed_bodies = true;
    }
}

/// Gives the found bodies of a group the names the source has for them, where those are free.
fn own_names(made: &mut [Made], pattern: bool, ctx: &Context) {
    for at in 0..made.len() {
        let wanted = made
            .get(at)
            .filter(|body| body.held)
            .and_then(|body| ctx.row("bodies", &body.id)?.get("name")?.as_str())
            .filter(|name| !pattern || kept_by_pattern(name))
            .filter(|name| !name.trim().is_empty() && !ctx.body_name_taken(name))
            .filter(|name| !made.iter().any(|body| body.name == *name))
            .map(str::to_owned);
        if let (Some(name), Some(body)) = (wanted, made.get_mut(at)) {
            body.name = name;
        }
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

/// Whether SolidCraft keeps `name` as it is for a copy a pattern makes: it cuts off outer spaces.
pub(super) fn kept_by_pattern(name: &str) -> bool {
    !name.is_empty() && name.trim() == name
}

/// Names the one body `id` that `feature` made, when a later step picks it. Nothing has to tell
/// it apart. `unnamed` is whether a body made before it has no name: SolidCraft named that one,
/// maybe as the source names this one.
pub(super) fn name_sole(
    feature: &Value,
    id: &str,
    unnamed: bool,
    ctx: &mut Context,
) -> Option<String> {
    if !picked_later(feature, &BTreeSet::from([id]), ctx) {
        return None;
    }
    let own = ctx
        .row("bodies", id)
        .and_then(|row| row.get("name")?.as_str())
        .filter(|name| !unnamed && kept_by_pattern(name) && !ctx.body_name_taken(name))
        .map(str::to_owned);
    let name =
        own.or_else(|| numbered(|name| !ctx.body_name_taken(name) && !source_name(name, ctx)))?;
    let sole = Made {
        id: id.to_owned(),
        name: name.clone(),
        bound: false,
        held: false,
        solid: Some(0),
    };
    bind(feature, &[sole], unnamed, ctx);
    Some(name)
}

/// Lets later steps use the names of the bodies that were found. `unnamed` is whether a body that
/// is none of them has no name.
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
pub(super) mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use std::collections::BTreeMap;

    use crate::history::face_profile::carried::tests::{replay, Block};
    use crate::testing::{cube, design_feature, designed, native_operation};

    pub(in crate::history) const LEFT: &str = "synthetic:left:body#0";
    pub(in crate::history) const RIGHT: &str = "synthetic:right:body#0";

    pub(in crate::history) fn step(n: usize) -> String {
        format!("f3d:design:feature#{n}")
    }

    /// A design of two steps that each make two blocks, 10 mm a side: `left` and `right`, then
    /// `low` and `up`. The states after both are stored.
    fn blocks() -> dutchman_core::Model {
        let first = [("left", -50.0), ("right", 50.0)];
        let [left, right] = first;
        stored(&[
            (1, &first),
            (2, &[left, right, ("low", 100.0), ("up", 200.0)]),
        ])
    }

    fn four_steps() -> dutchman_core::Model {
        designed(
            cube(),
            (1..=4)
                .map(|n| design_feature(n, &format!("Step {n}"), native_operation()))
                .collect(),
            vec![],
            vec![],
        )
    }

    /// A design of four steps with the states stored after some of them: the blocks, 10 mm a
    /// side, that the model holds there, each with its X position.
    pub(in crate::history) fn stored(states: &[(usize, &[(&str, f64)])]) -> dutchman_core::Model {
        let source = four_steps();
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
        let states: Vec<(usize, Value)> = states
            .iter()
            .map(|(n, held)| {
                let mut records = block.clone();
                for rows in records.as_object_mut().unwrap().values_mut() {
                    *rows = json!([]);
                }
                for (name, x) in *held {
                    add(&mut records, name, *x);
                }
                (*n, records)
            })
            .collect();
        stored_records(source, &states)
    }

    /// `source` with the records `states` stored after some of its steps.
    fn stored_records(
        mut source: dutchman_core::Model,
        states: &[(usize, Value)],
    ) -> dutchman_core::Model {
        let mut wire = dutchman_core::ir_wire::to_value(&source.ir).unwrap();
        let scope = wire["design"]["scopes"][0]["definition"].clone();
        let evaluations: Vec<Value> = states
            .iter()
            .map(|(n, records)| {
                json!({
                    "id": format!("test:design:evaluation#{n}"), "scope": scope, "status": "current",
                    "of": {"kind": "state", "value": {"kind": "after",
                        "value": {"kind": "feature", "value": step(*n)}}},
                    "content": {"base": {"kind": "empty"}, "delta": {"records": records, "removed": [],
                        "names": [], "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}
                })
            })
            .collect();
        wire["design"]["evaluations"] = json!(evaluations);
        let wire = wire
            .to_string()
            .replace("test:design:feature#", "f3d:design:feature#");
        *source.ir = dutchman_core::ir_wire::from_str(&wire).unwrap();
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

        fn rebuilt(
            &mut self,
            prefix: &History,
            after: u64,
            allowed: Allowed,
        ) -> Result<Replay, String> {
            assert_eq!(allowed, Allowed::MadeTogether);
            self.1 += 1;
            let last = prefix.features.last().unwrap();
            assert_eq!(last["id"], after);
            let blocks: Vec<[Block<'_>; 1]> = self
                .0
                .iter()
                .map(|x| [("", [*x, 0.0, 0.0], [x + 10.0, 10.0, 10.0])])
                .collect();
            // A blank name is that of a place a pattern skips. SolidCraft names a solid the step
            // has no name for.
            let names = last["body_names"].as_array().unwrap().iter();
            let names = names
                .filter_map(Value::as_str)
                .filter(|name| !name.is_empty())
                .chain(std::iter::repeat("Extra"));
            let bodies: Vec<(&str, &[Block<'_>])> = names
                .zip(&blocks)
                .map(|(name, block)| (name, block.as_slice()))
                .collect();
            Ok(replay(&bodies))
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
    fn the_copies_of_a_body_pattern_get_the_names_of_the_solids_they_are() {
        let source = blocks();
        let mut model = rows(&[], &[RIGHT]);
        model["features"][0]["definition"]["value"] = json!({"kind": "pattern", "value": {
            "seeds": [{"kind": "bodies"}], "pattern": {"kind": "linear"}}});
        let pattern = |count: &str| {
            json!({"id": 1, "type": "pattern", "features": [], "bodies": ["Seed"],
                "pattern": {"type": "rectangular", "count1": count}})
        };
        let run = |solids: [f64; 2], made: Value| {
            let mut ctx = context(&source, &model);
            ctx.unnamed_bodies = true;
            let mut check = Solids(solids.to_vec(), 0);
            let mut history = History::default();
            history.features.push(made);
            let feature = &model["features"][0];
            tell_apart(feature, 0, false, &mut ctx, &mut history, &[], &mut check);
            let found = (name(&ctx, LEFT), name(&ctx, RIGHT));
            (
                history.features[0]["body_names"].clone(),
                found,
                ctx.unnamed_bodies,
                check.1,
            )
        };
        let found = (Some("Body 1".to_owned()), Some("Body 2".to_owned()));
        for (solids, names) in [
            ([-50.0, 50.0], ["Body 1", "Body 2"]),
            ([50.0, -50.0], ["Body 2", "Body 1"]),
        ] {
            let told = run(solids, pattern("3"));
            assert_eq!(told, (json!(names), found.clone(), false, 1));
        }
        // A skipped place of a circle keeps its entry among the names.
        let mut circle = pattern("4");
        circle["pattern"] = json!({"type": "circular", "count": "4", "skip": [[[0, 2, 0]]]});
        for (solids, names) in [
            ([-50.0, 50.0], ["Body 1", "", "Body 2"]),
            ([50.0, -50.0], ["Body 2", "", "Body 1"]),
        ] {
            let told = run(solids, circle.clone());
            assert_eq!(told, (json!(names), found.clone(), false, 1));
        }
        // So does one of a grid, whose copies go along the second direction first.
        let mut grid = pattern("2");
        grid["pattern"] = json!({"type": "rectangular", "count1": "2", "dir2": [0, 1, 0],
            "count2": "2", "skip": [[[0, 1, 0]]]});
        let told = run([50.0, -50.0], grid);
        assert_eq!(
            told,
            (json!(["Body 2", "", "Body 1"]), found.clone(), false, 1)
        );
        // SolidCraft would make another number of copies than the source, or repeats a step.
        let mut step = pattern("3");
        step["features"] = json!(["Step"]);
        step["bodies"] = json!([]);
        for made in [pattern("4"), pattern("2"), step] {
            let told = run([-50.0, 50.0], made);
            assert_eq!(told, (Value::Null, (None, None), true, 0));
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
            assert_eq!(untold(&step(1), &ctx), NOT_ASKED);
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
            assert_eq!(untold(&step(1), &ctx), NOT_SHOWN);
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
                assert!(rebuilds.of(Allowed::MadeTogether, &step(n), run).is_ok());
            }
            assert_eq!(
                rebuilds
                    .of(Allowed::MadeTogether, &step(MAX_REPLAYS), run)
                    .unwrap_err(),
                USED_UP
            );
            assert_eq!(runs.get(), MAX_REPLAYS);
        }
        // A later mapping with other steps, or other parameters, is replayed anew.
        rebuilds.start();
        assert!(rebuilds
            .of(Allowed::MadeTogether, &step(MAX_REPLAYS), run)
            .is_ok());
        let other = asked(json!([{"id": 0}]), json!([{"name": "d1"}]));
        assert!(rebuilds.of(Allowed::MadeTogether, &other, run).is_ok());
        assert_eq!(runs.get(), MAX_REPLAYS + 2);
    }

    /// Cuts and splits that use up their own replays take none from a later step.
    #[test]
    fn the_replays_of_pieces_leave_the_others_theirs() {
        let mut rebuilds = Rebuilds::default();
        let step = |n: usize| asked(json!([{"id": n}]), json!([]));
        let run = |_: &Budget, _: Duration| Some(Replay::default());
        for n in 0..MAX_PIECE_REPLAYS {
            assert!(rebuilds.of(Allowed::Pieces, &step(n), run).is_ok());
        }
        let more = step(MAX_PIECE_REPLAYS);
        let refused = rebuilds.of(Allowed::Pieces, &more, run);
        assert_eq!(refused.unwrap_err(), USED_UP);
        for n in 0..MAX_REPLAYS {
            let replay = rebuilds.of(Allowed::MadeTogether, &step(n), |_, time| {
                assert!(time > PIECE_TIME);
                Some(Replay::default())
            });
            assert!(replay.is_ok());
        }
        rebuilds.start();
        assert!(rebuilds.of(Allowed::Pieces, &more, run).is_ok());
    }

    #[test]
    fn the_replays_of_kept_names_leave_the_others_theirs() {
        let mut rebuilds = Rebuilds::default();
        let step = |n: usize| asked(json!([{"id": n}]), json!([]));
        let run = |_: &Budget, _: Duration| Some(Replay::default());
        for _ in 0..2 {
            rebuilds.start();
            for n in 0..MAX_KEPT_REPLAYS {
                assert!(rebuilds.of(Allowed::Kept, &step(n), run).is_ok());
            }
            let refused = rebuilds.of(Allowed::Kept, &step(99), run);
            assert_eq!(refused.unwrap_err(), USED_UP);
            for n in 0..MAX_PIECE_REPLAYS {
                assert!(rebuilds.of(Allowed::Pieces, &step(n), run).is_ok());
            }
        }
    }

    #[test]
    fn the_replays_of_one_history_share_their_calls_and_their_time() {
        let mut rebuilds = Rebuilds::default();
        let step = |n: usize| asked(json!([{"id": n}]), json!([]));
        let first = rebuilds.of(Allowed::MadeTogether, &step(0), |work, time| {
            assert_eq!(time, TIME);
            while work.charge().is_ok() {}
            None
        });
        assert_eq!(first.unwrap_err(), USED_UP);
        let second = rebuilds.of(Allowed::MadeTogether, &step(1), |work, time| {
            assert!(time <= TIME && work.charge().is_err());
            None
        });
        assert_eq!(second.unwrap_err(), USED_UP);
        rebuilds.together.spent = TIME;
        assert!(rebuilds
            .of(Allowed::MadeTogether, &step(2), |_, _| Some(
                Replay::default()
            ))
            .is_err());
        rebuilds.start();
        let failed = rebuilds.of(Allowed::MadeTogether, &step(3), |_, _| None);
        assert_eq!(failed.unwrap_err(), NOT_REBUILT);
        assert!(rebuilds
            .of(Allowed::MadeTogether, &step(2), |work, _| work
                .charge()
                .ok()
                .map(|()| Replay::default()))
            .is_ok());
    }

    #[test]
    fn a_solid_the_source_does_not_list_leaves_a_body_without_a_name() {
        let source = blocks();
        let model = rows(&[], &[RIGHT]);
        for (solids, unnamed) in [(vec![-50.0, 50.0], false), (vec![-50.0, 50.0, 90.0], true)] {
            let mut ctx = context(&source, &model);
            let mut check = Solids(solids, 0);
            write(1, &model, &mut ctx, &mut History::default(), &mut check);
            assert_eq!(name(&ctx, RIGHT).unwrap(), "Body 2");
            assert_eq!(ctx.unnamed_bodies, unnamed);
        }
        // With a third solid, the one body not shown is not simply the solid that is left.
        let model = rows(&[LEFT], &[LEFT, RIGHT]);
        let mut ctx = context(&source, &model);
        let mut check = Solids(vec![50.0, -30.0, 90.0], 0);
        write(1, &model, &mut ctx, &mut History::default(), &mut check);
        assert_eq!(name(&ctx, LEFT), None);
        assert!(ctx.unnamed_bodies);
    }

    #[test]
    fn kept_tools_get_their_own_names_only_from_a_replay() {
        let source = blocks();
        let mut model = joined_later(&[]);
        model["features"][3]["definition"]["value"]["value"] = json!({"op": "cut",
            "keep_tools": true, "operands": {
                "target": {"kind": "historical", "value": {"state": "s", "bodies": ["o"]}},
                "tools": {"kind": "historical", "value": {"state": "s", "bodies": [LEFT, RIGHT]}}}});
        model["bodies"] = json!([
            {"id": LEFT, "name": "Lid", "color": {"r": 1.0, "g": 0.0, "b": 0.0}}]);
        for (solids, written, shown) in [
            ([50.0, -50.0], json!(["Body 2", "Lid"]), true),
            ([-50.0, 30.0], json!(["Body 1", "Body 2"]), false),
        ] {
            let mut ctx = context(&source, &model);
            let mut check = Solids(solids.to_vec(), 0);
            let names = write(1, &model, &mut ctx, &mut History::default(), &mut check);
            assert_eq!((names, check.1), (written, 1));
            assert_eq!(ctx.looks.contains_key("Lid"), shown);
            assert_eq!(ctx.looks.len(), usize::from(shown));
            assert_eq!(ctx.body_groups.is_empty(), shown);
        }
        // Such a Combine needs no replay itself, so a plan does not say it does.
        let mut ctx = context(&source, &model);
        let mut check = Planned(Vec::new());
        write(1, &model, &mut ctx, &mut History::default(), &mut check);
        assert!(check.0.is_empty());
    }

    #[test]
    fn names_shown_to_be_on_the_wrong_solids_are_taken_back() {
        let model = json!({});
        let body = |id: &str, name: &str, bound: bool, solid: Option<usize>| Made {
            id: id.to_owned(),
            name: name.to_owned(),
            bound,
            held: false,
            solid,
        };
        let trial = ["P", "Q", "C"].map(str::to_owned);
        // The bodies come by their ids, where 10 is before 9.
        for (solid, names) in [(2, ["P", "Q", "C"]), (0, ["C", "Body 1", "Body 2"])] {
            let mut ctx = Context::testing(&model);
            for (id, name) in [("b#10", "Q"), ("b#9", "P")] {
                ctx.named_bodies.push((id.into(), name.into()));
                ctx.looks.insert(name.into(), json!({}));
            }
            let mut made = [
                body("b#10", "Q", true, None),
                body("b#9", "P", true, None),
                body("c#1", "C", false, Some(solid)),
            ];
            let contradicted = solid == 0;
            if contradicted {
                unbind("s", &mut made, true, &mut ctx);
            }
            assert_eq!(in_order(&mut made, &trial, &ctx).unwrap(), names);
            assert_eq!(ctx.named_bodies.is_empty(), contradicted);
            assert_eq!(ctx.looks.is_empty(), contradicted);
            assert_eq!(ctx.unnamed_bodies, contradicted);
        }
        // The one body left has the one solid left, if there are only as many.
        for complete in [true, false] {
            let mut ctx = Context::testing(&model);
            ctx.named_bodies.push(("p".into(), "P".into()));
            let mut made = [body("p", "P", true, None), body("c", "C", false, Some(0))];
            unbind("s", &mut made, complete, &mut ctx);
            assert_eq!(ctx.named_bodies.is_empty(), !complete);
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

    /// Rebuilds a cut body as pieces at these X positions: the one that keeps the name "Body 1",
    /// and those the step names. Counts the replays, which have to be of this allowance.
    struct Pieces(Vec<f64>, usize, Allowed);

    impl infer::Host for Pieces {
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
            _: u64,
            allowed: Allowed,
        ) -> Result<Replay, String> {
            assert_eq!(allowed, self.2);
            self.1 += 1;
            let given = prefix.features.last().unwrap()["body_names"].as_array();
            let names = given.unwrap().iter().filter_map(Value::as_str);
            let blocks: Vec<[Block<'_>; 1]> = self
                .0
                .iter()
                .map(|x| [("", [*x, 0.0, 0.0], [x + 10.0, 10.0, 10.0])])
                .collect();
            let bodies: Vec<(&str, &[Block<'_>])> = std::iter::once("Body 1")
                .chain(names)
                .zip(&blocks)
                .map(|(name, block)| (name, block.as_slice()))
                .collect();
            Ok(replay(&bodies))
        }
    }

    /// Cuts the left body, "Body 1", into itself and the right one, which `picked` can hold. The
    /// names the step gives, those of the left and the right body after it, and the replays.
    fn cut(
        bodies: Value,
        picked: &[&str],
        solids: [f64; 2],
    ) -> (Value, Option<String>, Option<String>, usize) {
        let left = ("left", -50.0);
        let source = stored(&[(1, &[left]), (2, &[left, ("right", 50.0)])]);
        let mut model = rows(&[], picked);
        model["bodies"] = bodies;
        let mut ctx = context(&source, &model);
        ctx.generated_bodies
            .push(((step(1), LEFT.to_owned()), "Body 1".to_owned()));
        // A second id of the same body, as an Import can give it.
        ctx.named_bodies
            .push(("alias".to_owned(), "Body 1".to_owned()));
        let mut history = History::default();
        history.features.push(json!({"id": 1, "type": "extrude",
            "operation": "new_body", "body_names": ["Body 1"]}));
        history
            .features
            .push(json!({"id": 2, "type": "extrude", "operation": "cut"}));
        // No new piece picked is a question about the cut body alone.
        let allowed = if picked.contains(&RIGHT) {
            Allowed::Pieces
        } else {
            Allowed::Kept
        };
        let mut check = Pieces(solids.to_vec(), 0, allowed);
        let feature = &model["features"][1];
        tell_apart(feature, 1, false, &mut ctx, &mut history, &[], &mut check);
        assert_eq!(name(&ctx, "alias"), name(&ctx, LEFT));
        assert!(ctx.body_name_taken("Body 1"));
        // Nothing changes where the cut body keeps its name on the same piece.
        let confirmed = allowed == Allowed::Kept && solids == [-50.0, 50.0];
        if check.1 > 0 && name(&ctx, RIGHT).is_none() && !confirmed {
            // The replay shows it on the piece that keeps the name, and it has one of its own.
            let shown = solids == [50.0, -50.0];
            let why = if shown { NAMED_PIECE } else { NOT_SHOWN };
            assert_eq!(untold(&step(2), &ctx), why);
        }
        // The cut body has no name once that is shown on the new piece, and a pick says why.
        let lost = name(&ctx, LEFT).is_none();
        assert_eq!(ctx.unnamed_bodies, lost);
        let pick = json!({"kind": "bodies", "value": [LEFT]});
        let found = super::super::modify::body_names(&model["features"][2], &pick, &ctx);
        if lost {
            let why = found.unwrap_err();
            assert!(why.contains("on another piece"), "{why}");
        }
        (
            history.features[1]["body_names"].clone(),
            name(&ctx, LEFT),
            name(&ctx, RIGHT),
            check.1,
        )
    }

    #[test]
    fn a_later_step_can_pick_a_piece_a_cut_left() {
        let (one, two) = (Some("Body 1".to_owned()), Some("Body 2".to_owned()));
        let named = json!(["Body 2"]);
        let none = json!([]);
        assert_eq!(
            cut(none.clone(), &[RIGHT], [-50.0, 50.0]),
            (named.clone(), one.clone(), two.clone(), 1)
        );
        // The replay keeps the name on the other piece.
        assert_eq!(
            cut(none.clone(), &[RIGHT], [50.0, -50.0]),
            (named, two, one.clone(), 1)
        );
        // The new piece has a name in the source.
        let boss = json!([{"id": RIGHT, "name": "Boss"}]);
        assert_eq!(
            cut(boss.clone(), &[RIGHT], [-50.0, 50.0]),
            (json!(["Boss"]), one.clone(), Some("Boss".to_owned()), 1)
        );
        // It is not found, is on a piece that cannot take its name, or no step picks it. The cut
        // body has no name where the replay shows that on the new piece.
        for (bodies, picked, solids, kept, asked) in [
            (none.clone(), RIGHT, [-50.0, 30.0], one.clone(), 1),
            (none.clone(), RIGHT, [50.0, -30.0], None, 1),
            (boss, RIGHT, [50.0, -50.0], None, 1),
            (none, "another body", [-50.0, 50.0], one, 0),
        ] {
            let left = (Value::Null, kept, None, asked);
            assert_eq!(cut(bodies, &[picked], solids), left);
        }
    }

    #[test]
    fn a_later_step_can_pick_the_cut_body_where_solidcraft_names_another_piece_so() {
        let (one, two) = (Some("Body 1".to_owned()), Some("Body 2".to_owned()));
        let none = json!([]);
        // The source keeps the body on the left. SolidCraft has its name on the right piece.
        assert_eq!(
            cut(none.clone(), &[LEFT], [50.0, -50.0]),
            (json!(["Body 2"]), two, one.clone(), 1)
        );
        // It is the same piece, nothing shows which it is, or the source names the body.
        let named = json!([{"id": LEFT, "name": "Base"}]);
        for (bodies, solids, kept) in [
            (none.clone(), [-50.0, 50.0], one),
            (none, [50.0, -30.0], None),
            (named, [50.0, -50.0], None),
        ] {
            let left = (Value::Null, kept, None, 1);
            assert_eq!(cut(bodies, &[LEFT], solids), left);
        }
    }

    #[test]
    fn a_cut_body_left_in_three_pieces_is_found_when_only_it_is_picked() {
        let left = ("left", -50.0);
        let source = stored(&[(1, &[left]), (2, &[left, ("right", 50.0), ("low", 100.0)])]);
        let model = rows(&[], &[LEFT]);
        // The names of the left, right, and low pieces, and those the step gives.
        for (solids, names, given) in [
            (
                [100.0, 50.0, -50.0],
                [Some("Body 3"), Some("Body 2"), Some("Body 1")],
                json!(["Body 2", "Body 3"]),
            ),
            (
                [-50.0, 50.0, 100.0],
                [Some("Body 1"), None, None],
                Value::Null,
            ),
        ] {
            let mut ctx = context(&source, &model);
            ctx.generated_bodies
                .push(((step(1), LEFT.to_owned()), "Body 1".to_owned()));
            let mut history = History::default();
            let written = json!({"id": 2, "type": "extrude", "operation": "cut"});
            history.features.push(written);
            let mut check = Pieces(solids.to_vec(), 0, Allowed::Kept);
            let feature = &model["features"][1];
            tell_apart(feature, 0, false, &mut ctx, &mut history, &[], &mut check);
            let found = [LEFT, RIGHT, LOW].map(|id| name(&ctx, id));
            assert_eq!(found, names.map(|name| name.map(str::to_owned)));
            assert_eq!(history.features[0]["body_names"], given);
            assert_eq!(check.1, 1);
        }
    }

    #[test]
    fn a_picked_body_that_the_source_does_not_cut_needs_no_replay() {
        let left = ("left", -50.0);
        let source = stored(&[(1, &[left]), (2, &[left, ("right", 50.0)])]);
        let model = rows(&[], &[LEFT]);
        for (target, asked) in [(LEFT, 1), ("another body", 0)] {
            let design = json!({"features": [{"id": step(2), "definition": {"operation": {
                "kind": "extrude", "value": {"output": {"boolean": {"kind": "apply", "targets": {
                    "kind": "selected", "picks": {"kind": "named", "value": [
                        {"resolved": [{"kind": "body", "value": target}]}]}}}}}}}}]});
            let mut ctx = context(&source, &model);
            ctx.design = &design;
            ctx.generated_bodies
                .push(((step(1), LEFT.to_owned()), "Body 1".to_owned()));
            let mut history = History::default();
            let written = json!({"id": 2, "type": "extrude", "operation": "cut"});
            history.features.push(written);
            let mut check = Pieces(vec![-50.0, 50.0], 0, Allowed::Kept);
            let feature = &model["features"][1];
            tell_apart(feature, 0, false, &mut ctx, &mut history, &[], &mut check);
            assert_eq!(check.1, asked, "{target}");
        }
    }

    #[test]
    fn a_plan_leaves_the_name_of_a_cut_body_as_it_is() {
        let left = ("left", -50.0);
        let source = stored(&[(1, &[left]), (2, &[left, ("right", 50.0)])]);
        let model = rows(&[], &[LEFT]);
        let mut ctx = context(&source, &model);
        ctx.generated_bodies
            .push(((step(1), LEFT.to_owned()), "Body 1".to_owned()));
        let mut history = History::default();
        let written = json!({"id": 2, "type": "extrude", "operation": "cut"});
        history.features.push(written.clone());
        let mut check = Planned(Vec::new());
        let feature = &model["features"][1];
        tell_apart(feature, 0, false, &mut ctx, &mut history, &[], &mut check);
        assert_eq!(history.features, [written]);
        assert!(check.0.is_empty() && name(&ctx, RIGHT).is_none());
    }

    /// Rebuilds two cut bodies at these X positions: the first piece of each keeps its name, and
    /// the step names the second and the fourth.
    struct Halves([f64; 4]);

    impl infer::Host for Halves {
        fn fit(
            &mut self,
            _: &History,
            _: Option<&[crate::verify::StoredBody]>,
            _: bool,
            _: bool,
        ) -> infer::Fit {
            infer::Fit::Unknown
        }

        fn rebuilt(&mut self, prefix: &History, _: u64, _: Allowed) -> Result<Replay, String> {
            let given = &prefix.features.last().unwrap()["body_names"];
            let [one, two] = [0, 1].map(|at| given[at].as_str().unwrap());
            let blocks = self
                .0
                .map(|x| -> [Block<'static>; 1] { [("", [x, 0.0, 0.0], [x + 10.0, 10.0, 10.0])] });
            let names = ["Body 1", one, "Body 2", two];
            let bodies: Vec<(&str, &[Block<'_>])> = names
                .into_iter()
                .zip(&blocks)
                .map(|(name, block)| (name, block.as_slice()))
                .collect();
            Ok(replay(&bodies))
        }
    }

    #[test]
    fn the_pieces_of_two_bodies_one_cut_divides_are_told_apart() {
        const LOW: &str = "synthetic:low:body#0";
        const UP: &str = "synthetic:up:body#0";
        let first = [("left", -50.0), ("right", 50.0)];
        let [left, right] = first;
        let source = stored(&[
            (1, &first),
            (2, &[left, right, ("low", 100.0), ("up", 200.0)]),
        ]);
        let model = rows(&[], &[LOW, UP]);
        // The names of the left, right, low and up bodies after the cut.
        for (solids, expected) in [
            (
                [-50.0, 100.0, 50.0, 200.0],
                ["Body 1", "Body 2", "Body 3", "Body 4"],
            ),
            (
                [-50.0, 200.0, 50.0, 100.0],
                ["Body 1", "Body 2", "Body 4", "Body 3"],
            ),
            // The first body's name stays on another piece than in the source.
            (
                [100.0, -50.0, 50.0, 200.0],
                ["Body 3", "Body 2", "Body 1", "Body 4"],
            ),
        ] {
            let mut ctx = context(&source, &model);
            for (id, name) in [(LEFT, "Body 1"), (RIGHT, "Body 2")] {
                ctx.generated_bodies
                    .push(((step(1), id.to_owned()), name.to_owned()));
            }
            let mut history = History::default();
            history
                .features
                .push(json!({"id": 2, "type": "extrude", "operation": "cut"}));
            let feature = &model["features"][1];
            let mut check = Halves(solids);
            tell_apart(feature, 0, false, &mut ctx, &mut history, &[], &mut check);
            let found = [LEFT, RIGHT, LOW, UP].map(|id| name(&ctx, id).unwrap());
            assert_eq!(found, expected, "{solids:?}");
            assert_eq!(
                history.features[0]["body_names"],
                json!(["Body 3", "Body 4"])
            );
        }
    }

    /// Rebuilds the pieces of a split at these X positions: the one that keeps the name "Body 1",
    /// then those the step names, and as many bodies more as the second field says. Counts the
    /// replays.
    struct Split(Vec<f64>, usize, usize);

    impl infer::Host for Split {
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
            _: u64,
            allowed: Allowed,
        ) -> Result<Replay, String> {
            assert_eq!(allowed, Allowed::Pieces);
            self.2 += 1;
            let last = prefix.features.last().unwrap();
            let mut names = vec!["Body 1".to_owned()];
            let given = last["body_names"].as_array().unwrap();
            names.extend(given.iter().map(|name| name.as_str().unwrap().to_owned()));
            let more: Vec<f64> = (0..self.1).map(|n| 500.0 + 50.0 * n as f64).collect();
            names.extend((0..more.len()).map(|n| format!("More {n}")));
            let mut solids = self.0.clone();
            // The two sides change places with the plane.
            if last["plane"]["plane"]["x_dir"] == json!([0, 1, 0]) {
                solids.swap(0, 1);
            }
            let blocks: Vec<[Block<'_>; 1]> = solids
                .iter()
                .chain(&more)
                .map(|x| [("", [*x, 0.0, 0.0], [x + 10.0, 10.0, 10.0])])
                .collect();
            let bodies: Vec<(&str, &[Block<'_>])> = names
                .iter()
                .zip(&blocks)
                .map(|(name, block)| (name.as_str(), block.as_slice()))
                .collect();
            Ok(replay(&bodies))
        }
    }

    const LOW: &str = "synthetic:low:body#0";

    /// Splits the left body, "Body 1", into itself, the right one and the low one, of which
    /// `picked` can hold some. The names the step gives, those of the three bodies after it, and
    /// whether a body has no name.
    fn halves(
        bodies: Value,
        pieces: &str,
        picked: &[&str],
        check: &mut infer::Check<'_>,
    ) -> (Value, [Option<String>; 3], bool) {
        let (found, _) = halves_among(false, Value::Null, bodies, pieces, picked, check);
        found
    }

    /// [`halves`], after a body that has no name or not, by the plane `plane`, and that plane after.
    fn halves_among(
        unnamed: bool,
        plane: Value,
        bodies: Value,
        pieces: &str,
        picked: &[&str],
        check: &mut infer::Check<'_>,
    ) -> ((Value, [Option<String>; 3], bool), Value) {
        halves_called(
            "Body 1 (split)",
            unnamed,
            plane,
            bodies,
            pieces,
            picked,
            check,
        )
    }

    /// [`halves_among`], where the split calls its second piece `given` before the replay.
    fn halves_called(
        given: &str,
        unnamed: bool,
        plane: Value,
        bodies: Value,
        pieces: &str,
        picked: &[&str],
        check: &mut infer::Check<'_>,
    ) -> ((Value, [Option<String>; 3], bool), Value) {
        let after = [("left", -50.0), ("right", 50.0), ("low", 100.0)];
        halves_told(&after, given, unnamed, plane, bodies, pieces, picked, check).0
    }

    /// [`halves_called`], which leaves the blocks `after`, and why the pieces were not told apart.
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn halves_told(
        after: &[(&str, f64)],
        given: &str,
        unnamed: bool,
        plane: Value,
        bodies: Value,
        pieces: &str,
        picked: &[&str],
        check: &mut infer::Check<'_>,
    ) -> (((Value, [Option<String>; 3], bool), Value), Option<String>) {
        let source = stored(&[(1, &[("left", -50.0)]), (2, after)]);
        let mut model = rows(&[], picked);
        model["bodies"] = bodies;
        model["features"][1]["definition"]["value"] = json!({"kind": "split_body", "value": {
            "pieces": pieces, "targets": {"kind": "bodies", "value": [LEFT]}}});
        let mut ctx = context(&source, &model);
        // The plane has two of the pieces on one side, so the split named none.
        ctx.unnamed_bodies = true;
        let mut history = History::default();
        history.features.push(json!({"id": 1, "type": "extrude",
            "operation": "new_body", "body_names": ["Body 1"]}));
        history
            .features
            .push(json!({"id": 2, "type": "split", "body": "Body 1",
            "body_names": [given], "plane": plane}));
        let feature = &model["features"][1];
        ctx.looks.insert("Body 1".to_owned(), json!("look"));
        tell_apart(feature, 1, unnamed, &mut ctx, &mut history, &[], check);
        // The split body keeps its look, whatever it is called.
        let split = name(&ctx, LEFT).unwrap_or_else(|| "Body 1".to_owned());
        assert_eq!(ctx.looks, BTreeMap::from([(split, json!("look"))]));
        let found = (
            history.features[1]["body_names"].clone(),
            [LEFT, RIGHT, LOW].map(|id| name(&ctx, id)),
            ctx.unnamed_bodies,
        );
        let why = ctx.untold.get(&step(2)).cloned();
        ((found, history.features[1]["plane"].clone()), why)
    }

    #[test]
    fn a_later_step_can_pick_a_piece_of_a_split_that_left_several_on_one_side() {
        let named = |names: [&str; 3]| names.map(|name| Some(name.to_owned()));
        let (one, half, two) = ("Body 1", "Body 1 (split)", "Body 2");
        for (solids, expected) in [
            ([-50.0, 50.0, 100.0], [one, half, two]),
            ([-50.0, 100.0, 50.0], [one, two, half]),
            // The replay keeps the name on another piece than the source.
            ([50.0, 100.0, -50.0], [two, one, half]),
        ] {
            let mut check = Split(solids.to_vec(), 0, 0);
            let found = halves(json!([]), "all", &[RIGHT], &mut check);
            assert_eq!(found, (json!([half, two]), named(expected), false));
            assert_eq!(check.2, 1);
        }
        // A piece has a name in the source.
        let boss = json!([{"id": LOW, "name": "Boss"}]);
        let mut check = Split(vec![-50.0, 100.0, 50.0], 0, 0);
        let found = halves(boss.clone(), "all", &[LEFT], &mut check);
        let names = json!(["Boss", two]);
        assert_eq!(found, (names, named([one, two, "Boss"]), false));
        // Not after a body that SolidCraft could have given that name.
        let mut check = Split(vec![-50.0, 100.0, 50.0], 0, 0);
        let (found, _) = halves_among(true, Value::Null, boss, "all", &[LEFT], &mut check);
        let names = json!([half, two]);
        assert_eq!(found, (names, named([one, two, half]), true));
    }

    #[test]
    fn a_split_gives_the_name_of_a_piece_in_the_source_to_no_other_piece() {
        let boss = json!([{"id": LOW, "name": "Boss"}]);
        let named = |right: &str, low: &str| ["Body 1", right, low].map(|n| Some(n.to_owned()));
        for (unnamed, solids, names, expected) in [
            // The first piece behind the plane is another one, or the one with that name.
            (
                false,
                [-50.0, 50.0, 100.0],
                ["Body 2", "Boss"],
                named("Body 2", "Boss"),
            ),
            (
                false,
                [-50.0, 100.0, 50.0],
                ["Boss", "Body 3"],
                named("Body 3", "Boss"),
            ),
            (
                true,
                [-50.0, 100.0, 50.0],
                ["Boss", "Body 3"],
                named("Body 3", "Boss"),
            ),
        ] {
            let mut check = Split(solids.to_vec(), 0, 0);
            let bodies = boss.clone();
            let (found, _) = halves_called(
                "Boss",
                unnamed,
                Value::Null,
                bodies,
                "all",
                &[RIGHT],
                &mut check,
            );
            assert_eq!(found, (json!(names), expected, unnamed), "{solids:?}");
        }
    }

    #[test]
    fn a_split_faces_the_piece_that_keeps_the_split_bodys_name_in_the_source() {
        let plane = |x: Value, y: Value| json!({"type": "custom", "plane": {"origin": [0, 0, 0], "x_dir": x, "y_dir": y}});
        let (x, y) = (json!([1, 0, 0]), json!([0, 1, 0]));
        let (as_stated, turned) = (plane(x.clone(), y.clone()), plane(y, x));
        let base = json!([{"id": LEFT, "name": "Base"}]);
        for (solids, after, named, asked) in [
            // The split body is in front already, behind, or not the first piece on either side.
            ([-50.0, 50.0, 100.0], &as_stated, true, 1),
            ([50.0, -50.0, 100.0], &turned, true, 2),
            ([50.0, 100.0, -50.0], &as_stated, false, 1),
        ] {
            let mut check = Split(solids.to_vec(), 0, 0);
            let (found, plane) = halves_among(
                false,
                as_stated.clone(),
                base.clone(),
                "all",
                &[RIGHT],
                &mut check,
            );
            assert_eq!((&plane, check.2), (after, asked), "{solids:?}");
            let kept = found.1[0].as_deref();
            assert_eq!(kept, named.then_some("Body 1"), "{solids:?}");
            assert_eq!(found.1[1].is_some(), named, "{solids:?}");
        }
    }

    #[test]
    fn a_split_whose_pieces_are_not_all_shown_names_none() {
        let left = [-50.0, 50.0, 100.0];
        let boss = json!([{"id": LOW, "name": "Boss"}]);
        for (bodies, pieces, picked, solids, more, asked) in [
            // A piece is somewhere else, SolidCraft makes a body more, or two on one place.
            (json!([]), "all", RIGHT, [-50.0, 50.0, 130.0], 0, 1),
            (json!([]), "all", RIGHT, left, 1, 1),
            (json!([]), "all", RIGHT, [-50.0, 50.0, 50.0], 0, 1),
            // The piece that keeps the split body's name has another in the source.
            (boss, "all", RIGHT, [100.0, 50.0, -50.0], 0, 1),
            // No later step picks one, or the source does not say it keeps them all.
            (json!([]), "all", "another body", left, 0, 0),
            (json!([]), "unread", RIGHT, left, 0, 0),
        ] {
            let mut check = Split(solids.to_vec(), more, 0);
            let found = halves(bodies, pieces, &[picked], &mut check);
            let none = (json!(["Body 1 (split)"]), [None, None, None], true);
            assert_eq!((found, check.2), (none, asked), "{solids:?} {more}");
        }
        let found = halves(json!([]), "all", &[RIGHT], &mut infer::Unmeasured);
        assert_eq!(found.1, [None, None, None]);
    }

    /// Has one replay only.
    struct Once(Split);

    impl infer::Host for Once {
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
        ) -> Result<Replay, String> {
            if self.0 .2 > 0 {
                return Err(USED_UP.to_owned());
            }
            self.0.rebuilt(prefix, after, allowed)
        }
    }

    #[test]
    fn a_split_whose_shown_pieces_get_no_name_says_why() {
        let plane = json!({"type": "custom", "plane": {"origin": [0, 0, 0],
            "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}});
        let base = json!([{"id": LEFT, "name": "Base"}]);
        let both = json!([{"id": RIGHT, "name": "Front"}, {"id": LOW, "name": "Boss"}]);
        let all = [("left", -50.0), ("right", 50.0), ("low", 100.0)];
        for (after, bodies, solids, reason) in [
            // The split body is no first piece on either side, or has to be turned to the front.
            (&all[..], &base, vec![50.0, 100.0, -50.0], NAMED_PIECE),
            (&all[..], &base, vec![50.0, -50.0, 100.0], USED_UP),
            // It is gone, and both pieces have names.
            (&all[1..], &both, vec![50.0, 100.0], DIVIDED_GONE),
        ] {
            let mut check = Once(Split(solids, 0, 0));
            let ((found, turned), why) = halves_told(
                after,
                "Body 1 (split)",
                false,
                plane.clone(),
                bodies.clone(),
                "all",
                &[RIGHT],
                &mut check,
            );
            assert_eq!(why.as_deref(), Some(reason));
            assert_eq!(found.1, [None, None, None]);
            assert_eq!(turned, plane);
        }
    }

    #[test]
    fn only_a_fusion_split_says_why_its_pieces_were_not_shown() {
        for (id, why) in [("f3d:split", NOT_SHOWN), ("other:split", NOT_YET)] {
            let model = json!({"features": [{"id": id, "ordinal": 1, "definition": {
                "kind": "operation", "value": {"kind": "split_body", "value": {}}}}]});
            let mut ctx = Context::testing(&model);
            ctx.target_version = crate::SolidCraftVersion::V0_69_0;
            ctx.untold.insert(id.to_owned(), NOT_SHOWN.to_owned());
            assert_eq!(untold(id, &ctx), why);
        }
    }

    #[test]
    fn a_plan_says_which_steps_need_the_pieces_of_a_split() {
        // Also where the finished design names the split body and a piece.
        for bodies in [
            json!([]),
            json!([{"id": LEFT, "name": "Base"}, {"id": LOW, "name": "Boss"}]),
        ] {
            let mut check = Planned(Vec::new());
            let found = halves(bodies, "all", &[RIGHT], &mut check);
            assert!(found.1.iter().all(Option::is_some));
            assert_eq!(check.0, [step(3)]);
        }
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

    /// Of a body too large to read whole only some faces are, which can all be where it touches
    /// the next piece.
    #[test]
    fn a_body_is_found_by_faces_that_no_other_body_has() {
        let at = |x: f64, [y, z]: [f64; 2]| json!({"x": x, "y": y, "z": z});
        let state = |faces: &[f64]| {
            let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
            let mut state = json!({"face_owners": [], "face_geometry": [], "edge_geometry": []});
            let mut add = |key: &str, row: Value| state[key].as_array_mut().unwrap().push(row);
            for (n, x) in faces.iter().enumerate() {
                let face = format!("f{n}");
                add("face_owners", json!({"face": face, "body": "b"}));
                let plane = json!({"kind": "plane"});
                add("face_geometry", json!({"face": face, "surface": plane}));
                for k in 0..4 {
                    let (from, to) = (corners[k], corners[(k + 1) % 4]);
                    let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
                    let row = json!({"edge": format!("{face}e{k}"), "faces": [face],
                        "start": at(*x, from), "end": at(*x, to), "interior": at(*x, mid)});
                    add("edge_geometry", row);
                }
            }
            state
        };
        let one: [Block<'_>; 2] = [
            ("a", [0.0; 3], [10.0; 3]),
            ("b", [30.0, 0.0, 0.0], [40.0, 10.0, 10.0]),
        ];
        let next: [Block<'_>; 1] = [("", [10.0, 0.0, 0.0], [20.0, 10.0, 10.0])];
        let replay = replay(&[("One", &one[..]), ("Next", &next[..])]);
        let found = |faces: &[f64]| carried::stored_body(&state(faces), "b", &replay).cloned();
        assert!(carried::can_be_found(&state(&[10.0]), "b"));
        assert_eq!(found(&[10.0]), None);
        assert_eq!(found(&[10.0, 0.0]).as_deref(), Some("One"));
        assert_eq!(found(&[10.0, 20.0]).as_deref(), Some("Next"));
        // A face that no body has, as where SolidCraft leaves it divided, needs three that one has.
        assert_eq!(found(&[0.0, 30.0, 99.0, 40.0]).as_deref(), Some("One"));
        assert_eq!(found(&[0.0, 99.0, 40.0]), None);
        assert_eq!(found(&[0.0, 98.0, 30.0, 99.0, 40.0]), None);
        assert_eq!(found(&[99.0]), None);
        // One that another body has is never let pass.
        assert_eq!(found(&[0.0, 10.0, 30.0, 40.0, 20.0]), None);
    }

    /// A block of a stored state, 10 mm a side: its name, where it starts along X, and the body it
    /// is part of. Its faces keep their ids whatever body that is.
    type Lump<'a> = (&'a str, f64, &'a str);

    /// The records of a state that holds these blocks where they are, without a placement.
    fn lumps(blocks: &[Lump<'_>]) -> Value {
        let cube = cadmpeg_ir::examples::unit_cube().unwrap();
        let cube = serde_json::to_value(&cube.geometry).unwrap();
        let mut records = cube.clone();
        for rows in records.as_object_mut().unwrap().values_mut() {
            *rows = json!([]);
        }
        let mut bodies = BTreeSet::new();
        for (name, x, body) in blocks {
            let text = cube.to_string();
            let text = text.replace("synthetic:cube:", &format!("synthetic:{name}:"));
            let mut more: Value = serde_json::from_str(&text).unwrap();
            let own = format!("synthetic:{name}:body#0");
            let owner = format!("synthetic:{body}:body#0");
            let shift = |at: &mut Value| *at = json!(at.as_f64().unwrap() + x);
            for row in more["points"].as_array_mut().unwrap() {
                shift(&mut row["position"]["x"]);
            }
            for arena in ["curves", "surfaces"] {
                for row in more[arena].as_array_mut().unwrap() {
                    shift(&mut row["geometry"]["value"]["origin"]["x"]);
                }
            }
            for row in more["regions"].as_array_mut().unwrap() {
                assert_eq!(row["body"], own.as_str());
                row["body"] = json!(owner);
            }
            if bodies.insert(owner.clone()) {
                more["bodies"][0]["id"] = json!(owner);
            } else {
                more["bodies"] = json!([]);
            }
            for (arena, rows) in more.as_object().unwrap() {
                if let (Some(all), Some(rows)) = (records[arena].as_array_mut(), rows.as_array()) {
                    all.extend(rows.clone());
                }
            }
        }
        records
    }

    /// Rebuilds bodies of blocks that start at these X positions: "Body 1", those the step names,
    /// and then the ones with a name of their own.
    struct Divides<'a>(&'a [&'a [f64]], &'a [(&'a str, &'a [f64])]);

    impl infer::Host for Divides<'_> {
        fn fit(
            &mut self,
            _: &History,
            _: Option<&[crate::verify::StoredBody]>,
            _: bool,
            _: bool,
        ) -> infer::Fit {
            infer::Fit::Unknown
        }

        fn rebuilt(&mut self, prefix: &History, _: u64, _: Allowed) -> Result<Replay, String> {
            let given = prefix.features.last().unwrap()["body_names"].as_array();
            let names = given.unwrap().iter().filter_map(Value::as_str);
            let pieces = std::iter::once("Body 1")
                .chain(names)
                .zip(self.0.iter().copied());
            // Each block has names of its own, or the faces of two would share their edges.
            let tags = ["a", "b", "c", "d"];
            let bodies: Vec<(&str, Vec<Block<'_>>)> = pieces
                .chain(self.1.iter().copied())
                .map(|(name, starts)| {
                    let blocks = tags.iter().zip(starts);
                    let block = |(tag, x): (&&'static str, &f64)| {
                        (*tag, [*x, 0.0, 0.0], [x + 10.0, 10.0, 10.0])
                    };
                    (name, blocks.map(block).collect())
                })
                .collect();
            let bodies: Vec<(&str, &[Block<'_>])> = bodies
                .iter()
                .map(|(name, blocks)| (*name, blocks.as_slice()))
                .collect();
            Ok(replay(&bodies))
        }
    }

    /// What a cut gave its bodies: the names of the left, right and low body, those the step states,
    /// and the ids of the bodies that no later step may pick.
    type CutNames = ([Option<String>; 3], Value, Vec<String>);

    /// Cuts "Body 1", the left body, where the states before and after hold the blocks `before` and
    /// `after`, and a later step picks the right body. The low one, where `other` has it, is "Other"
    /// and no part of the cut.
    fn divide(
        before: &[Lump<'_>],
        after: &[Lump<'_>],
        named: Value,
        other: bool,
        check: &mut infer::Check<'_>,
    ) -> CutNames {
        let source = stored_records(four_steps(), &[(1, lumps(before)), (2, lumps(after))]);
        let mut model = rows(&[], &[RIGHT]);
        model["bodies"] = named;
        let mut ctx = context(&source, &model);
        let body = |id: &str, name: &str| ((step(1), id.to_owned()), name.to_owned());
        ctx.generated_bodies.push(body(LEFT, "Body 1"));
        if other {
            ctx.generated_bodies.push(body(LOW, "Other"));
        }
        let mut history = History::default();
        history.features.push(json!({"id": 1, "type": "extrude",
            "operation": "new_body", "body_names": ["Body 1"]}));
        history.features.push(json!({"id": 2, "type": "extrude",
            "operation": "cut", "targets": ["Body 1"]}));
        let feature = &model["features"][1];
        tell_apart(feature, 1, false, &mut ctx, &mut history, &[], check);
        (
            [LEFT, RIGHT, LOW].map(|id| name(&ctx, id)),
            history.features[1]["body_names"].clone(),
            ctx.misplaced.keys().cloned().collect(),
        )
    }

    /// The left body before the cut: two blocks.
    const WHOLE: &[Lump<'static>] = &[("left", -50.0, "left"), ("right", 50.0, "left")];

    /// After it: the right block is a body of its own, with six faces the cut made. They come first
    /// in the state, and no replay here has them, as where SolidCraft leaves them divided.
    const PIECES: [Lump<'static>; 3] = [
        ("left", -50.0, "left"),
        ("made", 300.0, "right"),
        ("right", 50.0, "right"),
    ];

    fn some(names: [Option<&str>; 3]) -> [Option<String>; 3] {
        names.map(|name| name.map(str::to_owned))
    }

    #[test]
    fn a_piece_is_found_by_the_faces_its_cut_left_as_they_were() {
        let none = json!([]);
        let apart: &[&[f64]] = &[&[-50.0], &[50.0]];
        let found = divide(
            WHOLE,
            &PIECES,
            none.clone(),
            false,
            &mut Divides(apart, &[]),
        );
        let names = some([Some("Body 1"), Some("Body 2"), None]);
        assert_eq!(found, (names, json!(["Body 2"]), Vec::new()));
        // SolidCraft keeps the name of the cut body on the new piece: the names change places.
        let other: &[&[f64]] = &[&[50.0], &[-50.0]];
        let found = divide(
            WHOLE,
            &PIECES,
            none.clone(),
            false,
            &mut Divides(other, &[]),
        );
        let names = some([Some("Body 2"), Some("Body 1"), None]);
        assert_eq!(found, (names, json!(["Body 2"]), Vec::new()));
        // They can't where the source has a name for the piece, so no step may use the wrong one.
        let boss = json!([{"id": RIGHT, "name": "Boss"}]);
        let found = divide(
            WHOLE,
            &PIECES,
            boss.clone(),
            false,
            &mut Divides(other, &[]),
        );
        assert_eq!(found, (some([None; 3]), Value::Null, vec![LEFT.to_owned()]));
        // A replay with another body than the source takes no name back.
        let more: &[(&str, &[f64])] = &[("More", &[700.0])];
        let found = divide(WHOLE, &PIECES, boss, false, &mut Divides(other, more));
        let names = some([Some("Body 1"), None, None]);
        assert_eq!(found, (names, Value::Null, Vec::new()));
        // The state before the cut has the same block at another place: no face is as it was.
        let moved: &[Lump<'_>] = &[("left", -50.0, "left"), ("right", 90.0, "left")];
        let found = divide(moved, &PIECES, none, false, &mut Divides(apart, &[]));
        let names = some([Some("Body 1"), None, None]);
        assert_eq!(found, (names, Value::Null, Vec::new()));
    }

    #[test]
    fn a_body_the_cut_did_not_reach_is_never_taken_for_its_piece() {
        // The low body stands where the right piece does, with the same faces.
        let low: Lump<'_> = ("low", 50.0, "low");
        let before = [WHOLE, &[low]].concat();
        let after = [&PIECES[..], &[low]].concat();
        let kept = some([Some("Body 1"), None, Some("Other")]);
        let other: &[(&str, &[f64])] = &[("Other", &[50.0])];
        for pieces in [
            // The rebuilt cut divided nothing, and left another body.
            &[&[-50.0, 50.0][..], &[500.0]],
            // The faces of the piece are only on the low body.
            &[&[-50.0][..], &[500.0]],
            // Each piece is where it should be, and nothing tells the right one from the low body.
            &[&[-50.0][..], &[50.0]],
        ] {
            let mut check = Divides(pieces, other);
            let found = divide(&before, &after, json!([]), true, &mut check);
            assert_eq!(found, (kept.clone(), Value::Null, Vec::new()), "{pieces:?}");
        }
    }

    #[test]
    fn a_piece_is_found_only_with_every_other_piece() {
        // The low body is a new piece too, and the cut left none of its faces as it was.
        let after = [&PIECES[..], &[("low", 100.0, "low")]].concat();
        let kept = some([Some("Body 1"), None, None]);
        // The name of the cut body is on the right piece, and nothing shows the low one.
        let lost: &[&[f64]] = &[&[50.0], &[-50.0], &[500.0]];
        let found = divide(WHOLE, &after, json!([]), false, &mut Divides(lost, &[]));
        assert_eq!(found, (kept, Value::Null, Vec::new()));
        // With the low one shown, all of them are found.
        let shown: &[&[f64]] = &[&[-50.0], &[50.0], &[100.0]];
        let found = divide(WHOLE, &after, json!([]), false, &mut Divides(shown, &[]));
        let names = some([Some("Body 1"), Some("Body 2"), Some("Body 3")]);
        assert_eq!(found, (names, json!(["Body 2", "Body 3"]), Vec::new()));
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
