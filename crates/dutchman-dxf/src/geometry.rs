//! Exact neutral curves placed in millimeter page space.

use crate::entities::Entity;
use crate::splines::clamped;
use cadmpeg_ir::drawings::DrawingCurveGeometry;
use dutchman_core::drawing::Frame;
use std::f64::consts::TAU;

/// The entity a curve of a view is written as. `frame` places the view on the page and `scale`
/// is the view's scale. `None` when the curve has no DXF form: a NURBS curve with a weight that
/// is not positive, or of a degree above 10.
pub(crate) fn curve(geometry: &DrawingCurveGeometry, frame: Frame, scale: f64) -> Option<Entity> {
    placed_curve(geometry, frame.origin, scale, frame.angle)
}

pub(crate) fn placed_curve(
    geometry: &DrawingCurveGeometry,
    [x, y]: [f64; 2],
    scale: f64,
    angle: f64,
) -> Option<Entity> {
    let place = |[u, v]: [f64; 2]| {
        [
            x + scale * (u * angle.cos() - v * angle.sin()),
            y + scale * (u * angle.sin() + v * angle.cos()),
        ]
    };
    let entity = match geometry {
        DrawingCurveGeometry::Line { start, end } => Entity::Line {
            start: place(start.get()),
            end: place(end.get()),
        },
        DrawingCurveGeometry::Circle { center, radius } => Entity::Circle {
            center: place(center.get()),
            radius: radius.get() * scale,
        },
        DrawingCurveGeometry::Arc {
            center,
            radius,
            start,
            middle,
            end,
        } => {
            let [cx, cy] = center.get();
            let theta =
                |[px, py]: [f64; 2]| (py - cy).atan2(px - cx).to_degrees().rem_euclid(360.0);
            let a = theta(start.get());
            let b = theta(end.get());
            let m = theta(middle.get());
            let (a, b) = if (m - a).rem_euclid(360.0) < (b - a).rem_euclid(360.0) {
                (a, b)
            } else {
                (b, a)
            };
            Entity::Arc {
                center: place(center.get()),
                radius: radius.get() * scale,
                start_degrees: a + angle.to_degrees(),
                end_degrees: b + angle.to_degrees(),
            }
        }
        DrawingCurveGeometry::Polyline { points } => {
            let mut points: Vec<_> = points.iter().map(|p| place(p.get())).collect();
            // A polyline that ends where it starts is a closed one, without the repeated point.
            let closed = points.len() > 3 && points.first() == points.last();
            if closed {
                points.pop();
            }
            Entity::Polyline { points, closed }
        }
        DrawingCurveGeometry::Ellipse {
            center,
            major,
            radii,
            range,
        } => {
            let [mx, my] = major.get();
            let [long, short] = [radii[0].get(), radii[1].get()];
            // DXF runs an elliptical arc counterclockwise: one that runs from the greater to
            // the smaller parameter is written from its other end.
            let range = match range.map(|[a, b]| [a.get(), b.get()]) {
                Some([a, b]) if (b - a).abs() < TAU => {
                    let start = a.min(b).rem_euclid(TAU);
                    [start, start + (b - a).abs()]
                }
                _ => [0.0, TAU],
            };
            let length = long * scale;
            Entity::Ellipse {
                center: place(center.get()),
                major: [
                    length * (mx * angle.cos() - my * angle.sin()),
                    length * (mx * angle.sin() + my * angle.cos()),
                ],
                ratio: short / long,
                range,
            }
        }
        DrawingCurveGeometry::Nurbs { nurbs } => {
            let degree = u16::try_from(nurbs.degree()).ok()?;
            let points = nurbs
                .control_points()
                .into_iter()
                .map(|p| {
                    let p = p.get();
                    place([p.u, p.v])
                })
                .collect();
            let weights = nurbs
                .weights()
                .map(|weights| weights.into_iter().map(|w| w.get()).collect())
                .unwrap_or_default();
            // A periodic curve runs through its poles past its ends; the same curve is written
            // with knots that start and stop on it.
            let spline = clamped(degree, nurbs.knots().as_slice(), points, weights)?;
            Entity::Spline {
                degree,
                knots: spline.knots,
                control_points: spline.points,
                weights: spline.weights,
            }
        }
    };
    entity.fits().then_some(entity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Angle, PositiveLength};
    use cadmpeg_ir::units::FiniteVector;
    use std::f64::consts::FRAC_PI_2;

    #[test]
    fn transforms_exact_curves_and_preserves_clockwise_arc_sweep() {
        let line = DrawingCurveGeometry::Line {
            start: FiniteVector::new([1.0, 2.0]).unwrap(),
            end: FiniteVector::new([3.0, 4.0]).unwrap(),
        };
        let frame = Frame {
            origin: [100.0, 50.0],
            angle: std::f64::consts::FRAC_PI_2,
        };
        let Some(Entity::Line { start, end }) = curve(&line, frame, 2.0) else {
            panic!("line expected")
        };
        assert!((start[0] - 96.0).abs() < 1e-10);
        assert!((start[1] - 52.0).abs() < 1e-10);
        assert!((end[0] - 92.0).abs() < 1e-10);
        assert!((end[1] - 56.0).abs() < 1e-10);
        let arc = DrawingCurveGeometry::Arc {
            center: FiniteVector::new([0.0, 0.0]).unwrap(),
            radius: PositiveLength::new(1.0).unwrap(),
            start: FiniteVector::new([1.0, 0.0]).unwrap(),
            middle: FiniteVector::new([0.0, -1.0]).unwrap(),
            end: FiniteVector::new([-1.0, 0.0]).unwrap(),
        };
        let Some(Entity::Arc {
            radius,
            start_degrees,
            end_degrees,
            ..
        }) = placed_curve(&arc, [0.0, 0.0], 2.0, 0.0)
        else {
            panic!("arc expected")
        };
        assert_eq!(radius, 2.0);
        assert_eq!(start_degrees, 180.0);
        assert_eq!(end_degrees, 0.0);
    }

    fn point(at: [f64; 2]) -> FiniteVector<2> {
        FiniteVector::new(at).unwrap()
    }

    #[test]
    fn polylines_keep_their_points_and_close_on_a_repeated_one() {
        let polyline = |points: &[[f64; 2]]| {
            let points = points.iter().copied().map(point).collect();
            placed_curve(
                &DrawingCurveGeometry::Polyline { points },
                [10.0, 0.0],
                2.0,
                0.0,
            )
        };
        let Some(Entity::Polyline { points, closed }) =
            polyline(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]])
        else {
            panic!("polyline expected")
        };
        assert!(!closed);
        assert_eq!(points, vec![[10.0, 0.0], [12.0, 0.0], [12.0, 2.0]]);
        let Some(Entity::Polyline { points, closed }) =
            polyline(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 0.0]])
        else {
            panic!("polyline expected")
        };
        assert!(closed);
        assert_eq!(points.len(), 3);
    }

    fn ellipse(range: Option<[f64; 2]>, scale: f64, turn: f64) -> ([f64; 2], f64, [f64; 2]) {
        let ellipse = DrawingCurveGeometry::Ellipse {
            center: point([0.0, 0.0]),
            major: cadmpeg_ir::units::UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: [
                PositiveLength::new(4.0).unwrap(),
                PositiveLength::new(2.0).unwrap(),
            ],
            range: range.map(|ends| ends.map(|end| Angle::new(end).unwrap())),
        };
        let Some(Entity::Ellipse {
            major,
            ratio,
            range,
            ..
        }) = placed_curve(&ellipse, [0.0, 0.0], scale, turn)
        else {
            panic!("ellipse expected")
        };
        (major, ratio, range)
    }

    #[test]
    fn ellipses_stay_ellipses_with_their_direction_and_range() {
        assert_eq!(ellipse(None, 1.0, 0.0), ([4.0, 0.0], 0.5, [0.0, TAU]));
        // Scale and turn move the major axis; the parameters are measured from it.
        let (major, ratio, range) = ellipse(Some([0.5, 1.5]), 2.0, FRAC_PI_2);
        assert!(major[0].abs() < 1e-12 && (major[1] - 8.0).abs() < 1e-12);
        assert_eq!((ratio, range), (0.5, [0.5, 1.5]));
        // Clockwise from 1.5 to 0.5 is the same arc.
        assert_eq!(ellipse(Some([1.5, 0.5]), 1.0, 0.0).2, [0.5, 1.5]);
        // An arc over the parameter zero keeps its sweep.
        let (_, _, [start, end]) = ellipse(Some([-1.0, 1.0]), 1.0, 0.0);
        assert!((start - (TAU - 1.0)).abs() < 1e-12 && (end - start - 2.0).abs() < 1e-12);
        // A turn between two stated ends is the complete ellipse.
        assert_eq!(ellipse(Some([1.0, 1.0 + TAU]), 1.0, 0.0).2, [0.0, TAU]);
    }

    #[test]
    fn a_spline_dxf_cannot_hold_is_left_out_by_itself() {
        let nurbs = |weight: f64| DrawingCurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![
                    Point2::new(0.0, 0.0),
                    Point2::new(1.0, 1.0),
                    Point2::new(2.0, 0.0),
                ],
                Some(vec![1.0, weight, 1.0]),
                false,
            )
            .unwrap(),
        };
        assert!(matches!(
            placed_curve(&nurbs(0.5), [0.0, 0.0], 1.0, 0.0),
            Some(Entity::Spline { .. })
        ));
        assert!(placed_curve(&nurbs(-0.5), [0.0, 0.0], 1.0, 0.0).is_none());
    }
}
