//! NURBS curves whose knots start and stop on the curve, as programs that read DXF expect.

/// A curve over its whole knot range.
pub(crate) struct Spline {
    pub knots: Vec<f64>,
    pub points: Vec<[f64; 2]>,
    /// Empty for a polynomial curve.
    pub weights: Vec<f64>,
}

/// A pole times its weight, and the weight.
type Pole = [f64; 3];

/// The same curve with each end knot repeated once more than the degree, so the curve starts on
/// its first pole and ends on its last. A curve that has such knots already is returned as it
/// is. `None` when the lists do not fit together or a weight is not positive.
pub(crate) fn clamped(
    degree: u16,
    knots: &[f64],
    points: Vec<[f64; 2]>,
    weights: Vec<f64>,
) -> Option<Spline> {
    let p = usize::from(degree);
    if p == 0
        || points.len() <= p
        || points.len() > 32_000
        || knots.len() != points.len() + p + 1
        || (!weights.is_empty() && weights.len() != points.len())
        || weights.iter().any(|w| *w <= 0.0)
    {
        return None;
    }
    let (start, end) = (*knots.get(p)?, *knots.get(points.len())?);
    if start >= end {
        return None;
    }
    if knots.first() == Some(&start) && knots.last() == Some(&end) {
        return Some(Spline {
            knots: knots.to_vec(),
            points,
            weights,
        });
    }
    let rational = !weights.is_empty();
    let mut knots = knots.to_vec();
    let mut poles: Vec<Pole> = points
        .iter()
        .zip(weights.iter().copied().chain(std::iter::repeat(1.0)))
        .map(|([x, y], w)| [x * w, y * w, w])
        .collect();
    for end_knot in [start, end] {
        while knots.iter().filter(|knot| **knot == end_knot).count() < p {
            insert(p, &mut knots, &mut poles, end_knot)?;
        }
    }
    // The curve's own poles: the first is where the last start knot begins, the last is where
    // the first end knot begins.
    let after_start = knots.partition_point(|knot| *knot <= start);
    let before_end = knots.partition_point(|knot| *knot < end);
    let poles = poles.get(after_start.checked_sub(p + 1)?..before_end)?;
    let mut own = vec![start; p + 1];
    own.extend_from_slice(knots.get(after_start..before_end)?);
    own.extend(std::iter::repeat_n(end, p + 1));
    Some(Spline {
        knots: own,
        points: poles.iter().map(|[x, y, w]| [x / w, y / w]).collect(),
        weights: if rational {
            poles.iter().map(|[_, _, w]| *w).collect()
        } else {
            Vec::new()
        },
    })
}

/// Adds the knot `at` once without changing the curve.
fn insert(degree: usize, knots: &mut Vec<f64>, poles: &mut Vec<Pole>, at: f64) -> Option<()> {
    let after = knots.partition_point(|knot| *knot <= at);
    let first = knots.partition_point(|knot| *knot < at);
    // The poles before `lowest` stay, those from `first` on move up by one, and those between
    // are blended from two neighbors.
    let lowest = after.checked_sub(degree)?;
    let mut moved = Vec::with_capacity(poles.len() + 1);
    for index in 0..=poles.len() {
        moved.push(if index < lowest {
            *poles.get(index)?
        } else if index >= first {
            *poles.get(index.checked_sub(1)?)?
        } else {
            let low = *knots.get(index)?;
            let high = *knots.get(index + degree)?;
            let share = (at - low) / (high - low);
            let [ax, ay, aw] = *poles.get(index.checked_sub(1)?)?;
            let [bx, by, bw] = *poles.get(index)?;
            [
                ax + (bx - ax) * share,
                ay + (by - ay) * share,
                aw + (bw - aw) * share,
            ]
        });
    }
    knots.insert(after, at);
    *poles = moved;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The curve at `t`, by blending poles.
    fn at(degree: usize, knots: &[f64], points: &[[f64; 2]], weights: &[f64], t: f64) -> [f64; 2] {
        let span = knots[..points.len()]
            .iter()
            .rposition(|knot| *knot <= t)
            .unwrap()
            .max(degree);
        let mut poles: Vec<Pole> = (span - degree..=span)
            .map(|i| {
                let w = weights.get(i).copied().unwrap_or(1.0);
                [points[i][0] * w, points[i][1] * w, w]
            })
            .collect();
        for round in 1..=degree {
            for j in (round..=degree).rev() {
                let i = span - degree + j;
                let low = knots[i];
                let high = knots[i + degree + 1 - round];
                let share = if high > low {
                    (t - low) / (high - low)
                } else {
                    0.0
                };
                for part in 0..3 {
                    poles[j][part] = poles[j - 1][part] * (1.0 - share) + poles[j][part] * share;
                }
            }
        }
        let [x, y, w] = poles[degree];
        [x / w, y / w]
    }

    #[test]
    fn a_periodic_curve_keeps_its_shape_with_knots_that_stop_on_it() {
        // Four poles around a square, with the first three repeated to close the loop.
        let corners = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
        let points: Vec<_> = corners.iter().cycle().take(7).copied().collect();
        let knots: Vec<f64> = (0..11).map(f64::from).collect();
        for weights in [Vec::new(), vec![1.0, 2.0, 1.0, 0.5, 1.0, 2.0, 1.0]] {
            let own = clamped(3, &knots, points.clone(), weights.clone()).unwrap();
            assert_eq!(own.knots.len(), own.points.len() + 4);
            assert_eq!(own.knots[..4], [3.0; 4]);
            assert_eq!(own.knots[own.knots.len() - 4..], [7.0; 4]);
            assert_eq!(own.weights.is_empty(), weights.is_empty());
            for step in 0..40 {
                let t = 3.0 + f64::from(step) * 0.1;
                let [x, y] = at(3, &knots, &points, &weights, t);
                let [u, v] = at(3, &own.knots, &own.points, &own.weights, t);
                assert!((x - u).abs() < 1e-12 && (y - v).abs() < 1e-12, "{t}");
            }
            let [first, last] = [own.points[0], own.points[own.points.len() - 1]];
            assert!((first[0] - last[0]).abs() < 1e-12 && (first[1] - last[1]).abs() < 1e-12);
        }
    }

    #[test]
    fn a_clamped_curve_is_returned_as_it_is_and_bad_lists_are_refused() {
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let points = vec![[0.0, 0.0], [1.0, 1.0], [2.0, 0.0]];
        let own = clamped(2, &knots, points.clone(), Vec::new()).unwrap();
        assert_eq!((own.knots.as_slice(), &own.points), (&knots[..], &points));
        assert!(clamped(2, &knots[..5], points.clone(), Vec::new()).is_none());
        assert!(clamped(2, &knots, points.clone(), vec![1.0, 0.0, 1.0]).is_none());
        assert!(clamped(2, &[0.0; 6], points, Vec::new()).is_none());
    }
}
