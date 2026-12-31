//! Mates built in code: two blocks of synthetic dimensions, related by planes and axes.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use serde_json::{json, Value};

use super::super::read_for_export;
use crate::ir_read::ReadView;
use crate::placement::{compose, Placement3x4};

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];
/// `base` at the assembly's origin.
const BASE: Placement3x4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];
/// `arm` 40 mm along x and a quarter turn about z.
const ARM: Placement3x4 = [
    [0.0, -1.0, 0.0, 40.0],
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

fn xyz([x, y, z]: [f64; 3]) -> Value {
    json!({"x": x, "y": y, "z": z})
}

fn pick(path: &[&str]) -> Value {
    let steps: Vec<Value> = path
        .iter()
        .map(|id| json!({"occurrence": {"kind": "occurrence", "value": id}}))
        .collect();
    let mut pick = json!({"target": {"kind": "native", "value": {}}, "witness": {}});
    if !path.is_empty() {
        pick["context"] = json!({"kind": "occurrence", "value": steps});
    }
    pick
}

/// A connector of the part at `path` (none: the assembly) on a point and direction given in the
/// assembly.
fn connector(kind: &str, path: &[&str], at: [f64; 3], along: [f64; 3]) -> Value {
    let placed = match path.first() {
        Some(&"arm") => ARM,
        _ => BASE,
    };
    let back = crate::placement::inverse(&placed);
    let (at, along) = (super::moved(&back, at), super::turned(&back, along));
    let (direction, relation) = if kind == "plane" {
        ("normal", "coincident")
    } else {
        ("direction", "axis_of")
    };
    json!({"kind": kind, "after": [], "resolved_in": {},
        "resolved": {"origin": xyz(at), direction: xyz(along)},
        "inputs": [{"role": {"subject": "whole", "relation": {"kind": relation}},
            "reference": {"kind": "picks", "value": {"at": {"kind": "current"},
            "picks": {"kind": "named", "value": [pick(path)]}}}}]})
}

fn plane(part: &str, at: [f64; 3], normal: [f64; 3]) -> Value {
    connector("plane", &[part], at, normal)
}
/// The axis of something round: a cylinder, a cone, or a circular edge.
fn axis(part: &str, at: [f64; 3], along: [f64; 3]) -> Value {
    connector("axis", &[part], at, along)
}
/// A straight edge.
fn edge(part: &str, at: [f64; 3], along: [f64; 3]) -> Value {
    let mut edge = axis(part, at, along);
    edge["inputs"][0]["role"]["relation"]["kind"] = json!("coincident");
    edge
}

/// A pick the reader has only a name for.
fn unread(path: &[&str]) -> Value {
    let mut pick = pick(path);
    pick.as_object_mut().unwrap().remove("witness");
    json!({"kind": "entity", "at": {"kind": "current"},
        "picks": {"kind": "named", "value": [pick]}})
}

fn literal(value: Value) -> Value {
    json!({"kind": "literal", "value": value})
}

fn mate(name: &str, kind: Value, a: Value, b: Value) -> Value {
    let options = if kind["kind"] == "concentric" {
        json!({"sldprt:lock_rotation": {"kind": "bool", "value": literal(json!(false))}})
    } else {
        json!({})
    };
    json!({"id": format!("sldprt:model:feature#{name}"), "name": name,
        "suppressed": literal(json!(false)),
        "definition": {"operation": {"kind": "joint", "value": {
            "connectors": [a, b], "kind": kind, "native_options": options,
            "source_settings": {}}}}})
}
fn coincident(name: &str, a: Value, b: Value) -> Value {
    mate(name, json!({"kind": "coincident", "value": {}}), a, b)
}
fn concentric(name: &str, a: Value, b: Value) -> Value {
    mate(name, json!({"kind": "concentric"}), a, b)
}
fn distance(name: &str, by: f64, a: Value, b: Value) -> Value {
    let kind = json!({"kind": "distance", "value": {"distance": literal(json!(by))}});
    mate(name, kind, a, b)
}
fn angle(name: &str, by: f64, a: Value, b: Value) -> Value {
    let kind = json!({"kind": "angle", "value": {"angle": literal(json!(by))}});
    mate(name, kind, a, b)
}

/// A plane of each part at `at`, facing each other.
fn faces(name: &str, at: [f64; 3], normal: [f64; 3]) -> Value {
    let back = normal.map(|value| -value);
    coincident(name, plane("base", at, normal), plane("arm", at, back))
}
fn pin(name: &str, at: [f64; 3], along: [f64; 3]) -> Value {
    concentric(name, axis("base", at, along), axis("arm", at, along))
}

fn rows(mates: Vec<Value>) -> Vec<Value> {
    let members: Vec<Value> = mates
        .iter()
        .map(|mate| json!({"kind": "feature", "value": mate["id"]}))
        .collect();
    let document = json!({
        "model": {"occurrences": [
            {"id": "base", "transform": BASE}, {"id": "arm", "transform": ARM},
            {"id": "lid", "transform": BASE}]},
        "design": {
            "scopes": [{"definition": "assembly", "roots": ["mates"], "occurrences": {}}],
            "containers": [{"kind": "ordered", "value": {
                "id": "mates", "kind": "timeline", "members": members}}],
            "features": mates}});
    let read = read_for_export(&ReadView::from_test_document(document), "assembly");
    assert!(read.fallback.is_none(), "{:?}", read.fallback);
    read.rows
}

/// The kind of the one joint `mates` become, and its frame's origin and z axis in the assembly.
fn made(mates: Vec<Value>) -> (String, [f64; 3], [f64; 3]) {
    let rows = rows(mates);
    let [row] = rows.as_slice() else {
        panic!("not one row: {rows:#?}");
    };
    assert_eq!(row.get("frame_projection_error"), None, "{row:#}");
    let operands = &row["operands"]["value"];
    let frame = |index: usize| -> Placement3x4 {
        serde_json::from_value(operands["connectors"][index]["frame"].clone()).unwrap()
    };
    let placed = |index: usize| {
        let container = &operands["connectors"][index]["operand"]["container"];
        match container["occurrence"].as_str() {
            Some("arm") => ARM,
            _ => BASE,
        }
    };
    let [a, b] = [0, 1].map(|index| compose(&placed(index), &frame(index)));
    // The two frames meet face to face where the file places the parts, so nothing moves.
    let met = compose(&a, &super::FACING);
    for (met, b) in met.iter().flatten().zip(b.iter().flatten()) {
        assert!((met - b).abs() < 1e-12, "{a:?} does not meet {b:?}");
    }
    let kind = operands["kind"]["kind"].as_str().unwrap().to_owned();
    (kind, a.map(|row| row[3]), a.map(|row| row[2]))
}

/// The reason each mate is left out, when none becomes a joint.
fn reasons(mates: Vec<Value>) -> Vec<String> {
    rows(mates)
        .iter()
        .map(|row| {
            row["frame_projection_error"]
                .as_str()
                .unwrap_or_else(|| panic!("a joint was made: {row:#}"))
                .to_owned()
        })
        .collect()
}

fn near(a: [f64; 3], b: [f64; 3]) {
    let off = super::length(super::sub(a, b));
    assert!(off < 1e-9, "{a:?} is not {b:?}");
}
/// The same line direction, whichever way it points.
fn lined_up(a: [f64; 3], b: [f64; 3]) {
    let off = super::length(super::cross(a, b));
    assert!(off < 1e-9, "{a:?} does not line up with {b:?}");
}

#[test]
fn a_pin_and_a_face_across_it_make_a_revolute_joint_where_they_meet() {
    let (kind, at, along) = made(vec![
        pin("Concentric1", [40.0, 5.0, 7.0], Z),
        faces("Coincident1", [0.0, 0.0, 12.0], Z),
    ]);
    assert_eq!(kind, "revolute");
    near(at, [40.0, 5.0, 12.0]);
    lined_up(along, Z);
}

#[test]
fn the_order_and_direction_of_mates_do_not_change_their_joint() {
    let turned = coincident(
        "Coincident1",
        plane("arm", [9.0, 0.0, 12.0], Z),
        plane("base", [0.0, 3.0, 12.0], Z),
    );
    let (kind, at, along) = made(vec![turned, pin("Concentric1", [40.0, 5.0, 7.0], Z)]);
    assert_eq!(kind, "revolute");
    near(at, [40.0, 5.0, 12.0]);
    lined_up(along, Z);
}

#[test]
fn two_faces_leave_a_slide_along_their_edge() {
    let (kind, _, along) = made(vec![
        faces("Coincident1", [0.0, 0.0, 12.0], Z),
        distance(
            "Distance1",
            3.0,
            plane("base", [0.0, 10.0, 0.0], Y),
            plane("arm", [0.0, 13.0, 0.0], Y),
        ),
    ]);
    assert_eq!(kind, "slider");
    lined_up(along, X);
}

#[test]
fn a_pin_kept_from_turning_slides_along_its_axis() {
    // A face along the pin, a second pin beside it, and an angle across it each stop the turn.
    let slanted = [0.5_f64.sqrt(), 0.5_f64.sqrt(), 0.0];
    for stop in [
        faces("Coincident1", [0.0, 5.0, 0.0], Y),
        pin("Concentric2", [60.0, 5.0, 0.0], Z),
        angle(
            "Angle1",
            std::f64::consts::FRAC_PI_4,
            plane("base", [0.0; 3], X),
            plane("arm", [0.0; 3], slanted),
        ),
    ] {
        let (kind, _, along) = made(vec![pin("Concentric1", [40.0, 5.0, 0.0], Z), stop]);
        assert_eq!(kind, "slider");
        lined_up(along, Z);
    }
}

#[test]
fn mates_that_leave_nothing_free_make_a_rigid_joint() {
    let square = |name: &str, along| faces(name, [0.0; 3], along);
    for mates in [
        vec![square("C1", X), square("C2", Y), square("C3", Z)],
        // Crossed pins, and a pin with two faces.
        vec![
            pin("P1", [40.0, 5.0, 0.0], Z),
            pin("P2", [40.0, 5.0, 0.0], X),
        ],
        vec![
            pin("P1", [40.0, 5.0, 0.0], Z),
            square("C1", Z),
            faces("C2", [0.0, 5.0, 0.0], Y),
        ],
    ] {
        assert_eq!(made(mates).0, "fixed");
    }
}

#[test]
fn an_angle_a_turn_does_not_change_keeps_the_revolute_joint() {
    // The angle is measured from the pin's own direction, so turning about the pin keeps it.
    let (kind, ..) = made(vec![
        pin("Concentric1", [40.0, 5.0, 0.0], Z),
        faces("Coincident1", [0.0; 3], Z),
        angle(
            "Angle1",
            std::f64::consts::FRAC_PI_2,
            plane("base", [0.0; 3], Z),
            plane("arm", [0.0; 3], X),
        ),
    ]);
    assert_eq!(kind, "revolute");
}

#[test]
fn mates_to_the_assemblys_own_planes_join_the_part_to_the_assembly() {
    let own = |along| connector("plane", &[], [0.0; 3], along);
    let mates = [("C1", X), ("C2", Y), ("C3", Z)]
        .map(|(name, along)| coincident(name, own(along), plane("arm", [0.0; 3], along)));
    let made = rows(mates.to_vec());
    assert_eq!(made.len(), 1);
    let connectors = &made[0]["operands"]["value"]["connectors"];
    assert_eq!(connectors[0]["operand"]["container"]["kind"], "root");
    assert_eq!(connectors[1]["operand"]["container"]["occurrence"], "arm");
    assert_eq!(made[0]["mates"], json!(["C1", "C2", "C3"]));
}

#[test]
fn mates_that_leave_another_freedom_are_named_with_what_they_leave() {
    assert_eq!(
        reasons(vec![faces("Coincident1", [0.0; 3], Z)]),
        ["mate \"Coincident1\" is left out: it leaves its parts free to slide on a plane and turn on \
          it, which is not a joint Dutchman writes yet"]
    );
    assert!(reasons(vec![pin("Concentric1", [0.0; 3], Z)])[0]
        .contains("slide along an axis and turn about it"));
    let two = reasons(vec![
        faces("Coincident1", [0.0; 3], Z),
        angle(
            "Angle1",
            std::f64::consts::FRAC_PI_2,
            plane("base", [0.0; 3], X),
            plane("arm", [0.0; 3], Y),
        ),
    ]);
    assert_eq!(two.len(), 2);
    assert!(two
        .iter()
        .all(|reason| reason.contains("slide in more than one direction")));
    assert!(two[1].starts_with("mate \"Angle1\""));
}

#[test]
fn mates_of_different_parts_are_not_combined() {
    let other = coincident(
        "Coincident1",
        plane("base", [0.0; 3], Z),
        plane("lid", [0.0; 3], Z),
    );
    assert_eq!(
        reasons(vec![pin("Concentric1", [0.0; 3], Z), other]).len(),
        2
    );
}

#[test]
fn a_mate_that_cannot_be_read_leaves_its_parts_without_a_joint() {
    let hinge = || {
        vec![
            pin("Concentric1", [40.0, 5.0, 0.0], Z),
            faces("Coincident1", [0.0; 3], Z),
        ]
    };
    let with = |a: Value, b: Value| {
        let mut mates = hinge();
        mates.push(mate(
            "Tangent1",
            json!({"kind": "tangent", "value": {}}),
            a,
            b,
        ));
        mates
    };
    // Between the same parts, from one of them to a part it does not name, and between none.
    for doubt in [
        with(unread(&["base"]), unread(&["arm"])),
        with(unread(&["base"]), unread(&[])),
        with(unread(&[]), unread(&[])),
        with(unread(&["arm", "screw"]), unread(&["base"])),
    ] {
        let reasons = reasons(doubt);
        assert_eq!(reasons.len(), 3);
        assert!(reasons[0].contains("is not certain"), "{}", reasons[0]);
        assert!(reasons[2].contains("the geometry it picks can't be read yet"));
    }
    // One of other parts says nothing about these.
    let rows = rows(with(unread(&["base"]), unread(&["lid"])));
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["operands"]["value"]["kind"]["kind"], "revolute");
}

#[test]
fn an_unread_mate_does_not_loosen_parts_that_are_already_held() {
    let mut mates = vec![
        faces("C1", [0.0; 3], X),
        faces("C2", [0.0; 3], Y),
        faces("C3", [0.0; 3], Z),
    ];
    mates.push(coincident("C4", unread(&["base"]), unread(&["arm"])));
    let rows = rows(mates);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["operands"]["value"]["kind"]["kind"], "fixed");
    assert!(rows[1]["frame_projection_error"]
        .as_str()
        .unwrap()
        .starts_with("mate \"C4\""));
}

#[test]
fn options_whose_effect_is_not_known_are_never_guessed() {
    let face = || faces("Coincident1", [0.0; 3], Z);
    let option =
        |name: &str, value: bool| json!({name: {"kind": "bool", "value": literal(json!(value))}});
    let set = |mut mate: Value, options: Value| {
        mate["definition"]["operation"]["value"]["native_options"] = options;
        mate
    };
    let pinned = |options| vec![set(pin("Concentric1", [0.0; 3], Z), options), face()];
    let locked = reasons(pinned(option("sldprt:lock_rotation", true)));
    assert!(locked[0].contains("a locked rotation is not supported yet"));
    assert!(locked[1].contains("is not certain"));
    assert!(reasons(pinned(json!({})))[0].contains("whether it locks the rotation"));
    assert!(reasons(pinned(option("sldprt:third_operand", false)))[0].contains("its options"));

    let spaced = |flip| {
        let spaced = distance(
            "Distance1",
            3.0,
            plane("base", [0.0; 3], Z),
            plane("arm", [0.0, 0.0, 3.0], Z),
        );
        let spaced = set(spaced, option("sldprt:dimension_flip", flip));
        vec![pin("Concentric1", [0.0; 3], Z), spaced]
    };
    assert_eq!(made(spaced(false)).0, "revolute");
    assert!(reasons(spaced(true))[1].contains("a flipped dimension is not supported yet"));
}

#[test]
fn a_coincident_mate_of_round_edges_is_not_read_as_a_free_slide() {
    let at = [40.0, 5.0, 0.0];
    let along_the_axis = || faces("Coincident2", [0.0, 5.0, 0.0], Y);
    // Two straight edges on one line still slide along it.
    let edges = coincident("Coincident1", edge("base", at, Z), edge("arm", at, Z));
    let (kind, _, along) = made(vec![edges, along_the_axis()]);
    assert_eq!(kind, "slider");
    lined_up(along, Z);

    // Two circular edges may not, so with the same plane mate they make no slider.
    let mut unstated = axis("arm", at, Z);
    unstated["inputs"][0]
        .as_object_mut()
        .unwrap()
        .remove("role");
    for (a, b) in [
        (axis("base", at, Z), axis("arm", at, Z)),
        (edge("base", at, Z), axis("arm", at, Z)),
        (axis("base", at, Z), edge("arm", at, Z)),
        (edge("base", at, Z), unstated),
    ] {
        let circles = coincident("Coincident1", a, b);
        let reasons = reasons(vec![circles.clone(), along_the_axis()]);
        assert_eq!(reasons.len(), 2);
        assert!(reasons[0]
            .contains("a coincident mate between round edges or faces is not supported yet"));
        assert!(reasons[1].contains("is not certain"), "{}", reasons[1]);

        // Parts the other mates already hold rigid stay a joint.
        let held = rows(vec![
            circles,
            faces("C1", [0.0; 3], X),
            along_the_axis(),
            faces("C3", [0.0; 3], Z),
        ]);
        assert_eq!(held.len(), 2);
        assert_eq!(held[1]["operands"]["value"]["kind"]["kind"], "fixed");
    }
}

#[test]
fn a_mate_that_does_not_hold_where_the_parts_are_makes_no_joint() {
    let off = distance(
        "Distance1",
        5.0,
        plane("base", [0.0; 3], Z),
        plane("arm", [0.0, 0.0, 3.0], Z),
    );
    let mut mates = vec![pin("Concentric1", [0.0; 3], Z), off];
    let reasons_of_two = reasons(mates.clone());
    assert!(reasons_of_two[0].contains("does not hold where the file places them"));
    assert!(reasons_of_two[1].contains("does not hold where the file places its parts"));
    // Not even when the other mates leave nothing free.
    mates.extend([faces("C1", [0.0; 3], X), faces("C2", [0.0; 3], Z)]);
    assert_eq!(reasons(mates).len(), 4);
}

#[test]
fn suppressed_mates_hold_nothing_and_unread_suppression_holds_perhaps() {
    let mut mates = vec![
        pin("Concentric1", [0.0; 3], Z),
        faces("Coincident1", [0.0; 3], Z),
        faces("Coincident2", [0.0; 3], X),
    ];
    mates[2]["suppressed"] = literal(json!(true));
    let made = rows(mates.clone());
    assert_eq!(made.len(), 2);
    assert_eq!(made[0]["operands"]["value"]["kind"]["kind"], "revolute");
    assert!(made[1]["frame_projection_error"]
        .as_str()
        .unwrap()
        .contains("it is suppressed in the file"));
    mates[2].as_object_mut().unwrap().remove("suppressed");
    assert_eq!(reasons(mates).len(), 3);
}

#[test]
fn nearly_lined_up_directions_are_not_taken_for_either() {
    let lean = 1e-5_f64;
    let leaning = [lean.sin(), 0.0, lean.cos()];
    let near = reasons(vec![
        faces("Coincident1", [0.0; 3], Z),
        faces("Coincident2", [0.0; 3], leaning),
    ]);
    assert!(near[0].contains("too close to lined up"));
}

#[test]
fn a_plane_mated_with_an_axis_is_named_as_not_supported() {
    let mixed = coincident(
        "Coincident1",
        plane("base", [0.0; 3], Z),
        axis("arm", [0.0; 3], X),
    );
    assert!(reasons(vec![mixed])[0].contains("a plane mated with an axis"));
}
