//! Loops that touch each other in a corner. More than two curve ends meet there, so following
//! the ends one by one does not tell the loops apart.
use super::separate::agree;
use super::{within, EPS, P};
use serde_json::Value;

/// How far apart the ends of two different corners are at least, as a multiple of the sketch
/// tolerance. Between that and one tolerance, whether two ends are one corner is not decided.
const DISTINCT: f64 = 3.;

/// The corner each end lies in, two for each use, and the number of corners.
fn corners(uses: &[(Value, P, P)]) -> Option<(Vec<[usize; 2]>, usize)> {
    let mut known: Vec<P> = Vec::new();
    let mut corner = |p: P| {
        if !p.0.is_finite() || !p.1.is_finite() {
            return None;
        }
        let mut beside = known
            .iter()
            .enumerate()
            .filter(|(_, q)| within(**q, p, DISTINCT * EPS));
        match (beside.next(), beside.next()) {
            (None, _) => {
                known.push(p);
                Some(known.len() - 1)
            }
            (Some((index, q)), None) if within(*q, p, EPS) => Some(index),
            _ => None,
        }
    };
    let ends = uses
        .iter()
        .map(|(_, a, b)| Some([corner(*a)?, corner(*b)?]))
        .collect::<Option<Vec<_>>>()?;
    Some((ends, known.len()))
}

/// A corner on the way of the search: the next curve to follow from it, and the curve it was
/// reached by.
struct Stop {
    corner: usize,
    next: usize,
    by: Option<usize>,
}

/// The loops the uses form when every use belongs to exactly one closed way, as use positions
/// and whether each runs backwards. Then there is only one way to divide them into loops, and
/// two loops share at most one corner. `None` for any other arrangement.
pub(super) fn cycles(uses: &[(Value, P, P)]) -> Option<Vec<Vec<(usize, bool)>>> {
    let (ends, count) = corners(uses)?;
    let mut leaving: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (index, [from, to]) in ends.iter().enumerate() {
        leaving.get_mut(*from)?.push(index);
        if from != to {
            leaving.get_mut(*to)?.push(index);
        }
    }
    let mut followed = vec![false; uses.len()];
    let mut placed = vec![false; uses.len()];
    // Where each corner lies on the way from the start of the search, while it is on it.
    let mut place: Vec<Option<usize>> = vec![None; count];
    let mut out: Vec<Vec<(usize, bool)>> = Vec::new();
    for first in 0..count {
        let fresh = leaving
            .get(first)?
            .iter()
            .any(|index| followed.get(*index) == Some(&false));
        if !fresh {
            continue;
        }
        let mut stops = vec![Stop {
            corner: first,
            next: 0,
            by: None,
        }];
        let mut way: Vec<(usize, bool)> = Vec::new();
        *place.get_mut(first)? = Some(0);
        while let Some(stop) = stops.last_mut() {
            let here = stop.corner;
            let Some(index) = leaving.get(here)?.get(stop.next).copied() else {
                // A curve on no closed way bounds nothing on one of its sides.
                if stop.by.is_some_and(|by| placed.get(by) != Some(&true)) {
                    return None;
                }
                *place.get_mut(here)? = None;
                stops.pop();
                way.pop();
                continue;
            };
            stop.next += 1;
            let done = followed.get_mut(index)?;
            if std::mem::replace(done, true) {
                continue;
            }
            let [from, to] = *ends.get(index)?;
            let back = from != here;
            let there = if back { from } else { to };
            if let Some(start) = *place.get(there)? {
                let mut steps = way.get(start..)?.to_vec();
                steps.push((index, back));
                for (index, _) in &steps {
                    if std::mem::replace(placed.get_mut(*index)?, true) {
                        return None;
                    }
                }
                if !agree(uses, &steps) {
                    return None;
                }
                out.push(steps);
            } else {
                *place.get_mut(there)? = Some(stops.len());
                way.push((index, back));
                stops.push(Stop {
                    corner: there,
                    next: 0,
                    by: Some(index),
                });
            }
        }
    }
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The closed polygon through these points, as uses.
    fn around(corners: &[P]) -> Vec<(Value, P, P)> {
        (0..corners.len())
            .map(|i| (json!({}), corners[i], corners[(i + 1) % corners.len()]))
            .collect()
    }
    fn sizes(uses: &[(Value, P, P)]) -> Option<Vec<usize>> {
        let mut sizes: Vec<usize> = cycles(uses)?.iter().map(Vec::len).collect();
        sizes.sort_unstable();
        Some(sizes)
    }

    #[test]
    fn loops_that_share_corners_are_told_apart() {
        let square = [(0., 0.), (4., 0.), (4., 4.), (0., 4.)];
        let mut uses = around(&square);
        assert_eq!(sizes(&uses), Some(vec![4]));
        // One triangle in a corner, one more at the tip of the first, and a circle in another.
        uses.extend(around(&[(4., 4.), (9., 5.), (5., 9.)]));
        uses.extend(around(&[(9., 5.), (12., 5.), (12., 7.)]));
        uses.push((json!({}), (0., 0.), (0., 0.)));
        // Neither the order of the curves nor their directions matter.
        uses.reverse();
        let (_, a, b) = &mut uses[3];
        std::mem::swap(a, b);
        assert_eq!(sizes(&uses), Some(vec![1, 3, 3, 4]));
        for steps in cycles(&uses).unwrap() {
            for (i, (index, back)) in steps.iter().enumerate() {
                let (next, reversed) = steps[(i + 1) % steps.len()];
                let end = if *back {
                    uses[*index].1
                } else {
                    uses[*index].2
                };
                let start = if reversed { uses[next].2 } else { uses[next].1 };
                assert_eq!(end, start);
            }
        }
    }

    #[test]
    fn a_curve_in_two_loops_or_in_none_is_refused() {
        let square = around(&[(0., 0.), (4., 0.), (4., 4.), (0., 4.)]);
        for line in [((0., 0.), (4., 4.)), ((4., 4.), (9., 9.))] {
            let mut uses = square.clone();
            uses.push((json!({}), line.0, line.1));
            assert_eq!(cycles(&uses), None);
        }
        // Two loops that share two corners can be divided in more than one way.
        let mut uses = square;
        uses.extend(around(&[(0., 0.), (6., -3.), (4., 4.), (-3., 6.)]));
        assert_eq!(cycles(&uses), None);
        // An end between one and three tolerances from a corner belongs to neither.
        let mut uses = around(&[(0., 0.), (4., 0.), (4., 4.)]);
        uses.extend(around(&[(2. * EPS, 0.), (-4., 0.), (-4., -4.)]));
        assert_eq!(cycles(&uses), None);
    }
}
