//! Extrudes and revolves that pick an unnamed part of a sketch, on synthetic boxes and tubes
//! built in code.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeSet;
use std::f64::consts::TAU;

use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::{untapered, Cells, Change, Ground, Reach, Solid, Step, Stop, Sweep};
use crate::design_history::parameters::Binder;
use crate::design_history::tests::{
    blind, cut, design_only, extrude, feature, feature_id, new_body, output, revolve, sketch_id,
    square_sketch,
};
use crate::design_history::{project, CODE_STORED_REGION};
use crate::Report;

const TODAY: &str = "it picks a part of a sketch without saying which region, and the sketch does not hold exactly one closed region";

type Corner = [f64; 3];

thread_local! {
    /// What all comparisons of a design may take together, in place of the real limit.
    pub(super) static DESIGN_LIMIT: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}

/// What `read` gives while the comparisons of a design may take only `limit`.
fn within<T>(limit: usize, read: impl FnOnce() -> T) -> T {
    DESIGN_LIMIT.with(|held| held.set(Some(limit)));
    let found = read();
    DESIGN_LIMIT.with(|held| held.set(None));
    found
}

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

/// The entities of each region, or why there are none.
type Regions = Result<Vec<Vec<u64>>, String>;

/// The sketch entities of each region the last step was given, or everything said about it.
fn regions(ir: &CadIr) -> Regions {
    regions_with(ir, Report::default())
}

/// [`regions`], where the reader has already reported `report`.
fn regions_with(ir: &CadIr, mut report: Report) -> Regions {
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
        .or_else(|| row.pointer("/definition/value/value/construction/value/profile/value/regions"))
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

/// `operation` as a new body from `shapes`, with `after` as the bodies stored after it.
fn first_step(shapes: &[[f64; 4]], operation: Value, after: &[Value]) -> CadIr {
    let ir = design_only(
        vec![feature(1, "Part", unnamed(operation))],
        vec![rectangles(1, shapes)],
        None,
    );
    stored(&ir, [state(1, 1, after)].into_iter())
}

/// `operation` on the body `before`, which an earlier extrude made.
fn second_step(shapes: &[[f64; 4]], operation: Value, before: &Value, after: &[Value]) -> CadIr {
    step_between(shapes, operation, std::slice::from_ref(before), after)
}

/// `operation` between the bodies `before` and `after`.
fn step_between(shapes: &[[f64; 4]], operation: Value, before: &[Value], after: &[Value]) -> CadIr {
    let ir = design_only(
        vec![
            feature(1, "Base", extrude(2, Some(blind(5.)), new_body())),
            feature(2, "Step", unnamed(operation)),
        ],
        vec![square_sketch(2, 1), rectangles(2, shapes)],
        None,
    );
    stored(&ir, [state(1, 1, before), state(2, 2, after)].into_iter())
}

fn join() -> Value {
    json!({"kind": "apply", "op": {"kind": "join"}})
}

/// The solid between two radii about the Y axis, from `low` to `high` along it, as the body
/// `name`.
fn tube(name: &str, [inner, outer]: [f64; 2], [low, high]: [f64; 2]) -> Value {
    let mut wire = block(name, [0.; 3], [1.; 3]);
    let shell = wire["shells"][0]["id"].clone();
    for arena in [
        "points", "vertices", "curves", "edges", "surfaces", "coedges", "loops", "faces",
    ] {
        wire[arena] = json!([]);
    }
    let id = |arena: &str, key: usize| format!("synthetic:{name}:{arena}#{key}");
    let xyz = |[x, y, z]: Corner| json!({"x": x, "y": y, "z": z});
    let up = xyz([0., 1., 0.]);
    let across = xyz([1., 0., 0.]);
    let mut add = |arena: &str, row: Value| wire[arena].as_array_mut().unwrap().push(row);
    // Circles 0 and 1 bound the outer side and 2 and 3 the inner one, the lower one first.
    // Faces 0 and 1 are the flat ends, 2 the outer side and 3 the inner one.
    for (k, (radius, y)) in [(outer, low), (outer, high), (inner, low), (inner, high)]
        .into_iter()
        .enumerate()
    {
        add(
            "points",
            json!({"id": id("point", k), "position": xyz([radius, y, 0.])}),
        );
        add(
            "vertices",
            json!({"id": id("vertex", k), "point": id("point", k)}),
        );
        add(
            "curves",
            json!({"id": id("curve", k), "geometry": {"kind": "solved",
            "value": {"kind": "circle", "center": xyz([0., y, 0.]), "axis": up,
                "ref_direction": across, "radius": radius}}}),
        );
        add(
            "edges",
            json!({"id": id("edge", k),
            "carrier": {"curve": id("curve", k), "param_range": [0., TAU]},
            "ends": {"start": id("vertex", k), "end": id("vertex", k)}}),
        );
        for (key, other, face, forward) in [
            (k, k + 4, k % 2, (k % 2 == 1) == (k < 2)),
            (k + 4, k, 2 + k / 2, (k % 2 == 0) == (k < 2)),
        ] {
            add(
                "coedges",
                json!({"id": id("coedge", key), "owner_loop": id("loop", key),
                "edge": id("edge", k), "radial_next": id("coedge", other),
                "sense": if forward { "forward" } else { "reversed" }, "pcurves": []}),
            );
            add(
                "loops",
                json!({"id": id("loop", key), "face": id("face", face),
                "boundary": {"kind": "ring", "coedges": [id("coedge", key)],
                    "vertex_uses": []}}),
            );
        }
    }
    for (k, y) in [low, high].into_iter().enumerate() {
        add(
            "surfaces",
            json!({"id": id("surface", k), "geometry": {"kind": "solved",
            "value": {"kind": "plane", "origin": xyz([0., y, 0.]), "normal": up,
                "u_axis": across}}}),
        );
    }
    for (k, radius) in [(2, outer), (3, inner)] {
        add(
            "surfaces",
            json!({"id": id("surface", k), "geometry": {"kind": "solved",
            "value": {"kind": "cylinder", "origin": xyz([0., 0., 0.]), "axis": up,
                "ref_direction": across, "radius": radius}}}),
        );
    }
    for (k, loops) in [[0, 2], [1, 3], [4, 5], [6, 7]].into_iter().enumerate() {
        add(
            "faces",
            json!({"id": id("face", k), "shell": shell, "surface": id("surface", k),
            "sense": if k == 0 || k == 3 { "reversed" } else { "forward" },
            "loops": {"kind": "unspecified", "loops": loops.map(|key| id("loop", key))}}),
        );
    }
    wire
}

/// A revolve about the Y axis, which lies in the sketch plane.
fn spun(span: Value, boolean: Value) -> Value {
    let mut step = revolve(1, span);
    step["value"]["output"] = output(boolean);
    step
}

/// Two regions on one side of the axis.
const BESIDE: [[f64; 4]; 2] = [[2., 0., 6., 10.], [8., 0., 12., 4.]];

#[test]
fn a_full_turn_tells_which_region_was_used() {
    for (after, used) in [
        (tube("part", [2., 6.], [0., 10.]), FIRST),
        (tube("part", [8., 12.], [0., 4.]), SECOND),
    ] {
        let step = spun(blind(TAU), new_body());
        let ir = first_step(&BESIDE, step, &[after]);
        assert_eq!(regions(&ir).unwrap(), [used]);
        // The mapper is told to ask for a check of the result.
        let (model, _) = project(&ir, &mut Report::default()).unwrap();
        assert!(model.to_string().contains("\"profile_from_bodies\":true"));
    }
}

#[test]
fn a_full_turn_that_changes_a_body_tells_its_region() {
    let intersect = json!({"kind": "apply", "op": {"kind": "intersect"}});
    let part = |radii| tube("part", radii, [0., 10.]);
    let touching = [[2., 0., 6., 10.], [6., 0., 12., 10.]];
    let away = [[6., 0., 12., 10.], [14., 0., 16., 10.]];
    // The entity ids are those of the outer side of each region.
    for (shapes, boolean, before, after, used, unused) in [
        (away, join(), part([2., 6.]), part([2., 12.]), 101, 111),
        (touching, cut(), part([2., 12.]), part([6., 12.]), 103, 111),
        (
            touching,
            intersect,
            part([2., 12.]),
            part([6., 12.]),
            111,
            103,
        ),
    ] {
        let step = spun(blind(TAU), boolean);
        let found = regions(&second_step(&shapes, step, &before, &[after])).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains(&used) && !found[0].contains(&unused),
            "{found:?}"
        );
    }
}

#[test]
fn a_join_over_material_that_was_there_is_not_guessed() {
    let shapes = [[2., 0., 6., 10.], [6., 0., 12., 10.]];
    let before = tube("part", [2., 6.], [0., 10.]);
    let after = tube("part", [2., 12.], [0., 10.]);
    let step = spun(blind(TAU), join());
    let said = regions(&second_step(&shapes, step, &before, &[after])).unwrap_err();
    assert!(
        said.contains("2 choices of the sketch's closed regions fit"),
        "{said}"
    );
}

#[test]
fn a_revolve_that_no_regions_make_is_refused() {
    let after = [tube("part", [2., 4.], [0., 10.])];
    let step = spun(blind(TAU), new_body());
    let said = regions(&first_step(&BESIDE, step, &after)).unwrap_err();
    assert!(
        said.contains("no combination of the sketch's closed regions matches"),
        "{said}"
    );
}

#[test]
fn a_region_and_its_mirror_image_across_the_axis_are_not_told_apart() {
    let after = [tube("part", [2., 6.], [0., 10.])];
    let step = || spun(blind(TAU), new_body());
    let both = [[2., 0., 6., 10.], [-6., 0., -2., 10.]];
    let said = regions(&first_step(&both, step(), &after)).unwrap_err();
    assert!(said.contains("regions on both sides of its axis"), "{said}");
    // A region across the axis that is somewhere else leaves no doubt.
    let apart = [[2., 0., 6., 10.], [-5., 12., -3., 14.]];
    assert_eq!(
        regions(&first_step(&apart, step(), &after)).unwrap(),
        [FIRST]
    );
}

#[test]
fn a_part_turn_and_an_axis_off_the_sketch_plane_are_refused_as_before() {
    let after = [tube("part", [2., 6.], [0., 10.])];
    let whole = first_step(&BESIDE, spun(blind(TAU), new_body()), &after);
    assert_eq!(regions(&whole).unwrap(), [FIRST]);
    let refused = |step: Value| {
        let said = regions(&first_step(&BESIDE, step, &after)).unwrap_err();
        assert!(said.contains(TODAY), "{said}");
    };
    for span in [
        // Part turns to one side and to both, one that stops just short, and one to a face.
        blind(1.),
        json!({"kind": "symmetric", "measure": "total",
            "amount": {"kind": "literal", "value": 1.}}),
        blind(TAU - 0.1),
        json!({"kind": "between", "start": {"kind": "at_origin"}, "end": {"kind": "next"}}),
    ] {
        refused(spun(span, new_body()));
    }
    // The axis leaves the sketch plane.
    let mut step = spun(blind(TAU), new_body());
    step["value"]["axis"]["resolved"]["direction"] = json!({"x": 0., "y": 0., "z": 1.});
    refused(step);
}

#[test]
fn a_revolve_without_readable_stored_bodies_is_refused_as_before() {
    let step = || spun(blind(TAU), new_body());
    let ir = design_only(
        vec![feature(1, "Part", unnamed(step()))],
        vec![rectangles(1, &BESIDE)],
        None,
    );
    let said = regions(&ir).unwrap_err();
    assert!(said.contains(TODAY), "{said}");
    let mut part = tube("part", [2., 6.], [0., 10.]);
    let readable = first_step(&BESIDE, step(), std::slice::from_ref(&part));
    assert_eq!(regions(&readable).unwrap(), [FIRST]);
    part["surfaces"][2]["geometry"] = json!({"kind": "solved", "value": {"kind": "unknown"}});
    let said = regions(&first_step(&BESIDE, step(), &[part])).unwrap_err();
    assert!(said.contains(TODAY), "{said}");
}

#[test]
fn a_turned_body_that_passes_the_sketch_beyond_the_region_is_refused() {
    let after = [tube("part", [2., 7.], [0., 10.])];
    let said = regions(&first_step(&BESIDE, spun(blind(TAU), new_body()), &after)).unwrap_err();
    assert!(
        said.contains("no combination of the sketch's closed regions matches"),
        "{said}"
    );
}

#[test]
fn an_assumed_body_proves_no_region_of_a_revolve() {
    let after = [tube("part", [2., 6.], [0., 10.])];
    let ir = first_step(&BESIDE, spun(blind(TAU), new_body()), &after);
    assert_eq!(regions(&ir).unwrap(), [FIRST]);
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

/// `body`, moved by `x` along X where the state places it.
fn placed(mut body: Value, x: f64) -> Value {
    body["bodies"][0]["transform"] = json!([[1., 0., 0., x], [0., 1., 0., 0.], [0., 0., 1., 0.]]);
    body
}

#[test]
fn a_placed_body_counts_only_where_it_lies_as_stated_or_stays_as_it_was() {
    let used = || block("part", [20., 0., 0.], [26., 8., 5.]);
    // A component can state that its body is not moved at all.
    let still = made(&APART, Some(&[placed(used(), 0.)]));
    assert_eq!(regions(&still).unwrap(), [SECOND]);
    let moved = made(&APART, Some(&[placed(used(), 3.)]));
    let said = regions(&moved).unwrap_err();
    assert!(said.contains(TODAY), "{said}");
    // Another component's body, moved, that the step leaves alone.
    let other = |x| placed(block("other", [0.; 3], [10., 10., 5.]), x);
    let ir = step_between(
        &APART,
        extrude(1, Some(blind(5.)), new_body()),
        &[other(3.)],
        &[other(3.), used()],
    );
    assert_eq!(regions(&ir).unwrap(), [SECOND]);
    // The same body, moved elsewhere by the step, is no proof.
    let ir = step_between(
        &APART,
        extrude(1, Some(blind(5.)), join()),
        &[other(3.), used()],
        &[other(4.), used()],
    );
    let said = regions(&ir).unwrap_err();
    assert!(said.contains(TODAY), "{said}");
}

/// Whether the last step waits for a measured replay to choose its region, when the source
/// records its pick by name.
fn waits_for_a_replay(
    shapes: &[[f64; 4]],
    operation: Value,
    before: &[Value],
    after: &[Value],
) -> bool {
    let mut ir = crate::ir_wire::to_value(&step_between(shapes, operation, before, after)).unwrap();
    let step = ir["design"]["features"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["id"] == feature_id(2))
        .unwrap();
    step["definition"]["operation"]["value"]["profile"]["picks"]["value"][0]["native"] =
        json!({"codec": "f3d", "value": {"kind": "integers", "value": [7]}});
    let ir = crate::ir_wire::from_str(&ir.to_string()).unwrap();
    let (model, _) = project(&ir, &mut Report::default()).unwrap();
    model.to_string().contains("\"needs_body_check\":true")
}

#[test]
fn placed_bodies_leave_an_extrude_that_a_replay_can_measure_to_it() {
    let used = || block("part", [20., 0., 0.], [26., 8., 5.]);
    let other = |x| placed(block("other", [0.; 3], [10., 10., 5.]), x);
    let step = || extrude(1, Some(blind(5.)), new_body());
    let waits = |x| waits_for_a_replay(&APART, step(), &[other(x)], &[other(x), used()]);
    assert!(waits(0.) && waits(3.));
    // The same step without a recorded pick can only be proved.
    let ir = step_between(&APART, step(), &[other(3.)], &[other(3.), used()]);
    assert_eq!(regions(&ir).unwrap(), [SECOND]);
}

/// Two regions side by side.
const HALVES: [[f64; 4]; 2] = [[0., 0., 4., 10.], [4., 0., 10., 10.]];

#[test]
fn material_farther_along_tells_what_the_sketch_plane_leaves_open() {
    let part = |low, high| block("part", low, high);
    for (boolean, before, after) in [
        // A join onto a thinner plate that fills the first half already.
        (
            join(),
            part([0.; 3], [4., 10., 2.]),
            part([0.; 3], [4., 10., 5.]),
        ),
        // A cut that starts in the gap below the body.
        (
            cut(),
            part([0., 0., 2.], [10., 10., 5.]),
            part([4., 0., 2.], [10., 10., 5.]),
        ),
    ] {
        let step = extrude(1, Some(blind(5.)), boolean);
        let found = regions(&second_step(&HALVES, step, &before, &[after])).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains(&103) && !found[0].contains(&111),
            "{found:?}"
        );
    }
}

#[test]
fn material_farther_along_has_to_end_with_the_region() {
    let plate =
        |x: f64, height: f64| block("part", [0. - x, 0. - x, 0.], [10. + x, 10. + x, height]);
    let thicker = |x: f64| {
        let step = extrude(1, Some(blind(5.)), join());
        regions(&second_step(&HALVES, step, &plate(x, 2.), &[plate(x, 5.)]))
    };
    assert_eq!(thicker(0.).unwrap().len(), 2);
    // The plate grew beyond both regions too.
    let said = thicker(1.).unwrap_err();
    assert!(
        said.contains("3 choices of the sketch's closed regions fit what could be compared")
            && said.contains("doesn't follow the outline of a region"),
        "{said}"
    );
}

#[test]
fn only_an_extrude_without_a_taper_keeps_its_section() {
    let design = json!({});
    let binder = Binder::new(&design);
    let with = |angle: Option<f64>| {
        let mut step = extrude(1, Some(blind(5.)), join());
        if let Some(angle) = angle {
            step["value"]["native_options"]["f3d:TaperAngle"] = json!({"kind": "angle",
                "value": {"kind": "literal", "value": angle}});
        }
        untapered(&step["value"], &binder)
    };
    assert!(with(None) && with(Some(0.)));
    assert!(!with(Some(0.1)));
}

/// The bodies `before` and `after` an extrude of [`HALVES`], up from the XY plane.
fn ground(before: &Value, after: &Value) -> Ground {
    let solids = |body: &Value| {
        let mut wire = crate::ir_wire::to_value(&made(&APART, None)).unwrap();
        wire["geometry"] = body.clone();
        let ir = crate::ir_wire::from_str(&wire.to_string()).unwrap();
        Solid::read(&ir.geometry).unwrap().into_values().collect()
    };
    let curves = HALVES
        .iter()
        .enumerate()
        .flat_map(|(k, [x, y, z, w])| {
            let corners = [[*x, *y], [*z, *y], [*z, *w], [*x, *w]];
            (0..4).map(move |side| {
                let (a, b) = (corners[side], corners[(side + 1) % 4]);
                (
                    format!("{k}-{side}"),
                    json!({"kind": "line", "start": {"u": a[0], "v": a[1]},
                        "end": {"u": b[0], "v": b[1]}}),
                )
            })
        })
        .collect();
    Ground {
        cells: Cells::read(&curves).unwrap(),
        proven: true,
        before: solids(before),
        after: solids(after),
        origin: [0.; 3],
        axes: ([1., 0., 0.], [0., 1., 0.]),
        normal: [0., 0., 1.],
    }
}

#[test]
fn the_regions_of_one_step_share_its_room_for_comparing() {
    let plate = |height| block("part", [0.; 3], [10., 10., height]);
    let ground = ground(&plate(2.), &plate(5.));
    let step = Step {
        sketch: "",
        picks: Vec::new(),
        change: Change::Adds,
        new_body: false,
        offset: 0.,
        sweep: Sweep::Straight(Reach {
            forward: true,
            length: 5.,
        }),
    };
    let cells = &ground.cells.cells;
    let mut room = usize::MAX;
    assert_eq!(ground.deeper(&step, &cells[0], &mut room), Ok(true));
    let one = usize::MAX - room;
    // Enough for the first region and not for the second.
    let mut room = one + one / 2;
    assert_eq!(ground.deeper(&step, &cells[0], &mut room), Ok(true));
    assert_eq!(ground.deeper(&step, &cells[1], &mut room), Err(Stop::Work));
    assert_eq!(room, one / 2);
}

/// What a reader reports that isn't certain which states stand around step 2 of `ir`.
fn unproven_around(ir: &CadIr) -> Vec<(&'static str, String)> {
    const SCOPE: &str = "scope test:design:product-definition#1";
    const STREAM: &str = "Asset[Active]/Breps.BlobParts/BREP.1.smbh";
    let timeline = ir.design.scopes[0].roots[0].as_str();
    let mut out = Vec::new();
    for step in [feature_id(1), feature_id(2)] {
        out.push((
            "f3d/history.state-inferred",
            format!("{SCOPE}: the state after feature {step} is taken to be state 7 of {STREAM}: its parameter scope binds none of them."),
        ));
        // A gap that the reader filled.
        out.push((
            "f3d/history.state-inferred",
            format!("{SCOPE}: the states after features {step} are inferred: no timeline item joins the states of {STREAM} after state 1."),
        ));
        out.push((
            "f3d/history.state-tail-assumed",
            format!("{SCOPE}: no timeline position joins the states 8, 9 of {STREAM}, which it stores after state 7 of feature {step}. They are the states of scopes that the timeline does not list."),
        ));
    }
    for code in [
        "f3d/history.rollback-unread",
        "f3d/history.rollback-bound-unread",
    ] {
        out.push((
            code,
            format!("timeline {timeline}: rollback marker not read"),
        ));
    }
    out
}

/// The regions of the last step while the reader reports one such loss at a time.
fn all_unproven(ir: &CadIr) -> Vec<(String, Regions)> {
    unproven_around(ir)
        .into_iter()
        .map(|(code, text)| {
            let mut report = Report::default();
            report.push_coded(crate::Severity::Degraded, "history", code, text.clone());
            (text, regions_with(ir, report))
        })
        .collect()
}

#[test]
fn a_revolve_needs_states_the_file_itself_places() {
    let before = tube("part", [2., 6.], [0., 10.]);
    let after = tube("part", [2., 12.], [0., 10.]);
    let shapes = [[6., 0., 12., 10.], [14., 0., 16., 10.]];
    let ir = second_step(&shapes, spun(blind(TAU), join()), &before, &[after]);
    assert_eq!(regions(&ir).unwrap(), [FIRST]);
    for (text, found) in all_unproven(&ir) {
        let said = found.unwrap_err();
        assert!(said.contains(TODAY), "{text}: {said}");
    }
}

#[test]
fn material_farther_along_needs_states_the_file_itself_places() {
    let plate = |height| block("part", [0.; 3], [10., 10., height]);
    let step = extrude(1, Some(blind(5.)), join());
    let ir = second_step(&HALVES, step, &plate(2.), &[plate(5.)]);
    assert_eq!(regions(&ir).unwrap().len(), 2);
    for (text, found) in all_unproven(&ir) {
        let said = found.unwrap_err();
        assert!(said.contains("doesn't show for certain"), "{text}: {said}");
    }
}

#[test]
fn a_step_beside_placed_bodies_needs_states_the_file_itself_places() {
    let used = block("part", [20., 0., 0.], [26., 8., 5.]);
    let other = placed(block("other", [0.; 3], [10., 10., 5.]), 3.);
    let ir = step_between(
        &APART,
        extrude(1, Some(blind(5.)), new_body()),
        std::slice::from_ref(&other),
        &[other.clone(), used],
    );
    assert_eq!(regions(&ir).unwrap(), [SECOND]);
    for (text, found) in all_unproven(&ir) {
        let said = found.unwrap_err();
        assert!(said.contains(TODAY), "{text}: {said}");
    }
}

#[test]
fn a_body_not_read_beside_the_region_farther_along_is_named() {
    let plate = |height| block("part", [0.; 3], [10., 10., height]);
    let mut unread = block("other", [20., 0., 0.], [21., 1., 5.]);
    for surface in unread["surfaces"].as_array_mut().unwrap() {
        surface["geometry"] = json!({"kind": "solved", "value": {"kind": "unknown"}});
    }
    let step = Step {
        sketch: "",
        picks: Vec::new(),
        change: Change::Adds,
        new_body: false,
        offset: 0.,
        sweep: Sweep::Straight(Reach {
            forward: true,
            length: 5.,
        }),
    };
    let read = |after: &Value| {
        let ground = ground(&plate(2.), after);
        let mut room = usize::MAX;
        ground.deeper(&step, &ground.cells.cells[0], &mut room)
    };
    assert_eq!(read(&plate(5.)), Ok(true));
    assert_eq!(read(&together(&[plate(5.), unread])), Err(Stop::Unread));
}

#[test]
fn the_steps_of_a_design_share_one_limit() {
    let first = tube("first", [2., 6.], [0., 10.]);
    let second = tube("second", [8., 12.], [0., 4.]);
    let step = || spun(blind(TAU), new_body());
    let one = first_step(&BESIDE, step(), std::slice::from_ref(&first));
    // The least power of two that is enough for one step is less than two such steps take.
    let enough = (0..40)
        .map(|k| 1_usize.checked_shl(k).unwrap_or(usize::MAX))
        .find(|limit| within(*limit, || regions(&one)).is_ok())
        .unwrap();
    let two = design_only(
        vec![
            feature(1, "First", unnamed(step())),
            feature(2, "Second", unnamed(step())),
        ],
        vec![rectangles(1, &BESIDE)],
        None,
    );
    let states = [
        state(1, 1, std::slice::from_ref(&first)),
        state(2, 2, &[first, second]),
    ];
    let two = stored(&two, states.into_iter());
    assert_eq!(regions(&two).unwrap(), [SECOND]);
    let said = within(enough, || regions(&two)).unwrap_err();
    assert!(said.contains("would take too much work"), "{said}");
}

#[test]
fn an_extrude_that_the_limit_stops_farther_along_says_so() {
    let plate = |height| block("part", [0.; 3], [10., 10., height]);
    let step = extrude(1, Some(blind(5.)), join());
    let ir = second_step(&HALVES, step, &plate(2.), &[plate(5.)]);
    assert_eq!(regions(&ir).unwrap().len(), 2);
    let said = within(0, || regions(&ir)).unwrap_err();
    assert!(said.contains("would take too much work"), "{said}");
    // Next to its profile plane an extrude doesn't depend on that limit.
    let first = made(&APART, Some(&[plate(5.)]));
    assert_eq!(within(0, || regions(&first)).unwrap(), [FIRST]);
}

#[test]
fn an_axis_that_was_changed_afterwards_proves_nothing() {
    let after = [tube("part", [2., 6.], [0., 10.])];
    let mut step = spun(blind(TAU), new_body());
    let whole = first_step(&BESIDE, step.clone(), &after);
    assert_eq!(regions(&whole).unwrap(), [FIRST]);
    step["value"]["axis"]["after"] =
        json!([{"kind": "flip", "value": {"kind": "literal", "value": true}}]);
    let said = regions(&first_step(&BESIDE, step, &after)).unwrap_err();
    assert!(said.contains(TODAY), "{said}");
}

#[test]
fn material_farther_along_is_found_from_the_profile_on_and_the_way_the_extrude_runs() {
    // The plate over the first region grew from 2 to 5 away from the profile.
    for (reversed, offset, low, high) in [
        (true, 0., [-2., 0.], [-5., 0.]),
        (false, 10., [10., 12.], [10., 15.]),
        // The offset runs along the direction too.
        (true, 10., [-12., -10.], [-15., -10.]),
    ] {
        let plate = |[low, high]: [f64; 2]| block("part", [0., 0., low], [4., 10., high]);
        let mut step = extrude(1, Some(blind(5.)), join());
        step["value"]["direction"] = json!({"kind": "profile_normal",
            "reversed": {"kind": "literal", "value": reversed}});
        step["value"]["origin"] =
            json!({"kind": "offset", "value": {"kind": "literal", "value": offset}});
        let found = regions(&second_step(&HALVES, step, &plate(low), &[plate(high)])).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains(&103), "{found:?}");
    }
}

#[test]
fn an_intersection_farther_along_tells_what_it_left() {
    // The body starts in a gap above the sketch, and the step left the part over the second region.
    let before = block("part", [0., 0., 2.], [10., 10., 5.]);
    let after = [block("part", [4., 0., 2.], [10., 10., 5.])];
    let intersect = json!({"kind": "apply", "op": {"kind": "intersect"}});
    let step = extrude(1, Some(blind(5.)), intersect);
    let found = regions(&second_step(&HALVES, step, &before, &after)).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains(&111) && !found[0].contains(&103),
        "{found:?}"
    );
}

#[test]
fn a_changed_body_that_is_placed_mirrored_proves_nothing() {
    let mirrored = |mut body: Value| {
        body["bodies"][0]["transform"] =
            json!([[-1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]]);
        body
    };
    let used = || block("part", [20., 0., 0.], [26., 8., 5.]);
    let said = regions(&made(&APART, Some(&[mirrored(used())]))).unwrap_err();
    assert!(said.contains(TODAY), "{said}");
    // One that the step leaves alone doesn't matter.
    let other = mirrored(block("other", [0.; 3], [10., 10., 5.]));
    let ir = step_between(
        &APART,
        extrude(1, Some(blind(5.)), new_body()),
        std::slice::from_ref(&other),
        &[other.clone(), used()],
    );
    assert_eq!(regions(&ir).unwrap(), [SECOND]);
}
