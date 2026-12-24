//! Closed spline and elliptical edges, such as the rim where a round hole meets a curved wall
//! or a slanted flat one. Such an edge has no two different ends, and SolidCraft may start it
//! elsewhere than the source does, so nothing here compares seams. The rebuilt edge is followed
//! with points SolidCraft reports along it ([`crate::verify::trace_edges`]): each must lie on the
//! stored curve, points spread over the stored curve must each lie on the rebuilt edge, and the
//! lengths must agree. A rebuilt rim in several edges counts only where they cover the stored
//! curve exactly once.

use super::{closest_on, distance, near, LIMIT, SPLINE_FIT, V3};
use crate::verify::{ReplayedBodies, ReplayedEdge};

/// Most points the stored curve is kept with.
const KEPT: usize = 8192;
/// How many points of the stored curve, evenly spaced along it, must lie on the rebuilt edge.
const CHECKED: usize = 64;

/// Why no rebuilt edge, or set of edges, is the closed curve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Miss {
    /// No rebuilt edge lies on it.
    None,
    /// More than one does.
    Many,
    /// The rebuilt edges on it leave a part of it out.
    Partial,
    /// SolidCraft gave no points along a rebuilt edge that may be it.
    Untraced,
}

impl Miss {
    /// The reason for an edge known only by its witness.
    pub(super) fn witness(self) -> &'static str {
        match self {
            Self::None => "no rebuilt edge lies on its closed edge witness carrier",
            Self::Many => "more than one rebuilt edge lies on its closed edge witness carrier",
            Self::Partial => {
                "the rebuilt edges on its closed edge witness carrier do not cover it exactly once"
            }
            Self::Untraced => "SolidCraft gave no points along the rebuilt edge on its closed edge witness carrier, so it cannot be proven yet",
        }
    }

    /// The reason for an edge of the feature's stored input. Each starts as every failed edge
    /// proof's does ([`super::UNPROVEN`]).
    pub(super) fn input(self) -> &'static str {
        match self {
            Self::None => "its input edge midpoint cannot be proven to select exactly one rebuilt edge yet: no rebuilt edge lies on its closed spline or ellipse",
            Self::Many => super::INPUT_MANY,
            Self::Partial => "its input edge midpoint cannot be proven to select exactly one rebuilt edge yet: the rebuilt edges on its closed spline or ellipse do not cover it exactly once",
            Self::Untraced => "its input edge midpoint cannot be proven to select exactly one rebuilt edge yet: SolidCraft gave no points along the rebuilt edge on its closed spline or ellipse",
        }
    }
}

/// A closed stored curve, as points along it from its seam around to its seam.
#[derive(Clone, Debug)]
pub(in crate::history) struct Rim {
    points: Vec<V3>,
    /// How far along the curve each point is.
    at: Vec<f64>,
    /// The curve's length.
    total: f64,
    /// The corners of the box around the points.
    low: V3,
    high: V3,
}

/// The part of the stored curve one rebuilt edge covers, in the stored curve's direction.
struct Cover {
    /// How far along the curve it starts, and how much of the curve it runs over.
    from: f64,
    span: f64,
    /// The rebuilt edge's vertices where that part starts and ends.
    first: V3,
    last: V3,
    /// Points along the rebuilt edge.
    path: Vec<V3>,
}

impl Rim {
    /// The closed curve through `path`. `None` where the path does not end where it starts, or
    /// is so short that the points checked on it would not stand apart.
    pub(super) fn new(path: &[V3]) -> Option<Self> {
        let (&first, &last) = (path.first()?, path.last()?);
        if !near(first, last) {
            return None;
        }
        let step = path.len().div_ceil(KEPT).max(1);
        let mut points = vec![first];
        let mut at = vec![0.0];
        let mut total = 0.0;
        let mut previous = first;
        for (index, &point) in path.iter().enumerate().skip(1) {
            total += distance(previous, point);
            previous = point;
            if index % step == 0 && index + 1 < path.len() {
                points.push(point);
                at.push(total);
            }
        }
        points.push(first);
        at.push(total);
        let corner = |pick: fn(f64, f64) -> f64| {
            points.iter().fold(first, |[x, y, z], &[a, b, c]| {
                [pick(x, a), pick(y, b), pick(z, c)]
            })
        };
        let (low, high) = (corner(f64::min), corner(f64::max));
        if points.len() <= 3 || !total.is_finite() || total <= SPLINE_FIT * CHECKED as f64 {
            return None;
        }
        Some(Self {
            points,
            at,
            total,
            low,
            high,
        })
    }

    /// How far along the curve its point nearest `point` is, and how far off the curve `point`
    /// lies.
    fn place(&self, point: V3) -> (f64, f64) {
        let mut best = (0.0, f64::INFINITY);
        for ((&a, &b), &from) in self
            .points
            .iter()
            .zip(self.points.iter().skip(1))
            .zip(&self.at)
        {
            let on = closest_on(point, (a, b));
            let gap = distance(point, on);
            if gap < best.1 {
                best = (from + distance(a, on), gap);
            }
        }
        best
    }

    /// Whether `point` lies on the curve.
    pub(super) fn holds(&self, point: V3) -> bool {
        // Most edges of a body are nowhere near the curve.
        let boxed = point
            .iter()
            .zip(self.low.iter().zip(&self.high))
            .all(|(at, (low, high))| *at >= low - SPLINE_FIT && *at <= high + SPLINE_FIT);
        boxed && self.place(point).1 <= SPLINE_FIT
    }

    /// Whether the reported ends, middle and length of the rebuilt `edge` allow it to be the
    /// curve or a part of it, so that the points along it are worth asking for.
    pub(super) fn may_be(&self, edge: &ReplayedEdge) -> bool {
        edge.length > super::TOLERANCE
            && edge.length <= self.total + SPLINE_FIT
            && [edge.start, edge.mid, edge.end]
                .into_iter()
                .all(|point| self.holds(point))
    }

    /// The point `along` the curve.
    fn point(&self, along: f64) -> Option<V3> {
        let next = self
            .at
            .partition_point(|at| *at <= along)
            .clamp(1, self.at.len().checked_sub(1)?);
        let before = next.checked_sub(1)?;
        let (&from, &to) = (self.at.get(before)?, self.at.get(next)?);
        let (&a, &b) = (self.points.get(before)?, self.points.get(next)?);
        let share = if to > from {
            ((along - from) / (to - from)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        Some(super::add(a, super::scale(super::sub(b, a), share)))
    }

    /// The part of the curve the rebuilt `edge` runs along, one way and without leaving it.
    /// `None` when it does anything else, or is longer or shorter than that part.
    fn cover(&self, edge: &ReplayedEdge) -> Option<Cover> {
        let path = whole(edge);
        let mut places = Vec::with_capacity(path.len());
        for &point in &path {
            let (at, gap) = self.place(point);
            if gap > SPLINE_FIT {
                return None;
            }
            places.push(at);
        }
        // How far each point is past the one before it, the short way around.
        let steps: Vec<f64> = places
            .iter()
            .zip(places.iter().skip(1))
            .map(|(from, to)| {
                let ahead = (to - from).rem_euclid(self.total);
                if ahead > self.total / 2.0 {
                    ahead - self.total
                } else {
                    ahead
                }
            })
            .collect();
        let travel: f64 = steps.iter().sum();
        let span = travel.abs();
        // Points too far apart do not tell which way around the edge goes between them.
        if steps
            .iter()
            .any(|step| step * travel.signum() < -SPLINE_FIT || step.abs() > self.total / 4.0)
            || span > self.total + SPLINE_FIT
            || (edge.length - span).abs() > SPLINE_FIT
        {
            return None;
        }
        let (&start, &end) = (places.first()?, places.last()?);
        let (from, first, last) = if travel > 0.0 {
            (start, edge.start, edge.end)
        } else {
            (end, edge.end, edge.start)
        };
        // Its middle belongs to the part it covers, not to the rest of the curve.
        let middle = (self.place(edge.mid).0 - from).rem_euclid(self.total);
        if middle > span + SPLINE_FIT && middle < self.total - SPLINE_FIT {
            return None;
        }
        Some(Cover {
            from,
            span,
            first,
            last,
            path,
        })
    }

    /// Whether `pieces`, in order along the curve, run on into each other at shared vertices
    /// once around it, and hold every checked point of it.
    fn covered_once(&self, pieces: &[Cover]) -> bool {
        let Some(first) = pieces.first() else {
            return false;
        };
        let joined = pieces.iter().enumerate().all(|(index, piece)| {
            let (next, from) = match pieces.get(index + 1) {
                Some(next) => (next, next.from),
                None => (first, first.from + self.total),
            };
            (piece.from + piece.span - from).abs() <= SPLINE_FIT && near(piece.last, next.first)
        });
        joined
            && (0..CHECKED).all(|index| {
                self.point(self.total * index as f64 / CHECKED as f64)
                    .is_some_and(|point| {
                        pieces
                            .iter()
                            .any(|piece| trace_gap(&piece.path, point) <= SPLINE_FIT)
                    })
            })
    }

    /// The rebuilt edges that together are the curve, as their body and edge indices: one
    /// closed edge, or the edges one body splits it into.
    pub(super) fn prove(&self, bodies: &ReplayedBodies) -> Result<Vec<(usize, usize)>, Miss> {
        let mut found: Option<Vec<(usize, usize)>> = None;
        let mut partial = false;
        for (b, (_, edges)) in bodies.iter().enumerate() {
            let mut pieces = Vec::new();
            for (e, edge) in edges.iter().enumerate() {
                if !self.may_be(edge) {
                    continue;
                }
                // An edge that cannot be followed may be a second one: never pass it over.
                if edge.trace.len() < 2 {
                    return Err(Miss::Untraced);
                }
                if let Some(cover) = self.cover(edge) {
                    if pieces.len() >= LIMIT {
                        return Err(Miss::Many);
                    }
                    pieces.push((cover, e));
                }
            }
            if pieces.is_empty() {
                continue;
            }
            // The same rim on a second body leaves the pick ambiguous, whole or not.
            if found.is_some() || partial {
                return Err(Miss::Many);
            }
            pieces.sort_by(|(a, _), (b, _)| a.from.total_cmp(&b.from));
            let (covers, chosen): (Vec<Cover>, Vec<usize>) = pieces.into_iter().unzip();
            let reach: f64 = covers.iter().map(|cover| cover.span).sum();
            if self.covered_once(&covers) {
                found = Some(chosen.into_iter().map(|e| (b, e)).collect());
            } else if reach > self.total + SPLINE_FIT {
                return Err(Miss::Many);
            } else {
                partial = true;
            }
        }
        found.ok_or(if partial { Miss::Partial } else { Miss::None })
    }
}

/// The points along `edge` from its start to its end, with its own vertices where the reported
/// points stop short of them.
fn whole(edge: &ReplayedEdge) -> Vec<V3> {
    let mut path = edge.trace.clone();
    if let (Some(&first), Some(&last)) = (path.first(), path.last()) {
        if distance(first, edge.start) + distance(last, edge.end)
            > distance(first, edge.end) + distance(last, edge.start)
        {
            path.reverse();
        }
    }
    if path.first().is_some_and(|&first| !near(first, edge.start)) {
        path.insert(0, edge.start);
    }
    if path.last().is_some_and(|&last| !near(last, edge.end)) {
        path.push(edge.end);
    }
    path
}

/// How far `point` lies from the curve through `path`. Between its points the curve is followed
/// by the parabola through three neighbors, which stands far closer to it than their chords.
fn trace_gap(path: &[V3], point: V3) -> f64 {
    let mut nearest = (0, f64::INFINITY);
    for (index, (&a, &b)) in path.iter().zip(path.iter().skip(1)).enumerate() {
        let gap = distance(point, closest_on(point, (a, b)));
        if gap < nearest.1 {
            nearest = (index, gap);
        }
    }
    let (chord, gap) = nearest;
    [chord.checked_sub(1), Some(chord)]
        .into_iter()
        .flatten()
        .filter_map(|from| {
            let &[a, b, c] = path.get(from..from.checked_add(3)?)? else {
                return None;
            };
            Some(bend_gap([a, b, c], point))
        })
        .fold(gap, f64::min)
}

/// How far `point` lies from the parabola that runs through `a`, `b` and `c`.
fn bend_gap([a, b, c]: [V3; 3], point: V3) -> f64 {
    let along = super::scale(super::sub(c, a), 0.5);
    let bend = super::scale(super::sub(super::add(a, c), super::scale(b, 2.0)), 0.5);
    let gap = |t: f64| {
        let on = super::add(
            b,
            super::add(super::scale(along, t), super::scale(bend, t * t)),
        );
        distance(point, on)
    };
    let (mut low, mut high) = (-1.0_f64, 1.0_f64);
    for _ in 0..64 {
        let third = (high - low) / 3.0;
        if gap(low + third) <= gap(high - third) {
            high -= third;
        } else {
            low += third;
        }
    }
    gap((low + high) / 2.0)
}

#[cfg(test)]
mod tests;
