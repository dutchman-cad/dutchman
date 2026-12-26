//! Which regions of its sketch an extrude used, read from the bodies stored right before and
//! right after it, where the file itself does not say.
//!
//! Just past the profile plane, on the side the extrude runs to, material that a cut removed or
//! a join added lies over a picked region and nowhere else. A region is taken only on that
//! proof; a region the bodies say nothing about refuses the step instead.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::json::{kind, literal, payload, rows, vector};
use super::parameters::Binder;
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
/// Tests of one point against one face that a single step may take.
const MAX_TESTS: usize = 40_000_000;

const NONE_FITS: &str = "it picks a part of a sketch without saying which region, and no combination of the sketch's closed regions matches the body stored right after this step; this is not supported yet";

#[derive(Clone, Copy, PartialEq)]
enum Change {
    Adds,
    Cuts,
    Intersects,
}

/// What an extrude states that this proof reads.
struct Step<'a> {
    sketch: &'a str,
    picks: Vec<&'a Value>,
    /// The profile is a whole sketch whose curves say which regions that takes. Only bodies that
    /// show fewer of its separate regions speak against it.
    settled: bool,
    change: Change,
    new_body: bool,
    /// Where the profile lies along the sketch normal, and which way the extrude runs from it.
    offset: f64,
    forward: bool,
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

/// The sketch of several regions that a profile picks whole and says nothing more about, and
/// whether its curves alone say which regions that takes. A program that fills one side of a line
/// drawn between two sides of an outline, or one of two separate outlines, can store the same pick
/// as one that fills both.
fn bare_whole<'a>(selection: &'a Value, sketches: &Sketches<'_>) -> Option<(&'a str, bool)> {
    if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input")
        || selection.get("native").is_some()
        || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
    {
        return None;
    }
    let bare = selection
        .pointer("/picks/value/0")
        .and_then(Value::as_object)
        .is_some_and(|pick| pick.len() == 1);
    let sketch = picks_whole(selection).filter(|_| bare)?;
    let id = sketches.resolve(sketch)?;
    (!sketches.has_one_region(id))
        .then(|| (sketch, sketches.profile_selection(selection, id).is_ok()))
}

/// Whether a profile picks one whole sketch by name.
pub(super) fn picks_whole(selection: &Value) -> Option<&str> {
    let [pick] = selection.pointer("/picks/value")?.as_array()?.as_slice() else {
        return None;
    };
    pick.get("target")
        .filter(|target| kind(target) == Some("sketch"))
        .and_then(|target| payload(target).as_str())
}

/// Whether the sketch and the picks' own points settle the region without a stored body.
pub(super) fn settled(sketch: &str, picks: &[&Value], sketches: &Sketches<'_>) -> bool {
    let id = sketches.resolve(sketch).unwrap_or(sketch);
    sketches.has_one_region(sketch)
        || picks
            .iter()
            .all(|pick| sketches.native_region(id, pick.get("witness")).is_ok())
}

/// The regions of every extrude that picks unnamed parts of a sketch, or a whole one of several
/// regions, and whose stored bodies say something about them, or why they fit no single choice.
/// Left out is a whole sketch whose curves settle it, unless the bodies show a part of it. Only
/// SolidWorks stores that; elsewhere the writer measures which outlines such a step takes.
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
            .filter(|operation| kind(operation) == Some("extrude"))
            .and_then(|operation| read(payload(operation), sketches, binder))
            .filter(|step| !step.settled || id.starts_with("sldprt:"));
        if let Some(step) = step {
            found.push((id, step));
        }
    }
    // In the order the states build on each other, so that each is composed once.
    found.sort_by_cached_key(|(id, _)| states.step_visit(id));
    for (id, step) in found {
        match prove(id, &step, sketches, states).transpose() {
            Some(Err(_)) if step.settled => {}
            Some(regions) => {
                out.insert(id.clone(), regions);
            }
            None => {}
        }
    }
    // These reads are not the dimensions of the step that is projected next.
    let _ = binder.take();
    out
}

fn read<'a>(
    operation: &'a Value,
    sketches: &Sketches<'a>,
    binder: &Binder<'_>,
) -> Option<Step<'a>> {
    let profile = operation.get("profile")?;
    let (sketch, picks, settled) = match unnamed_parts(profile).ok()? {
        Some((sketch, picks)) if !settled(sketch, &picks, sketches) => (sketch, picks, false),
        Some(_) => return None,
        None => {
            let (sketch, settled) = bare_whole(profile, sketches)?;
            (sketch, Vec::new(), settled)
        }
    };
    let sketch = sketches.resolve(sketch)?;
    let known = |value: &Value, keys: &[&str]| {
        value
            .as_object()
            .is_some_and(|fields| fields.keys().all(|key| keys.contains(&key.as_str())))
    };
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
    let output = operation.get("output")?;
    let boolean = output.get("boolean")?;
    if !known(operation, &keys)
        || !known(output, &["body", "boolean"])
        || !known(boolean, &["kind", "op", "targets"])
        || output.pointer("/body/kind").and_then(Value::as_str) != Some("solid")
    {
        return None;
    }
    let (change, new_body) = match (
        kind(boolean)?,
        boolean.pointer("/op/kind").and_then(Value::as_str),
    ) {
        ("new_body", None) => (Change::Adds, true),
        ("apply", Some("join")) => (Change::Adds, false),
        ("apply", Some("cut")) => (Change::Cuts, false),
        ("apply", Some("intersect")) => (Change::Intersects, false),
        _ => return None,
    };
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
    let span = operation
        .get("span")
        .filter(|span| kind(span) == Some("between") && known(span, &["kind", "start", "end"]))?;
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
    let backward = if kind(far) == Some("amount") {
        let amount = binder.number(payload(far)).ok()?;
        if amount.abs() <= 10. * PAST {
            return None;
        }
        amount < 0.
    } else {
        false
    };
    Some(Step {
        sketch,
        picks,
        settled,
        change,
        new_body,
        offset,
        forward: stated_forward ^ against ^ backward,
    })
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

/// `Ok(None)` where the stored bodies give no answer at all.
fn prove(
    feature: &str,
    step: &Step<'_>,
    sketches: &Sketches<'_>,
    states: &StateIndex<'_>,
) -> Result<Option<Vec<Value>>, String> {
    let Some(ground) = Ground::read(feature, step, sketches, states) else {
        return Ok(None);
    };
    // One outline inside another is a hole of it, which the curves already say.
    if step.settled && ground.cells.cells.iter().any(Cell::has_holes) {
        return Ok(None);
    }
    let Some(fits) = ground.edges_fit() else {
        return Ok(None);
    };
    if !fits {
        return Err(NONE_FITS.to_owned());
    }
    let mut picked = Vec::new();
    let mut open = 0_u32;
    let mut unread = false;
    for cell in &ground.cells.cells {
        let samples = cell.samples(CLEAR);
        let mut unproved = samples.is_empty();
        let mut answers = Vec::new();
        for p in samples {
            let p = ground.place(p);
            let before = held(&ground.before, p, ground.way);
            let after = held(&ground.after, p, ground.way);
            let answer = match (step.change, before, after) {
                (Change::Cuts, _, Some(true)) => Some(false),
                (Change::Cuts, Some(true), Some(false)) => Some(true),
                (Change::Adds, _, Some(false)) => Some(false),
                (Change::Adds, Some(false), Some(true)) => Some(true),
                (Change::Intersects, _, Some(true)) => Some(true),
                (Change::Intersects, Some(true), Some(false)) => Some(false),
                _ => None,
            };
            unproved |= answer.is_none() && (before.is_none() || after.is_none());
            answers.extend(answer);
        }
        let Some(first) = answers.first() else {
            unread |= unproved;
            open = open.saturating_add(1);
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
    if picked.is_empty() {
        return Err(NONE_FITS.to_owned());
    }
    if open > 0 {
        let choices = 1_u64
            .checked_shl(open)
            .filter(|_| open < 20)
            .map_or_else(|| "more than a million".to_owned(), |n| n.to_string());
        return Err(format!(
            "it picks a part of a sketch without saying which region, and {choices} choices of the sketch's closed regions fit the body stored right after this step; this is not supported yet"
        ));
    }
    if step.settled && picked.len() == ground.cells.cells.len() {
        return Ok(None);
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
    before: Vec<Solid>,
    after: Vec<Solid>,
    origin: V,
    axes: (V, V),
    way: V,
}

impl Ground {
    /// `None` when a state, the sketch or its plane is not read, or no body changed.
    fn read(
        feature: &str,
        step: &Step<'_>,
        sketches: &Sketches<'_>,
        states: &StateIndex<'_>,
    ) -> Option<Self> {
        let [origin, u, normal] = sketches.frame(step.sketch)?;
        let straight = |a: V| (dot(a, a) - 1.).abs() <= 1e-7;
        if !straight(u) || !straight(normal) || dot(u, normal).abs() > 1e-7 {
            return None;
        }
        let cells = Cells::read(&sketches.solid_curves(step.sketch)?).ok()?;
        let (before, after) = states.around(feature)?;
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
        if after.is_empty() && before.is_empty() {
            return None;
        }
        let faces: usize = before
            .values()
            .chain(after.values())
            .map(|body| body.faces().count())
            .sum();
        // Six points of a region, and about as many tries for each.
        if faces.checked_mul(cells.cells.len())?.checked_mul(6 * 25)? > MAX_TESTS {
            return None;
        }
        Some(Self {
            cells,
            before: before.into_values().collect(),
            after: after.into_values().collect(),
            origin: along(origin, normal, step.offset),
            axes: (u, cross(normal, u)),
            way: normal.map(|x| if step.forward { x } else { -x }),
        })
    }

    /// A point of the sketch in the model.
    fn place(&self, p: (f64, f64)) -> V {
        along(along(self.origin, self.axes.0, p.0), self.axes.1, p.1)
    }

    /// Whether every edge the step made in the profile plane runs along a sketch curve or
    /// where the body before already had a face. An edge anywhere else bounds a shape the
    /// sketch does not hold. `None` when that is not known.
    fn edges_fit(&self) -> Option<bool> {
        let old: Vec<&Edge> = self.before.iter().flat_map(Solid::edges).collect();
        for edge in self.after.iter().flat_map(Solid::edges) {
            match edge.in_plane(self.origin, self.way) {
                Some(false) => continue,
                _ if old.contains(&edge) => continue,
                None => return None,
                Some(true) => {}
            }
            for part in [0.13, 0.5, 0.81] {
                let p = edge.at(part)?;
                let d = sub(p, self.origin);
                let flat = (dot(d, self.axes.0), dot(d, self.axes.1));
                if self.cells.on_a_curve(flat, ON_CURVE) {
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
