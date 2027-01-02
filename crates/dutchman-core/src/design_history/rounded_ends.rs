//! Curve ends that miss each other by rounding only. The source closes its profiles with a
//! tolerance of its own; ends within it are one point there, and here only when no other end
//! could be meant.
use super::{near, text, within, EPS, P};
use serde_json::Value;

/// The pieces of a boundary, each with its start and its end, or why its ends are not decided.
type Joined = Result<Vec<(Value, P, P)>, String>;

/// No source tolerance above this is used, in millimeters. The writer joins sketch points up to
/// this far apart.
const WIDEST: f64 = 1e-4;
/// The widest gap, in millimeters, between two ends of a stated boundary that rounding leaves,
/// whatever tolerance the source states.
const GAP: f64 = 10. * EPS;
/// [`GAP`] between Fusion curves: Fusion joins sketch curves within this, so a boundary it states
/// as closed can hold such gaps also where the document's tolerance was not read.
const FUSION_GAP: f64 = 100. * EPS;

/// The tolerance to join ends with, for a source that states `linear`.
pub(in super::super) fn joining(linear: f64) -> f64 {
    if linear.is_finite() && linear <= WIDEST {
        linear.max(EPS)
    } else {
        EPS
    }
}

/// The widest gap that rounding leaves between the pieces of `uses`.
fn widest_gap(uses: &[(Value, P, P)]) -> f64 {
    let fusion = uses
        .iter()
        .all(|(row, ..)| text(row, "entity").is_some_and(|id| id.starts_with("f3d:")));
    if fusion {
        FUSION_GAP
    } else {
        GAP
    }
}

/// The uses with every open end moved onto the one other open end within `tolerance`, or within
/// [`widest_gap`] where that is wider. `None` when there is nothing to join, and a reason when it
/// is not decided which ends meet.
pub(super) fn join(uses: &[(Value, P, P)], tolerance: f64) -> Option<Joined> {
    let tolerance = tolerance.max(widest_gap(uses));
    // The start of each use and then its end.
    let ends: Vec<P> = uses.iter().flat_map(|(_, a, b)| [*a, *b]).collect();
    let others = |i: usize, p: P, reach: f64| {
        ends.iter()
            .enumerate()
            .filter(move |(j, q)| *j != i && within(**q, p, reach))
            .map(|(j, _)| j)
    };
    let mut moved = ends.clone();
    let mut joined = false;
    for (i, p) in ends.iter().enumerate() {
        if ends.iter().enumerate().any(|(j, q)| j != i && near(*q, *p)) {
            continue;
        }
        let mut candidates = others(i, *p, tolerance);
        let other = candidates.next()?;
        // The two ends of one curve: whether the source closes it on itself is not stated, and
        // the curve that is written would stay open.
        if other / 2 == i / 2 {
            return None;
        }
        // The other end must see only this one as well.
        let (q, mut back) = (
            *ends.get(other)?,
            others(other, *ends.get(other)?, tolerance),
        );
        if candidates.next().is_some() || back.next() != Some(i) || back.next().is_some() {
            return Some(Err(format!(
                "more than two curve ends lie within {tolerance} mm of each other, so which of them meet is not decided; join the sketch curves at their ends"
            )));
        }
        *moved.get_mut(i)? = ((p.0 + q.0) / 2., (p.1 + q.1) / 2.);
        joined = true;
    }
    let pairs = uses.iter().zip(moved.as_chunks::<2>().0);
    joined.then(|| {
        Ok(pairs
            .map(|((row, _, _), [a, b])| (row.clone(), *a, *b))
            .collect())
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::{loops_named, ring, ring_within, whole_ring_within, Loops};
    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn line(a: P, b: P) -> Value {
        json!({"kind":"line","start":{"u":a.0,"v":a.1},"end":{"u":b.0,"v":b.1}})
    }
    fn sketch(curves: Vec<(&str, Value)>) -> (Value, BTreeMap<String, Value>) {
        let boundary = json!(curves
            .iter()
            .map(|(id, _)| json!({"entity":id}))
            .collect::<Vec<_>>());
        let curves = curves
            .into_iter()
            .map(|(id, curve)| (id.to_owned(), curve))
            .collect();
        (boundary, curves)
    }
    /// A square of side 10 whose first side ends `gap` before the second one starts.
    fn square(gap: f64) -> Vec<(&'static str, Value)> {
        vec![
            ("bottom", line((0., 0.), (10. - gap, 0.))),
            ("right", line((10., 0.), (10., 10.))),
            ("top", line((10., 10.), (0., 10.))),
            ("left", line((0., 10.), (0., 0.))),
        ]
    }

    #[test]
    fn ends_within_the_source_tolerance_are_one_point() {
        let (boundary, curves) = sketch(square(6e-6));
        let closed = ring_within(&boundary, &curves, 1e-5).unwrap();
        assert_eq!(closed.as_array().unwrap().len(), 4);
        // The curves stay as they are: every side is used from its start to its end.
        for row in closed.as_array().unwrap() {
            assert_eq!(row["interval"], json!([0., 1.]));
        }
        let whole = whole_ring_within(&boundary, &curves, false, 1e-5).unwrap();
        assert_eq!(whole.as_array().unwrap().len(), 4);
        // The same gap is open for a source with a smaller tolerance, and for a reader that
        // was given none.
        for refused in [
            ring_within(&boundary, &curves, 5e-6),
            ring(&boundary, &curves),
        ] {
            assert!(refused.unwrap_err().contains("not uniquely closed"));
        }
        let (boundary, wide) = sketch(square(2e-5));
        assert!(ring_within(&boundary, &wide, 1e-5).is_err());
    }

    #[test]
    fn an_end_with_two_candidates_is_not_joined() {
        // A second side starts 4e-6 mm above the first one, on the other side of the gap.
        let mut curves = square(6e-6);
        curves.push(("extra", line((10., 4e-6), (20., 5.))));
        curves.push(("back", line((20., 5.), (10., 10.))));
        let (boundary, curves) = sketch(curves);
        let error = ring_within(&boundary, &curves, 1e-5).unwrap_err();
        assert!(error.contains("more than two curve ends"), "{error}");
        // Two ends that already meet and a third one beside them.
        let mut curves = square(0.);
        curves.push(("extra", line((10. - 6e-6, 0.), (20., 5.))));
        let (boundary, curves) = sketch(curves);
        assert!(ring_within(&boundary, &curves, 1e-5).is_err());
    }

    #[test]
    fn stated_ends_beside_their_curve_are_taken_within_the_source_tolerance() {
        // The source states the corner 6e-6 mm beside the second side.
        let (_, curves) = sketch(square(0.));
        let stated = |id: &str, from: P, to: P| {
            json!({"entity":id,"fragment":{"index":0,"count":1,
                "ends":[{"u":from.0,"v":from.1},{"u":to.0,"v":to.1}]}})
        };
        let boundary = json!([
            stated("bottom", (0., 0.), (10., 0.)),
            stated("right", (10., 0.), (10. - 6e-6, 10.)),
            stated("top", (10., 10.), (0., 10.)),
            stated("left", (0., 10.), (0., 0.))
        ]);
        assert!(ring_within(&boundary, &curves, 1e-5).is_ok());
        assert!(ring(&boundary, &curves)
            .unwrap_err()
            .contains("do not lie on their carrier"));
    }

    #[test]
    fn a_line_that_ends_just_beside_a_side_divides_it() {
        // The divider stops 6e-6 mm short of the bottom, or runs 6e-6 mm past it.
        for end in [6e-6, -6e-6] {
            let mut curves = square(0.);
            curves.push(("divider", line((4., end), (4., 10.))));
            let (_, curves) = sketch(curves);
            let piece =
                |id: &str, k: u32, n: u32| json!({"entity":id,"fragment":{"index":k,"count":n}});
            let left = json!([
                piece("bottom", 0, 2),
                piece("divider", 0, 1),
                piece("top", 1, 2),
                piece("left", 0, 1)
            ]);
            let resolved = ring_within(&left, &curves, 1e-5).unwrap();
            assert_eq!(resolved.as_array().unwrap().len(), 4);
            let cut = resolved[0]["interval"][1].as_f64().unwrap();
            assert!((cut - 0.4).abs() < 1e-9);
            assert_eq!(resolved[1]["interval"], json!([0., 1.]));
            // Without the tolerance the counts differ, and a third piece is never made up.
            assert!(ring(&left, &curves).is_err());
            let wrong = json!([piece("bottom", 0, 3)]);
            assert!(ring_within(&wrong, &curves, 1e-5)
                .unwrap_err()
                .contains("the source divides this curve at 2 points"));
        }
    }

    #[test]
    fn a_rounded_corner_closes_an_outline_with_a_hole() {
        let mut curves = square(6e-6);
        curves.push((
            "hole",
            json!({"kind":"circle","center":{"u":5.,"v":5.},"radius":2.}),
        ));
        let (boundary, curves) = sketch(curves);
        let read = |tolerance| loops_named(&boundary, &curves, &BTreeMap::new(), tolerance);
        let Loops::Holed { outer, holes } = read(1e-5).unwrap() else {
            panic!("one region with a hole")
        };
        assert_eq!(outer.as_array().unwrap().len(), 4);
        assert_eq!(holes.len(), 1);
        assert_eq!(holes[0][0]["entity"], "hole");
        assert!(read(EPS).unwrap_err().contains("not uniquely closed"));
    }

    #[test]
    fn a_curve_does_not_close_on_itself_by_rounding() {
        let nearly_round = json!({"kind":"arc","center":{"u":0.,"v":0.},"radius":10.,
            "start_angle":0.,"end_angle":std::f64::consts::TAU - 5e-7});
        for alone in [line((0., 0.), (5e-6, 0.)), nearly_round] {
            let (boundary, curves) = sketch(vec![("alone", alone)]);
            assert!(ring_within(&boundary, &curves, 1e-5)
                .unwrap_err()
                .contains("not uniquely closed"));
        }
    }

    #[test]
    fn sides_that_run_together_close_at_a_rounded_corner() {
        let mut curves = square(0.);
        curves[0] = ("bottom", line((0., 0.), (6., 0.)));
        curves.push(("rest", line((4., 0.), (10. - 6e-6, 0.))));
        let (boundary, curves) = sketch(curves);
        let closed = ring_within(&boundary, &curves, 1e-5).unwrap();
        // The bottom is used from 0 to 4, from 4 to 6 once, and from 6 on.
        assert_eq!(closed.as_array().unwrap().len(), 6);
        assert!(ring(&boundary, &curves)
            .unwrap_err()
            .contains("run along one stretch"));
    }

    /// v = 2u - u² over the line from (0, 0) to (2, 0), and a line up from (1, 0) to its top.
    fn hill(top: f64) -> BTreeMap<String, Value> {
        let hill = json!({"kind":"nurbs","curve":{"degree":2,"periodic":false,
            "knots":[0.,0.,0.,1.,1.,1.],"poles":{"kind":"polynomial","points":[
                {"u":0.,"v":0.},{"u":1.,"v":2.},{"u":2.,"v":0.}]}}});
        sketch(vec![
            ("hill", hill),
            ("base", line((0., 0.), (2., 0.))),
            ("up", line((1., 0.), (1., top))),
        ])
        .1
    }

    #[test]
    fn a_line_that_ends_just_beside_a_spline_divides_it() {
        let piece =
            |id: &str, k: u32, n: u32| json!({"entity":id,"fragment":{"index":k,"count":n}});
        let left = json!([piece("hill", 0, 2), piece("up", 0, 1), piece("base", 0, 2)]);
        for off in [-6e-6, 6e-6] {
            let curves = hill(1. + off);
            let closed = ring_within(&left, &curves, 1e-5).unwrap();
            assert_eq!(closed.as_array().unwrap().len(), 3);
            assert!((closed[0]["interval"][1].as_f64().unwrap() - 0.5).abs() < 1e-6);
            assert!(ring(&left, &curves)
                .unwrap_err()
                .contains("the source divides this curve"));
        }
        // Farther away than the source rounds, the line does not reach the spline.
        assert!(ring_within(&left, &hill(1. - 1e-4), 1e-5).is_err());
    }

    #[test]
    fn a_stated_end_beside_a_spline_is_taken_within_the_source_tolerance() {
        let curves = hill(1.);
        let left = |off: f64| {
            json!([
                {"entity":"hill","fragment":{"index":0,"count":2,
                    "ends":[{"u":0.,"v":0.},{"u":1.,"v":1. + off}]}},
                {"entity":"up","fragment":{"index":0,"count":1}},
                {"entity":"base","fragment":{"index":0,"count":2}}
            ])
        };
        let closed = ring_within(&left(6e-6), &curves, 1e-5).unwrap();
        assert!((closed[0]["interval"][1].as_f64().unwrap() - 0.5).abs() < 1e-6);
        for (off, tolerance) in [(6e-6, EPS), (3e-5, 1e-5)] {
            assert!(ring_within(&left(off), &curves, tolerance)
                .unwrap_err()
                .contains("do not lie on their carrier"));
        }
    }

    #[test]
    fn only_a_fine_source_tolerance_joins_ends() {
        assert_eq!(joining(1e-5), 1e-5);
        assert_eq!(joining(1e-9), EPS);
        for unusable in [0.01, f64::INFINITY, f64::NAN] {
            assert_eq!(joining(unusable), EPS);
        }
    }
}
