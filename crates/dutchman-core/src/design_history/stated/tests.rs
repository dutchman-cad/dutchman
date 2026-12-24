//! Tests of the kind and values kept for a feature with one unread pick, on synthetic designs.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::{json, Value};

use super::super::tests::{
    blind, design_only, design_with_parameters, extrude, feature, feature_id, length_parameter,
    native, new_body, revolve, sketch_id, square_sketch,
};
use super::*;
use crate::design_history::Projected;
use crate::Report;

fn lit(value: f64) -> Value {
    json!({"kind": "literal", "value": value})
}

fn unread() -> Value {
    json!({"at": {"kind": "input"}, "picks": {"kind": "unread"}})
}

fn pick(kind: &str, id: &str) -> Value {
    json!({"at": {"kind": "input"},
        "picks": {"kind": "named", "value": [{"target": {"kind": kind, "value": id}}]}})
}

fn placed(resolved: Value) -> Value {
    json!({"inputs": [], "after": [], "resolved_in": {}, "resolved": resolved})
}

fn xyz(v: [f64; 3]) -> Value {
    json!({"x": v[0], "y": v[1], "z": v[2]})
}

fn operation(kind: &str, mut value: Value) -> Value {
    value["native_options"] = json!({});
    value["source_settings"] = json!({});
    json!({"kind": kind, "value": value})
}

fn controls() -> Value {
    json!({"corners": [], "limits": [], "transitions": []})
}

fn solid(boolean: Value) -> Value {
    json!({"body": {"kind": "solid"}, "boolean": boolean})
}

fn pattern(layout: Value) -> Value {
    operation(
        "pattern",
        json!({"seeds": {"kind": "features", "features": unread()}, "layout": layout,
            "instances": {"kind": "implicit", "value": []}}),
    )
}

/// A kind of step, the step, and the values it states.
type Step = (&'static str, Value, Vec<(&'static str, Value)>);

/// One step of each kind with exactly one unread pick, and values it states besides.
fn steps() -> Vec<Step> {
    let mut pad = extrude(1, Some(blind(7.0)), new_body());
    pad["value"]["profile"] = unread();
    let joined = extrude(
        1,
        Some(blind(7.0)),
        json!({"kind": "apply", "op": {"kind": "cut"},
            "targets": {"kind": "selected", "at": {"kind": "input"}, "picks": {"kind": "unread"}}}),
    );
    let mut turn = revolve(1, blind(1.5));
    turn["value"]["profile"] = unread();
    vec![
        (
            "extrude",
            pad,
            vec![
                ("profile", json!("unread")),
                ("span.end.amount", json!(7.0)),
                ("output.boolean", json!("new_body")),
            ],
        ),
        (
            "extrude",
            joined,
            vec![
                ("profile", json!([sketch_id(1)])),
                ("span.end.amount", json!(7.0)),
                ("output.boolean.op", json!("cut")),
                ("output.boolean.targets", json!("unread")),
            ],
        ),
        (
            "revolve",
            turn,
            vec![
                ("profile", json!("unread")),
                ("span.end.amount", json!(1.5)),
                ("axis.resolved.direction", json!([0.0, 1.0, 0.0])),
            ],
        ),
        (
            "fillet",
            operation(
                "fillet",
                json!({"sets": [{"kind": "edges", "edges": unread(),
                    "section": {"size": {"kind": "radius", "value": lit(2.0)}},
                    "hold": [null, null]}], "controls": controls()}),
            ),
            vec![
                ("sets.0.edges", json!("unread")),
                ("sets.0.section.size.radius", json!(2.0)),
            ],
        ),
        (
            "chamfer",
            operation(
                "chamfer",
                json!({"sets": [{"edges": unread(),
                    "size": {"kind": "distances", "value": {"first": lit(0.5), "second": lit(1.5)}}}],
                    "controls": controls()}),
            ),
            vec![
                ("sets.0.edges", json!("unread")),
                ("sets.0.size.distances.first", json!(0.5)),
                ("sets.0.size.distances.second", json!(1.5)),
            ],
        ),
        (
            "hole",
            operation(
                "hole",
                json!({"positions": {"kind": "points", "value": {"points": unread(),
                        "centers": ["points"]}},
                    "direction": placed(xyz([0.0, 0.0, -1.0])),
                    "shape": {"kind": "bore", "diameter": lit(4.0)},
                    "extent": {"kind": "through_all"}, "series": []}),
            ),
            vec![
                ("positions.points.points", json!("unread")),
                ("shape.diameter", json!(4.0)),
                ("extent", json!("through_all")),
            ],
        ),
        (
            "shell",
            operation(
                "shell",
                json!({"removed": unread(), "thickness": {"kind": "one_side",
                    "value": {"value": lit(1.25), "side": {"kind": "inside"}}}, "faces": []}),
            ),
            vec![
                ("removed", json!("unread")),
                ("thickness.one_side.value", json!(1.25)),
                ("thickness.one_side.side", json!("inside")),
            ],
        ),
        (
            "draft",
            operation(
                "draft",
                json!({"sets": [{"faces": unread(), "angle": {"kind": "one", "value": lit(0.1)}}],
                    "pull": placed(xyz([0.0, 0.0, 1.0])),
                    "neutral": placed(json!({"origin": xyz([0.0; 3]), "normal": xyz([0.0, 0.0, 1.0]),
                        "x_axis": xyz([1.0, 0.0, 0.0])}))}),
            ),
            vec![
                ("sets.0.faces", json!("unread")),
                ("sets.0.angle.one", json!(0.1)),
                ("pull.resolved", json!([0.0, 0.0, 1.0])),
            ],
        ),
        (
            "pattern",
            pattern(json!({"kind": "linear", "value": {"first": {
                "direction": placed(xyz([1.0, 0.0, 0.0])),
                "run": {"spacing": {"kind": "pitch", "value": {
                    "count": {"kind": "literal", "value": 3}, "pitch": lit(12.0)}},
                    "increments": []}}}})),
            vec![
                ("seeds.features", json!("unread")),
                ("layout.linear.first.run.spacing.pitch.count", json!(3)),
                ("layout.linear.first.run.spacing.pitch.pitch", json!(12.0)),
            ],
        ),
        (
            "pattern",
            pattern(json!({"kind": "mirror", "value": {"plane": placed(json!({
                "origin": xyz([5.0, 0.0, 0.0]), "normal": xyz([1.0, 0.0, 0.0]),
                    "x_axis": xyz([0.0, 1.0, 0.0])}))}})),
            vec![
                ("seeds.features", json!("unread")),
                (
                    "layout.mirror.plane.resolved.origin",
                    json!([5.0, 0.0, 0.0]),
                ),
            ],
        ),
        (
            "combine",
            operation(
                "combine",
                json!({"target": unread(), "tools": pick("feature_result", &feature_id(1)),
                    "op": {"kind": "cut"}, "tools_after": "consumed"}),
            ),
            vec![
                ("target", json!("unread")),
                ("tools", json!([feature_id(1)])),
                ("op", json!("cut")),
                ("tools_after", json!("consumed")),
            ],
        ),
        (
            "sweep",
            operation(
                "sweep",
                json!({"section": {"kind": "profile", "at": {"kind": "input"},
                        "picks": pick("sketch", &sketch_id(1))["picks"]},
                    "path": unread(), "controls": {}, "guides": [], "limits": {},
                    "output": solid(new_body())}),
            ),
            vec![
                ("section", json!([sketch_id(1)])),
                ("path", json!("unread")),
                ("output.boolean", json!("new_body")),
            ],
        ),
        (
            "loft",
            operation(
                "loft",
                json!({"sections": [
                        {"form": {"kind": "profile", "at": {"kind": "input"},
                            "picks": pick("sketch", &sketch_id(1))["picks"]}},
                        {"form": {"kind": "profile", "at": {"kind": "input"},
                            "picks": {"kind": "unread"}}}],
                    "cross": [], "guides": [], "shape": {}, "output": solid(new_body())}),
            ),
            vec![
                ("sections.0.form", json!([sketch_id(1)])),
                ("sections.1.form", json!("unread")),
                ("output.body", json!("solid")),
            ],
        ),
    ]
}

/// The rows in timeline order, and what the projection wrote.
fn project(features: Vec<Value>) -> (Vec<Value>, Projected) {
    let ir = design_only(features, vec![square_sketch(1, 1)], None);
    let (rows, written) = crate::design_history::project(&ir, &mut Report::default()).unwrap();
    (rows["features"].as_array().unwrap().clone(), written)
}

fn block() -> Value {
    feature(1, "Block", extrude(1, Some(blind(5.0)), new_body()))
}

#[test]
fn one_unread_pick_keeps_the_kind_the_values_and_the_reason() {
    let (before, whole) = project(vec![block()]);
    assert!(whole.stated.is_empty());
    let mut missing = Vec::new();
    for (kind, step, values) in steps() {
        let (rows, written) = project(vec![block(), feature(2, "Step", step)]);
        // The steps before it are the same rows as without it.
        assert_eq!(rows[..before.len()], before, "{kind}");
        assert_eq!(rows.len(), before.len() + 1, "{kind}");
        let row = rows.last().unwrap();
        assert_eq!(row["name"], "Step");
        assert_eq!(written.stated.len(), 1, "{kind}: {row}");
        let stated = &written.stated[&feature_id(2)];
        assert_eq!(stated.kind, kind);
        assert!(!stated.truncated);
        for (place, value) in values {
            if stated.values.get(place) != Some(&value) {
                missing.push(format!("{kind} {place}: {:?}", stated.values));
            }
        }
        // Either the row stays native with the reason, or it is the typed row, which says
        // itself what is missing.
        let operation = &row["definition"]["value"];
        match &stated.reason {
            Some(reason) => {
                assert_eq!(operation["kind"], "native", "{kind}");
                assert_eq!(operation["value"]["kind"], kind);
                assert_eq!(operation["value"]["projection_reason"], json!(reason));
                assert_eq!(operation["value"]["parameters"], json!({}));
                assert!(!row.to_string().contains("sketch#1"), "{kind}: {row}");
            }
            None => assert_eq!(operation["kind"], kind),
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

#[test]
fn a_feature_read_whole_or_of_no_stated_kind_keeps_nothing() {
    let (_, written) = project(vec![block(), feature(2, "Opaque", native("test:Mystery"))]);
    assert_eq!(written.unprojected, 1);
    assert!(written.stated.is_empty());
}

#[test]
fn a_bound_radius_is_kept_as_its_resolved_value_and_names_no_parameter() {
    let radius = "test:design:parameter#1";
    let dimension = json!({"kind": "parameter", "value": radius});
    let shell = operation(
        "shell",
        json!({"removed": unread(), "thickness": {"kind": "one_side",
            "value": {"value": dimension, "side": {"kind": "inside"}}}, "faces": []}),
    );
    let ir = design_with_parameters(
        vec![
            feature(1, "Shell", shell),
            feature(2, "Block", extrude(2, Some(blind(5.0)), new_body())),
        ],
        vec![square_sketch(2, 2)],
        None,
        vec![length_parameter(1, "wall", Some(3.0))],
    );
    let (rows, written) = crate::design_history::project(&ir, &mut Report::default()).unwrap();
    let stated = &written.stated[&feature_id(1)];
    assert_eq!(stated.values["thickness.one_side.value"], 3.0);
    // The parameter is not credited to the refused feature or to the next one.
    assert!(!rows["features"].to_string().contains("bound_parameter"));
}

#[test]
fn a_very_long_operation_is_kept_in_part_and_says_so() {
    let design = json!({});
    let binder = Binder::new(&design);
    let sets: Vec<Value> = (0..1000).map(|n| lit(f64::from(n))).collect();
    let long = json!({"kind": "fillet", "value": {"sets": sets}});
    let mut stated = StatedFeature::of(&long, Some("stop")).unwrap();
    stated.read(&long, &binder);
    assert_eq!(stated.values.len(), MAX_VALUES);
    assert!(stated.truncated);
    let mut deep = json!(1.0);
    for _ in 0..200 {
        deep = json!({"in": deep});
    }
    let deep = json!({"kind": "fillet", "value": deep});
    let mut stated = StatedFeature::of(&deep, None).unwrap();
    stated.read(&deep, &binder);
    assert!(stated.values.is_empty() && stated.truncated);
    assert!(!leaves_unread(&deep));
    let picks: Vec<Value> = (0..100)
        .map(|n| json!({"target": {"kind": "edge", "value": format!("e{n}")}}))
        .collect();
    let many = json!({"kind": "fillet", "value": {"edges": {"at": {"kind": "input"},
        "picks": {"kind": "named", "value": picks}}}});
    let mut stated = StatedFeature::of(&many, None).unwrap();
    stated.read(&many, &binder);
    assert_eq!(stated.values["edges"].as_array().unwrap().len(), MAX_PICKS);
    assert!(stated.truncated);
}

#[test]
fn an_unresolved_native_pick_or_rule_is_unread() {
    let at = json!({"kind": "input"});
    let native = json!({"at": at, "picks": {"kind": "named", "value": [
        {"target": {"kind": "edge", "value": "e1"}}, {"target": {"kind": "native", "value": {}}}]}});
    let rule = json!({"at": at, "picks": {"kind": "rule", "value": {"terms": [], "excluded": []}}});
    let region = json!({"at": at, "picks": {"kind": "named", "value": [
        {"target": {"kind": "sketch_loop_region", "value": {"sketch": "s1", "outer": 0, "holes": []}}},
        {"target": {"kind": "entity", "value": {"kind": "generated", "value": {
            "kind": "face", "feature": "f1", "index": 0}}}}]}});
    let resolved = json!({"at": at, "picks": {"kind": "rule", "value": {"terms": [],
        "excluded": [], "resolved": [{"target": {"kind": "edge", "value": "e1"}}]}}});
    for (selection, kept, open) in [
        (native, json!(["e1", "unread"]), true),
        (rule, json!("unread"), true),
        (resolved, json!(["e1"]), false),
        (region, json!(["s1", "f1"]), false),
    ] {
        let operation = json!({"kind": "fillet", "value": {"edges": selection}});
        assert_eq!(leaves_unread(payload(&operation)), open);
        let mut stated = StatedFeature::of(&operation, None).unwrap();
        let design = json!({});
        stated.read(&operation, &Binder::new(&design));
        assert_eq!(stated.values["edges"], kept);
    }
}
