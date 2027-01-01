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
    let moved = moved_steps(&own.ir, flexed).unwrap();
    assert_eq!(
        moved,
        [Moved::Circle {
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
fn a_bent_part_of_a_sub_assembly_is_bent_in_every_copy_of_it() {
    let record = record(2, [55.0, 4.0, 12.0], "Edge");
    let id = record["occurrence"].as_str().unwrap().to_owned();
    let mut uses = Uses {
        file: "Top.sldasm".to_owned(),
        records: BTreeMap::from([(id.clone(), record)]),
        shapes: Vec::new(),
        built: 0,
        made: Vec::new(),
    };
    let straight = std::rc::Rc::new(part());
    let mut of = |id: &str| {
        let mut row = occurrence(2, "Pin.sldprt", json!({"kind": "root"}));
        row["id"] = json!(id);
        row["transform"] = json!([[0, -1, 0, 60], [1, 0, 0, 0], [0, 0, 1, 0]]);
        uses.part(&row, (0, straight.clone()), 1)
    };
    let first = of(&id);
    // The second copy of the sub-assembly holds the part under an id of its own.
    let second = of(&format!("{}:copy", json!([id, 2])));
    assert!(flexible_use(&first.1).is_some());
    assert!(flexible_use(&second.1).is_some());
    // The copies stay one component.
    assert_eq!(first.0, second.0);
    let other = of("synthetic:assembly:occurrence#7");
    assert_eq!(other.0, 0);
}

#[test]
fn a_use_that_follows_something_else_keeps_the_part_of_the_file() {
    let bent = placed(vec![record(2, [55.0, 4.0, 12.0], "Face")]);
    assert_eq!(bent.parts.len(), 1);
    assert_eq!(uses(&bent), [None, None, None]);
}

/// The part with a converted line in place of the circle, and the points at its two ends.
fn part_with_line() -> Model {
    let mut part = part();
    let mut wire = crate::ir_wire::to_value(&part.ir).unwrap();
    let entities = wire["design"]["sketch_entities"].as_array_mut().unwrap();
    let line = "synthetic:model:sketch-entity#rim";
    let row = entities.iter_mut().find(|row| row["id"] == line).unwrap();
    let ends = [json!({"u": 1.0, "v": 2.0}), json!({"u": 7.0, "v": 2.0})];
    row["definition"]["value"] =
        json!({"kind": "line", "value": {"start": ends[0], "end": ends[1]}});
    let sample = row.clone();
    for (role, at) in ["start", "end"].iter().zip(&ends) {
        let mut point = sample.clone();
        point["id"] = json!(format!("synthetic:model:sketch-entity#{role}"));
        point["definition"]["value"] = json!({"kind": "point", "value": at});
        point["roles"] = json!([{"of": line, "role": {"kind": role}}]);
        point.as_object_mut().unwrap().remove("construction");
        entities.push(point);
    }
    part.ir = crate::ir_wire::from_value(wire).unwrap().into();
    part
}

#[test]
fn a_line_follows_the_edge_with_its_ends_and_keeps_its_sense() {
    let part = part_with_line();
    let mut design = serde_json::to_value(&part.ir.design).unwrap();
    let at = |x: f64, y: f64| json!({"x": x, "y": y, "z": 40.0});
    let reference = json!({"feature_source_id": 41, "feature": "Rim", "entity": "Edge",
        // The edge runs against the line.
        "line": {"start": at(9.0, 3.0), "end": at(2.0, 3.0)}});
    let still = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let edge = &reference["line"];
    let (_, ends) = follow_line(&part, &mut design, &reference, edge, &still).unwrap();
    assert_eq!(ends, [2.0, 3.0, 9.0, 3.0]);
    let mut flexed = (*part.ir).clone();
    flexed.design = serde_json::from_value(design.clone()).unwrap();
    assert_eq!(
        moved_steps(&part.ir, &flexed).unwrap(),
        [Moved::Line {
            sketch: RIM.to_owned(),
            from: [[1.0, 2.0, 10.0], [7.0, 2.0, 10.0]],
            to: [[2.0, 3.0, 10.0], [9.0, 3.0, 10.0]],
        }]
    );
    let end = rows(&design, "sketch_entities")
        .iter()
        .find(|row| row["id"] == "synthetic:model:sketch-entity#end")
        .unwrap();
    assert_eq!(
        end["definition"]["value"]["value"],
        json!({"u": 9.0, "v": 3.0})
    );
    // An edge across the sketch plane is no line in it.
    let across = json!({"start": at(9.0, 3.0), "end": {"x": 9.0, "y": 3.0, "z": 50.0}});
    assert!(follow_line(&part, &mut design, &reference, &across, &still).is_none());
}

#[test]
fn the_ends_of_a_line_go_along_it_to_the_edges_they_lie_on() {
    const LINE: &str = "synthetic:model:sketch-entity#rim";
    let part = part_with_line();
    let mut design = serde_json::to_value(&part.ir.design).unwrap();
    let held = |number: u64, role: &str| {
        json!({"sketch": RIM, "relation": {"kind": "native", "value": {
            "kind": "sldprt:sketch-relation:9", "operands": [
                {"kind": "model", "value": {"at": {"kind": "input"}, "picks": {"kind": "named",
                    "value": [{"native": {"codec": "sldprt",
                        "value": {"kind": "integers", "value": [number]}}}]}}},
                {"kind": "entity", "value": format!("synthetic:model:sketch-entity#{role}")}]}}})
    };
    // The numbers order the edges, not the rows.
    design["sketch_constraints"] = json!([held(2, "end"), held(1, "start")]);
    let at = |x: f64, y: f64| json!({"x": x, "y": y, "z": 40.0});
    let edge =
        |x: f64| json!({"entity": "Face", "line": {"start": at(x, 0.0), "end": at(x + 1.0, 1.0)}});
    let still = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let follow = |design: &Value, edges: &[&Value]| {
        let mut design = design.clone();
        let (entity, ends) = follow_ends(&mut design, RIM, edges, &still)?;
        assert_eq!(entity, LINE);
        assert_eq!(
            line(entity_row(&mut design, LINE)?)?.concat(),
            ends,
            "the row and the answer"
        );
        Some((ends, design))
    };
    // The line runs along y = 2, where an edge from (x, 0) at 45 degrees is at x + 2.
    let (near, far) = (edge(-3.0), edge(10.0));
    let (ends, moved) = follow(&design, &[&near, &far]).unwrap();
    for (got, wanted) in ends.iter().zip([-1.0, 2.0, 12.0, 2.0]) {
        assert!((got - wanted).abs() < 1e-9, "{ends:?}");
    }
    let end = rows(&moved, "sketch_entities")
        .iter()
        .find(|row| row["id"] == "synthetic:model:sketch-entity#end")
        .unwrap();
    let end = place(&end["definition"]["value"]["value"]).unwrap();
    assert!((end[0] - 12.0).abs() < 1e-9 && (end[1] - 2.0).abs() < 1e-9);
    // In the other order the line would be turned round.
    assert!(follow(&design, &[&far, &near]).is_none());
    // An edge without a relation, or one that runs beside the line, says nothing.
    assert!(follow(&design, &[&near]).is_none());
    let beside = json!({"line": {"start": at(0.0, 5.0), "end": at(9.0, 5.0)}});
    assert!(follow(&design, &[&near, &beside]).is_none());
    // A point that ends another line as well would take that one along.
    let mut shared = design.clone();
    let rows = shared["sketch_entities"].as_array_mut().unwrap();
    let start = rows
        .iter_mut()
        .find(|row| row["id"] == "synthetic:model:sketch-entity#start")
        .unwrap();
    start["roles"]
        .as_array_mut()
        .unwrap()
        .push(json!({"of": "other", "role": {"kind": "end"}}));
    assert!(follow(&shared, &[&near, &far]).is_none());
}

#[test]
fn an_end_at_a_face_of_another_part_has_the_height_of_that_face() {
    let design = json!({"sketches": [{"id": "s", "plane": {"resolved": {
        "origin": {"x": 0.0, "y": 0.0, "z": 10.0},
        "x_axis": {"x": 1.0, "y": 0.0, "z": 0.0},
        "y_axis": {"x": 0.0, "y": 1.0, "z": 0.0}}}}]});
    let extrude = |z: f64, normal: [f64; 3]| {
        let [x, y, up] = normal;
        json!({"definition": {"operation": {"kind": "extrude", "value": {
            "profile": {"picks": {"value": [{"target": {"kind": "sketch", "value": "s"}}]}},
            "span": {"kind": "between", "start": {"kind": "at_origin"},
                "end": {"kind": "to_geometry", "value": {"target": {"picks": {"value": [
                    {"witness": {"surface": {"kind": "plane",
                        "origin": {"x": 3.0, "y": 4.0, "z": z},
                        "normal": {"x": x, "y": y, "z": up}}}}]}}}}}}}}})
    };
    let height = |feature: &Value| end_height(&design, feature);
    assert_eq!(
        height(&extrude(35.0, [0.0, 0.0, -1.0])),
        Some(("s".to_owned(), 25.0))
    );
    assert_eq!(
        height(&extrude(4.0, [0.0, 0.0, 1.0])),
        Some(("s".to_owned(), -6.0))
    );
    // A plane at a slant has no one height.
    assert_eq!(height(&extrude(35.0, [0.6, 0.0, 0.8])), None);
    let mut offset = extrude(35.0, [0.0, 0.0, 1.0]);
    offset["definition"]["operation"]["value"]["span"]["end"]["value"]["offset"] = json!({});
    assert_eq!(height(&offset), None);
}
