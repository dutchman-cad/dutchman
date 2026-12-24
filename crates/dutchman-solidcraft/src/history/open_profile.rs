//! Proof that the curves a profile takes close no region.
//!
//! SolidCraft refuses an extrude whose sketch has no closed profile ("N ends of its curves
//! touch no other curve"). When the source's own sketch is open (a rib or a cut the source
//! closes against existing faces), there is nothing to write, so the feature stops here with
//! a message that says so. The proof is conservative: only lines and arcs are judged, an
//! arc counts as its whole circle, and sketch text is never judged. Any pair of curves that
//! might meet anywhere but at one shared end point, or that lie within `TOUCH` of each other,
//! leaves the profile unproven.
//! An unproven profile is written as it is, and SolidCraft decides.

use serde_json::Value;

use super::sketch::{distance, Curve, P2};
use super::Context;

/// Curves closer than this (mm) may touch as far as the proof is concerned. It is wider than
/// the sketch writer's point merging, so a gap that rounding could close is never called open.
const TOUCH: f64 = 1e-3;

/// Every pair of curves is compared, so a sketch with more curves than this is not judged.
const MOST_CURVES: usize = 2_000;

/// Coordinates (mm) past this are not judged: `TOUCH` must stay well above their rounding.
const FARTHEST: f64 = 1e6;

/// A line or arc, by the indices of its end points.
#[derive(Clone, Copy)]
struct Piece {
    a: usize,
    b: usize,
    /// The point index of an arc's center; a line has none.
    center: Option<usize>,
}

/// The geometry a piece stands for: a segment, or the whole circle of an arc.
enum Shape {
    Segment(P2, P2),
    Circle(P2, f64),
}

/// How many curve ends of the sketch's solid curves touch no other curve, when the curves
/// are proven to close no region at all; `None` when a closed region may exist.
pub(super) fn open_ends(ctx: &Context, sketch: &str) -> Option<usize> {
    let mapped = ctx.sketches.get(sketch)?;
    let mut pieces = Vec::new();
    for entity in super::profile::sketch_entities(ctx, sketch) {
        // Text is written as solid outlines, even where the source has it as construction.
        if entity.pointer("/geometry/kind").and_then(Value::as_str) == Some("text") {
            return None;
        }
        if !super::profile::profile_curve(entity) {
            continue;
        }
        let curve = mapped.curve(entity.get("id").and_then(Value::as_str)?)?;
        let parts: Vec<&Curve> = if curve.pieces.is_empty() {
            vec![curve]
        } else {
            curve.pieces.iter().collect()
        };
        for part in parts {
            pieces.push(piece(part)?);
        }
    }
    count(&pieces, &mapped.points)
}

fn piece(curve: &Curve) -> Option<Piece> {
    let center = match curve.kind {
        "line" => None,
        "arc" => Some(curve.center?),
        // A circle is a closed profile; splines, ellipses and conics are not judged.
        _ => return None,
    };
    Some(Piece {
        a: curve.start?,
        b: curve.end?,
        center,
    })
}

fn count(pieces: &[Piece], points: &[(String, P2)]) -> Option<usize> {
    if pieces.is_empty() || pieces.len() > MOST_CURVES {
        return None;
    }
    let mut parent: Vec<usize> = (0..points.len()).collect();
    let mut degree = vec![0_usize; points.len()];
    for piece in pieces {
        if piece.a == piece.b {
            return None;
        }
        let (ra, rb) = (root(&parent, piece.a)?, root(&parent, piece.b)?);
        if ra == rb {
            // The ends are already joined by other curves: a closed loop.
            return None;
        }
        *parent.get_mut(ra)? = rb;
        *degree.get_mut(piece.a)? += 1;
        *degree.get_mut(piece.b)? += 1;
    }
    let shapes = pieces
        .iter()
        .map(|piece| shape(piece, points))
        .collect::<Option<Vec<_>>>()?;
    for (i, (p, p_shape)) in pieces.iter().zip(&shapes).enumerate() {
        for (q, q_shape) in pieces.iter().zip(&shapes).skip(i + 1) {
            // Two curves that share both ends are a closed loop, found above.
            let at = [p.a, p.b]
                .into_iter()
                .find(|end| *end == q.a || *end == q.b)
                .and_then(|end| points.get(end))
                .map(|(_, at)| *at);
            if meets(p_shape, q_shape, at) {
                return None;
            }
        }
    }
    Some(degree.iter().filter(|d| **d == 1).count())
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

fn shape(piece: &Piece, points: &[(String, P2)]) -> Option<Shape> {
    let at = |index: usize| {
        points
            .get(index)
            .map(|(_, at)| *at)
            .filter(|at| at.iter().all(|value| value.abs() <= FARTHEST))
    };
    let (a, b) = (at(piece.a)?, at(piece.b)?);
    Some(match piece.center {
        None => Shape::Segment(a, b),
        Some(center) => {
            let c = at(center)?;
            Shape::Circle(c, distance(c, a))
        }
    })
}

fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn dot(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn length(a: P2) -> f64 {
    dot(a, a).sqrt()
}

/// Whichever of `x` and `y` is farther from `at`.
fn farther(x: P2, y: P2, at: P2) -> P2 {
    if distance(x, at) > distance(y, at) {
        x
    } else {
        y
    }
}

/// The distance from `p` to the segment `a`-`b`.
fn to_segment(p: P2, a: P2, b: P2) -> f64 {
    let ab = sub(b, a);
    let span = dot(ab, ab);
    let t = if span > 0.0 {
        (dot(sub(p, a), ab) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    length(sub(p, [a[0] + ab[0] * t, a[1] + ab[1] * t]))
}

fn segments_cross(a: (P2, P2), b: (P2, P2)) -> bool {
    let side = |p: P2, q: P2, r: P2| cross(sub(q, p), sub(r, p));
    side(a.0, a.1, b.0) * side(a.0, a.1, b.1) <= 0.0
        && side(b.0, b.1, a.0) * side(b.0, b.1, a.1) <= 0.0
}

/// Whether two curves may meet other than at the one end point `at` they share (`None` when
/// they share none).
fn meets(p: &Shape, q: &Shape, at: Option<P2>) -> bool {
    match (p, q) {
        (Shape::Segment(a, b), Shape::Segment(c, d)) => match at {
            None => {
                segments_cross((*a, *b), (*c, *d))
                    || [
                        to_segment(*a, *c, *d),
                        to_segment(*b, *c, *d),
                        to_segment(*c, *a, *b),
                        to_segment(*d, *a, *b),
                    ]
                    .into_iter()
                    .any(|gap| gap <= TOUCH)
            }
            Some(at) => {
                let (u, v) = (sub(farther(*a, *b, at), at), sub(farther(*c, *d, at), at));
                // Two segments from one point meet again only when they run along each other.
                cross(u, v).abs() <= TOUCH * length(u).max(length(v)) && dot(u, v) > 0.0
            }
        },
        (Shape::Segment(a, b), Shape::Circle(c, r))
        | (Shape::Circle(c, r), Shape::Segment(a, b)) => {
            match at {
                None => {
                    let nearest = to_segment(*c, *a, *b);
                    let farthest = distance(*c, *a).max(distance(*c, *b));
                    nearest <= r + TOUCH && farthest >= r - TOUCH
                }
                Some(at) => {
                    let far = farther(*a, *b, at);
                    let run = sub(far, at);
                    let span = length(run);
                    if span <= TOUCH || (distance(far, *c) - r).abs() <= TOUCH {
                        return true;
                    }
                    // The second place the line from `at` crosses the circle, as a distance.
                    let s = -2.0 * dot(run, sub(at, *c)) / span;
                    s > TOUCH && s <= span + TOUCH
                }
            }
        }
        (Shape::Circle(c1, r1), Shape::Circle(c2, r2)) => {
            let d = distance(*c1, *c2);
            match at {
                None => d >= (r1 - r2).abs() - TOUCH && d <= r1 + r2 + TOUCH,
                Some(_) if d <= TOUCH => true,
                Some(at) => {
                    let e = [(c2[0] - c1[0]) / d, (c2[1] - c1[1]) / d];
                    let w = sub(at, *c1);
                    let along = dot(w, e);
                    let mirror = [
                        c1[0] + 2.0 * along * e[0] - w[0],
                        c1[1] + 2.0 * along * e[1] - w[1],
                    ];
                    distance(mirror, at) > TOUCH
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use serde_json::json;

    use super::super::sketch::{self, Mapped};
    use super::*;

    fn points(at: &[P2]) -> Vec<(String, P2)> {
        std::iter::once([0.0, 0.0])
            .chain(at.iter().copied())
            .enumerate()
            .map(|(i, p)| (format!("p{i}"), p))
            .collect()
    }

    fn line(a: usize, b: usize) -> Piece {
        Piece { a, b, center: None }
    }

    fn arc(a: usize, b: usize, center: usize) -> Piece {
        Piece {
            a,
            b,
            center: Some(center),
        }
    }

    #[test]
    fn a_polyline_of_lines_is_open_at_both_ends() {
        let pts = points(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
        let pieces = [line(1, 2), line(2, 3), line(3, 4)];
        assert_eq!(count(&pieces, &pts), Some(2));
    }

    #[test]
    fn a_closed_loop_is_not_open() {
        let pts = points(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]);
        let pieces = [line(1, 2), line(2, 3), line(3, 1)];
        assert_eq!(count(&pieces, &pts), None);
    }

    #[test]
    fn crossing_lines_may_close_a_region_so_nothing_is_proven() {
        // A hash sign: no shared points, yet the crossings close a square.
        let pts = points(&[
            [0.0, 1.0],
            [3.0, 1.0],
            [0.0, 2.0],
            [3.0, 2.0],
            [1.0, 0.0],
            [1.0, 3.0],
            [2.0, 0.0],
            [2.0, 3.0],
        ]);
        let pieces = [line(1, 2), line(3, 4), line(5, 6), line(7, 8)];
        assert_eq!(count(&pieces, &pts), None);
    }

    #[test]
    fn an_end_resting_on_another_curve_is_not_open() {
        // A T: the stem ends on the bar's middle.
        let pts = points(&[[0.0, 0.0], [10.0, 0.0], [5.0, 0.0], [5.0, 5.0]]);
        assert_eq!(count(&[line(1, 2), line(3, 4)], &pts), None);
    }

    #[test]
    fn ends_a_rounding_apart_are_not_called_open() {
        let pts = points(&[[0.0, 0.0], [10.0, 0.0], [10.0, 0.0005], [10.0, 10.0]]);
        assert_eq!(count(&[line(1, 2), line(3, 4)], &pts), None);
    }

    #[test]
    fn separate_lines_far_apart_are_open() {
        let pts = points(&[[0.0, 0.0], [10.0, 0.0], [0.0, 5.0], [10.0, 5.0]]);
        assert_eq!(count(&[line(1, 2), line(3, 4)], &pts), Some(4));
    }

    #[test]
    fn a_line_and_arc_that_meet_again_may_close_a_region() {
        // The arc's circle (center p3, radius 5) is crossed again by the line from its start.
        let pts = points(&[[5.0, 0.0], [0.0, 5.0], [0.0, 0.0], [-5.0, 0.0]]);
        // From the arc's start straight across the circle to its far side.
        assert_eq!(count(&[arc(1, 2, 3), line(1, 4)], &pts), None);
    }

    #[test]
    fn a_line_that_stays_beside_an_arc_is_not_called_open() {
        // Tangent to a large arc and so short that its far end is still within a micrometer.
        let pts = points(&[[500.0, 0.0], [0.0, 500.0], [0.0, 0.0], [500.0, -0.5]]);
        assert_eq!(count(&[arc(1, 2, 3), line(1, 4)], &pts), None);
    }

    #[test]
    fn arcs_are_open_unless_their_circles_meet_again() {
        // Two half circles in an S, tangent where they join; then two whose circles cross.
        let pts = points(&[
            [0.0, 0.0],
            [5.0, 0.0],
            [10.0, 0.0],
            [15.0, 0.0],
            [20.0, 0.0],
            [10.0, 5.0],
            [15.0, 5.0],
        ]);
        assert_eq!(count(&[arc(1, 3, 2), arc(3, 5, 4)], &pts), Some(2));
        assert_eq!(count(&[arc(1, 3, 2), arc(3, 7, 6)], &pts), None);
    }

    #[test]
    fn a_position_that_is_no_number_proves_nothing() {
        let pts = points(&[[0.0, 0.0], [f64::NAN, 0.0]]);
        assert_eq!(count(&[line(1, 2)], &pts), None);
    }

    #[test]
    fn solid_text_beside_an_open_line_is_not_judged() {
        let mut model = json!({"sketch_entities": [{"id": "side", "sketch": "s",
            "geometry": {"kind": "line"}}]});
        let mapped = || Mapped {
            feature: 1,
            normal: [0.0, 0.0, 1.0],
            origin: [0.0; 3],
            x_dir: [1.0, 0.0, 0.0],
            y_dir: [0.0, 1.0, 0.0],
            points: points(&[[0.0, 0.0], [10.0, 0.0]]),
            point_displacement: 0.0,
            shapes: [(
                "side".to_owned(),
                sketch::Shape::Curve(Curve {
                    pieces: Vec::new(),
                    index: 0,
                    id: "l1".to_owned(),
                    kind: "line",
                    start: Some(1),
                    end: Some(2),
                    center: None,
                }),
            )]
            .into_iter()
            .collect(),
        };
        let judge = |model: &Value| {
            let mut ctx = Context::testing(model);
            ctx.sketches.insert("s".to_owned(), mapped());
            open_ends(&ctx, "s")
        };
        assert_eq!(judge(&model), Some(2));
        // Construction text is written as solid text, and its letters are closed.
        model["sketch_entities"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "label", "sketch": "s", "construction": true,
                "geometry": {"kind": "text"}}));
        assert_eq!(judge(&model), None);
    }

    #[test]
    fn a_line_running_off_an_arc_end_is_open() {
        let pts = points(&[[5.0, 0.0], [0.0, 5.0], [0.0, 0.0], [5.0, -5.0]]);
        // Tangent to the circle at the arc's start, heading away.
        assert_eq!(count(&[arc(1, 2, 3), line(1, 4)], &pts), Some(2));
    }
}
