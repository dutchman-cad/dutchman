//! The joints of an assembly for `assembly.json`: what each one joins, its two frames where the
//! parts are placed, where it is now, and how far it may move. A joint that can't be stated
//! exactly stays in the list with the reason.

use std::f64::consts::TAU;

use dutchman_core::placement::{column, compose, inverse, rigid, Placement3x4, IDENTITY};
use dutchman_core::{Assembly, JointRange, RecordedJoint, StatedJoint};
use serde_json::{json, Map, Value};

use super::assembly::{held_path, Owners};

/// How far (mm) a frame may be from where its joint holds it, as when joints are written.
const NEAR: f64 = 1e-3;

/// How far the cosine of an angle that should be 0 or 180 degrees may be from 1.
const PARALLEL: f64 = 1e-9;

const APART: &str = "its parts are not placed where it holds them";

/// The joints in the order they are read, and the paths of the instances they fix to the ground.
/// `owners` keeps what was worked out for each level the joints go through.
pub(super) fn describe<'a>(
    assembly: &'a Assembly,
    owners: &mut Owners<'a>,
) -> (Vec<Value>, Vec<Vec<String>>) {
    let mut grounded = Vec::new();
    let rows = assembly
        .recorded_joints
        .iter()
        .enumerate()
        .map(|(index, joint)| {
            let mut row = Map::new();
            row.insert("id".into(), json!(format!("joint-{}", index + 1)));
            row.insert("source_id".into(), json!(joint.id));
            row.insert("name".into(), json!(joint.name));
            row.insert("type".into(), json!(kind(joint)));
            row.insert("suppressed".into(), json!(joint.suppressed));
            // No reader states it yet.
            row.insert("locked".into(), Value::Null);
            let said = joint
                .stated
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|stated| described(assembly, owners, joint, stated, &mut grounded));
            match said {
                Ok(fields) => {
                    row.insert("state".into(), json!("described"));
                    row.extend(fields);
                }
                Err(reason) => {
                    row.insert("state".into(), json!("unread"));
                    row.insert("reason".into(), json!(reason));
                }
            }
            Value::Object(row)
        })
        .collect();
    grounded.sort();
    grounded.dedup();
    (rows, grounded)
}

/// The type of a joint, in the words of `assembly.json`. `None` for a kind it has no word for.
fn kind(joint: &RecordedJoint) -> Option<&'static str> {
    Some(match joint.kind.as_deref()? {
        "fixed" => "rigid",
        "revolute" => "revolute",
        "slider" => "slider",
        "cylindrical" => "cylindrical",
        "pin_slot" => "pin_slot",
        "planar" => "planar",
        "ball" => "ball",
        "grounded" => "ground",
        _ => return None,
    })
}

fn described<'a>(
    assembly: &'a Assembly,
    owners: &mut Owners<'a>,
    joint: &RecordedJoint,
    stated: &StatedJoint,
    grounded: &mut Vec<Vec<String>>,
) -> Result<Map<String, Value>, String> {
    let kind = kind(joint).ok_or("joints of its kind aren't described yet")?;
    let mut named = |path: &[usize]| {
        if path.is_empty() {
            return Ok(Vec::new());
        }
        held_path(owners, assembly, path).ok_or("we can't name the instances it joins")
    };
    let (first, second) = (named(&stated.a)?, named(&stated.b)?);
    let mut row = Map::new();
    if kind == "ground" {
        row.insert("first".into(), json!({"instance": first}));
        row.insert("second".into(), json!({"instance": second}));
        if joint.suppressed != Some(true) {
            grounded.push(second);
        }
        return Ok(row);
    }
    let a = compose(&placed(assembly, &stated.a)?, &stated.frame_a);
    let b = compose(&placed(assembly, &stated.b)?, &stated.frame_b);
    for frame in [&a, &b] {
        match rigid(frame) {
            Ok((_, false)) => {}
            Ok((_, true)) => return Err("one of its parts is mirrored".to_owned()),
            Err(why) => return Err(format!("one of its frames can't be used: {why}")),
        }
    }
    // With frames that face each other, the second one seen from the first is the offset the
    // joint states. With frames that point the same way, the offset the writers use runs the other
    // way, and nothing shows which of the two the slide limits follow.
    let same_way = column(&a, 2)
        .iter()
        .zip(column(&b, 2))
        .map(|(a, b)| a * b)
        .sum::<f64>()
        > 0.0;
    if stated.slide.is_some() && same_way {
        return Err(
            "its frames point the same way, and we can't say yet which way its slide limits count"
                .to_owned(),
        );
    }
    let position = match position(kind, stated, &a, &b) {
        Ok(position) => position,
        // A suppressed joint holds nothing, so its parts may be anywhere.
        Err(_) if joint.suppressed == Some(true) => Value::Null,
        Err(reason) => return Err(reason),
    };
    row.insert(
        "first".into(),
        json!({"instance": first, "frame": frame(&a)}),
    );
    row.insert(
        "second".into(),
        json!({"instance": second, "frame": frame(&b)}),
    );
    if let Some(slot) = stated.slot {
        row.insert("slide_direction".into(), json!(column(&a, slot)));
    }
    row.insert("position".into(), position);
    let mut limits = Map::new();
    for (motion, range) in [("turn", stated.turn), ("slide", stated.slide)] {
        if let Some((min, max)) = range {
            let mut bounds = Map::new();
            for (bound, value) in [("min", min), ("max", max)] {
                if let Some(value) = value {
                    bounds.insert(bound.into(), json!(value));
                }
            }
            limits.insert(motion.into(), Value::Object(bounds));
        }
    }
    row.insert("limits".into(), Value::Object(limits));
    if stated.rest {
        row.insert("rest_position".into(), json!("not_described"));
    }
    Ok(row)
}

/// Where the occurrence a path leads to is, in the assembly.
fn placed(assembly: &Assembly, path: &[usize]) -> Result<Placement3x4, String> {
    const UNKNOWN: &str = "the file doesn't state where one of its parts is";
    let mut at = IDENTITY;
    let mut level = Some(assembly);
    for index in path {
        let holder = level.ok_or(UNKNOWN)?;
        let placement = holder.placements.get(*index).ok_or(UNKNOWN)?;
        if placement.unproven {
            return Err(UNKNOWN.to_owned());
        }
        at = compose(&at, &placement.transform);
        level = holder
            .parts
            .get(placement.part)
            .and_then(|part| part.assembly.as_ref());
    }
    Ok(at)
}

fn frame(at: &Placement3x4) -> Value {
    json!({"origin": column(at, 3), "axis": column(at, 2), "second_direction": column(at, 0)})
}

/// Where the free motions of a joint are, measured from its two frames. An error says that the
/// frames are not where the joint holds them.
fn position(
    kind: &str,
    stated: &StatedJoint,
    a: &Placement3x4,
    b: &Placement3x4,
) -> Result<Value, String> {
    // A rigid joint holds its frames together at its offset. The others are measured without it.
    let b = if kind == "rigid" {
        compose(b, &offset(stated))
    } else {
        *b
    };
    let [[r00, _, _, x], [r10, _, _, y], [_, _, r22, z]] = compose(&inverse(a), &b);
    let turn = r10.atan2(r00);
    let holds = |held: bool| held.then_some(()).ok_or_else(|| APART.to_owned());
    if kind == "ball" {
        holds(x.hypot(y).hypot(z) <= NEAR)?;
        return Ok(Value::Null);
    }
    holds((r22.abs() - 1.0).abs() <= PARALLEL)?;
    let [_, _, gap] = stated.offset;
    match kind {
        "rigid" => {
            holds((r00 - 1.0).abs() <= PARALLEL && x.hypot(y).hypot(z) <= NEAR)?;
            Ok(Value::Null)
        }
        "revolute" => {
            holds(x.hypot(y) <= NEAR)?;
            Ok(json!({"turn": turn_within(turn, stated.turn)?}))
        }
        "slider" => {
            holds(x.hypot(y) <= NEAR)?;
            Ok(json!({"slide": within(z, stated.slide, NEAR)?}))
        }
        "cylindrical" => {
            holds(x.hypot(y) <= NEAR)?;
            Ok(json!({
                "turn": turn_within(turn, stated.turn)?,
                "slide": within(z, stated.slide, NEAR)?,
            }))
        }
        "pin_slot" => {
            let (along, across) = if stated.slot == Some(1) {
                (y, x)
            } else {
                (x, y)
            };
            holds(across.abs() <= NEAR && (z - gap).abs() <= NEAR)?;
            Ok(json!({"turn": turn_within(turn, stated.turn)?, "slide": along}))
        }
        "planar" => {
            holds((z - gap).abs() <= NEAR)?;
            Ok(json!({"turn": turn_within(turn, stated.turn)?, "shift": [x, y]}))
        }
        _ => Err("joints of its kind aren't described yet".to_owned()),
    }
}

/// The offset a joint states between its frames: a shift, then a turn about z.
fn offset(stated: &StatedJoint) -> Placement3x4 {
    let (sin, cos) = stated.offset_angle.sin_cos();
    let [x, y, z] = stated.offset;
    [[cos, -sin, 0.0, x], [sin, cos, 0.0, y], [0.0, 0.0, 1.0, z]]
}

fn within(value: f64, range: Option<JointRange>, tolerance: f64) -> Result<f64, String> {
    let (min, max) = range.unwrap_or((None, None));
    if min.is_some_and(|min| value < min - tolerance)
        || max.is_some_and(|max| value > max + tolerance)
    {
        return Err("it is placed outside the limits it states".to_owned());
    }
    Ok(value)
}

/// A measured turn, or the same turn a number of full turns on when only that is in the range.
fn turn_within(turn: f64, range: Option<JointRange>) -> Result<f64, String> {
    // The cosine of a turn this small is still 1 to within `PARALLEL`.
    const TOLERANCE: f64 = 1e-6;
    let further = match range {
        Some((Some(min), _)) => turn + TAU * ((min - TOLERANCE - turn) / TAU).ceil(),
        Some((None, Some(max))) => turn + TAU * ((max + TOLERANCE - turn) / TAU).floor(),
        _ => turn,
    };
    within(turn, range, TOLERANCE).or_else(|_| within(further, range, TOLERANCE))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use dutchman_core::{Format, Placement, Report};
    use std::path::PathBuf;

    fn at(x: f64, y: f64, z: f64) -> Placement3x4 {
        [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]]
    }

    fn turned(angle: f64) -> Placement3x4 {
        let (sin, cos) = angle.sin_cos();
        [
            [cos, -sin, 0.0, 0.0],
            [sin, cos, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]
    }

    /// Two instances of one cube, the first at the origin, with one joint between them. Its
    /// frames are the parts' own, so the second instance's placement is the joint's motion.
    fn joined(kind: &str, second: Placement3x4) -> Assembly {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../dutchman-core/tests/fixtures/synthetic_cube.ipt");
        let cube =
            dutchman_core::read(Format::InventorPart, &path, &mut Report::default()).unwrap();
        let place = |transform| Placement {
            unproven: false,
            name: None,
            part: 0,
            transform,
            hidden: false,
        };
        Assembly {
            own_part: None,
            parts: vec![cube].into(),
            definitions: Vec::new(),
            identities: Vec::new(),
            placements: vec![place(IDENTITY), place(second)],
            joints: Vec::new(),
            left_out: Vec::new(),
            held: Vec::new(),
            joint_notes: Vec::new(),
            recorded_joints: vec![RecordedJoint {
                id: Some("synthetic:test:joint#1".to_owned()),
                name: Some("Hinge".to_owned()),
                kind: Some(kind.to_owned()),
                suppressed: Some(false),
                stated: Ok(StatedJoint {
                    a: vec![0],
                    b: vec![1],
                    frame_a: IDENTITY,
                    frame_b: IDENTITY,
                    offset: [0.0; 3],
                    offset_angle: 0.0,
                    turn: None,
                    slide: None,
                    slot: None,
                    rest: false,
                }),
            }],
            stored_placements: Vec::new(),
        }
    }

    fn stated(assembly: &mut Assembly) -> &mut StatedJoint {
        assembly.recorded_joints[0].stated.as_mut().unwrap()
    }

    fn only(assembly: &Assembly) -> Value {
        let (rows, grounded) = describe(assembly, &mut Owners::default());
        assert_eq!(rows.len(), 1);
        assert!(grounded.is_empty());
        rows[0].clone()
    }

    #[track_caller]
    fn refused(assembly: &Assembly, word: &str) {
        let row = only(assembly);
        assert_eq!(row["state"], "unread", "{row}");
        assert!(row["reason"].as_str().unwrap().contains(word), "{row}");
        assert_eq!(row["name"], "Hinge");
        assert!(row.get("first").is_none(), "{row}");
    }

    #[test]
    fn a_revolute_joint_has_its_frames_position_and_limits() {
        let mut hinge = compose(&at(0.0, 0.0, 4.0), &turned(0.5));
        let mut assembly = joined("revolute", hinge);
        stated(&mut assembly).turn = Some((Some(-1.0), Some(1.0)));
        let row = only(&assembly);
        assert_eq!(row["id"], "joint-1");
        assert_eq!(row["source_id"], "synthetic:test:joint#1");
        assert_eq!(row["state"], "described");
        assert_eq!(row["type"], "revolute");
        assert_eq!(row["suppressed"], false);
        assert_eq!(row["first"]["instance"], json!(["instance-1"]));
        assert_eq!(row["second"]["instance"], json!(["instance-2"]));
        assert_eq!(
            row["second"]["frame"]["origin"],
            json!([0.0, 0.0, 4.0]),
            "{row}"
        );
        assert_eq!(row["second"]["frame"]["axis"], json!([0.0, 0.0, 1.0]));
        assert!((row["position"]["turn"].as_f64().unwrap() - 0.5).abs() < 1e-12);
        assert_eq!(row["limits"], json!({"turn": {"min": -1.0, "max": 1.0}}));
        assert!(row.get("rest_position").is_none());
        // A part off the axis is not where the joint holds it.
        hinge[0][3] = 0.01;
        refused(&joined("revolute", hinge), "not placed where it holds them");
    }

    #[test]
    fn a_turn_is_measured_in_the_range_the_file_states() {
        let mut assembly = joined("revolute", turned(-0.5));
        stated(&mut assembly).turn = Some((Some(0.0), Some(6.0)));
        let row = only(&assembly);
        assert!((row["position"]["turn"].as_f64().unwrap() - (TAU - 0.5)).abs() < 1e-9);
        stated(&mut assembly).turn = Some((Some(0.0), Some(1.0)));
        refused(&assembly, "outside the limits");
        stated(&mut assembly).turn = Some((None, Some(-1.0)));
        let row = only(&assembly);
        assert_eq!(row["limits"], json!({"turn": {"max": -1.0}}));
    }

    #[test]
    fn slide_limits_are_said_only_between_frames_that_face_each_other() {
        let facing = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
        ];
        for kind in ["slider", "cylindrical"] {
            let mut assembly = joined(kind, at(0.0, 0.0, 7.0));
            stated(&mut assembly).slide = Some((Some(0.0), Some(10.0)));
            refused(&assembly, "which way its slide limits count");
            stated(&mut assembly).frame_b = facing;
            let row = only(&assembly);
            assert_eq!(row["state"], "described", "{row}");
            assert_eq!(row["limits"], json!({"slide": {"min": 0.0, "max": 10.0}}));
            assert!((row["position"]["slide"].as_f64().unwrap() - 7.0).abs() < 1e-9);
        }
    }

    #[test]
    fn frames_that_face_each_other_measure_the_same_turn() {
        let facing = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
        ];
        let mut assembly = joined("revolute", turned(0.5));
        stated(&mut assembly).frame_b = facing;
        let row = only(&assembly);
        assert!((row["position"]["turn"].as_f64().unwrap() - 0.5).abs() < 1e-12);
        assert_eq!(row["second"]["frame"]["axis"][2], -1.0);
    }

    #[test]
    fn each_type_has_the_position_of_its_own_free_motions() {
        let moved = compose(&at(3.0, 0.0, 0.0), &turned(0.25));
        for (kind, second, slot, position) in [
            ("fixed", IDENTITY, None, Value::Null),
            ("ball", turned(0.25), None, Value::Null),
            ("slider", at(0.0, 0.0, 7.0), None, json!({"slide": 7.0})),
            (
                "cylindrical",
                at(0.0, 0.0, 7.0),
                None,
                json!({"turn": 0.0, "slide": 7.0}),
            ),
            (
                "pin_slot",
                moved,
                Some(0),
                json!({"turn": 0.25, "slide": 3.0}),
            ),
            (
                "planar",
                moved,
                None,
                json!({"turn": 0.25, "shift": [3.0, 0.0]}),
            ),
        ] {
            let mut assembly = joined(kind, second);
            stated(&mut assembly).slot = slot;
            let row = only(&assembly);
            assert_eq!(row["state"], "described", "{row}");
            let near = |a: &Value, b: &Value| (a.as_f64().unwrap() - b.as_f64().unwrap()).abs();
            match position.as_object() {
                None => assert_eq!(row["position"], Value::Null, "{kind}"),
                Some(fields) => {
                    assert_eq!(row["position"].as_object().unwrap().len(), fields.len());
                    for (key, value) in fields {
                        let found = &row["position"][key];
                        if key == "shift" {
                            assert!(near(&found[0], &value[0]) < 1e-9, "{kind} {found}");
                        } else {
                            assert!(near(found, value) < 1e-9, "{kind} {key} {found}");
                        }
                    }
                }
            }
            assert_eq!(row.get("slide_direction").is_some(), kind == "pin_slot");
        }
    }

    #[test]
    fn parts_a_joint_does_not_hold_leave_it_unread() {
        let tilted = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
        ];
        for (kind, second) in [
            ("fixed", at(1.0, 0.0, 0.0)),
            ("ball", at(1.0, 0.0, 0.0)),
            ("slider", at(1.0, 0.0, 0.0)),
            ("cylindrical", tilted),
            ("pin_slot", at(0.0, 1.0, 0.0)),
            ("planar", at(0.0, 0.0, 1.0)),
        ] {
            let mut assembly = joined(kind, second);
            stated(&mut assembly).slot = (kind == "pin_slot").then_some(0);
            refused(&assembly, "not placed where it holds them");
        }
        // The offset it states puts a rigid joint's parts where they are.
        let mut assembly = joined("fixed", at(1.0, 0.0, 0.0));
        stated(&mut assembly).offset = [-1.0, 0.0, 0.0];
        assert_eq!(only(&assembly)["state"], "described");
    }

    #[test]
    fn a_suppressed_joint_keeps_its_frames_without_a_position() {
        let mut assembly = joined("slider", at(1.0, 0.0, 0.0));
        assembly.recorded_joints[0].suppressed = Some(true);
        let row = only(&assembly);
        assert_eq!(row["state"], "described");
        assert_eq!(row["suppressed"], true);
        assert_eq!(row["position"], Value::Null);
        assert_eq!(row["second"]["frame"]["origin"], json!([1.0, 0.0, 0.0]));
        // The file doesn't say whether it is suppressed.
        let mut assembly = joined("slider", IDENTITY);
        assembly.recorded_joints[0].suppressed = None;
        assert_eq!(only(&assembly)["suppressed"], Value::Null);
    }

    #[test]
    fn a_part_without_a_certain_place_leaves_its_joint_unread() {
        let mut assembly = joined("slider", IDENTITY);
        assembly.placements[1].unproven = true;
        refused(&assembly, "where one of its parts is");
        let mut mirrored = IDENTITY;
        mirrored[0][0] = -1.0;
        refused(&joined("slider", mirrored), "mirrored");
        let mut scaled = IDENTITY;
        scaled[0][0] = 2.0;
        refused(&joined("slider", scaled), "scaled");
        let mut assembly = joined("slider", IDENTITY);
        stated(&mut assembly).b = vec![7];
        refused(&assembly, "name the instances");
    }

    #[test]
    fn an_unread_joint_and_an_unknown_kind_stay_in_the_list() {
        let mut assembly = joined("gears", IDENTITY);
        refused(&assembly, "kind");
        assert_eq!(only(&assembly)["type"], Value::Null);
        assembly.recorded_joints[0].stated = Err("the reason it was given".to_owned());
        refused(&assembly, "the reason it was given");
    }

    #[test]
    fn a_grounded_instance_is_listed_once_by_its_path() {
        let mut assembly = joined("grounded", at(9.0, 0.0, 0.0));
        stated(&mut assembly).a = Vec::new();
        let again = assembly.recorded_joints[0].clone();
        assembly.recorded_joints.push(again);
        let (rows, grounded) = describe(&assembly, &mut Owners::default());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["type"], "ground");
        assert_eq!(rows[0]["first"], json!({"instance": []}));
        assert_eq!(rows[0]["second"], json!({"instance": ["instance-2"]}));
        assert_eq!(grounded, [["instance-2"]]);
        assembly.recorded_joints.truncate(1);
        assembly.recorded_joints[0].suppressed = Some(true);
        assert!(describe(&assembly, &mut Owners::default()).1.is_empty());
    }

    /// 2,000 parts and 4,000 joints: naming them must not work out a level again for each joint.
    #[test]
    fn many_joints_work_out_the_owners_of_each_level_once() {
        const PARTS: usize = 2_000;
        let row = |assembly: &mut Assembly| {
            assembly.placements = (0..PARTS)
                .map(|part| Placement {
                    unproven: false,
                    name: None,
                    part,
                    transform: IDENTITY,
                    hidden: false,
                })
                .collect();
            // Pairs of parts share an identity.
            assembly.identities = (0..PARTS)
                .map(|part| Some(format!("file {}", part / 2)))
                .collect();
        };
        // Only the places in the list matter here, so all the other parts are one shared cube.
        let filled = |first: Option<dutchman_core::Model>| {
            let cube = joined("fixed", IDENTITY).parts;
            let mut parts = joined("fixed", IDENTITY).parts;
            parts.clear();
            if let Some(first) = first {
                parts.push(first);
            }
            while parts.len() < PARTS {
                parts.push_shared(&cube, 0);
            }
            parts
        };
        let mut inner = joined("fixed", IDENTITY);
        row(&mut inner);
        inner.parts = filled(None);
        inner.recorded_joints = Vec::new();
        let mut holder = joined("fixed", IDENTITY).parts.remove(0);
        holder.assembly = Some(inner);
        let mut assembly = joined("fixed", IDENTITY);
        row(&mut assembly);
        assembly.parts = filled(Some(holder));
        let joint = assembly.recorded_joints[0].clone();
        assembly.recorded_joints = (0..4_000)
            .map(|index| {
                let mut joint = joint.clone();
                let stated = joint.stated.as_mut().unwrap();
                stated.a = vec![0, index % PARTS];
                stated.b = vec![(index + 1) % PARTS];
                joint
            })
            .collect();
        let mut owners = Owners::default();
        let (rows, _) = describe(&assembly, &mut owners);
        assert_eq!(rows.len(), 4_000);
        assert!(rows.iter().all(|row| row["state"] == "described"));
        assert_eq!(
            rows[3_998]["first"]["instance"],
            json!(["instance-1", "instance-1999"])
        );
        assert_eq!(rows[3_998]["second"]["instance"], json!(["instance-2000"]));
        // The paths only go through the top level: what is inside is their last step.
        assert_eq!(owners.worked_out, 1);
    }
}
