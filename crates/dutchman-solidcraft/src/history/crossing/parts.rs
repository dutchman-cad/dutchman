//! The parts that solid curves divide a picked region into. SolidCraft finds each part as a
//! profile of its own, so naming the whole region takes a point in every one of them. What a
//! closed curve inside the region holds is a part too, unless the region states it as a hole. A
//! decoder can leave out a hole it could not settle, so such an area counts only where the curves
//! around it are of kinds that are always settled ([`Drawn::settled`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::Value;

use super::super::sketch::{distance, number, P2};
use super::{
    chord_error, distance_to_edge, edges, ellipse_axes, ellipse_range, inside, intersection,
    samples_at,
};

/// The closest two points can be and still be told apart (mm): ends within this are one point in
/// the written sketch.
const SNAP: f64 = super::super::sketch::GAP;
/// The most pieces of boundaries and curves that one region is divided with.
const MAX_PIECES: usize = 20_000;

/// How far a point may lie from the line that stands for it when points are left out (mm).
const THIN: f64 = 1e-3;

/// A solid curve as points along it, and how far it can lie from the lines between them.
pub(in crate::history) struct Drawn {
    pub points: Vec<P2>,
    pub error: f64,
    /// Whether a region that holds it says so, when it is a hole. cadmpeg compares a region with
    /// the lines, circles, arcs, and plain splines of its sketch. Where a periodic spline or an
    /// ellipse can lie in the region, it takes the region without that hole.
    pub settled: bool,
}

/// `points` without those that lie within [`THIN`] of a line between others, and how far the
/// line through the rest can now lie from the one through all.
pub(in crate::history) fn thinned(points: &[P2]) -> (Vec<P2>, f64) {
    /// The most points that one line stands for.
    const RUN: usize = 64;
    let mut out: Vec<P2> = Vec::new();
    let mut from = 0_usize;
    for (at, &point) in points.iter().enumerate() {
        let Some(&anchor) = points.get(from).filter(|_| at > from) else {
            out.push(point);
            continue;
        };
        let between = points.get(from.saturating_add(1)..at).unwrap_or(&[]);
        let straight = between.len() < RUN
            && between
                .iter()
                .all(|p| distance_to_edge(*p, anchor, point) <= THIN);
        if !straight {
            from = at.saturating_sub(1);
            out.extend(points.get(from));
        }
    }
    if points.len() > 1 {
        out.extend(points.last());
    }
    let error = if out.len() < points.len() { THIN } else { 0.0 };
    (out, error)
}

/// How far lines may lie from a spline that needs too many finer ones (mm).
const COARSE: [f64; 2] = [1e-3, 1e-2];

/// The corners of a box that a whole curve stays in, for a curve that [`drawn`] cannot follow.
/// `None` when only following it could tell.
pub(in crate::history) fn extent(entity: &Value) -> Option<[P2; 2]> {
    let geometry = entity.get("geometry")?;
    if geometry.get("kind")?.as_str()? != "nurbs" {
        return None;
    }
    let poles = geometry.pointer("/curve/poles")?;
    let rational = poles.get("kind").and_then(Value::as_str) == Some("rational");
    let mut corners = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
    let [low, high] = &mut corners;
    let rows = poles.get("points")?.as_array()?;
    for row in rows {
        // With weights of one sign a spline stays among its poles.
        if rational && number(row.get("weight"))? <= 0.0 {
            return None;
        }
        let pole = super::super::sketch::p2(if rational {
            row.get("point")
        } else {
            Some(row)
        })?;
        for ((least, most), at) in low.iter_mut().zip(high.iter_mut()).zip(pole) {
            *least = least.min(at);
            *most = most.max(at);
        }
    }
    (!rows.is_empty()).then_some(corners)
}

/// The points along a whole curve of a sketch. `None` for one that cannot be followed.
pub(in crate::history) fn drawn(entity: &Value) -> Option<Drawn> {
    /// Points along a full ellipse.
    const ELLIPSE: usize = 512;
    let geometry = entity.get("geometry")?;
    let (points, error) = match geometry.get("kind")?.as_str()? {
        "nurbs" => super::super::sketch::spline_boundary(geometry.get("curve"))
            .or_else(|| super::super::sketch::conic_boundary(geometry))
            .or_else(|| {
                COARSE.into_iter().find_map(|tolerance| {
                    super::super::sketch::spline_boundary_within(geometry.get("curve"), tolerance)
                })
            })?,
        "parabola" | "hyperbola" => super::super::sketch::conic_boundary(geometry)?,
        "ellipse" => {
            let (from, to) = ellipse_range(geometry)?;
            let ([x, y], [ax, ay], [bx, by]) = ellipse_axes(geometry)?;
            if from == to || (to - from).abs() > std::f64::consts::TAU + 1e-9 {
                return None;
            }
            let at = |k: usize| {
                let (sin, cos) = (from + (to - from) * k as f64 / ELLIPSE as f64).sin_cos();
                [x + ax * cos + bx * sin, y + ay * cos + by * sin]
            };
            let error = number(geometry.get("major_radius"))?
                * (1.0 - (std::f64::consts::PI / ELLIPSE as f64).cos());
            ((0..=ELLIPSE).map(at).collect(), error)
        }
        kind => {
            let points = samples_at(entity, true)?;
            let sweep = if kind == "arc" {
                let angle = |key: &str| number(geometry.get(key));
                (angle("end_angle")? - angle("start_angle")?).abs()
            } else {
                std::f64::consts::TAU
            };
            let error = chord_error(geometry, sweep, points.len())?;
            (points, error)
        }
    };
    let (points, moved) = thinned(&points);
    let settled = match geometry.get("kind")?.as_str()? {
        "line" | "circle" | "arc" => true,
        "nurbs" => geometry.pointer("/curve/periodic").and_then(Value::as_bool) == Some(false),
        _ => false,
    };
    Some(Drawn {
        points,
        error: error + moved,
        settled,
    })
}

/// What divides a region.
enum Parts {
    /// Nothing, and nothing closes by itself in it: a point anywhere in it names it.
    Whole,
    /// The outlines of its parts, and those of what closes by itself in them. The one part of a
    /// region that only holds such closed curves is the region.
    Divided {
        parts: Vec<Vec<P2>>,
        floating: Vec<Floating>,
    },
}

/// What closes by itself in a region.
struct Floating {
    ring: Vec<P2>,
    /// Whether it certainly is no hole, and one outline.
    settled: bool,
}

/// One piece of a boundary or of a curve.
struct Piece {
    a: P2,
    b: P2,
    /// Whether it is of a curve, not of a boundary.
    drawn: bool,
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

/// Whether `p` lies within `reach` of one of the `rings`.
fn near<'a>(p: P2, rings: impl Iterator<Item = &'a [P2]>, reach: f64) -> bool {
    let mut rings = rings;
    rings.any(|ring| edges(ring).any(|(a, b)| distance_to_edge(p, a, b) <= reach))
}

/// The parts that `curves` divide the region inside `outer` and outside `holes` into. A curve
/// that only ends in the region divides nothing. Curves that close by themselves and meet the
/// boundaries at one place at most float in a part. `error` is how far the boundaries can lie
/// from their points. `None` when there is too much to compare: more than `left` allows.
fn parts(
    outer: &[P2],
    holes: &[Vec<P2>],
    curves: &[Drawn],
    error: f64,
    left: &mut usize,
) -> Option<Parts> {
    let rings = || std::iter::once(outer).chain(holes.iter().map(Vec::as_slice));
    // Only these count for how closely anything is told apart.
    let mut inner: Vec<&Drawn> = Vec::new();
    for curve in curves {
        let reach = (2.0 * error.max(curve.error)).max(SNAP);
        if !super::disjoint(&curve.points, outer, reach) && comes_in(curve, outer, reach, left)? {
            inner.push(curve);
        }
    }
    let bound = inner.iter().map(|curve| curve.error).fold(error, f64::max);
    let reach = (2.0 * bound).max(SNAP);
    let mut floating: Vec<Floating> = Vec::new();
    let mut dividing: Vec<&Drawn> = Vec::new();
    for (index, curve) in inner.iter().enumerate() {
        // The boundaries' own curves divide nothing.
        if rides(curve, outer, holes, reach, left)? {
            continue;
        }
        let others = inner.iter().enumerate().filter(|(at, _)| *at != index);
        if floats(
            curve,
            outer,
            holes,
            others.map(|(_, other)| *other),
            reach,
            left,
        )? {
            floating.push(Floating {
                ring: curve.points.clone(),
                settled: curve.settled,
            });
        } else {
            dividing.push(curve);
        }
    }

    let mut pieces: Vec<Piece> = Vec::new();
    let piece = |(a, b): (P2, P2), drawn| Piece {
        a,
        b,
        drawn,
        cuts: vec![0.0, 1.0],
    };
    pieces.extend(rings().flat_map(edges).map(|edge| piece(edge, false)));
    let boundary = pieces.len();
    for curve in dividing {
        let steps = curve.points.iter().zip(curve.points.iter().skip(1));
        pieces.extend(steps.map(|(a, b)| piece((*a, *b), true)));
    }
    let undivided = |floating: Vec<Floating>| {
        if floating.is_empty() {
            return Parts::Whole;
        }
        let parts = vec![outer.to_vec()];
        Parts::Divided { parts, floating }
    };
    if pieces.len() == boundary {
        return Some(undivided(floating));
    }
    if pieces.len() > MAX_PIECES {
        return None;
    }
    cut(&mut pieces, boundary, reach, left)?;

    // The pieces between the cuts, as pairs of nodes, and whether each is of a curve.
    let mut nodes = Nodes {
        reach,
        points: Vec::new(),
        cells: HashMap::new(),
    };
    let mut links: BTreeMap<(usize, usize), bool> = BTreeMap::new();
    // In the region, by more than its boundary can be off.
    let within = |p: P2| {
        inside(p, outer) && !holes.iter().any(|hole| inside(p, hole)) && !near(p, rings(), reach)
    };
    for part in &mut pieces {
        part.cuts.sort_by(f64::total_cmp);
        for (from, to) in part.cuts.iter().zip(part.cuts.iter().skip(1)) {
            let (a, b) = (part.at(*from), part.at(*to));
            if distance(a, b) <= super::EPS {
                continue;
            }
            if part.drawn {
                // What crosses a boundary is cut there, so one point in the region is enough. A
                // curve that touches the boundary leaves it by a piece that starts beside it.
                *left = left.checked_sub(boundary.saturating_mul(3))?;
                if ![a, part.at((from + to) / 2.0), b].into_iter().any(within) {
                    continue;
                }
            }
            let ends = (nodes.id(a), nodes.id(b));
            if ends.0 == ends.1 {
                continue;
            }
            let key = (ends.0.min(ends.1), ends.0.max(ends.1));
            links.entry(key).or_insert(part.drawn);
        }
    }

    // A link on no closed way divides nothing, and neither does what closes without a piece of a
    // boundary: it floats in a part, or hangs at one point of an outline.
    let mut bounding: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut apart: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut divides = false;
    for block in blocks(nodes.points.len(), &links) {
        let drawn = |link: &(usize, usize)| links.get(link) == Some(&true);
        if block.iter().all(drawn) {
            if block.len() > 1 {
                apart.extend(block);
            }
        } else {
            divides |= block.iter().any(drawn);
            bounding.extend(block);
        }
    }
    for ring in faces(&nodes.points, &apart)? {
        let settled = one_outline(&ring, &inner, reach, left)?;
        floating.push(Floating { ring, settled });
    }
    if !divides {
        return Some(undivided(floating));
    }
    let traced = faces(&nodes.points, &bounding)?;
    let mut parts = Vec::with_capacity(traced.len());
    for face in traced {
        let around: f64 = edges(&face).map(|(a, b)| distance(a, b)).sum();
        let area = super::ring_area(&face);
        // Too thin to be more than two readings of one boundary.
        if area <= reach * around {
            continue;
        }
        // The inside of a hole is no part. A part can hold a hole, and is larger then.
        let point = super::narrow_interior_point(&face, &[], 0.0, left)?;
        let hole = holes
            .iter()
            .any(|hole| inside(point, hole) && area <= super::ring_area(hole) + reach * around);
        if !hole {
            parts.push(face);
        }
    }
    Some(if parts.len() > 1 {
        Parts::Divided { parts, floating }
    } else {
        undivided(floating)
    })
}

/// Whether the `curves` around the closed `ring` are all settled, and no two of them nearly run
/// along each other there: SolidCraft could find a narrow area between those, which the ring does
/// not show. `reach` is how closely the ring tells places apart.
fn one_outline(ring: &[P2], curves: &[&Drawn], reach: f64, left: &mut usize) -> Option<bool> {
    let near_ring = |p: &P2| near(*p, std::iter::once(ring), reach);
    let mut along: Vec<&Drawn> = Vec::new();
    for curve in curves {
        if super::disjoint(&curve.points, ring, reach) {
            continue;
        }
        *left = left.checked_sub(curve.points.len().checked_mul(ring.len())?)?;
        if !curve.settled && curve.points.iter().any(near_ring) {
            return Some(false);
        }
        if curve.points.iter().all(near_ring) {
            along.push(curve);
        }
    }
    for (at, one) in along.iter().enumerate() {
        for (_, other) in along.iter().enumerate().filter(|(n, _)| *n != at) {
            let work = one.points.len().checked_mul(other.points.len())?;
            *left = left.checked_sub(work.checked_mul(2)?)?;
            let beside = |within: f64| {
                let other = std::iter::once(other.points.as_slice());
                one.points.iter().all(|p| near(*p, other.clone(), within))
            };
            if beside(reach) && !beside(SNAP) {
                return Some(false);
            }
        }
    }
    Some(true)
}

/// Whether a curve runs along the boundaries all the way. One long step of it can leave them and
/// come back, so each stretch between the places where a boundary meets the step counts.
fn rides(
    curve: &Drawn,
    outer: &[P2],
    holes: &[Vec<P2>],
    reach: f64,
    left: &mut usize,
) -> Option<bool> {
    let rings = || std::iter::once(outer).chain(holes.iter().map(Vec::as_slice));
    let size: usize = rings().map(<[P2]>::len).sum();
    *left = left.checked_sub(size.checked_mul(curve.points.len())?)?;
    if !curve.points.iter().all(|p| near(*p, rings(), reach)) {
        return Some(false);
    }
    for (&a, &b) in curve.points.iter().zip(curve.points.iter().skip(1)) {
        *left = left.checked_sub(size)?;
        let step = Piece {
            a,
            b,
            drawn: true,
            cuts: Vec::new(),
        };
        let mut cuts = vec![0.0, 1.0];
        for (c, d) in rings().flat_map(edges) {
            // Every corner of a boundary starts one of its edges.
            let t = step.nearest(c);
            if distance(step.at(t), c) <= reach {
                cuts.push(t);
            }
            if let Ok(Some((t, _))) = intersection(a, b, c, d) {
                cuts.push(t.clamp(0.0, 1.0));
            }
        }
        cuts.sort_by(f64::total_cmp);
        *left = left.checked_sub(size.checked_mul(cuts.len())?)?;
        let mut stretches = cuts.iter().zip(cuts.iter().skip(1));
        if !stretches.all(|(from, to)| near(step.at((from + to) / 2.0), rings(), reach)) {
            return Some(false);
        }
    }
    Some(true)
}

/// How a region is named.
pub(in crate::history) enum Naming {
    /// By one point anywhere in it.
    Whole,
    /// By a point in each part.
    Parts(Named),
    /// There is too much to compare, or a part has no room for a point.
    Unknown,
}

/// Points that together name one region.
pub(in crate::history) struct Named {
    /// One in each part that curves divide the region into, or one in the whole of it.
    pub parts: Vec<P2>,
    /// One in each area that a closed curve holds in the region. None of them where `left_out`.
    pub closed: Vec<P2>,
    /// Whether such an area may be a hole, or has no room for a point.
    pub left_out: bool,
}

/// A point in each part of the region inside `outer` and outside `holes`, and in each area that a
/// closed curve holds there, when `curves` divide it or close in it ([`parts`]). A point stays
/// clear of all curves by how far they and the boundaries can be off, and by `moved` more where
/// there is room.
pub(in crate::history) fn points_in_parts(
    outer: &[P2],
    holes: &[Vec<P2>],
    curves: &[Drawn],
    (error, moved): (f64, f64),
    left: &mut usize,
) -> Naming {
    let (parts, floating) = match parts(outer, holes, curves, error, left) {
        None => return Naming::Unknown,
        Some(Parts::Whole) => return Naming::Whole,
        Some(Parts::Divided { parts, floating }) => (parts, floating),
    };
    let rings: Vec<&[P2]> = floating.iter().map(|area| area.ring.as_slice()).collect();
    let mut point = |part: &[P2], closed: bool| {
        point_in(
            part,
            closed,
            holes,
            (&parts, &rings),
            curves,
            (error, moved),
            left,
        )
    };
    let Some(named) = parts
        .iter()
        .map(|part| point(part, false))
        .collect::<Option<Vec<P2>>>()
    else {
        return Naming::Unknown;
    };
    // All of them or none: with some, nothing would be said for certain of the region either.
    let closed = floating
        .iter()
        .all(|area| area.settled)
        .then(|| {
            let areas = rings.iter().copied();
            areas
                .map(|ring| point(ring, true))
                .collect::<Option<Vec<P2>>>()
        })
        .flatten();
    Naming::Parts(Named {
        parts: named,
        left_out: closed.is_none(),
        closed: closed.unwrap_or_default(),
    })
}

/// A point inside `part`, one of the `parts` of a region or of the `floating` outlines in it when
/// it is `closed`, and outside what lies in it. `None` when there is none, or too much to compare.
fn point_in(
    part: &[P2],
    closed: bool,
    holes: &[Vec<P2>],
    (parts, floating): (&[Vec<P2>], &[&[P2]]),
    curves: &[Drawn],
    (error, moved): (f64, f64),
    left: &mut usize,
) -> Option<P2> {
    // Parts around a hole can lie inside another part, as holes and closed curves do.
    let area = super::ring_area(part);
    let nested = parts.iter().map(Vec::as_slice);
    let nested = nested.filter(|other| super::ring_area(other) < area);
    let within = (holes.iter().map(Vec::as_slice))
        .chain(floating.iter().copied())
        .chain(nested)
        .filter(|ring| {
            ring.iter()
                .any(|p| inside(*p, part) && !near(*p, std::iter::once(part), SNAP))
        });
    let mut others: Vec<&[P2]> = within.collect();
    let size = others
        .iter()
        .fold(part.len(), |size, ring| size.saturating_add(ring.len()));
    // No point is looked for among more.
    if size > super::MAX_NARROW_POINTS {
        return None;
    }
    let mut loose: Vec<&Drawn> = Vec::new();
    for curve in curves {
        if super::disjoint(&curve.points, part, 0.0) {
            continue;
        }
        let work = size.checked_mul(curve.points.len())?.checked_mul(2)?;
        *left = left.checked_sub(work)?;
        if lies_in(curve, part, &others, error) {
            loose.push(curve);
        }
    }
    // An open curve, walked out and back, encloses nothing but is kept clear of.
    let walked: Vec<Vec<P2>> = loose
        .iter()
        .map(|curve| {
            let back = curve.points.iter().rev().skip(1);
            curve.points.iter().chain(back).copied().collect()
        })
        .collect();
    others.extend(walked.iter().map(Vec::as_slice));
    // The outline of what a closed curve holds is that curve, and can be off as it is.
    let outlines = curves
        .iter()
        .filter(|curve| closed && !super::disjoint(&curve.points, part, 0.0));
    let off = loose.iter().copied().chain(outlines);
    let bound = 2.0 * off.map(|curve| curve.error).fold(error, f64::max);
    super::narrow_interior_point(part, &others, bound + moved, left)
        .or_else(|| super::narrow_interior_point(part, &others, bound, left))
}

/// Whether a closed curve stays in the region, meets its boundaries at one place at most, and
/// comes near none of the `others`. SolidCraft finds it as a profile of its own there.
fn floats<'a>(
    curve: &Drawn,
    outer: &[P2],
    holes: &[Vec<P2>],
    others: impl Iterator<Item = &'a Drawn>,
    reach: f64,
    left: &mut usize,
) -> Option<bool> {
    let (Some(&first), Some(&last)) = (curve.points.first(), curve.points.last()) else {
        return Some(false);
    };
    if curve.points.len() < 4 || distance(first, last) > SNAP {
        return Some(false);
    }
    let rings = || std::iter::once(outer).chain(holes.iter().map(Vec::as_slice));
    let size: usize = rings().map(<[P2]>::len).sum();
    let work = size.checked_mul(curve.points.len())?.checked_mul(2)?;
    *left = left.checked_sub(work)?;
    let stays = curve.points.iter().all(|&p| {
        (inside(p, outer) && !holes.iter().any(|hole| inside(p, hole))) || near(p, rings(), reach)
    });
    // A boundary that is partly in the curve crosses it, also between two of its points.
    let crosses = rings().enumerate().any(|(at, ring)| {
        let mut clear = ring
            .iter()
            .filter(|p| !near(**p, std::iter::once(curve.points.as_slice()), reach))
            .map(|p| inside(*p, &curve.points));
        let first = clear.next();
        (at == 0 && first == Some(true)) || clear.any(|other| Some(other) != first)
    });
    if !stays || crosses {
        return Some(false);
    }
    let meets = |(a, b): (P2, P2), (c, d): (P2, P2)| {
        !matches!(intersection(a, b, c, d), Ok(None))
            || distance_to_edge(a, c, d) <= reach
            || distance_to_edge(b, c, d) <= reach
            || distance_to_edge(c, a, b) <= reach
            || distance_to_edge(d, a, b) <= reach
    };
    let steps = || {
        curve
            .points
            .iter()
            .copied()
            .zip(curve.points.iter().copied().skip(1))
    };
    let beside: Vec<bool> = steps()
        .map(|step| rings().flat_map(edges).any(|edge| meets(step, edge)))
        .collect();
    let next = beside.iter().cycle().skip(1);
    let places = beside
        .iter()
        .zip(next)
        .filter(|(now, next)| !**now && **next)
        .count();
    if places > 1 || !beside.contains(&false) {
        return Some(false);
    }
    for other in others {
        if super::disjoint(&curve.points, &other.points, reach) {
            continue;
        }
        *left = left.checked_sub(curve.points.len().checked_mul(other.points.len())?)?;
        let along = || {
            other
                .points
                .iter()
                .copied()
                .zip(other.points.iter().copied().skip(1))
        };
        if steps().any(|step| along().any(|edge| meets(step, edge))) {
            return Some(false);
        }
    }
    Some(true)
}

/// Whether some of a curve lies inside `outer` or within `reach` of it.
fn comes_in(curve: &Drawn, outer: &[P2], reach: f64, left: &mut usize) -> Option<bool> {
    for (&a, &b) in curve.points.iter().zip(curve.points.iter().skip(1)) {
        *left = left.checked_sub(outer.len())?;
        let step = Piece {
            a,
            b,
            drawn: false,
            cuts: Vec::new(),
        };
        if inside(a, outer)
            || inside(b, outer)
            || edges(outer).any(|(c, d)| {
                let side = Piece {
                    a: c,
                    b: d,
                    drawn: false,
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

/// Whether some of a curve lies inside the `part` of a region and apart from its outline and from
/// the other `boundaries`: a loose end that is in the way of a point.
fn lies_in(curve: &Drawn, part: &[P2], boundaries: &[&[P2]], error: f64) -> bool {
    let clear = (2.0 * error.max(curve.error)).max(SNAP);
    let middles = curve.points.iter().zip(curve.points.iter().skip(1));
    let middles = middles.map(|(a, b)| super::along(*a, *b, 0.5));
    let rings = || std::iter::once(part).chain(boundaries.iter().copied());
    !super::disjoint(&curve.points, part, 0.0)
        && (curve.points.iter().copied().chain(middles))
            .any(|p| inside(p, part) && !near(p, rings(), clear))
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

/// The links in groups: two are together when one closed way that meets no node twice takes both.
fn blocks(count: usize, links: &BTreeMap<(usize, usize), bool>) -> Vec<Vec<(usize, usize)>> {
    let mut beside: Vec<Vec<usize>> = vec![Vec::new(); count];
    for &(a, b) in links.keys() {
        for (from, to) in [(a, b), (b, a)] {
            if let Some(row) = beside.get_mut(from) {
                row.push(to);
            }
        }
    }
    let get = |row: &[usize], at: usize| row.get(at).copied().unwrap_or(0);
    let key = |a: usize, b: usize| (a.min(b), a.max(b));
    let mut out = Vec::new();
    let mut open: Vec<(usize, usize)> = Vec::new();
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
                    if mine >= get(&seen, from) {
                        let last = open.iter().rposition(|link| *link == key(from, at));
                        out.push(open.split_off(last.unwrap_or(open.len())));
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
                open.push(key(at, to));
                stack.push((to, at, 0));
            } else if known < get(&seen, at) {
                open.push(key(at, to));
                if let Some(slot) = low.get_mut(at) {
                    *slot = (*slot).min(known);
                }
            }
        }
    }
    out
}

/// The bounded areas between the links, each as the points around it, counterclockwise.
fn faces(points: &[P2], links: &BTreeSet<(usize, usize)>) -> Option<Vec<Vec<P2>>> {
    let mut beside: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &(a, b) in links {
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
    use super::{parts, points_in_parts, Drawn, Named, Naming, Parts, P2};

    const SQUARE: [P2; 4] = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];

    fn line(points: &[P2]) -> Drawn {
        Drawn {
            points: points.to_vec(),
            error: 0.0,
            settled: true,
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
            settled: true,
        }
    }

    /// The areas of the parts from small to large, and how many closed curves float in them.
    fn divided(holes: &[Vec<P2>], curves: &[Drawn]) -> (Vec<f64>, usize) {
        match parts(&SQUARE, holes, curves, 0.0, &mut 100_000_000).unwrap() {
            Parts::Whole => (Vec::new(), 0),
            Parts::Divided { parts, floating } if parts.len() == 1 => (Vec::new(), floating.len()),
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
    fn a_side_that_runs_on_through_a_bulge_divides_it() {
        // The upper side of a strip runs on through a circle, and the outline goes around that.
        // The ends and the middle of the side lie on the outline.
        let round = || circle(5.0, 2.0 + 1.5 * std::f64::consts::FRAC_1_SQRT_2, 1.5);
        let side = || line(&[[20.0, 2.0], [0.0, 2.0]]);
        let samples = round().points;
        let mut outline = vec![[0.0, 0.0], [20.0, 0.0], [20.0, 2.0]];
        outline.extend(&samples[56..64]);
        outline.extend(&samples[..=40]);
        outline.push([0.0, 2.0]);
        let found = parts(&outline, &[], &[side(), round()], 0.0, &mut 100_000_000);
        let Parts::Divided { parts: found, .. } = found.unwrap() else {
            panic!("the side and the circle divide the strip");
        };
        let mut areas: Vec<f64> = found.iter().map(|p| super::super::ring_area(p)).collect();
        areas.sort_by(f64::total_cmp);
        // What the circle cuts off the strip, the rest of its disc, and the rest of the strip.
        let cut = 2.25 * (std::f64::consts::FRAC_PI_4 - 0.5);
        let expected = [cut, 2.25 * std::f64::consts::PI - cut, 40.0 - cut];
        assert_eq!(areas.len(), 3, "{areas:?}");
        for (area, expected) in areas.iter().zip(expected) {
            assert!((area - expected).abs() < 0.05, "{areas:?}");
        }
        let curves = [side(), round()];
        let points = points_in_parts(&outline, &[], &curves, (0.0, 0.0), &mut 100_000_000);
        let points = all(points);
        let disc = |p: &P2| (p[0] - 5.0).hypot(p[1] - 2.0 - 1.5 * std::f64::consts::FRAC_1_SQRT_2);
        let held = |above: bool, in_disc: bool| {
            let fits = |p: &&P2| (p[1] > 2.0) == above && (disc(p) < 1.5) == in_disc;
            points.iter().filter(fits).count()
        };
        assert_eq!(points.len(), 3);
        assert_eq!(
            (held(false, true), held(true, true), held(false, false)),
            (1, 1, 1)
        );
        // A circle in the bulge that the outline does not go around closes by itself there.
        let ring = || circle(5.0, 3.3, 0.3);
        let curves = [side(), round(), ring()];
        let points = all(points_in_parts(
            &outline,
            &[],
            &curves,
            (0.0, 0.0),
            &mut 100_000_000,
        ));
        let held = |p: &&P2| (p[0] - 5.0).hypot(p[1] - 3.3) < 0.3;
        assert_eq!((points.len(), points.iter().filter(held).count()), (4, 1));
        // Where it is a hole, it stays one.
        let hole = [ring().points[..64].to_vec()];
        let points = all(points_in_parts(
            &outline,
            &hole,
            &curves,
            (0.0, 0.0),
            &mut 100_000_000,
        ));
        assert_eq!((points.len(), points.iter().filter(held).count()), (3, 0));
        // The side without the circle runs along the strip all the way.
        let strip = [[0.0, 0.0], [20.0, 0.0], [20.0, 2.0], [0.0, 2.0]];
        let found = parts(&strip, &[], &[side()], 0.0, &mut 100_000_000).unwrap();
        assert!(matches!(found, Parts::Whole));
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
    fn a_part_that_holds_a_hole_at_its_widest_place_is_kept() {
        let corners = [
            line(&[[0.0, 2.0], [2.0, 0.0]]),
            line(&[[8.0, 0.0], [10.0, 2.0]]),
        ];
        for x in [5.0, 5.36] {
            let hole = vec![circle(x, 5.0, 1.0).points[..64].to_vec()];
            let (areas, _) = divided(&hole, &corners);
            assert_eq!(areas, [2.0, 2.0, 96.0], "{x}");
            assert_eq!(divided(&hole, &corners[..1]).0, [2.0, 98.0]);
        }
    }

    #[test]
    fn an_arc_that_touches_two_sides_cuts_the_corner_off() {
        for radius in [1.0, 2.0, 3.0, 7.5, 9.0] {
            let at = |k: i32| {
                let angle = std::f64::consts::FRAC_PI_2 * f64::from(k) / 256.0;
                [radius * (1.0 - angle.cos()), radius * (1.0 - angle.sin())]
            };
            let error = radius * (1.0 - (std::f64::consts::FRAC_PI_2 / 512.0).cos());
            let points: Vec<P2> = (0..=256).map(at).collect();
            let corner = radius * radius * (1.0 - std::f64::consts::FRAC_PI_4);
            for points in [points.clone(), super::thinned(&points).0] {
                let curve = Drawn {
                    points,
                    error: error + super::THIN,
                    settled: true,
                };
                let (areas, _) = divided(&[], &[curve]);
                assert_eq!(areas.len(), 2, "{radius}");
                assert!(
                    (areas[0] - corner).abs() < 0.05 + 0.01 * radius,
                    "{radius} {areas:?}"
                );
                assert!(
                    (areas[0] + areas[1] - 100.0).abs() < 0.05,
                    "{radius} {areas:?}"
                );
            }
        }
    }

    #[test]
    fn a_circle_that_touches_one_side_floats_and_one_that_touches_two_divides() {
        for radius in [0.8, 2.0, 4.0] {
            let touching = || circle(5.0, radius, radius);
            assert_eq!(divided(&[], &[touching()]).0, [0.0; 0], "{radius}");
            let beside = line(&[[0.5, 0.0], [0.5, 10.0]]);
            assert_eq!(divided(&[], &[beside, touching()]), (vec![5.0, 95.0], 1));
        }
        // Between the lower and the upper side: the disc, and what lies left and right of it.
        assert_eq!(divided(&[], &[circle(5.0, 5.0, 5.0)]).0.len(), 5);
        let wide = [[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]];
        let round = [circle(10.0, 5.0, 5.0)];
        let found = parts(&wide, &[], &round, 0.0, &mut 100_000_000).unwrap();
        assert!(matches!(found, Parts::Divided { parts, .. } if parts.len() == 3));
    }

    #[test]
    fn a_coarse_curve_far_away_changes_nothing() {
        let strip = || {
            vec![
                line(&[[3.0, 0.0], [3.0, 10.0]]),
                line(&[[3.2, 0.0], [3.2, 10.0]]),
            ]
        };
        let mut curves = strip();
        curves.push(circle(500.0, 0.0, 100.0));
        assert_eq!(divided(&[], &curves).0, divided(&[], &strip()).0);
        assert_eq!(divided(&[], &curves).0, [2.0, 30.0, 68.0]);
    }

    #[test]
    fn a_triangle_at_one_point_of_a_side_floats_and_one_along_it_divides() {
        let triangle =
            |ends: [P2; 3]| [0, 1, 2].map(|k: usize| line(&[ends[k], ends[(k + 1) % 3]]));
        let hanging = triangle([[5.0, 0.0], [4.0, 2.0], [6.0, 2.0]]);
        assert_eq!(divided(&[], &hanging).0, [0.0; 0]);
        let standing = triangle([[4.0, 0.0], [6.0, 0.0], [5.0, 2.0]]);
        assert_eq!(divided(&[], &standing).0, [2.0, 98.0]);
    }

    /// The points that name the parts of the square.
    fn named(holes: &[Vec<P2>], curves: &[Drawn], moved: f64) -> Vec<P2> {
        let found = points_in_parts(&SQUARE, holes, curves, (0.0, moved), &mut 100_000_000);
        all(found)
    }

    fn all(found: Naming) -> Vec<P2> {
        let Naming::Parts(found) = found else {
            panic!("the region has parts");
        };
        assert!(!found.left_out);
        found.parts.into_iter().chain(found.closed).collect()
    }

    #[test]
    fn a_part_around_another_gets_a_point_outside_it() {
        let ring = |x: f64, y: f64| circle(x, y, 0.5).points[..64].to_vec();
        // Two lines join two holes on both sides, and touch no side of the square.
        let joined = [
            line(&[[4.5, 2.0], [4.5, 8.0]]),
            line(&[[5.5, 2.0], [5.5, 8.0]]),
        ];
        let holes = [ring(5.0, 2.0), ring(5.0, 8.0)];
        let points = named(&holes, &joined, 0.0);
        let inner = |p: &&P2| (p[0] - 5.0).abs() < 0.5 && (p[1] - 5.0).abs() < 3.0;
        assert_eq!((points.len(), points.iter().filter(inner).count()), (2, 1));
        // A diamond that hangs between them by its tips closes by itself.
        let diamond = [
            line(&[[5.0, 2.5], [1.0, 5.0], [5.0, 7.5]]),
            line(&[[5.0, 7.5], [9.0, 5.0], [5.0, 2.5]]),
        ];
        assert_eq!(divided(&holes, &diamond).0, [0.0; 0]);
        // A circle that meets a hole.
        let points = named(&[ring(9.2, 5.0)], &[circle(5.0, 5.0, 4.5)], 0.0);
        let inner = |p: &&P2| (p[0] - 5.0).hypot(p[1] - 5.0) < 4.5;
        assert_eq!(points.iter().filter(inner).count(), points.len() - 1);
    }

    #[test]
    fn what_a_closed_curve_holds_is_named_unless_it_is_a_hole() {
        let at = |points: &[P2], center: P2, radius: f64| {
            let inner = |p: &&P2| (p[0] - center[0]).hypot(p[1] - center[1]) < radius;
            points.iter().filter(inner).count()
        };
        // A disc in the middle of the square, where a single point would lie.
        let disc = || circle(5.0, 5.0, 1.0);
        let points = named(&[], &[disc()], 0.0);
        assert_eq!((points.len(), at(&points, [5.0, 5.0], 1.0)), (2, 1));
        // One in the other, and one joined to a side by a single line.
        let points = named(&[], &[circle(5.0, 5.0, 3.0), disc()], 0.0);
        assert_eq!(points.len(), 3);
        assert_eq!(at(&points, [5.0, 5.0], 1.0), 1);
        assert_eq!(at(&points, [5.0, 5.0], 3.0), 2);
        let stalk = line(&[[5.0, 0.0], [5.0, 4.0]]);
        let points = named(&[], &[disc(), stalk], 0.0);
        assert_eq!((points.len(), at(&points, [5.0, 5.0], 1.0)), (2, 1));
        // A triangle of three lines, beside a line that divides the square.
        let triangle = [[6.0, 4.0], [8.0, 4.0], [7.0, 6.0]];
        let mut curves: Vec<Drawn> = (0..3)
            .map(|k: usize| line(&[triangle[k], triangle[(k + 1) % 3]]))
            .collect();
        curves.push(line(&[[3.0, 0.0], [3.0, 10.0]]));
        let points = named(&[], &curves, 0.0);
        let inner = |p: &&P2| super::inside(**p, &triangle);
        assert_eq!((points.len(), points.iter().filter(inner).count()), (3, 1));
        // A hole is not taken, also inside a closed curve that is none.
        let hole = || vec![disc().points[..64].to_vec()];
        let only = |curves: &[Drawn]| {
            points_in_parts(&SQUARE, &hole(), curves, (0.0, 0.0), &mut 100_000_000)
        };
        assert!(matches!(only(&[disc()]), Naming::Whole));
        let points = all(only(&[disc(), circle(5.0, 5.0, 3.0)]));
        assert_eq!(points.len(), 2);
        assert_eq!(at(&points, [5.0, 5.0], 1.0), 0);
        assert_eq!(at(&points, [5.0, 5.0], 3.0), 1);
    }

    /// How the square is named, when what closes in it is left out: how many points its parts have.
    fn left_out(curves: &[Drawn], mut budget: usize) -> usize {
        match points_in_parts(&SQUARE, &[], curves, (0.0, 0.0), &mut budget) {
            Naming::Parts(Named {
                parts,
                closed,
                left_out,
            }) => {
                assert!(left_out && closed.is_empty());
                parts.len()
            }
            Naming::Whole => panic!("nothing closes in the square"),
            Naming::Unknown => 0,
        }
    }

    #[test]
    fn what_may_be_a_hole_or_has_no_room_is_left_out_and_told() {
        let all = 100_000_000;
        let across = || line(&[[3.0, 0.0], [3.0, 10.0]]);
        // A curve whose holes a region can leave out, also around a circle and beside a divider.
        let spline = || Drawn {
            settled: false,
            ..circle(7.0, 5.0, 2.0)
        };
        assert_eq!(left_out(&[spline()], all), 1);
        assert_eq!(left_out(&[spline(), circle(7.0, 5.0, 1.0)], all), 1);
        assert_eq!(left_out(&[across(), spline()], all), 2);
        // A half of one and a line close an area together.
        let half = Drawn {
            points: circle(7.0, 5.0, 2.0).points[..33].to_vec(),
            ..spline()
        };
        let chord = line(&[[5.0, 5.0], [9.0, 5.0]]);
        assert_eq!(left_out(&[half, chord], all), 1);
        // Two circles that are nearly equal, too near each other for a point between them.
        for gap in [0.003, 0.008] {
            let pair = [circle(5.0, 5.0, 3.0), circle(5.0, 5.0, 3.0 + gap)];
            assert_eq!(left_out(&pair, all), 1, "{gap}");
        }
        // The same circle twice is one.
        let twice = [circle(5.0, 5.0, 3.0), circle(5.0, 5.0, 3.0)];
        assert_eq!(named(&[], &twice, 0.0).len(), 2);
        // With less to compare than that takes, either the circles or all of it stay unknown.
        let discs = [circle(3.0, 5.0, 1.0), circle(7.0, 5.0, 1.0)];
        assert_eq!(named(&[], &discs, 0.0).len(), 3);
        for budget in [0, 1_000, 100_000, 300_000, 1_000_000] {
            let found = points_in_parts(&SQUARE, &[], &discs, (0.0, 0.0), &mut { budget });
            match found {
                Naming::Unknown => {}
                Naming::Parts(found) => {
                    assert_eq!(found.closed.len(), if found.left_out { 0 } else { 2 });
                }
                Naming::Whole => panic!("two discs close in the square"),
            }
        }
        assert_eq!(left_out(&discs, 1_000), 0);
    }

    #[test]
    fn a_narrow_part_is_named_with_less_room() {
        let strip = [
            line(&[[3.0, 0.0], [3.0, 10.0]]),
            line(&[[3.02, 0.0], [3.02, 10.0]]),
        ];
        assert_eq!(named(&[], &strip, 0.015).len(), 3);
    }

    #[test]
    fn many_round_holes_stay_within_the_limits() {
        let mut curves: Vec<Drawn> = Vec::new();
        for k in 0..30 {
            let (x, y) = (1.5 + 1.5 * f64::from(k % 6), 1.0 + 2.0 * f64::from(k / 6));
            curves.push(circle(x, y, 0.4));
        }
        let holes: Vec<Vec<P2>> = curves.iter().map(|c| c.points[..64].to_vec()).collect();
        curves.push(line(&[[0.6, 0.0], [0.6, 10.0]]));
        assert_eq!(named(&holes, &curves, 0.0).len(), 2);
    }

    #[test]
    fn thinning_keeps_ends_and_corners() {
        let (points, moved) = super::thinned(&SQUARE);
        assert_eq!((points.as_slice(), moved), (&SQUARE[..], 0.0));
        let round = circle(0.0, 0.0, 3.0).points;
        let fine: Vec<P2> = (0..=512)
            .map(|k| {
                let angle = std::f64::consts::TAU * f64::from(k % 512) / 512.0;
                [3.0 * angle.cos(), 3.0 * angle.sin()]
            })
            .collect();
        let (points, moved) = super::thinned(&fine);
        assert!(points.len() < 150 && moved > 0.0, "{}", points.len());
        assert_eq!((points[0], points[points.len() - 1]), (fine[0], fine[512]));
        assert_eq!(super::thinned(&round).0.len(), round.len());
    }

    #[test]
    fn what_closes_by_itself_beside_a_divider_is_told() {
        let across = || line(&[[3.0, 0.0], [3.0, 10.0]]);
        let (areas, floating) = divided(&[], &[across(), circle(7.0, 5.0, 1.0)]);
        assert_eq!((areas, floating), (vec![30.0, 70.0], 1));
        let halves = [
            across(),
            line(&[[6.0, 5.0], [7.0, 6.0], [8.0, 5.0]]),
            line(&[[6.0, 5.0], [7.0, 4.0], [8.0, 5.0]]),
        ];
        assert_eq!(divided(&[], &halves), (vec![30.0, 70.0], 1));
        assert!(parts(&SQUARE, &[], &[across()], 0.0, &mut 10).is_none());
    }
}
