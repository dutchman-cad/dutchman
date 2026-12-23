#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::*;

const STEP: &str = "fcstd:design:feature#Step";

fn lit(value: impl Into<Value>) -> Value {
    json!({"kind": "literal", "value": value.into()})
}

fn feature(id: &str, operation: Value) -> Value {
    json!({"id": id, "native_ref": id, "definition": {"operation": operation}})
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

/// Records that state the step's two offsets.
fn offsets(first: f64, second: f64) -> Records {
    Records {
        offsets: BTreeMap::from([(STEP.to_owned(), [first, second])]),
        ..Records::default()
    }
}

fn settled(operation: Value) -> Result<Value, String> {
    settled_with(operation, &offsets(0.0, 0.0))
}

fn settled_with(operation: Value, records: &Records) -> Result<Value, String> {
    let mut plan = plan(operation);
    settle(&mut plan, records);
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
fn an_end_the_reader_states_no_offset_for_needs_the_document_to_say_there_is_none() {
    let two_sided = |start: &str| {
        json!({"kind": "extrude", "value": {"span": {"kind": "between",
            "start": {"kind": start}, "end": {"kind": "amount", "value": lit(4.0)}}}})
    };
    let to_shape = up_to(
        json!({"kind": "to_geometry", "value": {"target": selection(vec![resolved("High")])}}),
    );
    for operation in [
        up_to(json!({"kind": "next"})),
        up_to(json!({"kind": "last"})),
        to_shape,
    ] {
        assert!(settled_with(operation.clone(), &offsets(-2.0, 0.0))
            .unwrap_err()
            .contains("offset by -2 mm"));
        assert!(settled_with(operation.clone(), &Records::default())
            .unwrap_err()
            .contains("is not stated"));
        // The other side's offset is not this end's.
        assert!(settled_with(operation, &offsets(0.0, 3.0)).is_ok());
    }
    for start in ["next", "last"] {
        assert!(settled_with(two_sided(start), &offsets(0.0, 3.0))
            .unwrap_err()
            .contains("offset by 3 mm"));
        assert!(settled_with(two_sided(start), &offsets(3.0, 0.0)).is_ok());
    }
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
    settle(&mut plan, &Records::default());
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
    settle(&mut plan, &Records::default());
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
    let (nested, bodies, moved) = nest_used_bodies(&two_bodies("join")).unwrap();
    assert_eq!(nested["scopes"][0]["roots"], json!([BODY]));
    assert_eq!(nested["features"][2]["component"], "one");
    let mut plan = Plan::new(&nested).unwrap();
    plan.bodies = bodies;
    plan.moved = moved;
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
fn a_used_body_left_out_is_consumed() {
    let (nested, bodies, moved) = nest_used_bodies(&two_bodies("join")).unwrap();
    let empty = json!({});
    let keeps = |records: &Records| {
        let mut plan = Plan::new(&nested).unwrap();
        plan.bodies = bodies.clone();
        plan.moved = moved.clone();
        settle(&mut plan, records);
        let row = project(
            &boolean("join", &[TOOL_BODY]),
            STEP,
            &plan,
            &Sketches::new(&empty),
            &Binder::new(&empty),
        );
        row.unwrap().unwrap().0["value"]["keep_tools"].clone()
    };
    let hiding = |ids: &[&str]| Records {
        left_out: ids.iter().map(|id| (*id).to_owned()).collect(),
        ..Records::default()
    };
    assert_eq!(keeps(&Records::default()), true);
    assert_eq!(keeps(&hiding(&[TOOL])), false);
    // A tool that is itself left out, as in a chain, still consumes its own tool.
    assert_eq!(keeps(&hiding(&[TOOL, BASE])), false);
}

#[test]
fn a_boolean_with_a_body_in_a_part_of_an_assembly_is_refused() {
    let operation = boolean("cut", &["fcstd:design:body#Tool"]);
    let records = Records {
        sliced: true,
        ..Records::default()
    };
    assert!(settled_with(operation.clone(), &records)
        .unwrap_err()
        .contains("part of an assembly"));
    assert!(settled_with(operation, &Records::default()).is_ok());
}

#[test]
fn a_third_bodys_steps_know_their_body() {
    const OTHER: &str = "fcstd:design:feature#Other";
    const OTHER_BODY: &str = "fcstd:design:container#OtherBody";
    let mut stated = two_bodies("join");
    stated["containers"]
        .as_array_mut()
        .unwrap()
        .push(body(OTHER_BODY, &[OTHER]));
    stated["features"]
        .as_array_mut()
        .unwrap()
        .push(feature(OTHER, json!({"kind": "native", "value": {}})));
    let (_, bodies, _) = nest_used_bodies(&stated).unwrap();
    assert_eq!(bodies[OTHER], OTHER_BODY);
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
fn a_body_used_twice_is_refused_beside_one_that_moved() {
    const ONCE: &str = "fcstd:design:feature#Once";
    const AGAIN: &str = "fcstd:design:feature#Again";
    const OTHER: &str = "fcstd:design:feature#Other";
    const OTHER_BODY: &str = "fcstd:design:container#OtherBody";
    let mut stated = two_bodies("join");
    stated["features"].as_array_mut().unwrap().extend([
        feature(AGAIN, boolean("join", &[TOOL_BODY])),
        feature(ONCE, boolean("join", &[OTHER_BODY])),
        feature(OTHER, json!({"kind": "native", "value": {}})),
    ]);
    // The twice-used Body is listed first, so it runs before both of its Booleans.
    let containers = vec![
        body(TOOL_BODY, &[TOOL]),
        body(BODY, &[BASE, STEP, AGAIN, ONCE]),
        body(OTHER_BODY, &[OTHER]),
    ];
    stated["scopes"][0]["roots"] = json!([TOOL_BODY, BODY, OTHER_BODY]);
    stated["containers"] = json!(containers);
    let (nested, bodies, moved) = nest_used_bodies(&stated).unwrap();
    assert_eq!(moved, BTreeSet::from([OTHER_BODY.to_owned()]));
    let mut plan = Plan::new(&nested).unwrap();
    plan.bodies = bodies;
    plan.moved = moved;
    let empty = json!({});
    let refused = project(
        &boolean("join", &[TOOL_BODY]),
        STEP,
        &plan,
        &Sketches::new(&empty),
        &Binder::new(&empty),
    );
    assert_eq!(refused.unwrap().unwrap_err(), MANY_USES);
}

#[cfg(feature = "freecad")]
#[test]
fn a_hidden_used_body_stays_when_hidden_bodies_are_included() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/freecad-partdesign/boolean_cut_hidden.FCStd");
    let bytes = std::fs::read(&path).unwrap();
    let format = crate::Format::FreeCadDocument;
    for include_hidden in [true, false] {
        let mut report = crate::Report::default();
        let model =
            crate::decode::decode_with_progress(format, &path, &bytes, &mut report, None).unwrap();
        let model =
            crate::source::finish_decoded(format, model, include_hidden, &mut report).unwrap();
        let wire = crate::ir_wire::to_value(&model.ir).unwrap();
        let combine = wire["model"]["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|feature| feature["name"] == "Combine")
            .unwrap();
        let keeps = combine["definition"]["value"]["keep_tools"]
            .as_bool()
            .unwrap_or(false);
        assert_eq!(keeps, include_hidden);
    }
}

#[test]
fn designs_of_other_formats_keep_their_order() {
    let text = two_bodies("join").to_string().replace("fcstd:", "test:");
    let stated: Value = serde_json::from_str(&text).unwrap();
    assert!(nest_used_bodies(&stated).is_none());
}
