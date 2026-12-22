//! Close directed open profiles against a finite helper rectangle.
use serde_json::{json, Value};

use super::sketch::{number, p2, COINCIDENT};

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
}
impl Curve {
    fn read(row: &Value) -> Result<Self, String> {
        let bad = "an open profile needs finite lines and arcs; other curves are not supported yet";
        let g = row.get("geometry").ok_or(bad)?;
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
        })
    }
    /// The curve walked the other way; its row keeps the stored direction.
    fn reversed(&self) -> Self {
        Self {
            row: self.row.clone(),
            a: self.b,
            b: self.a,
            arc: self.arc.map(|(c, r, s, e)| (c, r, e, s)),
        }
    }
    fn tangent(&self, end: bool) -> P {
        if let Some((_, _, s, e)) = self.arc {
            let t = if end { e } else { s };
            mul([-t.sin(), t.cos()], (e - s).signum())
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
}
fn line(a: P, b: P, id: usize) -> Curve {
    let [u, v] = a;
    let [x, y] = b;
    Curve {
        a,
        b,
        arc: None,
        row: json!({"id":format!("open-helper-{id}"),"construction":false,"geometry":{"kind":"line","start":{"u":u,"v":v},"end":{"u":x,"v":y}}}),
    }
}
// Analytic intersections keep tangent extensions exact, including against arcs.
fn intersections(a: &Curve, b: &Curve) -> Vec<P> {
    let mut points = Vec::new();
    match (a.arc, b.arc) {
        (None, None) => {
            let d = sub(a.b, a.a);
            let e = sub(b.b, b.a);
            let den = cross(d, e);
            if den.abs() > 1e-12 * dot(d, d).sqrt() * dot(e, e).sqrt() {
                points.push(add(a.a, mul(d, cross(sub(b.a, a.a), e) / den)));
            } else {
                points.extend([a.a, a.b, b.a, b.b]);
            }
        }
        (None, Some((c, r, _, _))) | (Some((c, r, _, _)), None) => {
            let l = if a.arc.is_none() { a } else { b };
            let d = sub(l.b, l.a);
            let q = sub(l.a, c);
            let aa = dot(d, d);
            let bb = dot(q, d);
            let disc = bb * bb - aa * (dot(q, q) - r * r);
            if disc >= 0.0 {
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
                if h2 >= 0.0 {
                    let unit = mul(v, 1.0 / dist);
                    let [u, w] = unit;
                    for sign in [-1.0, 1.0] {
                        points.push(add(add(c, mul(unit, x)), mul([-w, u], sign * h2.sqrt())));
                    }
                }
            } else {
                points.extend([a.a, a.b, b.a, b.b]);
            }
        }
    }
    points
        .into_iter()
        .filter(|p| a.contains(*p) && b.contains(*p))
        .collect()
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
    start: f64,
    end: f64,
}

pub(super) fn enclose(
    entities: &[Value],
    corners: [P; 4],
    side: Option<&str>,
) -> Result<Vec<Value>, String> {
    let left = match side {
        Some("left") => true,
        Some("right") => false,
        _ => return Err(
            "an open profile cut needs a resolved left or right material side; not supported yet"
                .into(),
        ),
    };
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
        let first = path.first().ok_or("an open profile has no curves")?;
        let last = path.last().ok_or("an open profile has no curves")?;
        let a = extend(first.a, mul(first.tangent(false), -1.0), &corners)?;
        let b = extend(last.b, last.tangent(true), &corners)?;
        let begin = line(a, first.a, entities.len() + chains.len() * 2);
        let end = line(last.b, b, entities.len() + chains.len() * 2 + 1);
        let start = boundary(a, &corners)?.rem_euclid(4.0);
        let finish = boundary(b, &corners)?.rem_euclid(4.0);
        path.insert(0, begin);
        path.push(end);
        chains.push(Chain {
            curves: path,
            start,
            end: finish,
        });
    }
    if closed {
        return Err("a closed loop mixed with an open chain is not supported yet".into());
    }
    if chains.is_empty() || chains.len() > 2 {
        return Err(
            "an open profile cut needs one or two open chains; more chains are not supported yet"
                .into(),
        );
    }
    for (i, a) in chains.iter().enumerate() {
        for (j, b) in chains.iter().enumerate().skip(i) {
            for (u, c) in a.curves.iter().enumerate() {
                for (v, d) in b.curves.iter().enumerate() {
                    if i == j && v <= u {
                        continue;
                    }
                    let hits = intersections(c, d);
                    let adjacent = i == j && v == u + 1;
                    if hits
                        .iter()
                        .any(|p| !adjacent || !near(*p, c.b) || !near(*p, d.a))
                    {
                        let first_extension = u == 0 || u + 1 == a.curves.len();
                        let second_extension = v == 0 || v + 1 == b.curves.len();
                        let reason = match (first_extension, second_extension) {
                            (true, true) => "an open profile extension crosses another extension inside the helper rectangle; not supported yet",
                            (true, false) | (false, true) => "an open profile extension crosses a source chain inside the helper rectangle; not supported yet",
                            (false, false) => "open profile chains cross inside the helper rectangle; not supported yet",
                        };
                        return Err(reason.into());
                    }
                }
            }
        }
    }
    // A kept rectangle interval must be in the closing boundary of every chain.
    let closing = |chain: &Chain, t: f64| {
        let (a, b) = if left {
            (chain.end, chain.start)
        } else {
            (chain.start, chain.end)
        };
        (t - a).rem_euclid(4.0) < (b - a).rem_euclid(4.0)
    };
    let mut vertices: Vec<(f64, P)> = corners
        .iter()
        .enumerate()
        .map(|(i, p)| (i as f64, *p))
        .collect();
    for c in &chains {
        vertices.push((c.start, c.curves.first().ok_or("an open chain is empty")?.a));
        vertices.push((c.end, c.curves.last().ok_or("an open chain is empty")?.b));
    }
    vertices.sort_by(|a, b| a.0.total_cmp(&b.0));
    vertices.dedup_by(|a, b| near(a.1, b.1));
    let mut edges: Vec<(P, P, Vec<Value>)> = Vec::new();
    for (a, b) in vertices
        .iter()
        .zip(vertices.iter().cycle().skip(1))
        .take(vertices.len())
    {
        let mid = (a.0 + (b.0 - a.0).rem_euclid(4.0) * 0.5).rem_euclid(4.0);
        if chains.iter().all(|c| closing(c, mid)) {
            let helper = line(a.1, b.1, entities.len() + edges.len() + 8);
            edges.push((a.1, b.1, vec![helper.row]));
        }
    }
    for (i, c) in chains.iter().enumerate() {
        if !chains
            .iter()
            .enumerate()
            .all(|(j, other)| i == j || (closing(other, c.start) && closing(other, c.end)))
        {
            continue;
        }
        let a = c.curves.first().ok_or("an open chain is empty")?.a;
        let b = c.curves.last().ok_or("an open chain is empty")?.b;
        edges.push(if left {
            (a, b, c.curves.iter().map(|c| c.row.clone()).collect())
        } else {
            (b, a, c.curves.iter().rev().map(|c| c.row.clone()).collect())
        });
    }
    let ambiguous =
        "open profile material sides have no unique overlapping region; not supported yet";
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
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    const BOX: [P; 4] = [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];
    /// The area `enclose` leaves inside its one closed loop.
    fn area(rows: &[Value], side: &str) -> f64 {
        let result = enclose(rows, BOX, Some(side)).unwrap();
        let mut rest: Vec<_> = result.iter().map(|r| Curve::read(r).unwrap()).collect();
        for c in &rest {
            let meets = rest
                .iter()
                .filter(|d| near(c.b, d.a) || near(c.b, d.b))
                .count();
            assert_eq!(meets, 2);
        }
        // Source curves keep their stored direction; orient each by a boundary walk.
        let first = rest.remove(0);
        let origin = first.a;
        let mut p = first.b;
        let mut twice = cross(origin, p);
        while !rest.is_empty() {
            let i = rest
                .iter()
                .position(|c| near(p, c.a) || near(p, c.b))
                .unwrap();
            let c = rest.remove(i);
            let q = if near(p, c.a) { c.b } else { c.a };
            twice += cross(p, q);
            p = q;
        }
        assert!(near(p, origin));
        twice.abs() / 2.0
    }
    /// The side belongs to the first listed curve as it is stored, however the others run.
    #[test]
    fn the_first_listed_curve_gives_the_direction_of_its_chain() {
        const P0: P = [-3.0, -1.0];
        const P1: P = [-1.0, 1.0];
        const P2: P = [1.0, 1.0];
        const P3: P = [3.0, -0.5];
        let rows = |ends: &[(P, P)]| -> Vec<Value> {
            ends.iter()
                .enumerate()
                .map(|(id, (a, b))| line(*a, *b, id).row)
                .collect()
        };
        let forward = rows(&[(P0, P1), (P1, P2), (P2, P3)]);
        let (above, below) = (area(&forward, "left"), area(&forward, "right"));
        assert!((above + below - 100.0).abs() < EPS && (above - below).abs() > 1.0);
        for along in [
            [(P0, P1), (P2, P1), (P2, P3)],
            [(P0, P1), (P3, P2), (P2, P1)],
            [(P1, P2), (P0, P1), (P2, P3)],
            [(P1, P2), (P3, P2), (P1, P0)],
            [(P2, P3), (P1, P2), (P0, P1)],
        ] {
            assert!(
                (area(&rows(&along), "left") - above).abs() < EPS,
                "{along:?}"
            );
            assert!(
                (area(&rows(&along), "right") - below).abs() < EPS,
                "{along:?}"
            );
        }
        for against in [
            [(P1, P0), (P1, P2), (P2, P3)],
            [(P2, P1), (P0, P1), (P2, P3)],
            [(P3, P2), (P2, P1), (P1, P0)],
        ] {
            assert!(
                (area(&rows(&against), "left") - below).abs() < EPS,
                "{against:?}"
            );
            assert!(
                (area(&rows(&against), "right") - above).abs() < EPS,
                "{against:?}"
            );
        }
    }
    #[test]
    fn a_reversed_arc_closes_the_same_region() {
        let quarter = |start: f64, end: f64| json!({"id":"arc","geometry":{"kind":"arc","center":{"u":1.0,"v":1.0},"radius":1.0,"start_angle":start,"end_angle":end}});
        let straight = line([-1.0, 0.0], [1.0, 0.0], 0).row;
        let turn = std::f64::consts::FRAC_PI_2;
        for side in ["left", "right"] {
            let forward = area(&[straight.clone(), quarter(-turn, 0.0)], side);
            let backward = area(&[straight.clone(), quarter(0.0, -turn)], side);
            assert!((forward - backward).abs() < EPS, "{side}");
        }
    }
    #[test]
    fn l_chain_sides_partition_the_rectangle() {
        let rows = vec![
            line([-2.0, 0.0], [0.0, 0.0], 0).row,
            line([0.0, 0.0], [0.0, 2.0], 1).row,
        ];
        let areas = ["left", "right"].map(|side| area(&rows, side));
        assert!((areas.iter().sum::<f64>() - 100.0).abs() < EPS);
    }
    #[test]
    fn single_line_and_line_arc_close_exactly() {
        let straight = line([-1.0, 0.0], [1.0, 0.0], 0).row;
        for side in ["left", "right"] {
            assert!(enclose(std::slice::from_ref(&straight), BOX, Some(side)).is_ok());
        }
        let arc = json!({"id":"arc","geometry":{"kind":"arc","center":{"u":1.0,"v":1.0},"radius":1.0,"start_angle":-std::f64::consts::FRAC_PI_2,"end_angle":0.0}});
        for side in ["left", "right"] {
            let region = enclose(&[straight.clone(), arc.clone()], BOX, Some(side)).unwrap();
            assert!(region.contains(&arc));
        }
    }
    #[test]
    fn parallel_chains_keep_a_slot_and_refuse_disjoint_sides() {
        let a = line([-1.0, 1.0], [-1.0, -1.0], 0).row;
        let b = line([1.0, -1.0], [1.0, 1.0], 1).row;
        assert!(enclose(&[a.clone(), b.clone()], BOX, Some("left")).is_ok());
        assert!(enclose(&[a, b], BOX, Some("right"))
            .unwrap_err()
            .contains("no unique overlapping"));
    }
    #[test]
    fn crossing_extensions_and_mixed_loops_are_refused() {
        let crossing = vec![
            line([-1.0, 0.0], [-2.0, 1.0], 0).row,
            line([-2.0, 1.0], [2.0, 1.0], 1).row,
            line([2.0, 1.0], [1.0, 0.0], 2).row,
        ];
        assert!(enclose(&crossing, BOX, Some("left"))
            .unwrap_err()
            .contains("extension crosses"));
        let mut mixed = vec![
            line([-1.0, -1.0], [1.0, -1.0], 0).row,
            line([1.0, -1.0], [0.0, 1.0], 1).row,
            line([0.0, 1.0], [-1.0, -1.0], 2).row,
        ];
        mixed.push(line([-3.0, 2.0], [3.0, 2.0], 3).row);
        assert!(enclose(&mixed, BOX, Some("left"))
            .unwrap_err()
            .contains("closed loop mixed"));
        assert!(enclose(&crossing, BOX, None)
            .unwrap_err()
            .contains("material side"));
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::*;
    #[test]
    fn branching_unsupported_curves_and_extra_chains_have_reasons() {
        let bounds = [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];
        let branch = vec![
            line([-1.0, 0.0], [0.0, 0.0], 0).row,
            line([0.0, 0.0], [1.0, 0.0], 1).row,
            line([0.0, 0.0], [0.0, 1.0], 2).row,
        ];
        assert!(enclose(&branch, bounds, Some("left"))
            .unwrap_err()
            .contains("two free ends"));
        let circle = json!({"geometry":{"kind":"circle","center":{"u":0.0,"v":0.0},"radius":1.0}});
        assert!(enclose(&[circle], bounds, Some("left"))
            .unwrap_err()
            .contains("other curves"));
        let chains = vec![
            line([-1.0, -2.0], [1.0, -2.0], 0).row,
            line([-1.0, 0.0], [1.0, 0.0], 1).row,
            line([-1.0, 2.0], [1.0, 2.0], 2).row,
        ];
        assert!(enclose(&chains, bounds, Some("left"))
            .unwrap_err()
            .contains("more chains"));
    }
}
