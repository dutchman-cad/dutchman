//! What a loop needs to know of a spline that is part of it: its used part, its bounds, how it
//! turns around a point, the area it sweeps, and that it does not meet itself. All of it comes
//! from the poles, which hold the curve, and never from sampled points alone.
use super::{contacts, cross, dot, length, near, sub, Path, Span, P};

/// The most halvings of one span, and the most spans looked at for one question.
const MAX_HALVINGS: usize = 40;
const MAX_SPANS: usize = 1 << 14;
/// A span is flat when its poles lie this close to its chord, as a share of the whole curve.
const FLAT: f64 = 1e-6;
/// The least cosine between the poles' steps and the chord of a span that runs one way.
const ONE_WAY: f64 = 0.8;

fn unit(v: P) -> Option<P> {
    let size = length(v);
    (size > 0. && size.is_finite()).then_some((v.0 / size, v.1 / size))
}

/// The steps from pole to pole, without those of no length.
fn steps(span: &Span) -> impl Iterator<Item = P> + '_ {
    span.hull
        .iter()
        .zip(span.hull.iter().skip(1))
        .map(|(a, b)| sub(*b, *a))
        .filter(|step| length(*step) > 0.)
}

/// Whether every step runs along `way`. The derivative of a curve with positive weights is a
/// positive blend of the steps between its poles, so such a curve never comes back.
fn runs(span: &Span, way: P, least: f64) -> bool {
    steps(span).all(|step| dot(step, way) > least * length(step))
}

impl Path {
    /// The part between two parameters, with the same parameters.
    pub(in super::super) fn part(&self, from: f64, to: f64) -> Option<Self> {
        if (from, to) == (self.low, self.high) {
            return Some(self.clone());
        }
        if !(self.low <= from && from < to && to <= self.high) {
            return None;
        }
        let mut spans = Vec::new();
        for span in &self.spans {
            if span.to <= from || span.from >= to {
                continue;
            }
            let mut span = span.clone();
            if span.from < from {
                let [_, right] = span.split((from - span.from) / (span.to - span.from), from)?;
                span = right;
            }
            if span.to > to {
                let [left, _] = span.split((to - span.from) / (span.to - span.from), to)?;
                span = left;
            }
            spans.push(span);
        }
        Self::new(spans, false)
    }

    /// The box around the poles.
    pub(in super::super) fn reach(&self) -> (P, P) {
        self.spans.iter().flat_map(|span| &span.hull).fold(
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
        )
    }

    /// The signed angle the curve turns through as seen from `p`. Not a number when `p` is on
    /// the curve or too close to it to tell.
    pub(in super::super) fn turn(&self, p: P) -> f64 {
        let mut pending: Vec<(Span, usize)> =
            self.spans.iter().map(|span| (span.clone(), 0)).collect();
        let (mut angle, mut looked) = (0., 0);
        while let Some((span, depth)) = pending.pop() {
            looked += 1;
            if looked > MAX_SPANS {
                return f64::NAN;
            }
            let seen: Vec<P> = span.hull.iter().map(|q| sub(*q, p)).collect();
            let middle = seen
                .iter()
                .fold((0., 0.), |sum, d| (sum.0 + d.0, sum.1 + d.1));
            // A curve whose poles all lie on one side of a line through the point stays on that
            // side, so it turns exactly as its chord does.
            if seen.iter().all(|d| dot(*d, middle) > 0.) {
                if let (Some(a), Some(b)) = (seen.first(), seen.last()) {
                    angle += cross(*a, *b).atan2(dot(*a, *b));
                }
                continue;
            }
            let Some(halves) = (depth < MAX_HALVINGS).then(|| span.halves()).flatten() else {
                return f64::NAN;
            };
            pending.extend(halves.map(|half| (half, depth + 1)));
        }
        angle
    }

    /// Twice the signed area between the curve and `origin`, and a bound of its error.
    pub(in super::super) fn sweep(&self, origin: P) -> (f64, f64) {
        let (low, high) = self.reach();
        let flat = FLAT * length(sub(high, low));
        let mut pending: Vec<Span> = self.spans.clone();
        let (mut area, mut doubt, mut looked) = (0., 0., 0);
        while let Some(span) = pending.pop() {
            looked += 1;
            let start = span.start();
            let end = span.hull.last().copied().unwrap_or(start);
            let off = match unit(span.chord()) {
                Some(way) => span
                    .hull
                    .iter()
                    .map(|q| cross(way, sub(*q, start)).abs())
                    .fold(0., f64::max),
                None => span.size,
            };
            if off > flat && looked < MAX_SPANS {
                if let Some(halves) = span.halves() {
                    pending.extend(halves);
                    continue;
                }
            }
            area += cross(sub(start, origin), sub(end, origin));
            // The curve and its chord both lie in a strip this long and this wide.
            doubt += 2. * (2. * span.size) * (2. * off);
        }
        (area, doubt)
    }

    /// Whether the curve is proved never to meet itself, except where it closes.
    pub(in super::super) fn simple(&self, budget: &mut usize) -> bool {
        let mut pending: Vec<(Span, usize)> = self
            .spans
            .iter()
            .rev()
            .map(|span| (span.clone(), 0))
            .collect();
        let mut spans: Vec<Span> = Vec::new();
        while let Some((span, depth)) = pending.pop() {
            // The last part of a closed curve follows the first one, so they need others between.
            let split = self.spans.len() < 4 && depth < 2;
            let one_way = unit(span.chord()).is_some_and(|way| runs(&span, way, ONE_WAY));
            if one_way && !split {
                spans.push(span);
                continue;
            }
            if depth >= MAX_HALVINGS || pending.len() + spans.len() > MAX_SPANS {
                return false;
            }
            let Some([left, right]) = span.halves() else {
                return false;
            };
            pending.push((right, depth + 1));
            pending.push((left, depth + 1));
        }
        for (i, a) in spans.iter().enumerate() {
            for (j, b) in spans.iter().enumerate().skip(i + 1) {
                let follows = if j == i + 1 {
                    Some((a, b))
                } else if self.closed && i == 0 && j + 1 == spans.len() {
                    Some((b, a))
                } else {
                    None
                };
                let parted = match follows {
                    Some((first, second)) => {
                        // Two parts that both run along one direction meet only in between.
                        let ways = unit(first.chord()).zip(unit(second.chord()));
                        ways.and_then(|(x, y)| unit((x.0 + y.0, x.1 + y.1)))
                            .is_some_and(|way| runs(first, way, 0.) && runs(second, way, 0.))
                    }
                    None => {
                        let (a, b) = (std::slice::from_ref(a), std::slice::from_ref(b));
                        contacts(a, b, budget).is_ok_and(|found| found.is_empty())
                    }
                };
                if !parted {
                    return false;
                }
            }
        }
        true
    }

    /// Whether `other` is the same curve with the same parameters up to scale, and then whether
    /// it runs the other way. Curves whose poles agree this closely agree everywhere.
    pub(in super::super) fn same_course(&self, other: &Self) -> Option<bool> {
        if self.spans.len() != other.spans.len() {
            return None;
        }
        let (width, breadth) = (self.high - self.low, other.high - other.low);
        [false, true].into_iter().find(|back| {
            let turned: Vec<&Span> = if *back {
                other.spans.iter().rev().collect()
            } else {
                other.spans.iter().collect()
            };
            self.spans.iter().zip(turned).all(|(a, b)| {
                let mut poles: Vec<(P, f64)> = b
                    .hull
                    .iter()
                    .zip(&b.poles)
                    .map(|(p, [_, _, w])| (*p, *w))
                    .collect();
                if *back {
                    poles.reverse();
                }
                let ends = if *back {
                    (other.high - b.to, other.high - b.from)
                } else {
                    (b.from - other.low, b.to - other.low)
                };
                let same = |x: f64, y: f64| (x / width - y / breadth).abs() <= 1e-9;
                let scale = a
                    .poles
                    .first()
                    .zip(poles.first())
                    .map_or(f64::NAN, |([_, _, w], (_, v))| w / v);
                a.hull.len() == poles.len()
                    && same(a.from - self.low, ends.0)
                    && same(a.to - self.low, ends.1)
                    && a.hull
                        .iter()
                        .zip(&a.poles)
                        .zip(&poles)
                        .all(|((p, [_, _, w]), (q, v))| {
                            near(*p, *q) && (w / v / scale - 1.).abs() <= 1e-12
                        })
            })
        })
    }
}
