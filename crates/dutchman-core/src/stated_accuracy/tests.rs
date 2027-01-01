use cadmpeg_ir::geometry::analytic::{
    ConeSurface, CylinderSurface, LineCurve, PlaneSurface, SphereSurface, TorusSurface,
};

use super::*;

const ORIGIN: Point3 = Point3 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};
const UP: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
const ACROSS: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};

fn assert_near(found: Option<f64>, wanted: f64) {
    let found = found.unwrap();
    assert!((found - wanted).abs() < 1e-12, "{found} is not {wanted}");
}

#[test]
fn the_distance_to_each_surface_is_the_shortest_one() {
    let plane = PlaneSurface::try_new(ORIGIN, UP, ACROSS).unwrap();
    let cylinder = CylinderSurface::try_new(ORIGIN, UP, ACROSS, 5.0).unwrap();
    let sphere = SphereSurface::try_new(ORIGIN, UP, ACROSS, 5.0).unwrap();
    let torus = TorusSurface::try_new(ORIGIN, UP, ACROSS, 5.0, 2.0).unwrap();
    let angle = std::f64::consts::FRAC_PI_4;
    let cone = ConeSurface::try_new(ORIGIN, UP, ACROSS, 5.0, 1.0, angle).unwrap();
    let at = Point3::new(3.0, 4.0, -0.25);
    let plane = SolvedSurfaceGeometry::Plane(plane);
    assert_near(from_surface(&plane, at), 0.25);
    let at = Point3::new(3.0, 4.0, 7.0);
    let cylinder = SolvedSurfaceGeometry::Cylinder(cylinder);
    assert_near(from_surface(&cylinder, at), 0.0);
    let at = Point3::new(0.0, 0.0, 5.5);
    let sphere = SolvedSurfaceGeometry::Sphere(sphere);
    assert_near(from_surface(&sphere, at), 0.5);
    // On the circle in the middle of the tube, and right above it.
    let at = Point3::new(3.0, 4.0, 2.5);
    let torus = SolvedSurfaceGeometry::Torus(torus);
    assert_near(from_surface(&torus, at), 0.5);
    // The radius is 7 at this height, and the shortest way is square to the slope.
    let at = Point3::new(8.0, 0.0, 2.0);
    let cone = SolvedSurfaceGeometry::Cone(cone);
    assert_near(from_surface(&cone, at), 0.5_f64.sqrt());
    assert_near(from_surface(&cone, Point3::new(0.0, 0.0, -5.0)), 0.0);
}

#[test]
fn the_distance_to_each_curve_is_the_shortest_one() {
    let line = LineCurve::try_new(ORIGIN, UP).unwrap();
    let circle = CircleCurve::try_new(ORIGIN, UP, ACROSS, 5.0).unwrap();
    let at = Point3::new(3.0, 4.0, 9.0);
    assert_near(from_curve(&SolvedCurveGeometry::Line(line), at), 5.0);
    let at = Point3::new(8.0, 0.0, 4.0);
    assert_near(from_curve(&SolvedCurveGeometry::Circle(circle), at), 5.0);
}

#[test]
fn the_points_of_an_arc_are_on_it_and_between_its_ends() {
    let center = Point3::new(10.0, 20.0, 30.0);
    let circle = CircleCurve::try_new(center, UP, ACROSS, 5.0).unwrap();
    let found: Vec<Point3> = between(&circle, [0.0, std::f64::consts::PI]).collect();
    assert_eq!(found.len(), 15);
    // It runs counterclockwise about the axis, so it is on the side of Y at half its way.
    assert!(found[7].distance(Point3::new(10.0, 25.0, 30.0)) < 1e-12);
    for at in found {
        assert!(at.y > 20.0);
        let curve = SolvedCurveGeometry::Circle(circle);
        assert!(from_curve(&curve, at).unwrap() < 1e-12);
    }
}

#[test]
fn a_value_is_rounded_up_to_two_digits_and_stays_within_the_limit() {
    for (value, wanted) in [
        (0.004_31, 0.0044),
        (0.012_01, 0.013),
        (1.01e-6, 1.1e-6),
        (0.0253, MOST),
        (MOST, MOST),
    ] {
        let found = rounded_up(value);
        assert!(found >= value);
        assert!((found - wanted).abs() < 1e-12, "{found} is not {wanted}");
    }
}
