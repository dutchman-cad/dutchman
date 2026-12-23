// Test helpers outside `#[test]` functions are not covered by clippy.toml's allowances.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::{key, motion, Tree};
use crate::design_history::json::vector;
use crate::design_history::tests::square_sketch;

fn id(name: &str) -> String {
    format!("test:design:feature#{name}")
}

fn body(name: &str) -> String {
    format!("test:model:body#{name}")
}

fn literal(value: f64) -> Value {
    json!({"kind": "literal", "value": value})
}

fn frame(origin: [f64; 3], x: [f64; 3], y: [f64; 3], z: [f64; 3]) -> Value {
    json!({"inputs": [], "after": [], "resolved_in": {},
        "resolved": {"origin": origin, "x_axis": x, "y_axis": y, "z_axis": z}})
}

fn at(origin: [f64; 3]) -> Value {
    frame(origin, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0])
}

fn object(name: &str, kind: &str, value: Value) -> Value {
    json!({"id": id(name), "name": name, "native_ref": id(name),
        "definition": {"operation": {"kind": kind, "value": value}}})
}

fn solid(name: &str, shape: Value) -> Value {
    object(
        name,
        "primitive",
        json!({"shape": shape,
            "output": {"body": {"kind": "solid"}, "boolean": {"kind": "new_body"}},
            "native_options": {}, "source_settings": {}}),
    )
}

fn cube(name: &str) -> Value {
    let side = literal(10.0);
    solid(
        name,
        json!({"kind": "box", "value": {"size": [side, side, side]}}),
    )
}

fn picks(names: &[&str]) -> Value {
    let picks: Vec<Value> = names
        .iter()
        .map(|name| json!({"target": {"kind": "feature_result", "value": id(name)}}))
        .collect();
    json!({"at": {"kind": "current"}, "picks": {"kind": "named", "value": picks},
        "native": ["test:native:property#Shapes"]})
}

fn boolean(name: &str, op: &str, base: Option<&str>, tools: &[&str]) -> Value {
    let mut value = json!({"tools": picks(tools), "op": {"kind": op}, "tools_after": "kept",
        "native_options": {}, "source_settings": {}});
    if let Some(base) = base {
        value["target"] = picks(&[base]);
    }
    object(name, "combine", value)
}

/// A group of `objects` in name order, as the FreeCAD codec lists them, each with its body.
fn document(mut objects: Vec<Value>, sketches: Vec<(Value, Vec<Value>)>) -> Value {
    objects.sort_by_key(|object| object["id"].as_str().unwrap().to_owned());
    let members: Vec<Value> = objects
        .iter()
        .map(|object| json!({"kind": "feature", "value": object["id"]}))
        .collect();
    let current: Vec<Value> = objects
        .iter()
        .filter(|object| object["definition"]["operation"]["kind"] != "sketch")
        .map(|object| {
            json!({"at": {"kind": "after", "value": {"kind": "feature", "value": object["id"]}},
                "bodies": [body(object["name"].as_str().unwrap())]})
        })
        .collect();
    let entities: Vec<Value> = sketches
        .iter()
        .flat_map(|(_, entities)| entities.clone())
        .collect();
    let sketches: Vec<Value> = sketches.into_iter().map(|(sketch, _)| sketch).collect();
    json!({
        "scopes": [{"definition": "test:model:product_definition#1", "roots": ["test:group"],
            "current": current, "unproduced": []}],
        "containers": [{"kind": "unordered",
            "value": {"id": "test:group", "kind": "group", "members": members}}],
        "features": objects, "sketches": sketches, "sketch_entities": entities,
    })
}

/// Arranges `design` as the app leaves a document: it shows `shown` and hides the rest.
fn arrange(design: &Value, shown: &[&str]) -> Option<Tree> {
    arrange_with_failed(design, shown, &[])
}

/// As [`arrange`], where the document also shows `failed`, which have no body.
fn arrange_with_failed(design: &Value, shown: &[&str], failed: &[&str]) -> Option<Tree> {
    let visible: BTreeSet<String> = shown.iter().chain(failed).map(|name| id(name)).collect();
    let hidden: BTreeSet<String> = design["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|feature| feature["id"].as_str())
        .filter(|object| !visible.contains(*object))
        .map(str::to_owned)
        .collect();
    let shown: Vec<String> = shown.iter().map(|name| body(name)).collect();
    let shown: BTreeSet<&str> = shown.iter().map(String::as_str).collect();
    Tree::arrange(design, &shown, || hidden)
}

fn order(tree: &Tree) -> Vec<&str> {
    tree.design["containers"][0]["value"]["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| key(member["value"].as_str().unwrap()))
        .collect()
}

fn combine<'a>(tree: &'a Tree, name: &str) -> &'a Value {
    let (definition, _) = tree.steps[&id(name)].operation.as_ref().unwrap();
    assert_eq!(definition["kind"], "combine");
    &definition["value"]
}

fn shown_body(name: &str) -> Value {
    json!({"kind": "bodies", "value": [body(name)]})
}

fn made_by(name: &str) -> Value {
    json!({"kind": "generated", "value": {"bodies": [
        {"feature": id(name), "local_id": body(name)}]}})
}

#[test]
fn a_cut_of_a_fused_body_changes_the_body_of_the_first_object() {
    let design = document(
        vec![
            cube("Box"),
            boolean("Cut", "cut", Some("Fusion"), &["Tool"]),
            cube("Cylinder"),
            boolean("Fusion", "join", Some("Box"), &["Cylinder"]),
            cube("Tool"),
        ],
        vec![],
    );
    let tree = arrange(&design, &["Cut"]).unwrap();
    assert_eq!(order(&tree), ["Box", "Cylinder", "Fusion", "Tool", "Cut"]);
    assert!(tree.refusals.is_empty() && tree.unused.is_empty());
    // The box's body is the one the document shows in the end.
    assert_eq!(tree.outputs[&id("Box")], [body("Cut")]);
    assert!(tree.outputs[&id("Tool")].is_empty());
    let made: Vec<&str> = tree
        .results
        .iter()
        .map(|row| key(row["output_of"].as_str().unwrap()))
        .collect();
    assert_eq!(made, ["Cylinder", "Tool"]);
    for (name, op, tool) in [("Fusion", "join", "Cylinder"), ("Cut", "cut", "Tool")] {
        let step = combine(&tree, name);
        assert_eq!(step["op"], op);
        assert_eq!(step["keep_tools"], false);
        assert_eq!(step["operands"]["target"], shown_body("Cut"));
        assert_eq!(step["operands"]["tools"], made_by(tool));
        assert!(tree.steps[&id(name)].before.is_empty());
    }
}

#[test]
fn a_nested_tree_resolves_every_operand_to_a_living_body() {
    let design = document(
        vec![
            cube("A"),
            cube("B"),
            cube("C"),
            boolean("Common", "intersect", None, &["Cut", "D"]),
            boolean("Cut", "cut", Some("Fuse"), &["C"]),
            cube("D"),
            boolean("Fuse", "join", None, &["A", "B"]),
        ],
        vec![],
    );
    let tree = arrange(&design, &["Common"]).unwrap();
    assert_eq!(order(&tree), ["A", "B", "C", "D", "Fuse", "Cut", "Common"]);
    for (name, tool) in [("Fuse", "B"), ("Cut", "C"), ("Common", "D")] {
        let step = combine(&tree, name);
        assert_eq!(step["operands"]["target"], shown_body("Common"), "{name}");
        assert_eq!(step["operands"]["tools"], made_by(tool), "{name}");
    }
}

#[test]
fn an_object_used_twice_is_kept_as_a_tool_and_copied_as_a_target() {
    let mut common = boolean("Common", "intersect", Some("A"), &["B"]);
    common["placement"] = at([40.0, 0.0, 0.0]);
    let design = document(
        vec![
            cube("A"),
            cube("B"),
            common,
            boolean("Cut", "cut", Some("A"), &["B"]),
        ],
        vec![],
    );
    let tree = arrange(&design, &["Common", "Cut"]).unwrap();
    assert_eq!(order(&tree), ["A", "B", "Common", "Cut"]);

    let steps = &tree.steps[&id("Common")];
    let [copy] = steps.before.as_slice() else {
        panic!("the first use copies A");
    };
    assert_eq!(copy.definition["kind"], "move_body");
    assert_eq!(copy.definition["value"]["copies"], 1);
    assert_eq!(copy.definition["value"]["bodies"], shown_body("Cut"));
    assert_eq!(tree.outputs[&copy.id], [body("Common")]);
    let step = combine(&tree, "Common");
    assert_eq!(step["operands"]["target"], shown_body("Common"));
    assert_eq!(step["keep_tools"], true);
    let [placement] = steps.after.as_slice() else {
        panic!("the result is placed after it is made");
    };
    assert_eq!(placement.definition["value"]["copies"], 0);
    assert_eq!(
        placement.definition["value"]["bodies"],
        shown_body("Common")
    );
    assert_eq!(
        vector(&placement.definition["value"]["translation"]),
        Some([40.0, 0.0, 0.0])
    );
    assert!(placement.definition["value"].get("rotation").is_none());

    // The last use takes the originals.
    assert_eq!(tree.outputs[&id("A")], [body("Cut")]);
    let step = combine(&tree, "Cut");
    assert_eq!(step["operands"]["target"], shown_body("Cut"));
    assert_eq!(step["keep_tools"], false);
    assert!(tree.steps[&id("Cut")].before.is_empty());
}

#[test]
fn a_join_takes_a_tool_that_is_needed_again_in_a_step_of_its_own() {
    let design = document(
        vec![
            cube("A"),
            cube("B"),
            cube("C"),
            boolean("Fuse", "join", None, &["A", "B", "C"]),
            boolean("Late", "cut", Some("D"), &["B"]),
            cube("D"),
        ],
        vec![],
    );
    let tree = arrange(&design, &["Fuse", "Late"]).unwrap();
    let steps = &tree.steps[&id("Fuse")];
    let [part] = steps.before.as_slice() else {
        panic!("the used and the kept tools need two steps");
    };
    assert_eq!(part.definition["value"]["operands"]["tools"], made_by("C"));
    assert_eq!(part.definition["value"]["keep_tools"], false);
    let step = combine(&tree, "Fuse");
    assert_eq!(step["operands"]["tools"], made_by("B"));
    assert_eq!(step["keep_tools"], true);
}

#[test]
fn a_refused_object_stops_only_what_uses_it() {
    let design = document(
        vec![
            solid("Bad", json!({"kind": "wedge", "value": {}})),
            cube("Box"),
            boolean("Chain", "cut", Some("Bad"), &["Box"]),
            boolean("Later", "join", Some("Chain"), &["Other"]),
            cube("Other"),
            cube("X"),
            cube("Y"),
            boolean("Z", "join", Some("X"), &["Y"]),
        ],
        vec![],
    );
    let tree = arrange(&design, &["Later", "Z"]).unwrap();
    assert_eq!(
        order(&tree),
        ["X", "Y", "Z", "Box", "Other", "Bad", "Chain", "Later"]
    );
    assert_eq!(combine(&tree, "Z")["op"], "join");
    // The object itself gives its own reason; its users name it.
    assert!(!tree.refusals.contains_key(&id("Bad")));
    assert!(tree.refusals[&id("Chain")].contains("it uses Bad"));
    assert!(tree.refusals[&id("Later")].contains("it uses Chain"));
    assert!(!tree.steps.contains_key(&id("Chain")));
}

#[test]
fn objects_that_use_each_other_are_refused_without_the_rest() {
    let design = document(
        vec![
            boolean("Loop", "join", Some("Turn"), &["X"]),
            boolean("Turn", "join", Some("Loop"), &["Y"]),
            cube("X"),
            cube("Y"),
            boolean("Z", "join", Some("X"), &["Y"]),
        ],
        vec![],
    );
    let tree = arrange(&design, &["Loop", "Z"]).unwrap();
    assert_eq!(order(&tree), ["X", "Y", "Z", "Loop", "Turn"]);
    assert!(tree.refusals[&id("Loop")].contains("loop"));
    assert!(tree.refusals[&id("Turn")].contains("loop"));
}

#[test]
fn a_hidden_object_nothing_shown_uses_is_left_out() {
    let design = document(
        vec![
            cube("A"),
            cube("B"),
            boolean("Fuse", "join", Some("A"), &["B"]),
            cube("Spare"),
        ],
        vec![],
    );
    let tree = arrange(&design, &["Fuse"]).unwrap();
    assert_eq!(order(&tree), ["A", "B", "Fuse"]);
    assert_eq!(tree.unused, ["Spare"]);
}

#[test]
fn an_extrusion_reads_the_sketch_that_now_stands_before_it() {
    let (mut sketch, entities) = square_sketch(1, 1);
    sketch["owner"] = json!(id("Sketch"));
    let mut extrude = object(
        "Extrude",
        "extrude",
        json!({"profile": {"at": {"kind": "current"}, "picks": {"kind": "named",
                "value": [{"target": {"kind": "sketch", "value": sketch["id"]}}]}},
            "direction": {"kind": "profile_normal"}, "origin": {"kind": "profile_plane"},
            "span": {"kind": "between", "start": {"kind": "at_origin"},
                "end": {"kind": "amount", "value": literal(9.0)}},
            "loops": "one_level",
            "output": {"body": {"kind": "solid"}, "boolean": {"kind": "new_body"}},
            "native_options": {}, "source_settings": {}}),
    );
    extrude["placement"] = at([0.0, 0.0, 5.0]);
    let owner = json!({"id": id("Sketch"), "name": "Sketch",
        "definition": {"operation": {"kind": "sketch", "value": sketch["id"]}}});
    let design = document(vec![extrude, owner], vec![(sketch, entities)]);
    let tree = arrange(&design, &["Extrude"]).unwrap();
    assert_eq!(order(&tree), ["Sketch", "Extrude"]);
    assert!(tree.refusals.is_empty(), "{:?}", tree.refusals);
    let feature = tree.design["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["name"] == "Extrude")
        .unwrap();
    let value = &feature["definition"]["operation"]["value"];
    assert_eq!(value["profile"]["at"]["kind"], "input");
    assert_eq!(value["loops"], "alternate");
    assert!(feature.get("placement").is_none());
    // A sole extrusion makes the shown body, and a move places it.
    assert_eq!(tree.outputs[&id("Extrude")], [body("Extrude")]);
    assert_eq!(tree.steps[&id("Extrude")].after.len(), 1);
}

#[test]
fn a_turned_box_is_built_on_the_model_axes_and_then_moved() {
    let turned = frame(
        [20.0, 0.0, 0.0],
        [0.8, 0.6, 0.0],
        [-0.6, 0.8, 0.0],
        [0.0, 0.0, 1.0],
    );
    let mut tilted = cube("Tilted");
    tilted["definition"]["operation"]["value"]["placement"] = turned;
    let mut square = cube("Square");
    square["definition"]["operation"]["value"]["placement"] = at([5.0, 0.0, 0.0]);
    let design = document(
        vec![
            boolean("Fuse", "join", Some("Square"), &["Tilted"]),
            square,
            tilted,
        ],
        vec![],
    );
    let tree = arrange(&design, &["Fuse"]).unwrap();
    assert!(tree.steps[&id("Square")].after.is_empty());
    let [step] = tree.steps[&id("Tilted")].after.as_slice() else {
        panic!("a turned box is moved once");
    };
    assert_eq!(step.definition["value"]["bodies"], made_by("Tilted"));
    let angle = step.definition["value"]["rotation"]["angle"]
        .as_f64()
        .unwrap();
    assert!((angle - 0.6f64.asin()).abs() < 1e-12);
}

#[test]
fn unclear_booleans_are_refused_with_a_reason() {
    let mut native = boolean("Out", "join", Some("A"), &["B"]);
    native["definition"]["operation"]["value"]["tools"]["picks"]["value"][0]["target"] =
        json!({"kind": "native", "value": {}});
    let mut partial = boolean("Out", "join", Some("A"), &["B"]);
    partial["unstated"] = json!("members");
    let mut scaled = boolean("Out", "join", Some("A"), &["B"]);
    scaled["placement"] = frame([0.0; 3], [2.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    for (out, reason) in [
        (boolean("Out", "intersect", None, &["A", "B", "C"]), "share"),
        (boolean("Out", "cut", None, &["A", "B"]), "not stated"),
        (boolean("Out", "join", Some("A"), &["A"]), "twice"),
        (native, "not stated as the result"),
        (partial, "does not state every object"),
        (scaled, "rigid move"),
    ] {
        let design = document(vec![cube("A"), cube("B"), cube("C"), out], vec![]);
        let tree = arrange(&design, &["Out"]).unwrap();
        let refusal = &tree.refusals[&id("Out")];
        assert!(refusal.contains(reason), "{refusal}");
        assert!(!tree.steps.contains_key(&id("Out")));
    }
}

#[test]
fn a_part_turn_cylinder_is_refused_before_the_history_starts() {
    let cylinder = solid(
        "Slice",
        json!({"kind": "cylinder", "value": {
            "radius": {"kind": "radius", "value": literal(3.0)},
            "height": literal(5.0), "angle": literal(1.0)}}),
    );
    let design = document(
        vec![
            cube("A"),
            boolean("Fuse", "join", Some("A"), &["Slice"]),
            cylinder,
        ],
        vec![],
    );
    let tree = arrange(&design, &["Fuse"]).unwrap();
    assert!(tree.refusals[&id("Slice")].contains("part of a circle"));
    assert!(tree.refusals[&id("Fuse")].contains("it uses Slice"));
}

#[test]
fn a_compound_joins_its_objects_and_needs_no_step_for_only_one() {
    let design = document(
        vec![
            cube("A"),
            cube("B"),
            boolean("One", "compound", None, &["A"]),
            boolean("Two", "compound", None, &["B", "One"]),
        ],
        vec![],
    );
    let tree = arrange(&design, &["Two"]).unwrap();
    assert!(tree.steps[&id("One")].grouped);
    let step = combine(&tree, "Two");
    assert_eq!(step["op"], "join");
    assert_eq!(step["operands"]["tools"], made_by("A"));
}

#[test]
fn other_designs_are_left_alone() {
    // Boxes alone state no tree, an assembly places its parts, and a design with nothing shown
    // has no body to build.
    let boxes = document(vec![cube("A"), cube("B")], vec![]);
    assert!(arrange(&boxes, &["A", "B"]).is_none());
    let fuse = boolean("Fuse", "join", Some("A"), &["B"]);
    let placed = document(
        vec![
            cube("A"),
            cube("B"),
            fuse.clone(),
            object("Link", "place", json!({})),
        ],
        vec![],
    );
    assert!(arrange(&placed, &["Fuse"]).is_none());
    let mut ordered = document(vec![cube("A"), cube("B"), fuse], vec![]);
    assert!(arrange(&ordered, &[]).is_none());
    ordered["containers"][0]["kind"] = json!("ordered");
    assert!(arrange(&ordered, &["Fuse"]).is_none());
}

/// Turns `v` about `axis` by `angle` (Rodrigues' formula).
fn turned(v: [f64; 3], axis: [f64; 3], angle: f64) -> [f64; 3] {
    let (sin, cos) = angle.sin_cos();
    let along: f64 = axis.iter().zip(v).map(|(a, b)| a * b).sum();
    let across = [
        axis[1] * v[2] - axis[2] * v[1],
        axis[2] * v[0] - axis[0] * v[2],
        axis[0] * v[1] - axis[1] * v[0],
    ];
    std::array::from_fn(|n| v[n] * cos + across[n] * sin + axis[n] * along * (1.0 - cos))
}

#[test]
fn a_motion_turns_the_model_axes_onto_the_stated_frame() {
    use std::f64::consts::PI;
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let s = 0.5f64.sqrt();
    for (axis, angle) in [
        ([1.0, 0.0, 0.0], PI),
        ([0.0, 1.0, 0.0], PI),
        ([0.0, 0.0, 1.0], PI),
        ([1.0, 0.0, 0.0], 3.0),
        ([0.0, 1.0, 0.0], -3.0),
        ([0.0, 0.6, 0.8], 2.9),
        ([s, s, 0.0], 0.7),
        ([0.0, 0.0, 1.0], 1e-6),
    ] {
        let [x, y, z] = axes.map(|v| turned(v, axis, angle));
        let motion = motion(&frame([1.0, 2.0, 3.0], x, y, z)).unwrap().unwrap();
        assert_eq!(vector(&motion.translation), Some([1.0, 2.0, 3.0]));
        let rotation = motion.rotation.unwrap();
        let found = vector(&rotation["direction"]).unwrap();
        let by = rotation["angle"].as_f64().unwrap();
        for (from, to) in axes.into_iter().zip([x, y, z]) {
            for (a, b) in turned(from, found, by).into_iter().zip(to) {
                assert!((a - b).abs() < 1e-9, "{axis:?} {angle}");
            }
        }
    }
    assert!(motion(&at([0.0; 3])).unwrap().is_none());
    // A mirrored frame is no rigid move.
    let mirrored = frame([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]);
    assert!(motion(&mirrored).is_err());
}

#[test]
fn a_shown_object_without_a_shape_is_refused_and_not_called_unused() {
    let failed = object("Failed", "fillet", json!({}));
    let design = document(
        vec![
            cube("A"),
            cube("B"),
            boolean("Cut", "cut", Some("A"), &["B"]),
            failed,
            boolean("Lost", "cut", Some("C"), &["D"]),
            cube("C"),
            cube("D"),
            cube("Spare"),
        ],
        vec![],
    );
    let tree = arrange_with_failed(&design, &["Cut"], &["Failed", "Lost"]).unwrap();
    for name in ["Failed", "Lost"] {
        assert!(
            tree.refusals[&id(name)].contains("holds no shape"),
            "{name}"
        );
        assert!(order(&tree).contains(&name));
        assert!(!tree.steps.contains_key(&id(name)));
    }
    // What the failed cut takes stays in the history, and only what nothing shows is left out.
    assert_eq!(tree.unused, ["Spare"]);
}

#[test]
fn a_skewed_primitive_is_refused_with_what_uses_it() {
    let mut skewed = solid(
        "Skew",
        json!({"kind": "cylinder", "value": {
            "radius": {"kind": "radius", "value": literal(5.0)},
            "height": literal(10.0), "angle": literal(std::f64::consts::TAU)}}),
    );
    skewed["unstated"] = json!("members");
    let design = document(
        vec![
            cube("B"),
            boolean("Cut", "cut", Some("Skew"), &["B"]),
            skewed,
        ],
        vec![],
    );
    let tree = arrange(&design, &["Cut"]).unwrap();
    assert!(tree.refusals[&id("Skew")].contains("skewed"));
    assert!(tree.refusals[&id("Cut")].contains("it uses Skew"));
}

#[test]
fn a_compound_is_marked_unless_its_objects_are_shown_to_be_apart() {
    let moved = |name: &str, x: f64| {
        let mut cube = cube(name);
        cube["definition"]["operation"]["value"]["placement"] = at([x, 0.0, 0.0]);
        cube
    };
    // 10 mm boxes: they overlap at 5, touch at 10, and are apart at 11.
    for (x, apart) in [(5.0, false), (10.0, false), (11.0, true)] {
        let design = document(
            vec![
                cube("A"),
                moved("B", x),
                boolean("Both", "compound", None, &["A", "B"]),
            ],
            vec![],
        );
        let tree = arrange(&design, &["Both"]).unwrap();
        assert_eq!(tree.joined.is_empty(), apart, "{x}");
        assert_eq!(tree.unproven.contains(&id("Both")), !apart, "{x}");
    }
    // A fuse of the same boxes is a join in the source too.
    let design = document(
        vec![
            cube("A"),
            moved("B", 5.0),
            boolean("Fuse", "join", None, &["A", "B"]),
        ],
        vec![],
    );
    assert!(arrange(&design, &["Fuse"]).unwrap().joined.is_empty());
    // An object with no stated box proves nothing, and a placed compound is measured where it
    // stands.
    let mut placed = boolean("Pair", "compound", None, &["A", "B"]);
    placed["placement"] = at([40.0, 0.0, 0.0]);
    for (other, apart) in [(cube("C"), true), (moved("C", 45.0), false)] {
        let design = document(
            vec![
                cube("A"),
                moved("B", 20.0),
                placed.clone(),
                other,
                boolean("All", "compound", None, &["C", "Pair"]),
            ],
            vec![],
        );
        let tree = arrange(&design, &["All"]).unwrap();
        assert_eq!(tree.joined.is_empty(), apart, "{:?}", tree.joined);
    }
}

#[test]
fn rows_never_depend_on_an_object_without_a_row() {
    let mut one = boolean("One", "compound", None, &["A"]);
    one["placement"] = at([30.0, 0.0, 0.0]);
    let design = document(
        vec![
            cube("A"),
            cube("B"),
            one,
            boolean("Cut", "cut", Some("One"), &["B"]),
        ],
        vec![],
    );
    let tree = arrange(&design, &["Cut"]).unwrap();
    let (_, uses) = tree.steps[&id("Cut")].operation.as_ref().unwrap();
    assert_eq!(uses, &[id("A"), id("B")]);
    let [placement] = tree.steps[&id("One")].after.as_slice() else {
        panic!("the compound is placed");
    };
    assert_eq!(placement.dependencies, [id("A")]);
}

#[test]
fn a_boolean_of_a_sketch_is_refused_and_ranked_last() {
    let (mut sketch, entities) = square_sketch(1, 1);
    sketch["owner"] = json!(id("Sketch"));
    let owner = json!({"id": id("Sketch"), "name": "Sketch", "native_ref": id("Sketch"),
        "definition": {"operation": {"kind": "sketch", "value": sketch["id"]}}});
    let design = document(
        vec![
            cube("A"),
            boolean("Mix", "compound", None, &["Sketch", "A"]),
            owner,
            cube("X"),
            cube("Y"),
            boolean("Z", "join", Some("X"), &["Y"]),
        ],
        vec![(sketch, entities)],
    );
    let tree = arrange(&design, &["Mix", "Z"]).unwrap();
    assert!(tree.refusals[&id("Mix")].contains("makes no solid"));
    assert!(!tree.steps.contains_key(&id("Mix")));
    assert_eq!(order(&tree), ["X", "Y", "Z", "A", "Sketch", "Mix"]);
}
