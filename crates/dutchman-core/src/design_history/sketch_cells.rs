//! The smallest closed regions the lines, arcs and circles of a sketch divide its plane into,
//! and the outline of a planar face. Everything is computed from the exact curves; a curve
//! or a contact that is not understood refuses the whole sketch.
use super::separate::{distance, surrounds, Piece};
use super::{dot, intersections, no_length, sub, Area, Curve, P};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

/// Ends this close, in millimeters, are one point.
const JOINED: f64 = 1e-6;
/// Where a line runs into an arc without a corner, rounding moves the computed crossing by up
/// to this much. A crossing this close to a contact already found is the same contact.
const CONTACT: f64 = 1e-3;
const MAX_CURVES: usize = 1024;
const MAX_PIECES: usize = 4096;
/// Two curves that leave a point in directions closer than this have no proven order there.
const DIRECTION: f64 = 1e-9;
/// Rays pass ends and tangent points at least this far away, in millimeters.
const CLEAR: f64 = 1e-5;
/// How many points of a region are compared with the stored bodies.
const SAMPLES: usize = 6;

fn length(a: P, b: P) -> f64 {
    let d = sub(a, b);
    d.0.hypot(d.1)
}

/// One region of the arrangement.
pub(in crate::design_history) struct Cell {
    outer: Vec<Piece<'static>>,
    holes: Vec<Vec<Piece<'static>>>,
}

/// Every bounded region of a sketch, and the curves that bound them.
pub(in crate::design_history) struct Cells {
    pub(in crate::design_history) cells: Vec<Cell>,
    curves: Vec<Curve<'static>>,
}

/// A piece of a curve between two neighboring contacts.
struct Span {
    id: String,
    curve: Curve<'static>,
    /// The part of the sketch curve this is, in the curve's own parameters.
    range: (f64, f64),
    from: usize,
    to: usize,
}

/// The parameters at which the other curves meet `curve`.
fn cuts(
    at: usize,
    curves: &[(String, Curve<'static>)],
    areas: &[Area],
) -> Result<Vec<f64>, String> {
    let (_, curve) = curves.get(at).ok_or("a sketch curve is missing")?;
    let area = areas.get(at).ok_or("a sketch curve is missing")?;
    let on = |c: Curve<'static>, p: P| {
        c.parameter(p)
            .filter(|t| length(c.at(*t), p) <= JOINED)
            .or_else(|| {
                // An angle just before an open arc's start reads as almost a full turn.
                let (a, b) = c.bounds();
                [a, b].into_iter().find(|t| length(c.at(*t), p) <= JOINED)
            })
    };
    let ends = |c: Curve<'static>| {
        let (a, b) = c.bounds();
        if c.closed() {
            vec![]
        } else {
            vec![c.at(a), c.at(b)]
        }
    };
    let mut found = Vec::new();
    for (index, ((_, other), box_of_other)) in curves.iter().zip(areas).enumerate() {
        if index == at || area.wider(CONTACT).apart(box_of_other) {
            continue;
        }
        let mut contacts: Vec<P> = ends(*other)
            .into_iter()
            .filter(|p| on(*curve, *p).is_some())
            .chain(
                ends(*curve)
                    .into_iter()
                    .filter(|p| on(*other, *p).is_some()),
            )
            .collect();
        if curve.cut_ends(*other).is_none() {
            let mut points = intersections(*curve, *other)?;
            // The two crossings of a curve that only touches are one contact.
            if let [p, q] = points.as_slice() {
                if length(*p, *q) <= CONTACT {
                    points = vec![((p.0 + q.0) / 2., (p.1 + q.1) / 2.)];
                }
            }
            for p in points {
                if contacts.iter().any(|known| length(*known, p) <= CONTACT) {
                    continue;
                }
                if on(*curve, p).is_some() && on(*other, p).is_some() {
                    contacts.push(p);
                }
            }
        }
        found.extend(contacts.into_iter().filter_map(|p| on(*curve, p)));
    }
    Ok(found)
}

fn spans(curves: &[(String, Curve<'static>)]) -> Result<(Vec<Span>, Vec<P>), String> {
    let mut points: Vec<P> = Vec::new();
    let mut out: Vec<Span> = Vec::new();
    let areas: Vec<Area> = curves.iter().map(|(_, curve)| Area::of(*curve)).collect();
    for (index, (id, curve)) in curves.iter().enumerate() {
        let (a, b) = curve.bounds();
        let mut at = cuts(index, curves, &areas)?;
        if !curve.closed() {
            at.extend([a, b]);
        }
        at.sort_by(f64::total_cmp);
        at.dedup_by(|x, y| length(curve.at(*x), curve.at(*y)) <= JOINED);
        if curve.closed() {
            // The end of a full turn is its start.
            if at.len() > 1 {
                if let (Some(first), Some(last)) = (at.first(), at.last()) {
                    if length(curve.at(*first), curve.at(*last)) <= JOINED {
                        at.pop();
                    }
                }
            }
            let first = at.first().copied().unwrap_or(a);
            if at.is_empty() {
                at.push(first);
            }
            at.push(first + TAU);
        }
        for pair in at.windows(2) {
            let [from, to] = pair else { continue };
            let piece = curve.span(*from, *to);
            let mut vertex = |p: P| {
                points
                    .iter()
                    .position(|known| length(*known, p) <= 2. * JOINED)
                    .unwrap_or_else(|| {
                        points.push(p);
                        points.len() - 1
                    })
            };
            let ends = (vertex(curve.at(*from)), vertex(curve.at(*to)));
            let middle = curve.at((from + to) / 2.);
            // Curves drawn on top of each other bound the same regions once.
            let repeated = out.iter().any(|span| {
                let (x, y) = span.curve.bounds();
                ((span.from, span.to) == ends || (span.to, span.from) == ends)
                    && length(span.curve.at((x + y) / 2.), middle) <= CLEAR
            });
            if !repeated {
                out.push(Span {
                    id: id.clone(),
                    curve: piece,
                    range: (*from, *to),
                    from: ends.0,
                    to: ends.1,
                });
            }
            if out.len() > MAX_PIECES {
                return Err("the sketch has too many curve pieces to compare".into());
            }
        }
    }
    // A curve with a free end bounds nothing.
    loop {
        let mut met = vec![0usize; points.len()];
        for span in &out {
            for end in [span.from, span.to] {
                if let Some(count) = met.get_mut(end) {
                    *count += 1;
                }
            }
        }
        let before = out.len();
        out.retain(|span| {
            [span.from, span.to]
                .iter()
                .all(|end| met.get(*end).is_some_and(|count| *count > 1))
        });
        if out.len() == before {
            return Ok((out, points));
        }
    }
}

/// How far a piece gets from the end it leaves.
fn reach(curve: Curve<'static>, back: bool) -> f64 {
    let (a, b) = curve.bounds();
    let (from, to) = if back { (b, a) } else { (a, b) };
    let start = curve.at(from);
    (1..=8)
        .map(|k| length(curve.at(from + (to - from) * f64::from(k) / 8.), start))
        .fold(0., f64::max)
}

/// The direction in which a piece first reaches `radius` from the end it leaves. Unlike a
/// tangent, it tells a line from an arc that starts along it.
fn heading(curve: Curve<'static>, back: bool, radius: f64) -> Option<f64> {
    let (a, b) = curve.bounds();
    let (from, to) = if back { (b, a) } else { (a, b) };
    let start = curve.at(from);
    let far = |t: f64| length(curve.at(from + (to - from) * t), start);
    let (mut low, mut high) = (0., None);
    for k in 1..=64 {
        let t = f64::from(k) / 64.;
        if far(t) >= radius {
            high = Some(t);
            break;
        }
        low = t;
    }
    let mut high = high?;
    for _ in 0..60 {
        let middle = (low + high) / 2.;
        if far(middle) >= radius {
            high = middle;
        } else {
            low = middle;
        }
    }
    let d = sub(curve.at(from + (to - from) * high), start);
    Some(d.1.atan2(d.0))
}

impl Cells {
    /// Divide the plane by `curves`, by their ids.
    pub(in crate::design_history) fn read(
        curves: &BTreeMap<String, Value>,
    ) -> Result<Self, String> {
        if curves.is_empty() || curves.len() > MAX_CURVES {
            return Err("the number of sketch curves is not supported yet".into());
        }
        let curves = curves
            .iter()
            .map(|(id, geometry)| Curve::read(geometry).map(|curve| (id, curve)))
            // A line of zero length divides nothing.
            .filter(|read| !matches!(read, Ok((_, c)) if no_length(*c)))
            .map(|read| {
                let (id, curve) = read?;
                let (a, b) = curve.bounds();
                let numbers = [curve.at(a), curve.at(b), curve.at((a + b) / 2.)];
                if matches!(curve, Curve::Oval(_)) {
                    return Err("dividing a sketch by ellipses is not supported yet".to_owned());
                }
                if numbers
                    .iter()
                    .any(|p| !(p.0.abs() <= 1e6 && p.1.abs() <= 1e6))
                {
                    return Err("a sketch curve is too far away to compare".to_owned());
                }
                if reach(curve, false) <= CONTACT {
                    return Err("a sketch curve is too short to compare".to_owned());
                }
                Ok((id.clone(), curve))
            })
            .collect::<Result<Vec<_>, String>>()?;
        if curves.is_empty() {
            return Err("the sketch has only lines of zero length, which bound nothing".into());
        }
        let (spans, points) = spans(&curves)?;
        let cells = trace(&spans, &points)?;
        Ok(Self {
            cells,
            curves: curves.into_iter().map(|(_, curve)| curve).collect(),
        })
    }

    /// Whether `p` lies on a curve of the sketch.
    pub(in crate::design_history) fn on_a_curve(&self, p: P, tolerance: f64) -> bool {
        self.curves
            .iter()
            .any(|curve| distance(p, *curve) <= tolerance)
    }
}

/// Follow every side of every piece, keeping the region on the left.
fn trace(spans: &[Span], points: &[P]) -> Result<Vec<Cell>, String> {
    const UNORDERED: &str = "the order of the sketch curves around a shared point is not proved";
    // Side 2n runs along piece n and side 2n + 1 against it.
    let mut leaving: Vec<Vec<usize>> = vec![Vec::new(); points.len()];
    for (index, span) in spans.iter().enumerate() {
        for (vertex, side) in [(span.from, 2 * index), (span.to, 2 * index + 1)] {
            leaving.get_mut(vertex).ok_or(UNORDERED)?.push(side);
        }
    }
    let mut next: BTreeMap<usize, usize> = BTreeMap::new();
    for sides in &leaving {
        let curve = |side: usize| spans.get(side / 2).map(|span| (span.curve, side % 2 == 1));
        let radius = sides
            .iter()
            .filter_map(|side| curve(*side).map(|(c, back)| reach(c, back)))
            .fold(f64::INFINITY, f64::min)
            * 0.05;
        let mut around = sides
            .iter()
            .map(|side| {
                let (c, back) = curve(*side)?;
                Some((heading(c, back, radius)?, *side))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(UNORDERED)?;
        around.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (index, (angle, side)) in around.iter().enumerate() {
            let previous = if index == 0 {
                around.last()
            } else {
                around.get(index - 1)
            };
            let (before, turn) = previous.ok_or(UNORDERED)?;
            if around.len() > 1 && (angle - before).rem_euclid(TAU) <= DIRECTION {
                return Err(UNORDERED.into());
            }
            // Arriving against `side`, the next side to the left is the one before it.
            next.insert(side ^ 1, *turn);
        }
    }
    // The pieces that hang together share a component.
    let mut component: Vec<usize> = (0..points.len()).collect();
    loop {
        let mut changed = false;
        for span in spans {
            let (Some(a), Some(b)) = (
                component.get(span.from).copied(),
                component.get(span.to).copied(),
            ) else {
                return Err(UNORDERED.into());
            };
            if a != b {
                for vertex in [span.from, span.to] {
                    if let Some(entry) = component.get_mut(vertex) {
                        *entry = a.min(b);
                    }
                }
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut seen = vec![false; 2 * spans.len()];
    let mut outlines: Vec<(f64, usize, Cell)> = Vec::new();
    let mut contours: Vec<(usize, Vec<Piece<'static>>)> = Vec::new();
    for first in 0..seen.len() {
        if seen.get(first) == Some(&true) {
            continue;
        }
        let mut ring = Vec::new();
        let mut side = first;
        let owner = spans
            .get(first / 2)
            .and_then(|span| component.get(span.from))
            .copied()
            .ok_or(UNORDERED)?;
        loop {
            let visited = seen.get_mut(side).ok_or(UNORDERED)?;
            if *visited {
                return Err(UNORDERED.into());
            }
            *visited = true;
            let span = spans.get(side / 2).ok_or(UNORDERED)?;
            ring.push(Piece::new(
                &json!({"entity": span.id, "interval": [span.range.0, span.range.1]}),
                span.curve,
                side % 2 == 1,
            ));
            side = *next.get(&side).ok_or(UNORDERED)?;
            if side == first {
                break;
            }
        }
        let origin = ring.first().ok_or(UNORDERED)?.ends().0;
        let area: f64 = ring.iter().map(|piece| piece.sweep(origin)).sum();
        if area.is_nan() || area.abs() <= JOINED {
            return Err("a region of the sketch is too small to compare".into());
        }
        if area > 0. {
            outlines.push((
                area,
                owner,
                Cell {
                    outer: ring,
                    holes: Vec::new(),
                },
            ));
        } else {
            contours.push((owner, ring));
        }
    }
    // The outside of each component is a hole of the smallest region around it.
    outlines.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (owner, contour) in contours {
        let p = contour.first().ok_or(UNORDERED)?.ends().0;
        for (_, other, cell) in &mut outlines {
            if *other == owner {
                continue;
            }
            if surrounds(&cell.outer, p).ok_or(UNORDERED)? {
                cell.holes.push(contour);
                break;
            }
        }
    }
    Ok(outlines.into_iter().map(|(_, _, cell)| cell).collect())
}

impl Cell {
    fn pieces(&self) -> impl Iterator<Item = &Piece<'static>> {
        self.outer.iter().chain(self.holes.iter().flatten())
    }

    /// Whether `p`, which is on none of its curves, lies in this region.
    pub(in crate::design_history) fn contains(&self, p: P) -> Option<bool> {
        if !surrounds(&self.outer, p)? {
            return Some(false);
        }
        for hole in &self.holes {
            if surrounds(hole, p)? {
                return Some(false);
            }
        }
        Some(true)
    }

    /// Three points along each piece of its boundary, holes included.
    pub(in crate::design_history) fn runs(&self) -> Vec<[P; 3]> {
        self.pieces()
            .map(|piece| {
                let (a, b) = piece.curve.bounds();
                [0.1, 0.5, 0.9].map(|part| piece.curve.at(a + (b - a) * part))
            })
            .collect()
    }

    /// Whether another outline lies inside this region.
    pub(in crate::design_history) fn has_holes(&self) -> bool {
        !self.holes.is_empty()
    }

    /// The region as a profile states it: directed pieces of its boundary curves.
    pub(in crate::design_history) fn region(&self) -> Value {
        let ring = |ring: &[Piece<'static>]| -> Vec<Value> {
            ring.iter().map(Piece::boundary_row).collect()
        };
        json!({"outer": ring(&self.outer),
            "holes": self.holes.iter().map(|hole| ring(hole)).collect::<Vec<_>>()})
    }

    /// Points inside the region, each at least `clearance` from its boundary, roomiest first.
    pub(in crate::design_history) fn samples(&self, clearance: f64) -> Vec<P> {
        let (low, high) = self.outer.iter().fold(
            (
                (f64::INFINITY, f64::INFINITY),
                (f64::NEG_INFINITY, f64::NEG_INFINITY),
            ),
            |(low, high), piece| {
                (
                    (low.0.min(piece.low.0), low.1.min(piece.low.1)),
                    (high.0.max(piece.high.0), high.1.max(piece.high.1)),
                )
            },
        );
        let size = length(low, high);
        let mut tried = Vec::new();
        for x in 1..=7 {
            for y in 1..=7 {
                let part = |a: f64, b: f64, k: i32| a + (b - a) * (f64::from(k) - 0.37) / 7.;
                tried.push((part(low.0, high.0, x), part(low.1, high.1, y)));
            }
        }
        // Narrow regions: step off the boundary to its inner side.
        for piece in self.pieces().take(64) {
            let (a, b) = piece.curve.bounds();
            for part in [0.5, 0.21, 0.83] {
                let t = a + (b - a) * part;
                let along = sub(
                    piece.curve.at(t + (b - a) * 1e-3),
                    piece.curve.at(t - (b - a) * 1e-3),
                );
                let norm = along.0.hypot(along.1);
                if norm <= 0. {
                    continue;
                }
                let turn = if piece.back { -1. } else { 1. };
                let left = (-along.1 / norm * turn, along.0 / norm * turn);
                let p = piece.curve.at(t);
                for step in [0.1, 0.03, 0.01, 0.003, 0.001] {
                    let by = step * size;
                    tried.push((p.0 + left.0 * by, p.1 + left.1 * by));
                }
            }
        }
        let mut kept: Vec<(f64, P)> = tried
            .into_iter()
            .filter_map(|p| {
                let room = self
                    .pieces()
                    .map(|piece| distance(p, piece.curve))
                    .fold(f64::INFINITY, f64::min);
                (room >= clearance && self.contains(p) == Some(true)).then_some((room, p))
            })
            .collect();
        kept.sort_by(|a, b| b.0.total_cmp(&a.0));
        // Keep points apart, so that one stored edge cannot decide all of them alike.
        let mut out: Vec<P> = Vec::new();
        for (room, p) in kept {
            if out.len() < SAMPLES && out.iter().all(|q| length(*q, p) > room * 0.5) {
                out.push(p);
            }
        }
        out
    }
}

/// The boundary of a planar face, in the coordinates of its plane.
#[derive(Default)]
pub(in crate::design_history) struct Outline {
    curves: Vec<Curve<'static>>,
    /// Boxes around boundary curves that are not lines, circles or ellipses. A ray through one
    /// decides nothing.
    unread: Vec<(P, P)>,
}

impl Outline {
    pub(in crate::design_history) fn line(&mut self, a: P, b: P) {
        self.curves.push(Curve::Line(a, b));
    }

    /// The arc from angle `start` counterclockwise over `sweep`.
    pub(in crate::design_history) fn arc(
        &mut self,
        center: P,
        radius: f64,
        start: f64,
        sweep: f64,
    ) {
        let closed = sweep >= TAU - 1e-9;
        self.curves
            .push(Curve::Round(center, radius, start, start + sweep, closed));
    }

    pub(in crate::design_history) fn unread(&mut self, low: P, high: P) {
        self.unread.push((low, high));
    }

    pub(in crate::design_history) fn on_a_curve(&self, p: P, tolerance: f64) -> bool {
        self.curves
            .iter()
            .any(|curve| distance(p, *curve) <= tolerance)
    }

    /// Whether `p` lies inside. `None` when it is on the boundary or not proved.
    pub(in crate::design_history) fn inside(&self, p: P) -> Option<bool> {
        let far = |q: P| length(p, q);
        let mut size: f64 = 1.;
        for curve in &self.curves {
            size = size.max(match *curve {
                Curve::Line(a, b) => far(a).max(far(b)),
                Curve::Round(c, r, ..) => far(c) + r,
                Curve::Oval(e) => far(e.center) + e.radii.0,
                // An outline is given only lines, arcs and circles.
                Curve::Spline(..) => return None,
            });
        }
        if !size.is_finite() || self.on_a_curve(p, CLEAR) {
            return None;
        }
        let mut found = None;
        let mut agreed = 0;
        for k in 0..12 {
            // Turns by the golden angle never line up with a drawing's own directions.
            let angle = 0.3713 + f64::from(k) * PI * (3. - 5_f64.sqrt());
            let Some(crossed) = self.crossed(p, (angle.cos(), angle.sin()), 2. * size + 1.) else {
                continue;
            };
            let odd = crossed % 2 == 1;
            if found.is_some_and(|known| known != odd) {
                return None;
            }
            found = Some(odd);
            agreed += 1;
            if agreed == 2 {
                break;
            }
        }
        found
    }

    /// How often a ray crosses the boundary, or `None` when it comes too close to an end or
    /// only touches.
    fn crossed(&self, p: P, way: P, far: f64) -> Option<usize> {
        let end = (p.0 + way.0 * far, p.1 + way.1 * far);
        if self.unread.iter().any(|(low, high)| {
            let (mut from, mut to) = (0_f64, far);
            for (at, step, low, high) in [
                (p.0, way.0, low.0 - CLEAR, high.0 + CLEAR),
                (p.1, way.1, low.1 - CLEAR, high.1 + CLEAR),
            ] {
                if step.abs() <= 1e-12 {
                    if at < low || at > high {
                        return false;
                    }
                    continue;
                }
                let (a, b) = ((low - at) / step, (high - at) / step);
                from = from.max(a.min(b));
                to = to.min(a.max(b));
            }
            from <= to
        }) {
            return None;
        }
        let mut count = 0usize;
        for curve in &self.curves {
            let points = intersections(Curve::Line(p, end), *curve).ok()?;
            let touches = matches!(points.as_slice(), [a, b] if length(*a, *b) <= CONTACT);
            let (a, b) = curve.bounds();
            for hit in points {
                let along = dot(sub(hit, p), way);
                if along < -CLEAR || along > far {
                    continue;
                }
                if !curve.closed()
                    && [a, b]
                        .into_iter()
                        .any(|t| length(curve.at(t), hit) <= CLEAR)
                {
                    return None;
                }
                if curve
                    .parameter(hit)
                    .is_none_or(|t| length(curve.at(t), hit) > CLEAR)
                {
                    continue;
                }
                if touches || along <= CLEAR {
                    return None;
                }
                count += 1;
            }
        }
        Some(count)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    fn line(a: P, b: P) -> Value {
        json!({"kind":"line","start":{"u":a.0,"v":a.1},"end":{"u":b.0,"v":b.1}})
    }
    fn circle(c: P, radius: f64) -> Value {
        json!({"kind":"circle","center":{"u":c.0,"v":c.1},"radius":radius})
    }
    fn arc(c: P, radius: f64, start: f64, end: f64) -> Value {
        json!({"kind":"arc","center":{"u":c.0,"v":c.1},"radius":radius,
            "start_angle":start,"end_angle":end})
    }
    fn read(curves: Vec<Value>) -> Result<Cells, String> {
        Cells::read(
            &curves
                .into_iter()
                .enumerate()
                .map(|(k, curve)| (format!("c{k}"), curve))
                .collect(),
        )
    }
    fn rectangle(low: P, high: P) -> Vec<Value> {
        let corners = [low, (high.0, low.1), high, (low.0, high.1)];
        (0..4)
            .map(|k| line(corners[k], corners[(k + 1) % 4]))
            .collect()
    }
    /// How many regions hold `p`.
    fn holding(cells: &Cells, p: P) -> usize {
        cells
            .cells
            .iter()
            .filter(|cell| cell.contains(p) == Some(true))
            .count()
    }

    #[test]
    fn a_line_of_zero_length_divides_nothing() {
        let mut curves = rectangle((0., 0.), (10., 6.));
        curves.push(line((10., 6.), (10., 6.)));
        assert_eq!(read(curves).unwrap().cells.len(), 1);
        let error = read(vec![line((1., 1.), (1., 1.))]).err().unwrap();
        assert!(error.contains("zero length"), "{error}");
        // A line this short but not without length is not read.
        assert!(read(vec![line((1., 1.), (1.0005, 1.))]).is_err());
    }

    #[test]
    fn several_hundred_curves_are_divided() {
        // A row of 300 circles, each through the centers of its neighbors, and one far away.
        let mut curves: Vec<Value> = (0..300).map(|k| circle((f64::from(k), 0.), 1.)).collect();
        curves.push(circle((0., 50.), 1.));
        let cells = read(curves).unwrap();
        // Each point of the row lies in at most two circles: 299 lenses, 298 regions between
        // two lenses above the row and as many below, the two moons at its ends, and the disk.
        assert_eq!(cells.cells.len(), 299 + 2 * 298 + 2 + 1);
        assert_eq!(holding(&cells, (0.5, 0.)), 1);
    }

    #[test]
    fn a_line_across_a_rectangle_makes_two_regions() {
        let mut curves = rectangle((0., 0.), (10., 6.));
        curves.push(line((4., -2.), (4., 9.)));
        let cells = read(curves).unwrap();
        assert_eq!(cells.cells.len(), 2);
        for p in [(1., 1.), (9., 5.)] {
            assert_eq!(holding(&cells, p), 1);
        }
        assert_eq!(holding(&cells, (4.5, 7.)), 0);
        // The cut side names the part of its curve in that curve's own parameters.
        let left = cells
            .cells
            .iter()
            .find(|cell| cell.contains((1., 1.)) == Some(true))
            .unwrap()
            .region();
        let bottom = left["outer"]
            .as_array()
            .unwrap()
            .iter()
            .find(|edge| edge["entity"] == "c0")
            .unwrap();
        let interval = &bottom["interval"];
        assert!(interval[0].as_f64().unwrap().abs() < 1e-9);
        assert!((interval[1].as_f64().unwrap() - 0.4).abs() < 1e-9);
        assert_eq!(bottom["reversed"], false);
    }

    #[test]
    fn a_closed_curve_inside_another_is_its_hole() {
        let mut curves = rectangle((0., 0.), (10., 10.));
        curves.push(circle((5., 5.), 2.));
        let cells = read(curves).unwrap();
        assert_eq!(cells.cells.len(), 2);
        let ring = &cells.cells[1];
        assert_eq!(ring.contains((1., 1.)), Some(true));
        assert_eq!(ring.contains((5., 5.)), Some(false));
        let region = ring.region();
        assert_eq!(region["holes"].as_array().unwrap().len(), 1);
        assert_eq!(region["holes"][0][0]["entity"], "c4");
        assert_eq!(region["holes"][0][0]["reversed"], true);
        for p in ring.samples(0.01) {
            assert_eq!(ring.contains(p), Some(true));
        }
    }

    #[test]
    fn a_slot_whose_sides_run_into_a_circle_keeps_every_region() {
        // Two sides that touch a whole circle and the round end of a slot.
        let cells = read(vec![
            circle((0., 0.), 2.),
            line((-2., 0.), (-2., 8.)),
            line((2., 0.), (2., 8.)),
            arc((0., 8.), 2., 0., PI),
        ])
        .unwrap();
        assert_eq!(cells.cells.len(), 2);
        assert_eq!(holding(&cells, (0., 0.)), 1);
        assert_eq!(holding(&cells, (0., 6.)), 1);
        assert_eq!(holding(&cells, (0., 9.)), 1);
        assert_eq!(holding(&cells, (0., -3.)), 0);
    }

    #[test]
    fn lines_drawn_on_top_of_each_other_bound_a_region_once() {
        let mut curves = rectangle((0., 0.), (10., 10.));
        curves.push(line((2., 0.), (7., 0.)));
        curves.push(line((3., 3.), (3., 5.)));
        let cells = read(curves).unwrap();
        // The line that ends inside bounds nothing.
        assert_eq!(cells.cells.len(), 1);
        assert_eq!(holding(&cells, (5., 5.)), 1);
    }

    #[test]
    fn an_ellipse_is_not_divided() {
        assert!(read(vec![json!({"kind":"ellipse","center":{"u":0.,"v":0.},
            "major_angle":0.,"major_radius":3.,"minor_radius":2.})])
        .is_err());
    }

    #[test]
    fn an_outline_tells_inside_from_outside_and_leaves_its_edge_open() {
        let mut outline = Outline::default();
        outline.line((0., 0.), (4., 0.));
        outline.arc((0., 0.), 4., 0., PI);
        outline.line((-4., 0.), (0., 0.));
        assert_eq!(outline.inside((0., 1.)), Some(true));
        assert_eq!(outline.inside((0., -1.)), Some(false));
        assert_eq!(outline.inside((0., 4.)), None);
        outline.unread((-1., -1.), (1., 0.5));
        assert_eq!(outline.inside((0., 0.2)), None);
    }
}
