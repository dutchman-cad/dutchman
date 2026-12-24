//! A through hole whose far end is treated, and a hole with a tapered bore.
//!
//! The hole step that Dutchman writes drills one straight bore with a form at its entry. So the
//! far end is a cut of its own from the face where the bore leaves the part, and a tapered bore
//! is a drafted cut from the plane where the hole states its diameter. A drafted cut has a flat
//! end, so a tapered bore with a drill point is a full turn of its section about the hole axis.
//!
//! These cuts have fixed places, so each needs the exit face proven: as the far cap of the only
//! body before the hole, or as the wide end of the stored wall that the treatment left.

use std::f64::consts::{FRAC_PI_2, PI};

use dutchman_core::{Report, Severity};
use serde_json::{json, Map, Value};

use super::hole::{self, add, sub, StoredBody};
use super::hole_sides::vector;
use super::sketch::{cross, dot, number, synthesized, unit, V3};
use super::{describe, extrude, name, Context};
use crate::tolerances::FACE_POSITION_MM as NEAR;

/// Marks the last step of a hole written here: a later pattern repeats every step of the hole,
/// whatever their types. Removed when the step is added to the history.
pub(super) const PARTS: &str = "_hole_parts";

/// The most separate cuts that one source hole may need.
const CUTS: usize = 64;

const NEWER: &str = "a tapered hole, or a hole with an exit treatment, needs SolidCraft 0.69 or newer; choose a newer target to keep this feature editable";
const BLIND: &str = "a blind hole with an exit treatment is not supported yet: it does not leave the part, so it has no exit face to treat";
const ENDS: &str =
    "an exit treatment on a hole that does not run through all is not supported yet: the file does not settle where the bore leaves the part";
const POINTED: &str = "a tapered hole, or a hole with an exit treatment, that ends at the first encountered face with a drill point is not supported yet: the file does not settle whether the point or the full width reaches that face";
const STEEP: &str = "a hole taper of 90 degrees or more leaves no bore; not supported yet";
const RECESS: &str = "a tapered hole with a counterbore or countersink is not supported yet: the file does not settle where along the bore its diameter is measured";
const AWAY: &str = "a tapered hole, or a hole with an exit treatment, that points away from the material is not supported yet";
const PLACES: &str = "its hole positions are not resolved";
const EXIT_SIZE: &str = "the size of its exit treatment is not resolved";
const NO_EXIT: &str = "the flat face where its bore leaves the part is not proven, so its exit treatment or taper has no known place; not supported yet without that proof";
const TARGET: &str = "a tapered hole, or a hole with an exit treatment, that does not state its target needs the only body before it; not supported yet for this part";
const CLOSES: &str = "its tapered bore narrows to nothing before its end; not supported yet";

/// Whether the hole states a treated exit or a taper.
pub(super) fn applies(definition: &Value) -> bool {
    [
        definition.pointer("/shape/exit_kind"),
        definition.get("taper_angle"),
    ]
    .iter()
    .any(|stated| stated.is_some_and(|value| !value.is_null()))
}

/// The names of the other steps of a source hole, among the steps written before its last one.
pub(super) fn parts<'a>(written: impl Iterator<Item = &'a Value>) -> Vec<String> {
    written
        .filter(|step| step.get("type").and_then(Value::as_str) != Some("sketch"))
        .filter_map(|step| step.get("name")?.as_str().map(str::to_owned))
        .collect()
}

/// Whether a step written for a hole is a cut of this module. A proof of the hole's entry holds
/// for it too, but only a hole step has the fields that such a proof settles.
pub(super) fn is_cut(step: &Map<String, Value>) -> bool {
    step.get("type").and_then(Value::as_str) != Some("hole")
}

/// Maps a hole that [`applies`]. The last step is returned and keeps the source name; the steps
/// before it go to `ctx.extra`, which is written first.
pub(super) fn map(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    report: &mut Report,
) -> Result<Value, String> {
    let taper = taper(definition)?;
    let exit = definition
        .pointer("/shape/exit_kind")
        .filter(|exit| !exit.is_null())
        .map(Exit::read)
        .transpose()?;
    let ends = definition.pointer("/extent/kind").and_then(Value::as_str);
    if exit.is_some() {
        match ends {
            // An end that is not resolved keeps the reason that a plain hole gives.
            Some("through_all" | "to_first" | "unresolved") | None => {}
            Some("blind") => return Err(BLIND.to_owned()),
            Some(_) => return Err(ENDS.to_owned()),
        }
    }
    if taper.is_some() {
        untapered_form(definition)?;
    }
    let changed = taper.is_some() || exit.is_some();
    if changed && !crate::VersionGate::HoleEnds.supported(ctx.target_version) {
        return Err(NEWER.to_owned());
    }
    let definition = hole::datum_start(definition, ctx)?;
    // The first face is the exit face once its place is proven below. Until then the bore is
    // mapped as one through all, which needs no depth.
    let to_first = changed && ends == Some("to_first");
    if to_first && drill_point(&definition)?.is_some() {
        return Err(POINTED.to_owned());
    }
    let proofs = ctx.blends.len();
    let written = ctx.extra.len();
    let mut straight = straight(&definition, taper.is_some());
    if let Some(fields) = straight.as_object_mut().filter(|_| to_first) {
        fields.insert("extent".to_owned(), json!({"kind": "through_all"}));
    }
    if !changed {
        return hole::map(feature, &straight, ctx, report);
    }
    // Its notes count only if the whole hole is written.
    let mut bore_report = Report::default();
    let mut bore = hole::map(feature, &straight, ctx, &mut bore_report)?;
    if bore.pointer("/points/flip").and_then(Value::as_bool) == Some(true) {
        return Err(AWAY.to_owned());
    }
    let position = vector(bore.get("position")).ok_or(PLACES)?;
    let direction = vector(bore.get("direction")).ok_or(PLACES)?;
    let shape = definition.get("shape").unwrap_or(&Value::Null);
    let diameter =
        number(shape.get("diameter")).ok_or("its positive bore diameter is not given")?;
    let hole = Hole {
        places: hole::places(bore.get("points"), position, &definition, ctx).ok_or(PLACES)?,
        direction,
        radius: diameter / 2.0,
        slope: taper.map_or(0.0, f64::tan),
    };
    let unstated = ["infer_target_body", "infer_target_face"]
        .iter()
        .any(|key| definition.get(*key).and_then(Value::as_bool) == Some(true));
    if unstated && hole::only_body_span(feature, direction, ctx).is_none() {
        return Err(TARGET.to_owned());
    }
    // Inside one body with two flat ends the first face is the far end. Elsewhere the wall of
    // the treatment can belong to a later stretch of the bore.
    if to_first
        && exit.is_some()
        && !hole::only_body_span(feature, direction, ctx).is_some_and(|span| span.square)
    {
        return Err(ENDS.to_owned());
    }
    let through = to_first || ends == Some("through_all");
    let lengths = if through {
        exits(feature, &hole, exit.as_ref(), ctx)?
    } else {
        let length = match ends {
            Some("blind") => number(definition.pointer("/extent/length")),
            _ => vector(bore.get("to")).map(|end| dot(sub(end, position), direction)),
        };
        let length = length
            .filter(|length| *length > NEAR)
            .ok_or("its depth is not given")?;
        vec![length; hole.places.len()]
    };

    let label = name(feature).unwrap_or("Hole").to_owned();
    let targets = bore.get("participants").cloned();
    let mut cuts: Vec<Cut> = Vec::new();
    let mut notes = Vec::new();
    if let Some(taper) = taper {
        if ctx.blends.len() > proofs && on_axis(&definition) {
            return Err("a tapered hole placed on an axis needs an entry face that an earlier extrusion proves; not supported yet here".to_owned());
        }
        // The straight bore only settled where the hole is. The cuts take its place.
        ctx.extra.truncate(written);
        let point = (!through).then(|| drill_point(&definition)).transpose()?;
        cuts.extend(match point.flatten() {
            Some(point) => pointed(&hole, &lengths, point, &label, ctx)?,
            None => tapered(&hole, taper, &lengths, &label, ctx)?,
        });
        // The size is read as the one at the entry; only a finished check shows that it is.
        ctx.native_loft_replay_required = true;
        notes.push((
            Severity::Info,
            "its tapered bore is written as a cut with a fixed place and depth, not as a hole step"
                .to_owned(),
        ));
        if threaded(&definition) {
            notes.push((
                Severity::Degraded,
                "its thread is left out: the cut of a tapered bore has no thread; the bore is kept"
                    .to_owned(),
            ));
        }
    }
    if let Some(exit) = &exit {
        let recess = if taper.is_some() {
            0.0
        } else {
            let form = shape
                .pointer("/construction/value/kind")
                .unwrap_or(&Value::Null);
            hole::recess_depth(form, diameter)?
        };
        cuts.extend(exit_cuts(&hole, exit, recess, &lengths, &label, ctx)?);
        notes.push((
            Severity::Info,
            format!(
                "its exit {} is written as a cut of its own on the exit face; it stays there when the thickness changes",
                exit.word()
            ),
        ));
    }
    if to_first {
        notes.push((
            Severity::Info,
            "it ends at the first face it meets in the source; that end is now fixed and no longer follows the face"
                .to_owned(),
        ));
    }
    let (last, earlier) = cuts.split_last_mut().ok_or(PLACES)?;
    if let Some(targets) = targets {
        for cut in earlier.iter_mut().chain(std::iter::once(&mut *last)) {
            if let Some(fields) = cut.step.as_object_mut() {
                fields.insert("targets".to_owned(), targets.clone());
            }
        }
    }
    // The proofs of the hole run on the body before the first step that changes it. Those of a
    // single cut stay with the step that is returned.
    let mut proofs = Some(proofs..ctx.blends.len());
    if taper.is_none() {
        if let Some(fields) = bore.as_object_mut() {
            fields.insert("name".to_owned(), json!(format!("{label} (bore)")));
        }
        if let Some(proofs) = proofs.take() {
            extrude::prove_next_extra(ctx, proofs);
        }
        ctx.extra.push(bore);
    }
    for cut in earlier.iter() {
        ctx.extra.push(cut.sketch.clone());
        if let Some(proofs) = proofs.take() {
            extrude::prove_next_extra(ctx, proofs);
        }
        ctx.extra.push(cut.step.clone());
    }
    ctx.extra.push(last.sketch.clone());
    let mut step = last.step.clone();
    if let Some(fields) = step.as_object_mut() {
        fields.insert("name".to_owned(), json!(label));
        fields.insert(PARTS.to_owned(), json!(true));
    }
    for loss in bore_report.losses() {
        report.push(loss.severity, loss.subject.clone(), loss.detail.clone());
    }
    for (severity, note) in notes {
        report.push(severity, describe(feature), note);
    }
    Ok(step)
}

/// The taper in radians, positive where the bore narrows along the drilling direction. `None`
/// for a straight bore.
fn taper(definition: &Value) -> Result<Option<f64>, String> {
    let Some(stated) = definition.get("taper_angle").filter(|t| !t.is_null()) else {
        return Ok(None);
    };
    let angle = number(Some(stated)).ok_or("its taper angle is not resolved")?;
    if angle.abs() >= FRAC_PI_2 - 1e-9 {
        return Err(STEEP.to_owned());
    }
    Ok(Some(angle).filter(|angle| angle.abs() > 1e-12))
}

/// Refuses the entry forms of a tapered hole that these cuts cannot state.
fn untapered_form(definition: &Value) -> Result<(), String> {
    let form = definition
        .pointer("/shape/construction/value/kind/kind")
        .and_then(Value::as_str);
    if matches!(
        form,
        Some("counterbore" | "counterbore_drilled" | "countersink" | "chamfer")
    ) {
        return Err(RECESS.to_owned());
    }
    Ok(())
}

fn threaded(definition: &Value) -> bool {
    definition
        .pointer("/shape/construction/value/specification/kind")
        .and_then(Value::as_str)
        == Some("threaded")
}

fn on_axis(definition: &Value) -> bool {
    definition
        .get("placements")
        .and_then(Value::as_array)
        .is_some_and(|rows| {
            rows.iter()
                .any(|row| row.get("kind").and_then(Value::as_str) == Some("axis"))
        })
}

/// The definition of the straight bore: without the exit treatment and the taper. A tapered
/// bore also leaves its bottom and its cosmetic thread to this module; a modeled thread stays,
/// so that the hole is refused for it.
fn straight(definition: &Value, tapered: bool) -> Value {
    let mut out = definition.clone();
    if let Some(fields) = out.as_object_mut() {
        fields.remove("taper_angle");
        if tapered {
            fields.remove("bottom");
        }
    }
    if let Some(shape) = out.get_mut("shape").and_then(Value::as_object_mut) {
        shape.remove("exit_kind");
        if let Some(value) = shape
            .get_mut("construction")
            .and_then(|construction| construction.get_mut("value"))
            .and_then(Value::as_object_mut)
            .filter(|_| tapered)
        {
            let modeled = value
                .get("specification")
                .and_then(|thread| thread.get("modeled"))
                .and_then(Value::as_bool)
                == Some(true);
            if !modeled {
                value.remove("specification");
            }
            if value
                .get("kind")
                .and_then(|form| form.get("kind"))
                .and_then(Value::as_str)
                == Some("simple_drilled")
            {
                value.insert("kind".to_owned(), json!({"kind": "simple"}));
            }
        }
    }
    out
}

/// The bore of the hole at each of its places.
struct Hole {
    places: Vec<V3>,
    direction: V3,
    /// The radius at the places.
    radius: f64,
    /// How much the radius shrinks for each millimeter along the direction.
    slope: f64,
}

impl Hole {
    fn radius_at(&self, depth: f64) -> f64 {
        self.radius - depth * self.slope
    }
}

/// How the far end of the bore is treated, with the sizes that the source states.
enum Exit {
    /// A chamfer or a countersink. `half` is half the included angle.
    Cone {
        word: &'static str,
        radius: Option<f64>,
        depth: Option<f64>,
        half: Option<f64>,
    },
    Counterbore {
        radius: f64,
        depth: f64,
    },
}

/// The section of a treated exit: its radius at the exit face, how far it reaches into the part,
/// and the tangent of the angle between its wall and the axis.
#[derive(Clone, Copy, Debug)]
struct Section {
    radius: f64,
    depth: f64,
    lean: f64,
}

impl Exit {
    fn read(exit: &Value) -> Result<Self, String> {
        // A size that is stated must be one; a size that is not stated follows from the others.
        let size = |key: &str| -> Result<Option<f64>, String> {
            match exit.get(key).filter(|value| !value.is_null()) {
                None => Ok(None),
                Some(value) => number(Some(value))
                    .filter(|size| *size > 0.0)
                    .map(Some)
                    .ok_or_else(|| EXIT_SIZE.to_owned()),
            }
        };
        let radius = size("diameter")?.map(|diameter| diameter / 2.0);
        let depth = size("depth")?;
        let word = match exit.get("kind").and_then(Value::as_str) {
            Some("chamfer") => "chamfer",
            Some("countersink") => "countersink",
            Some("counterbore") => {
                return Ok(Self::Counterbore {
                    radius: radius.ok_or(EXIT_SIZE)?,
                    depth: depth.ok_or(EXIT_SIZE)?,
                })
            }
            _ => return Err("a hole with this exit treatment is not supported yet".to_owned()),
        };
        let half = size("angle")?.map(|angle| angle / 2.0);
        if half.is_some_and(|half| half >= FRAC_PI_2) {
            return Err(
                "an exit countersink of 180 degrees or more is not supported yet".to_owned(),
            );
        }
        let stated = [radius, depth, half].iter().flatten().count();
        if stated != 2 {
            return Err(EXIT_SIZE.to_owned());
        }
        Ok(Self::Cone {
            word,
            radius,
            depth,
            half,
        })
    }

    fn word(&self) -> &'static str {
        match self {
            Self::Cone { word, .. } => word,
            Self::Counterbore { .. } => "counterbore",
        }
    }

    /// The section for a bore that would leave the part with radius `bore` and shrinks by `slope`
    /// along the drilling direction. The cone ends where it meets the wall of that bore, which
    /// is `bore + slope * depth` wide there.
    fn section(&self, bore: f64, slope: f64) -> Result<Section, String> {
        const NARROW: &str = "its exit diameter must be greater than its bore diameter";
        let section = match *self {
            Self::Counterbore { radius, depth } => Section {
                radius,
                depth,
                lean: 0.0,
            },
            Self::Cone {
                radius: Some(radius),
                half: Some(half),
                ..
            } => {
                let lean = half.tan();
                Section {
                    radius,
                    depth: (radius - bore) / (lean + slope),
                    lean,
                }
            }
            Self::Cone {
                radius: Some(radius),
                depth: Some(depth),
                ..
            } => Section {
                radius,
                depth,
                lean: (radius - bore) / depth - slope,
            },
            Self::Cone {
                depth: Some(depth),
                half: Some(half),
                ..
            } => {
                let lean = half.tan();
                Section {
                    radius: bore + depth * (lean + slope),
                    depth,
                    lean,
                }
            }
            Self::Cone { .. } => return Err(EXIT_SIZE.to_owned()),
        };
        let cone = matches!(self, Self::Cone { .. });
        // A counterbore must also clear the wider start of a bore that narrows.
        if section.radius
            - bore.max(if cone {
                0.0
            } else {
                bore + slope * section.depth
            })
            <= NEAR
            || (cone && section.lean <= 0.0)
        {
            return Err(NARROW.to_owned());
        }
        if !section.depth.is_finite() || section.depth <= NEAR || !section.lean.is_finite() {
            return Err(EXIT_SIZE.to_owned());
        }
        Ok(section)
    }
}

/// How far the exit face lies from each place of a through hole. The only body before the hole
/// ends in a flat cap there, or the stored body has the wall that ends on the exit face.
fn exits(
    feature: &Value,
    hole: &Hole,
    exit: Option<&Exit>,
    ctx: &Context,
) -> Result<Vec<f64>, String> {
    if let Some(span) =
        hole::only_body_span(feature, hole.direction, ctx).filter(|span| span.square)
    {
        return hole
            .places
            .iter()
            .map(|place| span.high - dot(*place, hole.direction))
            .map(|length| {
                (length > NEAR)
                    .then_some(length)
                    .ok_or_else(|| AWAY.to_owned())
            })
            .collect();
    }
    // A later step can have moved the end of a plain wall, but not the rim that the size of the
    // exit treatment fixes.
    if exit.is_none() && hole::shape_changes_after(feature, ctx) {
        return Err(NO_EXIT.to_owned());
    }
    let body = StoredBody::new(ctx.geometry).ok_or(NO_EXIT)?;
    hole.places
        .iter()
        .map(|place| stored_exit(&body, *place, hole, exit).ok_or_else(|| NO_EXIT.to_owned()))
        .collect()
}

/// The one height at which a stored wall of the hole at `place` ends on the exit face.
fn stored_exit(body: &StoredBody<'_>, place: V3, hole: &Hole, exit: Option<&Exit>) -> Option<f64> {
    let close = |a: f64, b: f64| (a - b).abs() <= NEAR;
    let walls = body.round_walls(place, hole.direction);
    let mut found = walls.iter().filter_map(|[start, end]| {
        let bore = hole.radius_at(end.0);
        let fits = match exit {
            Some(exit) => {
                let section = exit.section(bore, hole.slope).ok()?;
                close(end.1, section.radius)
                    && close(end.0 - start.0, section.depth)
                    && close(start.1, section.radius - section.depth * section.lean)
            }
            None => close(start.0, 0.0) && close(start.1, hole.radius) && close(end.1, bore),
        };
        (fits && end.0 - start.0 > NEAR).then_some(end.0)
    });
    let exit = found.next()?;
    found.all(|other| close(other, exit)).then_some(exit)
}

/// The drill point of a hole that ends in the part.
#[derive(Clone, Copy)]
struct Point {
    /// The tangent of half the included angle.
    lean: f64,
    to_tip: bool,
}

fn drill_point(definition: &Value) -> Result<Option<Point>, String> {
    let bottom = definition.get("bottom").filter(|bottom| !bottom.is_null());
    let form = definition.pointer("/shape/construction/value/kind");
    let drilled = form
        .and_then(|form| form.get("kind"))
        .and_then(Value::as_str)
        == Some("simple_drilled");
    let angle = match bottom
        .and_then(|bottom| bottom.get("kind"))
        .and_then(Value::as_str)
    {
        Some("angled") => bottom.and_then(|bottom| bottom.get("included_angle")),
        Some("flat") if drilled => {
            return Err("its flat bottom conflicts with its drill-point form".to_owned())
        }
        Some("flat") => return Ok(None),
        Some(other) => return Err(format!("a hole with a {other} bottom is not mapped yet")),
        None if drilled => form.and_then(|form| form.get("drill_point_angle")),
        None => return Ok(None),
    };
    let angle = number(angle)
        .filter(|angle| *angle > 0.0 && *angle < PI)
        .ok_or("its drill point's angle is not given")?;
    Ok(Some(Point {
        lean: (angle / 2.0).tan(),
        to_tip: bottom
            .and_then(|bottom| bottom.get("depth_to_tip"))
            .and_then(Value::as_bool)
            == Some(true),
    }))
}

/// One sketch and the cut that takes it.
struct Cut {
    sketch: Value,
    step: Value,
}

/// The section of a drafted cut: circles of one radius on one plane, cut against `outward`.
struct Drafted {
    outward: V3,
    centers: Vec<V3>,
    radius: f64,
    length: f64,
    /// The draft in radians, positive where the cut widens along its travel. SolidCraft counts
    /// it that way in both directions of travel.
    draft: f64,
}

impl Drafted {
    fn cut(&self, label: &str, ctx: &mut Context) -> Result<Cut, String> {
        let origin = *self.centers.first().ok_or(PLACES)?;
        let (x, y) = axes(self.outward)?;
        let circles: Vec<Value> = self
            .centers
            .iter()
            .enumerate()
            .map(|(index, center)| {
                let away = sub(*center, origin);
                json!({"id": format!("circle{index}"), "construction": false,
                    "geometry": {"kind": "circle", "radius": self.radius,
                        "center": {"u": dot(away, x), "v": dot(away, y)}}})
            })
            .collect();
        let sketch_id = ctx.id();
        let (sketch, _) = synthesized(
            sketch_id,
            &format!("{label} profile"),
            (origin, x, y),
            &circles,
        )?;
        let mut extent =
            json!({"direction": "negative", "distance": format!("{} mm", self.length)});
        if let Some(fields) = extent.as_object_mut().filter(|_| self.draft != 0.0) {
            fields.insert(
                "taper".to_owned(),
                json!(format!("{} deg", self.draft.to_degrees())),
            );
        }
        let step = json!({
            "id": ctx.id(),
            "name": label,
            "type": "extrude",
            "suppressed": false,
            "sketch": sketch_id,
            "profiles": {"type": "all"},
            "extent": extent,
            "operation": "cut",
        });
        Ok(Cut { sketch, step })
    }
}

/// Unit axes of a plane, so that their cross product is `normal`.
fn axes(normal: V3) -> Result<(V3, V3), String> {
    const ZERO: &str = "its direction is zero";
    let helper = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .into_iter()
        .min_by(|a, b| dot(*a, normal).abs().total_cmp(&dot(*b, normal).abs()))
        .ok_or(ZERO)?;
    let x = unit(cross(helper, normal)).ok_or(ZERO)?;
    let y = unit(cross(normal, x)).ok_or(ZERO)?;
    Ok((x, y))
}

/// Groups the places of one length whose cuts, at most `reach` wide from their axis, stay clear
/// of each other: circles of one sketch that meet would bound other regions than the cuts.
fn groups(
    hole: &Hole,
    lengths: &[f64],
    reach: impl Fn(f64) -> f64,
) -> Result<Vec<(f64, Vec<V3>)>, String> {
    let mut groups: Vec<(f64, Vec<V3>)> = Vec::new();
    for (place, length) in hole.places.iter().zip(lengths) {
        let apart = |other: &V3| {
            let away = sub(*other, *place);
            dot(away, away).sqrt() > 2.0 * reach(*length) + NEAR
        };
        match groups
            .iter_mut()
            .find(|(own, members)| (own - length).abs() <= NEAR && members.iter().all(apart))
        {
            Some((_, members)) => members.push(*place),
            None => groups.push((*length, vec![*place])),
        }
        if groups.len() > CUTS {
            return Err(format!(
                "a tapered hole, or a hole with an exit treatment, that needs more than {CUTS} separate cuts is not supported yet"
            ));
        }
    }
    Ok(groups)
}

/// `what`, with its number when there are several.
fn numbered(label: &str, what: &str, index: usize, count: usize) -> String {
    if count > 1 {
        format!("{label} ({what} {})", index.saturating_add(1))
    } else {
        format!("{label} ({what})")
    }
}

/// The tapered bores with a flat end, as drafted cuts from the plane of the hole's places.
fn tapered(
    hole: &Hole,
    taper: f64,
    lengths: &[f64],
    label: &str,
    ctx: &mut Context,
) -> Result<Vec<Cut>, String> {
    if lengths.iter().any(|length| hole.radius_at(*length) <= NEAR) {
        return Err(CLOSES.to_owned());
    }
    let groups = groups(hole, lengths, |length| {
        hole.radius.max(hole.radius_at(length))
    })?;
    let count = groups.len();
    groups
        .into_iter()
        .enumerate()
        .map(|(index, (length, centers))| {
            Drafted {
                outward: hole.direction.map(|c| 0.0 - c),
                centers,
                radius: hole.radius,
                length,
                draft: -taper,
            }
            .cut(&numbered(label, "bore", index, count), ctx)
        })
        .collect()
}

/// The tapered bores with a drill point, each as a full turn of its section about its axis.
fn pointed(
    hole: &Hole,
    lengths: &[f64],
    point: Point,
    label: &str,
    ctx: &mut Context,
) -> Result<Vec<Cut>, String> {
    if hole.places.len() > CUTS {
        return Err(format!(
            "a tapered hole with a drill point at more than {CUTS} positions is not supported yet"
        ));
    }
    let count = hole.places.len();
    let (x, _) = axes(hole.direction)?;
    hole.places
        .iter()
        .zip(lengths)
        .enumerate()
        .map(|(index, (place, length))| {
            let (shoulder, tip) = pointed_depths(hole, *length, point)?;
            let corners = [
                [0.0, 0.0],
                [hole.radius, 0.0],
                [hole.radius_at(shoulder), shoulder],
                [0.0, tip],
            ];
            let at = |[u, v]: [f64; 2]| json!({"u": u, "v": v});
            let lines: Vec<Value> = corners
                .iter()
                .zip(corners.iter().cycle().skip(1))
                .enumerate()
                .map(|(side, (start, end))| {
                    json!({"id": format!("side{side}"), "construction": false,
                        "geometry": {"kind": "line", "start": at(*start), "end": at(*end)}})
                })
                .collect();
            let label = numbered(label, "bore", index, count);
            let sketch_id = ctx.id();
            let (sketch, _) = synthesized(
                sketch_id,
                &format!("{label} profile"),
                (*place, x, hole.direction),
                &lines,
            )?;
            let step = json!({
                "id": ctx.id(),
                "name": label,
                "type": "revolve",
                "suppressed": false,
                "sketch": sketch_id,
                "profiles": {"type": "all"},
                "axis": {"type": "line", "origin": place, "dir": hole.direction},
                "angle": "360 deg",
                "operation": "cut",
                "convention": "sketch_normal",
            });
            Ok(Cut { sketch, step })
        })
        .collect()
}

/// The depths of the shoulder and of the tip of a tapered bore. The point starts as wide as the
/// bore is at its shoulder, so its height is that radius over the tangent of its half angle.
fn pointed_depths(hole: &Hole, length: f64, point: Point) -> Result<(f64, f64), String> {
    let shoulder = if point.to_tip {
        if point.lean <= hole.slope {
            return Err(CLOSES.to_owned());
        }
        (length * point.lean - hole.radius) / (point.lean - hole.slope)
    } else {
        length
    };
    if !shoulder.is_finite() || shoulder <= NEAR {
        return Err("its drill point is deeper than the hole".to_owned());
    }
    let radius = hole.radius_at(shoulder);
    if radius <= NEAR {
        return Err(CLOSES.to_owned());
    }
    Ok((shoulder, shoulder + radius / point.lean))
}

/// The treated exits, as cuts from the exit face back into the part.
fn exit_cuts(
    hole: &Hole,
    exit: &Exit,
    recess: f64,
    lengths: &[f64],
    label: &str,
    ctx: &mut Context,
) -> Result<Vec<Cut>, String> {
    for length in lengths {
        if hole.radius_at(*length) <= NEAR {
            return Err(CLOSES.to_owned());
        }
        let section = exit.section(hole.radius_at(*length), hole.slope)?;
        if length - section.depth <= recess + NEAR {
            return Err(
                "its exit treatment reaches the entry of the hole; not supported yet".to_owned(),
            );
        }
    }
    let groups = groups(hole, lengths, |length| {
        exit.section(hole.radius_at(length), hole.slope)
            .map_or(f64::INFINITY, |section| section.radius)
    })?;
    let count = groups.len();
    groups
        .into_iter()
        .enumerate()
        .map(|(index, (length, places))| {
            let section = exit.section(hole.radius_at(length), hole.slope)?;
            Drafted {
                outward: hole.direction,
                centers: places
                    .into_iter()
                    .map(|place| add(place, hole.direction, length))
                    .collect(),
                radius: section.radius,
                length: section.depth,
                draft: -section.lean.atan(),
            }
            .cut(&numbered(label, "exit", index, count), ctx)
        })
        .collect()
}

#[cfg(test)]
#[path = "hole_ends/tests.rs"]
mod tests;
