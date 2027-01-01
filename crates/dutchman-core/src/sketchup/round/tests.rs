use std::f64::consts::FRAC_PI_2;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::VertexId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{BodyKind, Coedge, Sense};
use cadmpeg_ir::CadIr;
use cadmpeg_measure::value::{Quantity, Reading};
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};
use dutchman_skp::{Body, Cavity, Cone, Document, Instance, Limits, Part};

use super::super::{build, with_rigid_placements, ROUND_FACES};
use super::*;
use crate::Report;

const RED: [u8; 4] = [255, 0, 0, 255];
pub(in crate::sketchup) const SIDES: usize = 24;

pub(in crate::sketchup) fn flat(outer: Vec<Point>, holes: Vec<Vec<Point>>) -> Face {
    Face {
        outer,
        holes,
        ..Default::default()
    }
}

pub(in crate::sketchup) fn reversed(points: &[Point]) -> Vec<Point> {
    points.iter().rev().copied().collect()
}

/// A cylinder standing on `base`, whose strips are the faces from number `first` on.
pub(in crate::sketchup) fn upright(
    base: Point,
    (radius, height): (f64, f64),
    (from, sweep): (f64, f64),
    outward: bool,
    first: usize,
) -> Cylinder {
    let full = sweep == TAU;
    let count = if full { SIDES } else { SIDES / 4 };
    let corners = if full { count } else { count + 1 };
    let [x, y, z] = base;
    let rim = |z: f64| -> Vec<Point> {
        (0..corners)
            .map(|i| {
                let (sin, cos) = (from + sweep * i as f64 / count as f64).sin_cos();
                [x + radius * cos, y + radius * sin, z]
            })
            .collect()
    };
    Cylinder {
        radius,
        axis: [0.0, 0.0, 1.0],
        centers: [base, [x, y, z + height]],
        start: [from.cos(), from.sin(), 0.0],
        sweep,
        outward,
        faces: (first..first + count).collect(),
        rims: [rim(z), rim(z + height)],
        shared: [false; 2],
    }
}

/// The flat strips a cylinder stands for.
pub(in crate::sketchup) fn strips(cylinder: &Cylinder) -> Vec<Face> {
    let [low, high] = &cylinder.rims;
    (0..cylinder.faces.len())
        .map(|i| {
            let j = (i + 1) % low.len();
            let mut outer = vec![low[i], low[j], high[j], high[i]];
            if !cylinder.outward {
                outer.reverse();
            }
            flat(outer, Vec::new())
        })
        .collect()
}

pub(in crate::sketchup) fn solid(faces: Vec<Face>, cylinders: Vec<Cylinder>) -> Body {
    Body {
        faces,
        cylinders,
        closed: true,
        ..Default::default()
    }
}

/// A round bar of radius 10 and height 20: bottom, top, and then the strips.
fn rod() -> Body {
    let cylinder = upright([0.0; 3], (10.0, 20.0), (0.0, TAU), true, 2);
    let [low, high] = &cylinder.rims;
    let mut faces = vec![
        flat(reversed(low), Vec::new()),
        flat(high.clone(), Vec::new()),
    ];
    faces.extend(strips(&cylinder));
    solid(faces, vec![cylinder])
}

/// The bottom, the top, and the four sides of a block of 40 x 30 x 10 mm.
pub(in crate::sketchup) fn block() -> Vec<Face> {
    let outline =
        |z: f64| [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]].map(|[x, y]| [x, y, z]);
    let (low, high) = (outline(0.0), outline(10.0));
    let mut faces = vec![
        flat(reversed(&low), Vec::new()),
        flat(high.to_vec(), Vec::new()),
    ];
    for i in 0..4 {
        let j = (i + 1) % 4;
        faces.push(flat(vec![low[i], low[j], high[j], high[i]], Vec::new()));
    }
    faces
}

/// The block with a through hole of radius 5 at each place.
fn drilled(places: &[[f64; 2]]) -> Body {
    let mut faces = block();
    let mut cylinders = Vec::new();
    for &[x, y] in places {
        let hole = upright([x, y, 0.0], (5.0, 10.0), (0.0, TAU), false, faces.len());
        let [low, high] = &hole.rims;
        faces[0].holes.push(low.clone());
        faces[1].holes.push(reversed(high));
        faces.extend(strips(&hole));
        cylinders.push(hole);
    }
    solid(faces, cylinders)
}

/// The block with a radius of 5 mm on one of its upright edges.
fn rounded() -> Body {
    let edge = upright([35.0, 25.0, 0.0], (5.0, 10.0), (0.0, FRAC_PI_2), true, 6);
    let outline = |z: f64, rim: &[Point]| {
        let mut points = vec![[0.0, 0.0, z], [40.0, 0.0, z]];
        points.extend(rim);
        points.push([0.0, 30.0, z]);
        points
    };
    let [low, high] = &edge.rims;
    let (low, high) = (outline(0.0, low), outline(10.0, high));
    let mut faces = vec![
        flat(reversed(&low), Vec::new()),
        flat(high.clone(), Vec::new()),
    ];
    let count = low.len();
    // The sides, without those along the arc.
    for i in [0, 1, count - 2, count - 1] {
        let j = (i + 1) % count;
        faces.push(flat(vec![low[i], low[j], high[j], high[i]], Vec::new()));
    }
    faces.extend(strips(&edge));
    solid(faces, vec![edge])
}

pub(in crate::sketchup) fn document(body: Body) -> Document {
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

/// The body in one placement with these three columns, as it is after scales are taken out.
pub(in crate::sketchup) fn placed([x, y, z]: [Point; 3], body: Body) -> Document {
    let [[a, b, c], [d, e, f], [g, h, i]] = [x, y, z];
    let mut document = document(body);
    document.root = None;
    document.instances = vec![Instance {
        part: 0,
        parent: None,
        name: None,
        transform: [a, b, c, 0.0, d, e, f, 0.0, g, h, i, 0.0, 0.0, 0.0, 0.0, 1.0],
        layer: None,
        hidden: false,
        color: None,
        material: None,
        attributes: Vec::new(),
    }];
    with_rigid_placements(&document, &Limits::default()).unwrap()
}

/// How many cylinders the report says were written.
fn said(report: &Report) -> usize {
    let notes: Vec<_> = report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some(ROUND_FACES))
        .collect();
    assert!(notes.len() <= 1);
    notes.first().map_or(0, |note| {
        assert_eq!(note.severity, crate::Severity::Info);
        note.detail.split(' ').next().unwrap().parse().unwrap()
    })
}

/// The model, after the checks every decoded design goes through and our own. All notes have one of
/// these codes.
pub(in crate::sketchup) fn checked(document: &Document, codes: &[&str]) -> (CadIr, Report) {
    let mut report = Report::default();
    let mut ir = build(document, &mut report).unwrap();
    let bodies = ir.geometry.bodies.len();
    crate::decode::check_design(&mut ir, &mut report).unwrap();
    assert_eq!(ir.geometry.bodies.len(), bodies);
    let known = |code: &Option<String>| code.as_deref().is_some_and(|code| codes.contains(&code));
    let mut losses = report.losses().iter();
    assert!(
        losses.all(|loss| known(&loss.code)),
        "{:?}",
        report.losses()
    );
    assert_sound(&ir);
    (ir, report)
}

fn written(document: &Document) -> (CadIr, usize) {
    let (ir, report) = checked(document, &[ROUND_FACES]);
    let said = said(&report);
    (ir, said)
}

fn position(ir: &CadIr, vertex: &VertexId) -> Point3 {
    let vertices = &ir.geometry.vertices;
    let vertex = vertices.iter().find(|row| row.id == *vertex).unwrap();
    let points = &ir.geometry.points;
    let point = points.iter().find(|row| row.id == vertex.point).unwrap();
    point.position().get()
}

/// Every arc meets its corners, every loop is connected, and in a solid every edge has two coedges
/// in opposite directions.
pub(in crate::sketchup) fn assert_sound(ir: &CadIr) {
    let geometry = &ir.geometry;
    for edge in &geometry.edges {
        let uses = geometry.coedges.iter().filter(|row| row.edge == edge.id);
        let senses: Vec<Sense> = uses.map(|coedge| coedge.sense).collect();
        if geometry.bodies.iter().all(|b| b.kind == BodyKind::Solid) {
            assert_eq!(senses.len(), 2, "{}", edge.id.as_str());
        }
        if let &[one, two] = senses.as_slice() {
            assert_ne!(one, two, "{}", edge.id.as_str());
        }
        let mut curves = geometry.curves.iter();
        let curve = curves.find(|row| Some(&row.id) == edge.curve()).unwrap();
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = &curve.geometry else {
            continue;
        };
        let x = *circle.frame().reference().as_raw();
        let y = circle.frame().axis().as_raw().cross(x);
        let center = circle.center().get();
        let radius = circle.radius().get();
        let range = edge.param_range().unwrap().get();
        assert!(range[0] < range[1]);
        for (angle, vertex) in range.into_iter().zip(edge.vertices()) {
            let on = x.scale(radius * angle.cos()) + y.scale(radius * angle.sin());
            let on = Point3::new(center.x + on.x, center.y + on.y, center.z + on.z);
            assert!(on.distance(position(ir, vertex)) < 1e-9);
        }
    }
    let ends = |coedge: &Coedge| {
        let mut edges = geometry.edges.iter();
        let edge = edges.find(|row| row.id == coedge.edge).unwrap();
        let (start, end) = (edge.start().unwrap(), edge.end().unwrap());
        match coedge.sense {
            Sense::Forward => (start.clone(), end.clone()),
            Sense::Reversed => (end.clone(), start.clone()),
        }
    };
    for row in &geometry.loops {
        let ring: Vec<_> = row
            .coedges()
            .iter()
            .map(|id| ends(geometry.coedges.iter().find(|c| c.id == *id).unwrap()))
            .collect();
        for (one, next) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            assert_eq!(one.1, next.0);
        }
    }
}

pub(in crate::sketchup) fn arcs(ir: &CadIr) -> usize {
    let curves = ir.geometry.curves.iter();
    let circle = |geometry: &CurveGeometry| {
        matches!(
            geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
        )
    };
    curves.filter(|curve| circle(&curve.geometry)).count()
}

/// The radius and the sense of each face on a cylinder.
fn round_faces(ir: &CadIr) -> Vec<(f64, Sense)> {
    let faces = ir.geometry.faces.iter();
    faces
        .filter_map(|face| {
            let mut surfaces = ir.geometry.surfaces.iter();
            let surface = surfaces.find(|row| row.id == face.surface).unwrap();
            match &surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
                    Some((cylinder.radius().get(), face.sense))
                }
                _ => None,
            }
        })
        .collect()
}

/// Faces, edges, and vertices.
pub(in crate::sketchup) fn counts(ir: &CadIr) -> [usize; 3] {
    let geometry = &ir.geometry;
    [
        geometry.faces.len(),
        geometry.edges.len(),
        geometry.vertices.len(),
    ]
}

/// The volume of the only body, measured on its true surfaces.
pub(in crate::sketchup) fn volume(ir: &CadIr) -> f64 {
    let arena = DecodeArena::new();
    let context = DecodeContext::for_loaded_input(&arena, &DecodePolicy::service(), 0).unwrap();
    let input = MeasureInput {
        ir,
        fidelity: None,
        geometry_transferred: true,
    };
    let report = Measurer::new(input, MeasureOptions::default())
        .measure(&context, &Selection::default())
        .unwrap();
    let volume = report.bodies()[0].volume().as_ref();
    let readings = match volume.unwrap() {
        Quantity::Measured(measured) => return measured.value().value.get(),
        Quantity::Unavailable(unavailable) => unavailable.candidates(),
    };
    // A half ball and a part of a ring could as well be the rest of the surface, so the library
    // leaves the choice to us. What the faces and what the loops say has to agree.
    let read = |wanted: Reading| {
        let mut readings = readings.iter();
        let found = readings.find(|candidate| candidate.reading() == wanted);
        found.unwrap().value().value.get()
    };
    let (by_sense, by_loops) = (read(Reading::FaceSense), read(Reading::LoopWinding));
    assert!((by_sense - by_loops).abs() < 1e-9 * by_sense.abs());
    by_sense
}

/// The volume between the flat faces of a body.
pub(in crate::sketchup) fn faceted(body: &Body) -> f64 {
    let mut sum = 0.0;
    for face in body.all_faces() {
        for points in std::iter::once(&face.outer).chain(&face.holes) {
            for pair in points.windows(2) {
                let [a, b, c] = [points[0], pair[0], pair[1]].map(|at| minus(at, [0.0; 3]));
                sum += a.dot(b.cross(c)) / 6.0;
            }
        }
    }
    sum
}

/// The measured volume is that of the flat faces with what the reader says each surface changes.
pub(in crate::sketchup) fn assert_volume(ir: &CadIr, document: &Document, wanted: f64) {
    let body = &document.parts[0].bodies[0];
    let cylinders: f64 = body.cylinders.iter().map(Cylinder::volume_change).sum();
    let cones: f64 = body.cones.iter().map(Cone::volume_change).sum();
    let change = cylinders + cones;
    let measured = volume(ir);
    for expected in [wanted, faceted(body) + change] {
        assert!(
            (measured - expected).abs() < 1e-6 * expected,
            "{measured} is not {expected}"
        );
    }
}

#[test]
fn a_through_hole_is_two_half_cylinders() {
    let document = document(drilled(&[[20.0, 15.0]]));
    let (ir, said) = written(&document);
    assert_eq!(said, 1);
    // The block has 12 edges, and the hole has four arcs and two seams.
    assert_eq!(counts(&ir), [8, 18, 12]);
    assert_eq!(arcs(&ir), 4);
    assert_eq!(round_faces(&ir), [(5.0, Sense::Reversed); 2]);
    assert_eq!(ir.geometry.surfaces.len(), 7);
    assert_volume(&ir, &document, 12_000.0 - PI * 250.0);
}

#[test]
fn a_rod_is_two_half_cylinders_between_two_caps() {
    let document = document(rod());
    let (ir, said) = written(&document);
    assert_eq!(said, 1);
    assert_eq!(counts(&ir), [4, 6, 4]);
    assert_eq!(arcs(&ir), 4);
    assert_eq!(round_faces(&ir), [(10.0, Sense::Forward); 2]);
    assert_volume(&ir, &document, PI * 2000.0);
}

#[test]
fn a_rounded_edge_is_one_face_between_two_lines() {
    let document = document(rounded());
    let (ir, said) = written(&document);
    assert_eq!(said, 1);
    assert_eq!(counts(&ir), [7, 15, 10]);
    assert_eq!(arcs(&ir), 2);
    assert_eq!(round_faces(&ir), [(5.0, Sense::Forward)]);
    let corner = 25.0 - PI * 25.0 / 4.0;
    assert_volume(&ir, &document, 12_000.0 - corner * 10.0);
}

#[test]
fn two_holes_are_both_round() {
    let document = document(drilled(&[[10.0, 15.0], [30.0, 15.0]]));
    let (ir, said) = written(&document);
    assert_eq!(said, 2);
    assert_eq!(counts(&ir), [10, 24, 16]);
    assert_eq!(arcs(&ir), 8);
    assert_volume(&ir, &document, 12_000.0 - PI * 500.0);
}

#[test]
fn a_loop_may_start_in_the_middle_of_an_arc() {
    let mut body = drilled(&[[20.0, 15.0]]);
    body.faces[0].holes[0].rotate_left(5);
    body.faces[1].holes[0].rotate_left(17);
    let document = document(body);
    let (ir, said) = written(&document);
    assert_eq!(said, 1);
    assert_eq!(counts(&ir), [8, 18, 12]);
}

#[test]
fn a_round_cavity_is_found_in_its_own_shell() {
    let mut body = solid(block(), Vec::new());
    let hollow = upright([20.0, 15.0, 2.0], (5.0, 6.0), (0.0, TAU), false, 6 + 2);
    let [low, high] = &hollow.rims;
    // The faces look into the hollow.
    let mut faces = vec![
        flat(low.clone(), Vec::new()),
        flat(reversed(high), Vec::new()),
    ];
    faces.extend(strips(&hollow));
    body.cavities = vec![Cavity {
        faces,
        ..Default::default()
    }];
    body.cylinders = vec![hollow];
    let document = document(body);
    let (ir, said) = written(&document);
    assert_eq!(said, 1);
    assert_eq!(ir.geometry.shells.len(), 2);
    assert_eq!(counts(&ir), [6 + 4, 12 + 6, 8 + 4]);
    assert_eq!(round_faces(&ir), [(5.0, Sense::Reversed); 2]);
    assert_volume(&ir, &document, 12_000.0 - PI * 150.0);
}

#[test]
fn a_mirrored_placement_keeps_its_cylinders() {
    let mirrored = [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let document = placed(mirrored, drilled(&[[20.0, 15.0]]));
    let (ir, said) = written(&document);
    assert_eq!(said, 1);
    assert_eq!(counts(&ir), [8, 18, 12]);
    assert_volume(&ir, &document, 12_000.0 - PI * 250.0);
}

#[test]
fn an_evenly_scaled_placement_scales_its_cylinders() {
    let twice = [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]];
    let document = placed(twice, rod());
    let (ir, said) = written(&document);
    assert_eq!(said, 1);
    assert_eq!(round_faces(&ir), [(20.0, Sense::Forward); 2]);
    assert_volume(&ir, &document, PI * 16_000.0);
}

#[test]
fn an_unevenly_scaled_placement_stays_flat() {
    let wide = [[2.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let (ir, said) = written(&placed(wide, rod()));
    assert_eq!((said, arcs(&ir)), (0, 0));
    assert_eq!(counts(&ir), [2 + SIDES, 3 * SIDES, 2 * SIDES]);
}

#[test]
fn one_color_is_kept_and_two_keep_the_strips() {
    let mut body = rod();
    for strip in &mut body.faces[2..] {
        strip.color = Some(RED);
    }
    let (ir, said) = written(&document(body.clone()));
    assert_eq!(said, 1);
    // One for each half.
    assert_eq!(ir.model.appearance_bindings.len(), 2);

    body.faces[7].color = None;
    let (ir, said) = written(&document(body));
    assert_eq!((said, arcs(&ir)), (0, 0));
    assert_eq!(counts(&ir), [2 + SIDES, 3 * SIDES, 2 * SIDES]);
}

#[test]
fn a_hole_that_stays_flat_leaves_the_other_one_round() {
    let mut body = drilled(&[[10.0, 15.0], [30.0, 15.0]]);
    body.faces[6].color = Some(RED);
    let (ir, said) = written(&document(body));
    assert_eq!(said, 1);
    assert_eq!(ir.geometry.faces.len(), 6 + SIDES + 2);
    assert_eq!(arcs(&ir), 4);
}

#[test]
fn an_arc_is_split_where_a_third_face_uses_its_corner() {
    let mut body = rod();
    let high = body.cylinders[0].rims[1].clone();
    // The top is two faces, which meet along a line between two corners of the rim.
    let mut rest = high[15..].to_vec();
    rest.extend(&high[..=3]);
    body.faces[1] = flat(high[3..=15].to_vec(), Vec::new());
    body.faces.push(flat(rest, Vec::new()));
    let document = document(body);
    let (ir, said) = written(&document);
    assert_eq!(said, 1);
    // Four arcs on top and two below, two seams, and the line between the two faces.
    assert_eq!(counts(&ir), [5, 9, 6]);
    assert_eq!(arcs(&ir), 6);
    assert_volume(&ir, &document, PI * 2000.0);
}

#[test]
fn a_rod_without_a_top_is_a_round_surface() {
    let mut body = rod();
    body.closed = false;
    body.faces.remove(1);
    body.cylinders[0].faces = (1..=SIDES).collect();
    let (ir, said) = written(&document(body));
    assert_eq!(said, 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(counts(&ir), [3, 6, 4]);
}

/// How many cylinders of the outside of `body` can be written.
fn passing(body: &Body) -> usize {
    let cylinders = body.cylinders.iter();
    let grids: Vec<_> = cylinders.filter_map(|c| cylinder(c, None)).collect();
    let rounds = Rounds::of(&body.faces, 0, body.closed, &grids);
    rounds.counts.cylinders
}

#[test]
fn what_does_not_fit_stays_flat() {
    assert_eq!(passing(&rod()), 1);

    let mut joined = rod();
    let first = joined.faces[1].outer[0];
    joined.faces[1].outer.insert(0, first);
    assert_eq!(passing(&joined), 0, "a neighbor has a corner twice");

    let mut off = rod();
    off.cylinders[0].radius += 0.01;
    assert_eq!(passing(&off), 0, "the corners are not on the circle");

    let mut gap = rod();
    gap.faces.remove(1);
    gap.cylinders[0].faces = (1..=SIDES).collect();
    assert_eq!(passing(&gap), 0, "a closed body lacks a face");

    let mut tilted = rod();
    tilted.closed = false;
    let [a, b] = [tilted.faces[1].outer[0], tilted.faces[1].outer[1]];
    tilted.faces[1].outer = vec![a, b, [0.0, 0.0, 30.0]];
    assert_eq!(
        passing(&tilted),
        0,
        "a neighbor is not in the plane of the rim"
    );

    let mut wall = rod();
    wall.closed = false;
    let [a, b] = [wall.faces[1].outer[0], wall.faces[1].outer[1]];
    wall.faces
        .push(flat(vec![a, b, [20.0, 0.0, 20.0]], Vec::new()));
    assert_eq!(passing(&wall), 0, "three faces share a side of a rim");

    let mut twice = rod();
    twice.cylinders.push(twice.cylinders[0].clone());
    assert_eq!(passing(&twice), 0, "two cylinders claim the same strips");

    let mut missing = rod();
    missing.cylinders[0].faces[3] = 1000;
    assert_eq!(passing(&missing), 0, "a strip is not there");
}
