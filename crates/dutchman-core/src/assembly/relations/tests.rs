#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use serde_json::json;

use super::*;
use crate::assembly::same;

/// A placement: a turn about x, then one about z, then a shift.
fn placed(origin: [f64; 3], about_x: f64, about_z: f64) -> Placement3x4 {
    let (s, c) = about_x.sin_cos();
    let tilted = [[1.0, 0.0, 0.0, 0.0], [0.0, c, -s, 0.0], [0.0, s, c, 0.0]];
    let (s, c) = about_z.sin_cos();
    let turned = [[c, -s, 0.0, 0.0], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    at(&compose(&turned, &tilted), origin)
}

fn row(kind: serde_json::Value) -> serde_json::Value {
    json!({"as_placed": true, "operands": {"kind": "pair", "value": {"kind": kind}}})
}

/// The two connectors of each relation, `b` in the frame of `a`, and what the relation is.
fn relations() -> Vec<(serde_json::Value, Placement3x4)> {
    let quarter = std::f64::consts::FRAC_PI_2;
    vec![
        (json!({"kind": "ball"}), placed([0.0; 3], 0.7, 0.4)),
        (
            json!({"kind": "planar", "distance": 7.0}),
            placed([3.0, 4.0, 7.0], 0.0, 0.4),
        ),
        (
            json!({"kind": "parallel"}),
            placed([3.0, 4.0, 5.0], std::f64::consts::PI, 0.4),
        ),
        (
            json!({"kind": "perpendicular"}),
            placed([3.0, 4.0, 5.0], quarter, 0.4),
        ),
        (
            json!({"kind": "angle", "angle": 0.6}),
            placed([3.0, 4.0, 5.0], 0.6, 0.4),
        ),
        (
            json!({"kind": "point_on_plane", "distance": 7.0}),
            placed([3.0, 4.0, 7.0], 0.7, 0.4),
        ),
        (
            json!({"kind": "point_on_axis"}),
            placed([0.0, 0.0, 9.0], 0.7, 0.4),
        ),
        (
            json!({"kind": "line_on_plane", "distance": 7.0}),
            placed([3.0, 4.0, 7.0], quarter, 0.4),
        ),
        (
            json!({"kind": "axis_coincidence"}),
            placed([0.0, 0.0, 9.0], std::f64::consts::PI, 0.4),
        ),
    ]
}

#[test]
fn a_relation_holds_its_parts_where_they_are() {
    let (a, b) = (
        placed([1.0, 2.0, 3.0], 0.2, 0.9),
        placed([9.0, 8.0, 7.0], 1.1, 0.3),
    );
    let wa = placed([4.0, 5.0, 6.0], 0.5, 0.8);
    for (kind, between) in relations() {
        let wb = compose(&wa, &between);
        let joint = place(&row(kind.clone()), [&a, &b], [&wa, &wb]).unwrap();
        let reach = compose(
            &compose(&compose(&a, &joint.frame_a), &joint.motion.transform()),
            &facing(joint.flip),
        );
        assert!(same(&reach, &compose(&b, &joint.frame_b)), "{kind}");
        // The second frame may turn only in ways the relation leaves free.
        let (za, zb) = (column(&wa, 2), column(&wb, 2));
        let first = compose(&a, &joint.frame_a);
        let second = compose(&b, &joint.frame_b);
        assert!(length(cross(za, column(&first, 2))) < 1e-9, "{kind}");
        if matches!(
            joint.motion,
            Motion::Relation(Relation::Perpendicular | Relation::Angle(_) | Relation::LineOnPlane)
        ) {
            assert!(length(minus(zb, column(&second, 2))) < 1e-9, "{kind}");
        }
    }
}

#[test]
fn a_relation_its_parts_do_not_meet_is_refused() {
    let wa = placed([4.0, 5.0, 6.0], 0.5, 0.8);
    let apart = placed([0.5, 0.0, 0.1], 0.3, 0.1);
    for (kind, between) in relations() {
        let wb = compose(&compose(&wa, &between), &apart);
        let refused = place(&row(kind.clone()), [&IDENTITY; 2], [&wa, &wb]);
        assert!(
            refused.is_err_and(|reason| reason.contains("not where it holds them")),
            "{kind}"
        );
        // Switched off, the same joint holds nothing, so it is kept as the file states it.
        let mut off = row(kind.clone());
        off["suppressed"] = json!(true);
        assert!(place(&off, [&IDENTITY; 2], [&wa, &wb]).is_ok(), "{kind}");
    }
}

#[test]
fn a_fixed_joint_holds_its_parts_where_they_are() {
    let (a, b) = (IDENTITY, placed([1.0, 2.0, 3.0], 0.4, 0.5));
    let wa = placed([4.0, 5.0, 6.0], 0.5, 0.8);
    // The same frame, and it turned over about its x axis or half around its z axis.
    let turns = [
        (0.0, 0.0),
        (std::f64::consts::PI, 0.0),
        (0.0, std::f64::consts::PI),
    ];
    for (about_x, about_z) in turns {
        let wb = compose(&wa, &placed([0.0; 3], about_x, about_z));
        let joint = place(&row(json!({"kind": "fixed"})), [&a, &b], [&wa, &wb]).unwrap();
        assert_eq!(joint.motion, Motion::Rigid);
        let held = compose(&compose(&a, &joint.frame_a), &facing(joint.flip));
        assert!(
            same(&held, &compose(&b, &joint.frame_b)),
            "{about_x} {about_z}"
        );
    }
}

#[test]
fn an_unsolved_fixed_joint_or_twisted_slider_is_refused() {
    let wa = placed([4.0, 5.0, 6.0], 0.5, 0.8);
    let aside = compose(&wa, &placed([7.0, 0.0, 0.0], 0.0, 0.0));
    let twisted = compose(&wa, &placed([0.0; 3], 0.0, 0.4));
    for kind in ["fixed", "slider"] {
        let joint = row(json!({"kind": kind}));
        for wb in [&aside, &twisted] {
            let refused = place(&joint, [&IDENTITY; 2], [&wa, wb]);
            assert!(
                refused.is_err_and(|reason| reason.contains("not where it holds them")),
                "{kind}"
            );
        }
        let mut off = joint.clone();
        off["suppressed"] = json!(true);
        assert!(
            place(&off, [&IDENTITY; 2], [&wa, &twisted]).is_ok(),
            "{kind}"
        );
    }
    // What holds a part its sub-assembly grounds has a frame on each of its two parts.
    let mut hold = row(json!({"kind": "fixed"}));
    hold["holds_as_placed"] = json!(true);
    assert!(place(&hold, [&IDENTITY; 2], [&wa, &aside]).is_ok());
}

#[test]
fn a_limit_on_one_side_only_is_named_and_left_out() {
    let kind = json!({"kind": "cylindrical", "angular_limits": {"maximum": 1.0},
        "linear_limits": {"minimum": -2.0, "maximum": 3.0}});
    let joint = place(&row(kind), [&IDENTITY; 2], [&IDENTITY; 2]).unwrap();
    assert!(matches!(
        joint.motion,
        Motion::Cylindrical { angle_limits: None, distance_limits: Some((min, max)), .. }
            if min == -2.0 && max == 3.0
    ));
    assert!(joint.note.unwrap().contains("angle limit on one side"));
}

#[test]
fn an_unsolved_hinge_slider_or_cylindrical_joint_is_refused() {
    let wa = placed([4.0, 5.0, 6.0], 0.5, 0.8);
    // Off the axis, and, for the hinge alone, along it.
    let aside = compose(&wa, &placed([2.0, 0.0, 0.0], 0.0, 0.3));
    let along = compose(&wa, &placed([0.0, 0.0, 2.0], 0.0, 0.3));
    let tilted = compose(&wa, &placed([0.0; 3], 0.2, 0.0));
    for (kind, along_held) in [("revolute", false), ("slider", true), ("cylindrical", true)] {
        let joint = row(json!({"kind": kind}));
        let held = |wb: &Placement3x4| place(&joint, [&IDENTITY; 2], [&wa, wb]).is_ok();
        assert!(!held(&aside), "{kind}");
        assert!(!held(&tilted), "{kind}");
        assert_eq!(held(&along), along_held, "{kind}");
        let mut off = joint.clone();
        off["suppressed"] = json!(true);
        assert!(place(&off, [&IDENTITY; 2], [&wa, &aside]).is_ok(), "{kind}");
    }
}
