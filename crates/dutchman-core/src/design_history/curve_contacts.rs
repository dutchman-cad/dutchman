//! Where two sketch curves meet, each contact once: a crossing, a touch, or an end of one curve
//! on the other. Boxes come first, so curves that are far apart cost almost nothing.
use super::spline_cuts::{meet, Met, UNDECIDED};
use super::{dot, intersections, near, sub, within, Curve, Ellipse, EPS, P};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// A point where another curve of the sketch cuts a curve.
#[derive(Clone, Copy, Debug)]
pub(super) struct Cut {
    pub(super) at: P,
    /// Whether a spline takes part.
    pub(super) spline: bool,
    /// This crossing and the next one are one touch within the sketch tolerance: its middle.
    pub(super) touch: Option<P>,
}

/// A box around a curve, wide enough for every contact the exact comparison accepts.
#[derive(Clone, Copy, Debug)]
pub(super) struct Area {
    low: P,
    high: P,
}
impl Area {
    pub(super) fn of(curve: Curve) -> Self {
        let (a, b) = curve.bounds();
        let mut points = vec![curve.at(a), curve.at(b)];
        match curve {
            Curve::Line(..) => {}
            Curve::Round(c, r, ..) => {
                // The extremes of an arc are its ends and the quarter turns it passes.
                let first = (a / FRAC_PI_2).ceil();
                for k in 0..=4 {
                    let turn = (first + f64::from(k)) * FRAC_PI_2;
                    if turn <= b {
                        points.push((c.0 + r * turn.cos(), c.1 + r * turn.sin()));
                    }
                }
            }
            Curve::Oval(e) => {
                let (c, r) = (e.center, e.radii.0);
                points.extend([(c.0 - r, c.1 - r), (c.0 + r, c.1 + r)]);
            }
            Curve::Spline(path, ..) => points.extend(<[P; 2]>::from(path.reach())),
        }
        let (low, high) = points.iter().fold(
            (
                (f64::INFINITY, f64::INFINITY),
                (f64::NEG_INFINITY, f64::NEG_INFINITY),
            ),
            |(low, high), p| {
                (
                    (low.0.min(p.0), low.1.min(p.1)),
                    (high.0.max(p.0), high.1.max(p.1)),
                )
            },
        );
        // The range of a line is compared as a share of its length, so the slack grows with it.
        let size = (high.0 - low.0).hypot(high.1 - low.1);
        let slack = 4. * EPS * (1. + size);
        Self {
            low: (low.0 - slack, low.1 - slack),
            high: (high.0 + slack, high.1 + slack),
        }
    }

    /// The box with this much more room on every side.
    pub(super) fn wider(&self, room: f64) -> Self {
        Self {
            low: (self.low.0 - room, self.low.1 - room),
            high: (self.high.0 + room, self.high.1 + room),
        }
    }

    /// Whether the boxes share nothing. A box that is not measurable is never apart.
    pub(super) fn apart(&self, other: &Self) -> bool {
        self.low.0 > other.high.0
            || other.low.0 > self.high.0
            || self.low.1 > other.high.1
            || other.low.1 > self.high.1
    }
}

fn ends(curve: Curve) -> Vec<P> {
    if curve.closed() {
        return vec![];
    }
    let (a, b) = curve.bounds();
    vec![curve.at(a), curve.at(b)]
}

/// Whether a point lies on a bounded curve, its ends included.
fn on(curve: Curve, p: P, reach: f64) -> bool {
    ends(curve).iter().any(|end| within(*end, p, reach))
        || curve
            .parameter(p)
            .is_some_and(|t| within(curve.at(t), p, reach))
}

/// The most a line, arc or ellipse bends, as one over a radius.
fn bend(curve: Curve) -> f64 {
    match curve {
        Curve::Round(_, r, ..) => 1. / r,
        Curve::Oval(e) => e.radii.0 / (e.radii.1 * e.radii.1),
        Curve::Line(..) | Curve::Spline(..) => 0.,
    }
}

/// Two curves that both pass through two points this far apart part by at most an eighth of
/// their bend times the square of that distance in between. Below the tolerance the two points
/// are one contact.
fn one_contact(p: P, q: P, bend: f64) -> bool {
    let d = sub(p, q);
    dot(d, d) * bend <= 8. * EPS
}

/// Every point where two bounded curves meet.
pub(super) fn contacts(c: Curve, d: Curve, budget: &mut usize) -> Result<Vec<Cut>, String> {
    let plain = |at: P| Cut {
        at,
        spline: false,
        touch: None,
    };
    if matches!(c, Curve::Spline(..)) || matches!(d, Curve::Spline(..)) {
        let (one, two) = (c.path()?, d.path()?);
        let met = meet(one.as_ref(), two.as_ref(), budget)?;
        return Ok(met
            .into_iter()
            .map(|Met { at, touch }| Cut {
                at,
                spline: true,
                touch,
            })
            .collect());
    }
    // Curves on one carrier have no crossing: the ends of each cut the other.
    if let Some(cut) = c.cut_ends(d) {
        return Ok(cut
            .into_iter()
            .chain(ends(c))
            .filter(|p| on(c, *p, 4. * EPS) && on(d, *p, 4. * EPS))
            .map(plain)
            .collect());
    }
    let bend = bend(c) + bend(d);
    let mut ended: Vec<P> = ends(c)
        .into_iter()
        .filter(|p| on(d, *p, EPS))
        .chain(ends(d).into_iter().filter(|p| on(c, *p, EPS)))
        .collect();
    let mut points = intersections(c, d)?;
    points.retain(|p| c.parameter(*p).is_some() && d.parameter(*p).is_some());
    // Where a curve runs in on the other one without a corner, rounding puts the computed
    // crossing beside the end. The end is where the sketch says they meet.
    points.retain(|p| !ended.iter().any(|end| one_contact(*end, *p, bend)));
    ended.dedup_by(|p, q| near(*p, *q));
    let twin = |i: usize, p: P| {
        let mut others = points
            .iter()
            .enumerate()
            .filter(|(j, q)| *j != i && bend > 0. && one_contact(p, **q, bend));
        let (_, q) = others.next()?;
        others
            .next()
            .is_none()
            .then_some(((p.0 + q.0) / 2., (p.1 + q.1) / 2.))
    };
    let mut cuts: Vec<Cut> = points
        .iter()
        .enumerate()
        .map(|(i, p)| Cut {
            touch: twin(i, *p),
            ..plain(*p)
        })
        .collect();
    cuts.extend(ended.into_iter().map(plain));
    Ok(cuts)
}

/// The same cuts with each touch that rounding turned into two crossings as the one point it
/// can stand for.
pub(super) fn as_touches(cuts: &[Cut]) -> Vec<Cut> {
    cuts.iter()
        .map(|cut| Cut {
            at: cut.touch.unwrap_or(cut.at),
            touch: None,
            ..*cut
        })
        .collect()
}

/// Where two ellipses, or an ellipse and a circle, meet, from their exact pieces.
pub(super) fn conics(a: Curve, b: Curve) -> Result<Vec<P>, String> {
    let (one, two) = (a.path()?, b.path()?);
    let met = meet(one.as_ref(), two.as_ref(), &mut { super::BUDGET }).map_err(|reason| {
        if reason == UNDECIDED {
            "an ellipse touches or runs along another sketch curve, and the point where they meet is not decided; this profile is not supported yet".to_owned()
        } else {
            "finding where an ellipse of this sketch meets its other curves takes too many steps; this profile is not supported yet".to_owned()
        }
    })?;
    Ok(met.into_iter().map(|met| met.at).collect())
}

/// The angle by which the parameters of `f` run ahead of those of `e`, when both lie on one
/// ellipse: none or half a turn, as its long axis can be drawn either way.
pub(super) fn one_oval(e: Ellipse, f: Ellipse) -> Option<f64> {
    let same = near(e.center, f.center)
        && (e.radii.0 - f.radii.0).abs() <= EPS
        && (e.radii.1 - f.radii.1).abs() <= EPS
        && super::cross(e.axis, f.axis).abs() * e.radii.0 <= EPS;
    same.then(|| if dot(e.axis, f.axis) < 0. { PI } else { 0. })
}

/// How far two parts of one circle run together, in radians. Each part starts at an angle and
/// is less than a full turn wide.
pub(super) fn shared_turn(start: f64, width: f64, other: f64, breadth: f64) -> f64 {
    // The other part may run past a full turn and meet this one again.
    let offset = (other - start).rem_euclid(TAU);
    let end = offset + breadth;
    (end.min(width) - offset).max(0.) + (end - TAU).min(width).max(0.)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::{ring, BUDGET};
    use super::*;
    use serde_json::{json, Value};
    use std::collections::BTreeMap;

    fn line(a: P, b: P) -> Value {
        json!({"kind":"line","start":{"u":a.0,"v":a.1},"end":{"u":b.0,"v":b.1}})
    }
    fn arc(c: P, radius: f64, start: f64, end: f64) -> Value {
        json!({"kind":"arc","center":{"u":c.0,"v":c.1},"radius":radius,
            "start_angle":start,"end_angle":end})
    }
    fn circle(c: P, radius: f64) -> Value {
        json!({"kind":"circle","center":{"u":c.0,"v":c.1},"radius":radius})
    }
    fn oval(c: P, angle: f64, major: f64, minor: f64) -> Value {
        json!({"kind":"ellipse","center":{"u":c.0,"v":c.1},"major_angle":angle,
            "major_radius":major,"minor_radius":minor})
    }
    fn met(a: &Value, b: &Value) -> Vec<Cut> {
        let (a, b) = (Curve::read(a).unwrap(), Curve::read(b).unwrap());
        let one = contacts(a, b, &mut { BUDGET }).unwrap();
        let other = contacts(b, a, &mut { BUDGET }).unwrap();
        assert_eq!(one.len(), other.len());
        one
    }
    fn piece(id: &str, k: u64, n: u64) -> Value {
        json!({"entity":id,"fragment":{"index":k,"count":n}})
    }
    fn sketch(curves: Vec<(&str, Value)>) -> BTreeMap<String, Value> {
        curves
            .into_iter()
            .map(|(id, curve)| (id.to_owned(), curve))
            .collect()
    }

    /// A line that runs into an arc is moved off its tangent by a rounding error, so the exact
    /// crossing lies far from the shared end.
    #[test]
    fn a_line_that_runs_into_an_arc_meets_it_only_at_its_end() {
        for error in [-3e-8, -1e-9, 0., 1e-9, 3e-8] {
            let round = arc((0., 0.), 10., 0., PI);
            let side = line((10. + error, -5.), (10. + error, 0.));
            let points = met(&round, &side);
            assert!(!points.is_empty());
            assert!(points.iter().all(|cut| near(cut.at, (10., 0.))), "{error}");
        }
        // The same line on through the touch point: the arc ends in the middle of it.
        let past = met(
            &arc((0., 0.), 10., 0., PI),
            &line((10. - 1e-9, -5.), (10. - 1e-9, 5.)),
        );
        assert!(past.iter().all(|cut| near(cut.at, (10., 0.))));
        // A real crossing beside the shared end stays: here half a millimeter away.
        let steep = met(&arc((0., 0.), 10., 0., PI), &line((10., 0.), (9.98, 0.8)));
        assert_eq!(steep.len(), 2);
    }

    #[test]
    fn a_side_that_a_rounded_corner_runs_into_is_cut_once() {
        // The arc ends on the long side at u = 4, where a second line leaves it.
        let curves = sketch(vec![
            ("base", line((0., 0.), (10., 0.))),
            ("corner", arc((4., 3. - 2e-9), 3., -FRAC_PI_2, 0.)),
            ("up", line((7., 3. - 2e-9), (7., 9.))),
            ("top", line((7., 9.), (0., 9.))),
            ("left", line((0., 9.), (0., 0.))),
        ]);
        let boundary = json!([
            piece("base", 0, 2),
            piece("corner", 0, 1),
            piece("up", 0, 1),
            piece("top", 0, 1),
            piece("left", 0, 1)
        ]);
        let resolved = ring(&boundary, &curves).unwrap();
        assert_eq!(resolved.as_array().unwrap().len(), 5);
        assert!((resolved[0]["interval"][1].as_f64().unwrap() - 0.4).abs() < 1e-7);
        // Another number of pieces than the sketch has stays refused.
        let wrong = json!([piece("base", 0, 3)]);
        assert!(ring(&wrong, &curves).is_err());
    }

    #[test]
    fn two_crossings_within_the_tolerance_are_a_touch_only_when_the_count_says_so() {
        // The line dips 5e-8 mm into the circle, 0.001 mm on either side of its top.
        let dip = |depth: f64| {
            sketch(vec![
                ("round", circle((0., 0.), 10.)),
                ("top", line((-20., 10. - depth), (20., 10. - depth))),
                ("across", line((-20., 0.), (20., 0.))),
            ])
        };
        let curves = dip(5e-8);
        // Cuts of the circle by angle: 0, the top, and half a turn.
        let quarter = json!([piece("round", 2, 3), piece("across", 1, 3)]);
        assert!(ring(&quarter, &curves).is_ok());
        let parted = json!([piece("round", 3, 4), piece("across", 1, 3)]);
        assert!(ring(&parted, &curves).is_ok());
        // Deeper than the tolerance the line crosses, whatever the count says.
        let error = ring(&quarter, &dip(1e-6)).unwrap_err();
        assert!(error.contains("but 4 were found"), "{error}");
        // And above the circle it does not meet it.
        let error = ring(&quarter, &dip(-1e-6)).unwrap_err();
        assert!(error.contains("but 2 were found"), "{error}");
    }

    #[test]
    fn circles_that_touch_share_one_point() {
        assert_eq!(met(&circle((0., 0.), 3.), &circle((5., 0.), 2.)).len(), 1);
        assert_eq!(met(&circle((0., 0.), 3.), &circle((1., 0.), 2.)).len(), 1);
        // An arc of the second circle that does not reach the touch point.
        let away = arc((5., 0.), 2., -1., 1.);
        assert!(met(&circle((0., 0.), 3.), &away).is_empty());
    }

    #[test]
    fn an_ellipse_meets_a_circle_and_another_ellipse() {
        // u²/16 + v²/4 = 1 and u² + v² = 9: v² = 7/3 and u² = 20/3.
        let points = met(&oval((0., 0.), 0., 4., 2.), &circle((0., 0.), 3.));
        assert_eq!(points.len(), 4);
        for cut in points {
            assert!((cut.at.0.abs() - (20_f64 / 3.).sqrt()).abs() < 1e-7);
            assert!((cut.at.1.abs() - (7_f64 / 3.).sqrt()).abs() < 1e-7);
        }
        // The same ellipse turned by a quarter: they cross on both diagonals.
        let points = met(
            &oval((0., 0.), 0., 4., 2.),
            &oval((0., 0.), FRAC_PI_2, 4., 2.),
        );
        assert_eq!(points.len(), 4);
        for cut in points {
            assert!((cut.at.0.abs() - cut.at.1.abs()).abs() < 1e-7);
            assert!((cut.at.0.powi(2) - 3.2).abs() < 1e-6);
        }
        // A circle around it that touches both ends of its long axis.
        let touching = met(&oval((0., 0.), 0., 4., 2.), &circle((0., 0.), 4.));
        assert_eq!(touching.len(), 2);
        assert!(touching
            .iter()
            .all(|cut| (cut.at.0.abs() - 4.).abs() < 1e-7));
    }

    #[test]
    fn an_ellipse_cut_by_a_circle_keeps_the_piece_across_its_seam() {
        // The right part of the ellipse holds its seam at (4, 0).
        let curves = sketch(vec![
            ("oval", oval((0., 0.), 0., 4., 2.)),
            ("round", circle((4., 0.), 2.)),
        ]);
        // u²/16 + v²/4 = 1 and (u - 4)² + v² = 4 give 3u² - 32u + 64 = 0, so u = 8/3.
        let resolved = ring(&json!([piece("oval", 1, 2), piece("round", 0, 2)]), &curves).unwrap();
        let angle = (2_f64 / 3.).acos();
        let seam = &resolved[0]["interval"];
        assert!((seam[0].as_f64().unwrap() - (TAU - angle)).abs() < 1e-7);
        assert!((seam[1].as_f64().unwrap() - (TAU + angle)).abs() < 1e-7);
        for count in [1, 3] {
            assert!(ring(&json!([piece("oval", 0, count)]), &curves).is_err());
        }
    }

    #[test]
    fn arcs_of_one_ellipse_that_run_together_count_once() {
        let part = |angle: f64, from: f64, to: f64| {
            let mut curve = oval((1., 2.), angle, 4., 2.);
            curve["bounds"] = json!([from, to]);
            curve
        };
        let whole = Curve::read(&oval((1., 2.), 0., 4., 2.)).unwrap();
        let point = |t: f64| whole.at(t);
        // The second arc is drawn from the other end of the long axis: it runs from 1 to 3.
        let curves = sketch(vec![
            ("a", part(0., 0., 2.)),
            ("b", part(PI, 1. + PI, 3. + PI)),
            ("chord", line(point(3.), point(0.))),
        ]);
        let pieces = json!([
            piece("a", 0, 2),
            piece("a", 1, 2),
            piece("b", 0, 2),
            piece("b", 1, 2),
            {"entity":"chord"}
        ]);
        let resolved = ring(&pieces, &curves).unwrap();
        assert_eq!(resolved.as_array().unwrap().len(), 4);
        let turned: f64 = resolved
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["entity"] != "chord")
            .map(|row| row["interval"][1].as_f64().unwrap() - row["interval"][0].as_f64().unwrap())
            .sum();
        assert!((turned - 3.).abs() < 1e-7);
        // Whole curves that run together over a part are divided in the same way.
        let whole = json!([{"entity":"a"},{"entity":"b"},{"entity":"chord"}]);
        assert_eq!(ring(&whole, &curves).unwrap().as_array().unwrap().len(), 4);
        // Ellipses of another size only look alike.
        let mut other = curves;
        other.get_mut("b").unwrap()["major_radius"] = json!(4.001);
        assert!(ring(&pieces, &other).is_err());
    }

    #[test]
    fn boxes_hold_the_curve_and_no_more() {
        let area = |v: &Value| Area::of(Curve::read(v).unwrap());
        // A quarter arc reaches neither the left nor the lower side of its circle.
        let quarter = area(&arc((0., 0.), 5., 0., FRAC_PI_2));
        assert!(quarter.apart(&area(&line((-5., -5.), (-0.1, -0.1)))));
        assert!(!quarter.apart(&area(&line((4., 4.), (9., 9.)))));
        // An arc across its lowest point reaches below both of its ends.
        let low = area(&arc((0., 0.), 5., 1.25 * PI, 1.75 * PI));
        assert!(!low.apart(&area(&line((-1., -4.9), (1., -4.9)))));
        assert!(low.apart(&area(&line((-1., 0.), (1., 0.)))));
    }

    #[test]
    fn many_curves_away_from_the_boundary_are_not_compared() {
        // 40 splines of 200 pieces each. Comparing them all with one another would take more
        // steps than one profile may.
        let wave = |v: f64| {
            let mut knots = vec![0.; 3];
            knots.extend((1..200).map(f64::from));
            knots.extend([200.; 3]);
            let points: Vec<Value> = (0..202)
                .map(|i| json!({"u":f64::from(i),"v":v + f64::from(i % 2)}))
                .collect();
            json!({"kind":"nurbs","curve":{"degree":2,"periodic":false,"knots":knots,
                "poles":{"kind":"polynomial","points":points}}})
        };
        let mut curves: BTreeMap<String, Value> = (0..40)
            .map(|i| (format!("wave {i}"), wave(f64::from(i) * 3.)))
            .collect();
        // One line closes each wave from its last pole back to its first.
        let mut boundary = Vec::new();
        for i in 0..40 {
            let v = f64::from(i) * 3.;
            let down = format!("down {i}");
            curves.insert(down.clone(), line((201., v + 1.), (201., v - 1.)));
            curves.insert(format!("back {i}"), line((201., v - 1.), (0., v - 1.)));
            curves.insert(format!("up {i}"), line((0., v - 1.), (0., v)));
            if i == 7 {
                boundary.extend([
                    piece(&format!("wave {i}"), 0, 1),
                    piece(&down, 0, 1),
                    piece(&format!("back {i}"), 0, 1),
                    piece(&format!("up {i}"), 0, 1),
                ]);
            }
        }
        let resolved = ring(&json!(boundary), &curves).unwrap();
        assert_eq!(resolved.as_array().unwrap().len(), 4);
    }
}
