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
//! of them and the step names the others, so a piece a later step picks is found the same way.
//! A Split Body can leave several pieces on one side of its plane, which does not tell those apart.
//! When a later step picks a piece, each of them is found on such a replay too ([`tell_split`]).
//!
//! A mirror of a step that made a body repeats that step alone, whatever later steps did to the
//! body. Its one copy gets a name when such a replay shows that it is the source's ([`tell_copy`]).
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

/// Most replays that show the copy of a mirrored step, for one history. They are allowed on top, so
/// that no cut or split goes without its replay because of a mirror.
const MAX_MIRROR_REPLAYS: usize = 4;

/// The time the replays of [`MAX_MIRROR_REPLAYS`] may take together: as much for each as
/// [`PIECE_TIME`] gives.
const MIRROR_TIME: Duration = Duration::from_secs(30);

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
const NOT_THE_STEP: &str = "SolidCraft's replay copies the body as later steps left it, or does \
     not show that it copies the step alone, which is not supported yet";
const NOT_READ: &str = "too little of the model the file stores right after that step can be read \
     for a SolidCraft replay to show it";
const NAMED_PIECE: &str = "SolidCraft leaves the divided body's name on another piece than the \
     source does, and one of the two has a name of its own there, which is not supported yet";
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
    /// That of the copies of mirrored steps.
    Mirrors,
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
    mirrors: Allowance,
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
            mirrors: Allowance::new(MAX_MIRROR_REPLAYS, MIRROR_TIME),
        }
    }
}

impl Rebuilds {
    /// Gives the next history the whole allowance.
    pub(crate) fn start(&mut self) {
        self.together = Allowance::new(MAX_REPLAYS, TIME);
        self.pieces = Allowance::new(MAX_PIECE_REPLAYS, PIECE_TIME);
        self.mirrors = Allowance::new(MAX_MIRROR_REPLAYS, MIRROR_TIME);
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
            Allowed::Mirrors => &mut self.mirrors,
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

/// Why the one body that the step `step` made has no name, where a replay was to show it: a piece a
/// cut left, or the copy of a mirrored step.
pub(super) fn untold_sole<'c>(step: &str, ctx: &'c Context) -> Option<&'c String> {
    ctx.untold.get(step)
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
    if ctx.target_version < crate::SolidCraftVersion::V0_69_0 {
        return;
    }
    if let Some(mirrored) = mirrored_step(feature, history, ctx) {
        return tell_copy(feature, mirrored, unnamed, ctx, history, params, check);
    }
    if !told_apart(feature) {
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

/// The one copy a mirror of a step made, and what it is a copy of.
struct Mirrored {
    /// The CADIR id of the copy.
    copy: String,
    /// The name of the body the repeated step made, which later steps have changed.
    seed: String,
    /// The model the source stores right after the mirror.
    state: Value,
    /// How many bodies it holds.
    count: usize,
    /// The ids of the later steps that can't be written without the name of the copy.
    needed_by: Vec<String>,
}

/// What the mirror `feature`, just written as the last of `history`'s features, copied: when it
/// repeats one step that made one new body, the stored states prove that the body was changed
/// since, a later step needs the name of the copy, and the states show that the mirror added the
/// copy and changed nothing else. `Err` says why such a copy can't be looked for. A body that is
/// unchanged is mirrored itself ([`super::modify::mirrors_a_made_body`]).
fn mirrored_step(
    feature: &Value,
    history: &History,
    ctx: &Context,
) -> Option<Result<Mirrored, &'static str>> {
    let definition = operation(feature);
    if operation_kind(feature) != Some("pattern")
        || definition.pointer("/pattern/kind").and_then(Value::as_str) != Some("mirror")
    {
        return None;
    }
    let [seed] = definition.get("seeds")?.as_array()?.as_slice() else {
        return None;
    };
    if seed.get("kind").and_then(Value::as_str) != Some("feature") {
        return None;
    }
    let seed = seed.get("value")?.as_str()?;
    // As it is written, the mirror has to repeat that step alone, and the step to make one body.
    let mirror = history.features.last()?;
    let [repeated] = mirror.get("features")?.as_array()?.as_slice() else {
        return None;
    };
    if mirror.get("type").and_then(Value::as_str) != Some("mirror")
        || mirror.get("body_names").is_some()
    {
        return None;
    }
    let row = history
        .features
        .iter()
        .rev()
        .find(|row| row.get("name") == Some(repeated))?;
    if row.get("operation").and_then(Value::as_str) != Some("new_body")
        || row.get("body_names")?.as_array()?.len() != 1
    {
        return None;
    }
    let own = feature.get("id")?.as_str()?;
    let states = ctx.states()?;
    let sole = |step: &str| match states.proven_new_bodies(step)?.as_slice() {
        [body] => Some(body.clone()),
        _ => None,
    };
    let copy = sole(own)?;
    let needed_by = needing_names(feature, &copy, ctx);
    if needed_by.is_empty() {
        return None;
    }
    let body = sole(seed)?;
    let name = known_name(&body, ctx)?.clone();
    // The source has to copy the step alone too. The changed body can have as many faces.
    let faces = states.face_count(own, &copy)?;
    // The records are compared last: that reads all of them.
    if ctx.body_name_shared(&body, &name)
        || states.face_count(own, &body).is_none()
        || states.face_count(seed, &body) != Some(faces)
        || !states.changed_until(seed, own, &body)
        || !states.only_adds(own, &copy)
    {
        return None;
    }
    let stored = stored_after(own, &BTreeSet::from([copy.as_str()]), ctx);
    let Some((state, count)) = stored.and_then(|(state, _)| {
        let count = held(&state)?.len();
        Some((state, count))
    }) else {
        return Some(Err(NOT_READ));
    };
    Some(Ok(Mirrored {
        copy,
        seed: name,
        state,
        count,
        needed_by,
    }))
}

/// The ids of the steps after `feature` that are not suppressed and can't be written without the
/// name of the body `id`: those that work on it, copy it, or change only some bodies with it among
/// them. Any other step that mentions it is written as if it had none.
fn needing_names(feature: &Value, id: &str, ctx: &Context) -> Vec<String> {
    let ids = BTreeSet::from([id]);
    if !picked_later(feature, &ids, ctx) {
        return Vec::new();
    }
    let ordinal = |row: &Value| row.get("ordinal").and_then(Value::as_u64);
    let own = ordinal(feature);
    let needs = |row: &&Value| {
        let definition = operation(row);
        let named = match operation_kind(row) {
            Some("combine" | "delete_body" | "move_body" | "split_body" | "pattern") => {
                Some(definition)
            }
            // A Boolean of every body is written without names.
            _ if definition.get("every_input_body").and_then(Value::as_bool) == Some(true) => None,
            _ => definition.get("targets"),
        };
        row.get("suppressed").and_then(Value::as_bool) != Some(true)
            && ordinal(row) > own
            && named.is_some_and(|named| mentions(named, &ids))
    };
    ctx.arena("features")
        .iter()
        .filter(needs)
        .filter_map(|row| row.get("id")?.as_str())
        .map(str::to_owned)
        .collect()
}

/// Names the copy of the mirror `feature`, the last of `history`'s features. SolidCraft (0.69 and
/// newer) gives the copy of a step that made a body the name the mirror states for it. It gets one
/// only when a replay shows it where the source has it. Without that, later steps can't use it.
fn tell_copy(
    feature: &Value,
    mirrored: Result<Mirrored, &str>,
    unnamed: bool,
    ctx: &mut Context,
    history: &mut History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) {
    let Some(step) = feature.get("id").and_then(Value::as_str) else {
        return;
    };
    let mirrored = match mirrored {
        Ok(mirrored) => mirrored,
        Err(why) => {
            ctx.untold.insert(step.to_owned(), why.to_owned());
            return;
        }
    };
    let Some(name) = sole_name(feature, &mirrored.copy, unnamed, ctx) else {
        return;
    };
    let assumed = check.assumes_match();
    if assumed {
        // Only a copy that a replay could show may count as shown.
        if !carried::can_be_found(&mirrored.state, &mirrored.copy) {
            return;
        }
    } else if let Err(why) = shown_copy(&mirrored, &name, ctx, history, params, check) {
        ctx.untold.insert(step.to_owned(), why);
        return;
    }
    let made = [sole_made(&mirrored.copy, &name)];
    if assumed {
        check.assumed_copies(mirrored.needed_by);
    }
    let Some(fields) = history.features.last_mut().and_then(Value::as_object_mut) else {
        return;
    };
    fields.insert("body_names".to_owned(), json!([name]));
    bind(feature, &made, unnamed, ctx);
}

/// Whether the replay of the history up to the mirror makes the copy, called `name`, where the
/// source has it and out of the repeated step alone. `Err` says why not.
fn shown_copy(
    mirrored: &Mirrored,
    name: &String,
    ctx: &Context,
    history: &History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) -> Result<(), String> {
    let names = std::slice::from_ref(name);
    let replay = rebuilt_as(
        names,
        mirrored.count,
        Allowed::Mirrors,
        ctx,
        history,
        params,
        check,
    )?;
    if carried::stored_body(&mirrored.state, &mirrored.copy, &replay) != Some(name) {
        return Err(NOT_SHOWN.to_owned());
    }
    // The flat faces of the step can all be there still on the body as later steps left it, so a
    // copy of that one passes the test above. It then has the faces of that body, all of them.
    let areas = |name: &str| -> Option<Vec<f64>> {
        let at = replay.bodies.iter().position(|(body, _)| body == name)?;
        let mut areas: Vec<f64> = replay.faces.get(at)?.iter().map(|face| face.area).collect();
        areas.sort_by(f64::total_cmp);
        Some(areas)
    };
    match (areas(name), areas(&mirrored.seed)) {
        (Some(copied), Some(now)) if !same_areas(&copied, &now) => Ok(()),
        _ => Err(NOT_THE_STEP.to_owned()),
    }
}

/// Whether the sorted areas `one` and `other` can be those of a body and its mirror image. Two
/// bodies wrongly taken for that only cost a copy its name.
fn same_areas(one: &[f64], other: &[f64]) -> bool {
    one.len() == other.len()
        && one
            .iter()
            .zip(other)
            .all(|(a, b)| (a - b).abs() <= crate::tolerances::AREA_RELATIVE * a.abs().max(b.abs()))
}

/// Names the pieces the cut `feature` left of a body, when a later step picks one that is a new
/// body in the source. The cut was just written as the last of `history`'s features.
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
    if new.iter().any(|id| known_name(id, ctx).is_some()) || !picked_later(feature, &ids, ctx) {
        return;
    }
    let wanted = with_cut_bodies(&ids, history, ctx);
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
        match find_pieces(&state, &new, &trial, ctx, history, params, check) {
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

/// Where a replay shows a piece of a cut body that is a new body in the source.
enum Piece {
    /// A piece the step names, by its place among those names.
    Named(usize),
    /// The piece that keeps the `name` of the cut body, which the source has as the piece the
    /// step names at `at`.
    Kept { name: String, at: usize },
}

/// Finds each of the `new` bodies of the stored `state` after a cut on the replay of the history
/// up to it, the pieces the step names called `trial`. `Err` says why, unless all of them are
/// found.
fn find_pieces(
    state: &Value,
    new: &[String],
    trial: &[String],
    ctx: &Context,
    history: &History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) -> Result<Vec<Piece>, String> {
    let mut prefix = infer::prefix(history, ctx, params);
    let fields = prefix.features.last_mut().and_then(Value::as_object_mut);
    let fields = fields.ok_or(NOT_YET)?;
    fields.insert("body_names".to_owned(), json!(trial));
    let id = fields.get("id").and_then(Value::as_u64).ok_or(NOT_YET)?;
    let replay = check.rebuilt(&prefix, id, Allowed::Pieces)?;
    pieces_on(&replay, state, new, trial, ctx).map_err(str::to_owned)
}

/// Where `replay` shows each of the `new` bodies of the stored `state`. `Err` says why, unless
/// each is on a solid of its own that can have its name, and the replay has as many bodies as the
/// source.
fn pieces_on(
    replay: &Replay,
    state: &Value,
    new: &[String],
    trial: &[String],
    ctx: &Context,
) -> Result<Vec<Piece>, &'static str> {
    let held: Vec<&str> = state
        .get("bodies")
        .and_then(Value::as_array)
        .and_then(|bodies| bodies.iter().map(Value::as_str).collect())
        .ok_or(NOT_YET)?;
    if replay.bodies.len() != held.len()
        || !trial
            .iter()
            .all(|name| replay.bodies.iter().any(|(body, _)| body == name))
    {
        return Err(NOT_SHOWN);
    }
    let place = |name: &String| trial.iter().position(|given| given == name);
    let mut taken: BTreeSet<usize> = BTreeSet::new();
    let mut found: Vec<Piece> = Vec::with_capacity(new.len());
    for id in new {
        let name = carried::stored_body(state, id, replay).ok_or(NOT_SHOWN)?;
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
                let at = carried::stored_body(state, body, replay).and_then(place);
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
    allowed: Allowed,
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
    let replay = check.rebuilt(&prefix, id, allowed)?;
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
        Allowed::Pieces,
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
    let name = sole_name(feature, id, unnamed, ctx)?;
    bind(feature, &[sole_made(id, &name)], unnamed, ctx);
    Some(name)
}

/// The name [`name_sole`] gives the one body `id` that `feature` made.
fn sole_name(feature: &Value, id: &str, unnamed: bool, ctx: &Context) -> Option<String> {
    if !picked_later(feature, &BTreeSet::from([id]), ctx) {
        return None;
    }
    let own = ctx
        .row("bodies", id)
        .and_then(|row| row.get("name")?.as_str())
        .filter(|name| !unnamed && kept_by_pattern(name) && !ctx.body_name_taken(name))
        .map(str::to_owned);
    own.or_else(|| numbered(|name| !ctx.body_name_taken(name) && !source_name(name, ctx)))
}

/// The one body `id` a step made, to be bound to `name`.
fn sole_made(id: &str, name: &str) -> Made {
    Made {
        id: id.to_owned(),
        name: name.to_owned(),
        bound: false,
        held: false,
        solid: Some(0),
    }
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

    /// A design of four steps with the states stored after some of them: the blocks, 10 mm a
    /// side, that the model holds there, each with its X position.
    pub(in crate::history) fn stored(states: &[(usize, &[(&str, f64)])]) -> dutchman_core::Model {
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
        let evaluations: Vec<Value> = states
            .iter()
            .map(|(n, held)| {
                let mut records = block.clone();
                for rows in records.as_object_mut().unwrap().values_mut() {
                    *rows = json!([]);
                }
                for (name, x) in *held {
                    add(&mut records, name, *x);
                }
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

    /// The blocks of a rebuilt body, by where each starts and ends along X.
    type Boxes<'a> = &'a [(f64, f64)];

    /// Rebuilds "Block" as the first boxes, and the copy a mirror names as the second, when it
    /// makes one. Counts the replays.
    struct Mirrors<'a>(Boxes<'a>, Option<Boxes<'a>>, usize);

    impl infer::Host for Mirrors<'_> {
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
            assert_eq!(allowed, Allowed::Mirrors);
            self.2 += 1;
            let last = prefix.features.last().unwrap();
            assert_eq!(last["id"], after);
            // The step is still repeated, not the body.
            assert_eq!(last["features"], json!(["Step 1"]));
            // Each box has tags of its own, so that no edge is taken for one of another box.
            let blocks = |boxes: Boxes<'_>| -> Vec<Block<'static>> {
                let block = |((low, high), tag): (&(f64, f64), _)| {
                    (tag, [*low, 0.0, 0.0], [*high, 10.0, 10.0])
                };
                boxes.iter().zip(["a", "b"]).map(block).collect()
            };
            let seed = blocks(self.0);
            let copy = self.1.map(blocks);
            let mut bodies: Vec<(&str, &[Block<'_>])> = vec![("Block", seed.as_slice())];
            if let Some(copy) = &copy {
                bodies.push((last["body_names"][0].as_str().unwrap(), copy.as_slice()));
            }
            Ok(replay(&bodies))
        }
    }

    /// The blocks the source holds after the steps 1, 2 and 3.
    type States<'a> = [&'a [(&'a str, f64)]; 3];

    /// Mirrors the steps `seeds`, where step 1 made the left body, "Block", and step 2 changed it,
    /// before a Combine that picks the copy.
    fn mirrored(
        seeds: &[usize],
        states: States<'_>,
        version: crate::SolidCraftVersion,
        check: &mut infer::Check<'_>,
    ) -> (Value, Option<String>, Option<String>) {
        let combine = json!({"kind": "combine", "value": {"bodies": [RIGHT]}});
        mirrored_before(combine, seeds, states, version, check)
    }

    /// [`mirrored`], before a step that is `last`. `states` are the blocks the source holds after
    /// the steps 1, 2 and 3. Gives the name of the copy in the mirror, the one a later step finds it
    /// by, and why it has none.
    fn mirrored_before(
        last: Value,
        seeds: &[usize],
        states: States<'_>,
        version: crate::SolidCraftVersion,
        check: &mut infer::Check<'_>,
    ) -> (Value, Option<String>, Option<String>) {
        let [made, changed, after] = states;
        let source = stored(&[(1, made), (2, changed), (3, after)]);
        let mut model = rows(&[], &[]);
        let row = model["features"][2].clone();
        model["features"].as_array_mut().unwrap().push(row);
        let seeds: Vec<Value> = seeds
            .iter()
            .map(|n| json!({"kind": "feature", "value": step(*n)}))
            .collect();
        model["features"][2]["definition"]["value"] = json!({"kind": "pattern", "value": {
            "seeds": seeds, "pattern": {"kind": "mirror",
                "plane_origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                "plane_normal": {"x": 1.0, "y": 0.0, "z": 0.0}}}});
        model["features"][3]["id"] = json!(step(4));
        model["features"][3]["ordinal"] = json!(4);
        model["features"][3]["definition"]["value"] = last;
        let mut ctx = context(&source, &model);
        ctx.target_version = version;
        ctx.generated_bodies
            .push(((step(1), LEFT.to_owned()), "Block".to_owned()));
        for n in [1, 2] {
            ctx.feature_names.insert(step(n), format!("Step {n}"));
        }
        let mut history = History::default();
        history
            .features
            .push(json!({"id": 1, "name": "Step 1", "type": "extrude",
            "operation": "new_body", "body_names": ["Block"]}));
        history
            .features
            .push(json!({"id": 2, "name": "Step 2", "type": "extrude",
            "operation": "join", "targets": ["Block"]}));
        // As it is mapped: a mirror of the step, whose copy has no name.
        let feature = &model["features"][2];
        let mirror = crate::history::pattern::map(
            feature,
            operation(feature),
            &mut ctx,
            &mut history.features,
        )
        .unwrap();
        assert!(ctx.unnamed_bodies);
        history.features.push(mirror.clone());
        tell_apart(feature, 2, false, &mut ctx, &mut history, &[], check);
        let found = name(&ctx, RIGHT);
        assert_eq!(ctx.unnamed_bodies, found.is_none());
        assert_eq!(name(&ctx, LEFT).unwrap(), "Block");
        // Only the name is added to what was mapped.
        let mut written = history.features[2].clone();
        let names = written
            .as_object_mut()
            .unwrap()
            .remove("body_names")
            .unwrap_or_default();
        assert_eq!(written, mirror);
        (names, found, ctx.untold.get(&step(3)).cloned())
    }

    /// Step 2 stores the left body elsewhere than step 1 did, so it changed it.
    const CHANGED: States<'static> = [
        &[("left", 40.0)],
        &[("left", 50.0)],
        &[("left", 50.0), ("right", -50.0)],
    ];

    /// What SolidCraft makes of the left body: the block of step 1 and what step 2 joined to it.
    const JOINED: Boxes<'static> = &[(50.0, 60.0), (70.0, 75.0)];

    #[test]
    fn a_mirror_of_a_step_names_the_copy_of_a_body_changed_since() {
        let new = crate::SolidCraftVersion::V0_69_0;
        let named = (json!(["Body 1"]), Some("Body 1".to_owned()), None);
        let mut check = Mirrors(JOINED, Some(&[(-50.0, -40.0)]), 0);
        assert_eq!(mirrored(&[1], CHANGED, new, &mut check), named);
        assert_eq!(check.2, 1);
        // A copy that touches the body it was made from is a body of its own all the same.
        let touching: States<'_> = [CHANGED[0], CHANGED[1], &[("left", 50.0), ("right", 40.0)]];
        let mut check = Mirrors(JOINED, Some(&[(40.0, 50.0)]), 0);
        assert_eq!(mirrored(&[1], touching, new, &mut check), named);
        // It has no name where SolidCraft joined the two.
        let mut check = Mirrors(&[(40.0, 65.0)], None, 0);
        let none = |why: &str| (Value::Null, None::<String>, Some(why.to_owned()));
        assert_eq!(mirrored(&[1], touching, new, &mut check), none(NOT_SHOWN));
    }

    #[test]
    fn a_mirror_that_copies_the_changed_body_names_nothing() {
        let new = crate::SolidCraftVersion::V0_69_0;
        let none = |why: &str| (Value::Null, None::<String>, Some(why.to_owned()));
        // Each flat face of the source's copy is there, and so is what step 2 joined.
        let both: Boxes<'_> = &[(-50.0, -40.0), (-65.0, -60.0)];
        let mut check = Mirrors(JOINED, Some(both), 0);
        assert_eq!(mirrored(&[1], CHANGED, new, &mut check), none(NOT_THE_STEP));
        // The copy is at another place.
        let mut check = Mirrors(JOINED, Some(&[(-80.0, -70.0)]), 0);
        assert_eq!(mirrored(&[1], CHANGED, new, &mut check), none(NOT_SHOWN));
        // Without a replay nothing shows it.
        assert_eq!(
            mirrored(&[1], CHANGED, new, &mut infer::Unmeasured),
            none(NOT_ASKED)
        );
    }

    #[test]
    fn only_a_mirror_of_one_step_with_one_copy_is_replayed() {
        let new = crate::SolidCraftVersion::V0_69_0;
        let old = crate::SolidCraftVersion::V0_68_0;
        let copies: &[(&str, f64)] = &[("left", 50.0), ("right", -50.0), ("low", 100.0)];
        let moved: &[(&str, f64)] = &[("left", 55.0), ("right", -50.0)];
        let low: &[(&str, f64)] = &[("low", 100.0)];
        let [made, changed, _] = CHANGED;
        let cases: [(&[usize], States<'_>, crate::SolidCraftVersion); 6] = [
            // An older target, which does not take the name, and several steps.
            (&[1], CHANGED, old),
            (&[1, 2], CHANGED, new),
            // Two copies, and a mirror that changed the body it repeats.
            (&[1], [made, changed, copies], new),
            (&[1], [made, changed, moved], new),
            // A body no step has changed is mirrored itself. One that is gone shows no change.
            (&[1], [changed, changed, CHANGED[2]], new),
            (&[1], [made, low, &[("low", 100.0), ("right", -50.0)]], new),
        ];
        for (seeds, states, version) in cases {
            let mut check = Mirrors(JOINED, Some(&[(-50.0, -40.0)]), 0);
            let found = mirrored(seeds, states, version, &mut check);
            assert_eq!(found, (Value::Null, None, None));
            assert_eq!(check.2, 0);
        }
    }

    #[test]
    fn a_mirror_whose_copy_needs_no_name_is_left_as_it_was() {
        let new = crate::SolidCraftVersion::V0_69_0;
        let extrude = |every: bool| {
            json!({"kind": "extrude", "value": {"op": "cut", "every_input_body": every,
                "targets": {"kind": "bodies", "value": [LEFT, RIGHT]}}})
        };
        // A cut of every body is written without names, and a cut of only some needs them.
        let mut check = Mirrors(JOINED, Some(&[(-50.0, -40.0)]), 0);
        let found = mirrored_before(extrude(true), &[1], CHANGED, new, &mut check);
        assert_eq!((found, check.2), ((Value::Null, None, None), 0));
        let mut check = Mirrors(JOINED, Some(&[(-50.0, -40.0)]), 0);
        let found = mirrored_before(extrude(false), &[1], CHANGED, new, &mut check);
        assert_eq!((found.0, check.2), (json!(["Body 1"]), 1));
    }

    /// Has no replay left.
    struct Spent;

    impl infer::Host for Spent {
        fn fit(
            &mut self,
            _: &History,
            _: Option<&[crate::verify::StoredBody]>,
            _: bool,
            _: bool,
        ) -> infer::Fit {
            infer::Fit::Unknown
        }

        fn rebuilt(&mut self, _: &History, _: u64, _: Allowed) -> Result<Replay, String> {
            Err(USED_UP.to_owned())
        }
    }

    #[test]
    fn a_mirror_past_its_own_replays_names_nothing_and_takes_none_from_cuts() {
        let new = crate::SolidCraftVersion::V0_69_0;
        let none = (Value::Null, None, Some(USED_UP.to_owned()));
        assert_eq!(mirrored(&[1], CHANGED, new, &mut Spent), none);
        let mut rebuilds = Rebuilds::default();
        let step = |n: usize| asked(json!([{"id": n}]), json!([]));
        let run = |_: &Budget, _: Duration| Some(Replay::default());
        for n in 0..MAX_MIRROR_REPLAYS {
            assert!(rebuilds.of(Allowed::Mirrors, &step(n), run).is_ok());
        }
        let refused = rebuilds.of(Allowed::Mirrors, &step(MAX_MIRROR_REPLAYS), run);
        assert_eq!(refused.unwrap_err(), USED_UP);
        for n in 0..MAX_PIECE_REPLAYS {
            assert!(rebuilds.of(Allowed::Pieces, &step(n), run).is_ok());
        }
        rebuilds.start();
        assert!(rebuilds.of(Allowed::Mirrors, &step(0), run).is_ok());
    }

    /// Takes every candidate without measuring, and keeps the steps that pick a mirror's copy.
    struct PlannedCopies(Vec<String>);

    impl infer::Host for PlannedCopies {
        fn assumes_match(&self) -> bool {
            true
        }

        fn assumed_picks(&mut self, _: Vec<String>) {
            self.0.push("one of several bodies".to_owned());
        }

        fn assumed_copies(&mut self, steps: Vec<String>) {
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
    fn a_plan_says_which_steps_pick_the_copy_of_a_mirror() {
        let new = crate::SolidCraftVersion::V0_69_0;
        let mut check = PlannedCopies(Vec::new());
        let (names, ..) = mirrored(&[1], CHANGED, new, &mut check);
        assert_eq!(names, json!(["Body 1"]));
        assert_eq!(check.0, [step(4)]);
    }

    /// Rebuilds a cut body as two pieces at these X positions: the one that keeps the name
    /// "Body 1", and the one the step names. Counts the replays.
    struct Pieces([f64; 2], usize);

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
            assert_eq!(allowed, Allowed::Pieces);
            self.1 += 1;
            let given = &prefix.features.last().unwrap()["body_names"];
            let block =
                |x: f64| -> [Block<'static>; 1] { [("", [x, 0.0, 0.0], [x + 10.0, 10.0, 10.0])] };
            let [kept, cut] = self.0.map(block);
            Ok(replay(&[
                ("Body 1", kept.as_slice()),
                (given[0].as_str().unwrap(), cut.as_slice()),
            ]))
        }
    }

    /// Cuts the left body, "Body 1", into itself and the right one, which `picked` can hold. The
    /// names the step gives, those of the left and the right body after it, and the replays.
    fn cut(
        bodies: Value,
        picked: &[&str],
        solids: [f64; 2],
    ) -> (Value, String, Option<String>, usize) {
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
        let mut check = Pieces(solids, 0);
        let feature = &model["features"][1];
        tell_apart(feature, 1, false, &mut ctx, &mut history, &[], &mut check);
        assert!(!ctx.unnamed_bodies);
        assert_eq!(name(&ctx, "alias"), name(&ctx, LEFT));
        if check.1 > 0 && name(&ctx, RIGHT).is_none() {
            // The replay shows it on the piece that keeps the name, and it has one of its own.
            let shown = solids == [50.0, -50.0];
            let why = if shown { NAMED_PIECE } else { NOT_SHOWN };
            assert_eq!(untold(&step(2), &ctx), why);
        }
        (
            history.features[1]["body_names"].clone(),
            name(&ctx, LEFT).unwrap(),
            name(&ctx, RIGHT),
            check.1,
        )
    }

    #[test]
    fn a_later_step_can_pick_a_piece_a_cut_left() {
        let (one, two) = ("Body 1".to_owned(), "Body 2".to_owned());
        let named = json!(["Body 2"]);
        let none = json!([]);
        assert_eq!(
            cut(none.clone(), &[RIGHT], [-50.0, 50.0]),
            (named.clone(), one.clone(), Some(two.clone()), 1)
        );
        // The replay keeps the name on the other piece.
        assert_eq!(
            cut(none.clone(), &[RIGHT], [50.0, -50.0]),
            (named, two, Some(one.clone()), 1)
        );
        // The new piece has a name in the source.
        let boss = json!([{"id": RIGHT, "name": "Boss"}]);
        assert_eq!(
            cut(boss.clone(), &[RIGHT], [-50.0, 50.0]),
            (json!(["Boss"]), one.clone(), Some("Boss".to_owned()), 1)
        );
        // It is not found, is on a piece that cannot take its name, or no step picks it.
        for (bodies, picked, solids, asked) in [
            (none.clone(), RIGHT, [-50.0, 30.0], 1),
            (none.clone(), RIGHT, [50.0, -30.0], 1),
            (boss, RIGHT, [50.0, -50.0], 1),
            (none, "another body", [-50.0, 50.0], 0),
        ] {
            let left = (Value::Null, one.clone(), None, asked);
            assert_eq!(cut(bodies, &[picked], solids), left);
        }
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
