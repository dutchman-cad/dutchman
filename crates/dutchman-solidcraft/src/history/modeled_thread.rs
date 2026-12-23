//! Modeled threads, cut with the groove the source itself stores.
//!
//! A designation names a thread, not the groove a program cut for it. Where the source keeps the
//! body as it stood right after the thread, the groove needs no table: its two flanks meet the
//! crest and the root cylinder in four helices, and the ends of the flanks show the section
//! between them. The groove is read from those alone. Anything else there (a run-out, a cross
//! hole through the thread, a rounded root) is refused with its reason, never approximated.
//!
//! SolidCraft cuts the groove with a coil of that section. The coil starts and ends outside the
//! thread, is cut to the thread's own length, and is then taken from the body, so a shoulder next
//! to the thread is left alone.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::TAU;

use dutchman_core::design_history::states::StateIndex;
use dutchman_core::{Report, Severity};
use serde_json::{json, Value};

use super::helpers::clean;
use super::sketch::{cross, dot, number, synthesized, unit, v3, V3};
use super::{describe, name, Context};

/// How far a stored helix, flank, or end may be from the groove read from it, in millimeters.
/// Fusion fits the ends of the flanks to a few millionths.
const FIT: f64 = 1e-4;
/// The most turns written. SolidCraft's time for the cut grows with each one.
const MOST_TURNS: f64 = 100.0;
/// Points compared along each piece of a flank's end.
const SAMPLES: usize = 16;
/// The most faces, edges, or helices of a stored state that are looked through.
const MOST_RECORDS: usize = 10_000;

/// What the thread's own record states, and the cylinder it selects as it was before the thread.
struct Stated {
    origin: V3,
    axis: V3,
    before: f64,
    major: f64,
    minor: f64,
    pitch: f64,
    left: bool,
    /// Whether the record says the thread is on the outside of its body.
    outside: Option<bool>,
}

/// A groove in the frame of the thread's axis. Heights are along the axis, in the half plane
/// through `x`.
#[derive(Debug, Clone, PartialEq)]
struct Groove {
    origin: V3,
    axis: V3,
    x: V3,
    /// The cylinder's radius before the thread, and the radii at the groove's mouth and floor.
    before: f64,
    mouth: f64,
    floor: f64,
    /// The lower and the upper flank at the mouth, and at the floor.
    at_mouth: [f64; 2],
    at_floor: [f64; 2],
    pitch: f64,
    left: bool,
    /// Where the thread starts and ends.
    from: f64,
    to: f64,
}

/// The features that cut the stored groove of the modeled thread `definition`, the last of them
/// returned and the ones before it in `ctx.extra`. `None` when the source stores no body right
/// after the thread; an error when it does and the groove can't be written exactly.
pub(super) fn map(
    feature: &Value,
    ctx: &mut Context,
    report: &mut Report,
) -> Option<Result<Value, String>> {
    let id = feature.get("id").and_then(Value::as_str)?;
    let thread = record(id, ctx)?;
    let records = ctx.states()?.after(id)?;
    Some(
        stored(thread, &records)
            .and_then(|(groove, holder)| {
                let body = body_name(&holder, records.bodies.len(), ctx)?;
                write(feature, &groove, &body, ctx)
            })
            .inspect(|_| {
                report.push_coded(
                    Severity::Info,
                    describe(feature),
                    "history/modeled-thread-cut",
                    "The modeled thread is cut with the groove the source stores; SolidCraft keeps it as a coil and a cut, so its size and class are not a thread's settings there",
                );
            }),
    )
}

/// The one design record of the thread `id`.
fn record<'a>(id: &str, ctx: &Context<'a>) -> Option<&'a Value> {
    let mut rows = ctx
        .design
        .get("features")?
        .as_array()?
        .iter()
        .filter(|row| row.get("id").and_then(Value::as_str) == Some(id));
    let row = rows.next()?;
    let operation = row.pointer("/definition/operation")?;
    if rows.next().is_some() || operation.get("kind")?.as_str()? != "thread" {
        return None;
    }
    operation.get("value")
}

/// The groove of `thread` in the state `records`, and the id of the body that holds it.
fn stored(
    thread: &Value,
    records: &cadmpeg_ir::document::Topology,
) -> Result<(Groove, String), String> {
    if records.faces.len() > MOST_RECORDS || records.edges.len() > MOST_RECORDS {
        return Err("the body it is cut into has too many faces to read".to_owned());
    }
    let stated = stated(thread)?;
    let state = serde_json::to_value(records)
        .map_err(|_| "the body stored after it could not be read".to_owned())?;
    let (groove, faces) = groove(&state, &stated)?;
    let mut holders = StateIndex::body_faces(records)
        .into_iter()
        .filter(|(_, held)| faces.iter().any(|face| held.contains(face)));
    match (holders.next(), holders.next()) {
        (Some((body, held)), None) if faces.is_subset(&held) => Ok((groove, body)),
        _ => Err("the body it is cut into is not certain".to_owned()),
    }
}

/// The name the history gave the body `id`, one of `count` the source has after the thread.
fn body_name(id: &str, count: usize, ctx: &Context) -> Result<String, String> {
    let known = ctx.named_bodies.iter().find(|(known, _)| known == id);
    match known {
        Some((_, name)) if !ctx.body_name_shared(id, name) => Some(name.clone()),
        Some(_) => None,
        // Under another id it can only be the one body there is on both sides.
        None if count == 1 => super::thread::single_live_body(ctx),
        None => None,
    }
    .ok_or_else(|| "the body it is cut into has no name of its own in this history".to_owned())
}

fn stated(thread: &Value) -> Result<Stated, String> {
    let literal = |key: &str| {
        thread
            .pointer(&format!("/spec/{key}"))
            .filter(|value| value.get("kind").and_then(Value::as_str) == Some("literal"))
            .and_then(|value| number(value.get("value")))
            .filter(|value| value.is_finite() && *value > 0.0)
            .ok_or_else(|| format!("its {} is not stated", key.replace('_', " ")))
    };
    if thread.pointer("/spec/length/kind").and_then(Value::as_str) != Some("full") {
        return Err("it does not run along its whole face, which is not supported yet".to_owned());
    }
    let left = match thread.pointer("/spec/hand").and_then(Value::as_str) {
        Some("right") => false,
        Some("left") => true,
        _ => return Err("its hand is not stated".to_owned()),
    };
    let unclear = "the cylinder it was cut into is not certain";
    let picks = thread
        .pointer("/face/picks/value")
        .and_then(Value::as_array)
        .map(Vec::as_slice);
    let Some([pick]) = picks else {
        return Err("it is cut into several faces or none, which is not supported yet".to_owned());
    };
    let surface = pick
        .pointer("/witness/surface")
        .filter(|surface| surface.get("kind").and_then(Value::as_str) == Some("cylinder"))
        .filter(|_| thread.pointer("/face/at/kind").and_then(Value::as_str) == Some("input"))
        .ok_or(unclear)?;
    Ok(Stated {
        origin: v3(surface.get("origin")).ok_or(unclear)?,
        axis: v3(surface.get("axis")).and_then(unit).ok_or(unclear)?,
        before: number(surface.get("radius"))
            .filter(|radius| *radius > 0.0)
            .ok_or(unclear)?,
        major: literal("major_diameter")?,
        minor: literal("minor_diameter")?,
        pitch: literal("pitch")?,
        left,
        outside: thread
            .pointer("/native_options/f3d:external/value/value")
            .and_then(Value::as_bool),
    })
}

/// A helix about the thread's axis that bounds a face of the state.
struct Helix<'a> {
    edge: &'a str,
    radius: f64,
    /// Its height in the half plane through the frame's `x`, up to whole turns.
    height: f64,
    from: f64,
    to: f64,
}

/// The thread's axis, and heights taken along a helix of its pitch.
struct Frame {
    origin: V3,
    axis: V3,
    x: V3,
    y: V3,
    /// The rise of one turn, negative for a left hand.
    lead: f64,
}

impl Frame {
    /// The radius and height of `at`, the height carried along the thread into the half plane
    /// through `x`. Certain only up to whole turns.
    fn section(&self, at: V3) -> (f64, f64) {
        let from = sub(at, self.origin);
        let (x, y) = (dot(from, self.x), dot(from, self.y));
        (
            x.hypot(y),
            dot(from, self.axis) - self.lead * y.atan2(x) / TAU,
        )
    }

    /// `height` moved by whole turns to within half a turn of `near`.
    fn nearest(&self, height: f64, near: f64) -> f64 {
        height - ((height - near) / self.lead).round() * self.lead
    }

    fn agree(&self, a: f64, b: f64) -> bool {
        (self.nearest(a, b) - b).abs() <= FIT
    }
}

/// The groove in `state` and the ids of the faces that make it.
fn groove(state: &Value, stated: &Stated) -> Result<(Groove, BTreeSet<String>), String> {
    let ctx = Context::new(state).with_geometry(state);
    let ctx = &ctx;
    let axis = stated.axis;
    // Any direction across the axis will do. This one is the same for every run.
    let x = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        .into_iter()
        .find(|at| dot(axis, *at).abs() < 0.9)
        .and_then(|at| unit(add(at, axis, -dot(at, axis))))
        .ok_or("its axis is malformed")?;
    let frame = Frame {
        origin: stated.origin,
        axis,
        x,
        y: cross(axis, x),
        lead: if stated.left {
            -stated.pitch
        } else {
            stated.pitch
        },
    };
    let helices = helices(ctx, &frame)?;
    let (outer, inner) = (stated.major / 2.0, stated.minor / 2.0);
    if outer - inner <= FIT {
        return Err("its major and minor diameters leave no depth".to_owned());
    }
    let on = |radius: f64| -> Vec<&Helix> {
        helices
            .iter()
            .filter(|helix| (helix.radius - radius).abs() <= FIT)
            .collect()
    };
    if helices.is_empty() {
        return Err("the body stored after it has no thread of its pitch and hand".to_owned());
    }
    if helices.len() != 4 || on(outer).len() != 2 || on(inner).len() != 2 {
        return Err(
            "its groove is interrupted, runs out, or has other sizes than its class states"
                .to_owned(),
        );
    }
    let first = helices.first().ok_or("its groove is not stored")?;
    let (from, to) = (first.from, first.to);
    if to - from <= FIT
        || helices
            .iter()
            .any(|helix| (helix.from - from).abs() > FIT || (helix.to - to).abs() > FIT)
    {
        return Err("its groove does not end square to its axis".to_owned());
    }

    // Each helix has a cylinder on one side and a flank on the other.
    let mut cylinders: Vec<&Value> = Vec::new();
    let mut flanks: Vec<(&Value, &Helix, &Helix)> = Vec::new();
    let mut touching: BTreeMap<&str, (&Value, Vec<&Helix>)> = BTreeMap::new();
    for face in ctx.arena("faces") {
        let edges = face_edges(ctx, face);
        for helix in helices.iter().filter(|helix| edges.contains(&helix.edge)) {
            let id = face
                .get("id")
                .and_then(Value::as_str)
                .ok_or("a face of it is malformed")?;
            touching
                .entry(id)
                .or_insert_with(|| (face, Vec::new()))
                .1
                .push(helix);
        }
    }
    let faces: BTreeSet<String> = touching.keys().map(|id| (*id).to_owned()).collect();
    let unclear = "the faces of its groove are not two flanks between two cylinders";
    for (face, sides) in touching.into_values() {
        let [a, b] = sides.as_slice() else {
            return Err(unclear.to_owned());
        };
        if (a.radius - b.radius).abs() <= FIT {
            if !is_cylinder(ctx, face, &frame, a.radius) {
                return Err(unclear.to_owned());
            }
            cylinders.push(face);
        } else {
            let (out, within) = if a.radius > b.radius { (a, b) } else { (b, a) };
            flanks.push((face, *out, *within));
        }
    }
    let [one, other] = flanks.as_slice() else {
        return Err(unclear.to_owned());
    };
    if cylinders.len() != 2 || one.1.edge == other.1.edge || one.2.edge == other.2.edge {
        return Err(unclear.to_owned());
    }

    // The cylinder the thread was cut into carries the crests: it was moved to the crest's
    // size, and the groove goes from there into the material.
    let outside = is_outside(&cylinders)?;
    if stated.outside.is_some_and(|stated| stated != outside) {
        return Err("its record and its shape disagree on the side its material is on".to_owned());
    }
    let (mouth, floor) = if outside {
        (outer, inner)
    } else {
        (inner, outer)
    };
    let mut sides = Vec::new();
    for &(face, out, within) in [one, other] {
        let rise = flank(ctx, face, &frame, out, within, (from, to))?;
        // Heights at the mouth and at the floor.
        sides.push(if outside {
            (out.height, out.height - rise)
        } else {
            (within.height, within.height + rise)
        });
    }
    // A thread's groove narrows toward its floor, so its lower flank rises on the way there.
    sides.sort_by(|a, b| (b.1 - b.0).total_cmp(&(a.1 - a.0)));
    let [(low, low_floor), (high, high_floor)] = sides.as_slice() else {
        return Err(unclear.to_owned());
    };
    let (up, down) = (low_floor - low, high_floor - high);
    if up <= FIT || down >= -FIT {
        return Err("its flanks do not narrow the groove toward its floor".to_owned());
    }
    let width = (high - low).rem_euclid(stated.pitch);
    let base = width + down - up;
    if width <= FIT || width >= stated.pitch - FIT || base <= FIT {
        return Err("its groove has no floor or no crest beside it".to_owned());
    }
    Ok((
        Groove {
            origin: stated.origin,
            axis,
            x,
            before: stated.before,
            mouth,
            floor,
            at_mouth: [*low, low + width],
            at_floor: [low + up, low + up + base],
            pitch: stated.pitch,
            left: stated.left,
            from,
            to,
        },
        faces,
    ))
}

/// Every edge of the state that is a helix of the thread's axis, pitch, and hand.
fn helices<'a>(ctx: &Context<'a>, frame: &Frame) -> Result<Vec<Helix<'a>>, String> {
    let mut laws = HashMap::new();
    for row in ctx.arena("procedural_curves") {
        let law = row.get("definition").unwrap_or(&Value::Null);
        if let (Some("helix"), Some(curve)) = (
            law.get("kind").and_then(Value::as_str),
            row.get("curve").and_then(Value::as_str),
        ) {
            laws.insert(curve, law);
        }
    }
    let mut found = Vec::new();
    for edge in ctx.arena("edges") {
        let law = edge
            .pointer("/carrier/curve")
            .and_then(Value::as_str)
            .and_then(|curve| laws.get(curve));
        let Some(law) = law else { continue };
        if let Some(helix) = helix(edge, law, frame) {
            found.push(helix);
        }
    }
    Ok(found)
}

fn helix<'a>(edge: &'a Value, law: &Value, frame: &Frame) -> Option<Helix<'a>> {
    let vector = |key: &str| v3(law.get(key));
    let (center, major, minor, pitch) = (
        vector("center")?,
        vector("major")?,
        vector("minor")?,
        vector("pitch")?,
    );
    let radius = dot(major, major).sqrt();
    let rise = dot(pitch, frame.axis);
    let from = sub(center, frame.origin);
    let along = dot(from, frame.axis);
    let across = add(from, frame.axis, -along);
    let turning = dot(cross(major, minor), frame.axis);
    let round = (dot(minor, minor).sqrt() - radius).abs() <= FIT
        && (turning.abs() - radius * radius).abs() <= FIT * radius
        && number(law.get("apex_factor")).unwrap_or(0.0) == 0.0;
    let own = dot(across, across).sqrt() <= FIT
        && dot(add(pitch, frame.axis, -rise), pitch).abs() <= FIT * FIT
        && (rise * turning.signum() - frame.lead).abs() <= 1e-6 * frame.lead.abs();
    if radius <= FIT || !round || !own {
        return None;
    }
    let range = edge.pointer("/carrier/param_range")?.as_array()?;
    let at = |i: usize| Some(along + rise * number(range.get(i))? / TAU);
    let (a, b) = (at(0)?, at(1)?);
    let (_, height) = frame.section(add(center, major, 1.0));
    [a, b, height]
        .iter()
        .all(|value| value.is_finite())
        .then_some(Helix {
            edge: edge.get("id")?.as_str()?,
            radius,
            height,
            from: a.min(b),
            to: a.max(b),
        })
}

/// The ids of the edges around `face`.
fn face_edges<'a>(ctx: &Context<'a>, face: &Value) -> Vec<&'a str> {
    super::cap::face_loops(face)
        .into_iter()
        .filter_map(|id| ctx.row("loops", id))
        .filter_map(|lp| lp.pointer("/boundary/coedges")?.as_array())
        .flatten()
        .filter_map(|coedge| ctx.row("coedges", coedge.as_str()?)?.get("edge")?.as_str())
        .collect()
}

/// The solved geometry of the surface under `face`.
fn surface<'a>(ctx: &Context<'a>, face: &Value) -> Option<&'a Value> {
    ctx.row("surfaces", face.get("surface")?.as_str()?)?
        .pointer("/geometry/value")
}

fn is_cylinder(ctx: &Context, face: &Value, frame: &Frame, radius: f64) -> bool {
    surface(ctx, face).is_some_and(|surface| {
        let (Some(origin), Some(axis)) = (
            v3(surface.get("origin")),
            v3(surface.get("axis")).and_then(unit),
        ) else {
            return false;
        };
        let from = sub(origin, frame.origin);
        let across = add(from, frame.axis, -dot(from, frame.axis));
        surface.get("kind").and_then(Value::as_str) == Some("cylinder")
            && number(surface.get("radius")).is_some_and(|own| (own - radius).abs() <= FIT)
            && dot(axis, frame.axis).abs() >= 1.0 - 1e-9
            && dot(across, across).sqrt() <= FIT
    })
}

/// Whether the thread is on the outside of its body, from the two cylinders beside its groove:
/// an outward normal points away from the axis there, and toward it in a hole.
fn is_outside(cylinders: &[&Value]) -> Result<bool, String> {
    let mut outside =
        cylinders
            .iter()
            .map(|face| match face.get("sense").and_then(Value::as_str) {
                Some("forward") => Some(true),
                Some("reversed") => Some(false),
                _ => None,
            });
    match (outside.next().flatten(), outside.next().flatten()) {
        (Some(one), Some(other)) if one == other => Ok(one),
        _ => Err("the side its material is on is not certain".to_owned()),
    }
}

/// How far the flank `face` rises from its inner helix to its outer one, in the half plane
/// through the frame's `x`. Its ends show its section: they have to be one straight line there.
fn flank(
    ctx: &Context,
    face: &Value,
    frame: &Frame,
    out: &Helix,
    within: &Helix,
    (from, to): (f64, f64),
) -> Result<f64, String> {
    let curved = "the ends of its flanks can't be read as straight thread flanks";
    let mut pieces = Vec::new();
    for id in face_edges(ctx, face) {
        if id == out.edge || id == within.edge {
            continue;
        }
        let edge = ctx.row("edges", id).ok_or(curved)?;
        let points = spline_points(ctx, edge).ok_or(curved)?;
        let height = |at: &V3| dot(sub(*at, frame.origin), frame.axis);
        let square = |end: f64| points.iter().all(|at| (height(at) - end).abs() <= FIT);
        let upper = square(to);
        if !upper && !square(from) {
            return Err("its groove does not end square to its axis".to_owned());
        }
        pieces.push((upper, points));
    }
    let mut rise: Option<f64> = None;
    let mut reached = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
    for (upper, points) in &pieces {
        let mut line: Vec<(f64, f64)> = Vec::with_capacity(points.len());
        for at in points {
            let (radius, height) = frame.section(*at);
            // The section is continuous along the piece.
            let height = line
                .last()
                .map_or(height, |(_, last)| frame.nearest(height, *last));
            line.push((radius, height));
            if let Some([least, most]) = reached.get_mut(usize::from(*upper)) {
                *least = least.min(radius);
                *most = most.max(radius);
            }
        }
        let (Some(start), Some(end)) = (line.first(), line.last()) else {
            return Err(curved.to_owned());
        };
        let run = end.0 - start.0;
        if run.abs() <= FIT {
            return Err(curved.to_owned());
        }
        let slope = (end.1 - start.1) / run;
        if line
            .iter()
            .any(|(radius, height)| (start.1 + slope * (radius - start.0) - height).abs() > FIT)
            || !frame.agree(start.1 + slope * (out.radius - start.0), out.height)
            || !frame.agree(start.1 + slope * (within.radius - start.0), within.height)
        {
            return Err(curved.to_owned());
        }
        let whole = slope * (out.radius - within.radius);
        if rise.is_some_and(|rise| (rise - whole).abs() > FIT * 10.0) {
            return Err(curved.to_owned());
        }
        rise = rise.or(Some(whole));
    }
    // Both ends go all the way from one helix to the other.
    let whole = reached.iter().all(|[least, most]| {
        (least - within.radius).abs() <= FIT && (most - out.radius).abs() <= FIT
    });
    let rise = rise.filter(|_| whole).ok_or(curved)?;
    // The helices state the two heights more exactly than the fitted ends do.
    Ok(out.height - frame.nearest(within.height, out.height - rise))
}

/// Points along the part of its spline that `edge` uses.
fn spline_points(ctx: &Context, edge: &Value) -> Option<Vec<V3>> {
    let curve = ctx.row("curves", edge.pointer("/carrier/curve")?.as_str()?)?;
    let spline = curve.pointer("/geometry/value")?;
    if spline.get("kind")?.as_str()? != "nurbs"
        || spline.pointer("/poles/kind")?.as_str()? != "polynomial"
        || spline.get("periodic").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    let degree = usize::try_from(spline.get("degree")?.as_u64()?)
        .ok()
        .filter(|degree| (1..=9).contains(degree))?;
    let list = |pointer: &str| {
        spline
            .pointer(pointer)?
            .as_array()
            .filter(|rows| rows.len() <= MOST_RECORDS)
    };
    let knots: Vec<f64> = list("/knots")?
        .iter()
        .map(|knot| number(Some(knot)))
        .collect::<Option<_>>()?;
    let poles: Vec<V3> = list("/poles/points")?
        .iter()
        .map(|pole| v3(Some(pole)))
        .collect::<Option<_>>()?;
    let ordered = knots.windows(2).all(|pair| match pair {
        [a, b] => a <= b,
        _ => false,
    });
    if poles.len() <= degree
        || Some(knots.len()) != poles.len().checked_add(degree)?.checked_add(1)
        || !ordered
    {
        return None;
    }
    let range = edge.pointer("/carrier/param_range")?.as_array()?;
    let (start, end) = (number(range.first())?, number(range.get(1))?);
    (0..=SAMPLES)
        .map(|i| {
            let at = start + (end - start) * i as f64 / SAMPLES as f64;
            spline_point(degree, &knots, &poles, at)
        })
        .collect()
}

/// The point of a spline at `at`, by de Boor's recurrence.
fn spline_point(degree: usize, knots: &[f64], poles: &[V3], at: f64) -> Option<V3> {
    let last = poles.len().checked_sub(1)?;
    let (low, high) = (*knots.get(degree)?, *knots.get(last.checked_add(1)?)?);
    let slack = 1e-9 * (high - low).abs().max(1.0);
    if !(at >= low - slack && at <= high + slack) {
        return None;
    }
    let at = at.clamp(low, high);
    let span = (degree..=last)
        .rev()
        .find(|i| knots.get(*i).is_some_and(|knot| *knot <= at))?;
    let first = span.checked_sub(degree)?;
    let mut points: Vec<V3> = poles.get(first..=span)?.to_vec();
    for round in 1..=degree {
        for i in (round..=degree).rev() {
            let low = *knots.get(first.checked_add(i)?)?;
            let high = *knots.get(span.checked_add(1)?.checked_add(i)?.checked_sub(round)?)?;
            let share = if high > low {
                (at - low) / (high - low)
            } else {
                0.0
            };
            let before = *points.get(i.checked_sub(1)?)?;
            let point = points.get_mut(i)?;
            *point = add(before.map(|v| v * (1.0 - share)), *point, share);
        }
    }
    points.last().copied()
}

/// Cuts `groove` into the body named `body`.
fn write(feature: &Value, groove: &Groove, body: &str, ctx: &mut Context) -> Result<Value, String> {
    if !crate::VersionGate::ModeledThreadCut.supported(ctx.target_version) {
        return Err(format!(
            "cutting its stored groove needs SolidCraft 0.60 or newer (target {})",
            ctx.target_version.minor()
        ));
    }
    let Groove {
        origin,
        axis,
        x,
        mouth,
        floor,
        at_mouth: [low, high],
        at_floor: [low_floor, high_floor],
        pitch,
        from,
        to,
        ..
    } = *groove;
    // The section goes on past the mouth, so the cut does not end on the crest itself. Half of
    // the crest's width stays between one turn and the next.
    let depth = (mouth - floor).abs();
    let (up, down) = ((low_floor - low) / depth, (high - high_floor) / depth);
    let crest = pitch - (high - low);
    let past = (crest / (2.0 * (up + down))).min(depth / 2.0);
    let open = if mouth > floor {
        mouth + past
    } else {
        mouth - past
    };
    if open <= FIT {
        return Err("its hole is too small to cut the groove from inside".to_owned());
    }
    let (low, high) = (low - up * past, high + down * past);
    // Whole turns down until the section is below the thread, then up until it is above it.
    let shift = ((from - high) / pitch).floor() * pitch;
    let turns = ((to - low - shift) / pitch).ceil().max(1.0);
    if !turns.is_finite() || turns > MOST_TURNS {
        return Err(format!(
            "it has more than {MOST_TURNS} turns, and SolidCraft would take too long to cut them each time the design rebuilds"
        ));
    }
    let title = name(feature).unwrap_or("Thread").to_owned();
    let tool = super::numbered_name(&format!("{title} groove"), |known| {
        ctx.body_name_taken(known)
    });

    let (resized, middle) = (mouth - groove.before, (from + to) / 2.0);
    let mut steps = Vec::new();
    if resized.abs() > 1e-9 {
        let outward = if mouth > floor { resized } else { -resized };
        let pick = add(add(origin, axis, middle), x, groove.before);
        steps.push(json!({
            "id": ctx.id(), "type": "offset_face", "suppressed": false,
            "name": format!("{title} size"), "faces": [pick.map(tidy)],
            "distance": format!("{} mm", clean(outward)), "body": body,
        }));
    }
    let corners = [
        [floor, low_floor + shift],
        [floor, high_floor + shift],
        [open, high + shift],
        [open, low + shift],
    ];
    let next = corners.iter().cycle().skip(1);
    let lines: Vec<Value> = corners
        .iter()
        .zip(next)
        .enumerate()
        .map(|(i, ([a, b], [c, d]))| {
            json!({"id": format!("side{i}"), "geometry": {"kind": "line",
                "start": {"u": a, "v": b}, "end": {"u": c, "v": d}}})
        })
        .collect();
    let section = ctx.id();
    let (sketch, _) = synthesized(
        section,
        &format!("{title} section"),
        (origin, x, axis),
        &lines,
    )?;
    steps.push(sketch);
    steps.push(json!({
        "id": ctx.id(), "type": "coil", "suppressed": false,
        "name": format!("{title} groove"), "sketch": section, "profiles": {"type": "all"},
        "base": origin, "axis": axis, "pitch": format!("{} mm", clean(pitch)),
        "turns": clean(turns), "clockwise": groove.left,
        "operation": "new_body", "body_names": [tool],
    }));
    let circle = ctx.id();
    let (sketch, _) = synthesized(
        circle,
        &format!("{title} end"),
        (
            add(origin, axis, from),
            cross(axis, x),
            cross(axis, cross(axis, x)),
        ),
        &[
            json!({"id": "end", "geometry": {"kind": "circle", "center": {"u": 0.0, "v": 0.0},
            "radius": mouth.max(floor) + past + depth}}),
        ],
    )?;
    steps.push(sketch);
    steps.push(json!({
        "id": ctx.id(), "type": "extrude", "suppressed": false,
        "name": format!("{title} length"), "sketch": circle, "profiles": {"type": "all"},
        "extent": {"direction": "positive", "distance": format!("{} mm", clean(to - from))},
        "operation": "intersect", "targets": [tool],
    }));
    ctx.extra.extend(steps);
    ctx.builds = true;
    // The whole rebuilt body is compared with the stored one before it stands for it.
    ctx.topological_replay_required = true;
    if let Some(id) = feature.get("id").and_then(Value::as_str) {
        ctx.cut_threads.insert(id.to_owned());
    }
    Ok(json!({
        "id": ctx.id(), "type": "combine", "suppressed": false, "name": title,
        "target": body, "tools": [tool], "operation": "cut", "keep_tools": false,
    }))
}

/// `value` without rotation round-off.
fn tidy(value: f64) -> f64 {
    if value.abs() < 1e-12 {
        0.0
    } else {
        value
    }
}

fn sub([a, b, c]: V3, [x, y, z]: V3) -> V3 {
    [a - x, b - y, c - z]
}

fn add([a, b, c]: V3, [x, y, z]: V3, by: f64) -> V3 {
    [a + x * by, b + y * by, c + z * by]
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    const OUTER: f64 = 5.0;
    const INNER: f64 = 4.0;
    const PITCH: f64 = 2.0;
    /// The flanks at the outer and at the inner cylinder, for a thread about Z from 3 to 11.
    const AT_OUTER: [f64; 2] = [0.5, 1.9];
    const AT_INNER: [f64; 2] = [0.8, 1.6];

    fn stated(outside: bool, left: bool) -> Stated {
        Stated {
            origin: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            before: if outside { 5.1 } else { 3.9 },
            major: OUTER * 2.0,
            minor: INNER * 2.0,
            pitch: PITCH,
            left,
            outside: Some(outside),
        }
    }

    fn vector([x, y, z]: V3) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    /// The faces of a thread's groove as a stored state holds them. `bend` bows the flanks.
    fn state(outside: bool, left: bool, bend: f64) -> Value {
        let lead = if left { -PITCH } else { PITCH };
        let (from, to) = (3.0, 11.0);
        // In a hole the groove is what the outside thread leaves: its flanks change sides.
        let inner = if outside { AT_INNER } else { [0.2, 2.1] };
        let point = |radius: f64, height: f64, z: f64| {
            let turn = TAU * (z - height) / lead;
            [radius * turn.cos(), radius * turn.sin(), z]
        };
        let mut edges = Vec::new();
        let mut curves = Vec::new();
        let mut laws = Vec::new();
        for (side, (outer, inner)) in AT_OUTER.into_iter().zip(inner).enumerate() {
            for (name, radius, height) in [("out", OUTER, outer), ("in", INNER, inner)] {
                let id = format!("{name}{side}");
                // Counted from a center of its own, as stored helices are.
                let center = height + 3.0 * PITCH;
                laws.push(
                    json!({"id": format!("law-{id}"), "curve": format!("c-{id}"),
                    "definition": {"kind": "helix", "center": vector([0.0, 0.0, center]),
                        "major": vector([radius, 0.0, 0.0]),
                        "minor": vector([0.0, if left { -radius } else { radius }, 0.0]),
                        "pitch": vector([0.0, 0.0, PITCH]), "apex_factor": 0.0,
                        "axis": vector([0.0, 0.0, 1.0])}}),
                );
                edges.push(json!({"id": id, "carrier": {"curve": format!("c-{id}"),
                    "param_range": [TAU * (from - center) / PITCH, TAU * (to - center) / PITCH]}}));
            }
            for (name, z) in [("low", from), ("high", to)] {
                let id = format!("{name}{side}");
                let poles: Vec<Value> = (0..=64)
                    .map(|i| {
                        let share = f64::from(i) / 64.0;
                        let height = inner
                            + (outer - inner) * share
                            + bend * (share * std::f64::consts::PI).sin();
                        vector(point(INNER + (OUTER - INNER) * share, height, z))
                    })
                    .collect();
                let knots: Vec<f64> = std::iter::once(0.0)
                    .chain((0..=64).map(f64::from))
                    .chain(std::iter::once(64.0))
                    .collect();
                curves.push(
                    json!({"id": format!("c-{id}"), "geometry": {"kind": "solved",
                    "value": {"kind": "nurbs", "degree": 1, "knots": knots, "periodic": false,
                        "poles": {"kind": "polynomial", "points": poles}}}}),
                );
                edges.push(json!({"id": id, "carrier": {"curve": format!("c-{id}"),
                    "param_range": [0.0, 64.0]}}));
            }
        }
        let cylinder = |id: &str, radius: f64| {
            json!({"id": id, "geometry": {"kind": "solved", "value": {"kind": "cylinder",
                "origin": vector([0.0; 3]), "axis": vector([0.0, 0.0, 1.0]),
                "ref_direction": vector([1.0, 0.0, 0.0]), "radius": radius}}})
        };
        let borders = [
            ("outer", vec!["out0", "out1"]),
            ("inner", vec!["in0", "in1"]),
            ("flank0", vec!["low0", "out0", "high0", "in0"]),
            ("flank1", vec!["low1", "out1", "high1", "in1"]),
        ];
        let mut coedges = Vec::new();
        let mut loops = Vec::new();
        let mut faces = Vec::new();
        for (face, around) in borders {
            let ids: Vec<String> = around.iter().map(|edge| format!("{face}-{edge}")).collect();
            for (id, edge) in ids.iter().zip(&around) {
                coedges.push(json!({"id": id, "edge": edge}));
            }
            loops.push(json!({"id": format!("l-{face}"), "boundary": {"coedges": ids}}));
            faces.push(json!({"id": face, "surface": format!("s-{face}"),
                "sense": if outside { "forward" } else { "reversed" },
                "loops": {"kind": "unspecified", "loops": [format!("l-{face}")]}}));
        }
        json!({"procedural_curves": laws, "edges": edges, "curves": curves, "coedges": coedges,
            "loops": loops, "faces": faces,
            "surfaces": [cylinder("s-outer", OUTER), cylinder("s-inner", INNER)]})
    }

    fn close(found: [f64; 2], wanted: [f64; 2]) -> bool {
        let shift = ((found[0] - wanted[0]) / PITCH).round() * PITCH;
        found
            .iter()
            .zip(wanted)
            .all(|(found, wanted)| (found - shift - wanted).abs() < 1e-9)
    }

    #[test]
    fn a_groove_is_read_from_its_stored_faces_for_either_hand() {
        for left in [false, true] {
            let (groove, faces) = groove(&state(true, left, 0.0), &stated(true, left)).unwrap();
            assert_eq!((groove.mouth, groove.floor), (OUTER, INNER));
            assert!(close(groove.at_mouth, AT_OUTER), "{groove:?}");
            assert!(close(groove.at_floor, AT_INNER), "{groove:?}");
            assert!((groove.from - 3.0).abs() < 1e-9 && (groove.to - 11.0).abs() < 1e-9);
            assert_eq!(groove.left, left);
            assert_eq!(faces.len(), 4);
        }
    }

    #[test]
    fn a_hole_keeps_its_groove_on_the_far_side_of_the_crest() {
        let (groove, _) = groove(&state(false, false, 0.0), &stated(false, false)).unwrap();
        assert_eq!((groove.mouth, groove.floor), (INNER, OUTER));
        assert!(close(groove.at_mouth, [0.2, 2.1]), "{groove:?}");
        assert!(close(groove.at_floor, AT_OUTER), "{groove:?}");
        // The mouth is the wide end.
        let width = groove.at_mouth[1] - groove.at_mouth[0];
        let base = groove.at_floor[1] - groove.at_floor[0];
        assert!(width > base && width < PITCH, "{groove:?}");
    }

    #[test]
    fn a_groove_that_is_not_exactly_a_straight_thread_is_refused() {
        let refused = |state: Value, stated: Stated| groove(&state, &stated).unwrap_err();
        let own = || stated(true, false);
        assert!(refused(state(true, false, 0.01), own()).contains("straight thread flanks"));
        // The other hand has the same sizes and the same volume.
        assert!(refused(state(true, true, 0.0), own()).contains("pitch and hand"));
        let mut other = own();
        other.pitch = PITCH * 1.01;
        assert!(refused(state(true, false, 0.0), other).contains("pitch and hand"));
        let mut other = own();
        other.minor += 0.01;
        assert!(refused(state(true, false, 0.0), other).contains("other sizes"));
        let mut other = own();
        other.outside = Some(false);
        assert!(refused(state(true, false, 0.0), other).contains("disagree"));

        let mut cut = state(true, false, 0.0);
        cut["edges"].as_array_mut().unwrap().remove(0);
        assert!(refused(cut, own()).contains("interrupted"));
        let mut slanted = state(true, false, 0.0);
        slanted["edges"][0]["carrier"]["param_range"][1] = json!(0.0);
        assert!(refused(slanted, own()).contains("square to its axis"));
        let mut unsure = state(true, false, 0.0);
        unsure["faces"][0]["sense"] = json!("reversed");
        assert!(refused(unsure, own()).contains("side its material is on"));
        let mut open = state(true, false, 0.0);
        open["surfaces"][1]["geometry"]["value"]["radius"] = json!(INNER + 0.01);
        assert!(refused(open, own()).contains("two flanks between two cylinders"));
    }

    fn cut(groove: &Groove, target: &str) -> (Result<Value, String>, Vec<Value>, bool) {
        let model = json!({});
        let mut ctx = Context::testing(&model);
        ctx.target_version = target.parse().unwrap();
        let out = write(
            &json!({"id": "thread", "name": "Thread 1"}),
            groove,
            "Bolt",
            &mut ctx,
        );
        let replay = ctx.topological_replay_required;
        assert_eq!(ctx.cut_threads.contains("thread"), out.is_ok());
        (out, ctx.extra, replay)
    }

    #[test]
    fn the_groove_is_cut_from_its_body_only_between_the_ends_of_the_thread() {
        let (groove, _) = groove(&state(true, false, 0.0), &stated(true, false)).unwrap();
        let (out, before, replay) = cut(&groove, "0.60.0");
        let out = out.unwrap();
        assert!(replay);
        let kinds: Vec<_> = before.iter().map(|step| step["type"].clone()).collect();
        assert_eq!(
            kinds,
            ["offset_face", "sketch", "coil", "sketch", "extrude"]
        );
        // The shaft shrinks to the crest's size.
        assert_eq!(before[0]["distance"], "-0.1 mm");
        assert_eq!(before[0]["body"], "Bolt");
        // The coil covers the whole thread and lies clear of it at both ends.
        let heights: Vec<f64> = before[1]["sketch"]["points"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|point| point["pos"][0].as_f64().unwrap() > 1.0)
            .map(|point| point["pos"][1].as_f64().unwrap())
            .collect();
        let turns: f64 = before[2]["turns"].as_str().unwrap().parse().unwrap();
        let (low, high) = heights
            .iter()
            .fold((f64::MAX, f64::MIN), |(low, high), at| {
                (low.min(*at), high.max(*at))
            });
        assert!(high <= 3.0 && low + turns * PITCH >= 11.0);
        // Two turns never run into each other.
        assert!(high - low < PITCH);
        assert_eq!(before[2]["operation"], "new_body");
        assert_eq!(before[2]["clockwise"], false);
        assert_eq!(before[4]["operation"], "intersect");
        assert_eq!(before[4]["extent"]["distance"], "8 mm");
        assert_eq!(before[4]["targets"], json!(["Thread 1 groove"]));
        assert_eq!(out["type"], "combine");
        assert_eq!(out["name"], "Thread 1");
        assert_eq!(out["target"], "Bolt");
        assert_eq!(out["tools"], json!(["Thread 1 groove"]));
        assert_eq!(out["operation"], "cut");
    }

    #[test]
    fn a_hole_grows_to_its_crest_and_a_left_hand_turns_clockwise() {
        let (groove, _) = groove(&state(false, true, 0.0), &stated(false, true)).unwrap();
        let (out, before, _) = cut(&groove, "0.60.0");
        out.unwrap();
        // The face of a hole points at its axis, so growing the hole moves it backward.
        assert_eq!(before[0]["distance"], "-0.1 mm");
        assert_eq!(before[2]["clockwise"], true);
    }

    #[test]
    fn a_long_thread_and_an_older_target_are_refused_before_anything_is_written() {
        let (mut groove, _) = groove(&state(true, false, 0.0), &stated(true, false)).unwrap();
        let (out, before, replay) = cut(&groove, "0.54.1");
        assert!(out.unwrap_err().contains("SolidCraft 0.60 or newer"));
        assert!(before.is_empty() && !replay);
        groove.to = groove.from + PITCH * (MOST_TURNS + 1.0);
        let (out, before, _) = cut(&groove, "0.60.0");
        assert!(out.unwrap_err().contains("more than 100 turns"));
        assert!(before.is_empty());
    }

    #[test]
    fn spline_points_follow_the_curve() {
        // A quadratic whose exact points are known: (t, t^2).
        let poles = [[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [1.0, 1.0, 0.0]];
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        for at in [0.0, 0.25, 0.7, 1.0] {
            let [x, y, _] = spline_point(2, &knots, &poles, at).unwrap();
            assert!((x - at).abs() < 1e-12 && (y - at * at).abs() < 1e-12);
        }
        assert!(spline_point(2, &knots, &poles, 1.1).is_none());
    }
}
