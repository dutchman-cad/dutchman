#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;
use crate::assembly::solidworks::tests::{assembly_wire, cube, occurrence, resolved_with};
use crate::Assembly;

const RIM: &str = "synthetic:model:sketch#rim";

/// The cube with one more sketch, on its top, that converts a circle from an edge outside.
fn part() -> Model {
    let cube = cube();
    let mut wire = crate::ir_wire::to_value(&cube.ir).unwrap();
    let mut add = |arena: &str, row: Value| {
        wire["design"][arena].as_array_mut().unwrap().push(row);
    };
    add(
        "features",
        json!({"id": "synthetic:model:feature#rim", "name": "Rim",
            "suppressed": {"kind": "literal", "value": false},
            "native_ref": "synthetic:history:feature#rim",
            "definition": {"operation": {"kind": "sketch", "value": RIM}}}),
    );
    add(
        "sketches",
        json!({"id": RIM, "owner": "synthetic:model:feature#rim", "name": "Rim",
            "plane": {"kind": "placed", "inputs": [], "after": [], "resolved_in": {}, "resolved": {
                "origin": {"x": 0.0, "y": 0.0, "z": 10.0},
                "x_axis": {"x": 1.0, "y": 0.0, "z": 0.0},
                "y_axis": {"x": 0.0, "y": 1.0, "z": 0.0},
                "z_axis": {"x": 0.0, "y": 0.0, "z": 1.0}}},
            "solve": {"status": "current"}, "loops": [],
            "native_options": {}, "source_settings": {}}),
    );
    add(
        "sketch_entities",
        json!({"id": "synthetic:model:sketch-entity#rim", "sketch": RIM, "construction": false,
            "definition": {"kind": "free", "value": {"kind": "circle", "value": {
                "center": {"u": 1.0, "v": 2.0}, "radius": 3.0}}},
            "roles": [], "native_options": {}, "source_settings": {}}),
    );
    add(
        "sketch_constraints",
        json!({"id": "synthetic:model:sketch-constraint#rim", "sketch": RIM,
            "relation": {"kind": "native", "value": {"kind": CONVERTED, "values": [], "operands": [
                {"kind": "entity", "value": "synthetic:model:sketch-entity#rim"}]}},
            "native_options": {}, "source_settings": {}}),
    );
    wire["native"]["sldprt"]["synthetic_features"] = json!([
        {"id": "synthetic:history:feature#rim", "name": "Rim", "source_id": "41"}]);
    Model {
        ir: crate::ir_wire::from_value(wire).unwrap().into(),
        ..cube
    }
}

/// What an assembly states of the bent component `key`: the edge its rim follows, and a mesh.
fn record(key: usize, center: [f64; 3], entity: &str) -> Value {
    let [x, y, z] = center;
    let corner = |x: f64, y: f64| json!({"x": x, "y": y, "z": 0.0});
    let mut reference = json!({"feature_source_id": 41, "feature": "Rim", "entity": entity});
    if entity == "Edge" {
        reference["circle"] = json!({"center": {"x": x, "y": y, "z": z},
            "axis": {"x": 0.0, "y": 0.0, "z": -1.0}, "radius": 2.5});
    }
    json!({"id": format!("synthetic:assembly:flexible-part#{key}"),
        "occurrence": format!("synthetic:assembly:occurrence#{key}"),
        "references": [reference],
        "mesh": [{"vertices": [corner(0.0, 0.0), corner(1.0, 0.0), corner(0.0, 1.0)],
            "triangles": [[0, 1, 2]]}]})
}

/// The part placed three times, 30 mm apart, with what the assembly states of bent ones. The
/// third is turned a quarter about Z.
fn placed(records: Vec<Value>) -> Assembly {
    let part = part();
    let root = json!({"kind": "root"});
    let mut rows: Vec<Value> = (0..3)
        .map(|key| occurrence(key, "Pin.sldprt", root.clone()))
        .collect();
    rows[2]["transform"] = json!([[0, -1, 0, 60], [1, 0, 0, 0], [0, 0, 1, 0]]);
    let mut wire = assembly_wire(&part, rows);
    wire["native"]["sldprt"][ARENA] = json!(records);
    resolved_with(&part, wire)
}

fn uses(assembly: &Assembly) -> Vec<Option<String>> {
    let of = |part: &Model| flexible_use(part).map(|(using, _)| using.name);
    let parts = assembly.placements.iter().map(|placed| placed.part);
    parts.map(|part| of(&assembly.parts[part])).collect()
}

#[test]
fn a_bent_use_is_a_part_of_its_own_with_the_edge_it_follows() {
    let rigid = placed(Vec::new());
    assert_eq!(rigid.parts.len(), 1);
    // The point (4, 5, 12) of the part, above the plane of its sketch.
    let bent = placed(vec![record(2, [55.0, 4.0, 12.0], "Edge")]);
    assert_eq!(bent.parts.len(), 2);
    assert_eq!(uses(&bent), [None, None, Some("Part 2".to_owned())]);
    let own = &bent.parts[bent.placements[2].part];
    assert!(own.name.ends_with("(flexible 1)"), "{}", own.name);
    let (_, flexed) = flexible_use(own).unwrap();
    let moved = moved_circles(&own.ir, flexed).unwrap();
    assert_eq!(
        moved,
        [MovedCircle {
            sketch: RIM.to_owned(),
            from: ([1.0, 2.0, 10.0], 3.0),
            to: ([4.0, 5.0, 10.0], 2.5),
        }]
    );
    assert_eq!(flexed.model.tessellations.len(), 1);
}

#[test]
fn uses_with_different_edges_are_two_components_and_with_the_same_edge_one() {
    let identities = |second: [f64; 3]| {
        let records = vec![
            record(1, second, "Edge"),
            record(2, [55.0, 4.0, 12.0], "Edge"),
        ];
        let bent = placed(records);
        let of = |index: usize| {
            let part = bent.placements[index].part;
            (
                bent.identities[part].clone().unwrap(),
                bent.parts[part].name.clone(),
            )
        };
        [of(0), of(1), of(2)]
    };
    let [own, first, second] = identities([34.0, 5.0, 12.0]);
    assert_eq!(first, second);
    assert_ne!(own, first);
    let [_, first, second] = identities([33.0, 5.0, 12.0]);
    assert_ne!(first.0, second.0);
    assert!(first.1.ends_with("(flexible 1)") && second.1.ends_with("(flexible 2)"));
}

#[test]
fn a_use_that_follows_something_else_keeps_the_part_of_the_file() {
    let bent = placed(vec![record(2, [55.0, 4.0, 12.0], "Face")]);
    assert_eq!(bent.parts.len(), 1);
    assert_eq!(uses(&bent), [None, None, None]);
}
