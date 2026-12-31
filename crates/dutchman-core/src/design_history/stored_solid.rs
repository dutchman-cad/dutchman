//! Which points a body of a stored state holds. The answer comes from the exact planes,
//! cylinders, cones, lines and circles of the state. Any other surface or curve only has a box
//! around it: where that box could matter, the answer is that it is not known.
use std::collections::BTreeMap;

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::topology::{BodyKind, FaceLoops, Sense};
use cadmpeg_ir::transform::Transform;
use serde_json::Value;

use super::json::vector;
use super::sketch::cells::Outline;

pub(super) type V = [f64; 3];

/// Points this close, in millimeters, are not told apart.
const NEAR: f64 = 1e-5;
/// Added around the box of a surface whose exact shape is not read.
const LOOSE: f64 = 0.05;
const MAX_FACES: usize = 20_000;
/// How many directions are tried to tell whether a point is inside a body.
const RAYS: i32 = 24;
const TURN: f64 = std::f64::consts::TAU;

pub(super) fn dot(a: V, b: V) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
pub(super) fn sub(a: V, b: V) -> V {
    let ([a, b, c], [x, y, z]) = (a, b);
    [a - x, b - y, c - z]
}
/// `a` moved by `by` along `way`.
pub(super) fn along(a: V, way: V, by: f64) -> V {
    let ([a, b, c], [x, y, z]) = (a, way);
    [a + x * by, b + y * by, c + z * by]
}
pub(super) fn cross(a: V, b: V) -> V {
    let ([a, b, c], [x, y, z]) = (a, b);
    [b * z - c * y, c * x - a * z, a * y - b * x]
}
pub(super) fn norm(a: V) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: V) -> Option<V> {
    let size = norm(a);
    (size.is_finite() && size > 1e-9).then(|| a.map(|x| x / size))
}

/// A box, as its two corners.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds(V, V);

impl Bounds {
    fn of(points: &[V]) -> Option<Self> {
        let first = *points.first()?;
        let mut out = Self(first, first);
        for p in points {
            out = out.with(Self(*p, *p));
        }
        out.0
            .iter()
            .chain(&out.1)
            .all(|x| x.is_finite())
            .then_some(out)
    }
    fn with(self, other: Self) -> Self {
        let pick = |a: V, b: V, by: fn(f64, f64) -> f64| {
            let ([a, b, c], [x, y, z]) = (a, b);
            [by(a, x), by(b, y), by(c, z)]
        };
        Self(
            pick(self.0, other.0, f64::min),
            pick(self.1, other.1, f64::max),
        )
    }
    fn grown(self, by: f64) -> Self {
        Self(self.0.map(|x| x - by), self.1.map(|x| x + by))
    }
    fn corners(self) -> Vec<V> {
        let ([a, b, c], [x, y, z]) = (self.0, self.1);
        let mut out = Vec::with_capacity(8);
        for i in [a, x] {
            for j in [b, y] {
                for k in [c, z] {
                    out.push([i, j, k]);
                }
            }
        }
        out
    }
    /// The box around a circle or a disk.
    fn round(center: V, axis: V, radius: f64) -> Self {
        let half = axis.map(|a| radius.abs() * (1. - a * a).max(0.).sqrt());
        Self(sub(center, half), along(center, half, 1.))
    }
    /// Whether the segment from `p` along the unit vector `way` can enter the box.
    fn met(self, p: V, way: V, far: f64) -> bool {
        let grown = self.grown(NEAR);
        let (mut from, mut to) = (0_f64, far);
        for (((at, step), low), high) in p.iter().zip(way).zip(grown.0).zip(grown.1) {
            if step.abs() <= 1e-12 {
                if *at < low || *at > high {
                    return false;
                }
                continue;
            }
            let (a, b) = ((low - at) / step, (high - at) / step);
            from = from.max(a.min(b));
            to = to.min(a.max(b));
        }
        from <= to
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Shape {
    Line(V, V),
    /// Center, axis, the direction of angle zero, radius, and the angles it runs between.
    Arc(V, V, V, f64, f64, f64),
    /// A curve only compared for being the same, with its ends and a box around it.
    Other(Value, Vec<V>, Option<Bounds>),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Edge(Shape);

impl Edge {
    fn read(row: &Value, curves: &BTreeMap<&str, Value>, vertices: &BTreeMap<&str, V>) -> Self {
        let ends: Vec<V> = ["/ends/start", "/ends/end"]
            .iter()
            .filter_map(|key| vertices.get(row.pointer(key)?.as_str()?).copied())
            .collect();
        let stated = row
            .pointer("/carrier/curve")
            .and_then(Value::as_str)
            .and_then(|id| curves.get(id));
        let exact = || -> Option<Shape> {
            let geometry = stated?;
            if geometry.get("kind")?.as_str()? != "solved" {
                return None;
            }
            let curve = geometry.get("value")?;
            match curve.get("kind")?.as_str()? {
                "line" => {
                    let [a, b] = ends.as_slice() else { return None };
                    let way = unit(sub(*b, *a))?;
                    let origin = vector(curve.get("origin")?)?;
                    let direction = unit(vector(curve.get("direction")?)?)?;
                    (norm(cross(way, direction)) <= 1e-6
                        && norm(cross(sub(*a, origin), direction)) <= NEAR)
                        .then_some(Shape::Line(*a, *b))
                }
                "circle" => {
                    let center = vector(curve.get("center")?)?;
                    let axis = unit(vector(curve.get("axis")?)?)?;
                    let zero = unit(vector(curve.get("ref_direction")?)?)?;
                    let radius = curve.get("radius")?.as_f64()?;
                    let (from, to) = match row.pointer("/carrier/param_range") {
                        Some(range) => {
                            let [from, to] = range.as_array()?.as_slice() else {
                                return None;
                            };
                            (from.as_f64()?, to.as_f64()?)
                        }
                        // A whole circle with no vertex needs no range.
                        None if ends.is_empty() => (0., TURN),
                        None => return None,
                    };
                    if !(radius > NEAR && to > from && to - from <= TURN + 1e-9)
                        || dot(axis, zero).abs() > 1e-6
                    {
                        return None;
                    }
                    let shape = Shape::Arc(center, axis, zero, radius, from, to);
                    // The range and the vertices must describe the same arc.
                    let known = Edge(shape.clone());
                    let met = [known.at(0.)?, known.at(1.)?];
                    (ends.is_empty()
                        || ends
                            .iter()
                            .zip(met)
                            .all(|(p, q)| norm(sub(*p, q)) <= 10. * NEAR))
                    .then_some(shape)
                }
                _ => None,
            }
        };
        Self(exact().unwrap_or_else(|| {
            let bounds = stated.and_then(shape_bounds);
            Shape::Other(stated.cloned().unwrap_or(Value::Null), ends, bounds)
        }))
    }

    /// An edge as the samples of an input state give it.
    fn sampled(sample: &Value) -> Option<Self> {
        let (start, end) = (vector(sample.get("start")?)?, vector(sample.get("end")?)?);
        let mut row = serde_json::json!({"ends": {"start": "start", "end": "end"},
            "carrier": {"curve": "curve"}});
        let curve = if sample.get("curve_kind").and_then(Value::as_str) == Some("line") {
            serde_json::json!({"kind": "line", "origin": start, "direction": sub(end, start)})
        } else {
            let carrier = sample.get("carrier")?;
            row.get_mut("carrier")?
                .as_object_mut()?
                .insert("param_range".to_owned(), carrier.get("range")?.clone());
            carrier.get("curve")?.clone()
        };
        let curve = serde_json::json!({"kind": "solved", "value": curve});
        Some(Self::read(
            &row,
            &BTreeMap::from([("curve", curve)]),
            &BTreeMap::from([("start", start), ("end", end)]),
        ))
    }

    /// The point at `part` of the way along an exact edge.
    pub(super) fn at(&self, part: f64) -> Option<V> {
        match &self.0 {
            Shape::Line(a, b) => Some(along(*a, sub(*b, *a), part)),
            Shape::Arc(center, axis, zero, radius, from, to) => {
                let angle = from + (to - from) * part;
                let side = cross(*axis, *zero);
                Some(along(
                    along(*center, *zero, radius * angle.cos()),
                    side,
                    radius * angle.sin(),
                ))
            }
            Shape::Other(..) => None,
        }
    }

    fn bounds(&self) -> Option<Bounds> {
        match &self.0 {
            Shape::Line(a, b) => Bounds::of(&[*a, *b]),
            Shape::Arc(center, axis, _, radius, ..) => Some(Bounds::round(*center, *axis, *radius)),
            Shape::Other(_, _, bounds) => *bounds,
        }
    }

    /// Whether this edge runs in the plane through `origin` across `normal`; `None` when it
    /// may and its curve is not read.
    pub(super) fn in_plane(&self, origin: V, normal: V) -> Option<bool> {
        let on = |p: V| dot(sub(p, origin), normal).abs() <= NEAR;
        if let Shape::Other(_, ends, bounds) = &self.0 {
            if ends.iter().any(|p| !on(*p)) {
                return Some(false);
            }
            let clear = bounds.is_some_and(|bounds| {
                let sides: Vec<f64> = bounds
                    .corners()
                    .into_iter()
                    .map(|p| dot(sub(p, origin), normal))
                    .collect();
                sides.iter().all(|x| *x > NEAR) || sides.iter().all(|x| *x < -NEAR)
            });
            return clear.then_some(false);
        }
        Some((0..=4).all(|k| self.at(f64::from(k) / 4.).is_some_and(on)))
    }
}

/// Every point a stored free-form or curved shape's own numbers reach, as a box.
fn shape_bounds(geometry: &Value) -> Option<Bounds> {
    let solved = if geometry.get("kind")?.as_str()? == "solved" {
        geometry.get("value")?
    } else {
        geometry
            .pointer("/value/cache")
            .or_else(|| geometry.get("cache"))?
    };
    let number = |key: &str| solved.get(key).and_then(Value::as_f64);
    let point = |key: &str| solved.get(key).and_then(vector);
    let cube = |center: V, by: f64| Bounds(center, center).grown(by.abs());
    let bounds = match solved.get("kind")?.as_str()? {
        "sphere" => cube(point("center")?, number("radius")?),
        "torus" => cube(
            point("center")?,
            number("major_radius")?.abs() + number("minor_radius")?.abs(),
        ),
        "circle" => Bounds::round(point("center")?, unit(point("axis")?)?, number("radius")?),
        "ellipse" => cube(point("center")?, number("major_radius")?),
        // A spline stays within its control points while every weight is positive.
        "nurbs" => {
            let mut points = Vec::new();
            control_points(solved.get("poles")?, &mut points, 0)?;
            Bounds::of(&points)?
        }
        _ => return None,
    };
    let Bounds(low, high) = bounds;
    low.iter()
        .chain(&high)
        .all(|x| x.is_finite())
        .then(|| bounds.grown(LOOSE))
}

fn control_points(value: &Value, out: &mut Vec<V>, depth: usize) -> Option<()> {
    if depth > 8 {
        return None;
    }
    if let Some(p) = vector(value) {
        out.push(p);
        // A weight may be stated beside the coordinates.
        return value
            .get("weight")
            .is_none_or(|w| w.as_f64().is_some_and(|w| w > 0.))
            .then_some(());
    }
    match value {
        Value::Array(items) => {
            for item in items {
                control_points(item, out, depth + 1)?;
            }
        }
        Value::Object(fields) => {
            for (key, item) in fields {
                if key.contains("weight") {
                    if !positive(item, 0) {
                        return None;
                    }
                } else {
                    control_points(item, out, depth + 1)?;
                }
            }
        }
        _ => {}
    }
    Some(())
}

fn positive(value: &Value, depth: usize) -> bool {
    match value {
        Value::Array(items) => depth < 8 && items.iter().all(|item| positive(item, depth + 1)),
        other => other.as_f64().is_some_and(|w| w > 0.),
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Surface {
    /// A point, the two directions of its coordinates, and the normal.
    Plane(V, V, V, V),
    /// A point on the axis, the axis, the radius there, and how much it grows per millimeter
    /// along the axis: nothing for a cylinder.
    Turned(V, V, f64, f64),
    Other(Value),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Face {
    surface: Surface,
    reversed: bool,
    edges: Vec<Edge>,
    bounds: Option<Bounds>,
}

impl Face {
    fn read(geometry: Option<&Value>, reversed: bool, edges: Vec<Edge>, whole: bool) -> Self {
        let surface = geometry
            .filter(|_| whole)
            .and_then(exact_surface)
            .unwrap_or_else(|| Surface::Other(geometry.cloned().unwrap_or(Value::Null)));
        let joined = || {
            edges
                .iter()
                .map(Edge::bounds)
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .reduce(Bounds::with)
        };
        let bounds = match &surface {
            Surface::Plane(..) => joined(),
            Surface::Turned(origin, axis, radius, grows) => joined().and_then(|bounds| {
                let heights: Vec<f64> = edges
                    .iter()
                    .flat_map(|edge| edge_heights(edge, *origin, *axis, bounds))
                    .collect();
                let low = heights.iter().copied().fold(f64::INFINITY, f64::min);
                let high = heights.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                (low.is_finite() && high.is_finite()).then(|| {
                    let disk =
                        |h: f64| Bounds::round(along(*origin, *axis, h), *axis, radius + grows * h);
                    disk(low).with(disk(high))
                })
            }),
            Surface::Other(geometry) => shape_bounds(geometry).filter(|_| whole),
        };
        Self {
            surface,
            reversed,
            edges,
            bounds,
        }
    }

    /// A face of a sampled input state, with the edges its samples give in full. `None` when
    /// the state does not state its surface or an edge once.
    pub(super) fn sampled(state: &Value, id: &str) -> Option<Self> {
        let rows = |key: &str| {
            state
                .get(key)
                .and_then(Value::as_array)
                .filter(|rows| rows.len() <= MAX_FACES)
        };
        let of_face = |row: &&Value| row.get("face").and_then(Value::as_str) == Some(id);
        let mut geometry = rows("face_geometry")?.iter().filter(of_face);
        let row = geometry.next().filter(|_| geometry.next().is_none())?;
        let mut edges = Vec::new();
        for sample in rows("edge_geometry")? {
            // An edge that two sides of one face share is listed, and bounds it, twice.
            let sides = sample
                .get("faces")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|face| face.as_str() == Some(id))
                .count();
            if sides > 0 {
                let edge = Edge::sampled(sample)?;
                edges.extend(std::iter::repeat_n(edge, sides));
            }
        }
        if edges.is_empty() {
            return None;
        }
        let geometry = serde_json::json!({"kind": "solved", "value": row.get("surface")?});
        Some(Self::read(
            Some(&geometry),
            row.get("reversed").and_then(Value::as_bool)?,
            edges,
            true,
        ))
    }

    /// The boundary of a planar face in its own coordinates.
    fn outline(&self) -> Option<Outline> {
        let Surface::Plane(origin, u, v, normal) = &self.surface else {
            return None;
        };
        let flat = |p: V| {
            let d = sub(p, *origin);
            (dot(d, *u), dot(d, *v))
        };
        let mut out = Outline::default();
        for edge in &self.edges {
            match &edge.0 {
                Shape::Line(a, b) => out.line(flat(*a), flat(*b)),
                Shape::Arc(center, axis, zero, radius, from, to) => {
                    let side = dot(*axis, *normal);
                    if side.abs() < 1. - 1e-9 {
                        return None;
                    }
                    let zero = (dot(*zero, *u), dot(*zero, *v));
                    let zero = zero.1.atan2(zero.0);
                    let start = if side > 0. { zero + from } else { zero - to };
                    out.arc(flat(*center), *radius, start, to - from);
                }
                Shape::Other(_, _, bounds) => {
                    let corners: Vec<_> = (*bounds)?.corners().into_iter().map(flat).collect();
                    let (mut low, mut high) = (*corners.first()?, *corners.first()?);
                    for p in corners {
                        low = (low.0.min(p.0), low.1.min(p.1));
                        high = (high.0.max(p.0), high.1.max(p.1));
                    }
                    out.unread(low, high);
                }
            }
        }
        Some(out)
    }

    /// Which side of this face the body lies on at `p`, when the face lies in the plane
    /// through `p` across `way`: whether it is the side `way` points to. `Some(None)` when the
    /// face does not cover `p`; `None` when that is not known.
    fn covers(&self, p: V, way: V) -> Option<Option<bool>> {
        let Surface::Plane(origin, u, v, normal) = &self.surface else {
            return Some(None);
        };
        let d = sub(p, *origin);
        if norm(cross(*normal, way)) > 1e-6 || dot(d, *normal).abs() > NEAR {
            return Some(None);
        }
        let outward = dot(*normal, way) * if self.reversed { -1. } else { 1. };
        Some(
            self.outline()?
                .inside((dot(d, *u), dot(d, *v)))?
                .then_some(outward < 0.),
        )
    }

    /// Whether `p` lies on this face, within `tolerance`.
    pub(super) fn touches(&self, p: V, tolerance: f64) -> Option<bool> {
        if self.bounds.is_some_and(|bounds| {
            let Bounds(low, high) = bounds.grown(tolerance);
            p.iter().zip(low).any(|(x, low)| *x < low)
                || p.iter().zip(high).any(|(x, high)| *x > high)
        }) {
            return Some(false);
        }
        match &self.surface {
            Surface::Other(_) => None,
            Surface::Plane(origin, u, v, normal) => {
                let d = sub(p, *origin);
                if dot(d, *normal).abs() > tolerance {
                    return Some(false);
                }
                let outline = self.outline()?;
                let flat = (dot(d, *u), dot(d, *v));
                if outline.on_a_curve(flat, tolerance) {
                    return Some(true);
                }
                outline.inside(flat)
            }
            Surface::Turned(origin, axis, radius, grows) => {
                let d = sub(p, *origin);
                let height = dot(d, *axis);
                let wide = radius + grows * height;
                if (norm(along(d, *axis, -height)) - wide).abs() > tolerance || wide <= NEAR {
                    return Some(false);
                }
                self.holds_on_turned(p, height)
            }
        }
    }

    /// How often the segment from `p` along the unit vector `way` crosses this face.
    fn crossed(&self, p: V, way: V, far: f64) -> Option<usize> {
        if self.bounds.is_some_and(|bounds| !bounds.met(p, way, far)) {
            return Some(0);
        }
        match &self.surface {
            Surface::Other(_) => None,
            Surface::Plane(origin, u, v, normal) => {
                let slope = dot(way, *normal);
                let off = dot(sub(p, *origin), *normal);
                if slope.abs() <= 1e-6 {
                    return ((off.abs() - far * slope.abs()) > NEAR).then_some(0);
                }
                let at = -off / slope;
                if at < -NEAR || at > far + NEAR {
                    return Some(0);
                }
                if at < NEAR || at > far - NEAR {
                    return None;
                }
                let hit = sub(along(p, way, at), *origin);
                let inside = self.outline()?.inside((dot(hit, *u), dot(hit, *v)))?;
                Some(usize::from(inside))
            }
            Surface::Turned(origin, axis, radius, grows) => {
                let from = sub(p, *origin);
                let (height, rise) = (dot(from, *axis), dot(way, *axis));
                let (off, turn) = (along(from, *axis, -height), along(way, *axis, -rise));
                let wide = radius + grows * height;
                let a = dot(turn, turn) - grows * grows * rise * rise;
                let b = dot(off, turn) - wide * grows * rise;
                let c = dot(off, off) - wide * wide;
                if a.abs() <= 1e-9 {
                    return None;
                }
                let root = b * b - a * c;
                if root < 0. {
                    // Missing by less than a rounding is not a proved miss.
                    return (root < -1e-9 * (b * b).max(1.)).then_some(0);
                }
                let root = root.sqrt();
                let hits = [(-b - root) / a, (-b + root) / a];
                if (2. * root / a).abs() <= 1e-3 {
                    return None;
                }
                let mut count = 0;
                for at in hits {
                    if at < -NEAR || at > far + NEAR {
                        continue;
                    }
                    if at < NEAR || at > far - NEAR {
                        return None;
                    }
                    let height = height + rise * at;
                    let wide = radius + grows * height;
                    if wide <= NEAR {
                        // The other half of the cone, or its tip.
                        if wide < -NEAR {
                            continue;
                        }
                        return None;
                    }
                    let hit = along(p, way, at);
                    count += usize::from(self.holds_on_turned(hit, height)?);
                }
                Some(count)
            }
        }
    }

    /// Whether a point of a cylinder or cone lies within this face: how often its boundary is
    /// crossed on the straight way from there along the surface, away from the tip.
    fn holds_on_turned(&self, p: V, height: f64) -> Option<bool> {
        let Surface::Turned(origin, axis, radius, grows) = &self.surface else {
            return None;
        };
        let wide = radius + grows * height;
        let out = along(sub(p, *origin), *axis, -dot(sub(p, *origin), *axis)).map(|x| x / wide);
        let at_height = |h: f64| along(along(*origin, *axis, h), out, radius + grows * h);
        let heights: Vec<f64> = self
            .bounds?
            .corners()
            .into_iter()
            .map(|p| dot(sub(p, *origin), *axis))
            .collect();
        let sides: &[f64] = if *grows > 0. {
            &[1.]
        } else if *grows < 0. {
            &[-1.]
        } else {
            &[1., -1.]
        };
        for side in sides {
            let last = heights
                .iter()
                .map(|h| h * side)
                .fold(height * side, f64::max)
                * side
                + side;
            let (start, end) = (at_height(height), at_height(last));
            let Some(way) = unit(sub(end, start)) else {
                continue;
            };
            let far = norm(sub(end, start));
            let count = || -> Option<usize> {
                let mut count = 0;
                for edge in &self.edges {
                    match &edge.0 {
                        Shape::Line(a, b) => {
                            // A line on this surface runs along it, so it is this way or clear.
                            let clear = [a, b].into_iter().any(|q| {
                                let h = dot(sub(*q, *origin), *axis);
                                norm(sub(*q, at_height(h))) > 10. * NEAR
                            });
                            if !clear {
                                return None;
                            }
                        }
                        Shape::Arc(center, turn, _, round, ..)
                            if norm(cross(*turn, *axis)) <= 1e-6
                                && norm(cross(sub(*center, *origin), *axis)) <= NEAR =>
                        {
                            let h = dot(sub(*center, *origin), *axis);
                            if (radius + grows * h - round).abs() > 10. * NEAR {
                                return None;
                            }
                            let q = at_height(h);
                            let held = edge.arc_holds(q)?;
                            if (h - height).abs() <= NEAR && held {
                                return None;
                            }
                            count += usize::from(held && (h - height) * side > 0.);
                        }
                        _ => {
                            if edge.bounds()?.met(start, way, far) {
                                return None;
                            }
                        }
                    }
                }
                Some(count)
            };
            if let Some(count) = count() {
                return Some(count % 2 == 1);
            }
        }
        None
    }
}

impl Edge {
    /// Whether a point of this arc's circle lies on the arc, or `None` at its ends.
    fn arc_holds(&self, p: V) -> Option<bool> {
        let Shape::Arc(center, axis, zero, _, from, to) = &self.0 else {
            return None;
        };
        if to - from >= TURN - 1e-9 {
            return Some(true);
        }
        if [0., 1.]
            .into_iter()
            .any(|end| self.at(end).is_none_or(|q| norm(sub(p, q)) <= 10. * NEAR))
        {
            return None;
        }
        let d = sub(p, *center);
        let angle = dot(d, cross(*axis, *zero)).atan2(dot(d, *zero));
        Some((angle - from).rem_euclid(TURN) < to - from)
    }
}

fn edge_heights(edge: &Edge, origin: V, axis: V, all: Bounds) -> Vec<f64> {
    let height = |p: V| dot(sub(p, origin), axis);
    match &edge.0 {
        Shape::Line(a, b) => vec![height(*a), height(*b)],
        Shape::Arc(center, turn, _, radius, ..) => {
            let by = radius * (1. - dot(*turn, axis).powi(2)).max(0.).sqrt();
            vec![height(*center) - by, height(*center) + by]
        }
        Shape::Other(..) => edge
            .bounds()
            .unwrap_or(all)
            .corners()
            .into_iter()
            .map(height)
            .collect(),
    }
}

fn exact_surface(geometry: &Value) -> Option<Surface> {
    if geometry.get("kind")?.as_str()? != "solved" {
        return None;
    }
    let solved = geometry.get("value")?;
    let point = |key: &str| solved.get(key).and_then(vector);
    let number = |key: &str| solved.get(key).and_then(Value::as_f64);
    match solved.get("kind")?.as_str()? {
        "plane" => {
            let normal = unit(point("normal")?)?;
            let u = point("u_axis")?;
            let u = unit(along(u, normal, -dot(u, normal)))?;
            Some(Surface::Plane(
                point("origin")?,
                u,
                cross(normal, u),
                normal,
            ))
        }
        "cylinder" => {
            let radius = number("radius")?;
            (radius > NEAR).then_some(Surface::Turned(
                point("origin")?,
                unit(point("axis")?)?,
                radius,
                0.,
            ))
        }
        "cone" => {
            let grows = number("half_angle")?.tan();
            if !grows.is_finite()
                || grows.abs() < 1e-9
                || (number("ratio").unwrap_or(1.) - 1.).abs() > 1e-9
            {
                return None;
            }
            Some(Surface::Turned(
                point("origin")?,
                unit(point("axis")?)?,
                number("radius")?,
                grows,
            ))
        }
        _ => None,
    }
}

/// A solid body of a stored state.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Solid {
    faces: BTreeMap<String, Face>,
    /// Where the state places the body, when that is not where its geometry already lies.
    placed: Option<Transform>,
}

impl Solid {
    /// The solids of a state, by id. `None` when a body is not stated in full.
    pub(super) fn read(records: &Topology) -> Option<BTreeMap<String, Self>> {
        if records.faces.len() > MAX_FACES || records.edges.len() > 8 * MAX_FACES {
            return None;
        }
        let surfaces: BTreeMap<&str, Value> = records
            .surfaces
            .iter()
            .filter_map(|row| Some((row.id.as_str(), json(&row.geometry)?)))
            .collect();
        let curves: BTreeMap<&str, Value> = records
            .curves
            .iter()
            .filter_map(|row| Some((row.id.as_str(), json(&row.geometry)?)))
            .collect();
        let points: BTreeMap<&str, V> = records
            .points
            .iter()
            .filter_map(|row| Some((row.id.as_str(), vector(&json(&row.position())?)?)))
            .collect();
        let vertices: BTreeMap<&str, V> = records
            .vertices
            .iter()
            .filter_map(|row| Some((row.id.as_str(), *points.get(row.point.as_str())?)))
            .collect();
        let edges: BTreeMap<&str, Edge> = records
            .edges
            .iter()
            .filter_map(|row| Some((row.id.as_str(), Edge::read(&json(row)?, &curves, &vertices))))
            .collect();
        let coedges: BTreeMap<&str, &cadmpeg_ir::topology::Coedge> = records
            .coedges
            .iter()
            .map(|row| (row.id.as_str(), row))
            .collect();
        let loops: BTreeMap<&str, &cadmpeg_ir::topology::Loop> = records
            .loops
            .iter()
            .map(|row| (row.id.as_str(), row))
            .collect();
        let bodies: BTreeMap<&str, &str> = records
            .regions
            .iter()
            .map(|region| (region.id.as_str(), region.body.as_str()))
            .collect();
        if records
            .regions
            .iter()
            .any(|region| region.unstated.is_some())
            || records.shells.iter().any(|shell| shell.unstated.is_some())
        {
            return None;
        }
        let shells: BTreeMap<&str, &str> = records
            .shells
            .iter()
            .filter_map(|shell| Some((shell.id.as_str(), *bodies.get(shell.region.as_str())?)))
            .collect();
        let mut out = BTreeMap::new();
        for body in &records.bodies {
            if body.kind != BodyKind::Solid {
                continue;
            }
            if body.unstated.is_some() {
                return None;
            }
            out.insert(
                body.id.as_str().to_owned(),
                Self {
                    faces: BTreeMap::new(),
                    placed: body.transform.filter(|at| *at != Transform::identity()),
                },
            );
        }
        for face in &records.faces {
            let Some(solid) = shells
                .get(face.shell.as_str())
                .and_then(|body| out.get_mut(*body))
            else {
                continue;
            };
            let mut whole = matches!(
                face.loops,
                FaceLoops::Unspecified { .. } | FaceLoops::Classified { .. }
            );
            let mut bounded = Vec::new();
            for id in face.loops.stated() {
                let Some(ring) = loops.get(id.as_str()) else {
                    whole = false;
                    continue;
                };
                for id in ring.coedges() {
                    let edge = coedges
                        .get(id.as_str())
                        .filter(|coedge| coedge.use_curve.is_none())
                        .and_then(|coedge| edges.get(coedge.edge.as_str()));
                    match edge {
                        Some(edge) => bounded.push(edge.clone()),
                        None => whole = false,
                    }
                }
            }
            solid.faces.insert(
                face.id.as_str().to_owned(),
                Face::read(
                    surfaces.get(face.surface.as_str()),
                    face.sense == Sense::Reversed,
                    bounded,
                    whole,
                ),
            );
        }
        out.retain(|_, solid| !solid.faces.is_empty());
        Some(out)
    }

    /// Whether a state says of any solid where it is placed, even if that moves nothing.
    pub(super) fn any_placed(records: &Topology) -> bool {
        records
            .bodies
            .iter()
            .any(|body| body.kind == BodyKind::Solid && body.transform.is_some())
    }

    /// Whether the state moves the body away from its geometry, which is all that is read here.
    pub(super) fn is_placed(&self) -> bool {
        self.placed.is_some()
    }

    pub(super) fn faces(&self) -> impl Iterator<Item = &Face> {
        self.faces.values()
    }

    pub(super) fn edges(&self) -> impl Iterator<Item = &Edge> {
        self.faces().flat_map(|face| &face.edges)
    }

    /// Whether the body holds the point `by` past `p` along the unit vector `way`.
    pub(super) fn holds(&self, p: V, way: V, by: f64) -> Option<bool> {
        // A face at `p` says which side the body is on.
        let mut beside = None;
        let mut proved = true;
        for face in self.faces.values() {
            match face.covers(p, way) {
                Some(None) => {}
                Some(Some(side)) if beside.is_none_or(|known| known == side) => {
                    beside = Some(side);
                }
                Some(Some(_)) => return None,
                None => proved = false,
            }
        }
        if beside.is_some() {
            return beside.filter(|_| proved);
        }
        // Otherwise count the faces on the way out, which needs the reach of every face.
        let start = along(p, way, by);
        let size = self
            .faces
            .values()
            .map(|face| face.bounds)
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .reduce(Bounds::with)?
            .corners()
            .into_iter()
            .map(|q| norm(sub(q, start)))
            .fold(1., f64::max);
        let mut found = None;
        // The rays spread evenly over a sphere and follow no axis of the drawing.
        for k in 0..RAYS {
            let z = 1. - (2. * f64::from(k) + 1.) / f64::from(RAYS);
            let angle = 0.7317 + f64::from(k) * 2.399_963_229_728_653;
            let flat = (1. - z * z).sqrt();
            let Some(ray) = unit([flat * angle.cos(), flat * angle.sin(), z]) else {
                continue;
            };
            let count = self.faces.values().try_fold(0usize, |sum, face| {
                sum.checked_add(face.crossed(start, ray, 2. * size + 1.)?)
            });
            let Some(count) = count else { continue };
            let inside = count % 2 == 1;
            match found {
                None => found = Some(inside),
                Some(known) if known == inside => return Some(inside),
                Some(_) => return None,
            }
        }
        // One ray alone is not taken as proof.
        None
    }

    /// Whether `p` lies on a face of the body, within `tolerance`.
    pub(super) fn on_a_face(&self, p: V, tolerance: f64) -> Option<bool> {
        let mut unread = false;
        for face in self.faces.values() {
            match face.touches(p, tolerance) {
                Some(true) => return Some(true),
                Some(false) => {}
                None => unread = true,
            }
        }
        (!unread).then_some(false)
    }
}

fn json<T: serde::Serialize>(value: &T) -> Option<Value> {
    serde_json::to_value(value).ok()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    const UP: V = [0., 0., 1.];

    fn ring(height: f64, radius: f64) -> Edge {
        Edge(Shape::Arc(
            [0., 0., height],
            UP,
            [1., 0., 0.],
            radius,
            0.,
            TURN,
        ))
    }

    fn cap(height: f64, radius: f64, outward: f64) -> Face {
        let geometry = json!({"kind":"solved","value":{"kind":"plane",
            "origin":[0.,0.,height],"normal":[0.,0.,outward],"u_axis":[1.,0.,0.]}});
        Face::read(Some(&geometry), false, vec![ring(height, radius)], true)
    }

    fn solid(side: Value, low: (f64, f64), high: (f64, f64)) -> Solid {
        let side = json!({"kind":"solved","value":side});
        let edges = vec![ring(low.0, low.1), ring(high.0, high.1)];
        let faces = [
            cap(low.0, low.1, -1.),
            cap(high.0, high.1, 1.),
            Face::read(Some(&side), false, edges, true),
        ];
        Solid {
            faces: faces
                .into_iter()
                .enumerate()
                .map(|(k, face)| (k.to_string(), face))
                .collect(),
            placed: None,
        }
    }

    #[test]
    fn a_cylinder_and_a_cone_hold_the_points_inside_them() {
        let cylinder = solid(
            json!({"kind":"cylinder","origin":[0.,0.,0.],"axis":[0.,0.,1.],"radius":4.}),
            (0., 4.),
            (10., 4.),
        );
        let cone = solid(
            json!({"kind":"cone","origin":[0.,0.,0.],"axis":[0.,0.,1.],"radius":4.,
                "half_angle":0.2_f64.atan()}),
            (0., 4.),
            (10., 6.),
        );
        for (p, in_cylinder, in_cone) in [
            ([1., 1., 5.], true, true),
            ([4.5, 0., 5.], false, true),
            ([4.5, 0., 1.], false, false),
            ([1., 1., 11.], false, false),
            ([7., 7., 5.], false, false),
        ] {
            assert_eq!(cylinder.holds(p, UP, 1e-3), Some(in_cylinder), "{p:?}");
            assert_eq!(cone.holds(p, UP, 1e-3), Some(in_cone), "{p:?}");
        }
    }

    #[test]
    fn a_face_at_the_point_says_which_side_the_body_is_on() {
        let cylinder = solid(
            json!({"kind":"cylinder","origin":[0.,0.,0.],"axis":[0.,0.,1.],"radius":4.}),
            (0., 4.),
            (10., 4.),
        );
        let down = [0., 0., -1.];
        assert_eq!(cylinder.holds([1., 1., 0.], UP, 1e-3), Some(true));
        assert_eq!(cylinder.holds([1., 1., 0.], down, 1e-3), Some(false));
        assert_eq!(cylinder.holds([1., 1., 10.], UP, 1e-3), Some(false));
        assert_eq!(cylinder.on_a_face([4., 0., 5.], 1e-4), Some(true));
        assert_eq!(cylinder.on_a_face([3., 0., 5.], 1e-4), Some(false));
    }

    #[test]
    fn a_surface_without_a_known_reach_leaves_the_answer_open() {
        let mut body = solid(
            json!({"kind":"cylinder","origin":[0.,0.,0.],"axis":[0.,0.,1.],"radius":4.}),
            (0., 4.),
            (10., 4.),
        );
        let unread = Face::read(Some(&json!({"kind":"unknown"})), false, vec![], true);
        body.faces.insert("unread".into(), unread);
        assert_eq!(body.holds([1., 1., 5.], UP, 1e-3), None);
    }

    #[test]
    fn a_spline_stays_within_its_poles_only_with_positive_weights() {
        let surface = |weight: f64| {
            json!({"kind":"solved","value":{"kind":"nurbs","poles":{"kind":"rational","rows":[[
                {"point":{"x":0.,"y":0.,"z":0.},"weight":1.},
                {"point":{"x":1.,"y":2.,"z":3.},"weight":weight}]]}}})
        };
        let bounds = shape_bounds(&surface(0.5)).unwrap();
        assert_eq!(bounds, Bounds([0.; 3], [1., 2., 3.]).grown(LOOSE));
        assert_eq!(shape_bounds(&surface(-0.5)), None);
    }
}
