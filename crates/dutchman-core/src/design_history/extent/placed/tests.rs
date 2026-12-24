use super::*;

const BLOCK: &str = "test:design:feature#2";
const PLANE: &str = "test:design:feature#1";
const SKETCH: &str = "test:design:sketch#1";

fn native(name: &str) -> Value {
    json!({"codec": "test", "value": {"kind": "text", "value": name}})
}

fn input(relation: &str, pick: Value) -> Value {
    json!({"role": {"subject": "whole", "relation": {"kind": relation}},
        "reference": {"kind": "picks", "value": {"at": {"kind": "input"},
            "picks": {"kind": "named", "value": [pick]}}}})
}

fn named(name: &str) -> Value {
    json!({"target": {"kind": "native", "value": {}}, "native": native(name)})
}

fn on_plane() -> Value {
    json!({"target": {"kind": "datum", "value": {"feature": PLANE}}})
}

/// `pick`, with `distance` mm between it and the limiting plane.
fn away(pick: Value, distance: f64) -> Value {
    let mut input = input("offset", pick);
    input["value"] = json!({"kind": "length", "value": {"kind": "literal", "value": distance}});
    input
}

fn to_plane(inputs: Value) -> Value {
    json!({"kind": "to_plane", "value": {"inputs": inputs, "after": [], "resolved_in": {}}})
}

fn ending(end: Value) -> Value {
    json!({"origin": {"kind": "profile_plane"},
        "span": {"kind": "between", "start": {"kind": "at_origin"}, "end": end}})
}

/// A plane 20 mm above the model origin that looks down, then an extrude. The body before the
/// extrude has a flat face at z = 6 whose outward side is down, a round face, and a corner.
fn place(operation: &Value) -> Result<Option<Value>, String> {
    place_in(operation, [PLANE, BLOCK])
}

/// [`place`], with the two features in the timeline order `order`.
fn place_in(operation: &Value, order: [&str; 2]) -> Result<Option<Value>, String> {
    let feature = BLOCK;
    let datum = json!({"id": PLANE, "name": "Plane", "definition": {"operation": {"kind": "datum", "value": {
        "element": {"kind": "plane", "value": {"inputs": [], "after": [], "resolved_in": {},
            "resolved": {"origin": xyz([1.0, 2.0, 20.0]), "normal": xyz([0.0, 0.0, -1.0]),
                "x_axis": xyz([1.0, 0.0, 0.0])}}},
        "native_options": {}, "source_settings": {}}}}});
    let design = json!({
        "scopes": [{"definition": "part", "roots": ["root"]}],
        "containers": [{"kind": "ordered", "value": {"id": "root", "kind": "timeline",
            "members": order.map(|id| json!({"kind": "feature", "value": id}))}}],
        "features": [datum, {"id": feature,
            "definition": {"operation": {"kind": "extrude", "value": {}}}}],
    });
    let mut plan = Plan::new(&design).unwrap();
    let entity = |kind: &str, id: &str, name: &str| json!({"entity": {"kind": kind, "value": id}, "native": native(name)});
    plan.input_topologies = vec![json!({"id": "before", "input_of": feature,
        "bodies": ["body"],
        "face_owners": [{"face": "flat", "body": "body"}, {"face": "round", "body": "body"}],
        "face_geometry": [
            {"face": "flat", "reversed": true, "surface": {"kind": "plane",
                "origin": xyz([0.0, 0.0, 6.0]), "normal": xyz([0.0, 0.0, 1.0]),
                "u_axis": xyz([1.0, 0.0, 0.0])}},
            {"face": "round", "reversed": false, "surface": {"kind": "cylinder"}}],
        "entity_names": [entity("face", "flat", "FLAT"), entity("face", "round", "ROUND"),
            entity("vertex", "corner", "CORNER")]})];
    let profile = Profile {
        sketch: SKETCH,
        origin: [0.0, 0.0, 2.0],
        normal: [0.0, 0.0, 1.0],
    };
    place_planes(operation, Some(profile), feature, &plan)
}

fn height(operation: &Value, path: &str) -> f64 {
    let placed = place(operation).unwrap().unwrap();
    let plane = placed.pointer(path).unwrap();
    assert_eq!(plane["value"]["inputs"], json!([]));
    plane["value"]["resolved"]["origin"]["z"].as_f64().unwrap()
}

fn end_height(input: Value) -> f64 {
    height(&ending(to_plane(json!([input]))), "/span/end")
}

#[test]
fn a_datum_or_a_flat_face_places_the_end() {
    assert_eq!(end_height(input("coincident", on_plane())), 20.0);
    assert_eq!(end_height(input("coincident", named("FLAT"))), 6.0);
}

#[test]
fn a_vertex_and_the_sketch_direction_place_the_end() {
    let mut corner = named("CORNER");
    corner["witness"] = json!({"point": xyz([3.0, 5.0, 11.0]), "curves": []});
    let sketch = json!({"target": {"kind": "sketch", "value": SKETCH}});
    let vertex = input("coincident", corner);
    let along = input("parallel", sketch);
    let stated = ending(to_plane(json!([vertex, along])));
    assert_eq!(height(&stated, "/span/end"), 11.0);
    // The vertex alone does not say which way the plane looks.
    let alone = ending(to_plane(json!([vertex])));
    assert_eq!(place(&alone).unwrap(), None);
    let unplaced = ending(to_plane(json!([
        input("coincident", named("CORNER")),
        along
    ])));
    assert!(place(&unplaced)
        .unwrap_err()
        .contains("vertex is not stored"));
}

#[test]
fn a_start_plane_is_placed() {
    let from = |input: Value| {
        json!({"origin": {"kind": "plane", "value": to_plane(json!([input]))["value"]},
            "span": {"kind": "between", "start": {"kind": "at_origin"},
                "end": {"kind": "through_all"}}})
    };
    let start = from(input("coincident", on_plane()));
    assert_eq!(height(&start, "/origin"), 20.0);
    assert_eq!(place(&from(away(on_plane(), 3.0))).unwrap(), None);
}

#[test]
fn what_does_not_fix_one_plane_is_never_placed() {
    let round = ending(to_plane(json!([input("coincident", named("ROUND"))])));
    assert!(place(&round).unwrap_err().contains("not flat"));
    // These keep the ordinary refusal.
    let mut moved = ending(to_plane(json!([input("coincident", on_plane())])));
    moved["span"]["end"]["value"]["after"] = json!([{"kind": "translate", "value": {"axis": "z",
        "distance": {"kind": "literal", "value": 2.0}}}]);
    let tangent = ending(to_plane(json!([input("tangent", on_plane())])));
    let unknown = ending(to_plane(json!([input("coincident", named("GONE"))])));
    for operation in [moved, tangent, unknown] {
        assert_eq!(place(&operation).unwrap(), None);
    }
    // The side an offset is measured to is not established.
    let offset = ending(to_plane(json!([away(on_plane(), 3.0)])));
    assert_eq!(place(&offset).unwrap(), None);
}

#[test]
fn a_plane_that_comes_later_is_refused() {
    let end = ending(to_plane(json!([input("coincident", on_plane())])));
    assert!(place_in(&end, [BLOCK, PLANE])
        .unwrap_err()
        .contains("does not come before it"));
}
