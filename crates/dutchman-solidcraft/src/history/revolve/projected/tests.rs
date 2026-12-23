use super::*;

const X: V3 = [1.0, 0.0, 0.0];

fn xyz(at: V3) -> Value {
    json!({"x": at[0], "y": at[1], "z": at[2]})
}

/// The Z axis, for a profile in the plane x = `x`.
fn z_axis(x: f64) -> Option<Beside> {
    let axis = json!({"origin": xyz([0.0; 3]), "direction": xyz([0.0, 0.0, 2.0])});
    beside(Some(&axis), X, [x, 3.0, 1.0])
}

fn cylinder(x: f64, radius: f64) -> Value {
    json!({"kind": "cylinder", "origin": xyz([x, 0.0, 7.0]), "axis": xyz([0.0, 0.0, -1.0]),
        "ref_direction": xyz(X), "radius": radius})
}

/// A 4 mm square in the plane x = 6, from 2 to 6 mm beside the plane y = 0.
fn square() -> Vec<[V3; 3]> {
    let corners = [[2.0, 0.0], [6.0, 0.0], [6.0, 4.0], [2.0, 4.0]];
    (0..4)
        .map(|k| {
            let ([a, b], [c, d]) = (corners[k], corners[(k + 1) % 4]);
            [
                [6.0, a, b],
                [6.0, (a + c) / 2.0, (b + d) / 2.0],
                [6.0, c, d],
            ]
        })
        .collect()
}

#[test]
fn only_a_parallel_axis_outside_the_plane_is_moved() {
    let moved = z_axis(6.0).unwrap();
    assert_eq!(moved.onto.origin, [6.0, 0.0, 0.0]);
    assert_eq!(moved.onto.direction, [0.0, 0.0, 1.0]);
    assert!(z_axis(0.0).is_none(), "already in the plane");
    let across = json!({"origin": xyz([0.0; 3]), "direction": xyz([0.1, 0.0, 1.0])});
    assert!(beside(Some(&across), X, [6.0, 0.0, 0.0]).is_none());
    assert!(beside(None, X, [6.0, 0.0, 0.0]).is_none());
}

#[test]
fn a_new_round_face_about_the_moved_axis_proves_it() {
    let axis = z_axis(6.0)
        .unwrap()
        .judge(&square(), &[cylinder(0.0, 9.0)], &[cylinder(6.0, 2.0)])
        .unwrap();
    assert_eq!(
        axis,
        json!({"type": "line", "origin": [6.0, 0.0, 0.0], "dir": [0.0, 0.0, 1.0]})
    );
}

#[test]
fn a_cone_and_a_torus_prove_the_axis_too() {
    let moved = z_axis(6.0).unwrap();
    let slope = [[6.0, 2.0, 0.0], [6.0, 3.0, 1.0], [6.0, 4.0, 2.0]];
    let cone = |half: f64| {
        json!({"kind": "cone", "origin": xyz([6.0, 0.0, 1.0]), "axis": xyz([0.0, 0.0, 1.0]),
            "ref_direction": xyz(X), "radius": 3.0, "ratio": 1.0, "half_angle": half})
    };
    let quarter = std::f64::consts::FRAC_PI_4;
    assert!(moved.judge(&[slope], &[], &[cone(quarter)]).is_ok());
    assert!(moved.judge(&[slope], &[], &[cone(-quarter)]).is_err());
    let arc = [[6.0, 6.0, 0.0], [6.0, 5.0, 1.0], [6.0, 4.0, 0.0]];
    let torus = |major: f64| {
        json!({"kind": "torus", "center": xyz([6.0, 0.0, 0.0]), "axis": xyz([0.0, 0.0, 1.0]),
            "ref_direction": xyz(X), "major_radius": major, "minor_radius": 1.0})
    };
    assert!(moved.judge(&[arc], &[], &[torus(5.0)]).is_ok());
    assert!(moved.judge(&[arc], &[], &[torus(5.5)]).is_err());
}

#[test]
fn an_axis_the_stored_faces_do_not_show_is_refused() {
    let moved = z_axis(6.0).unwrap();
    let refused =
        |before: &[Value], after: &[Value]| moved.judge(&square(), before, after).unwrap_err();
    // No round face, one of another size, and one about another line.
    assert_eq!(refused(&[], &[]), UNPROVEN);
    assert_eq!(refused(&[], &[cylinder(6.0, 3.0)]), UNPROVEN);
    assert_eq!(refused(&[], &[cylinder(5.0, 2.0)]), UNPROVEN);
    // A face an earlier step made says nothing about this one.
    assert_eq!(
        refused(&[cylinder(6.0, 2.0)], &[cylinder(6.0, 2.0)]),
        UNPROVEN
    );
    // The near side of the square turned about the stated axis itself.
    let stated = cylinder(0.0, 40.0_f64.sqrt());
    assert_eq!(refused(&[], std::slice::from_ref(&stated)), OUTSIDE);
    // Both lines shown: neither is proven.
    assert_eq!(refused(&[], &[stated, cylinder(6.0, 2.0)]), UNPROVEN);
}

#[test]
fn an_edge_too_short_to_tell_proves_nothing() {
    let short = [[6.0, 2.0, 0.0], [6.0, 2.0, 0.002], [6.0, 2.0, 0.004]];
    assert_eq!(
        z_axis(6.0)
            .unwrap()
            .judge(&[short], &[], &[cylinder(6.0, 2.0)])
            .unwrap_err(),
        UNPROVEN
    );
}

#[test]
fn ids_name_the_archive_member_they_were_read_from() {
    assert_eq!(member("f3d:a.f3d@model:feature#1:x"), Some("f3d:a.f3d"));
    assert_eq!(member("f3d:a.f3d@brep:entity#1"), Some("f3d:a.f3d"));
    assert_eq!(member("f3d:model:sketch#1@172"), None);
    assert_eq!(member("f3d:brep:entity#1"), None);
}
