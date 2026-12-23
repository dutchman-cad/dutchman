//! Joints of FreeCAD's own Assembly workbench, from the synthetic documents in
//! `fixtures/freecad-assembly-joints`, which `make.py` there writes.
#![cfg(feature = "freecad")]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use std::path::Path;

use dutchman_core::placement::{compose, inverse, Placement3x4, IDENTITY};
use dutchman_core::{
    motion_links, read, Assembly, Coupling, Format, Joint, Model, Motion, Relation, Report,
};

fn converted(name: &str) -> Assembly {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/freecad-assembly-joints")
        .join(format!("{name}.FCStd"));
    let model: Model = read(Format::FreeCadDocument, &path, &mut Report::default()).unwrap();
    model.assembly.unwrap()
}

/// `make.py`'s `at`: a shift, and a turn in degrees about an axis.
fn at(origin: [f64; 3], axis: [f64; 3], degrees: f64) -> Placement3x4 {
    let size = axis.iter().map(|c| c * c).sum::<f64>().sqrt();
    let [x, y, z] = axis.map(|c| c / size);
    let (s, c) = degrees.to_radians().sin_cos();
    let v = 1.0 - c;
    [
        [
            c + x * x * v,
            x * y * v - z * s,
            x * z * v + y * s,
            origin[0],
        ],
        [
            y * x * v + z * s,
            c + y * y * v,
            y * z * v - x * s,
            origin[1],
        ],
        [
            z * x * v - y * s,
            z * y * v + x * s,
            c + z * z * v,
            origin[2],
        ],
    ]
}

const Z: [f64; 3] = [0.0, 0.0, 1.0];

fn base() -> Placement3x4 {
    at([10.0, 20.0, 30.0], [1.0, 2.0, 3.0], 25.0)
}

fn on_base() -> Placement3x4 {
    at([20.0, 10.0, 5.0], [1.0, 0.0, 0.0], 30.0)
}

fn on_part() -> Placement3x4 {
    at([3.0, 4.0, 0.0], [0.0, 1.0, 0.0], 20.0)
}

fn chain(placements: &[Placement3x4]) -> Placement3x4 {
    placements
        .iter()
        .fold(IDENTITY, |outer, inner| compose(&outer, inner))
}

fn near(a: &Placement3x4, b: &Placement3x4) -> bool {
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .all(|(a, b)| (a - b).abs() < 1e-5)
}

fn world(assembly: &Assembly, path: &[usize]) -> Placement3x4 {
    let mut level = assembly;
    let mut world = IDENTITY;
    for (depth, index) in path.iter().enumerate() {
        let placement = &level.placements[*index];
        world = compose(&world, &placement.transform);
        if depth + 1 < path.len() {
            level = level.parts[placement.part].assembly.as_ref().unwrap();
        }
    }
    world
}

/// The placement path of the FreeCAD object with this name.
fn path(assembly: &Assembly, object: &str) -> Vec<usize> {
    fn find(assembly: &Assembly, wanted: &str) -> Option<Vec<usize>> {
        for (index, placement) in assembly.placements.iter().enumerate() {
            if placement
                .name
                .as_deref()
                .is_some_and(|name| name.rsplit('#').next() == Some(wanted))
            {
                return Some(vec![index]);
            }
            let inner = assembly.parts[placement.part].assembly.as_ref();
            if let Some(mut below) = inner.and_then(|inner| find(inner, wanted)) {
                below.insert(0, index);
                return Some(below);
            }
        }
        None
    }
    find(assembly, object).unwrap_or_else(|| panic!("no {object} is placed"))
}

/// The joints other than the one that holds a grounded part to the design.
fn moving(assembly: &Assembly) -> Vec<&Joint> {
    assembly
        .joints
        .iter()
        .filter(|joint| !joint.a.is_empty())
        .collect()
}

fn notes(assembly: &Assembly) -> Vec<&str> {
    assembly
        .joint_notes
        .iter()
        .map(|note| note.text.as_str())
        .collect()
}

/// Reads a document of one joint between `Base` and `Arm`, checks that both parts are where
/// `make.py` puts them and that the joint holds them there, and returns the joint.
fn pair(name: &str, arm: &Placement3x4) -> Joint {
    let assembly = converted(name);
    let (base_at, arm_at) = (path(&assembly, "Base"), path(&assembly, "Arm"));
    assert!(near(&world(&assembly, &base_at), &base()), "{name}");
    assert!(near(&world(&assembly, &arm_at), arm), "{name}");
    let joints = moving(&assembly);
    assert_eq!(joints.len(), 1, "{name}: {:?}", notes(&assembly));
    let joint = joints[0];
    assert!(!joint.suppressed, "{name}: {:?}", notes(&assembly));
    let mut sides = [joint.a.clone(), joint.b.clone()];
    sides.sort();
    let mut parts = [base_at, arm_at];
    parts.sort();
    assert_eq!(sides, parts, "{name}: a joint moves a whole part");
    let reach = chain(&[world(&assembly, &joint.a), joint.frame_a, joint.meeting()]);
    let held = compose(&world(&assembly, &joint.b), &joint.frame_b);
    assert!(near(&reach, &held), "{name}");
    joint.clone()
}

/// Where the arm is when its connector is `motion` away from the base's.
fn arm(motion: &Placement3x4) -> Placement3x4 {
    chain(&[base(), on_base(), *motion, inverse(&on_part())])
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn close_limits(limits: Option<(f64, f64)>, min: f64, max: f64) -> bool {
    limits.is_some_and(|(a, b)| close(a, min) && close(b, max))
}

const REVERSED: Placement3x4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, -1.0, 0.0, 0.0],
    [0.0, 0.0, -1.0, 0.0],
];

#[test]
fn hinges_and_rails_keep_their_axis_position_and_limits() {
    let degrees = f64::to_radians;
    let turned = at([0.0; 3], Z, 30.0);
    for (name, motion, flip) in [
        ("revolute", turned, true),
        ("revolute-reversed", compose(&turned, &REVERSED), false),
    ] {
        let joint = pair(name, &arm(&motion));
        let Motion::Revolute { angle, limits } = joint.motion else {
            panic!("{name}: {:?}", joint.motion)
        };
        assert!(close(angle, degrees(30.0)), "{name}: {angle}");
        assert!(
            close_limits(limits, degrees(-45.0), degrees(60.0)),
            "{name}"
        );
        assert_eq!(joint.flip, flip, "{name}");
        // The axis is the base's connector's.
        assert!(near(&joint.frame_a, &on_base()), "{name}");
    }
    let slid = at([0.0, 0.0, 6.0], Z, 0.0);
    for (name, motion) in [
        ("slider", slid),
        ("slider-reversed", compose(&slid, &REVERSED)),
    ] {
        let joint = pair(name, &arm(&motion));
        let Motion::Slider { distance, limits } = joint.motion else {
            panic!("{name}: {:?}", joint.motion)
        };
        assert!(close(distance, 6.0), "{name}: {distance}");
        assert!(close_limits(limits, -10.0, 25.0), "{name}");
        assert!(near(&joint.frame_a, &on_base()), "{name}");
    }
    let joint = pair("cylindrical", &arm(&at([0.0, 0.0, 6.0], Z, 20.0)));
    let Motion::Cylindrical {
        angle,
        distance,
        angle_limits,
        distance_limits,
    } = joint.motion
    else {
        panic!("{:?}", joint.motion)
    };
    assert!(close(angle, degrees(20.0)) && close(distance, 6.0));
    assert!(close_limits(angle_limits, degrees(-45.0), degrees(60.0)));
    assert!(close_limits(distance_limits, -10.0, 25.0));
}

#[test]
fn a_limit_on_one_side_is_named_and_the_hinge_kept() {
    pair("revolute-one-limit", &arm(&at([0.0; 3], Z, 30.0)));
    let assembly = converted("revolute-one-limit");
    let said = notes(&assembly);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("joint \"Test joint\": its angle limit on one side only"));
}

#[test]
fn each_other_joint_is_the_relation_it_holds() {
    let x = [1.0, 0.0, 0.0];
    let shift = at([4.0, 5.0, 6.0], Z, 50.0);
    let tilted = |degrees| chain(&[shift, at([0.0; 3], x, degrees), at([0.0; 3], Z, 15.0)]);
    for (name, motion, expected) in [
        ("fixed", IDENTITY, Motion::Rigid),
        (
            "ball",
            at([0.0; 3], [1.0, 1.0, 0.0], 35.0),
            Motion::Relation(Relation::Ball),
        ),
        ("parallel", shift, Motion::Relation(Relation::Parallel)),
        (
            "perpendicular",
            tilted(90.0),
            Motion::Relation(Relation::Perpendicular),
        ),
    ] {
        assert_eq!(pair(name, &arm(&motion)).motion, expected, "{name}");
    }
    let joint = pair("angle", &arm(&tilted(40.0)));
    let Motion::Relation(Relation::Angle(angle)) = joint.motion else {
        panic!("{:?}", joint.motion)
    };
    assert!(close(angle, 40f64.to_radians()));
}

#[test]
fn a_distance_joint_is_what_it_holds_between_the_picked_elements() {
    let face = at([0.0, 0.0, 5.0], Z, 0.0);
    let top = at([5.0, 5.0, 5.0], Z, 0.0);
    let askew = |origin| at(origin, [1.0, 1.0, 0.0], 35.0);
    for (name, arm, relation) in [
        (
            "distance-faces",
            chain(&[base(), face, at([3.0, 4.0, 7.0], Z, 25.0)]),
            Relation::Planar,
        ),
        (
            "distance-corner-face",
            chain(&[base(), face, askew([3.0, 4.0, 7.0]), inverse(&face)]),
            Relation::PointOnPlane,
        ),
        (
            "distance-corners",
            chain(&[base(), face, askew([0.0; 3]), inverse(&top)]),
            Relation::Ball,
        ),
    ] {
        let joint = pair(name, &arm);
        assert_eq!(joint.motion, Motion::Relation(relation), "{name}");
    }
}

#[test]
fn a_joint_with_no_counterpart_is_named_as_the_document_names_it() {
    let assembly = converted("distance-axes");
    assert!(moving(&assembly).is_empty());
    let expected = chain(&[base(), at([14.0, 0.0, 3.0], Z, 25.0)]);
    assert!(near(&world(&assembly, &path(&assembly, "Arm")), &expected));
    let said = notes(&assembly);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("joint \"Test joint\": Distance joints that hold two parallel axes"),
        "{said:?}"
    );
}

/// The values of the driving and the following joint, and the ratio between them.
fn linked(name: &str) -> (Assembly, f64, usize, usize) {
    let assembly = converted(name);
    let (links, left_out) = motion_links(&assembly);
    assert!(left_out.is_empty(), "{name}: {left_out:?}");
    assert!(
        notes(&assembly).is_empty(),
        "{name}: {:?}",
        notes(&assembly)
    );
    assert_eq!(links.len(), 1, "{name}");
    let link = &links[0];
    let now = |(joint, value): (usize, usize)| match assembly.joints[joint].motion {
        Motion::Revolute { angle, .. } if value == 0 => angle,
        Motion::Slider { distance, .. } if value == 0 => distance,
        ref other => panic!("{name}: {other:?}"),
    };
    // Nothing moves until the user moves something.
    assert!(
        close(
            link.ratio * now(link.driver) + link.offset,
            now(link.follower)
        ),
        "{name}"
    );
    let (ratio, driver, follower) = (link.ratio, link.driver.0, link.follower.0);
    (assembly, ratio, driver, follower)
}

#[test]
fn coupled_joints_move_together_as_in_freecad() {
    // Measured by running FreeCAD's own simulation: gears turn opposite ways about parallel
    // connectors and the same way about opposed ones, each by the other's radius.
    for (name, expected) in [("gears", -0.5), ("gears-reversed", -0.5), ("belt", 0.5)] {
        // `gears-reversed` turns both its second connector and that wheel's hinge around, so
        // the hinges still count against each other.
        let (assembly, ratio, driver, follower) = linked(name);
        let wheels = [path(&assembly, "Wheel1"), path(&assembly, "Wheel2")];
        let driven = [driver, follower].map(|joint| assembly.joints[joint].b.clone());
        let ratio = if driven == wheels { ratio } else { 1.0 / ratio };
        assert!(close(ratio, expected), "{name}: {ratio}");
    }
    // The rack slides by the wheel's radius for each radian, along its own axis.
    // With the coupling's connector on the rack turned around, the rack runs the other way; a
    // screw goes the same way along the line whichever way its connectors point, so with the
    // slider turned around too its own value counts the other way. FreeCAD's simulation gives
    // the same motion.
    let pitch = 3.0 / std::f64::consts::TAU;
    for (name, expected) in [
        ("rack-pinion", 8.0),
        ("rack-pinion-reversed", -8.0),
        ("screw", -pitch),
        ("screw-reversed", pitch),
    ] {
        let (assembly, ratio, driver, _) = linked(name);
        let turning = matches!(assembly.joints[driver].motion, Motion::Revolute { .. });
        let per_radian = if turning { ratio } else { 1.0 / ratio };
        assert!(close(per_radian, expected), "{name}: {per_radian}");
    }
    let assembly = converted("gears");
    assert!(assembly.joints.iter().any(|joint| matches!(
        &joint.motion,
        Motion::Coupled(Coupling::Gears { radii }) if *radii == [10.0, 20.0]
    ) && joint.label.as_deref()
        == Some("joint \"Test joint\"")));
}

#[test]
fn a_line_or_a_corner_held_on_a_face_or_an_edge_keeps_that() {
    let face = at([0.0, 0.0, 5.0], Z, 0.0);
    let y = [0.0, 1.0, 0.0];
    for (name, arm, relation) in [
        (
            "distance-face-edge",
            chain(&[
                base(),
                face,
                at([3.0, 4.0, 7.0], Z, 25.0),
                at([0.0; 3], y, 90.0),
            ]),
            Relation::LineOnPlane,
        ),
        (
            "distance-edge-corner",
            chain(&[base(), face, at([0.0, 0.0, 9.0], [1.0, 1.0, 0.0], 35.0)]),
            Relation::PointOnLine,
        ),
    ] {
        let joint = pair(name, &arm);
        assert_eq!(joint.motion, Motion::Relation(relation), "{name}");
    }
}

#[test]
fn a_limit_past_half_a_turn_is_kept() {
    let joint = pair("revolute-past-half", &arm(&at([0.0; 3], Z, 200.0)));
    let Motion::Revolute { angle, limits } = joint.motion else {
        panic!("{:?}", joint.motion)
    };
    assert!(close(angle, 200f64.to_radians()), "{angle}");
    assert!(close_limits(limits, 0.0, 270f64.to_radians()), "{limits:?}");
}

#[test]
fn an_unsolved_joint_is_refused_and_moves_nothing() {
    // Each arm is left 7 mm along its own x axis from where the joint holds it.
    let stray = at([7.0, 0.0, 0.0], Z, 0.0);
    for (name, motion) in [
        ("fixed-unsolved", IDENTITY),
        ("revolute-unsolved", at([0.0; 3], Z, 30.0)),
        ("slider-unsolved", at([0.0, 0.0, 6.0], Z, 0.0)),
        ("cylindrical-unsolved", at([0.0, 0.0, 6.0], Z, 20.0)),
    ] {
        let assembly = converted(name);
        assert!(moving(&assembly).is_empty(), "{name}");
        let expected = chain(&[arm(&motion), stray]);
        let placed = world(&assembly, &path(&assembly, "Arm"));
        assert!(near(&placed, &expected), "{name}");
        let said = notes(&assembly);
        assert_eq!(said.len(), 1, "{name}: {said:?}");
        assert!(
            said[0].starts_with("joint \"Test joint\": its parts are not where it holds them"),
            "{said:?}"
        );
    }
}

#[test]
fn a_slider_twisted_about_its_axis_is_refused_and_moves_nothing() {
    let assembly = converted("slider-twisted");
    assert!(moving(&assembly).is_empty());
    let twist = chain(&[on_part(), at([0.0; 3], Z, 25.0), inverse(&on_part())]);
    let expected = chain(&[arm(&at([0.0, 0.0, 6.0], Z, 0.0)), twist]);
    assert!(near(&world(&assembly, &path(&assembly, "Arm")), &expected));
    let said = notes(&assembly);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("joint \"Test joint\": its parts are not where it holds them"),
        "{said:?}"
    );
}

#[test]
fn a_fixed_joint_with_a_reversed_connector_is_kept() {
    let joint = pair("fixed-reversed", &arm(&REVERSED));
    assert_eq!(joint.motion, Motion::Rigid);
}

#[test]
fn an_unsolved_hinge_inside_a_sub_assembly_moves_nothing() {
    let assembly = converted("sub-assembly-unsolved");
    let expected = chain(&[
        base(),
        on_base(),
        at([0.0, 0.0, 8.0], Z, 0.0),
        on_base(),
        at([0.0; 3], Z, 35.0),
        inverse(&on_part()),
        at([0.0, 0.0, 4.0], Z, 0.0),
    ]);
    let leaf = path(&assembly, "Leaf");
    assert!(near(&world(&assembly, &leaf), &expected));
    assert!(moving(&assembly).iter().all(|joint| joint.b != leaf));
    let said = notes(&assembly);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("joint \"Inner hinge\": its parts are not where it holds them"),
        "{said:?}"
    );
}

#[test]
fn a_part_placed_twice_through_links_gets_each_joint() {
    let face = at([0.0, 0.0, 10.0], Z, 0.0);
    for name in ["links", "links-original-first"] {
        let assembly = converted(name);
        assert!(
            notes(&assembly).is_empty(),
            "{name}: {:?}",
            notes(&assembly)
        );
        let joints = moving(&assembly);
        assert_eq!(joints.len(), 2, "{name}");
        for (link, x, turn) in [("Copy1", 10.0, 20.0), ("Copy2", 40.0, 50.0)] {
            let at_link = path(&assembly, link);
            let expected = chain(&[
                base(),
                at([x, 20.0, 5.0], Z, 0.0),
                at([0.0; 3], Z, turn),
                inverse(&face),
            ]);
            assert!(
                near(&world(&assembly, &at_link), &expected),
                "{name} {link}"
            );
            let joint = joints.iter().find(|joint| joint.b == at_link).unwrap();
            assert_eq!(joint.a, path(&assembly, "Base"), "{name} {link}");
            assert!(
                matches!(joint.motion, Motion::Revolute { angle, .. }
                    if close(angle, f64::to_radians(turn))),
                "{name} {link}: {:?}",
                joint.motion
            );
        }
    }
}

#[test]
fn a_joint_in_a_flexible_sub_assembly_moves_the_part_inside() {
    let assembly = converted("flexible");
    assert!(notes(&assembly).is_empty(), "{:?}", notes(&assembly));
    let (base_at, frame, leaf) = (
        path(&assembly, "Base"),
        path(&assembly, "Frame001"),
        path(&assembly, "Leaf001"),
    );
    let placed = chain(&[base(), on_base(), at([0.0, 0.0, 8.0], Z, 0.0)]);
    assert!(near(&world(&assembly, &frame), &placed));
    assert!(near(
        &world(&assembly, &leaf),
        &chain(&[placed, at([0.0, 0.0, 5.0], Z, 35.0)])
    ));
    let joints = moving(&assembly);
    let rail = joints.iter().find(|joint| joint.b == frame).unwrap();
    assert_eq!(rail.a, base_at);
    assert!(matches!(rail.motion, Motion::Slider { distance, .. } if close(distance, 8.0)));
    let hinge = joints.iter().find(|joint| joint.b == leaf).unwrap();
    assert_eq!(hinge.a, frame);
    assert!(matches!(hinge.motion, Motion::Revolute { angle, .. }
        if close(angle, 35f64.to_radians())));
}

#[test]
fn a_joint_inside_a_sub_assembly_moves_inside_it() {
    let assembly = converted("sub-assembly");
    assert!(notes(&assembly).is_empty(), "{:?}", notes(&assembly));
    let (frame, leaf, inner) = (
        path(&assembly, "Frame"),
        path(&assembly, "Leaf"),
        path(&assembly, "Inner"),
    );
    // The sub-assembly's grounded part is held in it, and not to the design.
    let grounds: Vec<_> = assembly
        .joints
        .iter()
        .filter(|joint| joint.a.is_empty())
        .map(|joint| joint.b.clone())
        .collect();
    assert_eq!(grounds, [path(&assembly, "Base")]);
    let joints = moving(&assembly);
    assert_eq!(joints.len(), 3);
    let held = joints.iter().find(|joint| joint.b == frame).unwrap();
    assert_eq!((&held.a, &held.motion), (&inner, &Motion::Rigid));
    let hinge = joints.iter().find(|joint| joint.b == leaf).unwrap();
    assert_eq!(hinge.a, frame);
    assert!(matches!(hinge.motion, Motion::Revolute { angle, limits }
        if close(angle, 35f64.to_radians())
            && close_limits(limits, (-10f64).to_radians(), 70f64.to_radians())));
    let rail = joints.iter().find(|joint| joint.b == inner).unwrap();
    assert!(matches!(rail.motion, Motion::Slider { distance, limits }
        if close(distance, 8.0) && close_limits(limits, 0.0, 25.0)));
    assert!(near(
        &world(&assembly, &inner),
        &chain(&[base(), on_base(), at([0.0, 0.0, 8.0], Z, 0.0)])
    ));
}

#[test]
fn an_attached_connector_keeps_its_offset_and_a_switched_off_joint_stays_off() {
    let assembly = converted("attached");
    let offset = at([2.0, 1.0, 3.0], Z, 15.0);
    let face = at([10.0, 5.0, 5.0], Z, 0.0);
    let turned = at([0.0; 3], Z, 20.0);
    let expected = chain(&[base(), face, offset, turned, inverse(&face)]);
    let arm = path(&assembly, "Arm");
    assert!(near(&world(&assembly, &arm), &expected));
    let joints = moving(&assembly);
    assert_eq!(joints.len(), 2, "{:?}", notes(&assembly));
    let hinge = joints.iter().find(|joint| !joint.suppressed).unwrap();
    // The faces are on the shapes inside the parts; the joint moves the parts.
    assert_eq!((&hinge.a, &hinge.b), (&path(&assembly, "Base"), &arm));
    assert!(near(&hinge.frame_a, &compose(&face, &offset)));
    assert!(matches!(hinge.motion, Motion::Revolute { angle, .. }
        if close(angle, 20f64.to_radians())));
    let off = joints.iter().find(|joint| joint.suppressed).unwrap();
    assert_eq!(off.motion, Motion::Rigid);
    assert!(!off.conflicting);
}
