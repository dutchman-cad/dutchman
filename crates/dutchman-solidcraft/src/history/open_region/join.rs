//! Close an open profile join inside the material of an earlier profile.
use serde_json::{json, Value};

use super::super::sketch::{number, p2};
use super::{
    add, carrier_points, clearance, cross, dot, intersections, line, mul, near, sub, walk, Curve,
    EPS, P,
};

impl Curve {
    /// The curve under a rigid map of the plane, which may mirror it.
    fn moved(&self, map: &impl Fn(P) -> P) -> Self {
        let (a, b) = (map(self.a), map(self.b));
        let arc = self.arc.map(|(c, r, s, e)| {
            let center = map(c);
            let [x, y] = sub(a, center);
            let start = y.atan2(x);
            let turn = map(add(c, [1.0, 0.0]));
            let other = map(add(c, [0.0, 1.0]));
            let hand = cross(sub(turn, center), sub(other, center)).signum();
            (center, r, start, start + (e - s) * hand)
        });
        Self {
            row: self.row.clone(),
            a,
            b,
            arc,
            spline: self.spline.as_ref().map(|pieces| {
                pieces
                    .iter()
                    .map(|poles| poles.iter().copied().map(map).collect())
                    .collect()
            }),
        }
    }
    fn midpoint(&self) -> P {
        if let Some((c, r, s, e)) = self.arc {
            let t = (s + e) * 0.5;
            add(c, mul([t.cos(), t.sin()], r))
        } else {
            mul(add(self.a, self.b), 0.5)
        }
    }
}

/// What a join's closing edges can lie on.
pub(in crate::history) trait Stock {
    /// Whether the whole segment lies in the material or on its surface.
    fn holds_segment(&self, a: P, b: P) -> bool;
    /// The first distance along the unit direction `d` at which `p` is in the material.
    fn reach(&self, p: P, d: P) -> Option<f64>;
    /// Adds the `height` of every point where a line of constant height can start or stop
    /// meeting the boundary.
    fn heights(&self, height: &dyn Fn(P) -> f64, out: &mut Vec<f64>);
}

/// The material of one earlier profile: closed loops of lines, arcs and circles, where a loop
/// inside another is a hole.
pub(in crate::history) struct Region {
    curves: Vec<Curve>,
}

impl Region {
    /// `None` when the loops do not state one region exactly: another curve kind, an open or
    /// branching chain, curves that cross or touch, or an island inside a hole.
    /// `map` moves the profile into the coordinates of the sketch that asks, without scaling.
    pub(in crate::history) fn read(entities: &[Value], map: impl Fn(P) -> P) -> Option<Self> {
        let mut curves = Vec::new();
        for row in entities {
            if row.get("construction").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let g = row.get("geometry")?;
            match g.get("kind").and_then(Value::as_str) {
                Some("point") => (),
                Some("circle") => {
                    let center = p2(g.get("center"))?;
                    let radius = number(g.get("radius"))?;
                    for half in [0.0, std::f64::consts::PI] {
                        let [u, v] = center;
                        curves.push(
                            Curve::read(&json!({"geometry":{"kind":"arc",
                            "center":{"u":u,"v":v},"radius":radius,
                            "start_angle":half,"end_angle":half + std::f64::consts::PI}}))
                            .ok()?,
                        );
                    }
                }
                Some("line" | "arc") => curves.push(Curve::read(row).ok()?),
                // The tests below are exact for lines and arcs only.
                _ => return None,
            }
            if curves.len() > 512 {
                return None;
            }
        }
        let curves: Vec<Curve> = curves.iter().map(|c| c.moved(&map)).collect();
        for (i, a) in curves.iter().enumerate() {
            for p in [a.a, a.b] {
                let degree = curves
                    .iter()
                    .flat_map(|c| [c.a, c.b])
                    .filter(|q| near(p, *q))
                    .count();
                if degree != 2 {
                    return None;
                }
            }
            for b in curves.iter().skip(i + 1) {
                let meets = |c: &Curve, p: P| near(p, c.a) || near(p, c.b);
                if intersections(a, b)
                    .into_iter()
                    .any(|p| !meets(a, p) || !meets(b, p))
                {
                    return None;
                }
            }
        }
        let region = Self { curves };
        let loops = region.loops();
        if loops.is_empty() {
            return None;
        }
        for (i, inner) in loops.iter().enumerate() {
            let first = inner.first()?;
            let sample = first.midpoint();
            let mut depth = 0;
            for (j, outer) in loops.iter().enumerate() {
                if i != j && odd(outer, sample)? {
                    depth += 1;
                }
            }
            if depth > 1 {
                return None;
            }
        }
        Some(region)
    }

    fn loops(&self) -> Vec<Vec<Curve>> {
        let mut rest: Vec<Curve> = self.curves.clone();
        let mut loops = Vec::new();
        while let Some(seed) = rest.pop() {
            let mut end = seed.b;
            let mut ring = vec![seed];
            while let Some(i) = rest.iter().position(|c| near(end, c.a) || near(end, c.b)) {
                let c = rest.remove(i);
                end = if near(end, c.a) { c.b } else { c.a };
                ring.push(c);
            }
            loops.push(ring);
        }
        loops
    }

    /// Whether `p` lies in the material or on its boundary.
    fn contains(&self, p: P) -> bool {
        self.curves.iter().any(|c| c.contains(p)) || odd(&self.curves, p) == Some(true)
    }

    /// Whether the whole segment lies in the material: exact, since it can leave the material
    /// only where it meets the boundary.
    fn contains_segment(&self, a: P, b: P) -> bool {
        if !self.contains(a) || !self.contains(b) {
            return false;
        }
        if near(a, b) {
            return true;
        }
        let d = sub(b, a);
        let edge = line(a, b, 0);
        let mut at: Vec<f64> = vec![0.0, 1.0];
        for c in &self.curves {
            at.extend(
                intersections(&edge, c)
                    .into_iter()
                    .map(|p| dot(sub(p, a), d) / dot(d, d)),
            );
        }
        at.sort_by(f64::total_cmp);
        at.iter()
            .zip(at.iter().skip(1))
            .all(|(s, t)| self.contains(add(a, mul(d, (s + t) * 0.5))))
    }

    /// The intervals of the first coordinate at which this section holds the whole range
    /// `low..high` of the second, or with `any`, some of it.
    pub(in crate::history) fn across(&self, (low, high): (f64, f64), any: bool) -> Vec<(f64, f64)> {
        let mut at = Vec::new();
        curve_heights(self.curves.iter(), &|p| p[0], &mut at);
        at.sort_by(f64::total_cmp);
        let (Some(&min), Some(&max)) = (at.first(), at.last()) else {
            return Vec::new();
        };
        for h in [low, high] {
            let edge = line([min - 1.0, h], [max + 1.0, h], 0);
            for c in &self.curves {
                at.extend(intersections(&edge, c).into_iter().map(|p| p[0]));
            }
        }
        at.sort_by(f64::total_cmp);
        at.dedup_by(|x, y| (*x - *y).abs() <= EPS);
        let mut out: Vec<(f64, f64)> = Vec::new();
        for (&from, &to) in at.iter().zip(at.iter().skip(1)) {
            let w = (from + to) * 0.5;
            let found = if any {
                self.meets_upright(w, low, high)
            } else {
                self.contains_segment([w, low], [w, high])
            };
            if !found {
                continue;
            }
            match out.last_mut() {
                Some(last) if last.1 >= from - EPS => last.1 = to,
                _ => out.push((from, to)),
            }
        }
        out
    }

    /// Whether some length of the segment from `low` to `high` at `w` lies in the material.
    fn meets_upright(&self, w: f64, low: f64, high: f64) -> bool {
        let edge = line([w, low], [w, high], 0);
        let mut at = vec![low, high];
        for c in &self.curves {
            at.extend(intersections(&edge, c).into_iter().map(|p| p[1]));
        }
        at.sort_by(f64::total_cmp);
        at.iter()
            .zip(at.iter().skip(1))
            .any(|(s, t)| t - s > EPS && self.contains([w, (s + t) * 0.5]))
    }

    /// The first distance along the unit direction `d` at which `p` is in the material.
    fn entry(&self, p: P, d: P) -> Option<f64> {
        if self.contains(p) {
            return Some(0.0);
        }
        let ray = line(p, add(p, d), 0);
        self.curves
            .iter()
            .flat_map(|c| {
                carrier_points(&ray, c)
                    .into_iter()
                    .filter(|q| c.contains(*q) && cross(d, sub(*q, p)).abs() <= EPS)
                    .map(|q| dot(sub(q, p), d))
                    .filter(|t| *t > EPS)
                    .collect::<Vec<_>>()
            })
            .filter(|t| self.contains(add(p, mul(d, *t))))
            .min_by(f64::total_cmp)
    }
}

impl Stock for Region {
    fn holds_segment(&self, a: P, b: P) -> bool {
        self.contains_segment(a, b)
    }

    fn reach(&self, p: P, d: P) -> Option<f64> {
        self.entry(p, d)
    }

    fn heights(&self, height: &dyn Fn(P) -> f64, out: &mut Vec<f64>) {
        curve_heights(self.curves.iter(), height, out);
    }
}

fn curve_heights<'a>(
    curves: impl Iterator<Item = &'a Curve>,
    height: &dyn Fn(P) -> f64,
    out: &mut Vec<f64>,
) {
    for c in curves {
        out.extend([height(c.a), height(c.b)]);
        if let Some((center, r, _, _)) = c.arc {
            let h = height(center);
            out.extend([h - r, h + r]);
        }
    }
}

/// One earlier straight step, seen from the sketch that asks.
pub(in crate::history) struct Layer {
    pub(in crate::history) region: Region,
    /// The heights it fills above the asking sketch. A cut through everything has no end.
    pub(in crate::history) span: (f64, f64),
    pub(in crate::history) adds: bool,
}

/// The material that several earlier steps left over the heights of one join. A point counts
/// only when it is in that material, or on its surface, at every one of those heights.
pub(in crate::history) struct Material {
    /// In the order of the history.
    layers: Vec<Layer>,
    /// The layers present in each slice between two heights where a step starts or ends.
    bands: Vec<Vec<usize>>,
}

impl Material {
    pub(in crate::history) fn new(layers: Vec<Layer>, (low, high): (f64, f64)) -> Self {
        let mut at = vec![low, high];
        at.extend(
            layers
                .iter()
                .flat_map(|layer| [layer.span.0, layer.span.1])
                .filter(|h| *h > low + EPS && *h < high - EPS),
        );
        at.sort_by(f64::total_cmp);
        at.dedup_by(|x, y| (*x - *y).abs() <= EPS);
        let bands = at
            .iter()
            .zip(at.iter().skip(1))
            .map(|(x, y)| {
                let middle = (x + y) * 0.5;
                layers
                    .iter()
                    .enumerate()
                    .filter(|(_, l)| l.span.0 <= middle && middle <= l.span.1)
                    .map(|(i, _)| i)
                    .collect()
            })
            .collect();
        Self { layers, bands }
    }

    fn curves(&self) -> impl Iterator<Item = &Curve> {
        self.layers
            .iter()
            .flat_map(|layer| layer.region.curves.iter())
    }

    /// Looks just beside `p`, so a point on a wall that a cut made still counts.
    fn holds(&self, p: P) -> bool {
        !self.bands.is_empty()
            && self.bands.iter().all(|band| {
                (0..8).any(|k| {
                    let angle = 0.3 + f64::from(k) * std::f64::consts::FRAC_PI_4;
                    let q = add(p, mul([angle.cos(), angle.sin()], 4.0 * EPS));
                    band.iter().filter_map(|i| self.layers.get(*i)).fold(
                        false,
                        |material, layer| {
                            if layer.region.contains(q) {
                                layer.adds
                            } else {
                                material
                            }
                        },
                    )
                })
            })
    }
}

impl Stock for Material {
    fn holds_segment(&self, a: P, b: P) -> bool {
        if !self.holds(a) || !self.holds(b) {
            return false;
        }
        if near(a, b) {
            return true;
        }
        let d = sub(b, a);
        let edge = line(a, b, 0);
        let mut at: Vec<f64> = vec![0.0, 1.0];
        for c in self.curves() {
            at.extend(
                intersections(&edge, c)
                    .into_iter()
                    .map(|p| dot(sub(p, a), d) / dot(d, d)),
            );
        }
        at.sort_by(f64::total_cmp);
        at.iter()
            .zip(at.iter().skip(1))
            .all(|(s, t)| self.holds(add(a, mul(d, (s + t) * 0.5))))
    }

    fn reach(&self, p: P, d: P) -> Option<f64> {
        if self.holds(p) {
            return Some(0.0);
        }
        let ray = line(p, add(p, d), 0);
        self.curves()
            .flat_map(|c| {
                carrier_points(&ray, c)
                    .into_iter()
                    .filter(|q| c.contains(*q) && cross(d, sub(*q, p)).abs() <= EPS)
                    .map(|q| dot(sub(q, p), d))
                    .filter(|t| *t > EPS)
                    .collect::<Vec<_>>()
            })
            .filter(|t| self.holds(add(p, mul(d, *t))))
            .min_by(f64::total_cmp)
    }

    fn heights(&self, height: &dyn Fn(P) -> f64, out: &mut Vec<f64>) {
        curve_heights(self.curves(), height, out);
    }
}

/// Whether a ray from `p` crosses `curves` an odd number of times; `None` when every tried
/// direction runs through an end or along a curve.
fn odd(curves: &[Curve], p: P) -> Option<bool> {
    let reach = curves
        .iter()
        .flat_map(|c| {
            let extra = c.arc.map_or(0.0, |(_, r, _, _)| 2.0 * r);
            [c.a, c.b].map(|q| {
                let [x, y] = sub(q, p);
                x.hypot(y) + extra
            })
        })
        .fold(0.0, f64::max)
        * 2.0
        + 1.0;
    'angle: for angle in [0.137_f64, 1.013, 2.291, 3.777, 5.193] {
        let ray = line(p, add(p, mul([angle.cos(), angle.sin()], reach)), 0);
        let mut hits: Vec<P> = Vec::new();
        for c in curves {
            // A ray that only touches an arc does not change sides there.
            if let Some((center, r, _, _)) = c.arc {
                let across = cross([angle.cos(), angle.sin()], sub(center, p)).abs();
                if (across - r).abs() <= EPS {
                    continue 'angle;
                }
            }
            for q in intersections(&ray, c) {
                if near(q, c.a) || near(q, c.b) || hits.iter().any(|h| near(*h, q)) {
                    continue 'angle;
                }
                hits.push(q);
            }
        }
        return Some(hits.len() % 2 == 1);
    }
    None
}

/// The two ends joined inside the material: each end runs on along its own direction until it
/// is inside, then straight to the other, or else both run on to one line parallel to the chord.
fn close_ends(a: P, da: P, b: P, db: P, region: &impl Stock) -> Option<(P, P)> {
    let unit = |d: P| mul(d, 1.0 / dot(d, d).sqrt());
    let (da, db) = (unit(da), unit(db));
    let at = |p: P, d: P, t: f64| if t <= EPS { p } else { add(p, mul(d, t)) };
    let fits = |x: P, y: P| !near(x, y) && region.holds_segment(x, y);
    if let (Some(s), Some(t)) = (region.reach(a, da), region.reach(b, db)) {
        let (x, y) = (at(a, da, s), at(b, db, t));
        if fits(x, y) {
            return Some((x, y));
        }
    }
    if near(a, b) {
        return None;
    }
    let chord = unit(sub(b, a));
    let height = |p: P| cross(chord, sub(p, a));
    let (ha, hb) = (cross(chord, da), cross(chord, db));
    if ha.abs() <= 1e-9 || hb.abs() <= 1e-9 {
        return None;
    }
    // Candidate offsets lie between the heights of the boundary's ends and arc extremes.
    let mut heights = vec![0.0];
    region.heights(&height, &mut heights);
    heights.sort_by(f64::total_cmp);
    heights.dedup_by(|x, y| (*x - *y).abs() <= EPS);
    let mut offsets: Vec<f64> = heights
        .iter()
        .zip(heights.iter().skip(1))
        .map(|(x, y)| (x + y) * 0.5)
        .collect();
    offsets.extend(heights);
    offsets.sort_by(|x, y| x.abs().total_cmp(&y.abs()));
    offsets.into_iter().find_map(|h| {
        let (s, t) = (h / ha, h / hb);
        if s < -EPS || t < -EPS {
            return None;
        }
        let (x, y) = (at(a, da, s), at(b, db, t));
        fits(x, y).then_some((x, y))
    })
}

/// Whether two curves of one closed boundary are proven to meet only at ends they share.
fn meet_at_ends(a: &Curve, b: &Curve, work: &mut usize) -> bool {
    let shares = |c: &Curve, p: P| near(p, c.a) || near(p, c.b);
    if a.spline.is_none() && b.spline.is_none() {
        return intersections(a, b)
            .into_iter()
            .all(|p| shares(a, p) && shares(b, p));
    }
    let joints: Vec<P> = [b.a, b.b].into_iter().filter(|p| shares(a, *p)).collect();
    match joints.as_slice() {
        [] => clearance::apart(&a.pieces(), &b.pieces(), None, work),
        [joint] => clearance::apart(&a.pieces(), &b.pieces(), Some(*joint), work),
        // A spline closed by one straight edge: each half of the edge has one shared end.
        _ => {
            let (edge, other) = if b.arc.is_none() && b.spline.is_none() {
                (b, a)
            } else {
                (a, b)
            };
            if edge.arc.is_some() || edge.spline.is_some() {
                return false;
            }
            let middle = edge.midpoint();
            [edge.a, edge.b].into_iter().all(|end| {
                clearance::apart(
                    &other.pieces(),
                    &line(end, middle, 0).pieces(),
                    Some(end),
                    work,
                )
            })
        }
    }
}

/// Closes a join's open profile with edges inside `region`, the material of the input body in
/// the profile's own coordinates. The closed region lies on the stated side of the profile.
pub(in crate::history) fn enclose_join(
    entities: &[Value],
    side: Option<&str>,
    region: &impl Stock,
) -> Result<Vec<Value>, String> {
    let left = match side {
        Some("left") => true,
        Some("right") => false,
        _ => return Err(
            "an open profile join needs a resolved left or right material side; not supported yet"
                .into(),
        ),
    };
    let curves: Vec<Curve> = entities
        .iter()
        .filter(|r| r.get("construction").and_then(Value::as_bool) != Some(true))
        // A point, such as a hole center in the same sketch, bounds no region.
        .filter(|r| r.pointer("/geometry/kind").and_then(Value::as_str) != Some("point"))
        .map(Curve::read)
        .collect::<Result<_, _>>()?;
    if curves.is_empty() || curves.len() > 512 {
        return Err("an open profile exceeds the chain resolution limit; not supported yet".into());
    }
    let mut work = clearance::WORK;
    if curves
        .iter()
        .any(|c| c.spline.is_some() && !clearance::simple(&c.pieces(), &mut work))
    {
        return Err(
            "an open profile spline cannot be proven free of crossing itself; not supported yet"
                .into(),
        );
    }
    let (paths, closed) = walk(&curves)?;
    if closed {
        return Err("a closed loop mixed with an open chain is not supported yet".into());
    }
    let outside =
        "an open profile join has no closing edge inside the input body; not supported yet";
    let next = entities.len();
    let mut ring: Vec<Curve> = Vec::new();
    let add_line = |ring: &mut Vec<Curve>, a: P, b: P| {
        if !near(a, b) {
            let id = next + ring.len();
            ring.push(line(a, b, id));
        }
    };
    let strip = match paths.as_slice() {
        [path] => {
            let first = path.first().ok_or("an open profile has no curves")?;
            let last = path.last().ok_or("an open profile has no curves")?;
            let (back, on) = (mul(first.tangent(false), -1.0), last.tangent(true));
            if [back, on].iter().any(|d| dot(*d, *d).sqrt() <= 1e-12) {
                return Err("an open profile has no outward tangent; not supported yet".into());
            }
            let (a, b) = close_ends(first.a, back, last.b, on, region).ok_or(outside)?;
            add_line(&mut ring, a, first.a);
            ring.extend(path.iter().cloned());
            add_line(&mut ring, last.b, b);
            add_line(&mut ring, b, a);
            false
        }
        [one, two] => {
            let (Some(a), Some(b)) = (one.first(), two.first()) else {
                return Err("an open profile has no curves".into());
            };
            let d = sub(a.b, a.a);
            let e = sub(b.b, b.a);
            let lengths = dot(d, d).sqrt() * dot(e, e).sqrt();
            if one.len() != 1
                || two.len() != 1
                || a.arc.is_some()
                || b.arc.is_some()
                || a.spline.is_some()
                || b.spline.is_some()
                || cross(d, sub(b.a, a.a)).abs() <= EPS * dot(d, d).sqrt()
                || cross(d, e).abs() > 1e-12 * lengths
            {
                return Err(
                    "an open profile join with two chains needs two parallel lines; not supported yet"
                        .into(),
                );
            }
            let b = if dot(d, e) < 0.0 {
                b.reversed()
            } else {
                b.clone()
            };
            let (a0, b0) =
                close_ends(a.a, mul(d, -1.0), b.a, mul(d, -1.0), region).ok_or(outside)?;
            let (a1, b1) = close_ends(a.b, d, b.b, d, region).ok_or(outside)?;
            add_line(&mut ring, a0, a.a);
            ring.push(a.clone());
            add_line(&mut ring, a.b, a1);
            add_line(&mut ring, a1, b1);
            add_line(&mut ring, b1, b.b);
            ring.push(b.reversed());
            add_line(&mut ring, b.a, b0);
            add_line(&mut ring, b0, a0);
            true
        }
        _ => return Err(
            "an open profile join needs one or two open chains; more chains are not supported yet"
                .into(),
        ),
    };
    for (i, a) in ring.iter().enumerate() {
        for b in ring.iter().skip(i + 1) {
            if !meet_at_ends(a, b, &mut work) {
                return Err(if a.spline.is_some() || b.spline.is_some() {
                    "an open profile spline cannot be proven clear of the join's closing boundary or another source curve; not supported yet"
                } else {
                    "an open profile join closing boundary crosses its profile; not supported yet"
                }
                .into());
            }
        }
    }
    let origin = ring.first().ok_or("an open profile has no curves")?.a;
    let (area, size) = ring.iter().fold((0.0, 0.0), |(area, size), c| {
        let (a, s) = c.twice_area(origin);
        (area + a, size + s)
    });
    let resolved = area.is_finite() && area.abs() > EPS.max(1e-12 * size);
    if !resolved {
        return Err("an open profile join encloses no resolved area; not supported yet".into());
    }
    // Two parallel lines bound the strip between them whichever side is stated; every join is
    // compared with a stored result.
    if !strip && (area > 0.0) != left {
        return Err(
            "an open profile join closes on the other side of its profile than the material side; not supported yet"
                .into(),
        );
    }
    Ok(ring.into_iter().map(|c| c.row).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The closed loops through `loops`, as a base profile.
    fn region(loops: &[&[P]]) -> Region {
        let rows: Vec<Value> = loops
            .iter()
            .flat_map(|corners| {
                corners
                    .iter()
                    .zip(corners.iter().cycle().skip(1))
                    .take(corners.len())
                    .map(|(a, b)| line(*a, *b, 0).row)
            })
            .collect();
        Region::read(&rows, |p| p).unwrap()
    }
    const BASE: &[P] = &[[-5.0, -3.0], [5.0, -3.0], [5.0, 1.0], [-5.0, 1.0]];
    /// A bulge above the base, its free ends at height `end`.
    fn bulge(end: f64) -> Vec<Value> {
        vec![
            line([-2.0, end], [-2.0, 4.0], 0).row,
            line([-2.0, 4.0], [2.0, 4.0], 1).row,
            line([2.0, 4.0], [2.0, end], 2).row,
        ]
    }
    /// The lines `enclose_join` adds, as their ends.
    fn added(rows: &[Value], result: &[Value]) -> Vec<(P, P)> {
        result
            .iter()
            .filter(|row| !rows.contains(row))
            .map(|row| Curve::read(row).map(|c| (c.a, c.b)).unwrap())
            .collect()
    }
    #[test]
    fn a_join_closes_along_the_body_or_runs_on_to_reach_it() {
        let base = region(&[BASE]);
        for (end, lines) in [(1.0, 1), (2.0, 3)] {
            let rows = bulge(end);
            let result = enclose_join(&rows, Some("right"), &base).unwrap();
            let helpers = added(&rows, &result);
            assert_eq!(helpers.len(), lines);
            assert!(helpers
                .iter()
                .any(|(a, b)| (a[1] - 1.0).abs() < EPS && (b[1] - 1.0).abs() < EPS));
            assert!(enclose_join(&rows, Some("left"), &base)
                .unwrap_err()
                .contains("other side"));
        }
    }
    #[test]
    fn a_hole_under_the_closing_edge_gives_another_connection() {
        let holed = region(&[BASE, &[[-1.0, -1.0], [1.0, -1.0], [1.0, 0.8], [-1.0, 0.8]]]);
        let rows = bulge(0.5);
        let result = enclose_join(&rows, Some("right"), &holed).unwrap();
        let closing = added(&rows, &result)
            .into_iter()
            .find(|(a, b)| (a[1] - b[1]).abs() < EPS)
            .unwrap();
        assert!(holed.contains_segment(closing.0, closing.1));
        assert!((closing.0[1] - 0.5).abs() > EPS);
    }
    #[test]
    fn a_profile_that_misses_the_body_is_refused() {
        let far = region(&[&[[10.0, 10.0], [12.0, 10.0], [12.0, 12.0], [10.0, 12.0]]]);
        assert!(enclose_join(&bulge(1.0), Some("right"), &far)
            .unwrap_err()
            .contains("no closing edge inside"));
    }
    #[test]
    fn parallel_lines_join_two_bodies_with_either_side() {
        let bars = region(&[BASE, &[[-5.0, 5.0], [5.0, 5.0], [5.0, 7.0], [-5.0, 7.0]]]);
        let rows = vec![
            line([-1.0, 2.0], [-1.0, 4.0], 0).row,
            line([1.0, 4.0], [1.0, 2.0], 1).row,
        ];
        for side in ["left", "right"] {
            let result = enclose_join(&rows, Some(side), &bars).unwrap();
            assert_eq!(added(&rows, &result).len(), 6);
        }
    }
    #[test]
    fn a_mirrored_base_profile_keeps_its_arcs() {
        let turn = std::f64::consts::PI;
        let rows = vec![
            line([-1.0, 0.0], [1.0, 0.0], 0).row,
            json!({"geometry":{"kind":"arc","center":{"u":0.0,"v":0.0},"radius":1.0,"start_angle":0.0,"end_angle":turn}}),
        ];
        let above = Region::read(&rows, |p| p).unwrap();
        let below = Region::read(&rows, |[x, y]| [x, -y]).unwrap();
        assert!(above.contains([0.0, 0.9]) && !above.contains([0.0, -0.9]));
        assert!(below.contains([0.0, -0.9]) && !below.contains([0.0, 0.9]));
    }
    /// Every line a join adds is an extension of an open end or lies in the material whole.
    fn assert_touches_nothing_else(rows: &[Value], result: &[Value], base: &Region) {
        let ends: Vec<Curve> = rows.iter().map(|r| Curve::read(r).unwrap()).collect();
        for (a, b) in added(rows, result) {
            let extension = ends.iter().any(|c| {
                [(c.a, c.tangent(false)), (c.b, c.tangent(true))]
                    .iter()
                    .any(|(p, d)| {
                        (near(*p, a) || near(*p, b))
                            && cross(*d, sub(b, a)).abs() <= EPS * dot(*d, *d).sqrt()
                    })
            });
            assert!(extension || base.contains_segment(a, b), "{a:?} {b:?}");
        }
    }
    #[test]
    fn ends_on_the_edge_and_on_the_corners_of_the_body_need_no_extension() {
        let base = region(&[BASE]);
        for x in [2.0, 5.0] {
            let rows = vec![
                line([-x, 1.0], [-x, 4.0], 0).row,
                line([-x, 4.0], [x, 4.0], 1).row,
                line([x, 4.0], [x, 1.0], 2).row,
            ];
            let result = enclose_join(&rows, Some("right"), &base).unwrap();
            let helpers = added(&rows, &result);
            assert_eq!(helpers.len(), 1, "{x}");
            assert_touches_nothing_else(&rows, &result, &base);
        }
    }
    #[test]
    fn a_tangent_arc_at_the_end_runs_on_straight_into_the_body() {
        let base = region(&[BASE]);
        // The arc ends pointing straight down, above the body.
        for radius in [1.0, 1000.0] {
            let wide = region(&[&[
                [-5.0, -3.0],
                [2.0 * radius, -3.0],
                [2.0 * radius, 1.0],
                [-5.0, 1.0],
            ]]);
            let base = if radius > 1.0 { &wide } else { &base };
            let rows = vec![
                line([-2.0, 1.0], [-2.0, 2.0 + radius], 0).row,
                line([-2.0, 2.0 + radius], [0.0, 2.0 + radius], 1).row,
                json!({"id":"arc","geometry":{"kind":"arc","center":{"u":0.0,"v":2.0},
                    "radius":radius,"start_angle":std::f64::consts::FRAC_PI_2,"end_angle":0.0}}),
            ];
            let result = enclose_join(&rows, Some("right"), base).unwrap();
            assert_touches_nothing_else(&rows, &result, base);
            assert!(added(&rows, &result)
                .iter()
                .any(|(a, b)| near(*a, [radius, 2.0]) && near(*b, [radius, 1.0])));
        }
    }
    #[test]
    fn an_extension_over_a_hole_stops_at_the_first_material() {
        // The hole is under the left end, inside the top edge.
        let holed = region(&[
            BASE,
            &[[-2.5, -1.0], [-1.5, -1.0], [-1.5, 0.5], [-2.5, 0.5]],
        ]);
        let rows = bulge(2.0);
        let result = enclose_join(&rows, Some("right"), &holed).unwrap();
        assert_touches_nothing_else(&rows, &result, &holed);
        assert!(added(&rows, &result)
            .iter()
            .all(|(a, b)| a[1] >= 1.0 - EPS && b[1] >= 1.0 - EPS));
    }
    #[test]
    fn a_body_that_only_one_end_reaches_is_refused() {
        let narrow = region(&[&[[-3.0, -3.0], [0.0, -3.0], [0.0, 1.0], [-3.0, 1.0]]]);
        assert!(enclose_join(&bulge(2.0), Some("right"), &narrow)
            .unwrap_err()
            .contains("no closing edge inside"));
    }
    #[test]
    fn a_join_needs_a_stated_side() {
        let base = region(&[BASE]);
        for side in [None, Some("both")] {
            assert!(enclose_join(&bulge(1.0), side, &base)
                .unwrap_err()
                .contains("resolved left or right"));
        }
    }
    #[test]
    fn a_spline_join_closes_with_one_edge_or_is_refused() {
        let base = region(&[BASE]);
        let spline = |poles: &[P]| {
            let knots: Vec<f64> = [0.0, 1.0]
                .iter()
                .flat_map(|k| std::iter::repeat_n(*k, poles.len()))
                .collect();
            let points: Vec<Value> = poles.iter().map(|[u, v]| json!({"u":u,"v":v})).collect();
            json!({"id":"spline","geometry":{"kind":"nurbs","curve":{"degree":poles.len() - 1,
                "periodic":false,"knots":knots,"poles":{"kind":"polynomial","points":points}}}})
        };
        let rows = vec![spline(&[[-2.0, 1.0], [-2.0, 4.0], [2.0, 4.0], [2.0, 1.0]])];
        let result = enclose_join(&rows, Some("right"), &base).unwrap();
        assert!(result.contains(&rows[0]));
        assert_eq!(added(&rows, &result).len(), 1);
        assert!(enclose_join(&rows, Some("left"), &base)
            .unwrap_err()
            .contains("other side"));
        // The spline dips through the closing edge between its ends.
        let dips = vec![spline(&[[-2.0, 1.0], [-1.0, 6.0], [1.0, -8.0], [2.0, 1.0]])];
        assert!(enclose_join(&dips, Some("right"), &base)
            .unwrap_err()
            .contains("spline cannot be proven clear"));
    }
    fn layer(corners: &[P], span: (f64, f64), adds: bool) -> Layer {
        Layer {
            region: region(&[corners]),
            span,
            adds,
        }
    }
    #[test]
    fn a_join_closes_on_walls_of_two_earlier_steps() {
        // Each step holds one end; neither holds the closing edge.
        let left = [[-5.0, -3.0], [0.0, -3.0], [0.0, 1.0], [-5.0, 1.0]];
        let right = [[0.0, -3.0], [5.0, -3.0], [5.0, 1.0], [0.0, 1.0]];
        for one in [left, right] {
            assert!(enclose_join(&bulge(2.0), Some("right"), &region(&[&one])).is_err());
        }
        let both = Material::new(
            vec![
                layer(&left, (0.0, 4.0), true),
                layer(&right, (0.0, 4.0), true),
            ],
            (0.0, 2.0),
        );
        let rows = bulge(2.0);
        let result = enclose_join(&rows, Some("right"), &both).unwrap();
        let helpers = added(&rows, &result);
        assert_eq!(helpers.len(), 3);
        assert!(helpers
            .iter()
            .any(|(a, b)| (a[1] - 1.0).abs() < EPS && (b[1] - 1.0).abs() < EPS));
    }
    #[test]
    fn a_join_runs_on_to_the_floor_of_a_later_cut() {
        let notch = [[-3.0, 0.0], [3.0, 0.0], [3.0, 2.0], [-3.0, 2.0]];
        // The cut goes through every height, so the floor of its notch is at 0.
        let stock = Material::new(
            vec![
                layer(BASE, (0.0, 4.0), true),
                layer(&notch, (f64::NEG_INFINITY, f64::INFINITY), false),
            ],
            (0.0, 4.0),
        );
        let rows = bulge(1.0);
        let result = enclose_join(&rows, Some("right"), &stock).unwrap();
        let helpers = added(&rows, &result);
        assert_eq!(helpers.len(), 3);
        assert!(helpers
            .iter()
            .any(|(a, b)| a[1].abs() < EPS && b[1].abs() < EPS));
    }
    #[test]
    fn a_height_that_no_step_fills_leaves_nothing_to_close_on() {
        for (first, second) in [((0.0, 1.0), (2.0, 4.0)), ((0.0, 2.0), (0.0, 3.0))] {
            let stock = Material::new(
                vec![layer(BASE, first, true), layer(BASE, second, true)],
                (0.0, 4.0),
            );
            assert!(enclose_join(&bulge(1.0), Some("right"), &stock)
                .unwrap_err()
                .contains("no closing edge inside"));
        }
        let stacked = Material::new(
            vec![layer(BASE, (0.0, 2.0), true), layer(BASE, (2.0, 4.0), true)],
            (0.0, 4.0),
        );
        assert!(enclose_join(&bulge(1.0), Some("right"), &stacked).is_ok());
    }
    #[test]
    fn a_section_across_counts_full_height_for_material_and_any_for_a_cut() {
        // An L: the foot is 1 high from 0 to 4, the upright reaches 5 from 0 to 1.
        let l = region(&[&[
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 1.0],
            [1.0, 1.0],
            [1.0, 5.0],
            [0.0, 5.0],
        ]]);
        for (range, any, end) in [
            ((0.5, 3.0), false, 1.0),
            ((0.5, 3.0), true, 4.0),
            ((2.0, 3.0), true, 1.0),
        ] {
            let found = l.across(range, any);
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].0.abs() < 1e-6 && (found[0].1 - end).abs() < 1e-6);
        }
        assert!(l.across((6.0, 7.0), true).is_empty());
    }
    #[test]
    fn a_base_profile_with_a_spline_is_not_used() {
        let mut rows: Vec<Value> = vec![line([0.0, 0.0], [1.0, 0.0], 0).row];
        rows.push(
            json!({"geometry":{"kind":"nurbs","curve":{"degree":2,"periodic":false,
            "knots":[0.0,0.0,0.0,1.0,1.0,1.0],"poles":{"kind":"polynomial","points":[
            {"u":1.0,"v":0.0},{"u":0.5,"v":1.0},{"u":0.0,"v":0.0}]}}}}),
        );
        assert!(Region::read(&rows, |p| p).is_none());
    }
}
