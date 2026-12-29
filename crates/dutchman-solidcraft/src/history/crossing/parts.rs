//! The parts that solid curves divide a picked region into. SolidCraft finds each part as a
//! profile of its own, so naming the whole region takes a point in every one of them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::Value;

use super::super::sketch::{distance, number, P2};
use super::{
    chord_error, distance_to_edge, edges, inside, intersection, samples_at, CIRCLE_SAMPLES,
};

/// The closest two points can be and still be told apart (mm): ends within this are one point in
/// the written sketch.
const SNAP: f64 = super::super::sketch::GAP;
/// The most pieces of boundaries and curves that one region is divided with.
const MAX_PIECES: usize = 20_000;

/// A solid curve as points along it, and how far it can lie from the lines between them.
pub(in crate::history) struct Drawn {
    pub points: Vec<P2>,
    pub error: f64,
}

/// The points along a whole curve of a sketch. `None` for one that cannot be followed.
pub(in crate::history) fn drawn(entity: &Value) -> Option<Drawn> {
    let geometry = entity.get("geometry")?;
    let kind = geometry.get("kind")?.as_str()?;
    let (points, error) = match kind {
        "nurbs" => super::super::sketch::spline_boundary(geometry.get("curve"))
            .or_else(|| super::super::sketch::conic_boundary(geometry))?,
        "parabola" | "hyperbola" => super::super::sketch::conic_boundary(geometry)?,
        _ => {
            let points = samples_at(entity, true)?;
            let error = match kind {
                "arc" => {
                    let angle = |key: &str| number(geometry.get(key));
                    let sweep = (angle("end_angle")? - angle("start_angle")?).abs();
                    chord_error(geometry, sweep, points.len())?
                }
                "ellipse" => {
                    number(geometry.get("major_radius"))?
                        * (1.0 - (std::f64::consts::PI / CIRCLE_SAMPLES as f64).cos())
                }
                _ => chord_error(geometry, std::f64::consts::TAU, points.len())?,
            };
            (points, error)
        }
    };
    Some(Drawn { points, error })
}

/// What divides a region.
pub(in crate::history) enum Parts {
    /// Nothing: a point anywhere in it, outside closed curves that float in it, names it.
    Whole,
    /// The outlines of its parts, and the closed curves that float in it.
    Divided {
        parts: Vec<Vec<P2>>,
        floating: Vec<Vec<P2>>,
    },
}

/// One piece of a boundary (`curve` is `None`) or of a curve.
struct Piece {
    a: P2,
    b: P2,
    curve: Option<usize>,
    cuts: Vec<f64>,
}

impl Piece {
    fn at(&self, t: f64) -> P2 {
        super::along(self.a, self.b, t)
    }

    /// Where along it the point nearest `p` lies, from 0 to 1.
    fn nearest(&self, p: P2) -> f64 {
        let (dx, dy) = (self.b[0] - self.a[0], self.b[1] - self.a[1]);
        let length = dx * dx + dy * dy;
        if length <= 0.0 {
            return 0.0;
        }
        (((p[0] - self.a[0]) * dx + (p[1] - self.a[1]) * dy) / length).clamp(0.0, 1.0)
    }
}

/// Points of the plane, those within `reach` of each other one.
struct Nodes {
    reach: f64,
    points: Vec<P2>,
    cells: HashMap<(i64, i64), Vec<usize>>,
}

impl Nodes {
    fn cell(&self, p: P2) -> (i64, i64) {
        (
            (p[0] / self.reach).floor() as i64,
            (p[1] / self.reach).floor() as i64,
        )
    }

    fn id(&mut self, p: P2) -> usize {
        let (x, y) = self.cell(p);
        for (dx, dy) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (dx, dy))) {
            let near = self
                .cells
                .get(&(x.saturating_add(dx), y.saturating_add(dy)));
            for &at in near.into_iter().flatten() {
                if self
                    .points
                    .get(at)
                    .is_some_and(|q| distance(*q, p) <= self.reach)
                {
                    return at;
                }
            }
        }
        let at = self.points.len();
        self.points.push(p);
        self.cells.entry((x, y)).or_default().push(at);
        at
    }
}

/// The parts that `curves` divide the region inside `outer` and outside `holes` into. A curve
/// that only ends in the region, and one closed curve that touches nothing, divide nothing.
/// `error` is how far the boundaries can lie from their points. `None` when the curves cannot be
/// told apart, or when it takes more than `left` comparisons.
pub(in crate::history) fn parts(
    outer: &[P2],
    holes: &[Vec<P2>],
    curves: &[Drawn],
    error: f64,
    left: &mut usize,
) -> Option<Parts> {
    let bound = curves.iter().map(|curve| curve.error).fold(error, f64::max);
    let reach = (2.0 * bound).max(SNAP);
    let rings = || std::iter::once(outer).chain(holes.iter().map(Vec::as_slice));
    let mut pieces: Vec<Piece> = Vec::new();
    let piece = |(a, b): (P2, P2), curve| Piece {
        a,
        b,
        curve,
        cuts: vec![0.0, 1.0],
    };
    pieces.extend(rings().flat_map(edges).map(|edge| piece(edge, None)));
    let boundary = pieces.len();
    for (index, curve) in curves.iter().enumerate() {
        if super::disjoint(&curve.points, outer, reach) || !comes_in(curve, outer, reach, left)? {
            continue;
        }
        let steps = curve.points.iter().zip(curve.points.iter().skip(1));
        pieces.extend(steps.map(|(a, b)| piece((*a, *b), Some(index))));
    }
    if pieces.len() == boundary {
        return Some(Parts::Whole);
    }
    if pieces.len() > MAX_PIECES {
        return None;
    }
    cut(&mut pieces, boundary, reach, left)?;

    // The pieces between the cuts, as pairs of nodes, and the curve each is of.
    let mut nodes = Nodes {
        reach,
        points: Vec::new(),
        cells: HashMap::new(),
    };
    let mut links: BTreeMap<(usize, usize), Option<usize>> = BTreeMap::new();
    let mut ringed: BTreeSet<usize> = BTreeSet::new();
    let (ring, drawn) = pieces.split_at_mut(boundary);
    for part in ring.iter_mut().chain(drawn.iter_mut()) {
        part.cuts.sort_by(f64::total_cmp);
        for (from, to) in part.cuts.iter().zip(part.cuts.iter().skip(1)) {
            let ends = (nodes.id(part.at(*from)), nodes.id(part.at(*to)));
            if ends.0 == ends.1 {
                continue;
            }
            let key = (ends.0.min(ends.1), ends.0.max(ends.1));
            if part.curve.is_none() {
                ringed.extend([ends.0, ends.1]);
            } else {
                *left = left.checked_sub(boundary)?;
                let middle = part.at((from + to) / 2.0);
                let on_ring = || {
                    rings()
                        .flat_map(edges)
                        .any(|(a, b)| distance_to_edge(middle, a, b) <= reach)
                };
                if !inside(middle, outer)
                    || holes.iter().any(|hole| inside(middle, hole))
                    || on_ring()
                {
                    continue;
                }
            }
            links.entry(key).or_insert(part.curve);
        }
    }

    let loose = bridges(nodes.points.len(), &links);
    links.retain(|key, _| !loose.contains(key));
    let mut beside: Vec<Vec<usize>> = vec![Vec::new(); nodes.points.len()];
    for &(a, b) in links.keys() {
        beside.get_mut(a)?.push(b);
        beside.get_mut(b)?.push(a);
    }
    let mut held: BTreeSet<usize> = ringed.clone();
    let mut queue: Vec<usize> = ringed.into_iter().collect();
    while let Some(at) = queue.pop() {
        for &next in beside.get(at)? {
            if held.insert(next) {
                queue.push(next);
            }
        }
    }
    let mut floating = BTreeSet::new();
    let mut divides = false;
    for (&(a, _), curve) in &links {
        if let Some(curve) = curve {
            if held.contains(&a) {
                divides = true;
            } else {
                floating.insert(*curve);
            }
        }
    }
    if !divides {
        return Some(Parts::Whole);
    }
    // A closed curve of its own keeps its inside out of the part around it. What several curves
    // close together is not told apart.
    let floating = floating
        .into_iter()
        .map(|curve| {
            let points = &curves.get(curve)?.points;
            (distance(*points.first()?, *points.last()?) <= reach).then(|| points.clone())
        })
        .collect::<Option<Vec<_>>>()?;
    links.retain(|(a, _), _| held.contains(a));
    let traced = faces(&nodes.points, &links)?;
    let mut parts = Vec::with_capacity(traced.len());
    for face in traced {
        let around: f64 = edges(&face).map(|(a, b)| distance(a, b)).sum();
        // Too thin to be more than two readings of one boundary.
        if super::ring_area(&face) <= reach * around {
            continue;
        }
        let point = super::narrow_interior_point(&face, &[], 0.0, left)?;
        if !holes.iter().any(|hole| inside(point, hole)) {
            parts.push(face);
        }
    }
    Some(if parts.len() > 1 {
        Parts::Divided { parts, floating }
    } else {
        Parts::Whole
    })
}

/// Whether some of a curve lies inside `outer` or within `reach` of it.
fn comes_in(curve: &Drawn, outer: &[P2], reach: f64, left: &mut usize) -> Option<bool> {
    for (&a, &b) in curve.points.iter().zip(curve.points.iter().skip(1)) {
        *left = left.checked_sub(outer.len())?;
        let step = Piece {
            a,
            b,
            curve: None,
            cuts: Vec::new(),
        };
        if inside(a, outer)
            || inside(b, outer)
            || edges(outer).any(|(c, d)| {
                let side = Piece {
                    a: c,
                    b: d,
                    curve: None,
                    cuts: Vec::new(),
                };
                !far(&step, &side, reach)
                    && (!matches!(intersection(a, b, c, d), Ok(None))
                        || distance_to_edge(a, c, d) <= reach
                        || distance_to_edge(b, c, d) <= reach)
            })
        {
            return Some(true);
        }
    }
    Some(false)
}

/// Whether some of a curve lies inside the `part` of a region and apart from its outline: a loose
/// end or a closed curve that floats there.
pub(in crate::history) fn lies_in(curve: &Drawn, part: &[P2], error: f64) -> bool {
    let clear = (2.0 * error.max(curve.error)).max(SNAP);
    !super::disjoint(&curve.points, part, 0.0)
        && curve.points.iter().any(|&p| {
            inside(p, part) && edges(part).all(|(a, b)| distance_to_edge(p, a, b) > clear)
        })
}

/// Cuts each piece where it meets another. The first `boundary` pieces are of the region's
/// boundaries; what comes within `reach` of those is taken to lie on them.
fn cut(pieces: &mut [Piece], boundary: usize, reach: f64, left: &mut usize) -> Option<()> {
    let count = pieces.len();
    let mut found: Vec<(usize, f64)> = Vec::new();
    for j in boundary..count {
        *left = left.checked_sub(j)?;
        let q = pieces.get(j)?;
        for (i, p) in pieces.iter().enumerate().take(j) {
            if far(p, q, reach) {
                continue;
            }
            match intersection(p.a, p.b, q.a, q.b) {
                Ok(Some((t, s))) => found.extend([(i, t.clamp(0.0, 1.0)), (j, s.clamp(0.0, 1.0))]),
                Ok(None) => {}
                // Along each other: each is cut at the other's ends.
                Err(()) => found.extend([
                    (i, p.nearest(q.a)),
                    (i, p.nearest(q.b)),
                    (j, q.nearest(p.a)),
                    (j, q.nearest(p.b)),
                ]),
            }
            // An end on or just short of the other piece meets it there.
            for end in [q.a, q.b] {
                let t = p.nearest(end);
                if distance(p.at(t), end) <= reach {
                    found.push((i, t));
                }
            }
            for end in [p.a, p.b] {
                let s = q.nearest(end);
                if distance(q.at(s), end) <= reach {
                    found.push((j, s));
                }
            }
        }
    }
    for (at, t) in found {
        pieces.get_mut(at)?.cuts.push(t);
    }
    Some(())
}

/// Whether the boxes around two pieces are more than `reach` apart.
fn far(p: &Piece, q: &Piece, reach: f64) -> bool {
    (0..2).any(|axis| {
        let of = |point: P2| point.get(axis).copied().unwrap_or(0.0);
        let (a, b, c, d) = (of(p.a), of(p.b), of(q.a), of(q.b));
        a.max(b) + reach < c.min(d) || c.max(d) + reach < a.min(b)
    })
}

/// The links that are on no closed way: without one, what it joined falls apart.
fn bridges(
    count: usize,
    links: &BTreeMap<(usize, usize), Option<usize>>,
) -> BTreeSet<(usize, usize)> {
    let mut beside: Vec<Vec<usize>> = vec![Vec::new(); count];
    for &(a, b) in links.keys() {
        for (from, to) in [(a, b), (b, a)] {
            if let Some(row) = beside.get_mut(from) {
                row.push(to);
            }
        }
    }
    let get = |row: &[usize], at: usize| row.get(at).copied().unwrap_or(0);
    let mut out = BTreeSet::new();
    // When each node was first seen, from 1, and the earliest one its branch leads back to.
    let (mut seen, mut low) = (vec![0_usize; count], vec![0_usize; count]);
    let mut clock = 0_usize;
    for start in 0..count {
        if get(&seen, start) != 0 {
            continue;
        }
        let mut stack = vec![(start, usize::MAX, 0_usize)];
        while let Some((at, from, next)) = stack.pop() {
            if next == 0 {
                clock = clock.saturating_add(1);
                for row in [&mut seen, &mut low] {
                    if let Some(slot) = row.get_mut(at) {
                        *slot = clock;
                    }
                }
            }
            let Some(&to) = beside.get(at).and_then(|row| row.get(next)) else {
                // All its links are followed: tell the node it was reached from.
                if from != usize::MAX {
                    let mine = get(&low, at);
                    if mine > get(&seen, from) {
                        out.insert((at.min(from), at.max(from)));
                    }
                    if let Some(slot) = low.get_mut(from) {
                        *slot = (*slot).min(mine);
                    }
                }
                continue;
            };
            stack.push((at, from, next.saturating_add(1)));
            if to == from {
                continue;
            }
            let known = get(&seen, to);
            if known == 0 {
                stack.push((to, at, 0));
            } else if let Some(slot) = low.get_mut(at) {
                *slot = (*slot).min(known);
            }
        }
    }
    out
}

/// The bounded areas between the links, each as the points around it, counterclockwise.
fn faces(points: &[P2], links: &BTreeMap<(usize, usize), Option<usize>>) -> Option<Vec<Vec<P2>>> {
    let mut beside: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &(a, b) in links.keys() {
        beside.entry(a).or_default().push(b);
        beside.entry(b).or_default().push(a);
    }
    for (at, row) in &mut beside {
        let center = *points.get(*at)?;
        let angle = |to: &usize| {
            points
                .get(*to)
                .map_or(0.0, |p| (p[1] - center[1]).atan2(p[0] - center[0]))
        };
        row.sort_by(|a, b| angle(a).total_cmp(&angle(b)));
    }
    let mut walked: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut out = Vec::new();
    for (&start, row) in &beside {
        for &first in row {
            let (mut from, mut to) = (start, first);
            let mut ring = Vec::new();
            while walked.insert((from, to)) {
                ring.push(*points.get(from)?);
                // The next link clockwise from the one it came by keeps the area on the left.
                let around = beside.get(&to)?;
                let came = around.iter().position(|at| *at == from)?;
                let turn = came.checked_sub(1).unwrap_or(around.len().checked_sub(1)?);
                let next = *around.get(turn)?;
                (from, to) = (to, next);
            }
            let twice: f64 = edges(&ring).map(|(a, b)| super::determinant(a, b)).sum();
            if ring.len() >= 3 && twice > 0.0 {
                out.push(ring);
            }
        }
    }
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::{parts, Drawn, Parts, P2};

    const SQUARE: [P2; 4] = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];

    fn line(points: &[P2]) -> Drawn {
        Drawn {
            points: points.to_vec(),
            error: 0.0,
        }
    }

    fn circle(x: f64, y: f64, radius: f64) -> Drawn {
        let at = |k: i32| {
            let angle = std::f64::consts::TAU * f64::from(k % 64) / 64.0;
            [x + radius * angle.cos(), y + radius * angle.sin()]
        };
        Drawn {
            points: (0..=64).map(at).collect(),
            error: radius * (1.0 - (std::f64::consts::PI / 64.0).cos()),
        }
    }

    /// The areas of the parts from small to large, and how many closed curves float in them.
    fn divided(holes: &[Vec<P2>], curves: &[Drawn]) -> (Vec<f64>, usize) {
        match parts(&SQUARE, holes, curves, 0.0, &mut 100_000_000).unwrap() {
            Parts::Whole => (Vec::new(), 0),
            Parts::Divided { parts, floating } => {
                let mut areas: Vec<f64> = parts
                    .iter()
                    .map(|part| (super::super::ring_area(part) * 100.0).round() / 100.0)
                    .collect();
                areas.sort_by(f64::total_cmp);
                (areas, floating.len())
            }
        }
    }

    #[test]
    fn a_curve_from_side_to_side_divides_a_region() {
        let across = || line(&[[3.0, 0.0], [3.0, 10.0]]);
        assert_eq!(divided(&[], &[across()]).0, [30.0, 70.0]);
        // Also when it runs on outside, or stops within a ten-thousandth of the side.
        let longer = line(&[[3.0, -5.0], [3.0, 15.0]]);
        assert_eq!(divided(&[], &[longer]).0, [30.0, 70.0]);
        let short = line(&[[3.0, 0.00005], [3.0, 9.99995]]);
        assert_eq!(divided(&[], &[short]).0, [30.0, 70.0]);
        // Two that cross, and a notch of three lines.
        let level = line(&[[0.0, 5.0], [10.0, 5.0]]);
        assert_eq!(divided(&[], &[across(), level]).0, [15.0, 15.0, 35.0, 35.0]);
        let notch = [
            line(&[[3.0, 10.0], [3.0, 8.0]]),
            line(&[[3.0, 8.0], [5.0, 8.0]]),
            line(&[[5.0, 8.0], [5.0, 10.0]]),
        ];
        assert_eq!(divided(&[], &notch).0, [4.0, 96.0]);
        // A circle around a corner.
        let (areas, _) = divided(&[], &[circle(10.0, 10.0, 4.0)]);
        assert!(
            (areas[0] - 4.0 * std::f64::consts::PI).abs() < 0.1,
            "{areas:?}"
        );
        assert!(
            (areas.iter().sum::<f64>() - 100.0).abs() < 0.02,
            "{areas:?}"
        );
    }

    #[test]
    fn a_loose_end_a_closed_curve_and_a_side_divide_nothing() {
        for curves in [
            vec![line(&[[3.0, 0.0], [3.0, 9.0]])],
            vec![line(&[[3.0, 1.0], [3.0, 9.0]])],
            vec![circle(5.0, 5.0, 2.0)],
            // Joined to the side by one line only.
            vec![circle(5.0, 5.0, 2.0), line(&[[5.0, 0.0], [5.0, 3.0]])],
            // Along a side, past its ends, and outside.
            vec![line(&[[-3.0, 0.0], [12.0, 0.0]])],
            vec![line(&[[12.0, 0.0], [12.0, 10.0]])],
        ] {
            assert_eq!(divided(&[], &curves).0, [0.0; 0]);
        }
    }

    #[test]
    fn a_hole_is_no_part_and_two_lines_to_it_divide_a_region() {
        let hole = vec![vec![[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]]];
        let below = || line(&[[5.0, 0.0], [5.0, 4.0]]);
        let above = line(&[[5.0, 6.0], [5.0, 10.0]]);
        assert_eq!(divided(&hole, &[below()]).0, [0.0; 0]);
        assert_eq!(divided(&hole, &[below(), above]).0, [48.0, 48.0]);
        let through = line(&[[5.0, 0.0], [5.0, 10.0]]);
        assert_eq!(divided(&hole, &[through]).0, [48.0, 48.0]);
        let beside = line(&[[3.0, 0.0], [3.0, 10.0]]);
        assert_eq!(divided(&hole, &[beside]).0, [30.0, 70.0]);
    }

    #[test]
    fn a_closed_curve_beside_a_divider_is_told_and_two_that_close_together_are_not() {
        let across = || line(&[[3.0, 0.0], [3.0, 10.0]]);
        let (areas, floating) = divided(&[], &[across(), circle(7.0, 5.0, 1.0)]);
        assert_eq!((areas, floating), (vec![30.0, 70.0], 1));
        let halves = [
            across(),
            line(&[[6.0, 5.0], [7.0, 6.0], [8.0, 5.0]]),
            line(&[[6.0, 5.0], [7.0, 4.0], [8.0, 5.0]]),
        ];
        assert!(parts(&SQUARE, &[], &halves, 0.0, &mut 100_000_000).is_none());
        assert!(parts(&SQUARE, &[], &[across()], 0.0, &mut 10).is_none());
    }
}
