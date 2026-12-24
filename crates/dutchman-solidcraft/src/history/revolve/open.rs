//! Revolves of open profiles: the profile is closed in the half plane of the axis that holds
//! it, on the stated material side. A cut closes against a helper rectangle that holds the body
//! measured around the axis, a join inside the material of an earlier body of revolution about
//! the same axis. The axis is an edge of both, so no region crosses it.
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use serde_json::{json, Value};

use super::super::extrude::open_join::{stored_frame, swept_heights};
use super::super::extrude::{self, operation};
use super::super::open_evidence::{self, Evidence, Turn};
use super::super::sketch::{cross, dot, number, p2, synthesized, unit, v3, COINCIDENT};
use super::super::{name, open_region, profile, Context};
use super::{angle_text, axis, turn, FULL_TURN};
use crate::tolerances::FACE_POSITION_MM;

type P = [f64; 2];
type V = [f64; 3];

/// Most curves of one profile, and most body points measured.
const CURVES: usize = 10_000;
const POINTS: usize = 1_000_000;

fn minus(a: V, b: V) -> V {
    std::array::from_fn(|i| a.get(i).copied().unwrap_or(0.0) - b.get(i).copied().unwrap_or(0.0))
}

/// A line in model space, with a unit direction.
#[derive(Clone, Copy)]
struct Line {
    origin: V,
    direction: V,
}

impl Line {
    fn read(value: Option<&Value>, direction: &str) -> Option<Self> {
        let value = value?;
        // The source states a vector as an object; a written feature states a list.
        let vector = |key: &str| -> Option<V> {
            let value = value.get(key)?;
            v3(Some(value)).or_else(|| serde_json::from_value(value.clone()).ok())
        };
        Some(Self {
            origin: vector("origin")?,
            direction: vector(direction).and_then(unit)?,
        })
    }

    /// How far `point` is along the line, and how far from it.
    fn measure(self, point: V) -> (f64, f64) {
        let offset = minus(point, self.origin);
        let along = dot(offset, self.direction);
        let across = cross(offset, self.direction);
        (along, dot(across, across).sqrt())
    }

    /// Whether `other` is this line, in either direction.
    fn is(self, other: Self) -> bool {
        let turned = cross(self.direction, other.direction);
        dot(turned, turned).sqrt() <= 1e-9 && self.measure(other.origin).1 <= COINCIDENT
    }
}

/// The axis in the coordinates of one sketch: `t` runs along it and `r` is the distance from
/// it, towards the side that holds the profile.
#[derive(Clone, Copy)]
struct Meridian {
    a: P,
    d: P,
    n: P,
}

impl Meridian {
    fn t(&self, p: P) -> f64 {
        (p[0] - self.a[0]) * self.d[0] + (p[1] - self.a[1]) * self.d[1]
    }

    fn r(&self, p: P) -> f64 {
        (p[0] - self.a[0]) * self.n[0] + (p[1] - self.a[1]) * self.n[1]
    }

    fn at(&self, t: f64, r: f64) -> P {
        [
            self.a[0] + self.d[0] * t + self.n[0] * r,
            self.a[1] + self.d[1] * t + self.n[1] * r,
        ]
    }

    /// The rectangle from the axis out to `size`, counterclockwise.
    fn corners(&self, size: Size) -> [P; 4] {
        let low = self.at(size.low, 0.0);
        let high = self.at(size.high, 0.0);
        let far_low = self.at(size.low, size.radius);
        let far_high = self.at(size.high, size.radius);
        if self.d[0] * self.n[1] - self.d[1] * self.n[0] > 0.0 {
            [low, high, far_high, far_low]
        } else {
            [low, far_low, far_high, high]
        }
    }

    /// The meridian of `axis` on the side of the sketch in `frame` that holds `entities`.
    fn holding(frame: (V, V, V), axis: Line, entities: &[Value]) -> Result<Self, String> {
        let (origin, x, y) = frame;
        let offset = minus(axis.origin, origin);
        let d = [dot(axis.direction, x), dot(axis.direction, y)];
        let mut meridian = Self {
            a: [dot(offset, x), dot(offset, y)],
            d,
            n: [-d[1], d[0]],
        };
        let (mut low, mut high) = (0.0_f64, 0.0_f64);
        for p in samples(entities, &meridian) {
            let r = meridian.r(p);
            low = low.min(r);
            high = high.max(r);
        }
        if low < -COINCIDENT && high > COINCIDENT {
            return Err("its open profile reaches both sides of the axis".to_owned());
        }
        if high <= COINCIDENT && low >= -COINCIDENT {
            return Err("its open profile has no curve off the axis".to_owned());
        }
        if low < -COINCIDENT {
            meridian.n = [d[1], -d[0]];
        }
        Ok(meridian)
    }
}

/// The part of a meridian half plane that holds a body: `low..high` along the axis and out to
/// `radius`.
#[derive(Clone, Copy, Debug)]
struct Size {
    low: f64,
    high: f64,
    radius: f64,
}

impl Size {
    const EMPTY: Self = Self {
        low: f64::INFINITY,
        high: f64::NEG_INFINITY,
        radius: 0.0,
    };

    fn include(&mut self, t: f64, r: f64) {
        self.low = self.low.min(t);
        self.high = self.high.max(t);
        self.radius = self.radius.max(r.abs());
    }

    fn padded(self, share: f64) -> Result<Self, String> {
        let pad = ((self.radius.max(self.high - self.low)) * share).max(1.0);
        let size = Self {
            low: self.low - pad,
            high: self.high + pad,
            radius: self.radius + pad,
        };
        if [size.low, size.high, size.radius]
            .iter()
            .all(|v| v.is_finite() && v.abs() < 1e9)
        {
            Ok(size)
        } else {
            Err("its body has no finite size around the axis".to_owned())
        }
    }
}

fn geometry_kind(row: &Value) -> Option<&str> {
    row.pointer("/geometry/kind").and_then(Value::as_str)
}

fn boundary(row: &&Value) -> bool {
    row.get("construction").and_then(Value::as_bool) != Some(true)
        && geometry_kind(row) != Some("point")
}

/// Points that bound the curves of `entities` along and across the meridian's axis.
fn samples(entities: &[Value], meridian: &Meridian) -> Vec<P> {
    let mut points = open_region::spline_poles(entities);
    for row in entities.iter().filter(boundary) {
        let g = row.get("geometry").unwrap_or(&Value::Null);
        match geometry_kind(row) {
            Some("line") => points.extend(["start", "end"].iter().filter_map(|k| p2(g.get(*k)))),
            Some(kind @ ("arc" | "circle")) => {
                let (Some([u, v]), Some(radius)) = (p2(g.get("center")), number(g.get("radius")))
                else {
                    continue;
                };
                let at = |angle: f64| [u + radius * angle.cos(), v + radius * angle.sin()];
                let ends = (kind == "arc")
                    .then(|| number(g.get("start_angle")).zip(number(g.get("end_angle"))))
                    .flatten();
                if let Some((start, end)) = ends {
                    points.extend([at(start), at(end)]);
                }
                let along = meridian.d[1].atan2(meridian.d[0]);
                for quarter in [0.0, FRAC_PI_2, PI, PI + FRAC_PI_2] {
                    let angle = along + quarter;
                    let inside = ends.is_none_or(|(start, end)| {
                        ((angle - start) * (end - start).signum()).rem_euclid(TAU)
                            <= (end - start).abs()
                    });
                    if inside {
                        points.push(at(angle));
                    }
                }
            }
            _ => {}
        }
    }
    points
}

/// The curves of a profile without the lines that lie on the axis: the axis closes the region
/// there.
fn off_axis(entities: &[Value], meridian: &Meridian) -> Vec<Value> {
    let on = |p: Option<P>| p.is_some_and(|p| meridian.r(p).abs() <= COINCIDENT);
    entities
        .iter()
        .filter(boundary)
        .filter(|row| {
            let g = row.get("geometry").unwrap_or(&Value::Null);
            geometry_kind(row) != Some("line") || !(on(p2(g.get("start"))) && on(p2(g.get("end"))))
        })
        .cloned()
        .collect()
}

fn entities_of(sketch: &str, ctx: &Context) -> Vec<Value> {
    ctx.arena("sketch_entities")
        .iter()
        .filter(|row| row.get("sketch").and_then(Value::as_str) == Some(sketch))
        .cloned()
        .collect()
}

/// The sketch of a profile reference, and whether the reference takes the whole of it.
fn profile_sketch(reference: Option<&Value>) -> Option<(&str, bool)> {
    let reference = profile::planar(reference?);
    let value = reference.get("value")?;
    match reference.get("kind").and_then(Value::as_str)? {
        "sketch" => Some((value.as_str()?, true)),
        "historical_faces" => None,
        _ => Some((value.get("sketch")?.as_str()?, false)),
    }
}

/// Whether the profile holds open chains, so that the stated side decides its material.
pub(super) fn applies(reference: Option<&Value>, ctx: &Context) -> Result<bool, String> {
    let Some((sketch, whole)) = profile_sketch(reference) else {
        return Ok(false);
    };
    let entities = entities_of(sketch, ctx);
    if !entities.iter().any(|row| boundary(&row)) || open_region::only_closed(&entities) {
        return Ok(false);
    }
    if whole {
        Ok(true)
    } else {
        Err("an open profile revolve of selected curves is not supported yet".to_owned())
    }
}

/// The region that a cut removes beside its open profile, inside the rectangle `size`. An end
/// arc runs on until it leaves `body` or meets the axis, and straight without a `body`.
fn enclose(
    entities: &[Value],
    meridian: &Meridian,
    size: Size,
    body: Option<Size>,
    side: Option<&str>,
) -> Result<open_region::Enclosure, String> {
    let clear = body
        .map(|body| open_region::Clear::beside(meridian.a, meridian.d, &meridian.corners(body)));
    let closed = open_region::enclose(entities, meridian.corners(size), clear, side)?;
    if closed.meeting.is_some() {
        return Err(
            "the two extensions of its open profile cross each other; not supported yet".to_owned(),
        );
    }
    Ok(closed)
}

/// Maps a solid revolve of an open profile with the stated material `side`.
pub(super) fn map(
    feature: &Value,
    definition: &Value,
    construction: &Value,
    side: &Value,
    ctx: &mut Context,
) -> Result<Value, String> {
    let op = match operation(definition.get("op"))? {
        op @ ("cut" | "join") => op,
        _ => return Err("an open profile revolve can only cut or join".to_owned()),
    };
    if !ctx.builds {
        return Err(
            "an open profile revolve needs a body before it, and no earlier feature builds one"
                .to_owned(),
        );
    }
    let (sketch_id, _) =
        profile_sketch(construction.get("profile")).ok_or("it has no profile sketch")?;
    if !ctx.sketches.contains_key(sketch_id) {
        return Err("its sketch is not an earlier mapped sketch".to_owned());
    }
    let entities = entities_of(sketch_id, ctx);
    if entities.len() > CURVES {
        return Err("its open profile exceeds the curve limit".to_owned());
    }
    let [origin, x, y, normal] =
        stored_frame(sketch_id, ctx).ok_or("its sketch plane is not resolved")?;
    let frame = (origin, x, y);
    let placed = axis(construction.get("axis"), normal, origin)?;
    let line = Line::read(Some(&placed), "dir").ok_or("its axis is malformed")?;
    let meridian = Meridian::holding(frame, line, &entities)?;
    let entities = off_axis(&entities, &meridian);

    let (mut angle, symmetric, other_side) = turn(construction.get("extent"), ctx)?;
    if other_side.is_some() {
        return Err(
            "unequal two-sided revolves of an open profile are not mapped yet (their sweep side is not proven)"
                .to_owned(),
        );
    }
    let mut bound = None;
    if !symmetric && TAU - angle.abs() > FULL_TURN {
        // SolidCraft's positive angle turns a profile towards the sketch normal.
        let [u, v] = meridian.n;
        let outward: V = std::array::from_fn(|i| {
            u * x.get(i).copied().unwrap_or(0.0) + v * y.get(i).copied().unwrap_or(0.0)
        });
        angle *= dot(cross(normal, line.direction), outward).signum();
        bound = ctx
            .bound_parameter(feature, angle.abs())
            .or_else(|| ctx.owned_parameter(feature, "AlongAngle", angle.abs()));
    }

    let side = side.as_str();
    let (rows, bounds, removed) = if op == "cut" {
        let (body, size) = estimate(feature, &meridian, line, frame, &entities, ctx)?;
        // The estimate can be far larger than the body. It does not decide that an arc stays
        // inside.
        let closed = enclose(&entities, &meridian, size, Some(body), side).or_else(|why| {
            if why == open_region::NEVER_LEAVES {
                enclose(&entities, &meridian, size, None, side).map_err(|_| why)
            } else {
                Err(why)
            }
        })?;
        let mut bounds = region_bounds(frame, line, size, &entities, side);
        if let Some(fields) = bounds.as_object_mut() {
            if closed.sized {
                fields.insert(extrude::UNMEASURED.to_owned(), json!(true));
            }
            // The source states that the cut takes every body, so it takes every piece.
            if extrude::takes_every_body(feature, definition, ctx) {
                fields.insert(crate::verify::ONE_SOURCE_BODY.to_owned(), json!(true));
            }
        }
        (closed.rows, Some(bounds), false)
    } else {
        let stored = [origin, x, y, normal];
        let turned = Turn {
            origin: line.origin,
            direction: line.direction,
            angle,
            symmetric,
        };
        let within = Evidence::read(definition)
            .corners
            .map(|corners| move |p| open_evidence::revolved(stored, turned, corners, p));
        let holds = within.as_ref().map(|within| within as &dyn Fn(P) -> bool);
        let (rows, removed) = join_rows(feature, line, &meridian, &entities, side, holds, ctx)?;
        (rows, None, removed)
    };
    let region = ctx.id();
    let (copy, _) = synthesized(region, "Open revolve region", frame, &rows)?;
    ctx.extra.push(copy);

    let id = ctx.id();
    ctx.builds = true;
    let mut out = json!({
        "id": id,
        "name": name(feature).map(str::to_owned).unwrap_or_else(|| format!("Revolve{id}")),
        "type": "revolve",
        "suppressed": false,
        "sketch": region,
        "profiles": {"type": "all"},
        "axis": placed,
        "angle": angle_text(angle, bound),
        "operation": op,
        "convention": "sketch_normal",
    });
    if let Some(fields) = out.as_object_mut() {
        if symmetric {
            fields.insert("symmetric".to_owned(), json!(true));
        }
        // The replay proves the helper region, and the source's result proves the side.
        fields.insert(extrude::OUTSIDE_RESULT.to_owned(), json!(true));
        fields.insert(extrude::SHAPE_RESULT.to_owned(), json!(true));
        if let Some(bounds) = bounds {
            fields.insert(extrude::OUTSIDE_BOUNDS.to_owned(), bounds);
        }
        if removed {
            fields.insert(extrude::EARLIER_REMOVAL.to_owned(), json!(true));
        }
    }
    if let Some(targets) = definition
        .get("targets")
        .filter(|selection| !selection.is_null())
    {
        let targets = super::super::modify::body_names(feature, targets, ctx).unwrap_or_default();
        if let Some(fields) = out.as_object_mut() {
            fields.insert(extrude::OUTSIDE_TARGETS.to_owned(), json!(targets));
        }
    }
    if op == "join" {
        Evidence::read(definition).mark(&mut out);
    }
    ctx.blends.push(extrude::result_only());
    Ok(out)
}

/// The size around the axis of everything the source states before the cut, and the rectangle
/// that also holds the profile. The replay of the
/// history measures the body itself and rebuilds a region that is too small.
fn estimate(
    feature: &Value,
    meridian: &Meridian,
    line: Line,
    frame: (V, V, V),
    entities: &[Value],
    ctx: &Context,
) -> Result<(Size, Size), String> {
    let refused = "its body has no bounded size around the axis";
    let mut points: Vec<V> = Vec::new();
    let positions = |records: &Value| -> Vec<V> {
        records
            .get("points")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|row| v3(row.get("position")))
            .collect()
    };
    if let (Some(states), Some(id)) = (ctx.states(), feature.get("id").and_then(Value::as_str)) {
        for body in states.consumed_by(id).iter().take(256) {
            if let Some(records) = states
                .records(&body.evaluation)
                .and_then(|records| serde_json::to_value(records.as_ref()).ok())
            {
                points.extend(positions(&records));
            }
        }
    }
    points.extend(positions(ctx.geometry));
    if ctx.sketches.len() > CURVES || ctx.arena("features").len() > CURVES {
        return Err(refused.to_owned());
    }
    for id in ctx.sketches.keys() {
        if let Some(part) =
            profile::sweep_enclosure(Some(&json!({"kind":"sketch","value":id})), ctx)
        {
            points.extend(part);
        }
        if points.len() > POINTS {
            return Err(refused.to_owned());
        }
    }
    // A stated sweep length can carry a sketch that far in any direction.
    let mut length: f64 = 0.0;
    for row in ctx.arena("features") {
        for side in ["side", "first", "second"] {
            if let Some(value) = number(
                super::super::operation(row)
                    .get("extent")
                    .and_then(|extent| extent.get(side))
                    .and_then(|side| side.pointer("/termination/length")),
            ) {
                length = length.max(value.abs());
            }
        }
    }
    let mut size = Size::EMPTY;
    for point in points {
        let (t, r) = line.measure(point);
        size.include(t - length, r + length);
        size.include(t + length, r + length);
    }
    let body = size;
    let (origin, x, y) = frame;
    for [u, v] in samples(entities, meridian) {
        let point: V = std::array::from_fn(|i| {
            origin.get(i).copied().unwrap_or(0.0)
                + u * x.get(i).copied().unwrap_or(0.0)
                + v * y.get(i).copied().unwrap_or(0.0)
        });
        let (t, r) = line.measure(point);
        size.include(t, r);
    }
    Ok((body, size.padded(0.25)?))
}

fn region_bounds(
    frame: (V, V, V),
    line: Line,
    size: Size,
    entities: &[Value],
    side: Option<&str>,
) -> Value {
    let (origin, x, y) = frame;
    json!({
        "origin": origin, "x": x, "y": y,
        "entities": entities,
        "open_side": side,
        "axis": {
            "origin": line.origin, "direction": line.direction,
            "low": size.low, "high": size.high, "radius": size.radius,
        },
    })
}

/// Whether the cut's helper region is one that this module made.
pub(crate) fn is_region(cut: &Value) -> bool {
    cut.get(extrude::OUTSIDE_BOUNDS)
        .is_some_and(|bounds| bounds.get("axis").is_some())
}

/// The corners of the boxes of `bodies`; `None` when one is not measured.
fn box_corners(bodies: &[crate::verify::Placed]) -> Option<Vec<V>> {
    let mut corners = Vec::new();
    for body in bodies {
        let (center, lengths) = (body.center?, body.lengths?);
        if center.iter().chain(&lengths).any(|v| !v.is_finite()) {
            return None;
        }
        for sx in [-0.5, 0.5] {
            for sy in [-0.5, 0.5] {
                for sz in [-0.5, 0.5] {
                    let signs = [sx, sy, sz];
                    corners.push(std::array::from_fn(|i| {
                        center.get(i).copied().unwrap_or(0.0)
                            + signs.get(i).copied().unwrap_or(0.0)
                                * lengths.get(i).copied().unwrap_or(0.0)
                    }));
                }
            }
        }
    }
    (!corners.is_empty()).then_some(corners)
}

/// Whether the region of the `axis` record of a cut holds every body; `None` when a body or
/// the record cannot be measured.
pub(crate) fn contains(axis: &Value, bodies: &[crate::verify::Placed]) -> Option<bool> {
    let line = Line::read(Some(axis), "direction")?;
    let low = number(axis.get("low"))?;
    let high = number(axis.get("high"))?;
    let radius = number(axis.get("radius"))?;
    Some(box_corners(bodies)?.into_iter().all(|corner| {
        let (t, r) = line.measure(corner);
        t - low >= FACE_POSITION_MM
            && high - t >= FACE_POSITION_MM
            && radius - r >= FACE_POSITION_MM
    }))
}

/// The largest distance from `line` that the boxes of `bodies` prove. The corners of a box can
/// be empty, the middle of a face line cannot. `None` for an axis across the box directions.
fn proven_radius(line: Line, bodies: &[crate::verify::Placed]) -> Option<f64> {
    let along = line.direction.iter().position(|v| v.abs() > 1.0 - 1e-12)?;
    let mut radius: f64 = 0.0;
    for body in bodies {
        let (center, lengths) = (body.center?, body.lengths?);
        for (i, ((c, o), length)) in center.iter().zip(line.origin).zip(lengths).enumerate() {
            if i != along {
                radius = radius.max((c - o).abs() + length / 2.0);
            }
        }
    }
    Some(radius)
}

/// Marks a region whose arcs leave the body only when the corners of its box are empty.
const EMPTY_CORNERS: &str = "empty_corners";

/// Whether the region of `cut` needs the source's own result to agree.
pub(crate) fn needs_result(cut: &Value) -> bool {
    cut.get(extrude::OUTSIDE_BOUNDS)
        .is_some_and(|bounds| bounds.get(EMPTY_CORNERS).is_some())
}

/// The region in `size` whose arcs leave `body`. An arc whose circle stays inside is refused.
fn leaving(
    entities: &[Value],
    meridian: &Meridian,
    size: Size,
    body: Size,
    side: Option<&str>,
) -> Result<Vec<Value>, String> {
    let closed = enclose(entities, meridian, size, Some(body), side)?;
    let inside = |p: &P| {
        let (t, r) = (meridian.t(*p), meridian.r(*p));
        t >= body.low - FACE_POSITION_MM
            && t <= body.high + FACE_POSITION_MM
            && r <= body.radius + FACE_POSITION_MM
    };
    if !closed.gap.is_empty() && closed.gap.iter().all(inside) {
        return Err(crate::verify::CIRCLE_INSIDE.to_owned());
    }
    Ok(closed.rows)
}

/// The region sketch of the cut with `bounds`, sized to the measured `bodies`.
pub(crate) fn rebuilt(
    sketch: u64,
    frame: (V, V, V),
    entities: &[Value],
    bounds: &Value,
    bodies: &[crate::verify::Placed],
) -> Result<Value, String> {
    let refused = "the open revolve region could not be rebuilt";
    let line = Line::read(bounds.get("axis"), "direction").ok_or(refused)?;
    let side = bounds.get("open_side").and_then(Value::as_str);
    let meridian = Meridian::holding(frame, line, entities)?;
    let mut size = Size::EMPTY;
    for corner in box_corners(bodies).ok_or(refused)? {
        let (t, r) = line.measure(corner);
        size.include(t, r);
    }
    let body = size;
    let (origin, x, y) = frame;
    for [u, v] in samples(entities, &meridian) {
        let point: V = std::array::from_fn(|i| {
            origin.get(i).copied().unwrap_or(0.0)
                + u * x.get(i).copied().unwrap_or(0.0)
                + v * y.get(i).copied().unwrap_or(0.0)
        });
        let (t, r) = line.measure(point);
        size.include(t, r);
    }
    let size = size.padded(0.01)?;
    let mut bounds = region_bounds(frame, line, size, entities, side);
    let rows = leaving(entities, &meridian, size, body, side).or_else(|why| {
        if why != open_region::NEVER_LEAVES && why != crate::verify::CIRCLE_INSIDE {
            return Err(why);
        }
        // A round body does not fill the corners of its box.
        let radius = proven_radius(line, bodies).ok_or_else(|| why.clone())?;
        let round = Size { radius, ..body };
        let rows = leaving(entities, &meridian, size, round, side).map_err(|_| why)?;
        if let Some(fields) = bounds.as_object_mut() {
            fields.insert(EMPTY_CORNERS.to_owned(), json!(true));
        }
        Ok(rows)
    })?;
    let (mut copy, _) = synthesized(sketch, "Open revolve region", frame, &rows)?;
    copy.as_object_mut()
        .ok_or(refused)?
        .insert(extrude::OUTSIDE_BOUNDS.to_owned(), bounds);
    Ok(copy)
}

/// The meridian section of the material that `base` put around `line`, in the coordinates of
/// the join's `meridian`: a full revolve about the same axis, or an extrude along the axis of
/// circles centered on it.
fn section(
    base: &Value,
    line: Line,
    meridian: &Meridian,
    ctx: &Context,
) -> Option<open_region::Region> {
    let op = super::super::operation(base);
    match super::super::operation_kind(base)? {
        "revolve" => {
            let construction = op.pointer("/construction/value")?;
            if op.pointer("/construction/kind")?.as_str()? != "resolved"
                || construction.get("solid") == Some(&Value::Bool(false))
                || !line.is(Line::read(construction.get("axis"), "direction")?)
                || super::sweep(construction.get("extent")).ok()?.0.abs() < TAU - FULL_TURN
            {
                return None;
            }
            let (source, true) = profile_sketch(construction.get("profile"))? else {
                return None;
            };
            let [origin, x, y, _] = stored_frame(source, ctx)?;
            let entities = entities_of(source, ctx);
            let own = Meridian::holding((origin, x, y), line, &entities).ok()?;
            open_region::Region::read(&entities, |p| meridian.at(own.t(p), own.r(p)))
        }
        "extrude" => {
            if op.get("solid") == Some(&Value::Bool(false))
                || !matches!(super::super::thin::map(base, ctx), Ok(None))
            {
                return None;
            }
            let (source, true) = profile_sketch(op.get("profile"))? else {
                return None;
            };
            let [origin, x, y, up] = stored_frame(source, ctx)?;
            let turned = cross(up, line.direction);
            if dot(turned, turned).sqrt() > 1e-9 {
                return None;
            }
            let (bottom, top) = swept_heights(op, up)?;
            let along = |height: f64| {
                let point: V = std::array::from_fn(|i| {
                    origin.get(i).copied().unwrap_or(0.0)
                        + height * up.get(i).copied().unwrap_or(0.0)
                });
                line.measure(point).0
            };
            let (from, to) = (along(bottom), along(top));
            let (low, high) = (from.min(to), from.max(to));
            let mut radii = Vec::new();
            for row in entities_of(source, ctx).iter().filter(boundary) {
                let g = row.get("geometry")?;
                if geometry_kind(row) != Some("circle") {
                    return None;
                }
                let [u, v] = p2(g.get("center"))?;
                let center: V = std::array::from_fn(|i| {
                    origin.get(i).copied().unwrap_or(0.0)
                        + u * x.get(i).copied().unwrap_or(0.0)
                        + v * y.get(i).copied().unwrap_or(0.0)
                });
                if line.measure(center).1 > COINCIDENT {
                    return None;
                }
                radii.push(number(g.get("radius")).filter(|r| *r > COINCIDENT)?);
            }
            if radii.is_empty() || radii.len() > 64 {
                return None;
            }
            radii.sort_by(|a, b| b.total_cmp(a));
            // Even-odd nesting: material lies between each pair of circles from the outside in.
            let mut rows = Vec::new();
            for pair in radii.chunks(2) {
                let outer = *pair.first()?;
                let inner = pair.get(1).copied().unwrap_or(0.0);
                let corners = [
                    meridian.at(low, inner),
                    meridian.at(high, inner),
                    meridian.at(high, outer),
                    meridian.at(low, outer),
                ];
                for ([u, v], [end_u, end_v]) in corners
                    .iter()
                    .copied()
                    .zip(corners.iter().copied().cycle().skip(1))
                {
                    rows.push(json!({"geometry":{"kind":"line",
                        "start":{"u":u,"v":v},"end":{"u":end_u,"v":end_v}}}));
                }
            }
            open_region::Region::read(&rows, |p| p)
        }
        _ => None,
    }
}

/// The rows of a join's region, closed inside the material of one earlier feature, and whether
/// a step in between can have removed some of that material again.
fn join_rows(
    feature: &Value,
    line: Line,
    meridian: &Meridian,
    entities: &[Value],
    side: Option<&str>,
    holds: Option<&dyn Fn(P) -> bool>,
    ctx: &Context,
) -> Result<(Vec<Value>, bool), String> {
    let refused = "an open profile revolve join needs an earlier full revolve about the same axis, or an extrude along it of circles centered on it, that holds its closing edge; not supported yet for this input";
    let ordinal = feature
        .get("ordinal")
        .and_then(Value::as_u64)
        .ok_or(refused)?;
    if ctx.arena("features").len() > CURVES {
        return Err(refused.to_owned());
    }
    let at = |row: &Value| row.get("ordinal").and_then(Value::as_u64);
    let earlier = |row: &&Value| at(row).is_some_and(|n| n < ordinal);
    let suppressed = |row: &Value| row.get("suppressed").and_then(Value::as_bool) == Some(true);
    let adds = |row: &Value| {
        matches!(
            super::super::operation(row)
                .get("op")
                .and_then(Value::as_str),
            None | Some("new_body" | "join")
        )
    };
    let mut reason = refused.to_owned();
    // With a stored box every closing that fits is read, to refuse two that differ.
    let mut fitting: Vec<(Vec<Value>, bool)> = Vec::new();
    for base in ctx.arena("features").iter().filter(earlier) {
        // A step that is not in the rebuilt history left no material to close against.
        let rebuilt = !suppressed(base)
            && base
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| ctx.feature_ids.contains_key(id));
        if !rebuilt || !adds(base) || super::super::operation(base).get("open_side").is_some() {
            continue;
        }
        let Some(region) = section(base, line, meridian, ctx) else {
            continue;
        };
        match open_evidence::enclose_join(entities, side, &region, holds) {
            Ok(rows) => {
                let removed = ctx.arena("features").iter().filter(earlier).any(|row| {
                    at(row) > at(base)
                        && !suppressed(row)
                        && !matches!(
                            super::super::operation_kind(row),
                            Some(
                                "sketch"
                                    | "datum_plane"
                                    | "datum_principal_plane"
                                    | "datum_offset_plane"
                            )
                        )
                        && !adds(row)
                });
                if holds.is_none() {
                    return Ok((rows, removed));
                }
                fitting.push((rows, removed));
            }
            Err(why) => reason = why,
        }
    }
    let Some((rows, removed)) = fitting.first() else {
        return Err(reason);
    };
    if fitting
        .iter()
        .any(|(other, _)| !open_evidence::same_region(rows, other))
    {
        return Err(open_evidence::TWO_CLOSINGS.to_owned());
    }
    // One of equal closings that no later step touched is enough.
    let removed = *removed && fitting.iter().all(|(_, removed)| *removed);
    Ok((rows.clone(), removed))
}

#[cfg(test)]
mod tests;
