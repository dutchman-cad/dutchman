//! What a Body's steps state, before and after the Body's Placement is applied.

use serde_json::json;

use super::*;

const T: f64 = 1.0 / 3.0;
const BODY: &str = "fcstd:design:container#Body";

/// 60 degrees about (1, 1, 1), then 10, 20, and 30 mm. It takes 3 mm along X to (2, 2, -1),
/// along Y to (-1, 2, 2), and along Z to (2, -1, 2).
fn placement() -> Transform {
    Transform::affine([
        [2.0 * T, -T, 2.0 * T, 10.0],
        [2.0 * T, 2.0 * T, -T, 20.0],
        [-T, 2.0 * T, 2.0 * T, 30.0],
    ])
    .unwrap()
}

fn xyz(x: f64, y: f64, z: f64) -> Value {
    json!({"x": x, "y": y, "z": z})
}

fn construction(after: Value, resolved: Value) -> Value {
    json!({"inputs": [], "after": after, "resolved": resolved, "resolved_in": {}})
}

fn assert_near(actual: &Value, expected: [f64; 3]) {
    let actual = coordinates(actual.as_object().unwrap()).unwrap();
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-9),
        "{actual:?} instead of {expected:?}"
    );
}

fn walked(mut value: Value) -> Option<Value> {
    Mover(placement())
        .walk(&mut value, "", 0)
        .is_ok()
        .then_some(value)
}

#[test]
fn datums_move_as_points_axes_and_planes() {
    let moved = walked(json!({
        "a": {"kind": "points", "value": [construction(json!([]), xyz(3.0, 0.0, 0.0))]},
        "b": {"kind": "axis", "value": construction(json!([]),
            json!({"origin": xyz(0.0, 3.0, 0.0), "direction": xyz(0.0, 0.0, 1.0)}))},
        "c": {"kind": "plane", "value": construction(json!([]),
            json!({"origin": xyz(0.0, 0.0, 3.0), "normal": xyz(1.0, 0.0, 0.0),
                "x_axis": xyz(0.0, 1.0, 0.0)}))},
    }))
    .unwrap();
    assert_near(&moved["a"]["value"][0]["resolved"], [12.0, 22.0, 29.0]);
    let axis = &moved["b"]["value"]["resolved"];
    assert_near(&axis["origin"], [9.0, 22.0, 32.0]);
    assert_near(&axis["direction"], [2.0 * T, -T, 2.0 * T]);
    let plane = &moved["c"]["value"]["resolved"];
    assert_near(&plane["origin"], [12.0, 19.0, 32.0]);
    assert_near(&plane["normal"], [2.0 * T, 2.0 * T, -T]);
    assert_near(&plane["x_axis"], [-T, 2.0 * T, 2.0 * T]);
}

#[test]
fn a_direction_turns_and_does_not_move() {
    for field in ["direction", "pull"] {
        let moved = walked(json!({
            field: construction(json!([]), xyz(0.0, 0.0, -1.0))}))
        .unwrap();
        assert_near(&moved[field]["resolved"], [-2.0 * T, T, -2.0 * T]);
    }
}

#[test]
fn a_coil_moves_with_the_frame_of_its_helix() {
    let frame = json!({"origin": xyz(3.0, 0.0, 0.0), "x_axis": xyz(1.0, 0.0, 0.0),
        "y_axis": xyz(0.0, 1.0, 0.0), "z_axis": xyz(0.0, 0.0, 1.0)});
    let moved = walked(
        json!({"helix": {"placement": construction(json!([]), frame),
        "shape": {"kind": "spiral", "value": {}}}}),
    )
    .unwrap();
    let frame = &moved["helix"]["placement"]["resolved"];
    assert_near(&frame["origin"], [12.0, 22.0, 29.0]);
    assert_near(&frame["x_axis"], [2.0 * T, 2.0 * T, -T]);
    assert_near(&frame["y_axis"], [-T, 2.0 * T, 2.0 * T]);
    assert_near(&frame["z_axis"], [2.0 * T, -T, 2.0 * T]);
}

#[test]
fn a_pick_moves_with_the_edge_and_face_it_was_made_at() {
    let moved = walked(json!({"picks": {"kind": "named", "value": [{
        "target": {"kind": "native", "value": {}},
        "witness": {
            "point": xyz(3.0, 0.0, 0.0),
            "direction": xyz(1.0, 0.0, 0.0),
            "endpoints": [xyz(0.0, 0.0, 0.0), xyz(0.0, 3.0, 0.0)],
            "curves": [{"kind": "line", "origin": xyz(0.0, 0.0, 3.0),
                "direction": xyz(0.0, 1.0, 0.0)}],
            "surface": {"kind": "plane", "origin": xyz(0.0, 0.0, 3.0),
                "normal": xyz(0.0, 0.0, 1.0), "u_axis": xyz(1.0, 0.0, 0.0)}}}]}}))
    .unwrap();
    let witness = &moved["picks"]["value"][0]["witness"];
    assert_near(&witness["point"], [12.0, 22.0, 29.0]);
    assert_near(&witness["direction"], [2.0 * T, 2.0 * T, -T]);
    assert_near(&witness["endpoints"][0], [10.0, 20.0, 30.0]);
    assert_near(&witness["endpoints"][1], [9.0, 22.0, 32.0]);
    assert_near(&witness["curves"][0]["origin"], [12.0, 19.0, 32.0]);
    assert_near(&witness["curves"][0]["direction"], [-T, 2.0 * T, 2.0 * T]);
    assert_near(&witness["surface"]["origin"], [12.0, 19.0, 32.0]);
    assert_near(&witness["surface"]["normal"], [2.0 * T, -T, 2.0 * T]);
    assert_near(&witness["surface"]["u_axis"], [2.0 * T, 2.0 * T, -T]);
}

#[test]
fn a_matrix_after_references_stays_relative_to_them() {
    let shift = json!([
        [1.0, 0.0, 0.0, 3.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0]
    ]);
    let fixed = json!([{"kind": "fixed", "value": shift}]);
    let mut attached = construction(fixed.clone(), Value::Null);
    attached["inputs"] = json!([{"reference": {"kind": "picks", "value": {}}}]);
    let moved = walked(json!({"free": construction(fixed.clone(), Value::Null),
        "attached": attached}))
    .unwrap();
    assert_eq!(moved["attached"]["after"], fixed);
    let rows = &moved["free"]["after"][0]["value"];
    let position = [0, 1, 2].map(|row: usize| rows[row][3].as_f64().unwrap());
    assert_near(
        &xyz(position[0], position[1], position[2]),
        [12.0, 22.0, 29.0],
    );
}

#[test]
fn what_can_not_be_told_apart_is_refused() {
    for value in [
        // A point or a direction that no known field holds.
        json!({"unknown": construction(json!([]), xyz(1.0, 0.0, 0.0))}),
        json!({"unknown": xyz(1.0, 0.0, 0.0)}),
        // Factors along the axes of the model.
        json!({"factors": {"kind": "per_axis", "value": {"factors": [null, null, null]}}}),
        // A copy with a matrix of its own.
        json!({"transform": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]}),
        // Coordinates in the frame of nothing.
        json!({"point": {"inputs": [{"value": {"kind": "position", "value": {}}}],
            "after": [], "resolved": xyz(1.0, 0.0, 0.0), "resolved_in": {}}}),
    ] {
        assert!(walked(value.clone()).is_none(), "{value}");
    }
}

fn frame(origin: Value) -> Value {
    json!({"origin": origin, "x_axis": xyz(1.0, 0.0, 0.0), "y_axis": xyz(0.0, 1.0, 0.0),
        "z_axis": xyz(0.0, 0.0, 1.0)})
}

fn primitive(id: &str, placement: Option<Value>) -> Value {
    let mut value = json!({
        "shape": {"kind": "box", "value": {"size": [
            {"kind": "literal", "value": 1.0}, {"kind": "literal", "value": 2.0},
            {"kind": "literal", "value": 3.0}]}},
        "output": {"body": {"kind": "solid"}, "boolean": {"kind": "new_body"}},
        "native_options": {}, "source_settings": {}});
    if let Some(placement) = placement {
        value["placement"] = placement;
    }
    json!({"id": id, "definition": {"operation": {"kind": "primitive", "value": value}}})
}

/// A Body at `rows` with a sketch, a box that states no frame, and a box 3 mm along X.
fn design(rows: Option<Transform>) -> CadIr {
    let mut ir = CadIr::empty();
    let ids = ["Sketch", "Box", "Box001"].map(|name| format!("fcstd:design:feature#{name}"));
    let mut container = json!({"kind": "ordered", "value": {
        "id": BODY, "name": "Body", "kind": "body", "folders": [],
        "members": ids.iter().map(|id| json!({"kind": "feature", "value": id}))
            .collect::<Vec<_>>()}});
    if let Some(rows) = rows {
        container["value"]["placement"] = json!({"inputs": [],
            "after": [{"kind": "fixed", "value": rows}], "resolved_in": {}});
    }
    let shifted = construction(
        json!([{"kind": "fixed", "value":
            [[1.0, 0.0, 0.0, 3.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]}]),
        frame(xyz(3.0, 0.0, 0.0)),
    );
    let mut plane = construction(json!([]), frame(xyz(0.0, 0.0, 3.0)));
    plane["kind"] = json!("placed");
    ir.design.containers = vec![serde_json::from_value(container).unwrap()];
    ir.design.features = vec![
        serde_json::from_value(json!({"id": ids[0], "definition": {"operation":
            {"kind": "sketch", "value": "fcstd:design:sketch#Sketch"}}}))
        .unwrap(),
        serde_json::from_value(primitive(&ids[1], None)).unwrap(),
        serde_json::from_value(primitive(&ids[2], Some(shifted))).unwrap(),
    ];
    ir.design.sketches = vec![serde_json::from_value(json!({
        "id": "fcstd:design:sketch#Sketch", "owner": ids[0], "plane": plane,
        "solve": {"status": "current"}, "loops": [], "native_options": {},
        "source_settings": {}}))
    .unwrap()];
    ir
}

fn text(ir: &CadIr) -> String {
    serde_json::to_string(&ir.design).unwrap()
}

#[test]
fn a_primitive_takes_the_placement_with_or_without_a_frame_of_its_own() {
    let mut ir = design(Some(placement()));
    place(&mut ir, &BTreeMap::new(), &mut Report::default());
    let design = serde_json::to_value(&ir.design).unwrap();
    let frame = |n: usize| {
        design["features"][n]["definition"]["operation"]["value"]["placement"]["resolved"].clone()
    };
    assert_near(&frame(1)["origin"], [10.0, 20.0, 30.0]);
    assert_near(&frame(1)["z_axis"], [2.0 * T, -T, 2.0 * T]);
    assert_near(&frame(2)["origin"], [12.0, 22.0, 29.0]);
    assert_near(&frame(2)["x_axis"], [2.0 * T, 2.0 * T, -T]);
    let plane = &design["sketches"][0]["plane"]["resolved"];
    assert_near(&plane["origin"], [12.0, 19.0, 32.0]);
}

#[test]
fn a_step_outside_the_body_that_uses_its_sketch_is_refused() {
    let elsewhere = |sketch: &str| -> Feature {
        serde_json::from_value(json!({"id": "fcstd:design:feature#Elsewhere", "definition":
            {"operation": {"kind": "sketch", "value": sketch}}}))
        .unwrap()
    };
    for (sketch, refused) in [
        ("fcstd:design:sketch#Sketch", true),
        ("fcstd:design:sketch#Other", false),
    ] {
        let mut ir = design(Some(placement()));
        ir.design.features.push(elsewhere(sketch));
        let mut report = Report::default();
        place(&mut ir, &BTreeMap::new(), &mut report);
        let marked = |feature: &Feature| {
            let placement = feature.placement.as_ref();
            placement.is_some_and(|placement| placement.resolved.is_none())
        };
        let (outside, own) = ir.design.features.split_last().unwrap();
        assert_eq!(marked(outside), refused, "{sketch}");
        assert!(!own.iter().any(marked), "{sketch}");
        let mut losses = report.losses().iter();
        let said = losses.any(|loss| loss.detail.contains("steps outside this Body"));
        assert_eq!(said, refused, "{sketch}");
    }
}

#[test]
fn a_placement_is_applied_once() {
    let mut ir = design(Some(placement()));
    place(&mut ir, &BTreeMap::new(), &mut Report::default());
    let once = text(&ir);
    place(&mut ir, &BTreeMap::new(), &mut Report::default());
    assert_eq!(text(&ir), once);
}

#[test]
fn a_body_that_stands_at_the_origin_is_left_byte_for_byte() {
    for rows in [None, Some(Transform::identity())] {
        let mut ir = design(rows);
        let before = text(&ir);
        let mut report = Report::default();
        place(&mut ir, &BTreeMap::new(), &mut report);
        assert_eq!(text(&ir), before);
        assert!(report.losses().is_empty());
    }
}

#[test]
fn a_placement_that_is_no_rotation_and_move_refuses_the_steps() {
    let stretched = [
        [2.0, 0.0, 0.0, 10.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let mirrored = [
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    for rows in [stretched, mirrored] {
        let mut ir = design(Transform::affine(rows));
        let mut report = Report::default();
        place(&mut ir, &BTreeMap::new(), &mut report);
        for feature in &ir.design.features {
            let marked = feature.placement.as_ref().unwrap();
            assert!(marked.resolved.is_none());
        }
        let SketchPlane::Placed(plane) = &ir.design.sketches[0].plane else {
            panic!("the sketch lost its plane");
        };
        assert!(plane.resolved.is_none());
        assert!(report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("not a plain rotation and move")));
    }
    // A matrix that holds no finite number is no Transform to begin with.
    assert!(Transform::affine([[f64::NAN; 4]; 3]).is_none());
}

#[test]
fn a_shape_stored_after_a_step_moves_with_the_body() {
    let body = placed(&design(Some(placement())), &BTreeMap::new())
        .pop()
        .unwrap();
    let stored = |feature: &str| -> Evaluation {
        serde_json::from_value(json!({"id": "fcstd:design:evaluation#1",
            "scope": "fcstd:model:product_definition#1",
            "of": {"kind": "tool", "value": feature}, "status": "current",
            "content": {"base": {"kind": "empty"}, "delta": {
                "records": serde_json::to_value(
                    cadmpeg_ir::examples::unit_cube().unwrap().geometry).unwrap(),
                "removed": [], "names": [], "owners": {}, "members": {},
                "instance_bodies": [], "poses": []}}}))
        .unwrap()
    };
    let transform = |feature: &str| {
        let mut evaluation = stored(feature);
        move_state(&mut evaluation, &body);
        evaluation.content.unwrap().delta.records.bodies[0].transform
    };
    assert_eq!(transform("fcstd:design:feature#Box"), Some(body.placement));
    assert_eq!(transform("fcstd:design:feature#Elsewhere"), None);
}
