//! Where a planar sketch spline meets the other curves of its sketch.
//!
//! Every curve becomes a chain of rational Bézier spans. A span lies inside the convex hull of
//! its poles, so spans whose hulls are apart cannot meet. The others are halved until both are
//! tiny, and each group of tiny spans that is left is one contact. An end of a curve that lies
//! on the other one, or one clean crossing, gives a point. A contact that is neither is a touch,
//! or two shallow crossings, when the bends of the two curves prove it; anything else is not
//! decided.
use super::{cross, dot, near, sub, within, EPS, P};
use crate::spline::{insert_spline_knot, restrict};
use serde_json::Value;
use std::f64::consts::FRAC_PI_2;
#[path = "spline_rings.rs"]
mod rings;
#[path = "spline_touch.rs"]
mod touch;

/// Spans smaller than this are not halved any further, in millimeters.
const TINY: f64 = 1e-5;
/// Two curves that cross are within the sketch tolerance of each other for at most this length.
const CROSSING: f64 = 1e-4;
/// The same where a curve ends on the other one, which fixes the point: a smooth run-in stays
/// close for longer than a crossing does.
const RUN_IN: f64 = 1e-2;
/// The least sine of the angle between two curves that cross.
const STEEP: f64 = 1e-3;
/// Farther out than this, rounding is no longer far below the sketch tolerance.
const LIMIT: f64 = 1e6;
/// The most pairs of tiny spans one pair of curves may leave.
const MAX_CONTACTS: usize = 4096;
/// The most halvings of one pair of spans.
const MAX_DEPTH: usize = 120;
/// Pairs of spans compared for one profile.
pub(super) const BUDGET: usize = 1 << 20;

pub(super) const UNDECIDED: &str = "a spline touches or runs along another sketch curve, and the point where they meet is not decided; this profile is not supported yet";
const TOO_MUCH: &str = "finding where the splines of this sketch meet its other curves takes too many steps; this profile is not supported yet";

fn length(v: P) -> f64 {
    v.0.hypot(v.1)
}
fn apart(a: P, b: P) -> f64 {
    length(sub(a, b))
}
fn blend(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    let [ax, ay, aw] = a;
    let [bx, by, bw] = b;
    let mix = |a: f64, b: f64| (1. - t) * a + t * b;
    [mix(ax, bx), mix(ay, by), mix(aw, bw)]
}
fn blended(row: &[[f64; 3]], t: f64) -> Vec<[f64; 3]> {
    row.iter()
        .zip(row.iter().skip(1))
        .map(|(a, b)| blend(*a, *b, t))
        .collect()
}

/// One Bézier span with its parameter interval on the whole curve. The poles are weighted.
#[derive(Clone, Debug, PartialEq)]
struct Span {
    poles: Vec<[f64; 3]>,
    hull: Vec<P>,
    from: f64,
    to: f64,
    size: f64,
}
impl Span {
    fn new(poles: Vec<[f64; 3]>, from: f64, to: f64) -> Option<Self> {
        let hull: Vec<P> = poles.iter().map(|[x, y, w]| (x / w, y / w)).collect();
        let bounded = |p: &P| p.0.abs() <= LIMIT && p.1.abs() <= LIMIT;
        if !poles.iter().all(|[_, _, w]| *w > 0. && w.is_finite()) || !hull.iter().all(bounded) {
            return None;
        }
        let first = *hull.first()?;
        let size = hull.iter().map(|p| apart(*p, first)).fold(0., f64::max);
        Some(Self {
            poles,
            hull,
            from,
            to,
            size,
        })
    }
    fn halves(&self) -> Option<[Self; 2]> {
        self.split(0.5, (self.from + self.to) / 2.)
    }
    /// The two parts on either side of `share`, the fraction of the span at the parameter
    /// `middle`.
    fn split(&self, share: f64, middle: f64) -> Option<[Self; 2]> {
        let mut row = self.poles.clone();
        let mut left = vec![*row.first()?];
        let mut right = vec![*row.last()?];
        while row.len() > 1 {
            row = blended(&row, share);
            left.push(*row.first()?);
            right.push(*row.last()?);
        }
        right.reverse();
        Some([
            Self::new(left, self.from, middle)?,
            Self::new(right, middle, self.to)?,
        ])
    }
    fn start(&self) -> P {
        self.hull.first().copied().unwrap_or((f64::NAN, f64::NAN))
    }
    fn chord(&self) -> P {
        self.hull
            .last()
            .map_or((0., 0.), |last| sub(*last, self.start()))
    }
    /// Whether a line proves the hulls farther apart than `gap`.
    fn clear_of(&self, other: &Self, gap: f64) -> bool {
        let parted = |axis: P| {
            let reach = |hull: &[P]| {
                hull.iter()
                    .map(|p| dot(axis, *p))
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), at| {
                        (low.min(at), high.max(at))
                    })
            };
            let (a, b) = (reach(&self.hull), reach(&other.hull));
            a.0 > b.1 + gap || b.0 > a.1 + gap
        };
        parted((1., 0.))
            || parted((0., 1.))
            || [self.chord(), other.chord()].into_iter().any(|d| {
                let size = length(d);
                size > 0. && (parted((-d.1 / size, d.0 / size)) || parted((d.0 / size, d.1 / size)))
            })
    }
}

/// A curve as Bézier spans that follow each other.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Path {
    spans: Vec<Span>,
    low: f64,
    high: f64,
    closed: bool,
}
impl Path {
    fn new(spans: Vec<Span>, closed: bool) -> Option<Self> {
        let (low, high) = (spans.first()?.from, spans.last()?.to);
        Some(Self {
            spans,
            low,
            high,
            closed,
        })
    }

    /// The spline of a sketch curve row, with the parameters its knots state.
    pub(super) fn spline(curve: &Value) -> Result<Self, String> {
        let unread = || "its spline is not completely readable".to_owned();
        let degree = curve
            .get("degree")
            .and_then(Value::as_u64)
            .and_then(|degree| usize::try_from(degree).ok())
            .filter(|degree| (1..=9).contains(degree))
            .ok_or_else(unread)?;
        let knots: Vec<f64> = curve
            .get("knots")
            .and_then(Value::as_array)
            .and_then(|knots| knots.iter().map(Value::as_f64).collect())
            .ok_or_else(unread)?;
        let poles = curve
            .pointer("/poles/points")
            .and_then(Value::as_array)
            .ok_or_else(unread)?;
        let poles: Vec<[f64; 3]> = poles
            .iter()
            .map(|row| {
                let (at, weight) = match row.get("point") {
                    Some(at) => (at, row.get("weight")?.as_f64()?),
                    None => (row, 1.),
                };
                let (u, v) = (at.get("u")?.as_f64()?, at.get("v")?.as_f64()?);
                Some([u * weight, v * weight, weight])
            })
            .collect::<Option<_>>()
            .ok_or_else(unread)?;
        if poles.iter().any(|[_, _, weight]| *weight <= 0.) {
            return Err("splines with zero or negative weights are not supported yet".into());
        }
        let low = *knots.get(degree).ok_or_else(unread)?;
        let high = *knots.get(poles.len()).ok_or_else(unread)?;
        let (mut knots, mut poles) =
            restrict(degree, knots, poles, low, high).ok_or_else(unread)?;
        let mut breaks = knots.clone();
        breaks.dedup();
        for knot in breaks.iter().filter(|knot| **knot > low && **knot < high) {
            let stated = knots.iter().filter(|k| *k == knot).count();
            if stated > degree {
                return Err("splines made of separate parts are not supported yet".into());
            }
            for _ in stated..degree {
                insert_spline_knot(degree, &mut knots, &mut poles, *knot).ok_or_else(unread)?;
            }
        }
        let spans: Vec<Span> = poles
            .windows(degree + 1)
            .step_by(degree)
            .zip(breaks.iter().zip(breaks.iter().skip(1)))
            .map(|(poles, (from, to))| Span::new(poles.to_vec(), *from, *to))
            .collect::<Option<_>>()
            .ok_or("its spline exceeds the supported size")?;
        if spans.len() + 1 != breaks.len() {
            return Err(unread());
        }
        if spans.iter().all(|span| span.size <= EPS) {
            return Err("a spline has no length".into());
        }
        let mut path = Self::new(spans, false).ok_or_else(unread)?;
        path.closed = near(path.at(low), path.at(high));
        if !path.closed && curve.get("periodic").and_then(Value::as_bool) == Some(true) {
            return Err("its periodic spline does not close".into());
        }
        Ok(path)
    }

    pub(super) fn line(a: P, b: P) -> Option<Self> {
        let span = Span::new(vec![[a.0, a.1, 1.], [b.0, b.1, 1.]], 0., 1.)?;
        Self::new(vec![span], false)
    }

    /// `center + cos t · x + sin t · y` from `a` to `b`, exactly, in spans of a quarter turn or
    /// less. Its parameters only count the spans.
    pub(super) fn conic(center: P, x: P, y: P, a: f64, b: f64, closed: bool) -> Option<Self> {
        let count = ((b - a) / FRAC_PI_2 - 1e-9).ceil().max(1.);
        if !count.is_finite() || count > 8. {
            return None;
        }
        let pole = |t: f64, weight: f64| {
            let (sin, cos) = t.sin_cos();
            [
                center.0 * weight + x.0 * cos + y.0 * sin,
                center.1 * weight + x.1 * cos + y.1 * sin,
                weight,
            ]
        };
        let spans = (0..count as usize)
            .map(|i| {
                let i = i as f64;
                let (from, to) = (a + (b - a) * i / count, a + (b - a) * (i + 1.) / count);
                // The tangents at both ends meet at the middle pole.
                let middle = pole((from + to) / 2., ((to - from) / 2.).cos());
                Span::new(vec![pole(from, 1.), middle, pole(to, 1.)], i, i + 1.)
            })
            .collect::<Option<_>>()?;
        Self::new(spans, closed)
    }

    pub(super) fn bounds(&self) -> (f64, f64) {
        (self.low, self.high)
    }
    pub(super) fn closed(&self) -> bool {
        self.closed
    }
    fn wrapped(&self, t: f64) -> f64 {
        if self.closed && !(self.low..=self.high).contains(&t) {
            self.low + (t - self.low).rem_euclid(self.high - self.low)
        } else {
            t
        }
    }
    /// The point and the derivative at a parameter.
    fn evaluate(&self, t: f64) -> Option<(P, P)> {
        let t = self.wrapped(t);
        let span = self
            .spans
            .iter()
            .find(|span| t <= span.to)
            .or(self.spans.last())?;
        let width = span.to - span.from;
        let t = (t - span.from) / width;
        let mut row = span.poles.clone();
        let degree = (row.len() - 1) as f64;
        while row.len() > 2 {
            row = blended(&row, t);
        }
        let [a, b] = row.as_slice() else {
            return None;
        };
        let [x, y, w] = blend(*a, *b, t);
        let ([ax, ay, aw], [bx, by, bw]) = (*a, *b);
        let rate = degree / width;
        let at = (x / w, y / w);
        let slope = (bw - aw) * rate;
        Some((
            at,
            (
                ((bx - ax) * rate - slope * at.0) / w,
                ((by - ay) * rate - slope * at.1) / w,
            ),
        ))
    }
    pub(super) fn at(&self, t: f64) -> P {
        self.evaluate(t).map_or((f64::NAN, f64::NAN), |(at, _)| at)
    }

    /// The parameter of a point on this curve. `None` when the point is not on it, or when the
    /// curve passes it more than once. The seam of a closed curve is its start.
    pub(super) fn parameter(&self, p: P) -> Option<f64> {
        self.parameter_within(p, EPS)
    }
    /// The parameter of the nearest point of this curve to one that may lie `reach` beside it.
    /// `None` when the curve passes the point more than once.
    pub(super) fn parameter_within(&self, p: P, reach: f64) -> Option<f64> {
        let mut budget = BUDGET;
        match self.passes(p, reach, &mut budget).ok()?.as_slice() {
            [once] => Some(*once),
            _ => None,
        }
    }

    /// One parameter for each time the curve passes within `reach` of a point.
    fn passes(&self, p: P, reach: f64, budget: &mut usize) -> Result<Vec<f64>, String> {
        let Some(point) = Span::new(vec![[p.0, p.1, 1.]], 0., 0.) else {
            return Ok(vec![]);
        };
        let mut spans: Vec<Span> = pairs(&self.spans, &[point], reach, budget)?
            .into_iter()
            .map(|(span, _)| span)
            .collect();
        spans.sort_by(|a, b| a.from.total_cmp(&b.from));
        // Between two spans of one pass the curve stays at the point.
        let stays = |from: f64, to: f64| apart(self.at((from + to) / 2.), p) <= CROSSING.max(reach);
        let mut runs: Vec<(f64, f64)> = Vec::new();
        for span in &spans {
            match runs.last_mut() {
                Some((_, to)) if span.from <= *to || stays(*to, span.from) => {
                    *to = to.max(span.to);
                }
                _ => runs.push((span.from, span.to)),
            }
        }
        if self.closed && runs.len() > 1 {
            let seam = runs.first().is_some_and(|run| run.0 == self.low)
                && runs.last().is_some_and(|run| run.1 == self.high);
            if seam {
                runs.pop();
            }
        }
        Ok(runs
            .into_iter()
            .filter_map(|run| self.foot(p, run, reach))
            .collect())
    }

    /// The nearest point of the curve around `run`, if `p` lies within `reach` of it. An end of
    /// the curve that close is taken before any other point.
    fn foot(&self, p: P, (from, to): (f64, f64), reach: f64) -> Option<f64> {
        if (from == self.low && within(self.at(self.low), p, reach))
            || (self.closed && to == self.high && within(self.at(self.high), p, reach))
        {
            return Some(self.low);
        }
        if to == self.high && within(self.at(self.high), p, reach) {
            return Some(self.high);
        }
        let mut t = (from + to) / 2.;
        for _ in 0..32 {
            let (at, along) = self.evaluate(t)?;
            let step = dot(sub(p, at), along) / dot(along, along);
            if !step.is_finite() {
                break;
            }
            let next = (t + step).clamp(self.low, self.high);
            if next == t {
                break;
            }
            t = next;
        }
        within(self.at(t), p, reach).then_some(t)
    }

    fn ends(&self) -> Vec<P> {
        if self.closed {
            vec![]
        } else {
            vec![self.at(self.low), self.at(self.high)]
        }
    }
}

/// The pairs of tiny spans that may lie within the sketch tolerance of each other.
fn contacts(a: &[Span], b: &[Span], budget: &mut usize) -> Result<Vec<(Span, Span)>, String> {
    pairs(a, b, EPS, budget)
}

/// The pairs of tiny spans that may lie within `reach` of each other.
fn pairs(
    a: &[Span],
    b: &[Span],
    reach: f64,
    budget: &mut usize,
) -> Result<Vec<(Span, Span)>, String> {
    let mut found = Vec::new();
    for first in a {
        for second in b {
            *budget = budget.checked_sub(1).ok_or(TOO_MUCH)?;
            if first.clear_of(second, reach) {
                continue;
            }
            let mut pending = vec![(first.clone(), second.clone(), 0)];
            while let Some((a, b, depth)) = pending.pop() {
                *budget = budget.checked_sub(1).ok_or(TOO_MUCH)?;
                if a.clear_of(&b, reach) {
                    continue;
                }
                if (a.size <= TINY && b.size <= TINY) || depth >= MAX_DEPTH {
                    found.push((a, b));
                    if found.len() > MAX_CONTACTS {
                        return Err(UNDECIDED.into());
                    }
                } else if a.size >= b.size {
                    for half in a.halves().ok_or(UNDECIDED)? {
                        pending.push((half, b.clone(), depth + 1));
                    }
                } else {
                    for half in b.halves().ok_or(UNDECIDED)? {
                        pending.push((a.clone(), half, depth + 1));
                    }
                }
            }
        }
    }
    Ok(found)
}

/// A point where two curves meet.
#[derive(Clone, Copy, Debug)]
pub(super) struct Met {
    pub(super) at: P,
    /// The curves cross here and again a little farther on, and in between they part by no more
    /// than the sketch tolerance: the middle of the one touch the two crossings can stand for.
    pub(super) touch: Option<P>,
}

/// The one crossing near two parameters. `None` inside when an open curve ends before it.
fn crossing(a: &Path, b: &Path, start: (f64, f64)) -> Result<Option<P>, String> {
    let (mut s, mut t) = start;
    let held = |path: &Path, t: f64| {
        if path.closed {
            path.wrapped(t)
        } else {
            t.clamp(path.low, path.high)
        }
    };
    let mut best = (f64::INFINITY, (f64::NAN, f64::NAN), false);
    for _ in 0..64 {
        let ((p, along), (q, other)) = (
            a.evaluate(s).ok_or(UNDECIDED)?,
            b.evaluate(t).ok_or(UNDECIDED)?,
        );
        let gap = sub(q, p);
        if length(gap) < best.0 {
            best = (length(gap), p, touch::settled(length(gap), along, other));
        }
        let turn = cross(along, other);
        let next = (
            held(a, s + cross(gap, other) / turn),
            held(b, t + cross(gap, along) / turn),
        );
        if !next.0.is_finite() || !next.1.is_finite() || next == (s, t) {
            break;
        }
        (s, t) = next;
    }
    if best.2 {
        return Ok(Some(best.1));
    }
    let stopped = |path: &Path, t: f64| !path.closed && (t == path.low || t == path.high);
    if stopped(a, s) || stopped(b, t) {
        return Ok(None);
    }
    Err(UNDECIDED.into())
}

/// The points where two bounded curves meet, each once. Curves that run along each other, and
/// a contact whose kind the curves do not prove, are refused.
pub(super) fn meet(a: &Path, b: &Path, budget: &mut usize) -> Result<Vec<Met>, String> {
    let mut left = contacts(&a.spans, &b.spans, budget)?;
    if left.is_empty() {
        return Ok(vec![]);
    }
    let mut ends = Vec::new();
    for (one, other) in [(a, b), (b, a)] {
        for end in one.ends() {
            if !other.passes(end, EPS, budget)?.is_empty() {
                ends.push(end);
            }
        }
    }
    let mut points: Vec<Met> = Vec::new();
    while let Some(first) = left.pop() {
        // One contact: the spans that follow each other from here.
        let mut group = vec![first];
        let mut next = 0;
        while let Some(at) = group.get(next).map(|(span, _)| span.start()) {
            let (mut more, rest): (Vec<_>, Vec<_>) = left
                .into_iter()
                .partition(|(span, _)| apart(span.start(), at) <= 4. * TINY);
            left = rest;
            group.append(&mut more);
            next += 1;
        }
        let (low, high) = group.iter().map(|(span, _)| span.start()).fold(
            (
                (f64::INFINITY, f64::INFINITY),
                (f64::NEG_INFINITY, f64::NEG_INFINITY),
            ),
            |(low, high), p| {
                (
                    (low.0.min(p.0), low.1.min(p.1)),
                    (high.0.max(p.0), high.1.max(p.1)),
                )
            },
        );
        let extent = apart(low, high);
        let mut found: Vec<Met> = ends
            .iter()
            .filter(|end| {
                group
                    .iter()
                    .any(|(span, _)| apart(span.start(), **end) <= 4. * TINY)
            })
            .map(|end| Met {
                at: *end,
                touch: None,
            })
            .collect();
        if found.is_empty() {
            // The curves pass from one side of each other to the other side, and only once.
            let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
            for (one, other) in &group {
                let (d, e) = (one.chord(), other.chord());
                let sine = cross(d, e) / (length(d) * length(e));
                if !sine.is_finite() {
                    return Err(UNDECIDED.into());
                }
                least = least.min(sine);
                most = most.max(sine);
            }
            let steep = least >= STEEP || most <= -STEEP;
            if extent > CROSSING || !steep {
                found = touch::decide(a, b, &group)?;
            } else {
                let (one, other) = group.first().ok_or(UNDECIDED)?;
                let start = ((one.from + one.to) / 2., (other.from + other.to) / 2.);
                let at = crossing(a, b, start)?;
                found.extend(at.map(|at| Met { at, touch: None }));
            }
        } else if extent > RUN_IN {
            return Err(UNDECIDED.into());
        }
        for p in found {
            if !points.iter().any(|q| near(q.at, p.at)) {
                points.push(p);
            }
        }
    }
    Ok(points)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::f64::consts::TAU;

    fn bezier(poles: &[P]) -> Path {
        let order = poles.len();
        Path::spline(&json!({"degree":order - 1,"periodic":false,
            "knots":(0..2 * order).map(|i| f64::from(u8::from(i >= order))).collect::<Vec<_>>(),
            "poles":{"kind":"polynomial","points":poles.iter()
                .map(|p| json!({"u":p.0,"v":p.1})).collect::<Vec<_>>()}}))
        .unwrap()
    }
    fn wave() -> Path {
        bezier(&[(0., 0.), (1., 3.), (2., -3.), (3., 0.)])
    }
    fn line(a: P, b: P) -> Path {
        Path::line(a, b).unwrap()
    }
    fn circle(center: P, radius: f64) -> Path {
        Path::conic(center, (radius, 0.), (0., radius), 0., TAU, true).unwrap()
    }
    fn hits(a: &Path, b: &Path) -> Vec<P> {
        let met = |a, b| -> Vec<P> {
            let met = meet(a, b, &mut { BUDGET }).unwrap();
            met.into_iter().map(|met| met.at).collect()
        };
        let (mut points, mut other) = (met(a, b), met(b, a));
        for points in [&mut points, &mut other] {
            points.sort_by(|p, q| p.0.total_cmp(&q.0));
        }
        assert_eq!(points.len(), other.len());
        for (p, q) in points.iter().zip(&other) {
            assert!(near(*p, *q));
            assert!(a.parameter(*p).is_some() && b.parameter(*p).is_some());
        }
        points
    }
    fn undecided(a: &Path, b: &Path) {
        for (a, b) in [(a, b), (b, a)] {
            assert_eq!(meet(a, b, &mut { BUDGET }).unwrap_err(), UNDECIDED);
        }
    }

    #[test]
    fn a_line_meets_a_cubic_once_twice_and_three_times() {
        assert!(hits(&wave(), &line((-1., 3.), (4., 3.))).is_empty());
        assert_eq!(hits(&wave(), &line((1.5, -2.), (1.6, 2.))).len(), 1);
        assert_eq!(hits(&wave(), &line((-1., 0.5), (1.4, 0.5))).len(), 2);
        let three = hits(&wave(), &line((-1., 0.1), (4., -0.1)));
        assert_eq!(three.len(), 3);
        assert!(near(three[1], (1.5, 0.)));
        // The line ends before the later crossings.
        assert_eq!(hits(&wave(), &line((-1., 0.1), (1., 0.02))).len(), 1);
    }

    #[test]
    fn circles_and_ellipses_meet_a_cubic() {
        let round = hits(&wave(), &circle((1.5, 0.), 1.));
        assert_eq!(round.len(), 2);
        assert!(round
            .iter()
            .all(|p| (apart(*p, (1.5, 0.)) - 1.).abs() < 1e-9));
        // Turned by 90 degrees, so that its long axis runs up.
        let oval = Path::conic((1.5, 0.), (0., 2.), (-0.5, 0.), 0., TAU, true).unwrap();
        for p in hits(&wave(), &oval) {
            assert!((((p.0 - 1.5) / 0.5).powi(2) + (p.1 / 2.).powi(2) - 1.).abs() < 1e-8);
        }
        assert_eq!(hits(&wave(), &oval).len(), 2);
        assert!(hits(&wave(), &circle((1.5, 0.), 9.)).is_empty());
    }

    #[test]
    fn a_touch_between_the_ends_is_one_point() {
        // The top of this parabola, v = 1 - (u - 1)², is at (1, 1).
        let hill = bezier(&[(0., 0.), (1., 2.), (2., 0.)]);
        let level = |v: f64| line((-1., v), (3., v));
        // From above, from the side, by a circle on either side, and by another spline.
        for other in [
            level(1.),
            line((3., 1.), (-1., 1.)),
            line((0., 0.25), (1., 1.25)),
            circle((1., 2.), 1.),
            circle((1., 0.8), 0.2),
            bezier(&[(0., 2.), (1., 0.), (2., 2.)]),
        ] {
            assert_eq!(hits(&hill, &other).len(), 1, "{other:?}");
        }
        assert!(near(hits(&hill, &level(1.))[0], (1., 1.)));
        assert!(near(
            hits(&hill, &line((0., 0.25), (1., 1.25)))[0],
            (0.5, 0.75)
        ));
        // Just above the hill, and just through its top.
        assert!(hits(&hill, &level(1. + 1e-5)).is_empty());
        for depth in [1e-5, 1e-6, 4e-8, 1e-9] {
            let points = hits(&hill, &level(1. - depth));
            assert_eq!(points.len(), 2, "{depth}");
            for (p, side) in points.iter().zip([-1., 1.]) {
                assert!((p.0 - 1. - side * f64::sqrt(depth)).abs() < 1e-7, "{depth}");
            }
        }
        // Only two crossings with no more than the tolerance between them can be one touch.
        let twins = |depth: f64| {
            let met = meet(&hill, &level(1. - depth), &mut { BUDGET }).unwrap();
            met.iter()
                .filter(|met| met.touch.is_some_and(|p| near(p, (1., 1.))))
                .count()
        };
        assert_eq!((twins(4e-8), twins(1e-6)), (2, 0));
    }

    #[test]
    fn a_touch_at_the_seam_of_a_closed_curve_is_one_point() {
        let round = circle((4., 1.), 1.);
        let points = hits(&round, &line((5., -4.), (5., 6.)));
        assert_eq!(points.len(), 1);
        assert!(near(points[0], (5., 1.)));
        // Both curves have their seam there: the circle inside the ellipse is tangent to it.
        let oval = Path::conic((0., 1.), (5., 0.), (0., 4.), 0., TAU, true).unwrap();
        let points = hits(&round, &oval);
        assert_eq!(points.len(), 1);
        assert!(near(points[0], (5., 1.)));
    }

    #[test]
    fn a_shallow_single_crossing_is_one_point() {
        // v = u² / 10000 meets v = u / 2000 at u = 0, at an angle of 0.0005, and at u = 5,
        // which is past its end.
        let slow = bezier(&[(-1., 1e-4), (0., -1e-4), (1., 1e-4)]);
        let points = hits(&slow, &line((-1., -5e-4), (1., 5e-4)));
        assert_eq!(points.len(), 1);
        assert!(near(points[0], (0., 0.)));
    }

    #[test]
    fn an_overlap_is_not_decided() {
        let hill = bezier(&[(0., 0.), (1., 2.), (2., 0.)]);
        undecided(&hill, &hill);
        // This circle bends as the top of the hill does: it stays on it for longer than any
        // touch, and neither curve bends more than the other.
        undecided(&hill, &circle((1., 0.5), 0.5));
        undecided(
            &bezier(&[(0., 0.), (1., 1.), (2., 2.)]),
            &line((1., 1.), (5., 5.)),
        );
    }

    #[test]
    fn two_splines_meet_where_they_cross() {
        let other = bezier(&[(1.5, -3.), (1.4, -1.), (1.6, 1.), (1.5, 3.)]);
        let points = hits(&wave(), &other);
        assert_eq!(points.len(), 1);
        assert!(near(points[0], (1.5, 0.)));
        assert!(hits(&wave(), &bezier(&[(5., 0.), (6., 1.), (7., 0.)])).is_empty());
    }

    #[test]
    fn an_end_on_the_other_curve_is_a_point_even_when_it_runs_in_smoothly() {
        let hill = bezier(&[(0., 0.), (1., 2.), (2., 0.)]);
        // The line ends at the top of the hill and is tangent to it there.
        assert_eq!(hits(&hill, &line((-1., 1.), (1., 1.))), [(1., 1.)]);
        // The hill starts in the middle of its own start tangent.
        assert_eq!(hits(&hill, &line((-1., -2.), (0.5, 1.))), [(0., 0.)]);
        // A line that ends just short of the curve does not meet it.
        assert!(hits(&hill, &line((1., 5.), (1., 1. + 1e-6))).is_empty());
    }

    #[test]
    fn a_closed_spline_meets_a_line_at_its_seam_once() {
        let ring = bezier(&[(0., 0.), (6., 4.), (-6., 4.), (0., 0.)]);
        assert!(ring.closed());
        assert_eq!(hits(&ring, &line((-3., 0.01), (3., 0.01))).len(), 2);
        assert_eq!(hits(&ring, &line((0., -1.), (0., 9.))).len(), 2);
        assert_eq!(ring.parameter((0., 0.)), Some(0.));
    }

    #[test]
    fn knots_and_weights_keep_the_curve() {
        // A quarter circle of radius 2 as a weighted spline with an extra knot.
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let mut knots = vec![0., 0., 0., 4., 4., 4.];
        let mut poles = vec![[2., 0., 1.], [2. * half, 2. * half, half], [0., 2., 1.]];
        insert_spline_knot(2, &mut knots, &mut poles, 1.).unwrap();
        let points: Vec<Value> = poles
            .iter()
            .map(|[x, y, w]| json!({"point":{"u":x / w,"v":y / w},"weight":w}))
            .collect();
        let mut row = json!({"degree":2,"periodic":false,"knots":knots,
            "poles":{"kind":"rational","points":points}});
        let quarter = Path::spline(&row).unwrap();
        assert_eq!(quarter.bounds(), (0., 4.));
        for i in 0..=40 {
            let t = f64::from(i) / 10.;
            let p = quarter.at(t);
            assert!((length(p) - 2.).abs() < 1e-12);
            assert!((quarter.parameter(p).unwrap() - t).abs() < 1e-6);
        }
        assert_eq!(quarter.parameter((1., 1.)), None);
        let points = hits(&quarter, &line((0., 0.), (3., 3.)));
        assert!(near(points[0], (2. * half, 2. * half)));
        row["poles"]["points"][1]["weight"] = json!(-1.);
        assert!(Path::spline(&row).unwrap_err().contains("negative weights"));
        row["knots"] = json!([0., 1.]);
        assert!(Path::spline(&row).is_err());
    }

    #[test]
    fn a_point_beside_the_curve_has_a_parameter_only_within_the_reach() {
        let hill = bezier(&[(0., 0.), (1., 2.), (2., 0.)]);
        // Straight above and below the top, the top is the nearest point.
        for v in [1. + 5e-5, 1. - 5e-5] {
            assert!((hill.parameter_within((1., v), 1e-4).unwrap() - 0.5).abs() < 1e-9);
            assert_eq!(hill.parameter_within((1., v), 1e-5), None);
            assert_eq!(hill.parameter((1., v)), None);
        }
        // An end that close is that end.
        assert_eq!(hill.parameter_within((-5e-5, 0.), 1e-4), Some(0.));
    }

    #[test]
    fn the_work_is_bounded() {
        let mut budget = 40;
        assert_eq!(
            meet(&wave(), &line((-1., 0.1), (4., -0.1)), &mut budget).unwrap_err(),
            TOO_MUCH
        );
        assert!(Path::line((0., 0.), (1e9, 0.)).is_none());
    }

    #[test]
    fn a_spline_turns_around_the_points_inside_it() {
        let drop = bezier(&[(0., 0.), (6., 4.), (-6., 4.), (0., 0.)]);
        assert!(drop.simple(&mut { BUDGET }));
        assert!((drop.turn((0., 1.5)).abs() - TAU).abs() < 1e-9);
        for outside in [(0., -1.), (5., 1.), (0., 3.5)] {
            assert!(drop.turn(outside).abs() < 1e-9);
        }
        assert!(drop.turn(drop.at(0.3)).is_nan());
        // u = 18 t (1 - t)(1 - 2t) and v = 12 t (1 - t): twice the area is 432 ∫ t²(1 - t)² dt.
        let (twice, doubt) = drop.sweep((3., -7.));
        assert!((twice.abs() - 14.4).abs() <= doubt && doubt < 1e-2);
    }

    #[test]
    fn a_spline_that_crosses_itself_is_not_simple() {
        let simple = |poles: &[P]| bezier(poles).simple(&mut { BUDGET });
        assert!(simple(&[(0., 0.), (1., 3.), (2., -3.), (3., 0.)]));
        assert!(!simple(&[(0., 0.), (5., 4.), (-4., 4.), (1., 0.)]));
        assert!(!simple(&[(0., 0.), (4., 0.), (1., 0.)]));
    }

    #[test]
    fn a_part_of_a_spline_keeps_its_parameters() {
        let wave = wave();
        let part = wave.part(0.2, 0.7).unwrap();
        assert_eq!(part.bounds(), (0.2, 0.7));
        for t in [0.2, 0.45, 0.7] {
            assert!(near(part.at(t), wave.at(t)));
        }
        assert!(wave.part(0.7, 0.2).is_none() && wave.part(0.5, 1.5).is_none());
    }

    #[test]
    fn a_spline_drawn_backwards_is_the_same_course() {
        let poles = [(0., 0.), (1., 3.), (2., -3.), (3., 0.5)];
        let mut back = poles;
        back.reverse();
        let one = bezier(&poles);
        assert_eq!(one.same_course(&bezier(&poles)), Some(false));
        assert_eq!(one.same_course(&bezier(&back)), Some(true));
        back[1].1 += 1e-3;
        assert_eq!(one.same_course(&bezier(&back)), None);
    }
}
