//! Close directed open profiles: a cut against a finite helper rectangle, a join inside the
//! material of an earlier profile (`join`).
use serde_json::{json, Value};

use super::sketch::{number, p2, spline_parts, COINCIDENT};

mod clearance;
mod join;
mod lobes;

use clearance::Piece;
pub(super) use join::{enclose_join, Layer, Material, Region, Stock};
pub(super) use lobes::narrowed;
pub(crate) use lobes::{second_parts, Stop};

type P = [f64; 2];
const EPS: f64 = COINCIDENT;
fn sub([x, y]: P, [u, v]: P) -> P {
    [x - u, y - v]
}
fn add([x, y]: P, [u, v]: P) -> P {
    [x + u, y + v]
}
fn mul([x, y]: P, t: f64) -> P {
    [x * t, y * t]
}
fn cross([x, y]: P, [u, v]: P) -> f64 {
    x * v - y * u
}
fn dot([x, y]: P, [u, v]: P) -> f64 {
    x * u + y * v
}
fn near(a: P, b: P) -> bool {
    let [x, y] = sub(a, b);
    x.hypot(y) <= EPS
}

#[derive(Clone)]
struct Curve {
    row: Value,
    a: P,
    b: P,
    arc: Option<(P, f64, f64, f64)>,
    /// The exact Bezier pieces of a spline, in walking order.
    spline: Option<Vec<Vec<P>>>,
}
impl Curve {
    fn read(row: &Value) -> Result<Self, String> {
        let bad = "an open profile needs finite lines, arcs, and splines; other curves are not supported yet";
        let g = row.get("geometry").ok_or(bad)?;
        let mut spline = None;
        let (a, b, arc) = match g.get("kind").and_then(Value::as_str) {
            Some("line") => (
                p2(g.get("start")).ok_or(bad)?,
                p2(g.get("end")).ok_or(bad)?,
                None,
            ),
            Some("arc") => {
                let c = p2(g.get("center")).ok_or(bad)?;
                let r = number(g.get("radius")).ok_or(bad)?;
                let s = number(g.get("start_angle")).ok_or(bad)?;
                let e = number(g.get("end_angle")).ok_or(bad)?;
                if r <= EPS || (e - s).abs() <= 1e-9 || (e - s).abs() >= std::f64::consts::TAU {
                    return Err(bad.into());
                }
                (
                    add(c, mul([s.cos(), s.sin()], r)),
                    add(c, mul([e.cos(), e.sin()], r)),
                    Some((c, r, s, e)),
                )
            }
            Some("nurbs") => {
                let curve = g.get("curve");
                if curve
                    .and_then(|c| c.get("periodic"))
                    .and_then(Value::as_bool)
                    == Some(true)
                {
                    return Err(
                        "a periodic spline gives an open profile no two free ends; not supported yet"
                            .into(),
                    );
                }
                let pieces = spline_parts(curve, true)
                    .map_err(|why| format!("an open profile spline cannot be used: {why}"))?
                    .pieces;
                let a = *pieces.first().and_then(|p| p.first()).ok_or(bad)?;
                let b = *pieces.last().and_then(|p| p.last()).ok_or(bad)?;
                spline = Some(pieces);
                (a, b, None)
            }
            // An elliptical arc is analyzed as cubic pieces; its row stays exact.
            Some("ellipse") => {
                let pieces = elliptical_pieces(g).ok_or(bad)?;
                let a = *pieces.first().and_then(|p| p.first()).ok_or(bad)?;
                let b = *pieces.last().and_then(|p| p.last()).ok_or(bad)?;
                spline = Some(pieces);
                (a, b, None)
            }
            _ => return Err(bad.into()),
        };
        if !a.iter().chain(b.iter()).all(|v| v.is_finite()) || near(a, b) {
            return Err(bad.into());
        }
        Ok(Self {
            row: row.clone(),
            a,
            b,
            arc,
            spline,
        })
    }
    /// The curve walked the other way; its row keeps the stored direction.
    fn reversed(&self) -> Self {
        Self {
            row: self.row.clone(),
            a: self.b,
            b: self.a,
            arc: self.arc.map(|(c, r, s, e)| (c, r, e, s)),
            spline: self.spline.as_ref().map(|pieces| {
                pieces
                    .iter()
                    .rev()
                    .map(|poles| poles.iter().rev().copied().collect())
                    .collect()
            }),
        }
    }
    fn tangent(&self, end: bool) -> P {
        if let Some((_, _, s, e)) = self.arc {
            let t = if end { e } else { s };
            mul([-t.sin(), t.cos()], (e - s).signum())
        } else if let Some(pieces) = &self.spline {
            // The first control leg that is not zero gives the direction at an end.
            let mut poles = pieces.iter().flatten().copied();
            if end {
                poles
                    .rfind(|p| !near(*p, self.b))
                    .map_or([0.0, 0.0], |p| sub(self.b, p))
            } else {
                poles
                    .find(|p| !near(*p, self.a))
                    .map_or([0.0, 0.0], |p| sub(p, self.a))
            }
        } else {
            sub(self.b, self.a)
        }
    }
    fn contains(&self, p: P) -> bool {
        if let Some((c, r, s, e)) = self.arc {
            let [x, y] = sub(p, c);
            let t = y.atan2(x);
            let sweep = (e - s).abs();
            let delta = ((t - s) * (e - s).signum()).rem_euclid(std::f64::consts::TAU);
            (x.hypot(y) - r).abs() <= EPS
                && (delta <= sweep + EPS / r || near(p, self.a) || near(p, self.b))
        } else {
            let d = sub(self.b, self.a);
            let q = sub(p, self.a);
            cross(d, q).abs() <= EPS * dot(d, d).sqrt()
                && dot(q, d) >= -EPS
                && dot(sub(p, self.b), d) <= EPS
        }
    }
    /// Pieces whose control hulls enclose the curve.
    fn pieces(&self) -> Vec<Piece> {
        if let Some(pieces) = &self.spline {
            pieces.iter().cloned().map(Piece::Bezier).collect()
        } else if let Some((center, radius, start, end)) = self.arc {
            Piece::arc(center, radius, start, end)
        } else {
            vec![Piece::Bezier(vec![self.a, self.b])]
        }
    }
    /// This curve's term of twice the signed area of a closed loop, about `origin`, and the
    /// size of the numbers summed into it.
    fn twice_area(&self, origin: P) -> (f64, f64) {
        if let Some(pieces) = &self.spline {
            return pieces.iter().fold((0.0, 0.0), |(area, size), poles| {
                let (a, s) = clearance::twice_area(poles, origin);
                (area + a, size + s)
            });
        }
        let chord = cross(sub(self.a, origin), sub(self.b, origin));
        let area = chord
            + self
                .arc
                .map_or(0.0, |(_, r, s, e)| r * r * ((e - s) - (e - s).sin()));
        (area, area.abs())
    }
}
/// The longest parameter span of one cubic piece of an elliptical arc. The pieces then lie
/// within 1e-7 of the radius from the arc.
const ELLIPSE_PIECE: f64 = std::f64::consts::PI / 8.0;

/// The cubic Bezier pieces of an elliptical arc, with its exact ends and end tangents.
fn elliptical_pieces(g: &Value) -> Option<Vec<Vec<P>>> {
    let center = p2(g.get("center"))?;
    let turn = number(g.get("major_angle"))?;
    let major = number(g.get("major_radius")).filter(|r| *r > EPS)?;
    let minor = number(g.get("minor_radius")).filter(|r| *r > EPS)?;
    let [start, end] = g.get("bounds")?.as_array()?.as_slice() else {
        return None;
    };
    let (start, end) = (number(Some(start))?, number(Some(end))?);
    let sweep = end - start;
    if sweep.abs() <= 1e-9 || sweep.abs() >= std::f64::consts::TAU {
        return None;
    }
    let along = [turn.cos(), turn.sin()];
    let across = [-turn.sin(), turn.cos()];
    let point = |t: f64| {
        add(
            center,
            add(mul(along, major * t.cos()), mul(across, minor * t.sin())),
        )
    };
    let slope = |t: f64| add(mul(along, -major * t.sin()), mul(across, minor * t.cos()));
    let count: u32 = (1..16)
        .find(|n| sweep.abs() <= f64::from(*n) * ELLIPSE_PIECE)
        .unwrap_or(16);
    let step = sweep / f64::from(count);
    let handle = 4.0 / 3.0 * (step / 4.0).tan();
    Some(
        (0..count)
            .map(|i| {
                let (a, b) = (start + step * f64::from(i), start + step * f64::from(i + 1));
                let (from, to) = (point(a), point(b));
                vec![
                    from,
                    add(from, mul(slope(a), handle)),
                    sub(to, mul(slope(b), handle)),
                    to,
                ]
            })
            .collect(),
    )
}
fn line(a: P, b: P, id: usize) -> Curve {
    let [u, v] = a;
    let [x, y] = b;
    Curve {
        a,
        b,
        arc: None,
        spline: None,
        row: json!({"id":format!("open-helper-{id}"),"construction":false,"geometry":{"kind":"line","start":{"u":u,"v":v},"end":{"u":x,"v":y}}}),
    }
}
/// Below this distance between a line or arc and the point where it would touch an arc, the two
/// touch once: solving for two crossings would turn rounding into a false gap between them.
const TOUCH: f64 = 1e-9;

/// The points both curves have in common; for curves on one carrier, the ends they share.
fn intersections(a: &Curve, b: &Curve) -> Vec<P> {
    carrier_points(a, b)
        .into_iter()
        .filter(|p| a.contains(*p) && b.contains(*p))
        .collect()
}
/// Where the full lines and circles under two curves meet, and the curves' ends where the
/// carriers touch or run together. Analytic, so tangent extensions stay exact against arcs.
fn carrier_points(a: &Curve, b: &Curve) -> Vec<P> {
    let ends = [a.a, a.b, b.a, b.b];
    let mut points = Vec::new();
    match (a.arc, b.arc) {
        (None, None) => {
            let d = sub(a.b, a.a);
            let e = sub(b.b, b.a);
            let den = cross(d, e);
            if den.abs() > 1e-12 * dot(d, d).sqrt() * dot(e, e).sqrt() {
                points.push(add(a.a, mul(d, cross(sub(b.a, a.a), e) / den)));
            } else {
                points.extend(ends);
            }
        }
        (None, Some((c, r, _, _))) | (Some((c, r, _, _)), None) => {
            let l = if a.arc.is_none() { a } else { b };
            let d = sub(l.b, l.a);
            let q = sub(l.a, c);
            let aa = dot(d, d);
            let bb = dot(q, d);
            let disc = bb * bb - aa * (dot(q, q) - r * r);
            if (cross(d, q).abs() / aa.sqrt() - r).abs() <= TOUCH {
                points.push(add(l.a, mul(d, -bb / aa)));
                points.extend(ends);
            } else if disc >= 0.0 {
                for sign in [-1.0, 1.0] {
                    points.push(add(l.a, mul(d, (-bb + sign * disc.sqrt()) / aa)));
                }
            }
        }
        (Some((c, r, _, _)), Some((d, s, _, _))) => {
            let v = sub(d, c);
            let dist = dot(v, v).sqrt();
            if dist > EPS {
                let x = (r * r - s * s + dist * dist) / (2.0 * dist);
                let h2 = r * r - x * x;
                let unit = mul(v, 1.0 / dist);
                let [u, w] = unit;
                if (dist - (r + s)).abs() <= TOUCH || (dist - (r - s).abs()).abs() <= TOUCH {
                    points.push(add(c, mul(unit, x)));
                    points.extend(ends);
                } else if h2 >= 0.0 {
                    for sign in [-1.0, 1.0] {
                        points.push(add(add(c, mul(unit, x)), mul([-w, u], sign * h2.sqrt())));
                    }
                }
            } else {
                points.extend(ends);
            }
        }
    }
    points
}

/// Rectangle coordinates increase counterclockwise from its lower left corner.
fn boundary(p: P, corners: &[P; 4]) -> Result<f64, String> {
    for (i, (a, b)) in corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .take(4)
        .enumerate()
    {
        let edge = line(*a, *b, 0);
        if edge.contains(p) {
            let d = sub(*b, *a);
            return Ok(i as f64 + (dot(sub(p, *a), d) / dot(d, d)).clamp(0.0, 1.0));
        }
    }
    Err("an open profile extension does not reach the helper boundary; not supported yet".into())
}
fn extend(p: P, tangent: P, corners: &[P; 4]) -> Result<P, String> {
    let [dx, dy] = tangent;
    let length = dx.hypot(dy);
    if !length.is_finite() || length <= 1e-12 {
        return Err("an open profile has no outward tangent; not supported yet".into());
    }
    let d = mul(tangent, 1.0 / length);
    let mut hits = Vec::new();
    for (a, b) in corners.iter().zip(corners.iter().cycle().skip(1)).take(4) {
        let e = sub(*b, *a);
        let den = cross(d, e);
        if den.abs() <= 1e-12 {
            continue;
        }
        let t = cross(sub(*a, p), e) / den;
        let q = add(p, mul(d, t));
        if t > EPS && line(*a, *b, 0).contains(q) {
            hits.push((t, q));
        }
    }
    hits.into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, p)| p)
        .ok_or_else(|| {
            "an open profile outward tangent misses the helper boundary; not supported yet".into()
        })
}
struct Chain {
    curves: Vec<Curve>,
    /// Whether the first and the last curve are extensions: a free end that already lies on the
    /// helper boundary has none.
    extended: [bool; 2],
    start: f64,
    end: f64,
}
/// The closed region of an open cut profile.
#[derive(Debug)]
pub(super) struct Enclosure {
    pub(super) rows: Vec<Value>,
    /// Where the two extensions meet, when that point closes the region.
    pub(super) meeting: Option<P>,
    /// Each straight extension, from where it leaves the profile to where it closes.
    pub(super) extensions: Vec<[P; 2]>,
    /// For a profile of one arc, points of the rest of its circle: its ends and the points
    /// farthest along each sketch axis. One of them has to lie outside the body.
    pub(super) gap: Vec<P>,
    /// Whether an extension follows the circle of an arc.
    pub(super) round: bool,
    /// Whether the body's size decides where an end arc turns straight.
    pub(super) sized: bool,
}

/// How far past the material an arc runs on along its circle before it turns straight.
const CLEAR: f64 = 0.5;
/// The box an end arc has to leave, along `along` and across it, in sketch units.
#[derive(Clone, Copy)]
pub(super) struct Clear {
    along: P,
    low: P,
    high: P,
    /// Where across `along` the profile's half plane ends. An arc stops there.
    edge: Option<f64>,
}

impl Clear {
    /// A box along the sketch axes.
    pub(super) fn boxed([low, high]: [P; 2]) -> Self {
        Self {
            along: [1.0, 0.0],
            low,
            high,
            edge: None,
        }
    }

    /// The box around `points` in the half plane beside the line through `on` along `along`.
    pub(super) fn beside(on: P, along: P, points: &[P]) -> Self {
        let mut clear = Self {
            along,
            low: [f64::INFINITY; 2],
            high: [f64::NEG_INFINITY; 2],
            edge: None,
        };
        for p in points {
            let [t, r] = clear.turned(*p);
            clear.low = [clear.low[0].min(t), clear.low[1].min(r)];
            clear.high = [clear.high[0].max(t), clear.high[1].max(r)];
        }
        let edge = clear.turned(on)[1];
        // The edge clears nothing: the other side of it is no outside.
        if (clear.high[1] - edge).abs() > (clear.low[1] - edge).abs() {
            clear.low[1] = f64::NEG_INFINITY;
        } else {
            clear.high[1] = f64::INFINITY;
        }
        clear.edge = Some(edge);
        clear
    }

    fn turned(&self, p: P) -> P {
        [dot(p, self.along), cross(self.along, p)]
    }
}

pub(super) const NEVER_LEAVES: &str =
    "the circle of an open profile's end arc, continued, never leaves the part; not supported yet";

fn on_circle(c: P, r: f64, angle: f64) -> P {
    add(c, mul([angle.cos(), angle.sin()], r))
}

/// The angle an arc's end at `from` runs on, turning `turn` (1 or -1), until its circle is
/// clear of the `material` box or at its edge. `None` when it does not get there within `gap`.
fn run_out((c, r): (P, f64), from: f64, turn: f64, gap: f64, material: Clear) -> Option<f64> {
    let [left, bottom] = sub(material.low, [CLEAR, CLEAR]);
    let [right, top] = add(material.high, [CLEAR, CLEAR]);
    let c = material.turned(c);
    let from = from - material.along[1].atan2(material.along[0]);
    let [x, y] = on_circle(c, r, from);
    if x <= left || x >= right || y <= bottom || y >= top {
        return Some(0.0);
    }
    let [u, v] = c;
    let across = [left, right]
        .map(|side| (side - u) / r)
        .into_iter()
        .filter(|cos| cos.abs() <= 1.0)
        .flat_map(|cos| [cos.acos(), -cos.acos()]);
    let up = [Some(bottom), Some(top), material.edge]
        .into_iter()
        .flatten()
        .map(|side| (side - v) / r)
        .filter(|sin| sin.abs() <= 1.0)
        .flat_map(|sin| [sin.asin(), std::f64::consts::PI - sin.asin()]);
    across
        .chain(up)
        .map(|angle| (turn * (angle - from)).rem_euclid(std::f64::consts::TAU))
        .filter(|run| *run < gap - 1e-9)
        .min_by(f64::total_cmp)
}

/// The direction along a side of the `material` box that leads from `p` away from it.
fn away(p: P, material: Clear) -> P {
    let [x, y] = material.turned(p);
    let ([left, bottom], [right, top]) = (material.low, material.high);
    let [u, v] = [
        (x - right, [1.0, 0.0]),
        (left - x, [-1.0, 0.0]),
        (y - top, [0.0, 1.0]),
        (bottom - y, [0.0, -1.0]),
    ]
    .into_iter()
    .max_by(|a, b| a.0.total_cmp(&b.0))
    .map_or([1.0, 0.0], |(_, direction)| direction);
    let [a, b] = material.along;
    [u * a - v * b, u * b + v * a]
}

/// The ends of the arc from `start` to `end` and its points farthest along each axis.
fn outermost(c: P, r: f64, start: f64, end: f64) -> Vec<P> {
    let quarter = std::f64::consts::FRAC_PI_2;
    let turn = (end - start).signum();
    let mut points = vec![on_circle(c, r, start), on_circle(c, r, end)];
    points.extend(
        [0.0, 1.0, 2.0, 3.0]
            .map(|k| k * quarter)
            .into_iter()
            .filter(|angle| {
                (turn * (angle - start)).rem_euclid(std::f64::consts::TAU) < (end - start).abs()
            })
            .map(|angle| on_circle(c, r, angle)),
    );
    points
}

/// The arc `curve` turned into the one from `start` to `end`, walked as `curve` is. Its row
/// keeps the stored direction.
fn extended_arc(curve: &Curve, c: P, r: f64, start: f64, end: f64) -> Curve {
    let stored = curve
        .row
        .pointer("/geometry/start_angle")
        .and_then(Value::as_f64);
    let along = curve.arc.is_some_and(|(_, _, s, _)| stored == Some(s));
    let (first, second) = if along { (start, end) } else { (end, start) };
    let mut row = curve.row.clone();
    if let Some(geometry) = row.get_mut("geometry").and_then(Value::as_object_mut) {
        geometry.insert("start_angle".into(), json!(first));
        geometry.insert("end_angle".into(), json!(second));
    }
    // The ends are no longer the source's points.
    if let Some(fields) = row.as_object_mut() {
        fields.remove("endpoint_refs");
    }
    Curve {
        row,
        a: on_circle(c, r, start),
        b: on_circle(c, r, end),
        arc: Some((c, r, start, end)),
        spline: None,
    }
}

/// The whole circle of the arc `curve`, or everything in the rectangle outside it.
fn whole_circle(curve: &Curve, c: P, r: f64, corners: &[P; 4], inside: bool) -> Vec<Value> {
    let [u, v] = c;
    let mut row = curve.row.clone();
    if let Some(fields) = row.as_object_mut() {
        fields.remove("endpoint_refs");
        fields.insert(
            "geometry".into(),
            json!({"kind":"circle","center":{"u":u,"v":v},"radius":r}),
        );
    }
    let mut rows = vec![row];
    if !inside {
        outside_boundary(&mut rows, corners);
    }
    rows
}

/// Adds the rectangle around a region, which then takes everything outside it.
fn outside_boundary(rows: &mut Vec<Value>, corners: &[P; 4]) {
    for (a, b) in corners.iter().zip(corners.iter().cycle().skip(1)).take(4) {
        let mut edge = line(*a, *b, rows.len());
        if let Some(fields) = edge.row.as_object_mut() {
            fields.insert(
                "id".into(),
                json!(format!("outside-boundary-{}", rows.len())),
            );
        }
        rows.push(edge.row);
    }
}

fn extensions(chain: &Chain) -> Vec<[P; 2]> {
    let [first, last] = chain.extended;
    [
        chain
            .curves
            .first()
            .filter(|_| first)
            .map(|line| [line.b, line.a]),
        chain
            .curves
            .last()
            .filter(|_| last)
            .map(|line| [line.a, line.b]),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Every control point of the profile's splines: a rebuilt rectangle has to hold them.
pub(super) fn spline_poles(entities: &[Value]) -> Vec<P> {
    entities
        .iter()
        .filter(|r| r.get("construction").and_then(Value::as_bool) != Some(true))
        .filter_map(|r| Curve::read(r).ok())
        .filter_map(|c| c.spline)
        .flatten()
        .flatten()
        .collect()
}

/// The open chains of `curves`, each walked along the stored direction of its first listed curve,
/// and whether a closed loop is among them.
fn walk(curves: &[Curve]) -> Result<(Vec<Vec<Curve>>, bool), String> {
    let mut chains = Vec::new();
    let mut used = vec![false; curves.len()];
    let mut closed = false;
    for (seed, _) in curves.iter().enumerate() {
        if used.get(seed) == Some(&true) {
            continue;
        }
        let mut component = vec![seed];
        let mut at = 0;
        while let Some(&i) = component.get(at) {
            let c = curves.get(i).ok_or("an open profile chain is unresolved")?;
            for (j, d) in curves.iter().enumerate() {
                if !component.contains(&j)
                    && [c.a, c.b].iter().any(|p| near(*p, d.a) || near(*p, d.b))
                {
                    component.push(j);
                }
            }
            at += 1;
        }
        let mut free = Vec::new();
        for &i in &component {
            let c = curves.get(i).ok_or("an open profile chain is unresolved")?;
            for (end, p) in [(false, c.a), (true, c.b)] {
                let degree = component
                    .iter()
                    .filter_map(|&j| curves.get(j))
                    .flat_map(|d| [d.a, d.b])
                    .filter(|q| near(p, *q))
                    .count();
                if degree == 1 {
                    free.push((i, end));
                }
                if degree > 2 {
                    return Err("an open profile chain does not have two free ends; branching is not supported yet".into());
                }
            }
            if let Some(v) = used.get_mut(i) {
                *v = true;
            }
        }
        if free.is_empty() {
            closed = true;
            continue;
        }
        if free.len() != 2 {
            return Err(
                "an open profile chain does not have two free ends; not supported yet".into(),
            );
        }
        // Curves are stored in any direction. The stated side belongs to the stored direction of
        // the chain's first listed curve, so the walk follows that one.
        let &(mut next, mut backward) = free.first().ok_or("an open profile has no curves")?;
        let mut path: Vec<Curve> = Vec::new();
        let mut walked = vec![false; curves.len()];
        let mut along = true;
        loop {
            if let Some(done) = walked.get_mut(next) {
                *done = true;
            }
            let c = curves
                .get(next)
                .ok_or("an open profile chain is unresolved")?;
            if next == seed {
                along = !backward;
            }
            let c = if backward { c.reversed() } else { c.clone() };
            let end = c.b;
            path.push(c);
            let Some((j, at_end)) = component
                .iter()
                .filter(|j| walked.get(**j) == Some(&false))
                .filter_map(|&j| curves.get(j).map(|d| (j, d)))
                .find_map(|(j, d)| {
                    if near(end, d.a) {
                        Some((j, false))
                    } else if near(end, d.b) {
                        Some((j, true))
                    } else {
                        None
                    }
                })
            else {
                break;
            };
            (next, backward) = (j, at_end);
        }
        if path.len() != component.len() {
            return Err("an open profile chain is unresolved; not supported yet".into());
        }
        if !along {
            path.reverse();
            path = path.iter().map(Curve::reversed).collect();
        }
        chains.push(path);
    }
    Ok((chains, closed))
}

/// Whether `entities` bound closed loops only. A stated open profile side says nothing about such
/// a sketch. Anything unresolved counts as open, so that the open profile checks name it.
pub(super) fn only_closed(entities: &[Value]) -> bool {
    let mut loops = false;
    let mut curves = Vec::new();
    for row in entities
        .iter()
        .filter(|row| row.get("construction").and_then(Value::as_bool) != Some(true))
    {
        let geometry = row.get("geometry").unwrap_or(&Value::Null);
        match geometry.get("kind").and_then(Value::as_str) {
            Some("point") => {}
            Some("circle") => loops = true,
            Some("ellipse") if geometry.get("bounds").is_none_or(Value::is_null) => loops = true,
            Some("nurbs")
                if geometry.pointer("/curve/periodic").and_then(Value::as_bool) == Some(true) =>
            {
                loops = true;
            }
            _ => match Curve::read(row) {
                Ok(curve) => curves.push(curve),
                Err(_) => return false,
            },
        }
        // The same bound as for an open profile.
        if curves.len() > 512 {
            return false;
        }
    }
    walk(&curves).is_ok_and(|(chains, closed)| chains.is_empty() && (loops || closed))
}

/// The curves of each open chain, when `entities` hold several open chains and no closed loop.
pub(super) fn separate_chains(entities: &[Value]) -> Option<Vec<Vec<Value>>> {
    let curves = profile_curves(entities).ok()?;
    let (chains, closed) = walk(&curves).ok()?;
    if closed || chains.len() < 2 {
        return None;
    }
    chains
        .iter()
        .map(|chain| {
            chain
                .iter()
                .map(|curve| curve.row.get("id").cloned())
                .collect()
        })
        .collect()
}

/// The curves of an open profile, in listed order.
fn profile_curves(entities: &[Value]) -> Result<Vec<Curve>, String> {
    if entities.len() > 10_000 {
        return Err("an open profile exceeds the curve limit; not supported yet".into());
    }
    let curves: Vec<Curve> = entities
        .iter()
        .filter(|r| r.get("construction").and_then(Value::as_bool) != Some(true))
        // A point, such as a hole center in the same sketch, bounds no region.
        .filter(|r| r.pointer("/geometry/kind").and_then(Value::as_str) != Some("point"))
        .map(Curve::read)
        .collect::<Result<_, _>>()?;
    // Bound the pairwise topology and intersection work independently of the sketch limit.
    if curves.is_empty() || curves.len() > 512 {
        return Err("an open profile exceeds the chain resolution limit; not supported yet".into());
    }
    Ok(curves)
}

/// Closes one open chain of a cut with its extensions and a helper rectangle. A line or a
/// spline runs on straight. An arc runs on along its circle until it is clear of the
/// `material` box, and straight from there. Without a box it runs on straight.
pub(super) fn enclose(
    entities: &[Value],
    corners: [P; 4],
    material: Option<Clear>,
    side: Option<&str>,
) -> Result<Enclosure, String> {
    let left = match side {
        Some("left") => true,
        Some("right") => false,
        _ => return Err(
            "an open profile cut needs a resolved left or right material side; not supported yet"
                .into(),
        ),
    };
    let curves = profile_curves(entities)?;
    let (paths, closed) = walk(&curves)?;
    if closed {
        return Err("a closed loop mixed with an open chain is not supported yet".into());
    }
    let mut paths = paths.into_iter();
    let (Some(mut path), None) = (paths.next(), paths.next()) else {
        return Err(
            "an open profile with several separate chains is supported only for the cut of an extrude"
                .into(),
        );
    };
    let first = path.first().ok_or("an open profile has no curves")?;
    let last = path.last().ok_or("an open profile has no curves")?;
    let (from, to) = (first.a, last.b);
    let extended = [from, to].map(|p| boundary(p, &corners).is_err());
    let [before, after] = extended;
    // Each arc end that needs an extension: how far it runs on, and whether it gets clear.
    let run = |curve: &Curve, at_end: bool| {
        curve.arc.zip(material).map(|((c, r, s, e), material)| {
            let turn = (e - s).signum();
            let (angle, turn) = if at_end { (e, turn) } else { (s, -turn) };
            let gap = std::f64::consts::TAU - (e - s).abs();
            run_out((c, r), angle, turn, gap, material)
        })
    };
    let head = before.then(|| run(first, false)).flatten();
    let tail = after.then(|| run(last, true)).flatten();
    let sized = (before && first.arc.is_some()) || (after && last.arc.is_some());
    let mut gap = Vec::new();
    let round = [head, tail]
        .iter()
        .any(|run| run.flatten().is_some_and(|angle| angle > 0.0));
    if let (1, Some((c, r, s, e))) = (path.len(), first.arc) {
        let turn = (e - s).signum();
        let rest = std::f64::consts::TAU - (e - s).abs();
        if material.is_some() && (before || after) {
            gap = outermost(c, r, e, e + turn * rest);
        }
        // Both ends are one circle. When they meet before either is clear of the material,
        // the whole circle is the outline, and the body has to show that it leaves it.
        let meet = match (head, tail) {
            (Some(Some(head)), Some(Some(tail))) => head + tail >= rest - 1e-9,
            (Some(None), _) | (_, Some(None)) => true,
            _ => false,
        };
        if meet {
            return Ok(Enclosure {
                rows: whole_circle(first, c, r, &corners, left == (turn > 0.0)),
                meeting: None,
                extensions: Vec::new(),
                gap,
                round: true,
                sized,
            });
        }
    } else if head == Some(None) || tail == Some(None) {
        return Err(NEVER_LEAVES.into());
    }
    // Where each straight extension starts, and its direction.
    let mut tips = [None, None];
    for (at_end, needed, run) in [(false, before, head), (true, after, tail)] {
        if !needed {
            continue;
        }
        let curve = if at_end {
            path.last_mut()
        } else {
            path.first_mut()
        }
        .ok_or("an open profile has no curves")?;
        let tip = match (curve.arc, run.flatten(), material) {
            (Some((c, r, s, e)), Some(angle), Some(material)) => {
                if angle > 0.0 {
                    let turn = (e - s).signum();
                    *curve = if at_end {
                        extended_arc(curve, c, r, s, e + turn * angle)
                    } else {
                        extended_arc(curve, c, r, s - turn * angle, e)
                    };
                }
                let p = if at_end { curve.b } else { curve.a };
                (p, away(p, material), true)
            }
            _ if at_end => (curve.b, curve.tangent(true), false),
            _ => (curve.a, mul(curve.tangent(false), -1.0), false),
        };
        if let Some(slot) = tips.get_mut(usize::from(at_end)) {
            *slot = Some(tip);
        }
    }
    let [head, tail] = tips;
    let arc_end = head.is_some_and(|(_, _, arc)| arc) || tail.is_some_and(|(_, _, arc)| arc);
    // The point on the rectangle where one side of the chain ends, and the line that gets there.
    let reach = |tip: Option<(P, P, bool)>, p: P| -> Result<(P, Option<P>), String> {
        match tip {
            Some((tip, direction, _)) if boundary(tip, &corners).is_err() => {
                Ok((extend(tip, direction, &corners)?, Some(tip)))
            }
            Some((tip, ..)) => Ok((tip, None)),
            None => Ok((p, None)),
        }
    };
    let (a, head) = reach(head, from)?;
    let (b, tail) = reach(tail, to)?;
    let extended = [head.is_some(), tail.is_some()];
    if let Some(tip) = head {
        path.insert(0, line(a, tip, entities.len()));
    }
    if let Some(tip) = tail {
        path.push(line(tip, b, entities.len() + 1));
    }
    let start = boundary(a, &corners)?.rem_euclid(4.0);
    let end = boundary(b, &corners)?.rem_euclid(4.0);
    let mut chain = Chain {
        curves: path,
        extended,
        start,
        end,
    };
    // The two ends can close at their meeting point. Other crossings go through the ordinary
    // intersection refusal below.
    let mut crossing_loop = None;
    if chain.extended == [true; 2] && !arc_end {
        let begin = chain.curves.first().ok_or("an open chain is empty")?;
        let end = chain.curves.last().ok_or("an open chain is empty")?;
        let hits = intersections(begin, end);
        if let [meeting] = hits.as_slice() {
            let meeting = *meeting;
            if near(meeting, begin.b) || near(meeting, end.a) {
                return Err(
                    "an open profile extension meets a source endpoint; not supported yet".into(),
                );
            }
            let first = line(meeting, begin.b, entities.len());
            let last = line(end.a, meeting, entities.len() + 1);
            if let Some(c) = chain.curves.first_mut() {
                *c = first;
            }
            if let Some(c) = chain.curves.last_mut() {
                *c = last;
            }
            crossing_loop = Some(meeting);
        }
    }
    let mut work = clearance::WORK;
    for curve in &chain.curves {
        if curve.spline.is_none() {
            continue;
        }
        let pieces = curve.pieces();
        if !clearance::simple(&pieces, &mut work) {
            return Err(
                "an open profile spline cannot be proven free of crossing itself; not supported yet"
                    .into(),
            );
        }
        if !clearance::inside(&pieces, &corners, &mut work) {
            return Err(
                "an open profile spline cannot be proven to stay inside the helper rectangle; not supported yet"
                    .into(),
            );
        }
    }
    let count = chain.curves.len();
    for (u, c) in chain.curves.iter().enumerate() {
        for (v, d) in chain.curves.iter().enumerate().skip(u + 1) {
            let adjacent = v == u + 1;
            if c.spline.is_some() || d.spline.is_some() {
                let joint = adjacent.then_some(c.b);
                if clearance::apart(&c.pieces(), &d.pieces(), joint, &mut work) {
                    continue;
                }
                return Err(if u == 0 || v + 1 == count {
                    "an open profile spline cannot be proven clear of an extension line inside the helper rectangle; not supported yet"
                } else {
                    "an open profile spline cannot be proven clear of another source curve; not supported yet"
                }
                .into());
            }
            let hits = intersections(c, d);
            if crossing_loop.is_some()
                && u == 0
                && v + 1 == count
                && hits.iter().all(|p| near(*p, c.a) && near(*p, d.b))
            {
                continue;
            }
            if hits
                .iter()
                .any(|p| !adjacent || !near(*p, c.b) || !near(*p, d.a))
            {
                let [first, last] = chain.extended;
                let reason = match (first && u == 0, last && v + 1 == count) {
                    (true, true) => "an open profile extension crosses another extension inside the helper rectangle; not supported yet",
                    (true, false) | (false, true) => "an open profile extension crosses a source chain inside the helper rectangle; not supported yet",
                    (false, false) => "open profile chains cross inside the helper rectangle; not supported yet",
                };
                return Err(reason.into());
            }
        }
    }
    if crossing_loop.is_some() {
        // Signed area includes the circular segment and the exact spline integral, so every
        // curve kind uses the same material-side rule.
        let origin = chain.curves.first().ok_or("an open chain is empty")?.a;
        let (area, size) = chain.curves.iter().fold((0.0, 0.0), |(area, size), c| {
            let (a, s) = c.twice_area(origin);
            (area + a, size + s)
        });
        if !area.is_finite() || area.abs() <= (EPS * EPS).max(1e-12 * size) {
            return Err(
                "an open profile crossing has no resolved enclosed area; not supported yet".into(),
            );
        }
        let mut rows: Vec<Value> = chain.curves.iter().map(|c| c.row.clone()).collect();
        if left != (area > 0.0) {
            outside_boundary(&mut rows, &corners);
        }
        return Ok(Enclosure {
            rows,
            meeting: crossing_loop,
            extensions: extensions(&chain),
            gap,
            round,
            sized,
        });
    }
    // The rectangle runs from the end of the chain to its start for its left side.
    let (from, to) = if left {
        (chain.end, chain.start)
    } else {
        (chain.start, chain.end)
    };
    let closing = |t: f64| (t - from).rem_euclid(4.0) < (to - from).rem_euclid(4.0);
    let begin = chain.curves.first().ok_or("an open chain is empty")?.a;
    let end = chain.curves.last().ok_or("an open chain is empty")?.b;
    let mut vertices: Vec<(f64, P)> = corners
        .iter()
        .enumerate()
        .map(|(i, p)| (i as f64, *p))
        .collect();
    vertices.push((chain.start, begin));
    vertices.push((chain.end, end));
    vertices.sort_by(|a, b| a.0.total_cmp(&b.0));
    vertices.dedup_by(|a, b| near(a.1, b.1));
    let mut edges: Vec<(P, P, Vec<Value>)> = Vec::new();
    for (a, b) in vertices
        .iter()
        .zip(vertices.iter().cycle().skip(1))
        .take(vertices.len())
    {
        let mid = (a.0 + (b.0 - a.0).rem_euclid(4.0) * 0.5).rem_euclid(4.0);
        if closing(mid) {
            let helper = line(a.1, b.1, entities.len() + edges.len() + 8);
            edges.push((a.1, b.1, vec![helper.row]));
        }
    }
    let rows = chain.curves.iter().map(|c| c.row.clone());
    edges.push(if left {
        (begin, end, rows.collect())
    } else {
        (end, begin, rows.rev().collect())
    });
    let ambiguous = "an open profile material side has no unique region; not supported yet";
    let origin = edges.first().ok_or(ambiguous)?.0;
    let mut p = origin;
    let mut result = Vec::new();
    while !edges.is_empty() {
        let choices: Vec<usize> = edges
            .iter()
            .enumerate()
            .filter(|(_, e)| near(e.0, p))
            .map(|(i, _)| i)
            .collect();
        if choices.len() != 1 {
            return Err(ambiguous.into());
        }
        let i = *choices.first().ok_or(ambiguous)?;
        let (_, end, rows) = edges.remove(i);
        result.extend(rows);
        p = end;
        if near(p, origin) && !edges.is_empty() {
            return Err(ambiguous.into());
        }
    }
    if !near(p, origin) {
        return Err(ambiguous.into());
    }
    Ok(Enclosure {
        rows: result,
        meeting: None,
        extensions: extensions(&chain),
        gap,
        round,
        sized,
    })
}

#[cfg(test)]
mod tests;
