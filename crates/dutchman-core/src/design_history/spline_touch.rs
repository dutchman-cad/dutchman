//! What one long or shallow contact of two curves is: a touch, one crossing, or two.
//!
//! Around the contact both curves are graphs over their common direction. The poles of their
//! derivatives bound how each of them bends there. When one bends more than the other all along,
//! their difference has exactly one lowest place, and its height there decides: apart, touching,
//! or crossing once on each side. Without that bound nothing is decided.
use super::super::TOUCH;
use super::{blended, cross, dot, length, Met, Path, Span, EPS, P, UNDECIDED};
use std::borrow::Cow;

/// The least difference of two curvatures that is not taken for rounding, in 1/mm.
const BENT: f64 = 1e-6;
/// The most the slope may change where two spans of one curve join.
const SMOOTH: f64 = 1e-9;
const HALVINGS: usize = 80;

fn choose(n: usize, k: usize) -> f64 {
    (0..k).fold(1., |all, i| all * (n - i) as f64 / (i + 1) as f64)
}

/// The product of two polynomials given by their Bernstein coefficients.
fn product(a: &[f64], b: &[f64]) -> Vec<f64> {
    let (m, n) = (a.len().saturating_sub(1), b.len().saturating_sub(1));
    let mut out = vec![0.; m + n + 1];
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            if let Some(sum) = out.get_mut(i + j) {
                *sum += choose(m, i) * choose(n, j) / choose(m + n, i + j) * x * y;
            }
        }
    }
    out
}

fn derivative(a: &[f64]) -> Vec<f64> {
    let degree = a.len().saturating_sub(1) as f64;
    if a.len() < 2 {
        return vec![0.];
    }
    a.iter()
        .zip(a.iter().skip(1))
        .map(|(a, b)| (b - a) * degree)
        .collect()
}

/// `a' b - a b'`.
fn wronskian(a: &[f64], b: &[f64]) -> Vec<f64> {
    product(&derivative(a), b)
        .iter()
        .zip(product(a, &derivative(b)))
        .map(|(x, y)| x - y)
        .collect()
}

/// Bounds of a polynomial between 0 and 1: its Bernstein coefficients hold it.
fn reach(a: &[f64]) -> (f64, f64) {
    a.iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), v| {
            (low.min(*v), high.max(*v))
        })
}

fn value(a: &[f64], t: f64) -> f64 {
    let mut row = a.to_vec();
    while row.len() > 1 {
        row = row
            .iter()
            .zip(row.iter().skip(1))
            .map(|(a, b)| (1. - t) * a + t * b)
            .collect();
    }
    row.first().copied().unwrap_or(f64::NAN)
}

/// The Bernstein coefficients of the same polynomial between two parameters.
fn between(a: &[f64], from: f64, to: f64) -> Vec<f64> {
    let halves = |a: &[f64], t: f64| {
        let mut row = a.to_vec();
        let (mut left, mut right) = (Vec::new(), Vec::new());
        while let (Some(first), Some(last)) = (row.first().copied(), row.last().copied()) {
            left.push(first);
            right.push(last);
            row = row
                .iter()
                .zip(row.iter().skip(1))
                .map(|(a, b)| (1. - t) * a + t * b)
                .collect();
        }
        right.reverse();
        (left, right)
    };
    let (_, right) = halves(a, from);
    let (left, _) = halves(&right, (to - from) / (1. - from));
    left
}

/// A place on a graph and the slope there.
#[derive(Clone, Copy)]
struct Place {
    y: f64,
    slope: f64,
}

/// Part of one span as a graph from left to right.
struct Rise {
    /// The whole span, and the part of it, as shares of its parameters.
    poles: Vec<[f64; 3]>,
    part: (f64, f64),
    /// The numerator and the denominator of the slope.
    slope: (Vec<f64>, Vec<f64>),
}
impl Rise {
    fn place(&self, t: f64) -> Option<P> {
        let mut row = self.poles.clone();
        while row.len() > 1 {
            row = blended(&row, t);
        }
        let [x, y, w] = *row.first()?;
        Some((x / w, y / w))
    }
}

/// Part of a curve as a graph over the common direction.
struct Graph {
    rises: Vec<Rise>,
    /// Bounds of the second derivative all along.
    bend: (f64, f64),
}

/// A frame with its first axis along `along`, a unit vector.
#[derive(Clone, Copy)]
struct Frame {
    origin: P,
    along: P,
}
impl Frame {
    fn poles(self, span: &Span) -> Vec<[f64; 3]> {
        span.poles
            .iter()
            .map(|[x, y, w]| {
                let d = (x - self.origin.0 * w, y - self.origin.1 * w);
                [dot(d, self.along), cross(self.along, d), *w]
            })
            .collect()
    }
    fn world(self, x: f64, y: f64) -> P {
        (
            self.origin.0 + self.along.0 * x - self.along.1 * y,
            self.origin.1 + self.along.1 * x + self.along.0 * y,
        )
    }
}

impl Graph {
    fn new(path: &Path, (from, to): (f64, f64), frame: Frame) -> Option<Self> {
        let (_, way) = path.evaluate((from + to) / 2.)?;
        let back = dot(way, frame.along) < 0.;
        let mut spans: Vec<&Span> = path
            .spans
            .iter()
            .filter(|span| span.to > from && span.from < to)
            .collect();
        if back {
            spans.reverse();
        }
        let mut rises: Vec<Rise> = Vec::new();
        let mut bend = (f64::INFINITY, f64::NEG_INFINITY);
        for span in spans {
            let mut poles = frame.poles(span);
            let share = |at: f64| ((at - span.from) / (span.to - span.from)).clamp(0., 1.);
            let mut part = (share(from), share(to));
            if back {
                poles.reverse();
                part = (1. - part.1, 1. - part.0);
            }
            let axis = |i: usize| -> Vec<f64> {
                poles
                    .iter()
                    .filter_map(|pole| pole.get(i).copied())
                    .collect()
            };
            let (x, y, w) = (axis(0), axis(1), axis(2));
            // x' and y' times w², which is positive. The products are formed on the whole span,
            // where rounding is small beside them, and only then cut to the part.
            let (run, climb) = (wronskian(&x, &w), wronskian(&y, &w));
            let within = |a: &[f64]| reach(&between(a, part.0, part.1));
            let turn = within(&wronskian(&climb, &run));
            let (weight, pace) = (within(&w), within(&run));
            if !(weight.0 > 0. && pace.0 > 0.) {
                return None;
            }
            let least = weight.0.powi(2) / pace.1.powi(3);
            let most = weight.1.powi(2) / pace.0.powi(3);
            let low = turn.0 * if turn.0 < 0. { most } else { least };
            let high = turn.1 * if turn.1 < 0. { least } else { most };
            if !low.is_finite() || !high.is_finite() {
                return None;
            }
            bend = (bend.0.min(low), bend.1.max(high));
            if let Some(before) = rises.last() {
                let starts = climb.first()? / run.first()?;
                let ended = before.slope.0.last()? / before.slope.1.last()?;
                let step = (starts - ended).abs();
                if step.is_nan() || step > SMOOTH {
                    return None;
                }
            }
            rises.push(Rise {
                poles,
                part,
                slope: (climb, run),
            });
        }
        (!rises.is_empty()).then_some(Self { rises, bend })
    }

    fn domain(&self) -> Option<(f64, f64)> {
        let (first, last) = (self.rises.first()?, self.rises.last()?);
        Some((first.place(first.part.0)?.0, last.place(last.part.1)?.0))
    }

    fn at(&self, x: f64) -> Option<Place> {
        let mut rise = self.rises.last()?;
        for one in &self.rises {
            if x <= one.place(one.part.1)?.0 {
                rise = one;
                break;
            }
        }
        let (mut low, mut high) = rise.part;
        for _ in 0..HALVINGS {
            let middle = (low + high) / 2.;
            if rise.place(middle)?.0 < x {
                low = middle;
            } else {
                high = middle;
            }
        }
        let t = (low + high) / 2.;
        Some(Place {
            y: rise.place(t)?.1,
            slope: value(&rise.slope.0, t) / value(&rise.slope.1, t),
        })
    }
}

/// Where a function that is negative at `low` and not negative at `high` changes its sign.
fn change(mut low: f64, mut high: f64, f: impl Fn(f64) -> Option<f64>) -> Option<f64> {
    for _ in 0..HALVINGS {
        let middle = (low + high) / 2.;
        if f(middle)? < 0. {
            low = middle;
        } else {
            high = middle;
        }
    }
    Some((low + high) / 2.)
}

/// The curve and the parameters its part of a contact covers. A contact across the seam of a
/// closed curve lies at both ends of its parameters; that curve is then read from its middle,
/// so that the contact is in one piece.
fn opened<'a>(path: &'a Path, spans: &[(f64, f64)]) -> Option<(Cow<'a, Path>, (f64, f64))> {
    let covered = |spans: &[(f64, f64)]| {
        spans.iter().fold(
            (f64::INFINITY, f64::NEG_INFINITY),
            |(low, high), (from, to)| (low.min(*from), high.max(*to)),
        )
    };
    let range = covered(spans);
    if !path.closed || range != (path.low, path.high) {
        return Some((Cow::Borrowed(path), range));
    }
    let (middle, turn) = ((path.low + path.high) / 2., path.high - path.low);
    let mut parts = path.part(middle, path.high)?.spans;
    parts.extend(
        path.part(path.low, middle)?
            .spans
            .into_iter()
            .map(|span| Span {
                from: span.from + turn,
                to: span.to + turn,
                ..span
            }),
    );
    let moved: Vec<(f64, f64)> = spans
        .iter()
        .map(|(from, to)| {
            if *from < middle {
                (from + turn, to + turn)
            } else {
                (*from, *to)
            }
        })
        .collect();
    Some((Cow::Owned(Path::new(parts, false)?), covered(&moved)))
}

/// Decide one contact away from the ends of both curves, given as the pairs of tiny spans that
/// make it.
pub(super) fn decide(a: &Path, b: &Path, group: &[(Span, Span)]) -> Result<Vec<Met>, String> {
    decided(a, b, group).ok_or_else(|| UNDECIDED.into())
}

fn decided(a: &Path, b: &Path, group: &[(Span, Span)]) -> Option<Vec<Met>> {
    let part = |which: fn(&(Span, Span)) -> &Span| -> Vec<(f64, f64)> {
        let spans = group.iter().map(which);
        spans.map(|span| (span.from, span.to)).collect()
    };
    let (a, on_a) = opened(a, &part(|pair| &pair.0))?;
    let (b, on_b) = opened(b, &part(|pair| &pair.1))?;
    let (a, b): (&Path, &Path) = (&a, &b);
    let (origin, way) = a.evaluate((on_a.0 + on_a.1) / 2.)?;
    let size = length(way);
    let frame = Frame {
        origin,
        along: (way.0 / size, way.1 / size),
    };
    if !size.is_finite() || size <= 0. {
        return None;
    }
    let (one, two) = (Graph::new(a, on_a, frame)?, Graph::new(b, on_b, frame)?);
    // The sign that makes the difference of the two graphs bend upward all along.
    let sign = if one.bend.0 - two.bend.1 >= BENT {
        1.
    } else if one.bend.1 - two.bend.0 <= -BENT {
        -1.
    } else {
        return None;
    };
    let (first, second) = (one.domain()?, two.domain()?);
    let (low, high) = (first.0.max(second.0), first.1.min(second.1));
    if low.is_nan() || high.is_nan() || low >= high {
        return None;
    }
    let gap = |x: f64| Some(sign * (one.at(x)?.y - two.at(x)?.y));
    let slope = |x: f64| Some(sign * (one.at(x)?.slope - two.at(x)?.slope));
    let point = |x: f64| Some(frame.world(x, (one.at(x)?.y + two.at(x)?.y) / 2.));
    let single = |at: P| vec![Met { at, touch: None }];
    if slope(low)? >= 0. || slope(high)? <= 0. {
        // The difference only rises or only falls here, so it is zero at most once.
        let x = match (gap(low)? < 0., gap(high)? < 0.) {
            (true, false) => change(low, high, gap)?,
            (false, true) => change(low, high, |x| Some(-gap(x)?))?,
            _ => return None,
        };
        return Some(single(point(x)?));
    }
    let lowest = change(low, high, slope)?;
    let depth = gap(lowest)?;
    if depth > EPS {
        return Some(vec![]);
    }
    if depth >= -TOUCH {
        return Some(single(point(lowest)?));
    }
    if gap(low)? <= 0. || gap(high)? <= 0. {
        return None;
    }
    // Between the two crossings the curves never part by more than `depth`.
    let touch = if depth >= -EPS {
        Some(point(lowest)?)
    } else {
        None
    };
    let left = change(low, lowest, |x| Some(-gap(x)?))?;
    let right = change(lowest, high, gap)?;
    [left, right]
        .into_iter()
        .map(|x| {
            Some(Met {
                at: point(x)?,
                touch,
            })
        })
        .collect()
}

/// The error of a point where two curves cross: how far they are apart there, over the sine of
/// the angle between them.
pub(super) fn settled(gap: f64, along: P, other: P) -> bool {
    let sine = cross(along, other).abs() / (length(along) * length(other));
    gap <= EPS / 100. && gap <= EPS / 2. * sine
}
