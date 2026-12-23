#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::super::sketch::Sketches;
use super::*;

const STEP: &str = "fcstd:design:feature#Step";
const PATH: &str = "fcstd:design:feature#Path";
const PATH_SKETCH: &str = "fcstd:design:sketch#Path";

fn lit(value: impl Into<Value>) -> Value {
    json!({"kind": "literal", "value": value.into()})
}

fn feature(id: &str, operation: Value) -> Value {
    json!({"id": id, "definition": {"operation": operation}})
}

fn body(id: &str, members: &[&str]) -> Value {
    let members: Vec<Value> = members
        .iter()
        .map(|id| json!({"kind": "feature", "value": id}))
        .collect();
    json!({"kind": "ordered", "value": {"id": id, "kind": "body", "members": members,
        "folders": [], "rollback": {"kind": "end"}}})
}

fn design(bodies: Vec<Value>, features: Vec<Value>) -> Value {
    let roots: Vec<Value> = bodies.iter().map(|b| b["value"]["id"].clone()).collect();
    json!({"scopes": [{"definition": "part", "roots": roots}], "containers": bodies,
        "features": features})
}

/// A plan of one step whose input has two plane faces: `Low`, stored upside down, and `High`,
/// stored on a plane moved up by 4 mm.
fn plan(operation: Value) -> Plan {
    let mut plan = Plan::new(&design(
        vec![body("root", &["fcstd:design:feature#Datum", STEP])],
        vec![
            feature(
                "fcstd:design:feature#Datum",
                json!({"kind": "datum", "value": {}}),
            ),
            feature(STEP, operation),
        ],
    ))
    .unwrap();
    plan.input_topologies = vec![json!({"id": "input", "input_of": STEP,
    "faces": ["Low", "High", "Side"], "face_geometry": [
        {"face": "Low", "reversed": true, "surface": low()},
        {"face": "High", "reversed": false, "surface": {"kind": "transformed", "basis": low(),
            "transform": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 4.0]]}},
        {"face": "Side", "reversed": false, "surface": {"kind": "cylinder"}},
    ]})];
    plan
}

fn low() -> Value {
    plane(0.0)
}

fn plane(z: f64) -> Value {
    json!({"kind": "plane", "origin": {"x": 0.0, "y": 0.0, "z": z},
        "normal": {"x": 0.0, "y": 0.0, "z": 1.0}, "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0}})
}

/// A face pick as cadmpeg states one: FreeCAD's words, and what it could resolve.
fn pick(evidence: Value) -> Value {
    let mut pick = json!({"target": {"kind": "native", "value": {}},
        "native": {"codec": "fcstd", "value": {"kind": "text", "value": "Face4"}}});
    pick.as_object_mut()
        .unwrap()
        .extend(evidence.as_object().unwrap().clone());
    pick
}

fn resolved(face: &str) -> Value {
    pick(json!({"resolved": [{"kind": "face", "value": face}]}))
}

fn selection(picks: Vec<Value>) -> Value {
    json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks},
        "native": ["fcstd:native:property#Step:Face"]})
}

fn settled(operation: Value) -> Result<Value, String> {
    let mut plan = plan(operation);
    settle(&mut plan);
    match plan.order.refusals.get(STEP) {
        Some(reason) => Err(reason.clone()),
        None => Ok(operation_of(&plan.features[STEP]).clone()),
    }
}

fn up_to(limit: Value) -> Value {
    json!({"kind": "extrude", "value": {"span": {"kind": "between",
        "start": {"kind": "at_origin"}, "end": limit}}})
}

fn up_to_face(evidence: Value) -> Value {
    up_to(
        json!({"kind": "to_geometry", "value": {"target": selection(vec![pick(evidence)]),
        "offset": {"kind": "translated", "value": lit(-2.0)}}}),
    )
}

#[test]
fn a_limit_face_is_settled_by_identity_or_by_its_own_surface() {
    for (evidence, face) in [
        (
            json!({"resolved": [{"kind": "face", "value": "High"}]}),
            "High",
        ),
        (json!({"witness": {"surface": low(), "curves": []}}), "Low"),
        // The moved plane is compared where it is.
        (json!({"witness": {"surface": plane(4.0)}}), "High"),
    ] {
        let out = settled(up_to_face(evidence)).unwrap();
        let limit = &out["value"]["span"]["end"]["value"];
        assert_eq!(
            limit["target"]["picks"]["value"][0]["resolved"],
            json!([{"kind": "face", "value": face}])
        );
        assert!(limit["target"].get("native").is_none());
        assert_eq!(limit["offset"]["value"], lit(-2.0));
    }
}

#[test]
fn a_limit_face_known_only_by_its_freecad_name_is_refused() {
    assert!(settled(up_to_face(json!({})))
        .unwrap_err()
        .contains("not matched to a face"));
    assert!(
        settled(up_to_face(json!({"witness": {"surface": plane(9.0)}})))
            .unwrap_err()
            .contains("does not lie on a face")
    );
}

#[test]
fn only_freecad_steps_are_restated() {
    let operation = up_to(json!({"kind": "last"}));
    let restated = settled(operation.clone()).unwrap();
    assert_eq!(restated["value"]["span"]["end"], json!({"kind": LAST}));
    let mut plan = Plan::new(&design(
        vec![body("root", &["test:design:feature#1"])],
        vec![feature("test:design:feature#1", operation.clone())],
    ))
    .unwrap();
    settle(&mut plan);
    assert_eq!(
        operation_of(&plan.features["test:design:feature#1"]),
        &operation
    );
}

#[test]
fn a_groove_through_all_is_a_full_turn_and_a_revolution_is_not() {
    let groove = |op: &str| {
        json!({"kind": "revolve", "value": {"span": {"kind": "between",
            "start": {"kind": "at_origin"}, "end": {"kind": "through_all"}},
            "output": {"boolean": {"kind": "apply", "op": {"kind": op}}}}})
    };
    let out = settled(groove("cut")).unwrap();
    assert_eq!(out["value"]["span"]["end"]["value"], lit(TAU));
    assert_eq!(settled(groove("join")).unwrap(), groove("join"));
}

fn draft_from(neutral: Value, resolved: Value, reversed: bool) -> Value {
    let input = |relation: &str| {
        json!({"role": {"subject": "whole", "relation": {"kind": relation}},
            "reference": {"kind": "picks", "value": selection(vec![neutral.clone()])}})
    };
    let after = if reversed {
        json!([{"kind": "flip", "value": lit(true)}])
    } else {
        json!([])
    };
    json!({"kind": "draft", "value": {
        "sets": [{"faces": selection(vec![super::tests::resolved("Side")]),
            "angle": {"kind": "one", "value": lit(0.1)}}],
        "neutral": {"inputs": [input("coincident")], "after": [], "resolved": resolved},
        "pull": {"inputs": [input("perpendicular")], "after": after},
        "native_options": {}, "source_settings": {}}})
}

/// The draft row the shared reader makes of a settled draft.
fn draft_row(operation: Value) -> Value {
    let mut plan = plan(operation);
    settle(&mut plan);
    assert!(plan.order.refusals.is_empty(), "{:?}", plan.order.refusals);
    let empty = json!({});
    let operation = operation_of(&plan.features[STEP]).clone();
    super::super::dress_up::project(
        "draft",
        payload(&operation),
        STEP,
        &plan.input_topologies,
        &Binder::new(&empty),
    )
    .unwrap()
    .0
}

#[test]
fn a_draft_pulls_along_the_stored_normal_of_its_neutral_face() {
    // `outward` turns the pull against the face's outward side. `Low` faces down and is stored
    // with a normal that points up; FreeCAD pulls up from it, and down when reversed.
    for (face, reversed, outward) in [
        ("Low", false, true),
        ("Low", true, false),
        ("High", false, false),
        ("High", true, true),
    ] {
        let row = draft_row(draft_from(resolved(face), Value::Null, reversed));
        assert_eq!(row["value"]["outward"], json!(outward), "{face} {reversed}");
        assert_eq!(
            row["value"]["anchor"]["plane"]["value"]["faces"],
            json!([face])
        );
        assert_eq!(row["value"]["faces"]["value"]["faces"], json!(["Side"]));
    }
}

#[test]
fn a_draft_from_a_datum_plane_keeps_the_planes_frame() {
    let datum =
        json!({"target": {"kind": "datum", "value": {"feature": "fcstd:design:feature#Datum"}}});
    let frame = json!({"origin": {"x": 0.0, "y": 0.0, "z": 4.0},
        "normal": {"x": 0.0, "y": 0.0, "z": 1.0}, "x_axis": {"x": 1.0, "y": 0.0, "z": 0.0}});
    for reversed in [false, true] {
        let row = draft_row(draft_from(datum.clone(), frame.clone(), reversed));
        assert_eq!(row["value"]["outward"], json!(reversed));
        assert_eq!(
            row["value"]["anchor"]["plane"],
            json!({"kind": "frame", "value": {"origin": frame["origin"],
                "normal": frame["normal"]}})
        );
    }
}

#[test]
fn a_draft_along_another_direction_is_refused() {
    let mut operation = draft_from(resolved("Low"), Value::Null, false);
    operation["value"]["pull"]["inputs"][0]["reference"]["value"] =
        selection(vec![resolved("High")]);
    assert!(settled(operation)
        .unwrap_err()
        .contains("pull direction of its own"));
}

/// The row of one primitive placed at the origin, or turned a quarter about x.
fn primitive_row(shape: Value, options: Value, turned: bool) -> Result<Option<Value>, String> {
    let (y, z) = if turned {
        ([0.0, 0.0, 1.0], [0.0, -1.0, 0.0])
    } else {
        ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0])
    };
    let operation = json!({"kind": "primitive", "value": {"shape": shape,
        "placement": {"inputs": [], "after": [], "resolved_in": {}, "resolved": {
            "origin": xyz([1.0, 2.0, 3.0]), "x_axis": xyz([1.0, 0.0, 0.0]),
            "y_axis": xyz(y), "z_axis": xyz(z)}},
        "output": {"body": {"kind": "solid"},
            "boolean": {"kind": "apply", "op": {"kind": "cut"}}},
        "native_options": options, "source_settings": {}}});
    let plan = plan(operation.clone());
    let empty = json!({});
    let sketches = Sketches::new(&empty);
    let binder = Binder::new(&empty);
    primitive(&operation, STEP, &plan, &sketches, &binder).map(|row| row.map(|(row, _)| row))
}

fn ball(low: f64, high: f64, longitude: f64) -> Value {
    json!({"kind": "sphere", "value": {"radius": {"kind": "radius", "value": lit(4.0)},
        "latitudes": [lit(low), lit(high)], "longitude": lit(longitude)}})
}

fn ring(low: f64, high: f64, longitude: f64) -> Value {
    json!({"kind": "torus", "value": {"radii": [
        {"kind": "radius", "value": lit(6.0)}, {"kind": "radius", "value": lit(2.0)}],
        "latitudes": [lit(low), lit(high)], "longitude": lit(longitude)}})
}

#[test]
fn whole_spheres_and_tori_stay_primitives_and_parts_are_drawn() {
    let none = || json!({});
    let row = |shape, turned| primitive_row(shape, none(), turned).unwrap().unwrap();
    assert_eq!(
        row(ball(-FRAC_PI_2, FRAC_PI_2, TAU), false)["kind"],
        "sphere"
    );
    assert_eq!(row(ring(-PI, PI, TAU), false)["kind"], "torus");
    let part = row(ball(-0.5, 1.0, 2.0), false);
    assert_eq!(part["kind"], "primitive");
    assert_eq!(part["value"]["op"], "cut");
    assert_eq!(
        part["value"]["solid"],
        json!({"kind": "sphere", "radius": 4.0, "latitudes": [-0.5, 1.0], "longitude": 2.0,
            "drawn": true})
    );
    // SolidCraft's torus lies about Z only.
    let tilted = row(ring(-PI, PI, TAU), true);
    assert_eq!(tilted["value"]["solid"]["drawn"], json!(true));
}

#[test]
fn a_round_ellipsoid_is_drawn_and_one_of_three_radii_is_refused() {
    let shape = |y: f64| {
        json!({"kind": "ellipsoid", "value": {"radii": [lit(5.0), lit(y), lit(3.0)],
            "latitudes": [lit(-FRAC_PI_2), lit(FRAC_PI_2)], "longitude": lit(TAU)}})
    };
    for y in [0.0, 5.0] {
        let row = primitive_row(shape(y), json!({}), false).unwrap().unwrap();
        assert_eq!(row["value"]["solid"]["radii"], json!([5.0, 3.0]));
    }
    assert!(primitive_row(shape(4.0), json!({}), false)
        .unwrap_err()
        .contains("three different radii"));
}

#[test]
fn a_leaning_cylinder_is_refused_and_an_upright_one_is_left_to_the_shared_reader() {
    let shape = json!({"kind": "cylinder", "value": {
        "radius": {"kind": "radius", "value": lit(4.0)}, "height": lit(4.0), "angle": lit(TAU)}});
    let lean = |angle: f64| json!({"fcstd:FirstAngle": {"kind": "angle", "value": lit(angle)}});
    assert!(primitive_row(shape.clone(), lean(0.3), false)
        .unwrap_err()
        .contains("leans"));
    assert_eq!(primitive_row(shape, lean(0.0), false), Ok(None));
}

fn line(id: &str, a: [f64; 2], b: [f64; 2]) -> Value {
    let point = |[u, v]: [f64; 2]| json!({"u": u, "v": v});
    json!({"id": id, "sketch": PATH_SKETCH, "construction": false,
        "definition": {"kind": "free", "value": {"kind": "line",
            "value": {"start": point(a), "end": point(b)}}}})
}

fn sweep_along(path: Value, curves: Vec<Value>) -> Result<Value, String> {
    let mut stated = design(
        vec![body("root", &[PATH, STEP])],
        vec![
            feature(PATH, json!({"kind": "sketch", "value": PATH_SKETCH})),
            feature(STEP, json!({"kind": "sweep", "value": {"path": path}})),
        ],
    );
    stated["sketches"] = json!([{"id": PATH_SKETCH, "owner": PATH, "plane": {"kind": "placed",
        "resolved": {"origin": xyz([0.0, 0.0, 10.0]), "x_axis": xyz([1.0, 0.0, 0.0]),
            "y_axis": xyz([0.0, 1.0, 0.0])}}}]);
    stated["sketch_entities"] = json!(curves);
    let mut plan = Plan::new(&stated).unwrap();
    settle(&mut plan);
    match plan.order.refusals.get(STEP) {
        Some(reason) => Err(reason.clone()),
        None => Ok(operation_of(&plan.features[STEP])["value"]["path"].clone()),
    }
}

fn whole_path() -> Value {
    selection(vec![
        json!({"target": {"kind": "sketch", "value": PATH_SKETCH}}),
    ])
}

fn curve_ids(path: &Value) -> Vec<&str> {
    path["picks"]["value"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pick| pick["target"]["value"].as_str().unwrap())
        .collect()
}

#[test]
fn a_whole_sketch_path_is_ordered_end_to_end() {
    let curves = vec![
        line("middle", [5.0, 5.0], [5.0, 0.0]),
        line("first", [0.0, 0.0], [5.0, 0.0]),
        line("last", [5.0, 5.0], [9.0, 5.0]),
    ];
    let path = sweep_along(whole_path(), curves).unwrap();
    assert_eq!(curve_ids(&path), ["first", "middle", "last"]);
    assert!(path.get("native").is_none());
}

#[test]
fn a_forked_path_stays_a_whole_sketch() {
    let curves = vec![
        line("a", [0.0, 0.0], [5.0, 0.0]),
        line("b", [5.0, 0.0], [9.0, 0.0]),
        line("c", [5.0, 0.0], [5.0, 9.0]),
    ];
    let path = sweep_along(whole_path(), curves).unwrap();
    assert_eq!(curve_ids(&path), [PATH_SKETCH]);
}

#[test]
fn path_edges_are_the_sketch_curves_with_their_ends() {
    let edge = |a: [f64; 3], b: [f64; 3]| {
        json!({"target": {"kind": "native",
            "value": {"within": {"kind": "feature", "value": PATH}}},
            "native": {"codec": "fcstd", "value": {"kind": "text", "value": "Edge1"}},
            "witness": {"endpoints": [xyz(a), xyz(b)], "curves": []}})
    };
    let curves = || {
        vec![
            line("a", [0.0, 0.0], [5.0, 0.0]),
            line("b", [5.0, 0.0], [5.0, 9.0]),
        ]
    };
    let picks = selection(vec![
        edge([0.0, 0.0, 10.0], [5.0, 0.0, 10.0]),
        edge([5.0, 9.0, 10.0], [5.0, 0.0, 10.0]),
    ]);
    assert_eq!(
        curve_ids(&sweep_along(picks, curves()).unwrap()),
        ["a", "b"]
    );
    let elsewhere = selection(vec![edge([0.0, 0.0, 0.0], [5.0, 0.0, 0.0])]);
    assert!(sweep_along(elsewhere, curves())
        .unwrap_err()
        .contains("not matched to one curve"));
}

const BASE: &str = "fcstd:design:feature#Base";
const TOOL: &str = "fcstd:design:feature#Tool";
const BODY: &str = "fcstd:design:container#Body";
const TOOL_BODY: &str = "fcstd:design:container#ToolBody";

fn boolean(op: &str, tools: &[&str]) -> Value {
    let tools: Vec<Value> = tools
        .iter()
        .map(|id| json!({"target": {"kind": "container_result", "value": id}}))
        .collect();
    json!({"kind": "combine", "value": {
        "target": selection(vec![json!({"target": {"kind": "feature_result", "value": BASE}})]),
        "tools": {"at": {"kind": "current"}, "picks": {"kind": "named", "value": tools}},
        "op": {"kind": op}, "tools_after": "consumed",
        "native_options": {}, "source_settings": {}}})
}

fn two_bodies(op: &str) -> Value {
    let pad = || json!({"kind": "native", "value": {"kind": "test:pad"}});
    let mut stated = design(
        vec![body(BODY, &[BASE, STEP]), body(TOOL_BODY, &[TOOL])],
        vec![
            feature(BASE, pad()),
            feature(STEP, boolean(op, &[TOOL_BODY])),
            feature(TOOL, pad()),
        ],
    );
    stated["features"][0]["component"] = json!("one");
    stated["features"][2]["component"] = json!("two");
    stated
}

#[test]
fn a_used_body_runs_just_before_its_boolean() {
    let (nested, bodies) = nest_used_bodies(&two_bodies("join")).unwrap();
    assert_eq!(nested["scopes"][0]["roots"], json!([BODY]));
    assert_eq!(nested["features"][2]["component"], "one");
    let mut plan = Plan::new(&nested).unwrap();
    plan.bodies = bodies;
    assert_eq!(plan.order.members, [BASE, TOOL, STEP]);
    assert_eq!(plan.bodies[TOOL], TOOL_BODY);
    assert_eq!(plan.bodies[STEP], BODY);
    let empty = json!({});
    let row = project(
        &boolean("join", &[TOOL_BODY]),
        STEP,
        &plan,
        &Sketches::new(&empty),
        &Binder::new(&empty),
    )
    .unwrap()
    .unwrap()
    .0;
    assert_eq!(
        row["value"],
        json!({"operands": {"target": {"kind": "containers", "value": [BODY]},
            "tools": {"kind": "containers", "value": [TOOL_BODY]}},
            "op": "join", "keep_tools": true})
    );
}

#[test]
fn a_body_used_twice_keeps_its_place_and_the_boolean_is_refused() {
    let mut stated = two_bodies("cut");
    let again = "fcstd:design:feature#Again";
    stated["features"]
        .as_array_mut()
        .unwrap()
        .push(feature(again, boolean("cut", &[TOOL_BODY])));
    stated["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind": "feature", "value": again}));
    assert!(nest_used_bodies(&stated).is_none());
    let empty = json!({});
    let plan = Plan::new(&design(
        vec![body(BODY, &[BASE, STEP])],
        vec![
            feature(BASE, json!({"kind": "native", "value": {}})),
            feature(STEP, boolean("cut", &[TOOL_BODY])),
        ],
    ))
    .unwrap();
    let refused = project(
        &boolean("cut", &[TOOL_BODY]),
        STEP,
        &plan,
        &Sketches::new(&empty),
        &Binder::new(&empty),
    )
    .unwrap()
    .unwrap_err();
    assert_eq!(refused, MANY_USES);
}

#[test]
fn designs_of_other_formats_keep_their_order() {
    let text = two_bodies("join").to_string().replace("fcstd:", "test:");
    let stated: Value = serde_json::from_str(&text).unwrap();
    assert!(nest_used_bodies(&stated).is_none());
}
