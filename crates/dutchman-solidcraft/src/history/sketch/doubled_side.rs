//! A side that picked regions share, drawn twice a little apart.
//!
//! A source can draw a line along an edge it also projected, a few millionths of a millimeter
//! beside it. Regions on the two lines then make one flat side in the source, which takes such
//! lines for one. SolidCraft takes them for two, so its body has a narrow step there and the side
//! comes out in pieces, which no later step can pick as the one face it was.
//!
//! Where the body stored right after the step has one flat face along the whole side, at the place
//! of one of the lines, the other line moves there. Both stay in the sketch. Every step that uses
//! a curve this moves has to show the same place. In every other case nothing moves.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::super::{dof, operation, operation_kind, profile, Context};
use super::{cross, distance, dot, minus, p2, turned, v3, Builder, Shape, V3};
use super::{COINCIDENT, GAP, P2, PARALLEL};

/// How far (mm) a point may be from a line and still be exactly on it.
const ON_LINE: f64 = 1e-9;

/// The widest gap (mm) between two lines that are one side. Regions whose lines end further apart
/// aren't joined when they are read.
const WIDEST: f64 = 1e-5;

/// The least sine of the angle at which a line that ends on the moved one sets where.
const CROSSES: f64 = 1e-6;

/// The most pairs of lines that are compared in one sketch.
const MOST_PAIRS: usize = 1_000_000;

/// The most pairs of doubled lines for which the stored shapes are read in one sketch.
const MOST_PROOFS: usize = 64;

/// A sketch as it is written.
pub(super) struct Drawn<'a> {
    pub sketch: &'a str,
    pub entities: &'a [&'a Value],
    /// How the source's axes turn into the written ones.
    pub turn: Option<[f64; 4]>,
    /// The model origin and the x and y directions of its plane.
    pub frame: [V3; 3],
}

/// A straight line where the source has it, in the written axes.
#[derive(Clone, Copy)]
struct Line {
    start: P2,
    end: P2,
    /// Its unit direction.
    along: P2,
    /// Its written curve and the written points at its ends.
    curve: usize,
    ends: [usize; 2],
}

/// The curves around each region a step picks; `None` where the step uses the sketch in a way
/// that does not say which curves it takes.
struct User<'a> {
    step: &'a str,
    regions: Option<Vec<BTreeSet<&'a str>>>,
}

/// Moves the lines of such sides, and returns the widest gap that this closed. `constraints` are
/// the ones written for the sketch: a move that one of them contradicts is not made.
pub(super) fn close(
    drawn: &Drawn<'_>,
    constraints: &[Value],
    builder: &mut Builder,
    ctx: &Context,
) -> Option<f64> {
    let users = users(drawn, ctx);
    if users.is_empty() || !builder.links.is_empty() {
        return None;
    }
    let lines = lines(drawn, builder);
    let mut tried: BTreeSet<(&str, &str)> = BTreeSet::new();
    let (mut moved, mut kept) = (BTreeSet::new(), BTreeSet::new());
    let mut widest: Option<f64> = None;
    let mut left = MOST_PAIRS;
    for user in &users {
        let regions = user.regions.as_deref().unwrap_or_default();
        for (i, first) in regions.iter().enumerate() {
            for (j, second) in regions.iter().enumerate() {
                if i == j {
                    continue;
                }
                let Some(rest) = left.checked_sub(first.len().saturating_mul(second.len())) else {
                    return widest;
                };
                left = rest;
                for (&stays, &moves) in first
                    .iter()
                    .flat_map(|stays| second.iter().map(move |moves| (stays, moves)))
                {
                    if stays == moves
                        || moved.contains(stays)
                        || moved.contains(moves)
                        || kept.contains(moves)
                    {
                        continue;
                    }
                    let (Some(at), Some(line)) = (lines.get(stays), lines.get(moves)) else {
                        continue;
                    };
                    let Some(gap) = apart(at, line) else {
                        continue;
                    };
                    if !tried.insert((stays, moves)) {
                        continue;
                    }
                    if tried.len() > MOST_PROOFS {
                        return widest;
                    }
                    let Some(places) = places(at, line, &lines, builder) else {
                        continue;
                    };
                    if !fits(at, line, &lines, &places, constraints, builder)
                        || !shown(
                            drawn,
                            (stays, moves),
                            gap,
                            (users.as_slice(), &lines),
                            &places,
                            ctx,
                        )
                    {
                        continue;
                    }
                    for (point, to) in places {
                        relocate(builder, point, to);
                    }
                    moved.insert(moves);
                    kept.insert(stays);
                    widest = Some(widest.map_or(gap, |widest| widest.max(gap)));
                }
            }
        }
    }
    widest
}

fn relocate(builder: &mut Builder, point: usize, to: P2) {
    let Some(at) = builder.positions.get_mut(point) else {
        return;
    };
    builder.point_displacement = builder.point_displacement.max(distance(*at, to));
    *at = to;
    if let Some(row) = builder.points.get_mut(point).and_then(Value::as_object_mut) {
        row.insert("pos".to_owned(), json!(to));
    }
}

/// The steps that use the sketch. Empty unless one of them picks several regions of it.
fn users<'a>(drawn: &Drawn<'a>, ctx: &'a Context<'_>) -> Vec<User<'a>> {
    let steps = || {
        ctx.arena("features")
            .iter()
            .filter(|row| operation_kind(row) != Some("sketch"))
    };
    let several = |row: &Value| picks(row, drawn.sketch).is_some_and(|picks| picks.len() > 1);
    if !steps().any(several) {
        return Vec::new();
    }
    let names: BTreeSet<&str> = drawn
        .entities
        .iter()
        .filter_map(|entity| entity.get("id").and_then(Value::as_str))
        .chain(std::iter::once(drawn.sketch))
        .collect();
    steps()
        .filter_map(|row| {
            let step = row.get("id").and_then(Value::as_str).unwrap_or_default();
            let picks = picks(row, drawn.sketch);
            // The list itself, so that what the step says of the sketch elsewhere is seen.
            let skip = picks.and_then(|_| operation(row).get("profile"));
            let elsewhere = mentions(operation(row), &names, skip, 0);
            if picks.is_none() && !elsewhere {
                return None;
            }
            let regions = picks.filter(|_| !elsewhere).and_then(|picks| {
                picks
                    .iter()
                    .map(|pick| around(pick, drawn.sketch, ctx))
                    .collect()
            });
            Some(User { step, regions })
        })
        .collect()
}

/// The regions or loops of `sketch` that the profile of a step lists.
fn picks<'a>(row: &'a Value, sketch: &str) -> Option<&'a [Value]> {
    let reference = profile::planar(operation(row).get("profile")?);
    let value = reference.get("value")?;
    let list = match reference.get("kind")?.as_str()? {
        "sketch_regions" => "regions",
        "sketch_profiles" => "profiles",
        _ => return None,
    };
    (value.get("sketch")?.as_str()? == sketch)
        .then(|| value.get(list)?.as_array())?
        .map(Vec::as_slice)
}

/// Whether `value` names one of `names` outside `skip`.
fn mentions(value: &Value, names: &BTreeSet<&str>, skip: Option<&Value>, depth: usize) -> bool {
    if skip.is_some_and(|skip| std::ptr::eq(skip, value)) {
        return false;
    }
    // What is too deep to read could name it.
    if depth > 64 {
        return true;
    }
    match value {
        Value::String(text) => names.contains(text.as_str()),
        Value::Array(rows) => rows
            .iter()
            .any(|row| mentions(row, names, skip, depth.saturating_add(1))),
        Value::Object(fields) => fields
            .values()
            .any(|row| mentions(row, names, skip, depth.saturating_add(1))),
        _ => false,
    }
}

/// The curves around one picked region, those of its holes among them.
fn around<'a>(pick: &'a Value, sketch: &str, ctx: &'a Context<'_>) -> Option<BTreeSet<&'a str>> {
    let list = |key: &str| -> Option<&'a Vec<Value>> { pick.get(key)?.as_array() };
    let mut uses: Vec<&'a Value> = Vec::new();
    match pick.get("kind").and_then(Value::as_str) {
        Some("loops") => {
            for index in std::iter::once(pick.get("outer")?).chain(list("holes")?) {
                uses.extend(profile::source_members(ctx, sketch, index).ok()?);
            }
        }
        Some("trimmed") => {
            uses.extend(list("outer_boundary")?);
            for hole in list("hole_boundaries")? {
                uses.extend(hole.as_array()?);
            }
        }
        None if pick.is_u64() => uses.extend(profile::source_members(ctx, sketch, pick).ok()?),
        _ => return None,
    }
    uses.into_iter()
        .map(|uses| uses.get("entity")?.as_str())
        .collect()
}

/// The straight lines of the sketch that were written as one line, by source id.
fn lines<'a>(drawn: &Drawn<'a>, builder: &Builder) -> BTreeMap<&'a str, Line> {
    let read = |entity: &'a Value| {
        let id = entity.get("id")?.as_str()?;
        let Shape::Curve(curve) = builder.shapes.get(id)? else {
            return None;
        };
        if curve.kind != "line" || !curve.pieces.is_empty() {
            return None;
        }
        let turned = match drawn.turn {
            Some(turn) => Some(turned(entity, turn)?),
            None => None,
        };
        let geometry = turned.as_ref().unwrap_or(entity).get("geometry")?;
        let (start, end) = (p2(geometry.get("start"))?, p2(geometry.get("end"))?);
        let length = distance(start, end);
        let line = Line {
            start,
            end,
            along: [(end[0] - start[0]) / length, (end[1] - start[1]) / length],
            curve: curve.index,
            ends: [curve.start?, curve.end?],
        };
        // Written as it was read, not as an endless reference line.
        (length > GAP && length.is_finite()).then_some((id, line))
    };
    drawn.entities.iter().filter_map(|row| read(row)).collect()
}

fn cross2(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

impl Line {
    /// How far `at` is from the line, to its left, and how far along it from its start.
    fn measure(&self, at: P2) -> (f64, f64) {
        let from = [at[0] - self.start[0], at[1] - self.start[1]];
        let run = from[0] * self.along[0] + from[1] * self.along[1];
        (cross2(self.along, from), run)
    }
}

/// How far apart two parallel lines are that run beside each other, when that is a gap the source
/// takes for none and SolidCraft doesn't.
fn apart(at: &Line, line: &Line) -> Option<f64> {
    let (first, from) = at.measure(line.start);
    let (second, to) = at.measure(line.end);
    let shared = from.max(to).min(distance(at.start, at.end)) - from.min(to).max(0.0);
    let gap = first.abs();
    let beside = cross2(at.along, line.along).abs() <= PARALLEL
        && (first - second).abs() <= ON_LINE
        && shared > GAP;
    (beside && gap > COINCIDENT && gap < WIDEST).then_some(gap)
}

/// Where the ends of `line` go for it to lie on `at`: each along another line that ends there, so
/// that one keeps its direction, or else straight across.
fn places(
    at: &Line,
    line: &Line,
    lines: &BTreeMap<&str, Line>,
    builder: &Builder,
) -> Option<Vec<(usize, P2)>> {
    line.ends
        .iter()
        .map(|&point| {
            let from = *builder.positions.get(point).filter(|_| point != 0)?;
            let (off, _) = at.measure(from);
            let other = lines.values().find(|other| {
                other.ends.contains(&point) && cross2(at.along, other.along).abs() > CROSSES
            });
            let to = match other {
                Some(other) => {
                    let run = off / cross2(at.along, other.along);
                    [
                        from[0] - run * other.along[0],
                        from[1] - run * other.along[1],
                    ]
                }
                None => [from[0] + off * at.along[1], from[1] - off * at.along[0]],
            };
            (distance(from, to) <= GAP).then_some((point, from, to))
        })
        .filter(|place| !matches!(place, Some((_, from, to)) if from == to))
        .map(|place| place.map(|(point, _, to)| (point, to)))
        .collect()
}

/// Whether the sketch stays sound with the points at their new `places`: both lines lie on one
/// another, no other line turns, nothing that met the moved line is left beside it, and every
/// constraint and dimension holds as it did.
fn fits(
    at: &Line,
    line: &Line,
    lines: &BTreeMap<&str, Line>,
    places: &[(usize, P2)],
    constraints: &[Value],
    builder: &Builder,
) -> bool {
    let touched = |point: usize| places.iter().any(|(moved, _)| *moved == point);
    let old = |point: usize| builder.positions.get(point).copied();
    let new = |point: usize| {
        let place = places.iter().find(|(moved, _)| *moved == point);
        place.map(|(_, to)| *to).or_else(|| old(point))
    };
    let on = |point: usize| new(point).is_some_and(|to| at.measure(to).0.abs() <= ON_LINE);
    if !at.ends.iter().chain(&line.ends).all(|&point| on(point)) {
        return false;
    }
    // A point that SolidCraft ties to the origin stays there.
    let tied = |point: usize| old(point).is_some_and(|at| distance(at, [0.0; 2]) <= COINCIDENT);
    if places.iter().any(|(point, _)| tied(*point)) {
        return false;
    }
    let by_curve: BTreeMap<usize, &Line> = lines.values().map(|line| (line.curve, line)).collect();
    // What the source fixes stays where it is, even if no constraint was written for it.
    let fixed = |row: &Value| row.get("fixed").and_then(Value::as_bool) == Some(true);
    let held = |point: usize| builder.points.get(point).is_none_or(fixed);
    if places.iter().any(|(point, _)| held(*point)) {
        return false;
    }
    for (index, curve) in builder.curves.iter().enumerate() {
        if !places.iter().any(|(point, _)| names_point(curve, *point)) {
            continue;
        }
        if fixed(curve) {
            return false;
        }
        // Only a straight line is known to keep its shape.
        let Some(line) = by_curve.get(&index) else {
            return false;
        };
        let turn = |place: &dyn Fn(usize) -> Option<P2>| {
            let [a, b] = line.ends;
            let (a, b) = (place(a)?, place(b)?);
            Some(cross2(line.along, [b[0] - a[0], b[1] - a[1]]).abs())
        };
        let (Some(before), Some(after)) = (turn(&old), turn(&new)) else {
            return false;
        };
        if after > before.max(ON_LINE) {
            return false;
        }
    }
    let [Some(a), Some(b)] = line.ends.map(old) else {
        return false;
    };
    let length = distance(a, b);
    let left_beside = builder
        .positions
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(point, _)| !touched(*point))
        .any(|(_, &spot)| {
            let from = [spot[0] - a[0], spot[1] - a[1]];
            let run = [(b[0] - a[0]) / length, (b[1] - a[1]) / length];
            let reach = from[0] * run[0] + from[1] * run[1];
            cross2(run, from).abs() <= COINCIDENT
                && reach >= -COINCIDENT
                && reach <= length + COINCIDENT
                && at.measure(spot).0.abs() > ON_LINE
        });
    if left_beside {
        return false;
    }
    let mut points = builder.points.clone();
    for (point, to) in places {
        if let Some(row) = points.get_mut(*point).and_then(Value::as_object_mut) {
            row.insert("pos".to_owned(), json!(to));
        }
    }
    dof::still_hold(&builder.points, &points, &builder.curves, constraints)
}

/// Whether a written curve may name the point of this index. Any whole number counts for a curve
/// that is no line.
fn names_point(curve: &Value, point: usize) -> bool {
    fn holds(value: &Value, point: u64) -> bool {
        match value {
            Value::Number(number) => number.as_u64() == Some(point),
            Value::Array(rows) => rows.iter().any(|row| holds(row, point)),
            Value::Object(fields) => fields.values().any(|row| holds(row, point)),
            _ => false,
        }
    }
    let Ok(point) = u64::try_from(point) else {
        return true;
    };
    if curve.get("type").and_then(Value::as_str) == Some("line") {
        return ["a", "b"]
            .iter()
            .any(|key| curve.get(key).and_then(Value::as_u64) == Some(point));
    }
    holds(curve, point)
}

/// Whether every step that uses a curve the move changes left one flat face at the place of the
/// line that stays.
fn shown(
    drawn: &Drawn<'_>,
    (stays, moves): (&str, &str),
    gap: f64,
    (users, lines): (&[User<'_>], &BTreeMap<&str, Line>),
    places: &[(usize, P2)],
    ctx: &Context,
) -> bool {
    let Some(at) = lines.get(stays) else {
        return false;
    };
    let changed = |id: &str| {
        id == stays
            || id == moves
            || lines.get(id).is_some_and(|line| {
                line.ends
                    .iter()
                    .any(|end| places.iter().any(|(point, _)| point == end))
            })
    };
    users.iter().all(|user| {
        let Some(regions) = &user.regions else {
            return false;
        };
        let taken: BTreeSet<&str> = regions.iter().flatten().copied().collect();
        if !taken.iter().any(|id| changed(id)) {
            return true;
        }
        let runs: Vec<f64> = [stays, moves]
            .into_iter()
            .filter(|id| taken.contains(id))
            .filter_map(|id| lines.get(id))
            .flat_map(|line| [line.start, line.end])
            .map(|end| at.measure(end).1)
            .collect();
        let low = runs.iter().copied().fold(f64::INFINITY, f64::min);
        let high = runs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        low < high && one_face(user.step, drawn, at, [low, high], gap, ctx).unwrap_or(false)
    })
}

/// Whether the shape stored right after `step` has exactly one flat face beside the line `at`
/// from `low` to `high` along it, which the step made, which covers all of that, and which lies
/// on that line rather than `gap` beside it. `None` when no such shape can be read.
fn one_face(
    step: &str,
    drawn: &Drawn<'_>,
    at: &Line,
    [low, high]: [f64; 2],
    gap: f64,
    ctx: &Context,
) -> Option<bool> {
    let states = ctx.states()?;
    let after = states.shape_after(step, None)?;
    if !after.get("unsampled_faces")?.as_array()?.is_empty() {
        return None;
    }
    let before = states.input_topology(step);
    let stood = |face: &str| {
        before
            .as_ref()
            .and_then(|before| before.get("faces")?.as_array())
            .is_some_and(|faces| faces.iter().any(|held| held.as_str() == Some(face)))
    };
    let [origin, x, y] = drawn.frame;
    let world =
        |[u, v]: P2| [0, 1, 2].map(|k| Some(origin.get(k)? + u * x.get(k)? + v * y.get(k)?));
    let [Some(a), Some(b), Some(c)] = world(at.start) else {
        return None;
    };
    let start = [a, b, c];
    let direction = |[u, v]: P2| -> Option<V3> {
        let part = |k: usize| Some(u * x.get(k)? + v * y.get(k)?);
        Some([part(0)?, part(1)?, part(2)?])
    };
    let along = direction(at.along)?;
    let across = cross(cross(x, y), along);
    // Each flat face: how far its edges lie from the line, and how far along it they reach.
    let mut flat: BTreeMap<&str, [[f64; 2]; 2]> = after
        .get("face_geometry")?
        .as_array()?
        .iter()
        .filter(|row| row.pointer("/surface/kind").and_then(Value::as_str) == Some("plane"))
        .filter_map(|row| row.get("face")?.as_str())
        .map(|face| (face, [[f64::INFINITY, f64::NEG_INFINITY]; 2]))
        .collect();
    for edge in after.get("edge_geometry")?.as_array()? {
        for face in edge.get("faces")?.as_array()? {
            let Some(reach) = face.as_str().and_then(|face| flat.get_mut(face)) else {
                continue;
            };
            for key in ["start", "interior", "end"] {
                let from = minus(v3(edge.get(key))?, start);
                for (range, direction) in reach.iter_mut().zip([across, along]) {
                    let value = dot(from, direction);
                    *range = [range[0].min(value), range[1].max(value)];
                }
            }
        }
    }
    let mut beside = flat.iter().filter(|(_, [off, run])| {
        off[0] >= -2.0 * GAP && off[1] <= 2.0 * GAP && run[1].min(high) - run[0].max(low) > GAP
    });
    let (Some((face, [off, run])), None) = (beside.next(), beside.next()) else {
        return Some(false);
    };
    // Well nearer to this line than to the other one.
    let near = (gap / 4.0).min(COINCIDENT);
    Some(
        off[0] >= -near
            && off[1] <= near
            && run[0] <= low + GAP
            && run[1] >= high - GAP
            && !stood(face),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use dutchman_core::{Model, Report};

    use super::*;
    use crate::testing::{prism, stored_steps};

    /// How far apart the two lines were in the design that showed this.
    const FOUND: f64 = 4.619_358_549_007_302e-6;

    /// The outline of the body, in the sketch's axes, with its right side at `side`.
    fn plate(side: f64) -> Value {
        prism(&[[1.0, 1.0], [side, 1.0], [side, 21.0], [1.0, 21.0]], 20.0)
    }

    /// The same with a step on the right side, where the lower part is 18 high.
    fn stepped(lower: f64, upper: f64) -> Value {
        let outline = [
            [1.0, 1.0],
            [lower, 1.0],
            [lower, 19.0],
            [upper, 19.0],
            [upper, 21.0],
            [1.0, 21.0],
        ];
        prism(&outline, 20.0)
    }

    /// A rectangle with a strip on top of it. The rectangle has lines of its own, with its right
    /// side at 21, and the strip's longer lines run along them, `gap` further in on the right.
    /// Feature 1 sweeps both regions, and feature 2 those that `second` lists.
    fn model(gap: f64, second: &Value, constraints: &Value) -> Value {
        let inner = 21.0 - gap;
        let line = |key: u32, a: [f64; 2], b: [f64; 2]| {
            json!({"id": format!("line{key}"), "sketch": "sketch", "construction": false,
                "endpoint_refs": [], "geometry": {"kind": "line",
                    "start": {"u": a[0], "v": a[1]}, "end": {"u": b[0], "v": b[1]}}})
        };
        let uses = |keys: &[u32]| -> Value {
            keys.iter()
                .map(|key| json!({"entity": format!("line{key}"), "reversed": false}))
                .collect()
        };
        let sweep = |key: u32, regions: &Value| {
            json!({"id": format!("f3d:design:feature#{key}"), "ordinal": key, "name": "Sweep",
                "suppressed": false, "dependencies": [], "source_properties": {},
                "source_content": [], "outputs": [],
                "definition": {"kind": "operation", "value": {"kind": "extrude", "value": {
                    "profile": {"kind": "sketch_regions",
                        "value": {"sketch": "sketch", "regions": regions}}}}}})
        };
        let strip = json!({"kind": "trimmed", "outer_boundary": uses(&[3, 6, 7, 8]),
            "hole_boundaries": []});
        let rectangle = json!({"kind": "loops", "outer": 0, "holes": []});
        let mut features = vec![sweep(1, &json!([strip, rectangle]))];
        if !second.is_null() {
            features.push(sweep(2, second));
        }
        json!({"features": features, "sketch_constraints": constraints,
            "sketches": [{"id": "sketch", "name": "Regions", "profiles": [uses(&[1, 2, 3, 4])],
                "placement": {"kind": "resolved", "frame": {
                    "origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                    "normal": {"x": 1.0, "y": 0.0, "z": 0.0},
                    "u_axis": {"x": 0.0, "y": 1.0, "z": 0.0}}}}],
            "sketch_entities": [
                line(1, [1.0, 1.0], [21.0, 1.0]), line(2, [21.0, 1.0], [21.0, 19.0]),
                line(3, [21.0, 19.0], [1.0, 19.0]), line(4, [1.0, 19.0], [1.0, 1.0]),
                line(6, [inner, 1.0], [inner, 21.0]), line(7, [inner, 21.0], [1.0, 21.0]),
                line(8, [1.0, 21.0], [1.0, 1.0])]})
    }

    fn written(model: &Value, source: Option<&Model>) -> (Value, Report) {
        let mut ctx = Context::testing(model);
        if let Some(source) = source {
            ctx.set_source(source);
        }
        let mut report = Report::default();
        let out = super::super::map(
            &json!({"id": "drawn", "name": "Regions"}),
            &json!({"sketch": {"kind": "planar", "sketch": "sketch"}}),
            &mut ctx,
            &mut report,
        )
        .unwrap();
        (out, report)
    }

    /// The x of both ends of each written line.
    fn sides(sketch: &Value) -> Vec<[f64; 2]> {
        let x = |curve: &Value, key: &str| {
            let point = usize::try_from(curve[key].as_u64().unwrap()).unwrap();
            sketch["sketch"]["points"][point]["pos"][0]
                .as_f64()
                .unwrap()
        };
        sketch["sketch"]["curves"]
            .as_array()
            .unwrap()
            .iter()
            .map(|curve| [x(curve, "a"), x(curve, "b")])
            .collect()
    }

    #[test]
    fn a_side_drawn_twice_takes_the_place_of_the_stored_face() {
        for gap in [FOUND, 8e-6] {
            let model = model(gap, &Value::Null, &json!([]));
            let today = written(&model, None).0;
            // Once the face is on the strip's line, once on the rectangle's own.
            for side in [21.0 - gap, 21.0] {
                let source = stored_steps(&plate(side), &plate(side));
                let (out, report) = written(&model, Some(&source));
                let lines = sides(&out);
                assert_eq!(lines.len(), 7, "{out}");
                // The rectangle's right side and the strip's, both upright at one place.
                for line in [lines[1], lines[4]] {
                    for x in line {
                        assert!((x - side).abs() <= 1e-9, "{gap} {side}: {lines:?}");
                    }
                }
                // Nothing else moves, and no point is added or lost.
                let (points, before) = (&out["sketch"]["points"], &today["sketch"]["points"]);
                assert_eq!(
                    points.as_array().unwrap().len(),
                    before.as_array().unwrap().len()
                );
                for (now, then) in points
                    .as_array()
                    .unwrap()
                    .iter()
                    .zip(before.as_array().unwrap())
                {
                    assert_eq!(now["pos"][1], then["pos"][1]);
                }
                assert_eq!(out["sketch"]["curves"], today["sketch"]["curves"]);
                let noted = report
                    .losses()
                    .iter()
                    .any(|loss| loss.detail.contains("drawn twice"));
                assert!(noted, "{report:?}");
            }
        }
    }

    #[test]
    fn without_proof_the_sketch_stays_as_it_was() {
        let check = |gap: f64, source: Option<&Model>, why: &str| {
            let model = model(gap, &Value::Null, &json!([]));
            let (today, _) = written(&model, None);
            let (out, _) = written(&model, source);
            assert_eq!(out.to_string(), today.to_string(), "{why}");
        };
        let of = |records: &Value| stored_steps(records, records);
        check(FOUND, None, "no stored shape");
        check(
            FOUND,
            Some(&of(&stepped(21.0, 21.0 - FOUND))),
            "a real step",
        );
        check(
            FOUND,
            Some(&of(&plate(21.0 - FOUND / 2.0))),
            "a face between",
        );
        check(FOUND, Some(&of(&plate(25.0))), "a face elsewhere");
        let low = prism(&[[1.0, 1.0], [21.0, 1.0], [21.0, 19.0], [1.0, 19.0]], 20.0);
        check(FOUND, Some(&of(&low)), "a face along a part of the side");
        check(
            2e-5,
            Some(&of(&plate(21.0 - 2e-5))),
            "a gap above the widest",
        );
        check(
            5e-7,
            Some(&of(&plate(21.0 - 5e-7))),
            "a gap that SolidCraft closes itself",
        );
    }

    #[test]
    fn another_step_on_the_sketch_has_to_show_the_same_place() {
        let inner = 21.0 - FOUND;
        let rectangle = json!([{"kind": "loops", "outer": 0, "holes": []}]);
        let whole = json!([{"kind": "unresolved", "reason": "not read"}]);
        let moves = |second: &Value, after: &Value| {
            let model = model(FOUND, second, &json!([]));
            let source = stored_steps(&plate(inner), after);
            let (today, _) = written(&model, None);
            written(&model, Some(&source)).0 != today
        };
        // The second step makes faces of its own.
        let again = |side: f64| {
            let text = plate(side).to_string().replace("face#", "face#later-");
            serde_json::from_str::<Value>(&text).unwrap()
        };
        assert!(moves(&rectangle, &again(inner)));
        assert!(!moves(&rectangle, &again(21.0)));
        // It shows nothing when the face was there before it, or when its region is not known.
        assert!(!moves(&rectangle, &plate(inner)));
        assert!(!moves(&whole, &again(inner)));
    }

    #[test]
    fn a_dimension_that_holds_the_line_where_it_is_keeps_it_there() {
        let row = |key: u32, definition: Value| {
            json!({"id": format!("constraint{key}"), "sketch": "sketch", "active": true,
                "driving": true, "definition": definition})
        };
        let source = stored_steps(&plate(21.0 - FOUND), &plate(21.0 - FOUND));
        let changed = |constraints: &Value| {
            let model = model(FOUND, &Value::Null, constraints);
            let (out, _) = written(&model, Some(&source));
            let (today, _) = written(&model, None);
            let count = today["sketch"]["constraints"].as_array().unwrap().len();
            (out != today, count)
        };
        // An upright side stays upright when it moves, and the constraint stays with it.
        let upright = json!([row(1, json!({"kind": "vertical", "entity": "line2"}))]);
        let (moved, count) = changed(&upright);
        assert!(moved);
        assert!(count <= 1);
        let wide = json!([row(
            1,
            json!({"kind": "distance", "entities": ["line4", "line2"]})
        )]);
        let (moved, count) = changed(&wide);
        assert!(!moved);
        assert_eq!(count, 2);
        // A fixed line has no constraint of its own, and its neighbor ends on it.
        for line in ["line2", "line1"] {
            let fixed = json!([row(1, json!({"kind": "fixed", "entity": line}))]);
            assert!(!changed(&fixed).0, "{line}");
        }
    }

    /// The whole design: both regions swept 20 mm, then a block of 4 mm joined below, with the
    /// shape stored after each step.
    fn design(gap: f64) -> Model {
        use crate::testing::{cube, design_feature, designed};
        let inner = 21.0 - gap;
        let sketch_id = |n: u32| format!("test:design:sketch#{n}");
        let id = |n: u32, key: usize| format!("test:design:sketch-entity#{n}{key}");
        let xyz = |v: V3| json!({"x": v[0], "y": v[1], "z": v[2]});
        let sketch = |n: u32, origin: V3, x: V3, y: V3, z: V3| {
            json!({"id": sketch_id(n), "owner": format!("test:design:feature#{n}"),
                "name": format!("Sketch {n}"), "solve": {"status": "current"}, "loops": [],
                "native_options": {}, "source_settings": {},
                "plane": {"kind": "placed", "inputs": [], "after": [], "resolved_in": {},
                    "resolved": {"origin": xyz(origin), "x_axis": xyz(x), "y_axis": xyz(y),
                        "z_axis": xyz(z)}}})
        };
        let line = |n: u32, key: usize, a: P2, b: P2| {
            json!({"id": id(n, key), "sketch": sketch_id(n), "construction": false, "roles": [],
                "native_options": {}, "source_settings": {},
                "definition": {"kind": "free", "value": {"kind": "line", "value": {
                    "start": {"u": a[0], "v": a[1]}, "end": {"u": b[0], "v": b[1]}}}}})
        };
        let whole =
            |key: usize, reversed: bool| json!({"entity": id(1, key), "reversed": reversed});
        let part = |key: usize, index: u32, a: P2, b: P2| {
            json!({"entity": id(1, key), "reversed": false, "fragment": {"index": index,
                "count": 2, "ends": [{"u": a[0], "v": a[1]}, {"u": b[0], "v": b[1]}]}})
        };
        let region = |outer: Value| {
            json!({"target": {"kind": "sketch_region", "value": {"sketch": sketch_id(1),
                "region": {"outer": outer, "holes": []}}}})
        };
        let strip = region(json!([
            whole(3, true),
            part(6, 1, [inner, 19.0], [inner, 21.0]),
            whole(7, false),
            part(8, 0, [1.0, 21.0], [1.0, 19.0])
        ]));
        let rectangle = region(json!([
            whole(1, false),
            whole(2, false),
            whole(3, false),
            whole(4, false)
        ]));
        let block = json!({"target": {"kind": "sketch", "value": sketch_id(2)}});
        let sweep = |picks: Value, length: f64, boolean: Value| {
            json!({"kind": "extrude", "value": {
                "profile": {"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}},
                "direction": {"kind": "profile_normal"}, "origin": {"kind": "profile_plane"},
                "output": {"body": {"kind": "solid"}, "boolean": boolean},
                "span": {"kind": "between", "start": {"kind": "at_origin"},
                    "end": {"kind": "amount", "value": {"kind": "literal", "value": length}}},
                "native_options": {}, "source_settings": {}}})
        };
        let features = json!([
            design_feature(
                1,
                "Base",
                sweep(json!([strip, rectangle]), 20.0, json!({"kind": "new_body"}))
            ),
            design_feature(
                2,
                "Below",
                sweep(
                    json!([block]),
                    4.0,
                    json!({"kind": "apply", "op": {"kind": "join"}})
                )
            ),
        ]);
        let below = [[1.0, 0.0], [inner, 0.0], [inner, 20.0], [1.0, 20.0]];
        let mut lines = vec![
            line(1, 1, [1.0, 1.0], [21.0, 1.0]),
            line(1, 2, [21.0, 1.0], [21.0, 19.0]),
            line(1, 3, [21.0, 19.0], [1.0, 19.0]),
            line(1, 4, [1.0, 19.0], [1.0, 1.0]),
            line(1, 6, [inner, 1.0], [inner, 21.0]),
            line(1, 7, [inner, 21.0], [1.0, 21.0]),
            line(1, 8, [1.0, 21.0], [1.0, 1.0]),
        ];
        lines.extend((0..4).map(|k| line(2, k + 1, below[k], below[(k + 1) % 4])));
        let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let after = prism(
            &[[1.0, -3.0], [inner, -3.0], [inner, 21.0], [1.0, 21.0]],
            20.0,
        );
        let model = designed(cube(), vec![], vec![], vec![]);
        let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
        let scope = wire["design"]["scopes"][0]["definition"].clone();
        let state = |n: u32, records: &Value| {
            json!({"id": format!("test:design:evaluation#{n}"), "scope": scope,
                "status": "current",
                "of": {"kind": "state", "value": {"kind": "after", "value":
                    {"kind": "feature", "value": format!("test:design:feature#{n}")}}},
                "content": {"base": {"kind": "empty"}, "delta": {"records": records,
                    "removed": [], "names": [], "owners": {}, "members": {},
                    "instance_bodies": [], "poses": []}}})
        };
        let states = json!([state(1, &plate(inner)), state(2, &after)]);
        wire["geometry"] = after;
        let design = &mut wire["design"];
        design["evaluations"] = states;
        design["containers"][0]["value"]["members"] =
            json!([1, 2]
                .map(|n| json!({"kind": "feature", "value": format!("test:design:feature#{n}")})));
        design["features"] = features;
        design["sketches"] = json!([
            sketch(1, [0.0; 3], y, z, x),
            sketch(2, z, y, x, [0.0, 0.0, -1.0])
        ]);
        design["sketch_entities"] = Value::Array(lines);
        let ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
        Model {
            ir: ir.into(),
            ..model
        }
    }

    #[test]
    fn solidcraft_builds_one_face_on_a_side_drawn_twice() {
        let Some(cli) = std::env::var_os(crate::CLI_ENV).map(std::path::PathBuf::from) else {
            eprintln!("skipped: set {} to replay in SolidCraft", crate::CLI_ENV);
            return;
        };
        let version = crate::SolidCraftVersion::detected(&crate::Verification::With(cli.clone()));
        if version < crate::SolidCraftVersion::V0_69_0 {
            eprintln!("skipped: this replay needs SolidCraft 0.69 or newer");
            return;
        }
        // As found, and near the widest gap.
        for gap in [FOUND, 8e-6] {
            replay_one_face(&cli, gap);
        }
    }

    fn replay_one_face(cli: &std::path::Path, gap: f64) {
        use std::io::{Cursor, Read};

        use dutchman_core::Writer;

        let (mut bytes, mut report) = (Vec::new(), Report::default());
        crate::SolidCraftWriter::new()
            .target_version(Some(crate::SolidCraftVersion::V0_69_0))
            .verification(crate::Verification::Off)
            .write(&design(gap), &mut bytes, &mut report)
            .unwrap();
        let mut text = String::new();
        zip::ZipArchive::new(Cursor::new(&bytes))
            .unwrap()
            .by_name("document.json")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        let document: Value = serde_json::from_str(&text).unwrap();
        let steps = |kind: &str| -> Vec<Value> {
            let all = document["features"].as_array().unwrap().iter();
            all.filter(|step| step["type"] == kind).cloned().collect()
        };
        assert_eq!(steps("extrude").len(), 2, "{document}\n{report:?}");
        let noted = report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("drawn twice"));
        assert!(noted, "{report:?}");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("design.solidcraft");
        std::fs::write(&path, &bytes).unwrap();
        let run = |name: &str, script: &[Value]| {
            crate::verify::run_script_until(cli, None, dir.path(), name, &path, script).unwrap()
        };
        let inspect = json!({"command": "document.inspect", "params": {"measure": true}});
        let bodies = run("bodies", &[inspect])[0]["bodies"].clone();
        let bodies = bodies.as_array().unwrap();
        assert!(!bodies.is_empty());
        for body in bodies {
            let faces = json!({"command": "model.faces", "params": {"body": body["name"]}});
            let faces = run("faces", &[faces])[0]["faces"].clone();
            let side: Vec<f64> = faces
                .as_array()
                .unwrap()
                .iter()
                .filter(|face| {
                    face["plane_normal"][1]
                        .as_f64()
                        .is_some_and(|y| y.abs() > 0.99)
                })
                .filter(|face| face["point"][1].as_f64().is_some_and(|y| y > 20.0))
                .map(|face| face["area"].as_f64().unwrap())
                .collect();
            assert_eq!(side.len(), 1, "{side:?}\n{faces}");
            assert!((side[0] - 480.0).abs() < 1e-3, "{side:?}");
        }
    }
}
