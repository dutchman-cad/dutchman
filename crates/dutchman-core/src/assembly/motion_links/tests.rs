#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;
use crate::assembly::relations::Coupled;
use crate::placement::IDENTITY;
use crate::Placement;

const DOWN: Placement3x4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, -1.0, 0.0, 0.0],
    [0.0, 0.0, -1.0, 0.0],
];

/// An axis along z at `x`, or, `down`, against it.
fn axis(x: f64, down: bool) -> Placement3x4 {
    let mut frame = if down { DOWN } else { IDENTITY };
    frame[0][3] = x;
    frame
}

fn joint(a: usize, b: usize, frame: Placement3x4, motion: Motion) -> Joint {
    Joint {
        as_built_group: false,
        a: vec![a],
        b: vec![b],
        frame_a: frame,
        frame_b: frame,
        suppressed: false,
        conflicting: false,
        motion,
        flip: true,
    }
}

fn turns(angle: f64) -> Motion {
    Motion::Revolute {
        angle,
        limits: None,
    }
}

fn slides(distance: f64) -> Motion {
    Motion::Slider {
        distance,
        limits: None,
    }
}

fn couples(coupling: Coupling) -> Motion {
    Motion::Coupled(Coupled {
        name: Some("Test joint".to_owned()),
        coupling,
    })
}

/// Four parts at the origin; part 0 is the frame the others move on.
fn assembly(joints: Vec<Joint>) -> Assembly {
    Assembly {
        own_part: None,
        parts: Vec::new(),
        definitions: Vec::new(),
        identities: Vec::new(),
        placements: (0..4)
            .map(|part| Placement {
                unproven: false,
                name: None,
                part,
                transform: IDENTITY,
                hidden: false,
            })
            .collect(),
        joints,
        left_out: Vec::new(),
        held: Vec::new(),
        joint_notes: Vec::new(),
        stored_placements: Vec::new(),
    }
}

/// The coupling's joint: its connectors on parts 1 and 2, at x = 0 and 30.
fn coupled(second_down: bool, coupling: Coupling) -> Joint {
    Joint {
        frame_b: axis(30.0, second_down),
        ..joint(1, 2, axis(0.0, false), couples(coupling))
    }
}

const GEARS: Coupling = Coupling::Gears {
    radii: [10.0, 20.0],
};

#[test]
fn gears_turn_opposite_ways_and_a_belt_the_same_way() {
    for (coupling, ratio) in [
        (GEARS, -0.5),
        (
            Coupling::Belt {
                radii: [10.0, 20.0],
            },
            0.5,
        ),
    ] {
        let (links, notes) = motion_links(&assembly(vec![
            joint(0, 1, axis(0.0, false), turns(0.2)),
            joint(0, 2, axis(30.0, false), turns(0.7)),
            coupled(false, coupling),
        ]));
        assert!(notes.is_empty(), "{notes:?}");
        let [link] = links.as_slice() else {
            panic!("{links:?}")
        };
        assert_eq!((link.driver, link.follower), ((0, 0), (1, 0)));
        assert!((link.ratio - ratio).abs() < 1e-12);
        // The parts stay where they are.
        assert!((link.ratio * 0.2 + link.offset - 0.7).abs() < 1e-12);
    }
}

#[test]
fn a_joint_that_measures_the_other_way_turns_the_ratio_around() {
    let first = joint(0, 1, axis(0.0, false), turns(0.0));
    let ratio = |second: Joint, connector_down: bool| {
        let (links, notes) = motion_links(&assembly(vec![
            first.clone(),
            second,
            coupled(connector_down, GEARS),
        ]));
        assert!(notes.is_empty(), "{notes:?}");
        links[0].ratio
    };
    let second = |a, b, down| joint(a, b, axis(30.0, down), turns(0.0));
    assert!(ratio(second(0, 2, false), false) < 0.0);
    // The wheel is the joint's first side, or the joint's axis points the other way.
    assert!(ratio(second(2, 0, false), false) > 0.0);
    assert!(ratio(second(0, 2, true), false) > 0.0);
    // The connector's axis is what the coupling turns about.
    assert!(ratio(second(0, 2, false), true) > 0.0);
    assert!(ratio(second(0, 2, true), true) < 0.0);
}

#[test]
fn a_rack_and_a_screw_tie_a_turn_to_a_slide() {
    let made = |coupling, down| {
        let (links, notes) = motion_links(&assembly(vec![
            joint(0, 1, axis(0.0, false), slides(6.0)),
            joint(0, 2, axis(0.0, down), turns(0.5)),
            Joint {
                frame_b: axis(0.0, down),
                ..joint(1, 2, axis(0.0, false), couples(coupling))
            },
        ]));
        assert!(notes.is_empty(), "{notes:?}");
        // The first joint drives, so the slide does; the ratio is the other way around.
        assert_eq!((links[0].driver, links[0].follower), ((0, 0), (1, 0)));
        assert!((links[0].ratio * 6.0 + links[0].offset - 0.5).abs() < 1e-12);
        1.0 / links[0].ratio
    };
    assert!((made(Coupling::Rack { radius: 8.0 }, false) - 8.0).abs() < 1e-9);
    // A rack follows the turn about the wheel's own axis; a screw, about the line both share.
    assert!((made(Coupling::Rack { radius: 8.0 }, true) - 8.0).abs() < 1e-9);
    let pitch = 3.0 / std::f64::consts::TAU;
    assert!((made(Coupling::Screw { pitch: 3.0 }, false) + pitch).abs() < 1e-9);
    assert!((made(Coupling::Screw { pitch: 3.0 }, true) - pitch).abs() < 1e-9);
}

#[test]
fn a_part_fixed_to_a_wheel_is_that_wheel() {
    // The gear names part 3, which is fixed to the wheel, part 2.
    let (links, notes) = motion_links(&assembly(vec![
        joint(0, 1, axis(0.0, false), turns(0.0)),
        joint(0, 2, axis(30.0, false), turns(0.0)),
        joint(2, 3, IDENTITY, Motion::Rigid),
        Joint {
            b: vec![3],
            ..coupled(false, GEARS)
        },
    ]));
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(links.len(), 1);
}

#[test]
fn a_joint_follows_one_other_and_a_loop_of_couplings_is_named() {
    let gears = |a: usize, b: usize| Joint {
        frame_b: axis(10.0 * b as f64, false),
        ..joint(a, b, axis(10.0 * a as f64, false), couples(GEARS))
    };
    let (links, notes) = motion_links(&assembly(vec![
        joint(0, 1, axis(10.0, false), turns(0.0)),
        joint(0, 2, axis(20.0, false), turns(0.0)),
        joint(0, 3, axis(30.0, false), turns(0.0)),
        gears(1, 3),
        gears(2, 3),
        gears(1, 2),
    ]));
    let followers: Vec<_> = links.iter().map(|link| link.follower.0).collect();
    assert_eq!(followers, [2, 1]);
    // Part 3 drives part 2, by the ratio of the pair the other way around.
    assert!((links[1].ratio + 2.0).abs() < 1e-12);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].starts_with("joint \"Test joint\": the joints its parts move on are linked"));
}

#[test]
fn a_coupling_with_nothing_to_link_is_named() {
    let hinge = joint(0, 1, axis(0.0, false), turns(0.0));
    let cases = [
        // The second wheel has no hinge.
        (
            vec![hinge.clone(), coupled(false, GEARS)],
            "needs one hinge",
        ),
        // Its hinge is somewhere else.
        (
            vec![
                hinge.clone(),
                joint(0, 2, axis(25.0, false), turns(0.0)),
                coupled(false, GEARS),
            ],
            "needs one hinge",
        ),
        // It turns on the first wheel, not on the frame.
        (
            vec![
                hinge.clone(),
                joint(1, 2, axis(30.0, false), turns(0.0)),
                coupled(false, GEARS),
            ],
            "different parts",
        ),
        (
            vec![
                hinge,
                joint(0, 2, axis(30.0, false), turns(0.0)),
                Joint {
                    suppressed: true,
                    ..coupled(false, GEARS)
                },
            ],
            "suppressed in the file",
        ),
    ];
    for (joints, reason) in cases {
        let (links, notes) = motion_links(&assembly(joints));
        assert!(links.is_empty());
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains(reason), "{notes:?}");
    }
}
