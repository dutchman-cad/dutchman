//! The own joints of a design inserted more than once, read from the design layer as a
//! conversion reads them.
use super::*;
use crate::test_products::joints::legacy_joints_to_design;

const HAND: &str = "f3d:hand@xref:product-definition#hand";
const OUTER: &str = "f3d:outer@xref:product-definition#outer";
const BLOCK: &str = "f3d:model:component#block";
const PALM: &str = "f3d:hand@model:occurrence#palm";
const FINGER: &str = "f3d:hand@model:occurrence#finger";

/// A placement as the source states it: of a definition that lists what it holds once.
fn row(id: &str, definition: &str, transform: Placement3x4) -> Value {
    json!({"id": id, "prototype": definition, "transform": transform})
}

/// What one insertion of the hand states differently about its finger.
fn finger_override(field: &str, value: Value) -> Value {
    let mut entry = json!({"path": [{"occurrence": {"kind": "occurrence", "value": FINGER}}]});
    entry[field] = value;
    json!([entry])
}

/// The hand, holding a palm and a finger 5 mm along x and 7 mm below it, inserted at x = 100
/// and again, turned, at y = 200. `second` overrides the second insertion. With `nested`, both
/// insertions are inside another inserted design, at x = 1000. `joint` is the hand's own.
fn hands(second: Option<Value>, nested: bool, joint: Value) -> Model {
    overridden_hands([None, second], nested, joint)
}

/// [`hands`] with what each of the two insertions overrides.
fn overridden_hands(overrides: [Option<Value>; 2], nested: bool, joint: Value) -> Model {
    let (part, mut wire) = nested_wire(false, None);
    let file = wire["source"].clone();
    let insertion = |key: u32, transform: Placement3x4| {
        row(&format!("f3d:model:occurrence#{key}"), HAND, transform)
    };
    let mut insertions = [
        insertion(1, at([100.0, 0.0, 0.0], 0.0)),
        insertion(2, at([0.0, 200.0, 0.0], 1.0)),
    ];
    for (insertion, overrides) in insertions.iter_mut().zip(overrides) {
        if let Some(overrides) = overrides {
            insertion["overrides"] = overrides;
        }
    }
    let [straight, turned] = insertions;
    let mut rows = vec![
        straight,
        turned,
        row(PALM, BLOCK, IDENTITY),
        row(FINGER, BLOCK, at([5.0, 0.0, -7.0], 0.0)),
    ];
    let member = |id: &str, label: &str, held: Value| {
        json!({"id": id, "label": label, "occurrences": held,
            "storage": {"kind": "file", "document": {}, "source": file}})
    };
    let insertions = json!(["f3d:model:occurrence#1", "f3d:model:occurrence#2"]);
    let block = wire["model"]["product_definitions"][1].clone();
    let mut definitions = vec![block, member(HAND, "Hand", json!([PALM, FINGER]))];
    let mut top = insertions.clone();
    if nested {
        rows.push(row(
            "f3d:model:occurrence#9",
            OUTER,
            at([1000.0, 0.0, 0.0], 0.0),
        ));
        definitions.push(member(OUTER, "Outer", insertions));
        top = json!(["f3d:model:occurrence#9"]);
    }
    definitions.push(
        json!({"id": "synthetic:fixture:definition#file", "occurrences": top,
            "storage": {"kind": "file", "document": {}}}),
    );
    wire["model"]["product_definitions"] = json!(definitions);
    wire["model"]["occurrences"] = json!(rows);
    wire["model"]["assembly_joints"] = json!([joint]);
    let group = wire["model"]["assembly_joints"][0].get("group").cloned();
    legacy_joints_to_design(&mut wire, HAND, "synthetic:design:container#hand");
    if let Some(group) = group {
        for feature in wire["design"]["features"].as_array_mut().unwrap() {
            if feature["id"] == "synthetic:design:feature#joint0" {
                feature["definition"] = group.clone();
            }
        }
    }
    Model {
        ir: crate::test_products::read(&wire).into(),
        ..part
    }
}

fn side(id: &str, frame: Placement3x4) -> Value {
    json!({"operand": {"container": {"kind": "occurrence", "occurrence": id,
        "occurrence_path": []}, "object": "part", "subelements": []}, "frame": frame})
}

/// The finger on the palm: a slider 7 mm down, or a rigid joint at the same place.
fn finger_joint(kind: &str) -> Value {
    let (kind, height) = if kind == "slider" {
        (json!({"kind": "slider", "distance": 7.0}), 0.0)
    } else {
        (json!({"kind": "fixed"}), -7.0)
    };
    joint(
        1,
        kind,
        side(FINGER, IDENTITY),
        side(PALM, facing(at([5.0, 0.0, height], 0.0))),
    )
}

/// The world placement of each side of each joint, `z` below its insertion.
fn assert_holds(assembly: &Assembly, hands: &[(Placement3x4, f64)]) {
    assert_eq!(assembly.joints.len(), hands.len(), "{:?}", assembly.joints);
    for (joint, (hand, z)) in assembly.joints.iter().zip(hands) {
        let a = world_at(assembly, &joint.a).unwrap();
        let b = world_at(assembly, &joint.b).unwrap();
        assert!(near(&a, &compose(hand, &at([5.0, 0.0, *z], 0.0))), "{a:?}");
        assert!(near(&b, hand), "{b:?}");
    }
}

fn first() -> Placement3x4 {
    at([100.0, 0.0, 0.0], 0.0)
}

fn second() -> Placement3x4 {
    at([0.0, 200.0, 0.0], 1.0)
}

fn lower() -> Value {
    finger_override("transform", json!(at([5.0, 0.0, -12.0], 0.0)))
}

#[test]
fn equal_copies_of_an_inserted_design_share_its_joint() {
    let model = hands(None, false, finger_joint("slider"));
    let (assembly, notes) = local_components(&model).unwrap().unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    // One definition holds both insertions, so the joint is in it once.
    assert_holds(&assembly, &[(first(), -7.0)]);
    assert_eq!(assembly.placements[0].part, assembly.placements[1].part);
}

#[test]
fn copies_placed_differently_each_take_the_joint_with_their_own_value() {
    let model = hands(Some(lower()), false, finger_joint("slider"));
    let (assembly, notes) = local_components(&model).unwrap().unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    assert_holds(&assembly, &[(first(), -7.0), (second(), -12.0)]);
    for (joint, down) in assembly.joints.iter().zip([7.0, 12.0]) {
        let Motion::Slider { distance, .. } = joint.motion else {
            panic!("{:?}", joint.motion);
        };
        assert!((distance.abs() - down).abs() < 1e-9, "{distance}");
    }
}

#[test]
fn a_part_grounded_in_a_design_is_held_in_every_copy_of_it() {
    // The finger stands lower in the second copy, so each copy is a component of its own.
    let ground = json!({"id": "ground", "operands": {"kind": "grounded", "value": {
        "connector": side(FINGER, IDENTITY)}}});
    let model = hands(Some(lower()), false, ground);
    let (assembly, notes) = local_components(&model).unwrap().unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    let held: Vec<_> = assembly
        .held
        .iter()
        .map(|path| world_at(&assembly, path).unwrap())
        .collect();
    for (hand, z) in [(first(), -7.0), (second(), -12.0)] {
        let finger = compose(&hand, &at([5.0, 0.0, z], 0.0));
        assert!(held.iter().any(|world| near(world, &finger)), "{held:?}");
    }
}

#[test]
fn a_place_not_proven_in_the_second_of_two_equal_copies_is_counted() {
    // A record of the finger doesn't read. The saved scene shows where the finger is in the
    // first copy, and says nothing of the second.
    let model = hands(None, false, finger_joint("slider"));
    let mut wire = crate::ir_wire::to_value(&model.ir).unwrap();
    let record = "f3d:Design/BulkStream.dat:design-component-occurrence#40";
    for row in wire["model"]["occurrences"].as_array_mut().unwrap() {
        let native = match row["id"].as_str().unwrap() {
            "f3d:model:occurrence#1" => "f3d:xref:reference#1",
            "f3d:model:occurrence#2" => "f3d:xref:reference#2",
            FINGER => record,
            _ => continue,
        };
        row["native_ref"] = json!(native);
    }
    let [a, b, c] = compose(&first(), &at([5.0, 0.0, -7.0], 0.0));
    wire["native"]["f3d"]["xref_references"] = json!([
        {"id": "f3d:xref:reference#1", "placement_source": {"carrier_record_index": 173}},
        {"id": "f3d:xref:reference#2", "placement_source": {"carrier_record_index": 288}}]);
    wire["native"]["f3d"]["design_component_occurrences"] =
        json!([{"id": record, "record_index": 40, "unread_pose_records": [41]}]);
    wire["native"]["f3d"]["display_poses"] = json!([{"id": "f3d:display:pose#1", "path": [3, 173, 3, 40],
        "transform": [a, b, c, [0.0, 0.0, 0.0, 1.0]],
        "binding": {"state": "bound", "occurrence": FINGER}}]);
    let model = Model {
        ir: crate::ir_wire::from_value(wire).unwrap().into(),
        ..model
    };
    let (assembly, _) = local_components_with_threads(
        &model,
        &BTreeMap::new(),
        1,
        crate::PartPositions::LastShown,
        &mut Report::default(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(assembly.placements[0].part, assembly.placements[1].part);
    let unproven: Vec<bool> = assembly.placements.iter().map(|p| p.unproven).collect();
    assert_eq!(unproven, [false, true]);
}

#[test]
fn a_copy_whose_stored_parts_do_not_hold_the_joint_says_so() {
    let model = hands(Some(lower()), false, finger_joint("fixed"));
    let (assembly, notes) = local_components(&model).unwrap().unwrap();
    assert_holds(&assembly, &[(first(), -7.0)]);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("this joint once"), "{notes:?}");
}

#[test]
fn a_design_inserted_twice_inside_another_takes_its_joint_in_both() {
    let model = hands(Some(lower()), true, finger_joint("slider"));
    let (assembly, notes) = local_components(&model).unwrap().unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    let outer = at([1000.0, 0.0, 0.0], 0.0);
    assert_holds(
        &assembly,
        &[
            (compose(&outer, &first()), -7.0),
            (compose(&outer, &second()), -12.0),
        ],
    );
}

#[test]
fn a_copy_without_one_of_the_parts_leaves_the_joint_out_there() {
    let without = finger_override("suppressed", json!(true));
    let model = hands(Some(without), false, finger_joint("slider"));
    let (assembly, notes) = local_components(&model).unwrap().unwrap();
    assert_holds(&assembly, &[(first(), -7.0)]);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("a copy of its component"), "{notes:?}");
}

#[test]
fn a_first_copy_without_one_of_the_parts_does_not_join_the_next_copys() {
    // The finger's own id is then the one in the second copy.
    for nested in [false, true] {
        let without = finger_override("suppressed", json!(true));
        let model = overridden_hands([Some(without), None], nested, finger_joint("slider"));
        let (assembly, notes) = local_components(&model).unwrap().unwrap();
        let hand = if nested {
            compose(&at([1000.0, 0.0, 0.0], 0.0), &second())
        } else {
            second()
        };
        assert_holds(&assembly, &[(hand, -7.0)]);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("a copy of its component"), "{notes:?}");
    }
}

#[test]
fn a_first_copy_without_a_part_is_not_held_to_the_documents_origin() {
    // The hand's own origin and its finger: the first copy holds no finger.
    let origin = json!({"operand": {"container": {"kind": "root"}, "object": "part",
        "subelements": []}, "frame": at([5.0, 0.0, -7.0], 0.0)});
    let row = joint(
        1,
        json!({"kind": "fixed"}),
        origin,
        side(FINGER, facing(IDENTITY)),
    );
    let without = finger_override("suppressed", json!(true));
    let model = overridden_hands([Some(without), None], false, row);
    let (assembly, notes) = local_components(&model).unwrap().unwrap();
    assert_eq!(assembly.joints.len(), 1, "{:?}", assembly.joints);
    let joint = &assembly.joints[0];
    assert!(joint.b.starts_with(&joint.a) && !joint.a.is_empty());
    let hand = world_at(&assembly, &joint.a).unwrap();
    assert!(near(&hand, &second()), "{hand:?}");
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("a copy of its component"), "{notes:?}");
}

#[test]
fn a_pick_of_an_inserted_designs_own_origin_stays_in_that_design() {
    // The finger on the hand's origin, not on the origin of the design that inserts it.
    let origin = json!({"operand": {"container": {"kind": "root"}, "object": "part",
        "subelements": []}, "frame": at([5.0, 0.0, -7.0], 0.0)});
    let row = joint(
        1,
        json!({"kind": "fixed"}),
        origin,
        side(FINGER, facing(IDENTITY)),
    );
    let model = hands(None, false, row);
    let (assembly, notes) = local_components(&model).unwrap().unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(assembly.joints.len(), 1);
    let joint = &assembly.joints[0];
    assert!(!joint.a.is_empty(), "{joint:?}");
    let finger = world_at(&assembly, &joint.b).unwrap();
    assert!(
        near(&finger, &compose(&first(), &at([5.0, 0.0, -7.0], 0.0))),
        "{finger:?}"
    );
}

/// A rigid group of the finger and `other`, in the hand placed differently twice.
fn assert_rigid_group_holds_each_copy(other: Value) {
    let finger = json!([{"occurrence": {"kind": "occurrence", "value": FINGER}}]);
    let mut row = finger_joint("fixed");
    // Members are a set, which is stated in order.
    let mut members = [other, finger];
    members.sort_by_key(Value::to_string);
    row["group"] = json!({"operation": {"kind": "rigid_group", "value": {
        "members": members,
        "native_options": {}, "source_settings": {}}}});
    let model = hands(Some(lower()), false, row);
    let (assembly, notes) = local_components(&model).unwrap().unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(assembly.joints.len(), 2, "{:?}", assembly.joints);
    for (joint, (hand, z)) in assembly
        .joints
        .iter()
        .zip([(first(), -7.0), (second(), -12.0)])
    {
        let worlds = [&joint.a, &joint.b].map(|path| world_at(&assembly, path).unwrap());
        for expected in [hand, compose(&hand, &at([5.0, 0.0, z], 0.0))] {
            assert!(
                worlds.iter().any(|world| near(world, &expected)),
                "{worlds:?}"
            );
        }
    }
}

#[test]
fn a_rigid_group_holds_each_copy_as_that_copy_stores_it() {
    assert_rigid_group_holds_each_copy(json!([{"occurrence":
        {"kind": "occurrence", "value": PALM}}]));
}

#[test]
fn a_rigid_group_holds_an_inserted_designs_own_origin_in_each_copy() {
    // The empty path is the origin of the design that owns the group.
    assert_rigid_group_holds_each_copy(json!([]));
}

#[test]
fn the_first_copy_says_when_its_stored_parts_do_not_hold_the_joint() {
    let joint = joint(
        1,
        json!({"kind": "fixed"}),
        side(FINGER, IDENTITY),
        side(PALM, facing(at([5.0, 0.0, -12.0], 0.0))),
    );
    let model = hands(Some(lower()), false, joint);
    let (assembly, notes) = local_components(&model).unwrap().unwrap();
    assert_eq!(assembly.joints.len(), 2, "{:?}", assembly.joints);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("at the stated value"), "{notes:?}");
}

#[test]
fn hundreds_of_copies_without_a_part_are_one_report_line() {
    let (part, mut wire) = nested_wire(false, None);
    let file = wire["source"].clone();
    let without = finger_override("suppressed", json!(true));
    let ids: Vec<String> = (1..=300)
        .map(|key| format!("f3d:model:occurrence#{key}"))
        .collect();
    let mut rows = vec![
        row(PALM, BLOCK, IDENTITY),
        row(FINGER, BLOCK, at([5.0, 0.0, -7.0], 0.0)),
    ];
    for (number, id) in (0_u32..).zip(&ids) {
        let mut insertion = row(id, HAND, at([20.0 * f64::from(number), 0.0, 0.0], 0.0));
        if number > 0 {
            insertion["overrides"] = without.clone();
        }
        rows.push(insertion);
    }
    let block = wire["model"]["product_definitions"][1].clone();
    wire["model"]["product_definitions"] = json!([
        block,
        {"id": HAND, "label": "Hand", "occurrences": [PALM, FINGER],
            "storage": {"kind": "file", "document": {}, "source": file}},
        {"id": "synthetic:fixture:definition#file", "occurrences": ids,
            "storage": {"kind": "file", "document": {}}},
    ]);
    wire["model"]["occurrences"] = json!(rows);
    wire["model"]["assembly_joints"] = json!([finger_joint("slider")]);
    legacy_joints_to_design(&mut wire, HAND, "synthetic:design:container#hand");
    let model = Model {
        ir: crate::test_products::read(&wire).into(),
        ..part
    };
    let (assembly, notes) = local_components(&model).unwrap().unwrap();
    assert_eq!(assembly.joints.len(), 1);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].ends_with("(299 copies)"), "{notes:?}");
}

const TOOL: &str = "f3d:model:component#tool";

/// A tool holding a finger, placed inside two different components. Each component builds a tool
/// of its own, so `joint`, which is the tool's, is written once in each and stays inside it.
fn two_parents(mut joint: Value) {
    let (part, mut wire) = nested_wire(false, None);
    let finger = "f3d:model:occurrence#finger";
    let rows = json!([
        row(
            "f3d:model:occurrence#left",
            "f3d:model:component#left",
            IDENTITY
        ),
        row(
            "f3d:model:occurrence#right",
            "f3d:model:component#right",
            at([100.0, 0.0, 0.0], 0.0)
        ),
        row("f3d:model:occurrence#one", TOOL, IDENTITY),
        row("f3d:model:occurrence#two", TOOL, IDENTITY),
        row(finger, BLOCK, at([5.0, 0.0, -7.0], 0.0)),
    ]);
    let holds = |id: &str, occurrence: &str| {
        json!({"id": id, "kind": "part", "label": id, "bodies": [], "bom_properties": {},
            "occurrences": [occurrence]})
    };
    let block = wire["model"]["product_definitions"][1].clone();
    wire["model"]["product_definitions"] = json!([
        block,
        holds("f3d:model:component#left", "f3d:model:occurrence#one"),
        holds("f3d:model:component#right", "f3d:model:occurrence#two"),
        holds(TOOL, finger),
        {"id": "synthetic:fixture:definition#file",
            "occurrences": ["f3d:model:occurrence#left", "f3d:model:occurrence#right"],
            "storage": {"kind": "file", "document": {}}},
    ]);
    wire["model"]["occurrences"] = rows;
    let group = joint.get("group").cloned();
    joint["id"] = json!("tool joint");
    wire["model"]["assembly_joints"] = json!([joint]);
    legacy_joints_to_design(&mut wire, TOOL, "synthetic:design:container#tool");
    if let Some(group) = group {
        for feature in wire["design"]["features"].as_array_mut().unwrap() {
            if feature["id"] == "synthetic:design:feature#joint0" {
                feature["definition"] = group.clone();
            }
        }
    }
    let model = Model {
        ir: crate::test_products::read(&wire).into(),
        ..part
    };
    let (assembly, notes) = local_components(&model).unwrap().unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(assembly.joints.len(), 2, "{:?}", assembly.joints);
    let tools: Vec<_> = assembly
        .joints
        .iter()
        .map(|joint| {
            let (outer, inner) = if joint.a.len() < joint.b.len() {
                (&joint.a, &joint.b)
            } else {
                (&joint.b, &joint.a)
            };
            assert!(inner.starts_with(outer), "{joint:?}");
            outer
        })
        .collect();
    assert_ne!(tools[0], tools[1], "{:?}", assembly.joints);
}

fn own_origin_joint() -> Value {
    let origin = json!({"operand": {"container": {"kind": "root"}, "object": "part",
        "subelements": []}, "frame": at([5.0, 0.0, -7.0], 0.0)});
    joint(
        1,
        json!({"kind": "fixed"}),
        origin,
        side("f3d:model:occurrence#finger", facing(IDENTITY)),
    )
}

#[test]
fn a_components_own_origin_and_part_stay_in_one_copy_under_two_parents() {
    two_parents(own_origin_joint());
}

#[test]
fn a_rigid_group_with_a_components_origin_stays_in_one_copy_under_two_parents() {
    let mut row = own_origin_joint();
    row["group"] = json!({"operation": {"kind": "rigid_group", "value": {
        "members": [[], [{"occurrence":
            {"kind": "occurrence", "value": "f3d:model:occurrence#finger"}}]],
        "native_options": {}, "source_settings": {}}}});
    two_parents(row);
}
