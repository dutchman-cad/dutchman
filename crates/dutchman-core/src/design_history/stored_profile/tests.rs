//! Extrudes that pick an unnamed part of a sketch, on synthetic boxes built in code.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeSet;

use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use crate::design_history::tests::{
    blind, cut, design_only, extrude, feature, feature_id, new_body, sketch_id, square_sketch,
};
use crate::design_history::{project, CODE_STORED_REGION};
use crate::Report;

const TODAY: &str = "it picks a part of a sketch without saying which region, and the sketch does not hold exactly one closed region";

type Corner = [f64; 3];

/// The example cube with its corners moved to `low` and `high`, as the body `name`.
pub(in crate::design_history) fn block(name: &str, low: Corner, high: Corner) -> Value {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let text = serde_json::to_string(&cube.geometry)
        .unwrap()
        .replace("synthetic:cube:", &format!("synthetic:{name}:"));
    let mut wire: Value = serde_json::from_str(&text).unwrap();
    let moved = |point: &mut Value| {
        for (axis, key) in ["x", "y", "z"].into_iter().enumerate() {
            let at = point[key].as_f64().unwrap();
            point[key] = json!(if at > 5. { high[axis] } else { low[axis] });
        }
    };
    for point in wire["points"].as_array_mut().unwrap() {
        moved(&mut point["position"]);
    }
    for arena in ["curves", "surfaces"] {
        for row in wire[arena].as_array_mut().unwrap() {
            moved(&mut row["geometry"]["value"]["origin"]);
        }
    }
    let lengths: Vec<f64> = wire["curves"]
        .as_array()
        .unwrap()
        .iter()
        .map(|curve| {
            let way = &curve["geometry"]["value"]["direction"];
            ["x", "y", "z"]
                .into_iter()
                .enumerate()
                .map(|(axis, key)| way[key].as_f64().unwrap().abs() * (high[axis] - low[axis]))
                .sum()
        })
        .collect();
    let ids: Vec<Value> = wire["curves"]
        .as_array()
        .unwrap()
        .iter()
        .map(|curve| curve["id"].clone())
        .collect();
    for edge in wire["edges"].as_array_mut().unwrap() {
        let at = ids
            .iter()
            .position(|id| *id == edge["carrier"]["curve"])
            .unwrap();
        edge["carrier"]["param_range"] = json!([0., lengths[at]]);
    }
    wire
}

pub(in crate::design_history) fn together(bodies: &[Value]) -> Value {
    let mut out = block("none", [0.; 3], [1.; 3]);
    for (arena, rows) in out.as_object_mut().unwrap() {
        *rows = json!(bodies
            .iter()
            .flat_map(|body| body[arena.as_str()].as_array().unwrap().clone())
            .collect::<Vec<_>>());
    }
    out
}

pub(in crate::design_history) fn state(n: u32, feature: u32, bodies: &[Value]) -> Value {
    json!({"id": format!("test:design:evaluation#{n}"),
        "scope": "test:design:product-definition#1", "status": "current",
        "of": {"kind": "state", "value": {"kind": "after",
            "value": {"kind": "feature", "value": feature_id(feature)}}},
        "content": {"base": {"kind": "empty"}, "delta": {"records": together(bodies),
            "removed": [], "names": [], "owners": {}, "members": {}, "instance_bodies": [],
            "poses": []}}})
}

/// Sketch 1 on the XY plane, holding rectangles given by two corners each.
fn rectangles(owner: u32, shapes: &[[f64; 4]]) -> (Value, Vec<Value>) {
    let (sketch, square) = square_sketch(1, owner);
    let entities = shapes
        .iter()
        .enumerate()
        .flat_map(|(k, [x, y, z, w])| {
            let corners = [[*x, *y], [*z, *y], [*z, *w], [*x, *w]];
            square
                .iter()
                .enumerate()
                .map(|(side, row)| {
                    let mut row = row.clone();
                    let (a, b) = (corners[side], corners[(side + 1) % 4]);
                    row["id"] = json!(format!("test:design:sketch-entity#{}", 100 + 10 * k + side));
                    row["definition"]["value"]["value"] = json!({
                        "start": {"u": a[0], "v": a[1]}, "end": {"u": b[0], "v": b[1]}});
                    row
                })
                .collect::<Vec<_>>()
        })
        .collect();
    (sketch, entities)
}

fn unnamed(mut operation: Value) -> Value {
    operation["value"]["profile"]["picks"]["value"] = json!([{"target": {"kind": "native",
        "value": {"within": {"kind": "sketch", "value": sketch_id(1)}}}}]);
    operation
}

/// One extrude of a new body from `shapes`, with `after` as the bodies stored after it.
fn made(shapes: &[[f64; 4]], after: Option<&[Value]>) -> CadIr {
    let ir = design_only(
        vec![feature(
            1,
            "Part",
            unnamed(extrude(1, Some(blind(5.)), new_body())),
        )],
        vec![rectangles(1, shapes)],
        None,
    );
    stored(&ir, after.map(|bodies| state(1, 1, bodies)).into_iter())
}

/// A cut of the block 0..10 by 0..10 by 0..5 from its lower face, with the sketch `shapes`.
fn cut_from(shapes: &[[f64; 4]], after: &[Value]) -> CadIr {
    let whole = square_sketch(2, 1);
    let ir = design_only(
        vec![
            feature(1, "Base", extrude(2, Some(blind(5.)), new_body())),
            feature(2, "Cut", unnamed(extrude(1, Some(blind(5.)), cut()))),
        ],
        vec![whole, rectangles(2, shapes)],
        None,
    );
    let before = [block("part", [0.; 3], [10., 10., 5.])];
    stored(&ir, [state(1, 1, &before), state(2, 2, after)].into_iter())
}

fn stored(ir: &CadIr, states: impl Iterator<Item = Value>) -> CadIr {
    let mut wire = crate::ir_wire::to_value(ir).unwrap();
    wire["design"]["evaluations"] = json!(states.collect::<Vec<_>>());
    crate::ir_wire::from_str(&wire.to_string()).unwrap()
}

/// The sketch entities of each region the last step was given, or everything said about it.
fn regions(ir: &CadIr) -> Result<Vec<Vec<u64>>, String> {
    regions_with(ir, Report::default())
}

/// [`regions`], where the reader has already reported `report`.
fn regions_with(ir: &CadIr, mut report: Report) -> Result<Vec<Vec<u64>>, String> {
    let (model, _) = project(ir, &mut report).ok_or("nothing projected")?;
    let said = report
        .losses()
        .iter()
        .map(|loss| format!("{:?}: {}", loss.code, loss.detail))
        .collect::<Vec<_>>()
        .join("\n");
    let last = if ir.design.features.len() == 1 { 1 } else { 2 };
    let row = model["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == feature_id(last))
        .unwrap();
    let Some(found) = row
        .pointer("/definition/value/value/profile/value/value/regions")
        .and_then(Value::as_array)
    else {
        return Err(said);
    };
    assert!(said.contains(CODE_STORED_REGION), "{said}");
    let mut out: Vec<Vec<u64>> = found
        .iter()
        .map(|region| {
            let holes = region["hole_boundaries"].as_array().unwrap();
            let mut ids: Vec<u64> = std::iter::once(&region["outer_boundary"])
                .chain(holes)
                .flat_map(|ring| ring.as_array().unwrap())
                .map(|edge| {
                    let id = edge["entity"].as_str().unwrap();
                    id.rsplit('#').next().unwrap().parse().unwrap()
                })
                .collect();
            ids.sort_unstable();
            ids
        })
        .collect();
    out.sort();
    Ok(out)
}

const APART: [[f64; 4]; 2] = [[0., 0., 10., 10.], [20., 0., 26., 8.]];
const NESTED: [[f64; 4]; 2] = [[0., 0., 10., 10.], [3., 3., 7., 6.]];
const FIRST: [u64; 4] = [100, 101, 102, 103];
const SECOND: [u64; 4] = [110, 111, 112, 113];

#[test]
fn the_stored_body_tells_which_of_two_separate_regions_was_used() {
    let second = block("part", [20., 0., 0.], [26., 8., 5.]);
    assert_eq!(regions(&made(&APART, Some(&[second]))).unwrap(), [SECOND]);
    let first = block("part", [0.; 3], [10., 10., 5.]);
    assert_eq!(
        regions(&made(&APART, Some(std::slice::from_ref(&first)))).unwrap(),
        [FIRST]
    );
    let other = block("other", [20., 0., 0.], [26., 8., 5.]);
    assert_eq!(
        regions(&made(&APART, Some(&[first, other]))).unwrap(),
        [FIRST, SECOND]
    );
}

#[test]
fn the_stored_body_tells_a_region_from_the_one_around_it() {
    let inner = block("part", [3., 3., 0.], [7., 6., 5.]);
    assert_eq!(regions(&made(&NESTED, Some(&[inner]))).unwrap(), [SECOND]);
    // The whole outer rectangle is the ring and the region inside it.
    let whole = block("part", [0.; 3], [10., 10., 5.]);
    let mut ring = FIRST.to_vec();
    ring.extend(SECOND);
    assert_eq!(
        regions(&made(&NESTED, Some(&[whole]))).unwrap(),
        [ring, SECOND.to_vec()]
    );
}

#[test]
fn a_stored_body_that_no_regions_make_refuses_the_step() {
    // One region in part, a shape beside every region, and a shape around one.
    for (low, high) in [
        ([0., 0., 0.], [5., 10., 5.]),
        ([12., 0., 0.], [18., 8., 5.]),
        ([-1., -1., 0.], [11., 11., 5.]),
        ([0., 0., -5.], [10., 10., 0.]),
    ] {
        let said = regions(&made(&APART, Some(&[block("part", low, high)]))).unwrap_err();
        assert!(
            said.contains("no combination of the sketch's closed regions matches"),
            "{said}"
        );
    }
}

#[test]
fn without_a_stored_body_the_step_is_refused_as_before() {
    let said = regions(&made(&APART, None)).unwrap_err();
    assert!(said.contains(TODAY), "{said}");
}

#[test]
fn a_cut_takes_the_region_whose_material_is_gone() {
    // Two regions side by side; the cut removed the material over the first.
    let shapes = [[0., 0., 4., 10.], [4., 0., 10., 10.]];
    let after = [block("part", [4., 0., 0.], [10., 10., 5.])];
    let found = regions(&cut_from(&shapes, &after)).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains(&103) && !found[0].contains(&111),
        "{found:?}"
    );
}

#[test]
fn a_region_the_bodies_say_nothing_about_is_not_guessed() {
    // The third region lies where there was no material before the cut.
    let shapes = [[0., 0., 4., 10.], [4., 0., 10., 10.], [20., 0., 26., 8.]];
    let after = [block("part", [4., 0., 0.], [10., 10., 5.])];
    let said = regions(&cut_from(&shapes, &after)).unwrap_err();
    assert!(
        said.contains("2 choices of the sketch's closed regions fit"),
        "{said}"
    );
}

#[test]
fn a_step_that_changed_no_stored_body_is_refused_as_before() {
    let shapes = [[0., 0., 4., 10.], [4., 0., 10., 10.]];
    let after = [block("part", [0.; 3], [10., 10., 5.])];
    let said = regions(&cut_from(&shapes, &after)).unwrap_err();
    assert!(said.contains(TODAY), "{said}");
}

#[test]
fn a_body_the_reader_only_assumed_picks_no_region() {
    let first = block("part", [0.; 3], [10., 10., 5.]);
    let ir = made(&APART, Some(&[first]));
    assert_eq!(regions(&ir).unwrap(), [FIRST]);
    // A loss whose bodies do not read can mean any body.
    let mut report = Report::default();
    report.push_coded(
        crate::Severity::Degraded,
        "history",
        "f3d/history.state-body-inherited",
        "bodies in a wording that is not known".to_owned(),
    );
    let said = regions_with(&ir, report).unwrap_err();
    assert!(said.contains(TODAY), "{said}");
}

#[test]
fn a_state_too_large_to_read_whole_still_shows_the_bodies_asked_for() {
    use crate::design_history::states::StateIndex;
    let mut bodies: Vec<Value> = (0..170)
        .map(|n| {
            let x = 20. * f64::from(n);
            block(&format!("b{n}"), [x, 0., 0.], [x + 10., 10., 10.])
        })
        .collect();
    let after = |bodies: &[Value], wanted: Option<&str>| {
        let ir = made(&[[0., 0., 10., 10.]], Some(bodies));
        let index = StateIndex::new(&ir);
        match wanted {
            Some(body) => index.wanted_bodies_after(&feature_id(1), &BTreeSet::from([body])),
            None => index.bodies_after(&feature_id(1)),
        }
    };
    let third = "synthetic:b3:body#0";
    assert_eq!(after(&bodies, None), None);
    let row = after(&bodies, Some(third)).unwrap();
    // Every body is listed, and the one asked for reads as it does alone.
    assert_eq!(row["bodies"].as_array().unwrap().len(), 170);
    let alone = after(&bodies[3..4], None).unwrap();
    assert_eq!(alone["edge_geometry"].as_array().unwrap().len(), 12);
    for key in [
        "faces",
        "edges",
        "face_owners",
        "face_geometry",
        "edge_geometry",
    ] {
        assert_eq!(row[key], alone[key], "{key}");
    }
    let none = after(&bodies, Some("another body")).unwrap();
    assert_eq!(none["faces"], json!([]));
    // An edge that also bounds a face of the next body hides what is beside it.
    bodies[4]["coedges"][0]["edge"] = bodies[3]["coedges"][0]["edge"].clone();
    assert_eq!(after(&bodies, Some(third)), None);
}

#[test]
fn a_join_to_a_body_that_a_cut_left_empty_makes_the_body_anew() {
    let part = block("part", [0.; 3], [10., 10., 5.]);
    let again = block("part", [0.; 3], [10., 10., 3.]);
    let post = block("post", [20., 0., 0.], [22., 2., 5.]);
    let body = part["bodies"][0]["id"].clone();
    let mut empty = part.clone();
    for (arena, rows) in empty.as_object_mut().unwrap() {
        if arena == "bodies" {
            rows[0]["kind"] = json!("wire");
        } else {
            *rows = json!([]);
        }
    }
    // The row of the join, with the bodies stored before and after it.
    let joined = |before: &[&Value], after: &[&Value], reader: &str| -> (Value, Value) {
        let side =
            |side: usize| json!({"entity": format!("test:design:sketch-entity#{}", 100 + side)});
        let mut join = extrude(
            1,
            Some(blind(3.)),
            json!({"kind": "apply", "op": {"kind": "join"}, "targets": {"kind": "selected",
                "at": {"kind": "input"}, "picks": {"kind": "named", "value": [{
                    "target": {"kind": "native", "value": {}},
                    "native": {"codec": "f3d", "value": {"kind": "integers", "value": [1]}},
                    "resolved": [{"kind": "body", "value": body.clone()}]}]}}}),
        );
        join["value"]["profile"]["picks"] = json!({"kind": "named", "value": [
            {"target": {"kind": "sketch_region", "value": {"sketch": sketch_id(1),
                "region": {"outer": [side(0), side(1), side(2), side(3)], "holes": []}}}}]});
        let ir = design_only(
            vec![
                feature(1, "Base", extrude(2, Some(blind(5.)), new_body())),
                feature(2, "Cut", extrude(2, Some(blind(9.)), cut())),
                feature(3, "Join", join),
            ],
            vec![square_sketch(2, 1), rectangles(3, &[[0., 0., 10., 10.]])],
            None,
        );
        let owned = |bodies: &[&Value]| -> Vec<Value> {
            bodies.iter().map(|body| (*body).clone()).collect()
        };
        let states = [
            state(1, 1, &[part.clone()]),
            state(2, 2, &owned(before)),
            state(3, 3, &owned(after)),
        ];
        let ir = stored(&ir, states.into_iter());
        let wire = crate::ir_wire::to_value(&ir).unwrap().to_string();
        let wire = wire.replace("test:design:feature#", &format!("{reader}:design:feature#"));
        let ir = crate::ir_wire::from_str(&wire).unwrap();
        let (model, _) = project(&ir, &mut Report::default()).unwrap();
        let rows = model["features"].as_array().unwrap();
        let row = rows.iter().find(|row| row["name"] == "Join").unwrap();
        let results = model["feature_result_topologies"].as_array().unwrap();
        let made = results.iter().find(|made| made["output_of"] == row["id"]);
        (
            row["definition"]["value"]["value"].clone(),
            made.map_or(Value::Null, |made| made["members"].clone()),
        )
    };
    let (row, made) = joined(&[&empty], &[&again], "f3d");
    assert_eq!(row["op"], "new_body", "{row}");
    assert_eq!(row["refills"], body);
    assert_eq!(row.get("targets"), None);
    assert_eq!(row.get("every_input_body"), None);
    // Later steps find the body as this step's result.
    assert_eq!(made, json!([{"kind": "body", "id": body}]));
    // Another body beside it that the step leaves alone changes nothing.
    let (row, _) = joined(&[&empty, &post], &[&again, &post], "f3d");
    assert_eq!(row["op"], "new_body", "{row}");

    // A body with a shape is joined as before.
    let (row, _) = joined(&[&part], &[&again], "f3d");
    assert_eq!(row["op"], "join", "{row}");
    assert_eq!(row.get("refills"), None);
    // The source could not read all of the body, a region of it is left, the step made another
    // body as well, or the file is not Fusion's.
    let mut unread = empty.clone();
    unread["bodies"][0]["unstated"] = json!("members");
    let mut region = empty.clone();
    region["regions"] = json!([part["regions"][0].clone()]);
    region["regions"][0]["shells"] = json!([]);
    for (before, after, reader) in [
        (&unread, &[&again][..], "f3d"),
        (&region, &[&again][..], "f3d"),
        (&empty, &[&again, &post][..], "f3d"),
        (&empty, &[&again][..], "test"),
    ] {
        let (row, _) = joined(&[before], after, reader);
        assert_ne!(row["op"], "new_body", "{row}");
    }
}
