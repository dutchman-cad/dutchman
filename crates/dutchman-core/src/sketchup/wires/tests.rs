use std::f64::consts::{FRAC_PI_2, PI};

use dutchman_skp::{Body, Document, Face, Instance, Limits, Part};

use super::super::{build, with_rigid_placements};
use super::*;

fn line(points: &[Point]) -> Wire {
    Wire {
        points: points.to_vec(),
        ..Default::default()
    }
}

fn outline(points: &[Point]) -> Wire {
    Wire {
        closed: true,
        ..line(points)
    }
}

/// A square of 10 mm at this height.
fn square(z: f64) -> Wire {
    outline(&[
        [0.0, 0.0, z],
        [10.0, 0.0, z],
        [10.0, 10.0, z],
        [0.0, 10.0, z],
    ])
}

/// Corners on a level circle of 5 mm, and the arc they stand for. It turns clockwise as seen from
/// above when `sweep` is negative.
fn round(center: Point, sweep: f64, count: usize) -> Wire {
    let [x, y, z] = center;
    let full = sweep.abs() == TAU;
    let corners = if full { count } else { count + 1 };
    let points: Vec<Point> = (0..corners)
        .map(|i| {
            let (sin, cos) = (sweep * i as f64 / count as f64).sin_cos();
            [x + 5.0 * cos, y + 5.0 * sin, z]
        })
        .collect();
    Wire {
        points,
        closed: full,
        arcs: vec![WireArc {
            center,
            radius: 5.0,
            axis: [0.0, 0.0, sweep.signum()],
            start: [1.0, 0.0, 0.0],
            sweep: sweep.abs(),
            segments: 0..count,
        }],
        ..Default::default()
    }
}

fn drawing(wires: Vec<Wire>) -> Document {
    Document {
        parts: vec![Part {
            name: "Plan".to_owned(),
            wires,
            ..Default::default()
        }],
        root: Some(0),
        ..Default::default()
    }
}

fn cube() -> Body {
    let corner = |bits: usize| [1, 2, 4].map(|bit| if bits & bit == 0 { 0.0 } else { 10.0 });
    let sides = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let faces = sides.map(|side| Face {
        outer: side.map(corner).to_vec(),
        ..Default::default()
    });
    Body {
        faces: faces.to_vec(),
        closed: true,
        ..Default::default()
    }
}

/// The model, after the checks every decoded design goes through, which leave out nothing.
fn written(document: &Document) -> (CadIr, Report) {
    let mut report = Report::default();
    let mut ir = build(document, &mut report).unwrap();
    let count = |ir: &CadIr| {
        [
            ir.geometry.bodies.len(),
            ir.design.scopes.len(),
            ir.design.features.len(),
            ir.design.sketches.len(),
            ir.design.sketch_entities.len(),
        ]
    };
    let (before, notes) = (count(&ir), report.losses().len());
    crate::decode::check_design(&mut ir, &mut report).unwrap();
    assert_eq!(count(&ir), before);
    assert_eq!(report.losses().len(), notes, "{:?}", report.losses());
    (ir, report)
}

fn note(report: &Report, code: &str) -> Option<String> {
    let mut losses = report.losses().iter();
    let found = losses.find(|loss| loss.code.as_deref() == Some(code))?;
    Some(found.detail.clone())
}

fn curves(ir: &CadIr) -> Vec<PlanarCurve> {
    let entities = ir.design.sketch_entities.iter();
    entities
        .map(|entity| match &entity.definition {
            EntityDefinition::Free(curve) => curve.clone(),
            other => panic!("{other:?}"),
        })
        .collect()
}

fn frame(ir: &CadIr, sketch: usize) -> FrameValue {
    let SketchPlane::Placed(plane) = &ir.design.sketches[sketch].plane else {
        panic!("a sketch without a plane");
    };
    plane.resolved.clone().unwrap()
}

/// Where each line starts and ends in the component.
fn lines(ir: &CadIr) -> Vec<[Point; 2]> {
    let frame = frame(ir, 0);
    let origin = frame.origin.get();
    let origin = Vector3::new(origin.x, origin.y, origin.z);
    let at = |p: FinitePoint2| {
        let p = p.get();
        let at = origin + frame.x_axis.as_raw().scale(p.u) + frame.y_axis.as_raw().scale(p.v);
        [at.x, at.y, at.z]
    };
    let curves = curves(ir).into_iter();
    curves
        .filter_map(|curve| match curve {
            PlanarCurve::Line { start, end } => Some([at(start), at(end)]),
            _ => None,
        })
        .collect()
}

fn assert_near(a: Point, b: Point) {
    assert!(minus(a, b).norm() < 1e-9, "{a:?} is not {b:?}");
}

#[test]
fn a_drawing_without_faces_is_one_sketch() {
    let circle = round([20.0, 5.0, 3.0], TAU, 24);
    let (ir, report) = written(&drawing(vec![square(3.0), circle]));
    assert!(ir.geometry.bodies.is_empty());
    assert_eq!(ir.design.sketches.len(), 1);
    assert_eq!(ir.design.scopes.len(), 1);
    let curves = curves(&ir);
    assert_eq!(curves.len(), 5);
    let circles = curves.iter().filter_map(|curve| match curve {
        PlanarCurve::Circle { center, radius } => Some((center.get(), radius.get())),
        _ => None,
    });
    let [(center, radius)] = circles.collect::<Vec<_>>().try_into().unwrap();
    assert_eq!((center.u, center.v, radius), (20.0, 5.0, 5.0));
    let square = square(3.0);
    for (i, [start, end]) in lines(&ir).into_iter().enumerate() {
        assert_near(start, square.points[i]);
        assert_near(end, square.points[(i + 1) % 4]);
    }
    let said = note(&report, LINES_IN_SKETCHES).unwrap();
    assert!(said.starts_with("2 drawn lines are in 1 sketch,"), "{said}");
    assert_eq!(report.losses().len(), 1);
}

#[test]
fn an_arc_runs_counterclockwise_whichever_way_it_is_drawn() {
    for (sweep, wanted) in [
        (FRAC_PI_2, [0.0, FRAC_PI_2]),
        (-FRAC_PI_2, [-FRAC_PI_2, 0.0]),
    ] {
        let (ir, _) = written(&drawing(vec![round([0.0; 3], sweep, 6)]));
        let [curve] = curves(&ir).try_into().unwrap();
        let PlanarCurve::Arc { start, end, .. } = curve else {
            panic!("{curve:?}");
        };
        for (angle, wanted) in [start.get(), end.get()].into_iter().zip(wanted) {
            assert!((angle - wanted).abs() < 1e-9);
        }
    }
}

#[test]
fn an_arc_between_two_lines_takes_the_place_of_its_corners() {
    let mut wire = round([0.0; 3], FRAC_PI_2, 6);
    wire.points.insert(0, [5.0, -10.0, 0.0]);
    wire.points.push([-10.0, 5.0, 0.0]);
    wire.arcs[0].segments = 1..7;
    let (ir, _) = written(&drawing(vec![wire.clone()]));
    let kinds: Vec<_> = curves(&ir)
        .iter()
        .map(|curve| matches!(curve, PlanarCurve::Arc { .. }))
        .collect();
    assert_eq!(kinds, [false, true, false]);

    // One that is not where the corners are stays straight.
    wire.arcs[0].radius = 5.1;
    let (ir, _) = written(&drawing(vec![wire]));
    assert_eq!(lines(&ir).len(), 8);
}

#[test]
fn an_arc_may_end_at_the_first_corner_of_a_closed_line() {
    let mut wire = round([0.0; 3], PI, 12);
    wire.closed = true;
    // The straight side comes first, from the end of the arc to its start.
    wire.points.rotate_right(1);
    wire.arcs[0].segments = 1..13;
    let (ir, _) = written(&drawing(vec![wire]));
    let curves = curves(&ir);
    assert_eq!(curves.len(), 2);
    assert!(matches!(curves[0], PlanarCurve::Line { .. }));
    assert!(matches!(curves[1], PlanarCurve::Arc { .. }));
}

#[test]
fn straight_lines_find_a_plane() {
    let wires = vec![
        line(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]]),
        line(&[[0.0, 5.0, 0.0], [10.0, 7.0, 0.0]]),
        line(&[[0.0, 0.0, 0.0], [0.0, 0.0, 10.0]]),
        line(&[[1.0, 2.0, 3.0], [4.0, 6.0, 9.0]]),
    ];
    let (ir, report) = written(&drawing(wires));
    // Two are level, one is upright, and one leans.
    assert_eq!(ir.design.sketches.len(), 3);
    assert_eq!(curves(&ir).len(), 4);
    assert_eq!(note(&report, LINES_NOT_WRITTEN), None);
}

/// A line along x, then along y, and then up.
fn bent() -> Wire {
    line(&[
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [10.0, 10.0, 10.0],
    ])
}

/// Steps that go along x, y, and z in turn, so that no three of them are in one plane.
fn stairs(steps: usize) -> Wire {
    let mut at = [0.0; 3];
    let mut points = vec![at];
    for step in 0..steps {
        at[step % 3] += 10.0;
        points.push(at);
    }
    line(&points)
}

#[test]
fn a_line_that_leaves_its_plane_is_split_into_flat_parts() {
    let point = line(&[[1.0, 1.0, 1.0], [1.0, 1.0, 1.0]]);
    let (ir, report) = written(&drawing(vec![square(0.0), bent(), point]));
    // The level part is in the sketch of the square, and the upright line has its own.
    assert_eq!(ir.design.sketches.len(), 2);
    assert_eq!(curves(&ir).len(), 7);
    let level = lines(&ir);
    assert_near(level[4][0], [0.0; 3]);
    assert_near(level[5][1], [10.0, 10.0, 0.0]);
    let said = note(&report, LINES_IN_SKETCHES).unwrap();
    assert!(
        said.starts_with("2 drawn lines are in 2 sketches,"),
        "{said}"
    );
    assert!(said.contains("1 of them leaves its plane"), "{said}");
    let said = note(&report, LINES_NOT_WRITTEN).unwrap();
    assert!(said.starts_with("1 drawn line is left out"), "{said}");
    assert!(said.contains(": 1 too short to draw."), "{said}");
}

#[test]
fn a_closed_line_that_leaves_its_plane_is_whole() {
    // Around two sides of a box.
    let wire = outline(&[
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [10.0, 10.0, 5.0],
        [10.0, 0.0, 5.0],
        [0.0, 0.0, 5.0],
    ]);
    let parts = flat_parts(&wire).unwrap();
    let ends = parts.iter().map(|(part, _)| {
        let points = &part.points;
        (points[0], points[points.len() - 1])
    });
    let ends: Vec<_> = ends.collect();
    // Each part starts where the one before it ends, and the last one ends at the start.
    for (one, next) in ends.iter().zip(ends.iter().cycle().skip(1)) {
        assert_eq!(one.1, next.0);
    }
    let pieces: usize = parts.iter().map(|(part, _)| part.points.len() - 1).sum();
    assert_eq!(pieces, 6);
    let (ir, _) = written(&drawing(vec![wire]));
    assert_eq!(curves(&ir).len(), 6);
}

#[test]
fn an_arc_is_not_cut_where_a_line_leaves_its_plane() {
    // Up to the start of a level arc.
    let mut wire = round([0.0; 3], FRAC_PI_2, 6);
    wire.points.insert(0, [5.0, 0.0, -10.0]);
    wire.arcs[0].segments = 1..7;
    let parts = flat_parts(&wire).unwrap();
    let cuts: Vec<_> = parts.iter().map(|(part, _)| part.points.len()).collect();
    assert_eq!(cuts, [2, 7]);
    assert_eq!(parts[1].0.arcs[0].segments, 0..6);
    let (ir, _) = written(&drawing(vec![wire]));
    let arcs = curves(&ir)
        .into_iter()
        .filter(|curve| matches!(curve, PlanarCurve::Arc { .. }));
    assert_eq!((arcs.count(), curves(&ir).len()), (1, 2));
}

#[test]
fn a_line_with_too_many_bends_is_counted_and_not_written() {
    // Two steps are in one plane.
    let most = stairs(2 * MOST_PARTS);
    assert_eq!(flat_parts(&most).unwrap().len(), MOST_PARTS);
    let more = stairs(2 * MOST_PARTS + 1);
    assert!(flat_parts(&more).is_none());
    let (ir, report) = written(&drawing(vec![square(0.0), more]));
    assert_eq!(curves(&ir).len(), 4);
    let said = note(&report, LINES_NOT_WRITTEN).unwrap();
    assert!(said.starts_with("1 drawn line is left out"), "{said}");
    assert!(said.contains("1 with too many bends"), "{said}");
}

#[test]
fn a_split_line_is_written_whole_or_not_at_all() {
    let mut ir = CadIr::empty();
    let mut drawings = Drawings {
        planes: MOST_PLANES - 1,
        ..Default::default()
    };
    drawings.add(&mut ir, 0, &[bent()]).unwrap();
    assert_eq!((drawings.many, drawings.written), (1, 0));
    assert!(ir.design.sketches.is_empty());
}

#[test]
fn odd_arcs_of_a_wire_are_passed_over() {
    let mut wire = bent();
    let arc = |segments| WireArc {
        segments,
        ..round([0.0; 3], FRAC_PI_2, 6).arcs.remove(0)
    };
    // Backward, past the end, and of nothing.
    #[allow(clippy::reversed_empty_ranges)]
    let odd = vec![arc(2..1), arc(1..9), arc(2..2)];
    wire.arcs = odd;
    assert_eq!(flat_parts(&wire).unwrap().len(), 2);
    for closed in [false, true] {
        let empty = Wire {
            closed,
            ..Default::default()
        };
        assert!(flat_parts(&empty).is_none());
    }
}

#[test]
fn a_component_in_two_colors_has_its_lines_twice() {
    let mut document = drawing(vec![square(20.0)]);
    document.parts[0].bodies.push(cube());
    document.root = None;
    let mut red = placement(0, [[1.0, 0.0], [0.0, 1.0]]);
    red.color = Some([255, 0, 0, 255]);
    document.instances = vec![placement(0, [[1.0, 0.0], [0.0, 1.0]]), red.clone(), red];
    let (ir, report) = written(&document);
    assert_eq!(ir.design.sketches.len(), 2);
    // One for each of the two components, and one for the design that holds them.
    assert_eq!(ir.design.scopes.len(), 3);
    let said = note(&report, LINES_IN_SKETCHES).unwrap();
    assert!(
        said.starts_with("2 drawn lines are in 2 sketches,"),
        "{said}"
    );
}

#[test]
fn a_component_of_lines_alone_has_a_scope_of_its_own() {
    // Loose bodies at the root, and a group that holds nothing but lines, placed twice.
    let mut document = drawing(vec![square(0.0)]);
    document.parts.push(Part {
        bodies: vec![cube()],
        ..Default::default()
    });
    document.root = Some(1);
    let place = || placement(0, [[1.0, 0.0], [0.0, 1.0]]);
    document.instances = vec![place(), place()];
    let (ir, _) = written(&document);
    assert_eq!(ir.model.occurrences.len(), 2);
    assert_eq!(ir.design.sketches.len(), 1);
    let owners = crate::design_history::sketch_owners(&ir);
    let sketch = ir.design.sketches[0].id.to_string();
    let mut definitions = ir.model.product_definitions.iter();
    let placed = definitions.find(|row| row.bodies.is_empty()).unwrap();
    assert_eq!(owners.get(&sketch), Some(&placed.id.to_string()));
}

#[test]
fn short_pieces_add_up() {
    let step = 4e-4;
    let points: Vec<Point> = (0..=10).map(|i| [f64::from(i) * step, 0.0, 0.0]).collect();
    let (ir, _) = written(&drawing(vec![line(&points)]));
    let lines = lines(&ir);
    assert_eq!(lines.len(), 3);
    assert_near(lines[0][0], points[0]);
    for (one, next) in lines.iter().zip(&lines[1..]) {
        assert_near(one[1], next[0]);
    }
    let left = minus(points[10], lines[2][1]).norm();
    assert!(left <= SHORT, "{left}");
}

#[test]
fn bodies_beside_a_sketch_are_stored_in_their_own_scope() {
    let mut document = drawing(vec![square(20.0)]);
    document.parts[0].bodies.push(cube());
    document.parts.push(Part {
        name: "Block".to_owned(),
        bodies: vec![cube()],
        ..Default::default()
    });
    document.instances = vec![placement(1, [[1.0, 0.0], [0.0, 1.0]])];
    let (ir, _) = written(&document);
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert_eq!(ir.design.scopes.len(), 2);
    let mut bodies: Vec<_> = ir
        .design
        .scopes
        .iter()
        .flat_map(|scope| scope.current.iter().flat_map(|state| &state.bodies))
        .collect();
    bodies.sort();
    bodies.dedup();
    assert_eq!(bodies.len(), 2);
    let stored = ir.design.features.iter().filter(|feature| {
        matches!(
            feature.definition.operation,
            FeatureOperation::Stored { .. }
        )
    });
    let named: Vec<_> = stored
        .filter_map(|feature| feature.name.as_deref())
        .collect();
    assert!(named.len() == 2 && named.contains(&"Block"), "{named:?}");

    // Without lines there is no scope at all.
    document.parts[0].wires.clear();
    let (ir, _) = written(&document);
    assert!(ir.design.scopes.is_empty() && ir.design.features.is_empty());
}

/// Two components with a line each place the same group, which only places a block, and the same
/// empty component.
#[test]
fn a_component_that_two_drawings_place_belongs_to_neither() {
    let part = |name: &str, wires: Vec<Wire>, bodies: Vec<Body>| Part {
        name: name.to_owned(),
        wires,
        bodies,
        ..Default::default()
    };
    let level = [[1.0, 0.0], [0.0, 1.0]];
    let inside = |parent: Option<usize>, number: usize| Instance {
        parent,
        ..placement(number, level)
    };
    let document = Document {
        parts: vec![
            part("Left", vec![square(0.0)], Vec::new()),
            part("Right", vec![square(5.0)], Vec::new()),
            part("Group", Vec::new(), Vec::new()),
            part("Block", Vec::new(), vec![cube()]),
            part("Empty", Vec::new(), Vec::new()),
        ],
        instances: vec![
            inside(None, 0),
            inside(None, 1),
            inside(Some(0), 2),
            inside(Some(1), 2),
            inside(Some(2), 3),
            inside(Some(3), 3),
            inside(Some(0), 4),
            inside(Some(1), 4),
        ],
        ..Default::default()
    };
    // The checks of the neutral model refuse a component that two scopes answer for.
    let (ir, _) = written(&document);
    assert_eq!(ir.design.sketches.len(), 2);
    let scopes: BTreeSet<_> = ir
        .design
        .scopes
        .iter()
        .map(|scope| &scope.definition)
        .collect();
    assert_eq!(scopes.len(), ir.design.scopes.len());
    assert_eq!(scopes.len(), ir.model.product_definitions.len());
}

/// A placement with these two level axes.
fn placement(part: usize, [[a, b], [c, d]]: [[f64; 2]; 2]) -> Instance {
    Instance {
        part,
        parent: None,
        name: None,
        transform: [
            a, b, 0.0, 0.0, c, d, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        layer: None,
        hidden: false,
        color: None,
        material: None,
        attributes: Vec::new(),
    }
}

#[test]
fn a_mirrored_arc_stays_one_and_a_stretched_one_has_straight_pieces() {
    for (axes, arcs) in [
        ([[-1.0, 0.0], [0.0, 1.0]], 1),
        ([[2.0, 0.0], [0.0, 1.0]], 0),
    ] {
        let mut document = drawing(vec![round([0.0; 3], FRAC_PI_2, 6)]);
        document.root = None;
        document.instances = vec![placement(0, axes)];
        let document = with_rigid_placements(&document, &Limits::default()).unwrap();
        let (ir, _) = written(&document);
        let curves = curves(&ir);
        let round = |curve: &&PlanarCurve| matches!(curve, PlanarCurve::Arc { .. });
        assert_eq!(curves.iter().filter(round).count(), arcs);
        assert_eq!(curves.len(), if arcs == 1 { 1 } else { 6 });
    }
}

#[test]
fn tags_and_hidden_lines_have_sketches_of_their_own() {
    let tagged = Wire {
        layer: Some("Walls".to_owned()),
        ..square(0.0)
    };
    let hidden = Wire {
        hidden: true,
        ..tagged.clone()
    };
    let (ir, report) = written(&drawing(vec![square(0.0), tagged, hidden]));
    let mut names: Vec<_> = ir
        .design
        .features
        .iter()
        .filter_map(|feature| feature.name.clone())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["Lines 1", "Lines 2 (Walls)", "Lines 3 (Walls, hidden)"]
    );
    let said = note(&report, HIDDEN_LINES).unwrap();
    assert!(
        said.starts_with("1 line hidden in SketchUp is in"),
        "{said}"
    );
}

#[test]
fn too_many_lines_are_counted_and_a_large_sketch_is_split() {
    let row = |i: usize| {
        let y = i as f64;
        line(&[[0.0, y, 0.0], [10.0, y, 0.0]])
    };
    let mut ir = CadIr::empty();
    let mut drawings = Drawings::default();
    let wires: Vec<Wire> = (0..MOST_CURVES + 5).map(row).collect();
    drawings.add(&mut ir, 0, &wires).unwrap();
    assert_eq!(drawings.many, 5);
    assert_eq!(ir.design.sketches.len(), MOST_CURVES / MOST_IN_SKETCH);
    assert_eq!(ir.design.sketch_entities.len(), MOST_CURVES);
}
