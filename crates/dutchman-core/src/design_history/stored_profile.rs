//! Which regions of its sketch an extrude or a full-turn revolve used, read from the bodies
//! stored right before and right after it, where the file itself does not say.
//!
//! Just past the profile plane, where the step runs to, material that a cut removed or a join
//! added lies over a picked region and nowhere else. Where the bodies say nothing about a region
//! there, an extrude that keeps its section is compared farther along too. A region is taken only
//! on that proof; a region the bodies say nothing about refuses the step instead.
//!
//! A full turn also passes through the sketch plane on the other side of its axis, so there
//! material can come from a region or from its mirror image.
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use serde_json::Value;

use super::json::{kind, literal, payload, rows, vector};
use super::parameters::Binder;
use super::pick::states_only;
use super::sketch::cells::{Cell, Cells};
use super::sketch::Sketches;
use super::states::StateIndex;
use super::stored_solid::{along, cross, dot, norm, sub, Edge, Solid, V};
use super::Plan;

/// How far past the profile plane the bodies are compared, in millimeters.
const PAST: f64 = 1e-3;
/// How far the compared points stay from every sketch curve. A taper moves a wall by less than
/// this over [`PAST`] unless it is nearly flat.
const CLEAR: f64 = 5e-3;
/// How far a stored edge may lie from the sketch curve it was made from.
const ON_CURVE: f64 = 1e-4;
/// A turn this close to a full one, in radians, is full.
const FULL: f64 = 1e-7;
/// Where between the profile and the end of an extrude the bodies are compared for a region they
/// say nothing about next to the profile plane.
const DEEPER: [f64; 5] = [0.1, 0.3, 0.5, 0.7, 0.9];
/// Tests of one point against one face that comparing an extrude next to its profile plane may
/// take.
const MAX_TESTS: usize = 40_000_000;
/// What any other comparison of a single step may take, where every face counts with each edge
/// around it: as many tests, for faces with up to seven edges.
const MAX_WORK: usize = 8 * MAX_TESTS;
/// The same for all steps of a design together, without what it takes to compare an extrude next
/// to its profile plane.
const DESIGN_WORK: usize = 13 * MAX_WORK;

const NONE_FITS: &str = "it picks a part of a sketch without saying which region, and no combination of the sketch's closed regions matches the body stored right after this step; this is not supported yet";

const MIRRORED: &str = "it picks a part of a sketch without saying which region, and regions on both sides of its axis can make the same shape; this is not supported yet";

const TOO_MUCH: &str = "it picks a part of a sketch without saying which region, and comparing the sketch with the stored bodies would take too much work; this is not supported yet";

/// Why the bodies farther along an extrude settle nothing about a region.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stop {
    /// They say nothing there either, or the extrude can't be compared there.
    Silent,
    /// The file doesn't say for certain which states stand around the step.
    Unproven,
    /// What the step changed there is not the region's shape.
    Shape,
    /// A body there is not read.
    Unread,
    Work,
}

impl Stop {
    fn why(self) -> Option<&'static str> {
        match self {
            Self::Silent => None,
            Self::Unproven => Some(
                "the file doesn't show for certain which bodies stood farther from the sketch right before and after this step",
            ),
            Self::Shape => Some(
                "what this step changed farther from the sketch doesn't follow the outline of a region",
            ),
            Self::Unread => Some("a body farther from the sketch could not be read"),
            Self::Work => Some("comparing the bodies farther from the sketch would take too much work"),
        }
    }
}

/// What all comparisons of a design may take together.
#[cfg(not(test))]
fn design_work() -> usize {
    DESIGN_WORK
}

/// The same, or less where a test asks for it.
#[cfg(test)]
fn design_work() -> usize {
    tests::DESIGN_LIMIT
        .with(std::cell::Cell::get)
        .unwrap_or(DESIGN_WORK)
}

/// How many choices of regions `open` ones leave, where at least one region was used and `none`
/// says that no other one is known to be.
fn choices(open: usize, none: bool) -> String {
    let count = u32::try_from(open)
        .ok()
        .filter(|open| *open < 20)
        .and_then(|open| 1_u64.checked_shl(open))
        .map(|count| count.saturating_sub(u64::from(none)));
    match count {
        None => "more than a million choices".to_owned(),
        Some(1) => "1 choice".to_owned(),
        Some(count) => format!("{count} choices"),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Change {
    Adds,
    Cuts,
    Intersects,
}

impl Change {
    /// Whether the step swept a point the bodies held `before` and `after` it, or did not.
    /// `None` when they do not tell.
    fn swept(self, before: Option<bool>, after: Option<bool>) -> Option<bool> {
        match (self, before, after) {
            (Self::Cuts, _, Some(true)) => Some(false),
            (Self::Cuts, Some(true), Some(false)) => Some(true),
            (Self::Adds, _, Some(false)) => Some(false),
            (Self::Adds, Some(false), Some(true)) => Some(true),
            (Self::Intersects, _, Some(true)) => Some(true),
            (Self::Intersects, Some(true), Some(false)) => Some(false),
            _ => None,
        }
    }
}

/// What an extrude or a revolve states that this proof reads.
struct Step<'a> {
    sketch: &'a str,
    picks: Vec<&'a Value>,
    change: Change,
    new_body: bool,
    /// Where the profile lies along the sketch normal.
    offset: f64,
    sweep: Sweep,
}

/// Where a step fills the space just past its profile.
enum Sweep {
    Straight(Reach),
    /// On both sides, away from the axis.
    Turn(Turn),
}

/// Where an extrude fills the space past its profile, on one side of it.
struct Reach {
    /// Along the sketch normal, or against it.
    forward: bool,
    /// How far it surely keeps the section of its profile. Nothing where that isn't certain.
    length: f64,
}

/// A full turn of the profile about an axis in the sketch plane.
struct Turn {
    /// A point on the axis.
    origin: V,
    /// The direction in the sketch plane across the axis.
    side: V,
}

impl Turn {
    /// The signed distance of a point of the sketch plane from the axis.
    fn out(&self, p: V) -> f64 {
        dot(sub(p, self.origin), self.side)
    }

    /// Where half a turn takes a point of the sketch plane.
    fn mirrored(&self, p: V) -> V {
        along(p, self.side, -2. * self.out(p))
    }
}

impl Step<'_> {
    /// Whether the step passes through the profile plane, so that no edge of it need lie there.
    fn through(&self) -> bool {
        matches!(self.sweep, Sweep::Turn(_))
    }

    fn turn(&self) -> Option<&Turn> {
        match &self.sweep {
            Sweep::Straight(_) => None,
            Sweep::Turn(turn) => Some(turn),
        }
    }

    /// The directions, along or against `normal`, in which the bodies are compared at `p`.
    fn ways(&self, normal: V, p: V) -> Vec<V> {
        let [ahead, behind] = match &self.sweep {
            Sweep::Straight(reach) => [reach.forward, !reach.forward],
            // At the axis, the space just past the sketch is not where the turn takes it.
            Sweep::Turn(turn) => [turn.out(p).abs() >= CLEAR; 2],
        };
        [(ahead, normal), (behind, normal.map(|x| -x))]
            .into_iter()
            .filter_map(|(filled, way)| filled.then_some(way))
            .collect()
    }
}

/// The one sketch whose unnamed parts a profile picks, and the picks. `None` for a selection
/// that says more than that, or something else.
pub(super) fn unnamed_parts(selection: &Value) -> Result<Option<(&str, Vec<&Value>)>, String> {
    if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input")
        || selection.get("native").is_some()
        || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
    {
        return Ok(None);
    }
    let mut named = BTreeSet::new();
    let mut picks = Vec::new();
    for pick in rows(selection.get("picks").unwrap_or(&Value::Null), "value") {
        let within = pick
            .pointer("/target/value/within")
            .filter(|_| pick.pointer("/target/kind").and_then(Value::as_str) == Some("native"))
            .filter(|within| kind(within) == Some("sketch"))
            .and_then(|within| payload(within).as_str());
        let plain = pick.as_object().is_some_and(|fields| {
            fields
                .keys()
                .all(|key| matches!(key.as_str(), "target" | "native" | "witness"))
        });
        match within {
            Some(sketch) if plain => named.insert(sketch),
            _ => return Ok(None),
        };
        picks.push(pick);
    }
    let mut named = named.into_iter();
    match (named.next(), named.next()) {
        (Some(sketch), None) => Ok(Some((sketch, picks))),
        (Some(_), Some(_)) => Err("its profile picks name parts of several sketches".to_owned()),
        (None, _) => Ok(None),
    }
}

/// Whether the sketch and the picks' own points settle the region without a stored body.
pub(super) fn settled(sketch: &str, picks: &[&Value], sketches: &Sketches<'_>) -> bool {
    let id = sketches.resolve(sketch).unwrap_or(sketch);
    sketches.has_one_region(sketch)
        || picks
            .iter()
            .all(|pick| sketches.native_region(id, pick.get("witness")).is_ok())
}

/// Whether a measured replay may choose the region of an extrude with these picks. A pick the
/// source records nothing of, by name or by point, is left as it is, and a measurement tells
/// apart the choices of one or two picks and no more.
pub(super) fn measurable(picks: &[&Value]) -> bool {
    picks.len() <= 2
        && picks.iter().all(|pick| {
            ["native", "witness"]
                .iter()
                .any(|key| pick.get(*key).is_some_and(|value| !value.is_null()))
        })
}

/// The regions of every extrude and revolve that picks unnamed parts of a sketch and whose stored
/// bodies say something about them, or why they fit no single choice.
pub(super) fn collect(
    plan: &Plan<'_>,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
    states: &StateIndex<'_>,
) -> BTreeMap<String, Result<Vec<Value>, String>> {
    let mut out = BTreeMap::new();
    let mut found = Vec::new();
    for id in &plan.order.members {
        let step = plan
            .features
            .get(id)
            .and_then(|feature| feature.pointer("/definition/operation"))
            .and_then(|operation| match kind(operation)? {
                "extrude" => read_extrude(payload(operation), sketches, binder),
                "revolve" => read_revolve(payload(operation), sketches, binder),
                _ => None,
            });
        if let Some(step) = step {
            found.push((id, step));
        }
    }
    // In the order the states build on each other, so that each is composed once.
    found.sort_by_cached_key(|(id, _)| states.step_visit(id));
    let mut left = design_work();
    for (id, step) in found {
        if let Some(regions) = prove(id, &step, sketches, states, &mut left).transpose() {
            out.insert(id.clone(), regions);
        }
    }
    // These reads are not the dimensions of the step that is projected next.
    let _ = binder.take();
    out
}

/// The sketch whose unnamed parts a step picks, and the picks, where the sketch and the picks do
/// not settle them.
fn open_picks<'a>(
    operation: &'a Value,
    sketches: &Sketches<'a>,
) -> Option<(&'a str, Vec<&'a Value>)> {
    let (sketch, picks) = unnamed_parts(operation.get("profile")?).ok()??;
    if settled(sketch, &picks, sketches) {
        return None;
    }
    Some((sketches.resolve(sketch)?, picks))
}

/// What a step that makes a solid does to the bodies, and whether it makes a body of its own.
fn change_of(operation: &Value) -> Option<(Change, bool)> {
    let output = operation.get("output")?;
    let boolean = output.get("boolean")?;
    if !states_only(output, &["body", "boolean"])
        || !states_only(boolean, &["kind", "op", "targets"])
        || output.pointer("/body/kind").and_then(Value::as_str) != Some("solid")
    {
        return None;
    }
    match (
        kind(boolean)?,
        boolean.pointer("/op/kind").and_then(Value::as_str),
    ) {
        ("new_body", None) => Some((Change::Adds, true)),
        ("apply", Some("join")) => Some((Change::Adds, false)),
        ("apply", Some("cut")) => Some((Change::Cuts, false)),
        ("apply", Some("intersect")) => Some((Change::Intersects, false)),
        _ => None,
    }
}

fn read_extrude<'a>(
    operation: &'a Value,
    sketches: &Sketches<'a>,
    binder: &Binder<'_>,
) -> Option<Step<'a>> {
    let (sketch, picks) = open_picks(operation, sketches)?;
    let keys = [
        "profile",
        "direction",
        "origin",
        "span",
        "draft",
        "output",
        "native_options",
        "source_settings",
    ];
    if !states_only(operation, &keys) {
        return None;
    }
    let (change, new_body) = change_of(operation)?;
    let [_, _, normal] = sketches.frame(sketch)?;
    let direction = operation.get("direction")?;
    let stated_forward = match kind(direction)? {
        "profile_normal" => match direction.get("reversed") {
            None => true,
            Some(reversed) => !literal(reversed)?.as_bool()?,
        },
        "along" => {
            let travel = direction.pointer("/direction/resolved").and_then(vector)?;
            let size = norm(travel);
            if !(size > 1e-9 && norm(cross(travel, normal)) <= 1e-6 * size) {
                return None;
            }
            dot(travel, normal) > 0.
        }
        _ => return None,
    };
    let offset = match operation.get("origin") {
        Some(origin) if kind(origin) == Some("profile_plane") => 0.,
        Some(origin) if kind(origin) == Some("offset") => {
            let offset = binder.number(payload(origin)).ok()?;
            if stated_forward {
                offset
            } else {
                -offset
            }
        }
        _ => return None,
    };
    let span = operation.get("span").filter(|span| {
        kind(span) == Some("between") && states_only(span, &["kind", "start", "end"])
    })?;
    let span = &*super::extent::settle_zero_side(span, binder);
    let (start, end) = (span.get("start")?, span.get("end")?);
    // The end away from the plane says which side the extrude runs to; two such ends say
    // nothing about where the material starts.
    let (far, against) = match (kind(start)?, kind(end)?) {
        ("at_origin", "at_origin") => return None,
        ("at_origin", _) => (end, false),
        (_, "at_origin") => (start, true),
        _ => return None,
    };
    let (backward, length) = if kind(far) == Some("amount") {
        let amount = binder.number(payload(far)).ok()?;
        if amount.abs() <= 10. * PAST {
            return None;
        }
        let kept = amount.is_finite() && untapered(operation, binder);
        (amount < 0., if kept { amount.abs() } else { 0. })
    } else {
        (false, 0.)
    };
    Some(Step {
        sketch,
        picks,
        change,
        new_body,
        offset,
        sweep: Sweep::Straight(Reach {
            forward: stated_forward ^ against ^ backward,
            length,
        }),
    })
}

/// Whether an extrude keeps the section of its profile all the way.
fn untapered(operation: &Value, binder: &Binder<'_>) -> bool {
    operation.get("draft").is_none()
        && super::ops::UNSETTLED_DRAFTS
            .iter()
            .filter_map(|key| operation.get("native_options")?.get(*key))
            .all(|option| {
                kind(option) == Some("angle")
                    && binder.angle(payload(option)).is_ok_and(|a| a == 0.)
            })
}

fn read_revolve<'a>(
    operation: &'a Value,
    sketches: &Sketches<'a>,
    binder: &Binder<'_>,
) -> Option<Step<'a>> {
    // The mapper reads such a profile by the source's own name for it.
    if super::ops::native_profile(operation.get("profile")?).is_some() {
        return None;
    }
    let (sketch, picks) = open_picks(operation, sketches)?;
    let keys = [
        "profile",
        "axis",
        "span",
        "output",
        "native_options",
        "source_settings",
    ];
    let empty = |value: Option<&Value>| {
        value.is_none_or(|value| {
            value.as_array().is_some_and(Vec::is_empty)
                || value.as_object().is_some_and(serde_json::Map::is_empty)
        })
    };
    let axis = operation.get("axis")?;
    if !states_only(operation, &keys)
        || !empty(operation.get("native_options"))
        // An axis changed after its position was read lies somewhere else.
        || !empty(axis.get("after"))
        || !turns_full(operation.get("span")?, binder)?
    {
        return None;
    }
    let (change, new_body) = change_of(operation)?;
    Some(Step {
        sketch,
        picks,
        change,
        new_body,
        offset: 0.,
        sweep: Sweep::Turn(turn_about(axis, sketch, sketches)?),
    })
}

/// A turn about `axis`. `None` when the axis is not resolved or leaves the sketch plane.
fn turn_about(axis: &Value, sketch: &str, sketches: &Sketches<'_>) -> Option<Turn> {
    let point = axis.pointer("/resolved/origin").and_then(vector)?;
    let direction = axis.pointer("/resolved/direction").and_then(vector)?;
    let [origin, _, normal] = sketches.frame(sketch)?;
    let size = norm(direction);
    if !(size.is_finite() && size > 1e-9)
        || dot(direction, normal).abs() > 1e-6 * size
        || dot(sub(point, origin), normal).abs() > ON_CURVE
    {
        return None;
    }
    Some(Turn {
        origin: point,
        side: cross(normal, direction.map(|x| x / size)),
    })
}

/// Whether a revolve turns all the way round from the sketch plane. The reader states no axis for
/// a part turn of a profile whose region is not named, so nothing says which way one runs.
fn turns_full(span: &Value, binder: &Binder<'_>) -> Option<bool> {
    if kind(span) != Some("between")
        || !states_only(span, &["kind", "start", "end"])
        || kind(span.get("start")?) != Some("at_origin")
    {
        return None;
    }
    let end = span.get("end").filter(|end| kind(end) == Some("amount"))?;
    let angle = binder.angle(payload(end)).ok()?;
    Some((angle.abs() - TAU).abs() <= FULL)
}

/// Whether any of the bodies holds the point just past `p`; `None` when that is not proved.
fn held(bodies: &[Solid], p: V, way: V) -> Option<bool> {
    let mut unread = false;
    for body in bodies {
        match body.holds(p, way, PAST) {
            Some(true) => return Some(true),
            Some(false) => {}
            None => unread = true,
        }
    }
    (!unread).then_some(false)
}

/// `Ok(None)` where the stored bodies give no answer at all. Comparing a revolve, and reading an
/// extrude farther along, takes from what the design has `left`.
fn prove(
    feature: &str,
    step: &Step<'_>,
    sketches: &Sketches<'_>,
    states: &StateIndex<'_>,
    left: &mut usize,
) -> Result<Option<Vec<Value>>, String> {
    let Some(ground) = Ground::read(feature, step, sketches, states) else {
        return Ok(None);
    };
    let spent = ground.work(step);
    if step.through() {
        if spent > MAX_WORK || spent > *left {
            return Err(TOO_MUCH.to_owned());
        }
        *left = left.saturating_sub(spent);
    }
    let Some(fits) = ground.edges_fit(step.turn()) else {
        return Ok(None);
    };
    if !fits {
        return Err(NONE_FITS.to_owned());
    }
    let mut picked = Vec::new();
    // The regions nothing at the profile plane tells about.
    let mut open: Vec<&Cell> = Vec::new();
    let mut unread = false;
    let mut mirrored = false;
    for cell in &ground.cells.cells {
        let points: Vec<(V, V)> = cell
            .samples(CLEAR)
            .into_iter()
            .map(|p| ground.place(p))
            .flat_map(|p| {
                let ways = step.ways(ground.normal, p);
                ways.into_iter().map(move |way| (p, way))
            })
            .collect();
        let mut unproved = points.is_empty();
        let mut shared = false;
        let mut answers = Vec::new();
        for (p, way) in points {
            let before = held(&ground.before, p, way);
            let after = held(&ground.after, p, way);
            let answer = step.change.swept(before, after);
            unproved |= answer.is_none() && (before.is_none() || after.is_none());
            // The region that reaches this point can also be the one across the axis.
            if answer == Some(true)
                && step
                    .turn()
                    .is_some_and(|turn| !ground.clear_of_regions(turn.mirrored(p)))
            {
                shared = true;
                continue;
            }
            answers.extend(answer);
        }
        let Some(first) = answers.first() else {
            if shared {
                mirrored = true;
                continue;
            }
            unread |= unproved;
            open.push(cell);
            continue;
        };
        // One part of a region used and another not: the step used something else.
        if answers.iter().any(|answer| answer != first) {
            return Err(NONE_FITS.to_owned());
        }
        if *first {
            picked.push(cell);
        }
    }
    // A body that is not read near a region leaves the number of fitting choices unknown.
    if unread {
        return Ok(None);
    }
    if mirrored {
        return Err(MIRRORED.to_owned());
    }
    // One step gets no more room for this than it has left after the profile plane.
    let given = MAX_WORK.saturating_sub(spent).min(*left);
    let mut room = given;
    let mut stopped = None;
    open.retain(|cell| match ground.deeper(step, cell, &mut room) {
        Ok(used) => {
            if used {
                picked.push(*cell);
            }
            false
        }
        Err(stop) => {
            stopped = stopped.or(stop.why());
            true
        }
    });
    *left = left.saturating_sub(given.saturating_sub(room));
    // Bodies that say nothing about any region a turn could have used prove nothing.
    if !open.is_empty() && picked.is_empty() && step.through() {
        return Ok(None);
    }
    if let Some(why) = stopped {
        let choices = choices(open.len(), picked.is_empty());
        return Err(format!(
            "it picks a part of a sketch without saying which region; {choices} of the sketch's closed regions fit what could be compared of the body stored right after this step, and {why}; this is not supported yet"
        ));
    }
    if picked.is_empty() {
        return Err(NONE_FITS.to_owned());
    }
    if !open.is_empty() {
        let choices = choices(open.len(), false);
        return Err(format!(
            "it picks a part of a sketch without saying which region, and {choices} of the sketch's closed regions fit the body stored right after this step; this is not supported yet"
        ));
    }
    if step.through() {
        match ground.ends_at(step, &picked) {
            Some(true) => {}
            Some(false) => return Err(NONE_FITS.to_owned()),
            None => return Ok(None),
        }
    }
    for pick in &step.picks {
        let Some(witness) = pick.get("witness").filter(|w| !w.is_null()) else {
            continue;
        };
        match sketches.native_point(step.sketch, witness) {
            Err(_) => return Ok(None),
            Ok(None) => {}
            Ok(Some([u, v])) => {
                if !picked
                    .iter()
                    .any(|cell| cell.contains((u, v)) == Some(true))
                {
                    return Err(NONE_FITS.to_owned());
                }
            }
        }
    }
    Ok(Some(picked.into_iter().map(|cell| cell.region()).collect()))
}

/// The bodies a step changed, and the plane its profile lies in.
struct Ground {
    cells: Cells,
    /// Whether the file itself says which states stand around the step.
    proven: bool,
    before: Vec<Solid>,
    after: Vec<Solid>,
    origin: V,
    axes: (V, V),
    normal: V,
}

impl Ground {
    /// `None` when a state, the sketch or its plane is not read, a body beside the step is only
    /// assumed, no body changed, or one that changed is placed away from its geometry.
    fn read(
        feature: &str,
        step: &Step<'_>,
        sketches: &Sketches<'_>,
        states: &StateIndex<'_>,
    ) -> Option<Self> {
        // A body the reader only assumed beside the step proves no region.
        if states.rests_on_assumed(feature) {
            return None;
        }
        // An extrude compared next to its profile plane alone asks no more than that. Every other
        // comparison also needs the file to say which states stand around the step.
        let proven = states.proves_change(feature);
        if step.through() && !proven {
            return None;
        }
        let [origin, u, normal] = sketches.frame(step.sketch)?;
        let straight = |a: V| (dot(a, a) - 1.).abs() <= 1e-7;
        if !straight(u) || !straight(normal) || dot(u, normal).abs() > 1e-7 {
            return None;
        }
        let cells = Cells::read(&sketches.solid_curves(step.sketch)?).ok()?;
        let (before, after) = states.around(feature)?;
        // An extrude that a replay can measure doesn't depend on states with placed bodies, and
        // no other one does while those states are only inferred.
        let placed = before
            .iter()
            .chain([&after])
            .any(|state| Solid::any_placed(state.records()));
        if placed && !step.through() && (measurable(&step.picks) || !proven) {
            return None;
        }
        let mut before = match before {
            Some(state) => Solid::read(state.records())?,
            None => BTreeMap::new(),
        };
        let mut after = Solid::read(after.records())?;
        if step.new_body {
            after.retain(|id, _| !before.contains_key(id));
            before.clear();
        } else {
            // A body that stays as it is says nothing about this step.
            let same: Vec<String> = before
                .iter()
                .filter(|(id, body)| after.get(*id) == Some(*body))
                .map(|(id, _)| id.clone())
                .collect();
            for id in same {
                before.remove(&id);
                after.remove(&id);
            }
        }
        if after.is_empty() && before.is_empty()
            || before.values().chain(after.values()).any(Solid::is_placed)
        {
            return None;
        }
        if !step.through() {
            let faces: usize = before
                .values()
                .chain(after.values())
                .map(|body| body.faces().count())
                .sum();
            // Six points of a region, and about 25 tries for each.
            if faces.checked_mul(cells.cells.len())?.checked_mul(6 * 25)? > MAX_TESTS {
                return None;
            }
        }
        Some(Self {
            cells,
            proven,
            before: before.into_values().collect(),
            after: after.into_values().collect(),
            origin: along(origin, normal, step.offset),
            axes: (u, cross(normal, u)),
            normal,
        })
    }

    /// What testing a point against every body in `bodies` takes: each face, and each edge
    /// around it.
    fn weight<'b>(bodies: impl Iterator<Item = &'b Solid>) -> usize {
        bodies.fold(0, |sum, body| {
            sum.saturating_add(body.faces().count())
                .saturating_add(body.edges().count())
        })
    }

    /// The most that comparing the step at its profile plane can take.
    fn work(&self, step: &Step<'_>) -> usize {
        let curves = self.cells.pieces();
        // Six points of each region, and about 25 tries for each on each side.
        let inside = self.cells.cells.len().saturating_mul(6);
        let tries = Self::weight(self.before.iter().chain(&self.after)).saturating_mul(25);
        let compared = if step.through() {
            // Every point can also be compared with every curve twice, to tell whether its mirror
            // image is clear of the regions. The points beyond the regions are three for each
            // curve.
            curves
                .saturating_mul(3)
                .saturating_add(inside)
                .saturating_mul(tries.saturating_add(curves.saturating_mul(4)))
                .saturating_mul(2)
        } else {
            inside.saturating_mul(tries)
        };
        // Each new edge in the profile plane is looked for among the old ones. Three points of it
        // are compared with the curves, once more across an axis, and with the bodies before.
        let old = self.before.iter().flat_map(Solid::edges).count();
        let mut new = 0_usize;
        let mut flat = 0_usize;
        for edge in self.after.iter().flat_map(Solid::edges) {
            new = new.saturating_add(1);
            if edge.in_plane(self.origin, self.normal) != Some(false) {
                flat = flat.saturating_add(1);
            }
        }
        let each = curves
            .saturating_mul(2)
            .saturating_add(Self::weight(self.before.iter()))
            .saturating_mul(3)
            .saturating_add(old);
        compared
            .saturating_add(new)
            .saturating_add(flat.saturating_mul(each))
    }

    /// A point of the sketch in the model.
    fn place(&self, p: (f64, f64)) -> V {
        along(along(self.origin, self.axes.0, p.0), self.axes.1, p.1)
    }

    /// A point of the model in the sketch.
    fn flat(&self, p: V) -> (f64, f64) {
        let d = sub(p, self.origin);
        (dot(d, self.axes.0), dot(d, self.axes.1))
    }

    /// Whether a point of the sketch plane surely lies in no region of the sketch.
    fn clear_of_regions(&self, p: V) -> bool {
        let flat = self.flat(p);
        !self.cells.on_a_curve(flat, CLEAR)
            && self
                .cells
                .cells
                .iter()
                .all(|cell| cell.contains(flat) == Some(false))
    }

    /// Whether the step swept a region that the bodies say nothing about next to the profile
    /// plane, read farther along an extrude that keeps its section, or what stops that. It takes
    /// from the `room` this step has left.
    fn deeper(&self, step: &Step<'_>, cell: &Cell, room: &mut usize) -> Result<bool, Stop> {
        let Sweep::Straight(reach) = &step.sweep else {
            return Err(Stop::Silent);
        };
        if reach.length <= 10. * PAST {
            return Err(Stop::Silent);
        }
        if !self.proven {
            return Err(Stop::Unproven);
        }
        let inside = cell.samples(CLEAR);
        let beyond = cell.beyond(2. * CLEAR);
        // About 25 tries for each point, and twice every curve to tell whether it is clear.
        let clear = self
            .cells
            .pieces()
            .saturating_mul(2)
            .saturating_mul(beyond.len());
        let cost = inside
            .len()
            .saturating_add(beyond.len())
            .saturating_mul(DEEPER.len())
            .saturating_mul(Self::weight(self.before.iter().chain(&self.after)))
            .saturating_mul(25)
            .saturating_add(clear);
        *room = room.checked_sub(cost).ok_or(Stop::Work)?;
        // Whether the step swept a point, and whether both states were read there.
        let swept = |p: V| {
            step.ways(self.normal, p).into_iter().flat_map(move |way| {
                DEEPER.map(|part| {
                    let at = along(p, way, reach.length * part);
                    let before = held(&self.before, at, way);
                    let after = held(&self.after, at, way);
                    let read = before.is_some() && after.is_some();
                    (step.change.swept(before, after), read)
                })
            })
        };
        let mut found: Option<bool> = None;
        let mut unread = false;
        for (answer, read) in inside.into_iter().flat_map(|p| swept(self.place(p))) {
            unread |= !read;
            let Some(answer) = answer else { continue };
            if found.is_some_and(|known| known != answer) {
                return Err(Stop::Shape);
            }
            found = Some(answer);
        }
        let used = found.ok_or(if unread { Stop::Unread } else { Stop::Silent })?;
        if used {
            // Material the step changed right outside the region as well is another shape, and a
            // body not read there can hide it.
            let outside = beyond
                .into_iter()
                .map(|p| self.place(p))
                .filter(|p| self.clear_of_regions(*p));
            for (answer, read) in outside.flat_map(swept) {
                match answer {
                    Some(true) => return Err(Stop::Shape),
                    None if !read => return Err(Stop::Unread),
                    _ => {}
                }
            }
        }
        Ok(used)
    }

    /// Whether what the step swept ends at the outline of the `picked` regions, wherever no region
    /// lies beyond it. A step through the profile plane leaves no edge there that shows it. `None`
    /// when that is not known.
    fn ends_at(&self, step: &Step<'_>, picked: &[&Cell]) -> Option<bool> {
        for p in picked.iter().flat_map(|cell| cell.beyond(2. * CLEAR)) {
            let p = self.place(p);
            let free = self.clear_of_regions(p)
                && step
                    .turn()
                    .is_none_or(|turn| self.clear_of_regions(turn.mirrored(p)));
            if !free {
                continue;
            }
            for way in step.ways(self.normal, p) {
                let before = held(&self.before, p, way);
                let after = held(&self.after, p, way);
                match step.change.swept(before, after) {
                    Some(true) => return Some(false),
                    None if before.is_none() || after.is_none() => return None,
                    _ => {}
                }
            }
        }
        Some(true)
    }

    /// Whether every edge the step made in the profile plane runs along a sketch curve, along its
    /// mirror image across the axis of a turn, or where the body before already had a face. An
    /// edge anywhere else bounds a shape the sketch does not hold. `None` when that is not known.
    fn edges_fit(&self, turn: Option<&Turn>) -> Option<bool> {
        let old: Vec<&Edge> = self.before.iter().flat_map(Solid::edges).collect();
        for edge in self.after.iter().flat_map(Solid::edges) {
            match edge.in_plane(self.origin, self.normal) {
                Some(false) => continue,
                _ if old.contains(&edge) => continue,
                None => return None,
                Some(true) => {}
            }
            for part in [0.13, 0.5, 0.81] {
                let p = edge.at(part)?;
                if self.cells.on_a_curve(self.flat(p), ON_CURVE)
                    || turn.is_some_and(|turn| {
                        self.cells.on_a_curve(self.flat(turn.mirrored(p)), ON_CURVE)
                    })
                {
                    continue;
                }
                let mut unread = false;
                let mut on_old = false;
                for body in &self.before {
                    match body.on_a_face(p, ON_CURVE) {
                        Some(found) => on_old |= found,
                        None => unread = true,
                    }
                }
                if !on_old {
                    return if unread { None } else { Some(false) };
                }
            }
        }
        Some(true)
    }
}

#[cfg(test)]
#[path = "stored_profile/tests.rs"]
pub(super) mod tests;
