//! Whether a line, circle, or arc really touches the free curve the source calls it tangent to.
//!
//! SolidCraft 0.77 moves a sketch until such a pair touches. Earlier versions accepted a gap of
//! up to 0.8 mm, so a tangent that doesn't hold in the source would move the sketch as soon as
//! somebody opens the design in a newer version.
use serde_json::Value;

use super::sketch::{number, Builder, P2};

/// How close the two must come (mm): what SolidCraft 0.77 itself reaches.
const TOUCHES: f64 = 1e-3;
/// How slowly the gap may change along the free curve at its very end, as a ratio.
const LEVEL: f64 = 1e-3;
/// Samples for each span of the free curve.
const SAMPLES: usize = 64;
const MOST_POINTS: usize = 2_000;

/// Whether the written curves `round` (a line, circle, or arc) and `free` (a spline or conic)
/// touch. `false` also where that can't be told.
pub(super) fn touch(builder: &Builder, round: usize, free: usize) -> bool {
    touching(builder, round, free).unwrap_or(false)
}

fn touching(builder: &Builder, round: usize, free: usize) -> Option<bool> {
    let gap = gap_to(builder, builder.written(round)?)?;
    let (free, spans) = Free::read(builder, builder.written(free)?)?;
    let count = spans.checked_mul(SAMPLES)?;
    let at = |i: usize| i as f64 / count as f64;
    let f = |t: f64| free.at(t).map(&gap);
    let values: Vec<f64> = (0..=count).map(|i| f(at(i))).collect::<Option<_>>()?;
    // The two touch where the signed gap is zero and turns round.
    for (i, near) in values.windows(3).enumerate() {
        let [before, here, after] = *near else {
            continue;
        };
        let low = here <= before && here <= after;
        if !low && !(here >= before && here >= after) {
            continue;
        }
        let sign = if low { 1.0 } else { -1.0 };
        let turn = lowest(|t| f(t).map(|gap| gap * sign), at(i), at(i + 2))?;
        if turn.abs() <= TOUCHES {
            return Some(true);
        }
    }
    // At an end of the free curve the gap has no other side to turn to.
    for (end, inner) in [(0.0, 1e-4), (1.0, 1.0 - 1e-4)] {
        let (p, q) = (free.at(end)?, free.at(inner)?);
        let run = (p[0] - q[0]).hypot(p[1] - q[1]);
        if gap(p).abs() <= TOUCHES && (gap(p) - gap(q)).abs() <= LEVEL * run {
            return Some(true);
        }
    }
    Some(false)
}

/// The signed distance of a point from the line, or from the circle of an arc.
fn gap_to(builder: &Builder, curve: &Value) -> Option<impl Fn(P2) -> f64> {
    let point = |key: &str| place(builder, curve.get(key)?);
    let kind = curve.get("type")?.as_str()?;
    let (from, across, radius) = match kind {
        "line" => {
            let (a, b) = (point("a")?, point("b")?);
            let along = [b[0] - a[0], b[1] - a[1]];
            let length = along[0].hypot(along[1]);
            if length <= f64::EPSILON {
                return None;
            }
            (a, [-along[1] / length, along[0] / length], None)
        }
        "circle" => (point("c")?, [0.0; 2], Some(number(curve.get("r"))?)),
        "arc" => {
            let (c, a) = (point("c")?, point("a")?);
            (c, [0.0; 2], Some((a[0] - c[0]).hypot(a[1] - c[1])))
        }
        _ => return None,
    };
    Some(move |p: P2| {
        let off = [p[0] - from[0], p[1] - from[1]];
        match radius {
            Some(radius) => off[0].hypot(off[1]) - radius,
            None => off[0] * across[0] + off[1] * across[1],
        }
    })
}

fn place(builder: &Builder, index: &Value) -> Option<P2> {
    let index = usize::try_from(index.as_u64()?).ok()?;
    builder.positions.get(index).copied()
}

/// A free curve in the two forms the sketch builder writes, run from 0 to 1.
enum Free {
    /// The poles of a clamped spline with even knots.
    Spline { poles: Vec<P2>, degree: usize },
    /// The ends, the apex, and the apex's weight.
    Conic {
        ends: [P2; 2],
        apex: P2,
        weight: f64,
    },
}

impl Free {
    /// The curve, and how many spans it has.
    fn read(builder: &Builder, curve: &Value) -> Option<(Self, usize)> {
        let point = |key: &str| place(builder, curve.get(key)?);
        match curve.get("type")?.as_str()? {
            "spline" if curve.get("control").and_then(Value::as_bool) == Some(true) => {
                let points = curve.get("pts")?.as_array()?;
                if points.len() > MOST_POINTS {
                    return None;
                }
                let poles: Vec<P2> = points
                    .iter()
                    .map(|index| place(builder, index))
                    .collect::<Option<_>>()?;
                let degree = usize::try_from(curve.get("degree")?.as_u64()?).ok()?;
                let spans = poles.len().checked_sub(degree)?;
                (degree > 0 && spans > 0).then_some((Self::Spline { poles, degree }, spans))
            }
            "conic" => {
                let rho = number(curve.get("rho"))?;
                (rho > 0.0 && rho < 1.0).then_some((
                    Self::Conic {
                        ends: [point("a")?, point("b")?],
                        apex: point("apex")?,
                        weight: rho / (1.0 - rho),
                    },
                    1,
                ))
            }
            _ => None,
        }
    }

    fn at(&self, t: f64) -> Option<P2> {
        match self {
            Self::Conic {
                ends: [a, b],
                apex,
                weight,
            } => {
                let shares = [(1.0 - t) * (1.0 - t), 2.0 * weight * t * (1.0 - t), t * t];
                let whole = shares[0] + shares[1] + shares[2];
                let along = |a: f64, apex: f64, b: f64| {
                    (a * shares[0] + apex * shares[1] + b * shares[2]) / whole
                };
                Some([along(a[0], apex[0], b[0]), along(a[1], apex[1], b[1])])
            }
            Self::Spline { poles, degree } => {
                let spans = poles.len().checked_sub(*degree)?;
                let u = t * spans as f64;
                let span = (u.max(0.0) as usize).min(spans.checked_sub(1)?);
                // The knots are 0, 1, 2, …, each end repeated.
                let knot = |i: usize| i.saturating_sub(*degree).min(spans) as f64;
                let mut near: Vec<P2> = poles.get(span..=span.checked_add(*degree)?)?.to_vec();
                for round in 1..=*degree {
                    for j in (round..=*degree).rev() {
                        let low = knot(span + j);
                        let high = knot(span + j + *degree + 1 - round);
                        let share = (u - low) / (high - low);
                        let (from, to) = (*near.get(j - 1)?, *near.get(j)?);
                        *near.get_mut(j)? = [
                            from[0] + (to[0] - from[0]) * share,
                            from[1] + (to[1] - from[1]) * share,
                        ];
                    }
                }
                near.last().copied()
            }
        }
    }
}

/// The lowest value of `f` between `low` and `high`, where it has one valley.
fn lowest(f: impl Fn(f64) -> Option<f64>, mut low: f64, mut high: f64) -> Option<f64> {
    for _ in 0..60 {
        let third = (high - low) / 3.0;
        if f(low + third)? <= f(high - third)? {
            high -= third;
        } else {
            low += third;
        }
    }
    f((low + high) / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Whether the curve `other` touches the curve `free`, both between `points`.
    fn beside(free: Value, points: &[P2], other: Value) -> bool {
        let mut builder = Builder::default();
        builder.positions = points.to_vec();
        builder.curve(Some("free"), "s", false, free, &[]);
        builder.curve(Some("other"), "c", false, other, &[]);
        touch(&builder, 1, 0)
    }

    /// The parabola y = x² / 10 from x = -10 to 10, once as one span and once raised to two.
    fn parabola() -> [(Value, Vec<P2>); 2] {
        [
            (
                json!({"type": "spline", "control": true, "degree": 2, "pts": [0, 1, 2]}),
                vec![[-10.0, 10.0], [0.0, -10.0], [10.0, 10.0]],
            ),
            (
                json!({"type": "spline", "control": true, "degree": 2, "pts": [0, 1, 2, 3]}),
                vec![[-10.0, 10.0], [-5.0, 0.0], [5.0, 0.0], [10.0, 10.0]],
            ),
        ]
    }

    #[test]
    fn a_line_touches_only_where_it_runs_along_the_curve() {
        for (free, points) in parabola() {
            let line = |a: P2, b: P2| {
                let mut points = points.clone();
                let at = points.len();
                points.extend([a, b]);
                beside(
                    free.clone(),
                    &points,
                    json!({"type": "line", "a": at, "b": at + 1}),
                )
            };
            assert!(line([-8.0, 0.0], [9.0, 0.0]));
            // Short of it, across it, and across it at an end.
            assert!(!line([-8.0, -0.02], [9.0, -0.02]));
            assert!(!line([-8.0, 0.02], [9.0, 0.02]));
            assert!(!line([0.5, -8.0], [0.5, 9.0]));
            assert!(!line([10.0, 10.0], [20.0, 10.0]));
            // The slope of the parabola at x = 10 is 2.
            assert!(line([10.0, 10.0], [15.0, 20.0]));
        }
    }

    #[test]
    fn a_circle_half_a_millimeter_inside_the_curve_does_not_touch_it() {
        let (free, points) = parabola()[0].clone();
        let circle = |v: f64| {
            let mut points = points.clone();
            points.push([0.0, v]);
            beside(
                free.clone(),
                &points,
                json!({"type": "circle", "c": 3, "r": 3.0}),
            )
        };
        assert!(circle(3.0) && circle(-3.0));
        assert!(!circle(2.5) && !circle(3.5) && !circle(-3.002));
    }

    #[test]
    fn a_conic_touches_the_line_beside_its_shoulder() {
        let points = [[-10.0, 0.0], [10.0, 0.0], [0.0, 10.0]];
        let conic = json!({"type": "conic", "a": 0, "b": 1, "apex": 2, "rho": 0.4});
        for (height, touches) in [(4.0, true), (4.1, false), (3.9, false)] {
            let mut points = points.to_vec();
            points.extend([[-5.0, height], [5.0, height]]);
            let line = json!({"type": "line", "a": 3, "b": 4});
            assert_eq!(beside(conic.clone(), &points, line), touches, "{height}");
        }
    }
}
