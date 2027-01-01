use std::collections::BTreeSet;
use std::f64::consts::{PI, TAU};

use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::document::Design;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::CadIr;
use dutchman_skp::{
    Body, Cylinder, Document, Face, Instance, Limits, Outline, OutlineArc, Part, Point, Slab,
    Slabs, Wire,
};
use serde_json::{json, Value};

use super::super::{
    build, build_with, definition_id, minus, normal, with_rigid_placements, HISTORY_LEFT_OUT,
    HISTORY_WORKED_OUT, LINES_IN_SKETCHES,
};
use super::steps::{self, Curve};
use crate::Report;

const SIDES: usize = 24;
const UP: Point = [0.0, 0.0, 1.0];

type Flat = [f64; 2];

/// A rectangle from one corner to the other, counterclockwise.
fn rectangle([x, y]: Flat, [to_x, to_y]: Flat) -> Vec<Flat> {
    vec![[x, y], [to_x, y], [to_x, to_y], [x, to_y]]
}

fn at(height: f64, outline: &[Flat]) -> Vec<Point> {
    outline.iter().map(|&[x, y]| [x, y, height]).collect()
}

fn reversed(points: &[Point]) -> Vec<Point> {
    points.iter().rev().copied().collect()
}

fn face(outer: Vec<Point>) -> Face {
    Face {
        outer,
        ..Default::default()
    }
}

/// The upright sides over an outline, looking outward.
fn walls(outline: &[Flat], [low, high]: [f64; 2]) -> Vec<Face> {
    let (low, high) = (at(low, outline), at(high, outline));
    (0..outline.len())
        .map(|i| {
            let j = (i + 1) % outline.len();
            face(vec![low[i], low[j], high[j], high[i]])
        })
        .collect()
}

fn solid(faces: Vec<Face>, cylinders: Vec<Cylinder>) -> Body {
    Body {
        faces,
        cylinders,
        closed: true,
        ..Default::default()
    }
}

/// An outline pushed up from 0: the bottom, the top, and then the sides.
fn block(outline: &[Flat], height: f64) -> Vec<Face> {
    let mut faces = vec![face(reversed(&at(0.0, outline))), face(at(height, outline))];
    faces.extend(walls(outline, [0.0, height]));
    faces
}

/// A block 10 mm high with other blocks on it, each up to its own height.
fn stack(base: &[Flat], on_it: &[(Vec<Flat>, f64)]) -> Body {
    let mut faces = block(base, 10.0);
    for (outline, height) in on_it {
        faces[1].holes.push(reversed(&at(10.0, outline)));
        faces.push(face(at(*height, outline)));
        faces.extend(walls(outline, [10.0, *height]));
    }
    solid(faces, Vec::new())
}

fn circle([x, y]: Flat, radius: f64) -> Vec<Flat> {
    (0..SIDES)
        .map(|i| {
            let (sin, cos) = (TAU * i as f64 / SIDES as f64).sin_cos();
            [x + radius * cos, y + radius * sin]
        })
        .collect()
}

/// The cylinder that the sides over a circle stand for, which are the faces from `first` on.
fn cylinder([x, y]: Flat, (radius, height): (f64, f64), outward: bool, first: usize) -> Cylinder {
    let rim = circle([x, y], radius);
    Cylinder {
        radius,
        axis: UP,
        centers: [[x, y, 0.0], [x, y, height]],
        start: [1.0, 0.0, 0.0],
        sweep: TAU,
        outward,
        faces: (first..first + SIDES).collect(),
        rims: [at(0.0, &rim), at(height, &rim)],
        shared: [false; 2],
    }
}

/// Cuts a round hole through a block made with [`block`].
fn drill(body: &mut Body, center: Flat, (radius, height): (f64, f64)) {
    let rim = circle(center, radius);
    let hole = cylinder(center, (radius, height), false, body.faces.len());
    body.faces[0].holes.push(at(0.0, &rim));
    body.faces[1].holes.push(reversed(&at(height, &rim)));
    for mut side in walls(&rim, [0.0, height]) {
        side.outer.reverse();
        body.faces.push(side);
    }
    body.cylinders.push(hole);
}

/// A plate of 40 x 30 x 10 mm with two holes of radius 5.
fn plate() -> Body {
    let mut body = solid(block(&rectangle([0.0; 2], [40.0, 30.0]), 10.0), Vec::new());
    drill(&mut body, [10.0, 15.0], (5.0, 10.0));
    drill(&mut body, [30.0, 15.0], (5.0, 10.0));
    body
}

/// A tube 20 mm long, of radius 10 with a hole of radius 5.
fn tube() -> Body {
    let faces = block(&circle([0.0; 2], 10.0), 20.0);
    let mut body = solid(faces, vec![cylinder([0.0; 2], (10.0, 20.0), true, 2)]);
    drill(&mut body, [0.0; 2], (5.0, 20.0));
    body
}

/// The slabs of a body whose first two faces are its two ends, as those from [`block`] are. Every
/// ring that is an end of a full cylinder is a circle.
fn one_slab(body: &Body) -> Slabs {
    let (low, high) = (&body.faces[0], &body.faces[1]);
    let axis = normal(&high.outer).unwrap();
    let along = |at: Point| minus(at, [0.0; 3]).dot(axis);
    let outer = reversed(&low.outer);
    let holes: Vec<_> = low.holes.iter().map(|hole| reversed(hole)).collect();
    let mut arcs = Vec::new();
    for (ring, corners) in std::iter::once(&outer).chain(&holes).enumerate() {
        let full = body.cylinders.iter().filter(|round| round.sweep == TAU);
        for round in full.filter(|round| round.rims[0].contains(&corners[0])) {
            arcs.push(whole(ring, round.centers[0], round.radius));
        }
    }
    Slabs {
        axis: [axis.x, axis.y, axis.z],
        levels: vec![Slab {
            from: along(low.outer[0]),
            to: along(high.outer[0]),
            outlines: vec![Outline { outer, holes, arcs }],
        }],
    }
}

/// A circle that is all of a ring. Holes run clockwise.
fn whole(ring: usize, center: Point, radius: f64) -> OutlineArc {
    OutlineArc {
        ring,
        first: 0,
        count: SIDES,
        center,
        radius,
        sweep: if ring == 0 { TAU } else { -TAU },
    }
}

/// The body with the slabs the reader would give it.
fn with(slabs: Slabs, body: Body) -> Body {
    Body {
        slabs: Some(slabs),
        ..body
    }
}

/// The body with its one slab.
fn simple(body: Body) -> Body {
    with(one_slab(&body), body)
}

/// One level along Z with only straight sides.
fn level([from, to]: [f64; 2], outlines: &[Vec<Flat>]) -> Slab {
    let outlines = outlines.iter().map(|outline| Outline {
        outer: at(from, outline),
        holes: Vec::new(),
        arcs: Vec::new(),
    });
    Slab {
        from,
        to,
        outlines: outlines.collect(),
    }
}

/// The first strip of every cylinder, as when all of them were written.
fn firsts(body: &Body) -> BTreeSet<usize> {
    let firsts = body.cylinders.iter().map(|cylinder| cylinder.faces[0]);
    firsts.collect()
}

fn levels(levels: Vec<Slab>) -> Slabs {
    Slabs { axis: UP, levels }
}

fn document(body: Body) -> Document {
    Document {
        parts: vec![Part {
            name: "Part".to_owned(),
            bodies: vec![body],
            ..Default::default()
        }],
        root: Some(0),
        ..Default::default()
    }
}

/// These parts, each placed in the root or in an earlier placement.
fn nested(bodies: Vec<Body>, placements: &[(usize, Option<usize>)]) -> Document {
    let parts = bodies
        .into_iter()
        .map(|body| document(body).parts.remove(0));
    let instances = placements.iter().map(|&(part, parent)| Instance {
        part,
        parent,
        name: None,
        transform: [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 70.0, 0.0, 0.0, 1.0,
        ],
        layer: None,
        hidden: false,
        color: None,
        material: None,
        attributes: Vec::new(),
    });
    Document {
        parts: parts.collect(),
        instances: instances.collect(),
        ..Default::default()
    }
}

/// The body in one placement with these three columns, as it is after scales are taken out.
fn placed([x, y, z]: [Point; 3], body: Body) -> Document {
    let [[a, b, c], [d, e, f], [g, h, i]] = [x, y, z];
    let mut document = document(body);
    document.root = None;
    document.instances = vec![Instance {
        part: 0,
        parent: None,
        name: None,
        transform: [a, b, c, 0.0, d, e, f, 0.0, g, h, i, 0.0, 7.0, 8.0, 9.0, 1.0],
        layer: None,
        hidden: false,
        color: None,
        material: None,
        attributes: Vec::new(),
    }];
    with_rigid_placements(&document, &Limits::default()).unwrap()
}

/// The model with the history asked for, after the checks every decoded design goes through.
fn asked(document: &Document) -> (CadIr, Report) {
    let (ir, _, report) = asked_with_plain(document);
    (ir, report)
}

/// Likewise, and the design as it is without a history.
fn asked_with_plain(document: &Document) -> (CadIr, Option<Design>, Report) {
    let mut report = Report::default();
    let (ir, plain) = build_with(document, true, &mut report).unwrap();
    let mut checked = ir.clone();
    crate::decode::check_design(&mut checked, &mut Report::default()).unwrap();
    assert_eq!(checked.geometry.bodies.len(), ir.geometry.bodies.len());
    assert_eq!(checked.design.features.len(), ir.design.features.len());
    assert!(ir
        .geometry
        .bodies
        .iter()
        .all(|body| body.kind == BodyKind::Solid));
    (ir, plain, report)
}

fn notes(report: &Report, code: &str) -> usize {
    let losses = report.losses().iter();
    losses
        .filter(|loss| loss.code.as_deref() == Some(code))
        .count()
}

/// What each extrusion does with its body, where its sketch is, and how deep it goes, as the
/// writers get it.
fn extrusions(ir: &CadIr) -> Vec<(String, f64, f64)> {
    let (model, written) = crate::design_history::project(ir, &mut Report::default()).unwrap();
    assert_eq!(written.unprojected, 0, "{model}");
    let mut rows = model["features"].as_array().unwrap().clone();
    rows.sort_by_key(|row| row["ordinal"].as_u64().unwrap());
    let sketch_at = |id: &Value| {
        let sketches = model["sketches"].as_array().unwrap();
        let sketch = sketches.iter().find(|row| row["id"] == *id).unwrap();
        let frame = &sketch["placement"]["frame"];
        ["x", "y", "z"]
            .iter()
            .map(|axis| {
                frame["origin"][axis].as_f64().unwrap() * frame["normal"][axis].as_f64().unwrap()
            })
            .sum::<f64>()
    };
    // The design's own rows say which sketch belongs to which extrusion. Those of drawn lines
    // belong to none.
    let mut sketches = design(ir, "sketches");
    sketches.retain(|row| row["id"].as_str().unwrap().starts_with("skp:design:"));
    let made: Vec<_> = rows
        .iter()
        .filter(|row| row["definition"]["value"]["kind"] == "extrude")
        .collect();
    assert_eq!(made.len(), sketches.len());
    made.iter()
        .map(|row| {
            let step = &row["definition"]["value"]["value"];
            let sketch = sketches.iter().find(|sketch| sketch["owner"] == row["id"]);
            let sketch = sketch.unwrap();
            let depth = &step["extent"]["side"]["termination"]["length"];
            (
                step["op"].as_str().unwrap().to_owned(),
                sketch_at(&sketch["id"]),
                depth.as_f64().unwrap(),
            )
        })
        .collect()
}

/// The rows of one list of the design, in order of their ids.
fn design(ir: &CadIr, list: &str) -> Vec<Value> {
    let wire = crate::ir_wire::to_value(ir).unwrap();
    wire["design"][list].as_array().cloned().unwrap_or_default()
}

/// How many curves of each kind the sketches have: lines, arcs, and circles.
fn curves(ir: &CadIr) -> [usize; 3] {
    let rows = design(ir, "sketch_entities");
    ["line", "arc", "circle"].map(|kind| {
        let of_kind = |row: &&Value| row["definition"]["value"]["kind"] == kind;
        rows.iter().filter(of_kind).count()
    })
}

fn radii(ir: &CadIr) -> Vec<f64> {
    let rows = design(ir, "parameters");
    let values = rows.iter().map(|row| row["value"]["value"].as_f64());
    values.collect::<Option<_>>().unwrap()
}

fn step(op: &str, from: f64, depth: f64) -> (String, f64, f64) {
    (op.to_owned(), from, depth)
}

#[test]
fn a_plate_with_holes_is_one_sketch_and_one_extrusion() {
    let (ir, report) = asked(&document(simple(plate())));
    assert_eq!(extrusions(&ir), [step("new_body", 0.0, 10.0)]);
    assert_eq!(curves(&ir), [4, 0, 2]);
    assert_eq!(radii(&ir), [5.0, 5.0]);
    assert_eq!(design(&ir, "sketch_constraints").len(), 2);
    let features = design(&ir, "features");
    let picks = &features[0]["definition"]["operation"]["value"]["profile"]["picks"]["value"];
    assert_eq!(picks.as_array().unwrap().len(), 1);
    let holes = &picks[0]["target"]["value"]["region"]["holes"];
    assert_eq!(holes.as_array().unwrap().len(), 2);
    assert_eq!(notes(&report, HISTORY_WORKED_OUT), 1);
    assert_eq!(notes(&report, HISTORY_LEFT_OUT), 0);
}

#[test]
fn a_tube_is_two_circles() {
    let (ir, _) = asked(&document(simple(tube())));
    assert_eq!(extrusions(&ir), [step("new_body", 0.0, 20.0)]);
    assert_eq!(curves(&ir), [0, 0, 2]);
    let mut radii = radii(&ir);
    radii.sort_by(f64::total_cmp);
    assert_eq!(radii, [5.0, 10.0]);
}

#[test]
fn a_step_is_joined_to_the_block_under_it() {
    let base = rectangle([0.0; 2], [40.0, 30.0]);
    let upper = rectangle([5.0, 5.0], [20.0, 25.0]);
    let body = stack(&base, &[(upper.clone(), 18.0)]);
    let slabs = levels(vec![
        level([0.0, 10.0], &[base]),
        level([10.0, 18.0], &[upper]),
    ]);
    let (ir, _) = asked(&document(with(slabs, body)));
    let steps = [step("new_body", 0.0, 10.0), step("join", 10.0, 8.0)];
    assert_eq!(extrusions(&ir), steps);
    assert_eq!(curves(&ir), [8, 0, 0]);
    // The second step joins every body there is, as writers can't read a named one without a stored
    // state before the step.
    let features = design(&ir, "features");
    let output = |at: usize| &features[at]["definition"]["operation"]["value"]["output"]["boolean"];
    assert_eq!(output(0), &json!({"kind": "new_body"}));
    let joined = json!({"kind": "apply", "op": {"kind": "join"}, "targets": {"kind": "all"}});
    assert_eq!(output(1), &joined);
}

/// A block of 40 x 30 x 10 mm with a smaller one on it, `along` X from the origin.
fn two_levels(along: f64) -> Body {
    let base = rectangle([along, 0.0], [along + 40.0, 30.0]);
    let upper = rectangle([along + 5.0, 5.0], [along + 20.0, 25.0]);
    let body = stack(&base, &[(upper.clone(), 18.0)]);
    let slabs = levels(vec![
        level([0.0, 10.0], &[base]),
        level([10.0, 18.0], &[upper]),
    ]);
    with(slabs, body)
}

#[test]
fn a_body_with_levels_comes_before_the_others_of_its_part() {
    // The two bodies share a side, so a join after both are there would make them one.
    let beside = solid(
        block(&rectangle([40.0, 0.0], [60.0, 30.0]), 7.0),
        Vec::new(),
    );
    let mut document = document(simple(beside));
    document.parts[0].bodies.push(two_levels(0.0));
    let (ir, report) = asked(&document);
    let steps = [
        step("new_body", 0.0, 10.0),
        step("join", 10.0, 8.0),
        step("new_body", 0.0, 7.0),
    ];
    assert_eq!(extrusions(&ir), steps);
    assert_eq!(notes(&report, HISTORY_WORKED_OUT), 1);

    // Each stored body is still named after the step that makes it.
    let makers = |at: usize| {
        let body = EntityRef::Body(ir.model.product_definitions[0].bodies[at].clone());
        match &ir.design.names.entries()[&body].name {
            Some(TopoName::Generated { feature, .. }) => feature.as_str().to_owned(),
            _ => panic!("the body has a maker"),
        }
    };
    let [Container::Ordered { members, .. }] = ir.design.containers.as_slice() else {
        panic!("the part has one timeline");
    };
    let is = |at: usize, maker: String| match &members[at] {
        Member::Feature(feature) => feature.as_str() == maker,
        _ => false,
    };
    assert!(is(2, makers(0)));
    assert!(is(0, makers(1)));
}

#[test]
fn a_part_with_two_bodies_with_levels_keeps_its_shape() {
    let mut document = document(two_levels(0.0));
    document.parts[0].bodies.push(two_levels(40.0));
    let without = build(&document, &mut Report::default()).unwrap();
    let (ir, plain, report) = asked_with_plain(&document);
    assert!(plain.is_none());
    assert_eq!(ir.design, without.design);
    assert_eq!(ir.geometry, without.geometry);
    assert_eq!(notes(&report, HISTORY_WORKED_OUT), 0);
    assert_eq!(notes(&report, HISTORY_LEFT_OUT), 1);
}

/// A block with two towers of the same height, and their outlines.
fn towers() -> (Body, Vec<Flat>, [Vec<Flat>; 2]) {
    let base = rectangle([0.0; 2], [40.0, 30.0]);
    let both = [
        rectangle([5.0, 5.0], [15.0, 25.0]),
        rectangle([25.0, 5.0], [35.0, 25.0]),
    ];
    let body = stack(&base, &both.clone().map(|outline| (outline, 18.0)));
    (body, base, both)
}

#[test]
fn two_towers_are_two_outlines_of_one_sketch() {
    let (body, base, both) = towers();
    let slabs = levels(vec![
        level([0.0, 10.0], &[base]),
        level([10.0, 18.0], &both),
    ]);
    let (ir, _) = asked(&document(with(slabs, body)));
    let steps = [step("new_body", 0.0, 10.0), step("join", 10.0, 8.0)];
    assert_eq!(extrusions(&ir), steps);
    let features = design(&ir, "features");
    let picks = &features[1]["definition"]["operation"]["value"]["profile"]["picks"]["value"];
    assert_eq!(picks.as_array().unwrap().len(), 2);
}

#[test]
fn a_table_starts_with_its_top_and_not_with_its_legs() {
    let (mut body, base, both) = towers();
    // Half a turn about X puts the towers below the block.
    for face in &mut body.faces {
        for at in face.outer.iter_mut().chain(face.holes.iter_mut().flatten()) {
            *at = [at[0], -at[1], -at[2]];
        }
    }
    let turned = |outline: Vec<Flat>| -> Vec<Flat> {
        outline.into_iter().rev().map(|[x, y]| [x, -y]).collect()
    };
    let slabs = levels(vec![
        level([-18.0, -10.0], &both.map(turned)),
        level([-10.0, 0.0], &[turned(base)]),
    ]);
    let (ir, _) = asked(&document(with(slabs, body)));
    let steps = [step("new_body", -10.0, 10.0), step("join", -18.0, 8.0)];
    assert_eq!(extrusions(&ir), steps);
}

#[test]
fn a_turned_and_a_mirrored_placement_have_the_same_history() {
    let turned = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], UP];
    let mirrored = [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], UP];
    for columns in [turned, mirrored] {
        let (ir, report) = asked(&placed(columns, simple(plate())));
        assert_eq!(ir.model.occurrences.len(), 1);
        assert_eq!(extrusions(&ir), [step("new_body", 0.0, 10.0)]);
        assert_eq!(curves(&ir), [4, 0, 2]);
        assert_eq!(radii(&ir), [5.0, 5.0]);
        assert_eq!(notes(&report, HISTORY_WORKED_OUT), 1);
        // The history is that of the part, and not of the whole file.
        let made = |scope: &&DesignScope| !scope.roots.is_empty();
        let made: Vec<_> = ir.design.scopes.iter().filter(made).collect();
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].definition, definition_id(1));
    }
}

#[test]
fn a_part_that_lies_on_its_side_has_a_sketch_across_it() {
    let mut body = solid(
        block(&rectangle([1.0, 2.0], [41.0, 32.0]), 10.0),
        Vec::new(),
    );
    for face in &mut body.faces {
        for at in &mut face.outer {
            let [x, y, z] = *at;
            *at = [z + 3.0, x, y];
        }
    }
    let (ir, _) = asked(&document(simple(body)));
    assert_eq!(extrusions(&ir), [step("new_body", 3.0, 10.0)]);
}

#[test]
fn wrong_slabs_leave_the_stored_shape_alone() {
    let without = build(&document(plate()), &mut Report::default()).unwrap();
    let wrong: [fn(&mut Slabs); 11] = [
        |slabs| slabs.levels[0].to += 0.01,
        |slabs| slabs.levels[0].from -= 1.0,
        |slabs| slabs.levels[0].to = f64::NAN,
        |slabs| {
            slabs.levels[0].outlines[0].holes.clear();
            slabs.levels[0].outlines[0].arcs.clear();
        },
        |slabs| slabs.levels[0].outlines[0].outer[0][2] += 0.1,
        |slabs| {
            let twice = slabs.levels[0].outlines[0].holes[0][0];
            slabs.levels[0].outlines[0].holes[0].insert(0, twice);
        },
        |slabs| slabs.levels.clear(),
        // The stored holes are round, so straight sides are not the same shape.
        |slabs| slabs.levels[0].outlines[0].arcs.clear(),
        |slabs| slabs.levels[0].outlines[0].arcs[0].radius += 0.01,
        |slabs| slabs.levels[0].outlines[0].arcs[0].first = SIDES,
        |slabs| slabs.levels[0].outlines[0].arcs[0].ring = 3,
    ];
    for change in wrong {
        let mut slabs = one_slab(&plate());
        change(&mut slabs);
        let (ir, plain, report) = asked_with_plain(&document(with(slabs, plate())));
        assert!(plain.is_none());
        assert_eq!(ir.design, without.design);
        assert_eq!(ir.geometry, without.geometry);
        assert_eq!(notes(&report, HISTORY_WORKED_OUT), 0);
        assert_eq!(notes(&report, HISTORY_LEFT_OUT), 1);
    }
}

#[test]
fn a_part_has_a_history_for_all_its_bodies_or_none() {
    let mut document = document(simple(plate()));
    let other = solid(
        block(&rectangle([50.0, 0.0], [60.0, 10.0]), 10.0),
        Vec::new(),
    );
    document.parts[0].bodies.push(simple(other.clone()));
    let (ir, _) = asked(&document);
    let steps = [step("new_body", 0.0, 10.0), step("new_body", 0.0, 10.0)];
    assert_eq!(extrusions(&ir), steps);

    document.parts[0].bodies[1] = other;
    let (ir, report) = asked(&document);
    assert!(ir.design.features.is_empty());
    assert_eq!(notes(&report, HISTORY_LEFT_OUT), 1);
}

#[test]
fn there_is_no_history_unless_it_is_asked_for() {
    let mut report = Report::default();
    let document = document(simple(plate()));
    let (ir, plain) = build_with(&document, false, &mut report).unwrap();
    assert!(plain.is_none());
    assert!(ir.design.features.is_empty());
    assert_eq!(notes(&report, HISTORY_WORKED_OUT), 0);
    assert_eq!(notes(&report, HISTORY_LEFT_OUT), 0);
}

/// A part with a history and a line drawn above it.
fn with_a_line() -> Document {
    let mut document = document(simple(plate()));
    document.parts[0].wires.push(Wire {
        points: vec![[0.0, 0.0, 20.0], [40.0, 0.0, 20.0]],
        ..Default::default()
    });
    document
}

#[test]
fn a_part_with_a_drawn_line_has_its_sketch_and_its_history_in_one_scope() {
    let document = with_a_line();
    let (ir, plain, report) = asked_with_plain(&document);
    assert_eq!(extrusions(&ir), [step("new_body", 0.0, 10.0)]);
    // The line itself, and the four sides and two holes of the plate.
    assert_eq!(curves(&ir), [5, 0, 2]);
    assert_eq!(notes(&report, HISTORY_WORKED_OUT), 1);
    assert_eq!(notes(&report, LINES_IN_SKETCHES), 1);

    let features = &ir.design.features;
    assert_eq!(features.len(), 2);
    let is_drawn = |operation: &FeatureOperation| matches!(operation, FeatureOperation::Sketch(_));
    let find = |drawn: bool| {
        let mut found = features.iter();
        let feature = found.find(|row| is_drawn(&row.definition.operation) == drawn);
        Member::Feature(feature.unwrap().id.clone())
    };
    let (line, extrusion) = (find(true), find(false));
    let [Container::Ordered {
        members, rollback, ..
    }] = ir.design.containers.as_slice()
    else {
        panic!("one timeline holds both");
    };
    assert_eq!(*members, [line, extrusion.clone()]);
    assert!(matches!(rollback, Some(Rollback::End)));
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("the part has one scope");
    };
    assert_eq!(scope.current.len(), 1);
    assert_eq!(scope.current[0].at, Position::After(extrusion));
    assert_eq!(scope.current[0].bodies.len(), 1);

    // No two things have the same id.
    let mut ids = Vec::new();
    for list in ["features", "sketches", "sketch_entities", "parameters"] {
        let rows = design(&ir, list);
        ids.extend(
            rows.iter()
                .map(|row| row["id"].as_str().unwrap().to_owned()),
        );
    }
    assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());

    // Without the history, it is what every other preset gives.
    let without = build(&document, &mut Report::default()).unwrap();
    assert_eq!(plain, Some(without.design));
}

#[test]
fn a_drawn_line_does_not_change_the_history_of_another_part() {
    let mut document = nested(vec![simple(plate()), tube()], &[(0, None), (1, None)]);
    document.parts[1].wires = with_a_line().parts.remove(0).wires;
    let (ir, report) = asked(&document);
    assert_eq!(extrusions(&ir), [step("new_body", 0.0, 10.0)]);
    let kinds = ir.design.containers.iter();
    let ordered = kinds.filter(|row| matches!(row, Container::Ordered { .. }));
    assert_eq!(ordered.count(), 1);
    // The extrusion, the line, and the stored body of the tube.
    assert_eq!(ir.design.features.len(), 3);
    assert_eq!(notes(&report, HISTORY_WORKED_OUT), 1);
    assert_eq!(notes(&report, HISTORY_LEFT_OUT), 1);
}

#[test]
fn a_body_that_kept_its_flat_strips_is_drawn_with_lines() {
    let body = plate();
    let slabs = one_slab(&body);
    let count = |written: &[usize]| {
        let plan = steps::plan(&body, &slabs, &written.iter().copied().collect())?;
        let rings = plan.steps[0].regions[0].rings.iter();
        Some(rings.map(Vec::len).collect::<Vec<_>>())
    };
    // The strips of the first hole come after the two ends and the four sides.
    let (first, second) = (6, 6 + SIDES);
    assert_eq!(count(&[]), Some(vec![4, SIDES, SIDES]));
    assert_eq!(count(&[first, second]), Some(vec![4, 1, 1]));
    assert_eq!(count(&[first]), Some(vec![4, 1, SIDES]));
    assert_eq!(count(&[second]), Some(vec![4, SIDES, 1]));
    // No cylinder starts there.
    assert_eq!(count(&[first + 1]), None);
}

#[test]
fn a_rounded_corner_is_an_arc_between_its_lines() {
    // A quarter circle of radius 5 in place of one corner, in six sides.
    let mut outline = vec![[0.0, 0.0], [40.0, 0.0]];
    outline.extend((0..=6).map(|i| {
        let (sin, cos) = (PI / 2.0 * f64::from(i) / 6.0).sin_cos();
        [35.0 + 5.0 * cos, 25.0 + 5.0 * sin]
    }));
    outline.push([0.0, 30.0]);
    let rim: Vec<Flat> = outline[2..9].to_vec();
    let edge = Cylinder {
        sweep: PI / 2.0,
        faces: (4..10).collect(),
        rims: [at(0.0, &rim), at(10.0, &rim)],
        ..cylinder([35.0, 25.0], (5.0, 10.0), true, 0)
    };
    let body = solid(block(&outline, 10.0), vec![edge]);
    let mut slabs = one_slab(&body);
    slabs.levels[0].outlines[0].arcs.push(OutlineArc {
        first: 2,
        count: 7,
        sweep: PI / 2.0,
        ..whole(0, [35.0, 25.0, 0.0], 5.0)
    });
    let plan = steps::plan(&body, &slabs, &firsts(&body)).unwrap();
    let ring = &plan.steps[0].regions[0].rings[0];
    assert_eq!(ring.len(), 5);
    let arcs: Vec<_> = ring
        .iter()
        .filter_map(|curve| match *curve {
            Curve::Arc { from, to, .. } => Some(to - from),
            _ => None,
        })
        .collect();
    assert_eq!(arcs.len(), 1);
    assert!((arcs[0] - PI / 2.0).abs() < 1e-9);

    // The writers find the ring closed.
    let (ir, _) = asked(&document(with(slabs.clone(), body.clone())));
    assert_eq!(extrusions(&ir), [step("new_body", 0.0, 10.0)]);
    assert_eq!(curves(&ir), [4, 1, 0]);

    // They would not with this gap between the arc and its lines, though it is within what makes
    // two corners one.
    slabs.levels[0].outlines[0].arcs[0].radius += 3e-7;
    assert!(steps::plan(&body, &slabs, &firsts(&body)).is_none());
}

#[test]
fn pieces_that_do_not_touch_have_no_order() {
    let (one, two) = (
        rectangle([0.0; 2], [10.0, 10.0]),
        rectangle([20.0, 0.0], [30.0, 10.0]),
    );
    let mut faces = block(&one, 10.0);
    let mut above = block(&two, 5.0);
    for at in above.iter_mut().flat_map(|face| &mut face.outer) {
        at[2] += 10.0;
    }
    faces.extend(above);
    let body = solid(faces, Vec::new());
    let slabs = levels(vec![
        level([0.0, 10.0], &[one]),
        level([10.0, 15.0], &[two]),
    ]);
    assert!(steps::plan(&body, &slabs, &BTreeSet::new()).is_none());
}

#[test]
fn half_a_disk_is_an_arc_and_a_line() {
    // All corners are on the arc, and the last side is not.
    let outline: Vec<Flat> = (0..=12)
        .map(|i| {
            let (sin, cos) = (PI * f64::from(i) / 12.0).sin_cos();
            [10.0 * cos, 10.0 * sin]
        })
        .collect();
    let edge = Cylinder {
        sweep: PI,
        faces: (2..14).collect(),
        rims: [at(0.0, &outline), at(5.0, &outline)],
        ..cylinder([0.0; 2], (10.0, 5.0), true, 0)
    };
    let body = solid(block(&outline, 5.0), vec![edge]);
    let mut slabs = one_slab(&body);
    slabs.levels[0].outlines[0].arcs.push(OutlineArc {
        count: 13,
        sweep: PI,
        ..whole(0, [0.0; 3], 10.0)
    });
    let plan = steps::plan(&body, &slabs, &firsts(&body)).unwrap();
    let ring = &plan.steps[0].regions[0].rings[0];
    assert_eq!(ring.len(), 2);
    let lines = ring
        .iter()
        .filter(|curve| matches!(curve, Curve::Line { .. }));
    assert_eq!(lines.count(), 1);
    assert!(ring.iter().any(|curve| match *curve {
        Curve::Arc { from, to, .. } => (to - from - PI).abs() < 1e-9,
        _ => false,
    }));
}

#[test]
fn a_hole_through_two_levels_is_a_circle_in_both() {
    let base = rectangle([0.0; 2], [40.0, 30.0]);
    let upper = rectangle([5.0, 5.0], [20.0, 25.0]);
    let mut body = stack(&base, &[(upper.clone(), 18.0)]);
    drill(&mut body, [12.0, 15.0], (5.0, 18.0));
    // It comes out at the top of the upper block, which is the first face after the lower one.
    let end = body.faces[1].holes.pop().unwrap();
    body.faces[6].holes.push(end);
    let rim = circle([12.0, 15.0], 5.0);
    let mut both = vec![level([0.0, 10.0], &[base]), level([10.0, 18.0], &[upper])];
    for slab in &mut both {
        let outline = &mut slab.outlines[0];
        outline.holes.push(reversed(&at(slab.from, &rim)));
        outline.arcs.push(whole(1, [12.0, 15.0, slab.from], 5.0));
    }
    let slabs = levels(both);
    let (ir, _) = asked(&document(with(slabs, body)));
    let steps = [step("new_body", 0.0, 10.0), step("join", 10.0, 8.0)];
    assert_eq!(extrusions(&ir), steps);
    assert_eq!(curves(&ir), [8, 0, 2]);
    assert_eq!(radii(&ir), [5.0, 5.0]);
}

#[test]
fn an_island_in_a_hole_is_an_outline_of_its_own() {
    let base = rectangle([0.0; 2], [40.0, 30.0]);
    let wall = rectangle([5.0, 5.0], [35.0, 25.0]);
    let inside = rectangle([10.0, 10.0], [30.0, 20.0]);
    let island = rectangle([15.0, 12.0], [25.0, 18.0]);
    let mut body = stack(&base, &[(wall.clone(), 18.0)]);
    body.faces[6].holes.push(reversed(&at(18.0, &inside)));
    for mut side in walls(&inside, [10.0, 18.0]) {
        side.outer.reverse();
        body.faces.push(side);
    }
    let mut floor = face(at(10.0, &inside));
    floor.holes.push(reversed(&at(10.0, &island)));
    body.faces.push(floor);
    body.faces.push(face(at(18.0, &island)));
    body.faces.extend(walls(&island, [10.0, 18.0]));

    let mut upper = level([10.0, 18.0], &[wall, island]);
    upper.outlines[0].holes.push(reversed(&at(10.0, &inside)));
    let slabs = levels(vec![level([0.0, 10.0], &[base]), upper]);
    let (ir, _) = asked(&document(with(slabs, body)));
    let steps = [step("new_body", 0.0, 10.0), step("join", 10.0, 8.0)];
    assert_eq!(extrusions(&ir), steps);
    let features = design(&ir, "features");
    let picks = &features[1]["definition"]["operation"]["value"]["profile"]["picks"]["value"];
    let holes = |at: usize| {
        let region = &picks[at]["target"]["value"]["region"];
        region["holes"].as_array().unwrap().len()
    };
    assert_eq!([holes(0), holes(1)], [1, 0]);
}

#[test]
fn nested_parts_without_a_history_have_their_bodies_stored() {
    let other = || solid(block(&rectangle([0.0; 2], [5.0, 5.0]), 5.0), Vec::new());
    let once = [(0, None), (1, Some(0))];
    let in_both = [(0, None), (1, None), (2, Some(0)), (2, Some(1))];
    let once = nested(vec![simple(plate()), other()], &once);
    let in_both = nested(vec![simple(plate()), simple(tube()), other()], &in_both);
    for (document, parts) in [(once, 2), (in_both, 3)] {
        let (ir, report) = asked(&document);
        // The design itself only places the parts, and has a scope that says no more.
        assert_eq!(ir.design.scopes.len(), parts + 1);
        for scope in ir
            .design
            .scopes
            .iter()
            .filter(|scope| !scope.roots.is_empty())
        {
            assert_eq!(scope.current.len(), 1);
            assert_eq!(scope.current[0].bodies.len(), 1);
            assert!(scope.unproduced.is_empty());
            assert!(scope.unstated.is_none());
        }
        let features = ir.design.features.iter();
        let stored = features.filter(|feature| {
            let operation = &feature.definition.operation;
            matches!(operation, FeatureOperation::Stored { .. })
        });
        assert_eq!(stored.count(), 1);
        assert_eq!(notes(&report, HISTORY_WORKED_OUT), 1);
        assert_eq!(notes(&report, HISTORY_LEFT_OUT), 1);
    }
}

#[test]
fn a_nested_part_with_a_history_has_a_scope_of_its_own() {
    let bodies = vec![simple(plate()), simple(tube())];
    let (ir, _) = asked(&nested(bodies, &[(0, None), (1, Some(0))]));
    assert_eq!(ir.design.scopes.len(), 3);
    for scope in ir
        .design
        .scopes
        .iter()
        .filter(|scope| !scope.roots.is_empty())
    {
        assert_eq!(scope.current[0].bodies.len(), 1);
        assert!(scope.unproduced.is_empty());
        assert!(scope.unstated.is_none());
    }
}

#[test]
fn a_history_that_fails_the_checks_leaves_the_shape_its_tag_and_its_lines() {
    let mut document = with_a_line();
    document.parts[0].bodies[0].layer = Some("Plates".to_owned());
    let (mut ir, plain, mut report) = asked_with_plain(&document);
    let plain = plain.unwrap();
    let policy = crate::decode::policy();

    let (mut kept, mut said) = (ir.clone(), report.clone());
    crate::decode::check_worked_out(&mut kept, plain.clone(), &mut said, &policy, 0).unwrap();
    assert_eq!(kept.design.features, ir.design.features);
    assert_eq!(notes(&said, HISTORY_WORKED_OUT), 1);
    assert_eq!(notes(&said, HISTORY_LEFT_OUT), 0);

    // Now the body of the part belongs to no state.
    let faces = ir.geometry.faces.len();
    ir.design.scopes[0].current.clear();
    crate::decode::check_worked_out(&mut ir, plain.clone(), &mut report, &policy, 0).unwrap();
    assert_eq!(ir.design.features, plain.features);
    assert_eq!(curves(&ir), [1, 0, 0]);
    assert_eq!(ir.geometry.faces.len(), faces);
    assert_eq!(ir.model.presentation_layers.len(), 1);
    assert_eq!(notes(&report, HISTORY_WORKED_OUT), 0);
    assert_eq!(notes(&report, HISTORY_LEFT_OUT), 1);
    assert_eq!(notes(&report, LINES_IN_SKETCHES), 1);
}

/// An outline with this many corners.
fn many(corners: usize) -> Vec<Flat> {
    (0..corners).map(|i| [i as f64, (i % 2) as f64]).collect()
}

#[test]
fn the_sides_of_a_body_are_bounded() {
    let slabs = |corners| levels(vec![level([0.0, 1.0], &[many(corners)])]);
    assert_eq!(steps::sides(&slabs(500)), Some(500));
    assert_eq!(steps::sides(&slabs(501)), None);
}

#[test]
fn bodies_that_fail_count_toward_the_bound_for_the_file() {
    // These slabs enclose another volume than the body does.
    let wrong = levels(vec![level([0.0, 1.0], &[many(500)])]);
    let other = solid(block(&rectangle([0.0; 2], [5.0, 5.0]), 5.0), Vec::new());
    // 200 bodies with 500 sides each use up all there is.
    for (count, with_history) in [(199, 1), (200, 0)] {
        let mut bodies = vec![with(wrong.clone(), other.clone()); count];
        bodies.push(simple(plate()));
        let placements: Vec<_> = (0..bodies.len()).map(|part| (part, None)).collect();
        let (_, report) = asked(&nested(bodies, &placements));
        assert_eq!(notes(&report, HISTORY_WORKED_OUT), with_history);
        assert_eq!(notes(&report, HISTORY_LEFT_OUT), 1);
    }
}
