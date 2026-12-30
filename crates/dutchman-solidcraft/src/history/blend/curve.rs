//! Elliptical and spline input edges. SolidCraft reports a rebuilt edge's ends, the point
//! halfway along it and its length, so such an edge is picked only when one rebuilt edge has
//! the input's ends, a midpoint on the input's own curve and a fitting length, and no other
//! rebuilt edge comes to the pick. SolidCraft measures an ellipse that is almost round as a
//! circle, so an edge it gives a circle is taken only where the whole ellipse lies on it.

use serde_json::Value;

use super::{add, circle_through, cross, dot, on_segment_tolerant, scale, sub, unit};
use super::{
    closest_on, distance, halfway, measured_open_arc_point, near, number, on_segment,
    rebuilt_length, same, straight, v3, Input, Segment, INPUT_ENDS, INPUT_KIND, INPUT_LENGTH,
    INPUT_MANY, NEAR, TOLERANCE, V3,
};
use crate::history::spatial;
use crate::verify::{ReplayedBodies, ReplayedCircle, ReplayedEdge};

/// How many points a curve is evaluated at to find the point halfway along it.
const SAMPLES: usize = 16384;
/// Every how many of those points are kept to tell whether another edge comes near the curve.
const KEPT: usize = 16;
/// How far, in millimeters, a stored curve's ends may lie from its edge's vertices: the
/// allowance the input samples are made with.
const END: f64 = 1e-3;
/// The least share of its curve's length a rebuilt edge's polyline may measure.
const LEAST: f64 = 0.99;
/// How many steps an elliptical arc is followed in to compare it with a circle.
const STEPS: u32 = 1024;

const NONE: &str = "its input edge midpoint cannot be proven to select exactly one rebuilt edge yet: no rebuilt edge with its midpoint lies on its elliptical or spline curve";

/// An elliptical or spline input edge.
#[derive(Clone, Debug)]
pub(super) struct Curve {
    /// The point halfway along it, which differs from its middle parameter's point where it is
    /// not symmetric.
    half: V3,
    length: f64,
    /// Points along it from one end to the other.
    path: Vec<V3>,
    /// The elliptical arc it is; `None` for a spline.
    oval: Option<Oval>,
}

/// The curve of an input edge `sample` that neither the line proof nor the arc proof takes,
/// where it is an ellipse or a spline that can be read and is not itself a line or a circle.
/// `point` is the sample's point at its middle parameter. `None` leaves those proofs' refusal.
pub(super) fn read(sample: &Value, point: V3, ends: Segment) -> Option<Curve> {
    let curve = sample.pointer("/carrier/curve")?;
    let spline = match curve.get("kind").and_then(Value::as_str) {
        Some("ellipse") if !round(curve) => false,
        Some("nurbs") => true,
        _ => return None,
    };
    let points = evaluate(sample, curve, spline)?;
    let (&first, &last) = (points.path.first()?, points.path.last()?);
    let close = |a: V3, b: V3| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= END);
    let met = (close(first, ends.0) && close(last, ends.1))
        || (close(first, ends.1) && close(last, ends.0));
    // The sample's own midpoint checks the reading of the curve.
    if !met || !near(points.middle, point) {
        return None;
    }
    // A spline that is a line or an arc, with samples their proofs refuse, stays refused.
    if spline && (is_line(&points.path, ends) || is_arc(&points.path, point, ends)) {
        return None;
    }
    let (half, length) = halfway(&points.path)?;
    let mut path: Vec<V3> = points.path.iter().copied().step_by(KEPT).collect();
    if path.last() != Some(&last) {
        path.push(last);
    }
    Some(Curve {
        half,
        length,
        path,
        oval: points.oval,
    })
}

/// Whether an ellipse's radii are the same, which makes it a circle.
fn round(curve: &Value) -> bool {
    let radius = |key: &str| number(curve.get(key));
    matches!(
        (radius("major_radius"), radius("minor_radius")),
        (Some(long), Some(short)) if (long - short).abs() <= TOLERANCE
    )
}

impl Curve {
    /// Its length, along the points it was evaluated at before they were thinned.
    pub(super) fn length(&self) -> f64 {
        self.length
    }

    /// How far `point` is from the curve.
    fn gap(&self, point: V3) -> f64 {
        self.path
            .iter()
            .zip(self.path.iter().skip(1))
            .map(|(&a, &b)| distance(point, closest_on(point, (a, b))))
            .fold(f64::INFINITY, f64::min)
    }
}

/// An elliptical arc: `center + major cos t + minor sin t` over its `range`. The two half axes
/// are square to each other.
#[derive(Clone, Debug)]
struct Oval {
    center: V3,
    major: V3,
    minor: V3,
    range: (f64, f64),
}

impl Oval {
    fn at(&self, t: f64) -> V3 {
        add(
            self.center,
            add(scale(self.major, t.cos()), scale(self.minor, t.sin())),
        )
    }

    /// Whether the whole arc lies on `circle` within [`END`], in its plane and at its radius, and
    /// the circle's measured length is that of the same way round, not of the rest of the circle.
    fn lies_on(&self, circle: &ReplayedCircle) -> bool {
        // A whole rim measured for one piece of it says nothing about which way the piece runs.
        if circle.whole {
            return false;
        }
        let Some(axis) = unit(circle.axis) else {
            return false;
        };
        let size = |v: V3| dot(v, v).sqrt();
        let offset = sub(self.center, circle.center);
        // The furthest the full ellipse comes from the circle's plane.
        let lift = dot(offset, axis).abs() + dot(self.major, axis).hypot(dot(self.minor, axis));
        let (long, short, gap) = (size(self.major), size(self.minor), size(offset));
        let longest = long.max(short);
        // With the half axes square to each other, only their difference and the distance
        // between the centers change the distance from the circle's center along the ellipse.
        let (oval, shift) = ((long * long - short * short).abs(), gap * longest);
        let (from, to) = self.range;
        let step = (to - from) / f64::from(STEPS);
        let half = step.abs() / 2.0;
        // How much further off than the point at `t` any point within half a step of it can be:
        // by the slope there, and by the most that the slope can change on the way.
        let between = |t: f64, radial: V3| {
            let along = add(scale(self.major, -t.sin()), scale(self.minor, t.cos()));
            let nearest = size(radial) - longest * half;
            let slope = (oval / 2.0 + shift) / nearest;
            let bend = (oval + shift + slope * slope) / nearest;
            let off = dot(radial, along).abs() / size(radial) * half + bend * half * half / 2.0;
            (nearest > 0.0 && off.is_finite()).then_some(off)
        };
        if !lift.is_finite() || lift > END {
            return false;
        }
        let mut turn = 0.0;
        let mut last: Option<V3> = None;
        for i in 0..=STEPS {
            let t = from + step * f64::from(i);
            let radial = sub(self.at(t), circle.center);
            let off = (size(radial) - circle.radius).abs();
            if !between(t, radial).is_some_and(|more| off + more <= END) {
                return false;
            }
            if let Some(last) = last {
                turn += dot(cross(last, radial), axis).atan2(dot(last, radial));
            }
            last = Some(radial);
        }
        // Each end of the arc may lie END off the rebuilt edge's along every axis.
        (circle.radius * turn.abs() - circle.length).abs() <= 4.0 * END
    }
}

struct Evaluated {
    path: Vec<V3>,
    /// The point at the middle parameter.
    middle: V3,
    oval: Option<Oval>,
}

fn evaluate(sample: &Value, curve: &Value, spline: bool) -> Option<Evaluated> {
    let range = sample.pointer("/carrier/range")?.as_array()?;
    let [a, b] = range.as_slice() else {
        return None;
    };
    let (a, b) = (number(Some(a))?, number(Some(b))?);
    if !a.is_finite() || !b.is_finite() || b <= a {
        return None;
    }
    let mid = a * 0.5 + b * 0.5;
    if spline {
        let (path, middle) = spatial::nurbs_between(curve, a, b, mid, SAMPLES)?;
        return Some(Evaluated {
            path,
            middle,
            oval: None,
        });
    }
    if b - a > std::f64::consts::TAU {
        return None;
    }
    let center = v3(curve.get("center"))?;
    let axis = unit(v3(curve.get("axis"))?)?;
    let major = unit(v3(curve.get("major_direction"))?)?;
    let minor = cross(axis, major);
    let radius = |key: &str| number(curve.get(key)).filter(|r| r.is_finite() && *r > TOLERANCE);
    let (long, short) = (radius("major_radius")?, radius("minor_radius")?);
    let at = |t: f64| {
        add(
            center,
            add(scale(major, long * t.cos()), scale(minor, short * t.sin())),
        )
    };
    Some(Evaluated {
        path: (0..=SAMPLES)
            .map(|i| at(a + (b - a) * i as f64 / SAMPLES as f64))
            .collect(),
        middle: at(mid),
        oval: Some(Oval {
            center,
            major: scale(major, long),
            minor: scale(minor, short),
            range: (a, b),
        }),
    })
}

fn is_line(path: &[V3], ends: Segment) -> bool {
    path.iter()
        .all(|&p| distance(p, closest_on(p, ends)) <= END)
}

fn is_arc(path: &[V3], point: V3, ends: Segment) -> bool {
    let Some((center, normal)) = circle_through(point, ends) else {
        return false;
    };
    let radius = distance(point, center);
    path.iter().all(|&p| {
        dot(sub(p, center), normal).abs() <= END && (distance(p, center) - radius).abs() <= END
    })
}

/// Every rebuilt edge with its body and edge indices.
fn every(bodies: &ReplayedBodies) -> impl Iterator<Item = (usize, usize, &ReplayedEdge)> {
    bodies
        .iter()
        .enumerate()
        .flat_map(|(b, (_, edges))| edges.iter().enumerate().map(move |(e, edge)| (b, e, edge)))
}

/// The one rebuilt edge that is `input`, as its body and edge indices.
pub(super) fn select(
    input: &Input,
    curve: &Curve,
    bodies: &ReplayedBodies,
) -> Result<(usize, usize), String> {
    let middles: Vec<_> = every(bodies)
        .filter(|(_, _, edge)| {
            !straight(edge) && (near(edge.mid, input.point) || near(edge.mid, curve.half))
        })
        .collect();
    if middles.is_empty() {
        return Err(NONE.to_owned());
    }
    let ended = |edge: &ReplayedEdge| {
        let close = |a: V3, b: V3| {
            a.iter()
                .zip(b)
                .all(|(a, b)| (a - b).abs() <= TOLERANCE + input.slack)
        };
        let (start, end) = input.ends;
        same(input.ends, (edge.start, edge.end))
            || (close(start, edge.start) && close(end, edge.end))
            || (close(start, edge.end) && close(end, edge.start))
    };
    let mut found = middles.into_iter().filter(|(_, _, edge)| ended(edge));
    let (b, e, edge) = found.next().ok_or(INPUT_ENDS)?;
    if found.next().is_some() {
        return Err(INPUT_MANY.to_owned());
    }
    let on_circle = |circle| curve.oval.as_ref().is_some_and(|oval| oval.lies_on(circle));
    if edge
        .circle
        .as_ref()
        .is_some_and(|circle| !on_circle(circle))
    {
        return Err(INPUT_KIND.to_owned());
    }
    if !rebuilt_length(edge, input, input.slack) || edge.length < LEAST * input.length {
        return Err(INPUT_LENGTH.to_owned());
    }
    // SolidCraft takes the edge nearest the pick: no other may reach it, or lie along the
    // curve.
    let point = input.point;
    let other = every(bodies).any(|(ob, oe, other)| {
        (ob, oe) != (b, e)
            && if straight(other) {
                on_segment(point, (other.start, other.end))
                    || on_segment_tolerant(curve.half, (other.start, other.end))
                    || curve.gap(other.mid) <= NEAR
            } else {
                [other.start, other.mid, other.end]
                    .into_iter()
                    .any(|at| distance(at, point) <= NEAR)
                    || measured_open_arc_point(point, other)
                    || curve.gap(other.mid) <= NEAR
            }
    });
    if other {
        return Err(INPUT_MANY.to_owned());
    }
    Ok((b, e))
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::{Input, V3};
    use crate::history::Context;
    use crate::verify::{ReplayedBodies, ReplayedCircle, ReplayedEdge};

    fn xyz([x, y, z]: V3) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    /// The input edge the mapping reads for one stored sample with `carrier`.
    fn input(
        ends: (V3, V3),
        point: V3,
        tangent: V3,
        curve: Value,
        range: [f64; 2],
    ) -> Result<Input, String> {
        carried(
            ends,
            point,
            tangent,
            json!({"curve": curve, "range": range}),
        )
    }

    fn carried(ends: (V3, V3), point: V3, tangent: V3, carrier: Value) -> Result<Input, String> {
        let model = json!({"feature_input_topologies": [{"id": "st", "input_of": "f",
            "edges": ["e"], "bodies": [], "faces": [], "vertices": [],
            "edge_geometry": [{"edge": "e", "start": xyz(ends.0), "end": xyz(ends.1),
                "interior": xyz(point), "tangent": xyz(tangent), "faces": [],
                "carrier": carrier}]}]});
        let ctx = Context::testing(&model);
        let selection = json!({"value": {"state": "st", "edges": ["e"]}});
        let (mut inputs, _) = super::super::historical(&json!({"id": "f"}), &selection, &ctx)?;
        Ok(inputs.remove(0))
    }

    /// A quarter of an ellipse with semiaxes 5 and 3.
    fn ellipse() -> Input {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        input(
            ([5.0, 0.0, 0.0], [0.0, 3.0, 0.0]),
            [5.0 * h, 3.0 * h, 0.0],
            [-5.0 * h, 3.0 * h, 0.0],
            json!({"kind": "ellipse", "center": xyz([0.0; 3]), "axis": xyz([0.0, 0.0, 1.0]),
                "major_direction": xyz([1.0, 0.0, 0.0]), "major_radius": 5.0,
                "minor_radius": 3.0}),
            [0.0, std::f64::consts::FRAC_PI_2],
        )
        .unwrap()
    }

    /// A lopsided quadratic, whose point at the middle parameter is not halfway along it.
    fn spline_carrier() -> Value {
        json!({"kind": "nurbs", "degree": 2, "knots": [0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            "poles": {"kind": "polynomial",
                "points": [xyz([0.0; 3]), xyz([2.0, 6.0, 0.0]), xyz([10.0, 0.0, 0.0])]},
            "periodic": false})
    }

    fn spline() -> Input {
        input(
            ([0.0; 3], [10.0, 0.0, 0.0]),
            [3.5, 3.0, 0.0],
            [1.0, 0.0, 0.0],
            spline_carrier(),
            [0.0, 1.0],
        )
        .unwrap()
    }

    fn rebuilt(input: &Input, mid: V3) -> ReplayedEdge {
        ReplayedEdge {
            start: input.ends.0,
            end: input.ends.1,
            mid,
            length: input.length - 1e-4,
            name: String::new(),
            index: None,
            circle: None,
        }
    }

    fn select(input: &Input, bodies: &ReplayedBodies) -> Result<(usize, usize), String> {
        super::select(input, input.curve.as_ref().unwrap(), bodies)
    }

    #[test]
    fn an_ellipse_arc_and_a_spline_edge_are_picked_on_their_curves() {
        for input in [ellipse(), spline()] {
            assert!(!input.straight);
            let half = input.curve.as_ref().unwrap().half;
            for mid in [input.point, half] {
                let bodies = vec![("Part".to_owned(), vec![rebuilt(&input, mid)])];
                assert_eq!(select(&input, &bodies), Ok((0, 0)));
            }
        }
        let spline = spline();
        let half = spline.curve.as_ref().unwrap().half;
        assert!(!super::near(half, spline.point));
    }

    #[test]
    fn two_edges_at_the_pick_are_refused() {
        for input in [ellipse(), spline()] {
            let edge = rebuilt(&input, input.point);
            let twice = vec![
                ("Part".to_owned(), vec![edge.clone()]),
                ("Copy".to_owned(), vec![edge.clone()]),
            ];
            assert_eq!(select(&input, &twice), Err(super::INPUT_MANY.to_owned()));
            // A straight edge of another body crossing the pick.
            let [x, y, z] = input.point;
            let crossing = ReplayedEdge {
                start: [x, y, z - 1.0],
                end: [x, y, z + 1.0],
                mid: input.point,
                length: 2.0,
                name: String::new(),
                index: None,
                circle: None,
            };
            let crossed = vec![
                ("Part".to_owned(), vec![edge]),
                ("Pin".to_owned(), vec![crossing]),
            ];
            assert_eq!(select(&input, &crossed), Err(super::INPUT_MANY.to_owned()));
        }
    }

    /// A quarter of the ellipse a plane cuts from a cylinder of radius 4 when it leans `lean`
    /// degrees from square to it.
    fn leaning(lean: f64) -> Input {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let long = 4.0 / lean.to_radians().cos();
        input(
            ([long, 0.0, 0.0], [0.0, 4.0, 0.0]),
            [long * h, 4.0 * h, 0.0],
            [-long * h, 4.0 * h, 0.0],
            json!({"kind": "ellipse", "center": xyz([0.0; 3]), "axis": xyz([0.0, 0.0, 1.0]),
                "major_direction": xyz([1.0, 0.0, 0.0]), "major_radius": long,
                "minor_radius": 4.0}),
            [0.0, std::f64::consts::FRAC_PI_2],
        )
        .unwrap()
    }

    /// The circle SolidCraft measures for an edge that is almost round: through its ends and
    /// its middle.
    fn measured(input: &Input) -> ReplayedCircle {
        let (center, axis) = super::circle_through(input.point, input.ends).unwrap();
        let radius = super::distance(input.point, center);
        let half = |end: V3| 2.0 * (super::distance(end, input.point) / (2.0 * radius)).asin();
        ReplayedCircle {
            center,
            axis,
            radius,
            length: radius * (half(input.ends.0) + half(input.ends.1)),
            whole: false,
        }
    }

    fn round(input: &Input, circle: ReplayedCircle) -> ReplayedEdge {
        ReplayedEdge {
            circle: Some(circle),
            ..rebuilt(input, input.point)
        }
    }

    fn part(edges: Vec<ReplayedEdge>) -> ReplayedBodies {
        vec![("Part".to_owned(), edges)]
    }

    #[test]
    fn an_almost_round_ellipse_is_picked_on_the_circle_measured_for_it() {
        let input = leaning(2.0);
        assert!(input.curve.is_some());
        let circle = measured(&input);
        let edge = round(&input, circle.clone());
        assert_eq!(select(&input, &part(vec![edge.clone()])), Ok((0, 0)));
        // The edge and its circle's axis may each run the other way.
        let back = ReplayedEdge {
            start: edge.end,
            end: edge.start,
            circle: Some(ReplayedCircle {
                axis: circle.axis.map(|part| -part),
                ..circle
            }),
            ..edge
        };
        assert_eq!(select(&input, &part(vec![back])), Ok((0, 0)));
    }

    /// A short arc around the end of an ellipse that is far from round is still almost an arc of
    /// a circle, though of one with another center.
    #[test]
    fn a_short_arc_of_an_oval_is_picked_on_the_circle_measured_for_it() {
        // Away from the end of an axis, where the proof for circles takes the arc already.
        let (middle, reach) = (0.2, 0.05);
        for (long, short) in [(106.418, 100.0), (28.28, 20.0)] {
            let at = |t: f64| [long * f64::cos(t), short * f64::sin(t), 0.0];
            let input = input(
                (at(middle - reach), at(middle + reach)),
                at(middle),
                [-long * f64::sin(middle), short * f64::cos(middle), 0.0],
                json!({"kind": "ellipse", "center": xyz([0.0; 3]), "axis": xyz([0.0, 0.0, 1.0]),
                    "major_direction": xyz([1.0, 0.0, 0.0]), "major_radius": long,
                    "minor_radius": short}),
                [middle - reach, middle + reach],
            )
            .unwrap();
            let edge = round(&input, measured(&input));
            assert_eq!(select(&input, &part(vec![edge])), Ok((0, 0)), "{long}");
        }
    }

    #[test]
    fn a_circle_the_whole_curve_does_not_lie_on_is_another_kind_of_curve() {
        let kind = || Err(super::INPUT_KIND.to_owned());
        // Each passes through the curve's ends and middle; the curve leaves it in between.
        for input in [leaning(6.0), ellipse(), spline()] {
            let edge = round(&input, measured(&input));
            assert_eq!(select(&input, &part(vec![edge])), kind());
        }
        let input = leaning(2.0);
        let circle = measured(&input);
        let [x, y, z] = circle.center;
        let rest = std::f64::consts::TAU * circle.radius - circle.length;
        for wrong in [
            ReplayedCircle {
                radius: circle.radius + 2e-3,
                ..circle.clone()
            },
            ReplayedCircle {
                center: [x, y, z + 2e-3],
                ..circle.clone()
            },
            ReplayedCircle {
                axis: [1e-3, 0.0, 1.0],
                ..circle.clone()
            },
            // The rest of the circle, between the same ends.
            ReplayedCircle {
                length: rest,
                ..circle.clone()
            },
            ReplayedCircle {
                whole: true,
                ..circle.clone()
            },
        ] {
            let edge = round(&input, wrong);
            assert_eq!(select(&input, &part(vec![edge])), kind());
        }
    }

    #[test]
    fn an_almost_round_edge_keeps_the_other_checks() {
        let input = leaning(2.0);
        let edge = round(&input, measured(&input));
        let mut ends = edge.clone();
        ends.end[1] += 0.01;
        assert_eq!(
            select(&input, &part(vec![ends])),
            Err(super::INPUT_ENDS.to_owned())
        );
        let mut middle = edge.clone();
        middle.mid[0] += 0.01;
        assert_eq!(
            select(&input, &part(vec![middle])),
            Err(super::NONE.to_owned())
        );
        let mut length = edge.clone();
        length.length *= 1.01;
        assert_eq!(
            select(&input, &part(vec![length])),
            Err(super::INPUT_LENGTH.to_owned())
        );
        // The same edge twice, and another one whose middle lies beside the curve.
        let mut beside = edge.clone();
        beside.mid[2] += 5e-3;
        for other in [edge.clone(), beside] {
            assert_eq!(
                select(&input, &part(vec![edge.clone(), other])),
                Err(super::INPUT_MANY.to_owned())
            );
        }
    }

    #[test]
    fn a_chamfer_that_needs_square_faces_stays_refused_on_an_almost_round_edge() {
        let input = leaning(2.0);
        let bodies = part(vec![round(&input, measured(&input))]);
        let mut pending = super::super::tests::proof(vec![input]);
        assert!(super::super::prove(&pending, &bodies, &[]).is_ok());
        pending.angle_chamfer = true;
        assert_eq!(
            super::super::prove(&pending, &bodies, &[]).unwrap_err(),
            super::super::SQUARE
        );
        pending.angle_chamfer = false;
        pending.offset_chamfer = true;
        assert_eq!(
            super::super::prove(&pending, &bodies, &[]).unwrap_err(),
            super::super::OFFSET_SQUARE
        );
    }

    /// A quarter of the unit circle as a rational spline with `weight` on its middle pole.
    fn quarter(weight: f64) -> Value {
        let pole = |point: V3, weight: f64| json!({"point": xyz(point), "weight": weight});
        json!({"kind": "nurbs", "degree": 2,
            "knots": [0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            "poles": {"kind": "rational", "points": [pole([1.0, 0.0, 0.0], 1.0),
                pole([1.0, 1.0, 0.0], weight), pole([0.0, 1.0, 0.0], 1.0)]},
            "periodic": false})
    }

    /// The quarter's samples, as the source states them for a true arc.
    fn sampled_quarter(carrier: Value) -> Input {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        carried(
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            [h, h, 0.0],
            [-h, h, 0.0],
            carrier,
        )
        .unwrap()
    }

    #[test]
    fn lines_and_arcs_keep_their_own_proofs_whatever_their_carrier() {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        // A straight edge with a spline carrier that states no range.
        let line = carried(
            ([0.0; 3], [10.0, 0.0, 0.0]),
            [5.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            json!({"curve": spline_carrier()}),
        )
        .unwrap();
        assert!(line.straight && line.curve.is_none());
        // An exact arc spline, one slightly off its arc, and an ellipse with equal radii.
        let circle = json!({"kind": "ellipse", "center": xyz([0.0; 3]),
            "axis": xyz([0.0, 0.0, 1.0]), "major_direction": xyz([1.0, 0.0, 0.0]),
            "major_radius": 1.0, "minor_radius": 1.0});
        for carrier in [
            json!({"curve": quarter(h), "range": [0.0, 1.0]}),
            json!({"curve": quarter(h * 1.02), "range": [0.0, 1.0]}),
            json!({"curve": circle, "range": [0.0, std::f64::consts::FRAC_PI_2]}),
        ] {
            let arc = sampled_quarter(carrier);
            assert!(!arc.straight && arc.curve.is_none());
            assert!((arc.length - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        }
    }

    #[test]
    fn a_curve_that_cannot_be_read_keeps_the_arc_proofs_refusal() {
        // A range beyond the spline's knots.
        let why = input(
            ([0.0; 3], [10.0, 0.0, 0.0]),
            [3.5, 3.0, 0.0],
            [1.0, 0.0, 0.0],
            spline_carrier(),
            [0.0, 2.0],
        )
        .unwrap_err();
        assert!(why.contains("other than circular arcs"), "{why}");
    }
}
