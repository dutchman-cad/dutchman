//! Proofs about the splines of an open profile, from the convex hulls of control points.
//!
//! A curve lies inside the hull of its piece. Two hulls that are apart prove that the curves
//! do not cross; a hull that is too coarse is split a bounded number of times. Whatever stays
//! unclear is not proven.

use super::{add, cross, dot, mul, near, sub, EPS, P};

/// The most times one piece is halved.
const DEPTH: usize = 24;

/// The most pairs of pieces one profile is allowed to compare.
pub(super) const WORK: usize = 200_000;

/// A part of a curve with a convex hull that holds it.
#[derive(Clone)]
pub(super) enum Piece {
    Bezier(Vec<P>),
    /// At most an eighth of a turn.
    Arc {
        center: P,
        radius: f64,
        start: f64,
        end: f64,
    },
}

impl Piece {
    pub(super) fn arc(center: P, radius: f64, start: f64, end: f64) -> Vec<Self> {
        let sweep = end - start;
        let count: u32 = (1..8)
            .find(|n| sweep.abs() <= f64::from(*n) * std::f64::consts::FRAC_PI_4)
            .unwrap_or(8);
        let step = sweep / f64::from(count);
        (0..count)
            .map(|i| Self::Arc {
                center,
                radius,
                start: start + step * f64::from(i),
                end: start + step * f64::from(i + 1),
            })
            .collect()
    }
    fn hull(&self) -> Vec<P> {
        match self {
            Self::Bezier(poles) => poles.clone(),
            &Self::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let at = |angle: f64, r: f64| add(center, mul([angle.cos(), angle.sin()], r));
                let apex = at((start + end) * 0.5, radius / ((end - start) * 0.5).cos());
                vec![at(start, radius), apex, at(end, radius)]
            }
        }
    }
    fn halves(&self) -> (Self, Self) {
        match self {
            Self::Bezier(poles) => {
                // De Casteljau at the middle.
                let mut row = poles.clone();
                let mut first = Vec::with_capacity(poles.len());
                let mut second = Vec::with_capacity(poles.len());
                while let (Some(a), Some(b)) = (row.first(), row.last()) {
                    first.push(*a);
                    second.push(*b);
                    row = row
                        .iter()
                        .zip(row.iter().skip(1))
                        .map(|(a, b)| mul(add(*a, *b), 0.5))
                        .collect();
                }
                second.reverse();
                (Self::Bezier(first), Self::Bezier(second))
            }
            &Self::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let middle = (start + end) * 0.5;
                let part = |start, end| Self::Arc {
                    center,
                    radius,
                    start,
                    end,
                };
                (part(start, middle), part(middle, end))
            }
        }
    }
    /// The diagonal of the hull's box.
    fn extent(&self) -> f64 {
        let hull = self.hull();
        let span = |axis: fn(&P) -> f64| {
            let low = hull.iter().map(axis).fold(f64::INFINITY, f64::min);
            let high = hull.iter().map(axis).fold(f64::NEG_INFINITY, f64::max);
            high - low
        };
        span(|p| p[0]).hypot(span(|p| p[1]))
    }
}

/// Whether all `vectors` point into one open half plane.
fn one_side(vectors: &[P]) -> bool {
    let mut angles: Vec<f64> = vectors.iter().map(|[x, y]| y.atan2(*x)).collect();
    angles.sort_by(f64::total_cmp);
    let (Some(first), Some(last)) = (angles.first(), angles.last()) else {
        return false;
    };
    let wrap = first + std::f64::consts::TAU - last;
    angles
        .windows(2)
        .filter_map(|w| Some(w.get(1)? - w.first()?))
        .fold(wrap, f64::max)
        > std::f64::consts::PI + 1e-9
}

/// Whether two convex hulls are farther apart than the coincidence distance.
fn separated(a: &[P], b: &[P]) -> bool {
    let range = |hull: &[P], axis: P| {
        hull.iter()
            .map(|p| dot(*p, axis))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), v| {
                (low.min(v), high.max(v))
            })
    };
    [a, b].iter().any(|hull| {
        hull.iter().enumerate().any(|(i, p)| {
            hull.iter().skip(i + 1).any(|q| {
                let [x, y] = sub(*q, *p);
                let length = x.hypot(y);
                length > EPS
                    && [[x / length, y / length], [-y / length, x / length]]
                        .into_iter()
                        .any(|axis| {
                            let (low_a, high_a) = range(a, axis);
                            let (low_b, high_b) = range(b, axis);
                            high_a + EPS < low_b || high_b + EPS < low_a
                        })
            })
        })
    })
}

/// Whether two hulls that both end at `joint` have no other point in common.
fn meet_only_at(a: &[P], b: &[P], joint: P) -> bool {
    let ends = |hull: &[P]| {
        hull.first().is_some_and(|p| near(*p, joint))
            || hull.last().is_some_and(|p| near(*p, joint))
    };
    if !ends(a) || !ends(b) {
        return false;
    }
    let from_a = a.iter().filter(|p| !near(**p, joint));
    let from_b = b.iter().filter(|p| !near(**p, joint));
    let vectors: Vec<P> = from_a
        .map(|p| sub(*p, joint))
        .chain(from_b.map(|p| sub(joint, *p)))
        .collect();
    one_side(&vectors)
}

fn apart_pair(a: &Piece, b: &Piece, joint: Option<P>, depth: usize, work: &mut usize) -> bool {
    let Some(left) = work.checked_sub(1) else {
        return false;
    };
    *work = left;
    let (hull_a, hull_b) = (a.hull(), b.hull());
    if separated(&hull_a, &hull_b) || joint.is_some_and(|j| meet_only_at(&hull_a, &hull_b, j)) {
        return true;
    }
    if depth >= 2 * DEPTH {
        return false;
    }
    if a.extent() >= b.extent() {
        let (first, second) = a.halves();
        apart_pair(&first, b, joint, depth + 1, work)
            && apart_pair(&second, b, joint, depth + 1, work)
    } else {
        let (first, second) = b.halves();
        apart_pair(a, &first, joint, depth + 1, work)
            && apart_pair(a, &second, joint, depth + 1, work)
    }
}

/// Whether two curves are proven to have no common point but `joint`.
pub(super) fn apart(a: &[Piece], b: &[Piece], joint: Option<P>, work: &mut usize) -> bool {
    a.iter()
        .all(|a| b.iter().all(|b| apart_pair(a, b, joint, 0, work)))
}

/// A piece whose control legs all point into one half plane advances along one direction, so it
/// cannot cross itself.
fn simple_piece(piece: &Piece, depth: usize, work: &mut usize) -> bool {
    let Piece::Bezier(poles) = piece else {
        return true;
    };
    let legs: Vec<P> = poles
        .iter()
        .zip(poles.iter().skip(1))
        .map(|(a, b)| sub(*b, *a))
        .filter(|[x, y]| *x != 0.0 || *y != 0.0)
        .collect();
    if one_side(&legs) {
        return true;
    }
    if depth >= DEPTH || *work == 0 {
        return false;
    }
    *work -= 1;
    let (first, second) = piece.halves();
    let joint = first.hull().last().copied();
    simple_piece(&first, depth + 1, work)
        && simple_piece(&second, depth + 1, work)
        && apart_pair(&first, &second, joint, 0, work)
}

/// Whether a curve is proven not to cross or touch itself.
pub(super) fn simple(pieces: &[Piece], work: &mut usize) -> bool {
    pieces.iter().enumerate().all(|(i, a)| {
        simple_piece(a, 0, work)
            && pieces.iter().enumerate().skip(i + 1).all(|(j, b)| {
                let joint = if j == i + 1 {
                    b.hull().first().copied()
                } else {
                    None
                };
                apart_pair(a, b, joint, 0, work)
            })
    })
}

/// Whether a curve is proven to lie strictly inside the rectangle with these `corners`.
pub(super) fn inside(pieces: &[Piece], corners: &[P; 4], work: &mut usize) -> bool {
    let within = |p: P| {
        corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .take(4)
            .all(|(a, b)| {
                let edge = sub(*b, *a);
                cross(edge, sub(p, *a)) > EPS * dot(edge, edge).sqrt()
            })
    };
    let mut pending: Vec<(Piece, usize)> = pieces.iter().map(|p| (p.clone(), 0)).collect();
    while let Some((piece, depth)) = pending.pop() {
        let hull = piece.hull();
        if hull.iter().all(|p| within(*p)) {
            continue;
        }
        let ends_within = [hull.first(), hull.last()]
            .into_iter()
            .all(|p| p.is_some_and(|p| within(*p)));
        if !ends_within || depth >= DEPTH || *work == 0 {
            return false;
        }
        *work -= 1;
        let (first, second) = piece.halves();
        pending.extend([(first, depth + 1), (second, depth + 1)]);
    }
    true
}

/// A Bezier piece's exact term of twice the signed area of a closed loop, about `origin`, and
/// the size of the numbers summed into it.
pub(super) fn twice_area(poles: &[P], origin: P) -> (f64, f64) {
    let Some(degree) = poles.len().checked_sub(1) else {
        return (0.0, 0.0);
    };
    // Pascal's rule: the degree is at most 9, so the values are small and exact.
    let choose = |n: usize, k: usize| {
        let mut row = vec![1.0_f64];
        for _ in 0..n {
            row = std::iter::once(1.0)
                .chain(row.iter().zip(row.iter().skip(1)).map(|(a, b)| a + b))
                .chain(std::iter::once(1.0))
                .collect();
        }
        row.get(k).copied().unwrap_or(0.0)
    };
    let mut area = 0.0;
    let mut size = 0.0;
    for (i, p) in poles.iter().enumerate() {
        for (k, (a, b)) in poles.iter().zip(poles.iter().skip(1)).enumerate() {
            // The integral of two Bernstein polynomials, one for the point and one for the
            // derivative.
            let weight =
                choose(degree, i) * choose(degree - 1, k) / (2.0 * choose(2 * degree - 1, i + k));
            let term = weight * cross(sub(*p, origin), sub(*b, *a));
            area += term;
            size += term.abs();
        }
    }
    (area, size)
}
