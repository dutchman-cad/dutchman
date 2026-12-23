#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::super::tests::{
    blind, design_only, extrude, feature, feature_id, new_body, sketch_id, square_sketch,
};
use super::*;
use crate::report::{Report, Severity};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

const INSTANCE: &str = "test:design:sketch-entity#90";

fn entity(id: &str, sketch: u32, definition: Value) -> Value {
    json!({"id": id, "sketch": sketch_id(sketch), "definition": definition, "roles": [],
        "native_options": {}, "source_settings": {}})
}

fn instance(id: &str, sketch: u32, block: u32, angle: f64, scale: f64) -> Value {
    entity(
        id,
        sketch,
        json!({"kind": "defined", "value": {"form": {"kind": "block_instance", "value": {
            "block": sketch_id(block), "angle": {"kind": "literal", "value": angle},
            "scale": {"kind": "literal", "value": scale}}}}}),
    )
}

fn insertion(id: &str, sketch: u32, of: &str, at: [f64; 2]) -> Value {
    let mut point = entity(
        id,
        sketch,
        json!({"kind": "free", "value": {"kind": "point", "value": {"u": at[0], "v": at[1]}}}),
    );
    point["construction"] = json!(true);
    point["roles"] = json!([{"of": of, "role": {"kind": "insertion"}}]);
    point
}

/// A 10 mm square drawn as block 1, and sketch 2, which only places that block: turned a
/// quarter, twice as large, at (10, 20).
fn document() -> cadmpeg_ir::CadIr {
    let (mut block, square) = square_sketch(1, 1);
    block["plane"] = json!({"kind": "block"});
    let (host, _) = square_sketch(2, 2);
    let placed = vec![
        instance(INSTANCE, 2, 1, FRAC_PI_2, 2.0),
        insertion("test:design:sketch-entity#91", 2, INSTANCE, [10.0, 20.0]),
    ];
    design_only(
        vec![
            feature(
                1,
                "Block1",
                json!({"kind": "sketch", "value": sketch_id(1)}),
            ),
            feature(
                2,
                "Sketch2",
                json!({"kind": "sketch", "value": sketch_id(2)}),
            ),
            feature(3, "Pad", extrude(2, Some(blind(5.0)), new_body())),
        ],
        vec![(block, square), (host, placed)],
        None,
    )
}

fn design() -> Value {
    serde_json::to_value(&document().design).unwrap()
}

fn position(design: &Value, id: &str) -> usize {
    rows(design, "sketch_entities")
        .position(|entity| text(entity, "id") == Some(id))
        .unwrap()
}

/// The block instance's own fields, for a test to change.
fn body(design: &mut Value) -> &mut Value {
    let at = position(design, INSTANCE);
    &mut design["sketch_entities"][at]["definition"]["value"]["form"]["value"]
}

/// The entities of a sketch after the expansion.
fn drawn(design: &Value, sketch: u32) -> Vec<Value> {
    let expanded = expand(design).unwrap().design;
    rows(&expanded, "sketch_entities")
        .filter(|entity| text(entity, "sketch") == Some(sketch_id(sketch).as_str()))
        .cloned()
        .collect()
}

fn refusal(design: &Value) -> String {
    let expanded = expand(design).unwrap();
    assert!(expanded.sketches.is_empty());
    let at = position(&expanded.design, INSTANCE);
    text(&expanded.design["sketch_entities"][at], REFUSAL)
        .unwrap()
        .to_owned()
}

fn close(value: &Value, expected: [f64; 2]) {
    let [u, v] = uv(value).unwrap();
    assert!(
        (u - expected[0]).abs() < 1e-9 && (v - expected[1]).abs() < 1e-9,
        "{value} is not {expected:?}"
    );
}

#[test]
fn a_placed_block_becomes_a_profile_an_extrude_uses() {
    let mut report = Report::default();
    let (rows, written) = super::super::project(&document(), &mut report).unwrap();
    assert_eq!(written.unprojected, 0, "{:?}", report.losses());
    let kinds: Vec<_> = rows["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["definition"]["value"]["kind"].clone())
        .collect();
    assert_eq!(kinds, ["sketch_block_definition", "sketch", "extrude"]);
    let entities = rows["sketch_entities"].as_array().unwrap();
    assert_eq!(entities.len(), 5);
    assert!(entities
        .iter()
        .all(|entity| entity["sketch"] == sketch_id(2)));
    let lines: Vec<_> = entities
        .iter()
        .filter(|entity| entity["geometry"]["kind"] == "line")
        .collect();
    assert_eq!(lines.len(), 4);
    close(&lines[0]["geometry"]["start"], [10.0, 20.0]);
    close(&lines[0]["geometry"]["end"], [10.0, 40.0]);
    let note = report
        .losses()
        .iter()
        .find(|loss| loss.code.as_deref() == Some(CODE_EXPANDED))
        .unwrap();
    assert_eq!(note.severity, Severity::Info);
    assert_eq!(note.subject, "Sketch2");
}

#[test]
fn a_loose_insertion_point_leaves_the_block_outline_as_the_profile() {
    let mut design = design();
    let at = position(&design, "test:design:sketch-entity#91");
    design["sketch_entities"][at]["construction"] = json!(false);
    let mut report = Report::default();
    let (rows, written) = super::super::project_design(&document(), &design, &mut report).unwrap();
    assert_eq!(written.unprojected, 0, "{:?}", report.losses());
    let profiles = rows["sketches"][0]["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].as_array().unwrap().len(), 4);
}

#[test]
fn an_incomplete_block_stops_the_history_with_its_reason() {
    let mut design = design();
    body(&mut design).as_object_mut().unwrap().remove("angle");
    let mut report = Report::default();
    let (rows, written) = super::super::project_design(&document(), &design, &mut report).unwrap();
    assert!(written.unprojected > 0);
    let host = rows["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == feature_id(2))
        .unwrap();
    assert_eq!(host["definition"]["value"]["kind"], "native");
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.detail.contains("its rotation is not stated")));
    assert!(report
        .losses()
        .iter()
        .all(|loss| loss.code.as_deref() != Some(CODE_EXPANDED)));
}

#[test]
fn a_design_without_placed_blocks_is_not_touched() {
    let ir = design_only(
        vec![feature(1, "Pad", extrude(1, Some(blind(5.0)), new_body()))],
        vec![square_sketch(1, 1)],
        None,
    );
    assert!(expand(&serde_json::to_value(&ir.design).unwrap()).is_none());
}

#[test]
fn missing_and_conflicting_placements_are_refused_by_name() {
    type Change = fn(&mut Value);
    let cases: [(Change, &str); 9] = [
        (
            |design| drop(body(design).as_object_mut().unwrap().remove("scale")),
            "its scale is not stated",
        ),
        (
            |design| body(design)["scale"]["value"] = json!(0.0),
            "its scale is zero",
        ),
        (
            |design| body(design)["angle"] = json!({"kind": "parameter", "value": "absent"}),
            "its rotation has no resolved value",
        ),
        (
            |design| body(design)["block"] = json!(sketch_id(2)),
            "its block definition was not found",
        ),
        (
            |design| {
                let at = position(design, "test:design:sketch-entity#91");
                design["sketch_entities"][at]["roles"] = json!([]);
            },
            "its insertion point is not stated",
        ),
        (
            |design| {
                let again = insertion("test:design:sketch-entity#92", 2, INSTANCE, [0.0, 0.0]);
                design["sketch_entities"]
                    .as_array_mut()
                    .unwrap()
                    .push(again);
            },
            "more than one insertion point",
        ),
        (
            |design| body(design)["placement"] = json!([[2.0, 0.0, 10.0], [0.0, -2.0, 20.0]]),
            "mirrored",
        ),
        (
            |design| body(design)["placement"] = json!([[2.0, 0.0, 10.0], [0.0, 2.0, 20.0]]),
            "disagrees",
        ),
        (
            |design| body(design)["placement"] = json!([[0.0, -2.0, 11.0], [2.0, 0.0, 20.0]]),
            "disagrees",
        ),
    ];
    for (change, reason) in cases {
        let mut design = design();
        change(&mut design);
        let refusal = refusal(&design);
        assert!(refusal.contains(reason), "{refusal} is not {reason}");
    }
}

#[test]
fn a_stated_placement_needs_no_other_statement() {
    let mut design = design();
    *body(&mut design) = json!({"block": sketch_id(1),
        "placement": [[0.0, -2.0, 10.0], [2.0, 0.0, 20.0]]});
    let at = position(&design, "test:design:sketch-entity#91");
    design["sketch_entities"].as_array_mut().unwrap().remove(at);
    let lines = drawn(&design, 2);
    assert_eq!(lines.len(), 4);
    close(&curve_of(&lines[0]).unwrap()["value"]["end"], [10.0, 40.0]);
}

#[test]
fn a_shown_entity_keeps_its_id_and_must_be_where_the_block_puts_it() {
    let mut design = design();
    let shown = "test:design:sketch-entity#95";
    design["sketch_entities"]
        .as_array_mut()
        .unwrap()
        .push(entity(
            shown,
            2,
            json!({"kind": "defined", "value": {
            "form": {"kind": "instanced", "value": {
                "instance": INSTANCE, "of": "test:design:sketch-entity#10"}},
            "solved": {"kind": "line", "value": {
                "start": {"u": 10.0, "v": 20.0}, "end": {"u": 10.0, "v": 40.0}}}}}),
        ));
    let entities = drawn(&design, 2);
    // Four lines and the insertion point: the shown line isn't drawn twice.
    assert_eq!(entities.len(), 5);
    assert_eq!(
        entities
            .iter()
            .filter(|entity| text(entity, "id") == Some(shown))
            .count(),
        1
    );

    let at = position(&design, shown);
    let mut moved = design.clone();
    moved["sketch_entities"][at]["definition"]["value"]["solved"]["value"]["end"]["v"] =
        json!(41.0);
    assert!(refusal(&moved).contains("is not where"));
    let mut foreign = design.clone();
    foreign["sketch_entities"][at]["definition"]["value"]["form"]["value"]["of"] =
        json!("test:design:sketch-entity#absent");
    assert!(refusal(&foreign).contains("does not have"));
    let mut twice = design["sketch_entities"][at].clone();
    twice["id"] = json!("test:design:sketch-entity#96");
    design["sketch_entities"]
        .as_array_mut()
        .unwrap()
        .push(twice);
    assert!(refusal(&design).contains("twice"));
}

#[test]
fn construction_lines_stay_construction() {
    let mut design = design();
    let at = position(&design, "test:design:sketch-entity#10");
    design["sketch_entities"][at]["construction"] = json!(true);
    let flags = |design: &Value| {
        drawn(design, 2)
            .iter()
            .filter(|entity| entity["construction"] == true)
            .count()
    };
    // The insertion point is construction already.
    assert_eq!(flags(&design), 2);
    let at = position(&design, INSTANCE);
    design["sketch_entities"][at]["construction"] = json!(true);
    assert_eq!(flags(&design), 5);
}

/// Block 3 places block 1 at (1, 0), and the host places block 3 instead.
fn nested() -> Value {
    let mut design = design();
    let inner = "test:design:sketch-entity#80";
    let mut block = design["sketches"][0].clone();
    block["id"] = json!(sketch_id(3));
    block["plane"] = json!({"kind": "block"});
    design["sketches"].as_array_mut().unwrap().push(block);
    design["sketch_entities"].as_array_mut().unwrap().extend([
        instance(inner, 3, 1, 0.0, 1.0),
        insertion("test:design:sketch-entity#81", 3, inner, [1.0, 0.0]),
    ]);
    body(&mut design)["block"] = json!(sketch_id(3));
    design
}

#[test]
fn a_block_inside_a_block_is_placed_through_both() {
    let entities = drawn(&nested(), 2);
    let line = entities
        .iter()
        .find(|entity| curve_of(entity).and_then(kind) == Some("line"))
        .unwrap();
    close(&curve_of(line).unwrap()["value"]["start"], [10.0, 22.0]);
    close(&curve_of(line).unwrap()["value"]["end"], [10.0, 42.0]);
    let ids: BTreeSet<_> = entities.iter().map(|entity| text(entity, "id")).collect();
    assert_eq!(ids.len(), entities.len());
}

#[test]
fn a_block_that_places_itself_is_refused() {
    let mut design = nested();
    let at = position(&design, "test:design:sketch-entity#80");
    design["sketch_entities"][at]["definition"]["value"]["form"]["value"]["block"] =
        json!(sketch_id(3));
    assert!(refusal(&design).contains("nested more than"));
}

#[test]
fn block_constraints_follow_their_own_placement() {
    let mut design = design();
    let line =
        |n: u32| json!({"kind": "entity", "value": format!("test:design:sketch-entity#1{n}")});
    design["sketch_constraints"] = json!([
        {"id": "test:design:sketch-constraint#1", "sketch": sketch_id(1), "native_options": {},
            "source_settings": {}, "relation": {"kind": "perpendicular",
                "value": {"a": line(0), "b": line(1)}}},
        {"id": "test:design:sketch-constraint#2", "sketch": sketch_id(1), "native_options": {},
            "source_settings": {}, "relation": {"kind": "horizontal", "value": {"a": line(0)}}}
    ]);
    let expanded = expand(&design).unwrap().design;
    let placed: Vec<_> = rows(&expanded, "sketch_constraints")
        .filter(|row| text(row, "sketch") == Some(sketch_id(2).as_str()))
        .collect();
    assert_eq!(placed.len(), 2);
    let lines: Vec<_> = drawn(&design, 2)
        .iter()
        .filter(|entity| curve_of(entity).and_then(kind) == Some("line"))
        .map(|entity| entity["id"].clone())
        .collect();
    assert_eq!(placed[0]["relation"]["value"]["a"]["value"], lines[0]);
    assert_eq!(placed[0]["relation"]["value"]["b"]["value"], lines[1]);
    // The block is turned a quarter, so its horizontal line is vertical in the sketch.
    assert_eq!(placed[1]["relation"]["kind"], "vertical");
    assert_ne!(placed[0]["id"], "test:design:sketch-constraint#1");
}

#[test]
fn a_constraint_on_the_placed_block_itself_is_left_out() {
    let mut design = design();
    let relation = |of: &str| {
        json!({"id": format!("{of}-fixed"), "sketch": sketch_id(2), "native_options": {},
            "source_settings": {}, "relation": {"kind": "fixed",
                "value": {"of": {"kind": "entity", "value": of}}}})
    };
    design["sketch_constraints"] =
        json!([relation(INSTANCE), relation("test:design:sketch-entity#91")]);
    let expanded = expand(&design).unwrap().design;
    assert_eq!(
        expanded["sketch_constraints"][0]["relation"]["kind"],
        "native"
    );
    // The insertion point is still there, so its constraint is too.
    assert_eq!(
        expanded["sketch_constraints"][1],
        design["sketch_constraints"][1]
    );
}

#[test]
fn constraints_the_placement_changes_are_left_out() {
    let at = |angle: f64, scale: f64| {
        Placement::new([scale * angle.cos(), scale * angle.sin()], [1.0, 2.0]).unwrap()
    };
    let a = json!({"kind": "entity", "value": "a"});
    let b = json!({"kind": "entity", "value": "b"});
    let value = json!({"kind": "parameter", "value": "p"});
    let horizontal = json!({"kind": "horizontal", "value": {"a": a}});
    let radius =
        json!({"kind": "radial", "value": {"of": "a", "measure": "radius", "value": value}});
    let distance = |along: Value| {
        json!({"kind": "distance",
        "value": {"a": a, "b": b, "along": along, "value": value}})
    };
    let across = distance(json!({"kind": "horizontal"}));
    let straight = distance(json!({"kind": "aligned"}));
    let origin = json!({"kind": "coincident",
        "value": {"a": a, "b": {"kind": "frame", "value": "origin"}}});
    let fixed = json!({"kind": "fixed", "value": {"of": a}});
    for (placement, relation, kept) in [
        (at(0.0, 1.0), &horizontal, true),
        (at(PI, 1.0), &horizontal, true),
        (at(FRAC_PI_4, 1.0), &horizontal, false),
        (at(FRAC_PI_4, 1.0), &radius, true),
        (at(0.0, 2.0), &radius, false),
        (at(FRAC_PI_4, 1.0), &straight, true),
        (at(0.0, 2.0), &straight, false),
        (at(0.0, 1.0), &across, true),
        (at(PI, 1.0), &across, false),
        (at(0.0, 1.0), &origin, false),
        (at(0.0, 1.0), &fixed, false),
    ] {
        let placed = placement.relation(relation);
        if kept {
            assert_eq!(&placed, relation, "{placement:?}");
        } else {
            assert_eq!(placed["kind"], "native", "{placement:?} {relation}");
        }
    }
}

#[test]
fn every_curve_kind_moves_with_its_block() {
    let at = Placement::new([0.0, 2.0], [10.0, 20.0]).unwrap();
    let c = json!({"u": 1.0, "v": 0.0});
    let arc = at
        .curve(&json!({"kind": "arc", "value": {"center": c, "radius": 3.0,
            "start": 0.25, "end": -0.25}}))
        .unwrap();
    close(&arc["value"]["center"], [10.0, 22.0]);
    assert_eq!(arc["value"]["radius"], 6.0);
    let travel = arc["value"]["end"].as_f64().unwrap() - arc["value"]["start"].as_f64().unwrap();
    assert!((travel + 0.5).abs() < 1e-12);

    let ellipse = at
        .curve(
            &json!({"kind": "ellipse", "value": {"center": c, "major": [1.0, 0.0],
            "radii": [3.0, 2.0], "range": [0.0, 1.0]}}),
        )
        .unwrap();
    assert_eq!(ellipse["value"]["major"], json!([0.0, 1.0]));
    assert_eq!(ellipse["value"]["radii"], json!([6.0, 4.0]));
    assert_eq!(ellipse["value"]["range"], json!([0.0, 1.0]));

    let parabola = at
        .curve(
            &json!({"kind": "parabola", "value": {"vertex": c, "axis": [1.0, 0.0],
            "focal": 1.5, "range": [-1.0, 2.0]}}),
        )
        .unwrap();
    assert_eq!(parabola["value"]["focal"], 3.0);
    // The range is a distance from the axis, so it grows with the curve.
    assert_eq!(parabola["value"]["range"], json!([-2.0, 4.0]));

    let spline = at
        .curve(
            &json!({"kind": "nurbs", "value": {"degree": 1, "knots": [0.0, 0.0, 1.0, 1.0],
            "poles": {"kind": "rational", "points": [{"point": c, "weight": 0.5},
                {"point": c, "weight": 1.0}]}, "periodic": false}}),
        )
        .unwrap();
    close(
        &spline["value"]["poles"]["points"][0]["point"],
        [10.0, 22.0],
    );
    assert_eq!(spline["value"]["poles"]["points"][0]["weight"], 0.5);

    assert!(at
        .curve(&json!({"kind": "spatial", "value": {}}))
        .unwrap_err()
        .contains("spatial"));
}

#[test]
fn arc_angles_a_whole_turn_apart_agree() {
    let arc = |start: f64| {
        json!({"kind": "arc", "value": {"center": {"u": 0.0, "v": 0.0}, "radius": 1.0,
        "start": start, "end": start + 1.0}})
    };
    assert!(same_curve(&arc(0.5), &arc(0.5 + 2.0 * PI)));
    assert!(!same_curve(&arc(0.5), &arc(0.6)));
}
