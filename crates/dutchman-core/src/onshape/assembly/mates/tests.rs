//! Synthetic mates between two parts. Expected values come from the positions each test states.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
use std::collections::BTreeMap;
use std::f64::consts::PI;

use cadmpeg_ir::design::ops::shared::{Joint as Source, JointOffset};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::scalar::{Angle, Length};
use serde::de::DeserializeOwned;
use serde_json::json;

use super::*;
use crate::assembly::Placement;

const A: &str = "onshape:model:occurrence#a";
const B: &str = "onshape:model:occurrence#b";
const ROOT: &str = "onshape:model:product#root";

fn typed<T: DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

/// A connector on `part` at `x` along x, with z up, or down when `down`.
fn connector(part: &str, x: f64, down: bool) -> Value {
    connector_at(&[part], x, down)
}

/// A connector on the part that `path` leads to, as [`connector`].
fn connector_at(path: &[&str], x: f64, down: bool) -> Value {
    let path: Vec<Value> = path
        .iter()
        .map(|id| json!({"occurrence": {"kind": "occurrence", "value": id}}))
        .collect();
    let s = if down { -1.0 } else { 1.0 };
    let vector = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
    json!({"kind": "frame", "inputs": [{
            "role": {"subject": "whole", "relation": {"kind": "coincident"}},
            "reference": {"kind": "picks", "value": {"at": {"kind": "input"},
                "picks": {"kind": "named", "value": [{"target": {"kind": "component"},
                    "context": {"kind": "occurrence", "value": path}}]}}}}],
        "after": [], "resolved_in": {},
        "resolved": {"origin": vector(x, 0.0, 0.0), "x_axis": vector(1.0, 0.0, 0.0),
            "y_axis": vector(0.0, s, 0.0), "z_axis": vector(0.0, 0.0, s)}})
}

/// A mate from A's connector, 10 mm along A, to B's, at B's origin. B's faces down when the
/// connectors are `opposed`.
fn mate(motion: JointMotion, limits: Vec<AxisLimits>, opposed: bool) -> CadIr {
    let mut ir = CadIr::empty();
    ir.design.features.push(Feature {
        id: typed(json!("onshape:model:joint#m")),
        name: None,
        suppressed: Some(Dimension::Literal(false)),
        definition: cadmpeg_ir::design::feature::FeatureDefinition {
            operation: FeatureOperation::Joint(Box::new(Source {
                connectors: [
                    typed(connector(A, 10.0, false)),
                    typed(connector(B, 0.0, opposed)),
                ],
                kind: JointKind::Motion {
                    motion,
                    axes: None,
                    offset: JointOffset {
                        x: None,
                        y: None,
                        z: None,
                        angle: None,
                    },
                    limits,
                    drives: Vec::new(),
                },
                alignment: Some(if opposed {
                    Alignment::Opposed
                } else {
                    Alignment::Aligned
                }),
                native_options: Default::default(),
                source_settings: Default::default(),
            })),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: None,
    });
    ir
}

fn turned(angle: f64, x: f64, z: f64) -> Placement3x4 {
    let (s, c) = angle.sin_cos();
    [[c, -s, 0.0, x], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, z]]
}

/// Reads `ir` with A at the origin and B at `b`.
fn placed(ir: &CadIr, b: Placement3x4) -> (Mates, [Placement; 2]) {
    let placements = [IDENTITY, b].map(|transform| Placement {
        unproven: false,
        name: None,
        part: 0,
        transform,
        hidden: false,
    });
    let sites: Sites = [(A, 0, IDENTITY), (B, 1, b)]
        .into_iter()
        .map(|(id, index, world)| {
            (
                id.to_owned(),
                Some(Site {
                    path: vec![index],
                    own: vec![index],
                    world,
                    ..Default::default()
                }),
            )
        })
        .collect();
    let mates = read(ir, &[ROOT], &sites);
    for joint in &mates.joints {
        // Every joint closes at the saved positions, so opening the design moves nothing.
        let at = |path: &[usize]| path.first().map_or(IDENTITY, |i| placements[*i].transform);
        let first = compose(&compose(&at(&joint.a), &joint.frame_a), &joint.meeting());
        let second = compose(&at(&joint.b), &joint.frame_b);
        for (a, b) in first.iter().flatten().zip(second.iter().flatten()) {
            assert!((a - b).abs() < 1e-9, "{joint:?}");
        }
    }
    (mates, placements)
}

fn texts(mates: &Mates) -> Vec<&str> {
    mates.notes.iter().map(|note| note.text.as_str()).collect()
}

fn angles(min: Option<f64>, max: Option<f64>) -> Vec<AxisLimits> {
    let bound = |v: Option<f64>| v.map(|v| Dimension::Literal(Angle::new(v).unwrap()));
    vec![AxisLimits::Rotation {
        axis: FrameAxis::Z,
        limits: Some(Bounds {
            min: bound(min),
            max: bound(max),
        }),
        rest: None,
    }]
}

fn lengths(min: Option<f64>, max: Option<f64>) -> Vec<AxisLimits> {
    let bound = |v: Option<f64>| v.map(|v| Dimension::Literal(Length::new(v).unwrap()));
    vec![AxisLimits::Translation {
        axis: FrameAxis::Z,
        limits: Some(Bounds {
            min: bound(min),
            max: bound(max),
        }),
        rest: None,
    }]
}

const REVOLUTE: JointMotion = JointMotion::Revolute { axis: FrameAxis::Z };
const SLIDER: JointMotion = JointMotion::Slider { axis: FrameAxis::Z };

fn revolute(mates: &Mates) -> (f64, Option<(f64, f64)>) {
    match &mates.joints[0].motion {
        Motion::Revolute { angle, limits } => (*angle, *limits),
        other => panic!("{other:?}"),
    }
}

fn slider(mates: &Mates) -> (f64, Option<(f64, f64)>) {
    match &mates.joints[0].motion {
        Motion::Slider { distance, limits } => (*distance, *limits),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_hinge_saved_away_from_zero_keeps_its_range_from_there() {
    // B stands 30° round from where the connectors line up, and may turn from -10° to 90°:
    // 40° back and 60° on from here. B's connector faces up or down; the angle is about A's z.
    let deg = PI / 180.0;
    for opposed in [false, true] {
        let ir = mate(
            REVOLUTE,
            angles(Some(-10.0 * deg), Some(90.0 * deg)),
            opposed,
        );
        let (mates, _) = placed(&ir, turned(30.0 * deg, 10.0, 0.0));
        let (angle, limits) = revolute(&mates);
        let (min, max) = limits.unwrap();
        assert!((min - angle + 40.0 * deg).abs() < 1e-9, "{opposed}");
        assert!((max - angle - 60.0 * deg).abs() < 1e-9, "{opposed}");
        assert_eq!(mates.joints[0].flip, !opposed);
        assert!(mates.notes.is_empty(), "{:?}", mates.notes);
    }
}

#[test]
fn a_slide_saved_away_from_zero_keeps_its_range_from_there() {
    // B stands 7 mm up, and may travel from -5 to 20 mm: 12 mm down and 13 mm up from here.
    for opposed in [false, true] {
        let ir = mate(SLIDER, lengths(Some(-5.0), Some(20.0)), opposed);
        let (mates, _) = placed(&ir, turned(0.0, 10.0, 7.0));
        let (distance, limits) = slider(&mates);
        let (min, max) = limits.unwrap();
        assert!((min - distance + 12.0).abs() < 1e-9, "{opposed}");
        assert!((max - distance - 13.0).abs() < 1e-9, "{opposed}");
        assert!(mates.notes.is_empty(), "{:?}", mates.notes);
    }
}

#[test]
fn an_angle_is_taken_in_the_turn_its_limits_hold_it_in() {
    // Saved at -90°, which is 270° in a range from 180° to 300°.
    let ir = mate(
        REVOLUTE,
        angles(Some(PI), Some(300.0_f64.to_radians())),
        false,
    );
    let (mates, _) = placed(&ir, turned(-PI / 2.0, 10.0, 0.0));
    let (angle, limits) = revolute(&mates);
    assert!((angle - 1.5 * PI).abs() < 1e-9);
    assert_eq!(limits, Some((PI, 300.0_f64.to_radians())));
}

#[test]
fn limits_that_can_not_be_kept_are_named_and_the_joint_stays() {
    for (limits, reason) in [
        (
            angles(Some(-1.0), None),
            "joint 1: its limit on one side only is left out",
        ),
        (
            angles(None, Some(1.0)),
            "joint 1: its limit on one side only is left out",
        ),
        (
            angles(Some(1.0), Some(2.0)),
            "joint 1: its limits are left out: its angle lies outside them",
        ),
        (
            angles(Some(1.0), Some(-1.0)),
            "joint 1: its limits are left out: the smallest is above the largest",
        ),
        (
            angles(Some(-3.0 * PI), Some(3.0 * PI)),
            "joint 1: its limits are left out: they span a full turn or more, and the file does \
             not say which turn it is in",
        ),
        (
            lengths(Some(-1.0), Some(1.0)),
            "joint 1: its limits are left out: they are not on the axis it moves on",
        ),
    ] {
        let (mates, _) = placed(&mate(REVOLUTE, limits, false), turned(0.5, 10.0, 0.0));
        let (angle, limits) = revolute(&mates);
        assert!((angle - 0.5).abs() < 1e-9);
        assert_eq!(limits, None);
        assert_eq!(texts(&mates), [reason]);
        assert_eq!(mates.left_out, 0);
    }
    let (mates, _) = placed(
        &mate(SLIDER, lengths(Some(0.0), Some(5.0)), false),
        turned(0.0, 10.0, 7.0),
    );
    assert_eq!(slider(&mates).1, None);
    assert_eq!(
        texts(&mates),
        ["joint 1: its limits are left out: its position lies outside them"]
    );
}

#[test]
fn a_limit_bound_to_a_parameter_uses_its_value() {
    let bound = |key: &str| {
        Some(Dimension::Parameter(typed(json!(format!(
            "onshape:design:parameter#{key}"
        )))))
    };
    let limits = vec![AxisLimits::Translation {
        axis: FrameAxis::Z,
        limits: Some(Bounds {
            min: bound("min"),
            max: bound("max"),
        }),
        rest: None,
    }];
    let mut ir = mate(SLIDER, limits, false);
    let parameter = |key: &str, text: &str, value: Option<f64>| -> DesignParameter {
        let mut row = json!({"id": format!("onshape:design:parameter#{key}"), "scope": ROOT,
            "name": key, "kind": {"kind": "quantity",
                "value": {"length": 1, "mass": 0, "angle": 0, "time": 0}},
            "definition": {"kind": "expression", "value": {"kind": "neutral",
                "value": {"text": text, "refs": [], "measures": []}}},
            "native_options": {}, "source_settings": {}});
        if let Some(value) = value {
            row["value"] = json!({"kind": "number", "value": value});
        }
        typed(row)
    };
    // One number is stored; the other is worked out from the expression.
    ir.design.parameters = vec![
        parameter("min", "1[mm]", Some(1.0)),
        parameter("max", "2[cm]", None),
    ];
    let (mates, _) = placed(&ir, turned(0.0, 10.0, 7.0));
    assert_eq!(slider(&mates).1, Some((1.0, 20.0)), "{:?}", mates.notes);

    ir.design.parameters.pop();
    let (mates, _) = placed(&ir, turned(0.0, 10.0, 7.0));
    assert_eq!(slider(&mates).1, None);
    assert_eq!(
        texts(&mates),
        ["joint 1: its limits are left out: their value can't be read"]
    );
}

#[test]
fn a_kind_without_a_joint_is_named_and_left_out() {
    let axis = FrameAxis::Z;
    for (motion, kind) in [
        (JointMotion::Cylindrical { axis }, "cylindrical"),
        (JointMotion::Planar { axis }, "planar"),
        (JointMotion::Ball, "ball"),
        (
            JointMotion::PinSlot {
                axis,
                slide: FrameAxis::X,
            },
            "pin-slot",
        ),
    ] {
        let (mates, _) = placed(&mate(motion, Vec::new(), false), turned(0.0, 10.0, 0.0));
        assert!(mates.joints.is_empty());
        assert_eq!((mates.total, mates.left_out), (1, 1));
        assert_eq!(
            texts(&mates),
            [format!(
                "joint 1: {kind} joints are not converted yet; its parts stay at their saved \
                 positions"
            )]
        );
    }
}

#[test]
fn a_fastened_mate_holds_its_parts_only_where_the_file_explains_them() {
    let (mates, _) = placed(
        &mate(JointMotion::Rigid, Vec::new(), true),
        turned(0.0, 10.0, 0.0),
    );
    assert_eq!(mates.joints[0].motion, Motion::Rigid);
    assert!(mates.notes.is_empty());
    // 3 mm apart with nothing to explain it, then with a value the reader could not read.
    let mut ir = mate(JointMotion::Rigid, Vec::new(), true);
    let (mates, _) = placed(&ir, turned(0.0, 10.0, 3.0));
    assert!(mates.joints.is_empty());
    ir.design.features[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    let (mates, _) = placed(&ir, turned(0.0, 10.0, 3.0));
    assert_eq!(mates.joints.len(), 1);
    assert_eq!(mates.notes.len(), 1);
}

#[test]
fn unread_values_leave_the_limits_out() {
    let mut ir = mate(SLIDER, lengths(Some(-5.0), Some(20.0)), false);
    ir.design.features[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    let (mates, _) = placed(&ir, turned(0.0, 10.0, 7.0));
    assert_eq!(slider(&mates).1, None);
    assert_eq!(
        texts(&mates),
        [
            "joint 1: it is written, but its limits or offset can't be read yet, so it can move \
          further than in the original"
        ]
    );
}

#[test]
fn a_fixed_part_is_held_to_the_design() {
    let ir = with_fixed(&["onshape:model:occurrence#inner"]);
    let (mates, _) = placed(&ir, turned(0.0, 10.0, 7.0));
    assert_eq!(mates.joints.len(), 2);
    assert!(mates.joints[1].a.is_empty());
    assert_eq!(mates.joints[1].b, [0]);
    assert_eq!(mates.joints[1].motion, Motion::Rigid);
    assert_eq!(mates.notes.len(), 1);
    assert!(mates.notes[0]
        .text
        .starts_with("fixed instances not held in place: 1;"));
}

#[test]
fn a_part_fixed_inside_a_sub_assembly_is_not_held_to_the_design() {
    // Both parts are placed. The inner one is not an occurrence of the root assembly, also when
    // the design was read as one flat list of parts.
    const INNER: &str = "onshape:model:occurrence#inner";
    let ir = with_fixed(&[INNER]);
    for path in [vec![1, 0], vec![2]] {
        let sites: Sites = [(A, vec![0]), (B, vec![1]), (INNER, path)]
            .into_iter()
            .map(|(id, path)| {
                let world = turned(0.0, if id == B { 10.0 } else { 0.0 }, 0.0);
                let site = Site {
                    own: path.clone(),
                    path,
                    world,
                    ..Default::default()
                };
                (id.to_owned(), Some(site))
            })
            .collect();
        let mates = read(&ir, &[ROOT], &sites);
        let held: Vec<_> = mates.joints.iter().filter(|j| j.a.is_empty()).collect();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].b, [0]);
        assert_eq!(mates.notes.len(), 1);
        assert!(mates.notes[0]
            .text
            .starts_with("fixed instances not held in place: 1;"));
    }
}

const FIRST: &str = "onshape:model:occurrence#first";
const SECOND: &str = "onshape:model:occurrence#second";
const DESK: &str = "onshape:model:occurrence#desk";

/// A sub-assembly of A and B placed twice, 100 mm apart along y, and a desk. B is at 10 mm along
/// x in the first copy and at `second` in the other. Equal copies share their parts.
fn two_copies(second: f64) -> Sites {
    let equal = second == 10.0;
    let mut sites = Sites::new();
    for (index, (copy, b)) in [(FIRST, 10.0), (SECOND, second)].into_iter().enumerate() {
        let at = |x: f64| -> Placement3x4 {
            let mut at = turned(0.0, x, 0.0);
            at[1][3] = 100.0 * index as f64;
            at
        };
        let holder = Site {
            path: vec![index],
            own: vec![index],
            world: at(0.0),
            ..Default::default()
        };
        sites.insert(copy.to_owned(), Some(holder));
        for (inner, (part, x)) in [(A, 0.0), (B, b)].into_iter().enumerate() {
            // The file has one occurrence for both copies: the second one gets its own id.
            let id = if index == 0 {
                part.to_owned()
            } else {
                format!("{}:{copy}", json!([part, index + 1]))
            };
            let site = Site {
                path: vec![if equal { 0 } else { index }, inner],
                own: vec![index, inner],
                world: at(x),
                above: vec![copy.to_owned()],
                copy: equal.then(|| (1, at(0.0))),
            };
            sites.insert(id, Some(site));
        }
    }
    let desk = Site {
        path: vec![2],
        own: vec![2],
        world: IDENTITY,
        ..Default::default()
    };
    sites.insert(DESK.to_owned(), Some(desk));
    sites
}

/// A fastened mate between the parts `first` and `second` lead to, `x` along the first one, that
/// the assembly `owner` states.
fn fastened(first: &[&str], x: f64, second: &[&str], owner: &str) -> CadIr {
    let mut ir = mate(JointMotion::Rigid, Vec::new(), false);
    let feature = &mut ir.design.features[0];
    feature.component = Some(typed(json!(owner)));
    let FeatureOperation::Joint(source) = &mut feature.definition.operation else {
        panic!("not a mate");
    };
    source.connectors = [
        typed(connector_at(first, x, false)),
        typed(connector_at(second, 0.0, false)),
    ];
    ir
}

#[test]
fn a_mate_to_a_part_of_the_second_copy_joins_that_copy() {
    // The copies differ, so each has its own parts. B is at 30 mm in the second one.
    let mut ir = fastened(&[DESK], 30.0, &[SECOND, B], ROOT);
    let FeatureOperation::Joint(source) = &mut ir.design.features[0].definition.operation else {
        panic!("not a mate");
    };
    let mut on_desk = connector_at(&[DESK], 30.0, false);
    on_desk["resolved"]["origin"]["y"] = json!(100.0);
    source.connectors[0] = typed(on_desk.clone());
    let mates = read(&ir, &[ROOT], &two_copies(30.0));
    assert_eq!(texts(&mates), Vec::<&str>::new());
    assert_eq!(mates.joints.len(), 1);
    assert_eq!(mates.joints[0].a, [2]);
    assert_eq!(mates.joints[0].b, [1, 1]);

    // Equal copies are one component, so the joint holds the second copy, where B is in it.
    on_desk["resolved"]["origin"]["x"] = json!(10.0);
    let FeatureOperation::Joint(source) = &mut ir.design.features[0].definition.operation else {
        panic!("not a mate");
    };
    source.connectors[0] = typed(on_desk);
    let mates = read(&ir, &[ROOT], &two_copies(10.0));
    assert_eq!(texts(&mates), [format!("joint 1: {WHOLE_COPY}")]);
    assert_eq!(mates.joints.len(), 1);
    assert_eq!(mates.joints[0].b, [1]);
    assert!((mates.joints[0].frame_b[0][3] - 10.0).abs() < 1e-9);
    assert!(mates.joints[0].frame_b[1][3].abs() < 1e-9);
}

#[test]
fn a_mate_that_does_not_say_which_copy_it_joins_is_left_out() {
    let ir = fastened(&[DESK], 10.0, &[B], ROOT);
    for second in [10.0, 30.0] {
        let mates = read(&ir, &[ROOT], &two_copies(second));
        assert!(mates.joints.is_empty());
        assert_eq!(mates.left_out, 1);
        assert_eq!(
            texts(&mates),
            [format!(
                "joint 1: {PLACED_TWICE}; its parts stay at their saved positions"
            )]
        );
    }
}

#[test]
fn a_mate_inside_a_sub_assembly_is_written_in_each_copy_that_differs() {
    const INNER: &str = "onshape:model:product#inner";
    let ir = fastened(&[A], 10.0, &[B], INNER);
    let ends = |second: f64| {
        let mates = read(&ir, &[ROOT], &two_copies(second));
        let ends: Vec<_> = mates
            .joints
            .iter()
            .map(|joint| (joint.a.clone(), joint.b.clone()))
            .collect();
        (ends, mates.left_out, mates.notes.len())
    };
    // Equal copies are one component with one joint.
    assert_eq!(ends(10.0), (vec![(vec![0, 0], vec![0, 1])], 0, 0));
    // The second copy's B isn't where the mate holds it, and that is said.
    assert_eq!(ends(30.0), (vec![(vec![0, 0], vec![0, 1])], 0, 1));

    // Copies that differ elsewhere each have the joint between their own parts.
    let mut sites = two_copies(30.0);
    for site in sites.values_mut().flatten() {
        if site.own == [1, 1] {
            site.world[0][3] = 10.0;
        }
    }
    let mates = read(&ir, &[ROOT], &sites);
    assert_eq!(texts(&mates), Vec::<&str>::new());
    assert_eq!(mates.joints.len(), 2);
    assert_eq!(mates.joints[1].a, [1, 0]);
    assert_eq!(mates.joints[1].b, [1, 1]);

    // A copy without one of the parts can't have the joint, and that is said.
    let mut sites = two_copies(30.0);
    sites.retain(|_, site| site.as_ref().is_none_or(|site| site.own != [1, 1]));
    let mates = read(&ir, &[ROOT], &sites);
    assert_eq!(mates.joints.len(), 1);
    assert_eq!(mates.left_out, 0);
    assert_eq!(
        texts(&mates),
        [format!(
            "joint 1: in a copy of its sub-assembly, {NOT_THERE}; its parts stay at their saved \
             positions"
        )]
    );
}

/// A slider mate whose root assembly places A and B and fixes A. The `inner` occurrences are fixed
/// too, but the root assembly does not place them itself.
fn with_fixed(inner: &[&str]) -> CadIr {
    let mut ir = mate(SLIDER, Vec::new(), false);
    let mut root = cadmpeg_ir::products::ProductDefinition::new(
        typed(json!(ROOT)),
        cadmpeg_ir::products::Storage::Embedded,
    );
    root.occurrences = vec![typed(json!(A)), typed(json!(B))];
    ir.model.product_definitions.push(root);
    let fixed = OccurrenceDesign {
        configuration: None,
        arrangements: Vec::new(),
        grounded: Some(true),
        flexible: None,
        parameters: BTreeMap::new(),
    };
    ir.design.scopes.push(DesignScope {
        definition: typed(json!(ROOT)),
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: Default::default(),
        occurrences: std::iter::once(&A)
            .chain(inner)
            .map(|id| (typed(json!(id)), fixed.clone()))
            .collect(),
        current: Vec::new(),
        unproduced: Default::default(),
        unstated: None,
    });
    ir
}
