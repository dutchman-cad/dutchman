//! Proof that a written sketch closes no region.
//!
//! SolidCraft refuses an extrude of a sketch without a closed profile. The source may still
//! have one: a rib, or a cut it closes against existing faces. Such a feature stops here with
//! a reason that says so. The proof only ever errs towards SolidCraft: it reads the sketch as
//! written, judges lines and arcs alone, counts an arc as its whole circle, and gives up when
//! the sketch's constraints could still move it or when two curves come within [`TOUCH`] of
//! each other anywhere but at one shared point. No proof means the extrude is written.

use serde_json::Value;

use super::sketch::{distance, P2};

/// Curves closer than this (mm) may touch, as far as the proof goes. It is wider than the
/// sketch writer's point merging, so a gap that rounding could close is never called open.
const TOUCH: f64 = 1e-3;

/// Coordinates beyond this (mm) lose too many digits to compare with [`TOUCH`].
const FAR: f64 = 1e9;

/// A line or arc of the sketch, by the indices of its end points.
struct Piece {
    ends: [usize; 2],
    shape: Shape,
}

/// The geometry a piece stands for: a segment, or the whole circle of an arc.
enum Shape {
    Segment(P2, P2),
    Circle(P2, f64),
}

/// How many curve ends of the written sketch feature `sketch` touch no other curve, when its
/// solid curves are proven to close no region; `None` when a closed region may exist.
pub(super) fn open_ends(sketch: &Value) -> Option<usize> {
    let sketch = sketch.get("sketch")?;
    // SolidCraft sets the letters of a text link itself, and letters are closed outlines.
    if sketch
        .get("links")
        .and_then(Value::as_array)
        .is_some_and(|links| !links.is_empty())
    {
        return None;
    }
    let rows = |key: &str| sketch.get(key).and_then(Value::as_array);
    let (points, curves) = (rows("points")?, rows("curves")?);
    if !super::dof::at_rest(points, curves, rows("constraints")?) {
        return None;
    }
    let positions = points
        .iter()
        .map(|point| {
            let pos = point.get("pos")?.as_array()?;
            let pos = [pos.first()?.as_f64()?, pos.get(1)?.as_f64()?];
            pos.iter().all(|v| v.abs() <= FAR).then_some(pos)
        })
        .collect::<Option<Vec<P2>>>()?;
    let pieces = curves
        .iter()
        .filter(|curve| curve.get("construction").and_then(Value::as_bool) != Some(true))
        .map(|curve| piece(curve, &positions))
        .collect::<Option<Vec<_>>>()?;
    count(&pieces, &positions)
}

/// The curve as a piece; `None` for a circle, which is a closed profile, and for the curves
/// that are not judged (splines, ellipses and conics).
fn piece(curve: &Value, positions: &[P2]) -> Option<Piece> {
    let index = |key: &str| usize::try_from(curve.get(key)?.as_u64()?).ok();
    let ends = [index("a")?, index("b")?];
    let [a, b] = [*positions.get(ends[0])?, *positions.get(ends[1])?];
    let shape = match curve.get("type")?.as_str()? {
        "line" => Shape::Segment(a, b),
        "arc" => {
            let center = *positions.get(index("c")?)?;
            Shape::Circle(center, distance(center, a))
        }
        _ => return None,
    };
    Some(Piece { ends, shape })
}

fn count(pieces: &[Piece], positions: &[P2]) -> Option<usize> {
    if pieces.is_empty() {
        return None;
    }
    // Curves that never join two points already joined form no loop through shared points.
    let mut parent: Vec<usize> = (0..positions.len()).collect();
    let mut degree = vec![0_usize; positions.len()];
    for piece in pieces {
        let (a, b) = (root(&parent, piece.ends[0])?, root(&parent, piece.ends[1])?);
        if a == b {
            return None;
        }
        *parent.get_mut(a)? = b;
        for end in piece.ends {
            *degree.get_mut(end)? += 1;
        }
    }
    for (i, p) in pieces.iter().enumerate() {
        for q in pieces.iter().skip(i + 1) {
            if meet(p, q, positions)? {
                return None;
            }
        }
    }
    Some(degree.iter().filter(|degree| **degree == 1).count())
}

fn root(parent: &[usize], mut at: usize) -> Option<usize> {
    for _ in 0..=parent.len() {
        let up = *parent.get(at)?;
        if up == at {
            return Some(at);
        }
        at = up;
    }
    None
}

/// Whether two pieces may meet anywhere but at the one end point they share, if they share one.
fn meet(p: &Piece, q: &Piece, positions: &[P2]) -> Option<bool> {
    let shared = p.ends.into_iter().find(|end| q.ends.contains(end));
    for (piece, other) in [(p, q), (q, p)] {
        for end in piece.ends {
            if Some(end) != shared && gap(*positions.get(end)?, &other.shape) <= TOUCH {
                return Some(true);
            }
        }
    }
    let shared = match shared {
        Some(end) => Some(*positions.get(end)?),
        None => None,
    };
    Some(match (&p.shape, &q.shape) {
        // No end is on the other segment, so only a crossing inside both is left, and two
        // segments from one point have none.
        (Shape::Segment(a, b), Shape::Segment(c, d)) => {
            shared.is_none() && segments_cross([*a, *b], [*c, *d])
        }
        (Shape::Segment(a, b), Shape::Circle(center, radius))
        | (Shape::Circle(center, radius), Shape::Segment(a, b)) => match shared {
            None => {
                to_segment(*center, *a, *b) <= radius + TOUCH
                    && distance(*center, *a).max(distance(*center, *b)) >= radius - TOUCH
            }
            Some(at) => {
                let far = if distance(*a, at) > distance(*b, at) {
                    *a
                } else {
                    *b
                };
                let run = sub(far, at);
                let length = distance(far, at);
                // How far along the line from `at` it crosses the circle a second time.
                let second = -2.0 * dot(run, sub(at, *center)) / length;
                length <= TOUCH || (second > TOUCH && second <= length + TOUCH)
            }
        },
        (Shape::Circle(c1, r1), Shape::Circle(c2, r2)) => {
            let apart = distance(*c1, *c2);
            match shared {
                None => apart >= (r1 - r2).abs() - TOUCH && apart <= r1 + r2 + TOUCH,
                Some(_) if apart <= TOUCH => true,
                Some(at) => {
                    // The circles' second common point mirrors `at` in the line of centers.
                    let axis = sub(*c2, *c1).map(|v| v / apart);
                    let from = sub(at, *c1);
                    2.0 * (axis[0] * from[1] - axis[1] * from[0]).abs() > TOUCH
                }
            }
        }
    })
}

fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn dot(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn gap(p: P2, shape: &Shape) -> f64 {
    match shape {
        Shape::Segment(a, b) => to_segment(p, *a, *b),
        Shape::Circle(center, radius) => (distance(p, *center) - radius).abs(),
    }
}

/// The distance from `p` to the segment `a`-`b`.
fn to_segment(p: P2, a: P2, b: P2) -> f64 {
    let along = sub(b, a);
    let span = dot(along, along);
    let t = if span > 0.0 {
        (dot(sub(p, a), along) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    distance(p, [a[0] + along[0] * t, a[1] + along[1] * t])
}

fn segments_cross(p: [P2; 2], q: [P2; 2]) -> bool {
    let side = |[a, b]: [P2; 2], c: P2| {
        let (u, v) = (sub(b, a), sub(c, a));
        u[0] * v[1] - u[1] * v[0]
    };
    let split = |line: [P2; 2], [c, d]: [P2; 2]| (side(line, c) > 0.0) != (side(line, d) > 0.0);
    split(p, q) && split(q, p)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A written sketch of `points` (from index 1; 0 is the origin), `curves` and
    /// `constraints`.
    fn sketch(points: &[P2], curves: Vec<Value>, constraints: Vec<Value>) -> Value {
        let points: Vec<Value> = std::iter::once(&[0.0, 0.0])
            .chain(points)
            .enumerate()
            .map(|(i, pos)| json!({"id": format!("p{i}"), "pos": pos, "fixed": i == 0}))
            .collect();
        json!({"sketch": {"points": points, "curves": curves, "constraints": constraints}})
    }

    fn line(a: usize, b: usize) -> Value {
        json!({"type": "line", "a": a, "b": b, "construction": false})
    }

    fn arc(c: usize, a: usize, b: usize) -> Value {
        json!({"type": "arc", "c": c, "a": a, "b": b, "construction": false})
    }

    fn ends(points: &[P2], curves: Vec<Value>) -> Option<usize> {
        open_ends(&sketch(points, curves, Vec::new()))
    }

    const HOOK: [P2; 4] = [[1.0, 1.0], [9.0, 1.0], [9.0, 7.0], [1.0, 7.0]];

    fn hook() -> Vec<Value> {
        vec![line(1, 2), line(2, 3), line(3, 4)]
    }

    #[test]
    fn lines_and_arcs_that_close_nothing_are_open() {
        assert_eq!(ends(&HOOK, hook()), Some(2));
        // Two lines apart, and two in a row with a gap between them.
        let apart = [[0.0, 1.0], [8.0, 1.0], [0.0, 5.0], [8.0, 5.0]];
        assert_eq!(ends(&apart, vec![line(1, 2), line(3, 4)]), Some(4));
        let row = [[0.0, 1.0], [3.0, 1.0], [5.0, 1.0], [8.0, 1.0]];
        assert_eq!(ends(&row, vec![line(1, 2), line(3, 4)]), Some(4));
        // A slot open on one side: two lines run off a half circle.
        let slot = [[0.0, 3.0], [0.0, -3.0], [0.0, 0.0], [8.0, 3.0], [8.0, -3.0]];
        assert_eq!(
            ends(&slot, vec![arc(3, 1, 2), line(1, 4), line(2, 5)]),
            Some(2)
        );
        // An S of two arcs whose circles touch at the shared point.
        let bend = [[-3.0, 0.0], [0.0, 0.0], [3.0, 0.0], [-6.0, 0.0], [6.0, 0.0]];
        assert_eq!(ends(&bend, vec![arc(1, 4, 2), arc(3, 2, 5)]), Some(2));
    }

    #[test]
    fn construction_curves_close_nothing() {
        let mut curves = hook();
        let mut last = line(4, 1);
        last["construction"] = json!(true);
        curves.push(last);
        assert_eq!(ends(&HOOK, curves), Some(2));
    }

    #[test]
    fn curves_that_may_close_a_region_are_left_alone() {
        let mut closed = hook();
        closed.push(line(4, 1));
        assert_eq!(ends(&HOOK, closed), None);
        // Four lines that share no point, yet cross into a square.
        let hash = [
            [0.0, 1.0],
            [3.0, 1.0],
            [0.0, 2.0],
            [3.0, 2.0],
            [1.0, 0.0],
            [1.0, 3.0],
            [2.0, 0.0],
            [2.0, 3.0],
        ];
        let lines = vec![line(1, 2), line(3, 4), line(5, 6), line(7, 8)];
        assert_eq!(ends(&hash, lines), None);
        // An end on another line's middle, and ends a rounding apart.
        let tee = [[0.0, 1.0], [8.0, 1.0], [4.0, 1.0], [4.0, 5.0]];
        assert_eq!(ends(&tee, vec![line(1, 2), line(3, 4)]), None);
        let near = [[0.0, 1.0], [8.0, 1.0], [8.0, 1.0005], [8.0, 5.0]];
        assert_eq!(ends(&near, vec![line(1, 2), line(3, 4)]), None);
        // Two lines from one point, one along the other.
        let along = [[0.0, 1.0], [8.0, 1.0], [5.0, 1.0]];
        assert_eq!(ends(&along, vec![line(1, 2), line(1, 3)]), None);
        // A line back through the arc it starts from, and arcs whose circles cross twice.
        let chord = [[3.0, 0.0], [0.0, 3.0], [0.0, 0.0], [-5.0, 0.0]];
        assert_eq!(ends(&chord, vec![arc(3, 1, 2), line(1, 4)]), None);
        let lens = [[0.0, 3.0], [-4.0, 0.0], [4.0, 0.0], [1.0, 0.0], [-1.0, 0.0]];
        assert_eq!(ends(&lens, vec![arc(2, 1, 4), arc(3, 1, 5)]), None);
    }

    #[test]
    fn curves_that_are_not_judged_are_left_alone() {
        for other in [
            json!({"type": "circle", "c": 1, "r": 2.0}),
            json!({"type": "spline", "points": [1, 4], "construction": false}),
        ] {
            let mut curves = hook();
            curves.push(other);
            assert_eq!(ends(&HOOK, curves), None);
        }
        let mut text = sketch(&HOOK, hook(), Vec::new());
        text["sketch"]["links"] = json!([{"id": "j1"}]);
        assert_eq!(open_ends(&text), None);
        assert_eq!(ends(&HOOK, Vec::new()), None);
    }

    #[test]
    fn constraints_that_could_still_move_the_sketch_leave_it_alone() {
        let judged = |constraint: Value| open_ends(&sketch(&HOOK, hook(), vec![constraint]));
        // Already true as drawn: nothing moves.
        for holds in [
            json!({"type": "horizontal", "l": 0}),
            json!({"type": "parallel", "a": 0, "b": 2}),
            json!({"type": "perpendicular", "a": 0, "b": 1}),
            json!({"type": "length", "l": 0, "value": 8.0}),
            json!({"type": "angle", "a": 0, "b": 1, "value": std::f64::consts::FRAC_PI_2}),
            // A driven dimension moves nothing, whatever it says.
            json!({"type": "length", "l": 0, "value": 5.0, "driven": true}),
        ] {
            assert_eq!(judged(holds.clone()), Some(2), "{holds}");
        }
        // Not yet true, or of a kind that is not modeled: solving may close the profile.
        for moves in [
            json!({"type": "coincident", "p": 4, "q": 1}),
            json!({"type": "point_on_curve", "p": 4, "c": 0}),
            json!({"type": "length", "l": 0, "value": 5.0}),
            json!({"type": "angle", "a": 0, "b": 1, "value": 1.0}),
            json!({"type": "symmetric", "p": 4, "q": 1, "l": 1}),
        ] {
            assert_eq!(judged(moves.clone()), None, "{moves}");
        }
    }
}
