//! Booleans over the results of earlier steps, on synthetic designs built in code.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::super::super::sketch::Sketches;
use super::super::super::tests::{
    blind, extrude, feature, feature_id as id, new_body, square_sketch,
};
use super::super::super::{Header, Plan, Rows};
use super::{collect, named, write, Steps, CODE_APART};
use crate::Report;

fn solid(n: u32, name: &str) -> Value {
    feature(
        n,
        name,
        json!({"kind": "primitive", "value": {"shape": {"kind": "box"},
            "output": {"body": {"kind": "solid"}, "boolean": new_body()},
            "native_options": {}, "source_settings": {}}}),
    )
}

/// Picks that name only the steps.
fn by_step(steps: &[u32]) -> Value {
    let picks: Vec<Value> = steps
        .iter()
        .map(|n| json!({"target": {"kind": "feature_result", "value": id(*n)}}))
        .collect();
    json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}})
}

fn boolean(n: u32, name: &str, op: &str, target: &[u32], tools: &[u32]) -> Value {
    feature(
        n,
        name,
        json!({"kind": "combine", "value": {"target": by_step(target), "tools": by_step(tools),
            "op": {"kind": op}, "tools_after": "consumed",
            "native_options": {}, "source_settings": {}}}),
    )
}

fn design(features: &[Value]) -> Value {
    let members: Vec<Value> = features
        .iter()
        .map(|feature| json!({"kind": "feature", "value": feature["id"]}))
        .collect();
    json!({"features": features,
        "scopes": [{"definition": "part", "roots": ["root"]}],
        "containers": [{"kind": "ordered", "value": {"id": "root", "kind": "timeline",
            "members": members, "folders": [], "rollback": {"kind": "end"}}}]})
}

fn follow_design(design: &Value, shown: &[(u32, &[&str])]) -> Steps {
    let plan = Plan::new(design).unwrap();
    collect(&plan, &Sketches::new(design), &shown_map(shown))
}

fn shown_map(shown: &[(u32, &[&str])]) -> BTreeMap<String, Vec<String>> {
    shown
        .iter()
        .map(|(n, bodies)| (id(*n), bodies.iter().map(|b| (*b).to_owned()).collect()))
        .collect()
}

fn follow(features: &[Value], shown: &[(u32, &[&str])]) -> Steps {
    follow_design(&design(features), shown)
}

/// The rows of one Boolean, each as its id and operation.
fn rows(steps: &Steps, n: u32) -> Vec<(String, Value)> {
    let combine = match &steps.combines[&id(n)] {
        Ok(combine) => combine,
        Err(reason) => panic!("{reason}"),
    };
    let extra = |row: &super::Extra| (row.id.clone(), row.operation.clone());
    combine
        .before
        .iter()
        .map(extra)
        .chain([(id(n), combine.operation.clone())])
        .chain(combine.after.iter().map(extra))
        .collect()
}

fn reason(steps: &Steps, n: u32) -> &str {
    match &steps.combines[&id(n)] {
        Ok(combine) => panic!("{combine:?}"),
        Err(reason) => reason,
    }
}

/// The body a step made that the source states no identity for.
fn own(n: u32) -> (String, String) {
    (id(n), format!("{}/body", id(n)))
}

fn selection(bodies: &[(String, String)]) -> Value {
    let bodies: Vec<Value> = bodies
        .iter()
        .map(|(feature, local)| json!({"feature": feature, "local_id": local}))
        .collect();
    json!({"kind": "generated", "value": {"bodies": bodies}})
}

fn combined(op: &str, keep: bool, base: (String, String), tools: &[(String, String)]) -> Value {
    json!({"kind": "combine", "value": {"op": op, "keep_tools": keep, "operands": {
        "target": selection(&[base]), "tools": selection(tools)}}})
}

#[test]
fn two_fused_cylinders_are_cut_from_a_box() {
    let steps = follow(
        &[
            solid(1, "Plate"),
            solid(2, "BoreA"),
            solid(3, "BoreB"),
            boolean(4, "Bores", "join", &[2], &[3]),
            boolean(5, "Cut", "cut", &[1], &[4]),
        ],
        &[(5, &["final"])],
    );
    assert_eq!(
        rows(&steps, 4),
        [(id(4), combined("join", false, own(2), &[own(3)]))]
    );
    // The fusion's result is its base, changed in place.
    assert_eq!(
        rows(&steps, 5),
        [(id(5), combined("cut", false, own(1), &[own(2)]))]
    );
    // Each body the source does not store gets a result row to be found by.
    let made: Vec<&str> = steps
        .results
        .iter()
        .map(|row| row["output_of"].as_str().unwrap())
        .collect();
    assert_eq!(made, [id(1), id(2), id(3)]);
}

#[test]
fn freecad_current_and_pinned_operands_follow_their_named_results() {
    for pinned in [false, true] {
        let mut cut = boolean(3, "Cut", "cut", &[1], &[2]);
        for (selection, producer) in [("target", 1), ("tools", 2)] {
            let selection = &mut cut["definition"]["operation"]["value"][selection];
            selection["native"] = json!(["source property provenance"]);
            selection["at"] = if pinned {
                json!({"kind": "pinned", "value": {"kind": "after",
                    "value": {"kind": "feature", "value": id(producer)}}})
            } else {
                json!({"kind": "current"})
            };
        }
        let steps = follow(&[solid(1, "Block"), solid(2, "Tool"), cut.clone()], &[]);
        assert_eq!(
            rows(&steps, 3),
            [(id(3), combined("cut", false, own(1), &[own(2)]))]
        );
        if pinned {
            // A pin to some other step is not a witness of this result.
            let at = &mut cut["definition"]["operation"]["value"]["target"]["at"];
            at["value"]["value"]["value"] = json!(id(2));
            let steps = follow(&[solid(1, "Block"), solid(2, "Tool"), cut], &[]);
            assert!(steps.combines.is_empty());
        }
    }
}

#[test]
fn a_fusion_or_a_common_takes_all_its_operands() {
    for op in ["join", "intersect"] {
        for (target, tools) in [
            (&[1_u32][..], &[2_u32, 3][..]),
            (&[1, 2, 3][..], &[][..]),
            (&[][..], &[1, 2, 3][..]),
        ] {
            let steps = follow(
                &[
                    solid(1, "A"),
                    solid(2, "B"),
                    solid(3, "C"),
                    boolean(4, "All", op, target, tools),
                ],
                &[],
            );
            let expected = if op == "intersect" {
                vec![
                    (
                        format!("{}/intersection/0", id(4)),
                        combined(op, false, own(1), &[own(2)]),
                    ),
                    (id(4), combined(op, false, own(1), &[own(3)])),
                ]
            } else {
                vec![(id(4), combined(op, false, own(1), &[own(2), own(3)]))]
            };
            assert_eq!(rows(&steps, 4), expected);
        }
    }
}

#[test]
fn a_cut_of_a_cut_follows_the_base_at_any_depth() {
    let steps = follow(
        &[
            solid(1, "Block"),
            solid(2, "First"),
            solid(3, "Second"),
            boolean(4, "Cut", "cut", &[1], &[2]),
            boolean(5, "Cut001", "cut", &[4], &[3]),
            solid(6, "Outer"),
            boolean(7, "Cut002", "cut", &[6], &[5]),
        ],
        &[],
    );
    assert_eq!(
        rows(&steps, 5),
        [(id(5), combined("cut", false, own(1), &[own(3)]))]
    );
    assert_eq!(
        rows(&steps, 7),
        [(id(7), combined("cut", false, own(6), &[own(1)]))]
    );
}

#[test]
fn a_tool_used_twice_is_kept_until_its_last_use() {
    let steps = follow(
        &[
            solid(1, "Left"),
            solid(2, "Right"),
            solid(3, "Tool"),
            boolean(4, "Cut", "cut", &[1], &[3]),
            boolean(5, "Cut001", "cut", &[2], &[3]),
        ],
        &[],
    );
    assert_eq!(
        rows(&steps, 4),
        [(id(4), combined("cut", true, own(1), &[own(3)]))]
    );
    assert_eq!(
        rows(&steps, 5),
        [(id(5), combined("cut", false, own(2), &[own(3)]))]
    );
}

#[test]
fn a_base_used_twice_is_copied_first() {
    let steps = follow(
        &[
            solid(1, "Block"),
            solid(2, "A"),
            solid(3, "B"),
            boolean(4, "Cut", "cut", &[1], &[2]),
            boolean(5, "Cut001", "cut", &[1], &[3]),
            boolean(6, "Both", "join", &[4], &[5]),
        ],
        &[],
    );
    let copy = format!("{}/copy", id(4));
    let copied = (copy.clone(), format!("{copy}/body"));
    let written = rows(&steps, 4);
    assert_eq!(written.len(), 2);
    assert_eq!(written[0].0, copy);
    assert_eq!(
        written[0].1,
        json!({"kind": "move_body", "value": {"bodies": selection(&[own(1)]), "copies": 1,
            "translation": {"x": 0.0, "y": 0.0, "z": 0.0}}})
    );
    assert_eq!(
        written[1],
        (id(4), combined("cut", false, copied.clone(), &[own(2)]))
    );
    assert_eq!(
        rows(&steps, 5),
        [(id(5), combined("cut", false, own(1), &[own(3)]))]
    );
    assert_eq!(
        rows(&steps, 6),
        [(id(6), combined("join", false, copied, &[own(1)]))]
    );
}

#[test]
fn shown_operands_outlive_the_boolean() {
    // The base and one tool are shown beside the result; the other tool is not.
    let steps = follow(
        &[
            solid(1, "Block"),
            solid(2, "Hidden"),
            solid(3, "Shown"),
            boolean(4, "Cut", "cut", &[1], &[2, 3]),
        ],
        &[(1, &["block"]), (3, &["tool"]), (4, &["result"])],
    );
    let copy = format!("{}/copy", id(4));
    let copied = (copy.clone(), "result".to_owned());
    let written = rows(&steps, 4);
    assert_eq!(
        written.iter().map(|row| row.0.clone()).collect::<Vec<_>>(),
        [copy, format!("{}/tools", id(4)), id(4)]
    );
    // What nothing else needs goes first and is used up; what is shown stays.
    assert_eq!(
        written[1].1,
        combined("cut", false, copied.clone(), &[own(2)])
    );
    assert_eq!(
        written[2].1,
        combined("cut", true, copied, &[(id(3), "tool".to_owned())])
    );
}

#[test]
fn a_fusion_changes_an_operand_nothing_else_needs() {
    let steps = follow(
        &[
            solid(1, "Shown"),
            solid(2, "Hidden"),
            boolean(3, "Fusion", "join", &[1], &[2]),
        ],
        &[(1, &["shown"]), (3, &["result"])],
    );
    assert_eq!(
        rows(&steps, 3),
        [(
            id(3),
            combined("join", true, own(2), &[(id(1), "shown".to_owned())])
        )]
    );
}

fn placed(mut feature: Value, frame: Value) -> Value {
    feature["placement"] = json!({"inputs": [], "after": [], "resolved_in": {}, "resolved": frame});
    feature
}

fn axis(x: f64, y: f64, z: f64) -> Value {
    json!({"x": x, "y": y, "z": z})
}

#[test]
fn a_placed_boolean_moves_its_result_once() {
    let half_turn = json!({"origin": axis(20.0, 0.0, 0.0), "x_axis": axis(-1.0, 0.0, 0.0),
        "y_axis": axis(0.0, -1.0, 0.0), "z_axis": axis(0.0, 0.0, 1.0)});
    let shift = json!({"origin": axis(1.0, 2.0, 3.0), "x_axis": axis(1.0, 0.0, 0.0),
        "y_axis": axis(0.0, 1.0, 0.0), "z_axis": axis(0.0, 0.0, 1.0)});
    let still = json!({"origin": axis(0.0, 0.0, 0.0), "x_axis": axis(1.0, 0.0, 0.0),
        "y_axis": axis(0.0, 1.0, 0.0), "z_axis": axis(0.0, 0.0, 1.0)});
    let follow_placed = |frame: Value| {
        follow(
            &[
                solid(1, "Block"),
                solid(2, "Tool"),
                placed(boolean(3, "Cut", "cut", &[1], &[2]), frame),
            ],
            &[],
        )
    };
    let written = rows(&follow_placed(half_turn), 3);
    assert_eq!(written.len(), 2);
    assert_eq!(written[0].1, combined("cut", false, own(1), &[own(2)]));
    assert_eq!(written[1].0, format!("{}/placement", id(3)));
    let moved = &written[1].1["value"];
    assert_eq!(moved["bodies"], selection(&[own(1)]));
    assert_eq!(moved["copies"], 0);
    assert_eq!(moved["translation"], axis(20.0, 0.0, 0.0));
    let angle = moved["rotation"]["angle"].as_f64().unwrap();
    assert!((angle - std::f64::consts::PI).abs() < 1e-12, "{angle}");
    assert_eq!(moved["rotation"]["direction"], axis(0.0, 0.0, 1.0));
    assert_eq!(moved["rotation"]["origin"], axis(0.0, 0.0, 0.0));

    let written = rows(&follow_placed(shift), 3);
    assert_eq!(written[1].1["value"]["translation"], axis(1.0, 2.0, 3.0));
    assert!(written[1].1["value"].get("rotation").is_none());

    assert_eq!(rows(&follow_placed(still), 3).len(), 1);
}

#[test]
fn a_rotation_is_read_back_from_its_axes() {
    // A third of a turn about the space diagonal takes x to y, y to z and z to x.
    let (axis, angle) =
        super::rotation([[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]]).unwrap();
    assert!((angle - std::f64::consts::TAU / 3.0).abs() < 1e-12);
    for part in axis {
        assert!((part - 1.0 / 3.0_f64.sqrt()).abs() < 1e-12, "{axis:?}");
    }
    // A quarter turn about z, and back.
    for sign in [1.0, -1.0] {
        let (axis, angle) =
            super::rotation([[0.0, sign, 0.0], [-sign, 0.0, 0.0], [0.0, 0.0, 1.0]]).unwrap();
        assert!((angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert!((axis[2] - sign).abs() < 1e-12, "{axis:?}");
    }
    assert!(super::rotation([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]).is_none());
}

#[test]
fn a_placement_that_is_not_a_motion_is_refused() {
    for (frame, wanted) in [
        (
            json!({"origin": axis(0.0, 0.0, 0.0), "x_axis": axis(-1.0, 0.0, 0.0),
                "y_axis": axis(0.0, 1.0, 0.0), "z_axis": axis(0.0, 0.0, 1.0)}),
            "not a rotation and a shift",
        ),
        (
            json!({"origin": axis(0.0, 0.0, 0.0), "x_axis": axis(2.0, 0.0, 0.0),
                "y_axis": axis(0.0, 2.0, 0.0), "z_axis": axis(0.0, 0.0, 2.0)}),
            "not a rotation and a shift",
        ),
        (Value::Null, "is not resolved"),
    ] {
        let steps = follow(
            &[
                solid(1, "Block"),
                solid(2, "Tool"),
                placed(boolean(3, "Cut", "cut", &[1], &[2]), frame),
            ],
            &[],
        );
        assert!(reason(&steps, 3).contains(wanted), "{}", reason(&steps, 3));
    }
}

#[test]
fn separate_solids_stay_as_many_bodies_as_the_source_has() {
    let features = [
        solid(1, "Left"),
        solid(2, "Right"),
        boolean(3, "Fusion", "join", &[1], &[2]),
    ];
    let steps = follow(&features, &[(3, &["left", "right"])]);
    assert_eq!(
        rows(&steps, 3),
        [(id(3), json!({"kind": "tree_node", "value": {}}))]
    );
    assert_eq!(steps.combines[&id(3)].as_ref().unwrap().apart, Some(2));

    // One result is one body, however many lumps it has.
    let steps = follow(&features, &[(3, &["one"])]);
    assert_eq!(rows(&steps, 3)[0].1["kind"], "combine");

    // Two results of three operands: which two meet is not stated.
    let steps = follow(
        &[
            solid(1, "A"),
            solid(2, "B"),
            solid(3, "C"),
            boolean(4, "Fusion", "join", &[1], &[2, 3]),
        ],
        &[(4, &["one", "two"])],
    );
    assert!(reason(&steps, 4).contains("“Fusion” is 2 separate bodies"));
}

#[test]
fn an_operand_that_is_not_one_earlier_step_is_refused_by_name() {
    let refused = |features: &[Value], shown: &[(u32, &[&str])], n: u32, wanted: &str| {
        let steps = follow(features, shown);
        let found = reason(&steps, n);
        assert!(found.contains(wanted), "{found}");
    };
    let base = || solid(1, "Block");
    let cut = |tools: &[u32]| boolean(3, "Cut", "cut", &[1], tools);

    refused(&[base(), cut(&[9])], &[], 3, "is not a step of this design");
    refused(
        &[base(), cut(&[2]), solid(2, "Late")],
        &[],
        3,
        "“Late” does not come earlier",
    );
    refused(&[base(), cut(&[3])], &[], 3, "“Cut” does not come earlier");
    // Two Booleans that name each other.
    let cycle = [
        base(),
        boolean(2, "One", "cut", &[1], &[3]),
        boolean(3, "Two", "cut", &[1], &[2]),
    ];
    refused(&cycle, &[], 2, "“Two” does not come earlier");
    refused(&cycle, &[], 3, "“One” could not be rebuilt");
    refused(
        &[base(), solid(2, "Pair"), cut(&[2])],
        &[(2, &["one", "two"])],
        3,
        "“Pair” made 2 bodies",
    );
    refused(
        &[base(), solid(2, "Tool"), cut(&[2, 2])],
        &[],
        3,
        "“Tool” twice",
    );
    refused(&[base(), cut(&[])], &[], 3, "fewer than two objects");
    refused(
        &[
            base(),
            solid(2, "Other"),
            solid(4, "Tool"),
            boolean(3, "Cut", "cut", &[1, 2], &[4]),
        ],
        &[],
        3,
        "names 2 base objects",
    );

    let mut suppressed = solid(2, "Off");
    suppressed["suppressed"] = json!({"kind": "literal", "value": true});
    refused(
        &[base(), suppressed, cut(&[2])],
        &[],
        3,
        "“Off” is suppressed",
    );

    let mut sheet = solid(2, "Sheet");
    sheet["definition"]["operation"]["value"]["output"]["body"] = json!({"kind": "sheet"});
    refused(
        &[base(), sheet, cut(&[2])],
        &[],
        3,
        "“Sheet” is not a solid",
    );

    let mut joined = solid(2, "Joined");
    joined["definition"]["operation"]["value"]["output"]["boolean"] =
        json!({"kind": "apply", "op": {"kind": "join"}});
    refused(
        &[base(), joined, cut(&[2])],
        &[],
        3,
        "“Joined” does not make a body of its own",
    );

    let loft = feature(2, "Loft", json!({"kind": "loft", "value": {}}));
    refused(
        &[base(), loft, cut(&[2])],
        &[],
        3,
        "“Loft” is made by a loft step",
    );

    let fillet = feature(
        4,
        "Round",
        json!({"kind": "fillet", "value": {"edges": by_step(&[2])}}),
    );
    refused(
        &[base(), solid(2, "Tool"), fillet, cut(&[2])],
        &[],
        3,
        "“Round” already changed its operand “Tool”",
    );

    let mut driven = cut(&[2]);
    driven["driven_by"] = json!({"feature": id(1)});
    refused(
        &[base(), solid(2, "Tool"), driven],
        &[],
        3,
        "a driving feature",
    );
}

#[test]
fn an_operand_of_another_part_or_one_that_is_not_rebuilt_is_refused() {
    let design = design(&[
        solid(1, "Block"),
        solid(2, "Tool"),
        boolean(3, "Cut", "cut", &[1], &[2]),
    ]);
    let follow_plan = |change: &dyn Fn(&mut Plan)| {
        let mut plan = Plan::new(&design).unwrap();
        change(&mut plan);
        collect(&plan, &Sketches::new(&design), &BTreeMap::new())
    };
    let steps = follow_plan(&|plan| {
        plan.owners.insert(id(2), Some("another part".into()));
    });
    assert!(reason(&steps, 3).contains("“Tool” belongs to another part"));
    let steps = follow_plan(&|plan| {
        plan.order.refusals.insert(id(2), "it was left out".into());
    });
    assert!(reason(&steps, 3).contains("“Tool” is not rebuilt: it was left out"));
}

#[test]
fn an_extrusion_is_one_operand_when_its_profile_is_one_region() {
    for (second, one) in [(false, true), (true, false)] {
        let (sketch, mut entities) = square_sketch(1, 1);
        if second {
            // The same square again, 100 mm away in the same sketch.
            for mut entity in entities.clone() {
                entity["id"] = json!(format!("{}-far", entity["id"].as_str().unwrap()));
                for end in ["start", "end"] {
                    let u = &mut entity["definition"]["value"]["value"][end]["u"];
                    *u = json!(u.as_f64().unwrap() + 100.0);
                }
                entities.push(entity);
            }
        }
        let mut design = design(&[
            feature(1, "Pad", extrude(1, Some(blind(5.0)), new_body())),
            solid(2, "Tool"),
            boolean(3, "Cut", "cut", &[1], &[2]),
        ]);
        design["sketches"] = json!([sketch]);
        design["sketch_entities"] = json!(entities);
        let steps = follow_design(&design, &[]);
        if one {
            assert_eq!(
                rows(&steps, 3),
                [(id(3), combined("cut", false, own(1), &[own(2)]))]
            );
        } else {
            assert!(reason(&steps, 3).contains("“Pad” is not proven to be one solid"));
        }
    }
}

#[test]
fn a_boolean_with_resolved_bodies_keeps_its_own_path() {
    let mut cut = boolean(3, "Cut", "cut", &[1], &[2]);
    for (selection, body) in [("target", "block"), ("tools", "tool")] {
        cut["definition"]["operation"]["value"][selection]["picks"]["value"][0]["resolved"] =
            json!([{"kind": "body", "value": body}]);
    }
    let design = design(&[solid(1, "Block"), solid(2, "Tool"), cut]);
    let plan = Plan::new(&design).unwrap();
    assert!(named(&plan).is_empty());
    let steps = follow_design(&design, &[]);
    assert!(steps.combines.is_empty() && steps.results.is_empty());
}

#[test]
fn mixed_resolved_and_step_only_operands_are_not_guessed() {
    let mut cut = boolean(3, "Cut", "cut", &[1], &[2]);
    cut["definition"]["operation"]["value"]["target"]["picks"]["value"][0]["resolved"] =
        json!([{"kind": "body", "value": "resolved-base"}]);
    let steps = follow(&[solid(1, "Block"), solid(2, "Tool"), cut], &[]);
    assert!(reason(&steps, 3).contains("mixing resolved bodies with step-only"));
}

#[test]
fn several_cut_or_common_results_are_refused_by_name() {
    for op in ["cut", "intersect"] {
        let steps = follow(
            &[
                solid(1, "Block"),
                solid(2, "Tool"),
                boolean(3, "Two pieces", op, &[1], &[2]),
            ],
            &[(3, &["one", "two"])],
        );
        assert!(reason(&steps, 3).contains("“Two pieces” is 2 separate bodies"));
    }
}

#[test]
fn a_native_operand_is_not_guessed() {
    let mut cut = boolean(3, "Cut", "cut", &[1], &[2]);
    cut["definition"]["operation"]["value"]["tools"]["picks"]["value"][0]["target"] =
        json!({"kind": "native", "value": "Tool"});
    let steps = follow(&[solid(1, "Block"), solid(2, "Tool"), cut], &[]);
    assert!(steps.combines.is_empty());
}

#[test]
fn the_rows_are_written_in_the_stated_order() {
    let operation = boolean(4, "Cut", "cut", &[1], &[2, 3])["definition"]["operation"].clone();
    let steps = follow(
        &[
            solid(1, "Block"),
            solid(2, "Hidden"),
            solid(3, "Shown"),
            placed(
                boolean(4, "Cut", "cut", &[1], &[2, 3]),
                json!({"origin": axis(1.0, 0.0, 0.0), "x_axis": axis(1.0, 0.0, 0.0),
                    "y_axis": axis(0.0, 1.0, 0.0), "z_axis": axis(0.0, 0.0, 1.0)}),
            ),
        ],
        &[(1, &["block"]), (3, &["tool"]), (4, &["result"])],
    );
    let mut out = Rows::default();
    let mut report = Report::default();
    write(
        steps.combines[&id(4)].as_ref().unwrap(),
        header(4, "Cut"),
        &operation,
        &mut out,
        &mut report,
    );
    let written: Vec<&str> = out
        .features
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        written,
        ["Copy of Block", "Cut (used up)", "Cut", "Placement of Cut"]
    );
    assert_eq!(out.features[0]["outputs"], json!(["result"]));
}

#[test]
fn a_join_written_without_a_combine_says_so() {
    let features = [
        solid(1, "Left"),
        solid(2, "Right"),
        boolean(3, "Fusion", "join", &[1], &[2]),
    ];
    let steps = follow(&features, &[(3, &["left", "right"])]);
    let mut out = Rows::default();
    let mut report = Report::default();
    write(
        steps.combines[&id(3)].as_ref().unwrap(),
        header(3, "Fusion"),
        &features[2]["definition"]["operation"],
        &mut out,
        &mut report,
    );
    assert_eq!(out.features.len(), 1);
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.code.as_deref() == Some(CODE_APART)));
}

fn header(n: u32, name: &str) -> Header {
    Header {
        id: id(n),
        name: name.to_owned(),
        suppressed: None,
        rolled_back: false,
        native_ref: None,
        bound: Vec::new(),
        owner: None,
    }
}
