use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::CadIr;
use dutchman_skp::{Body, Cavity, Face, Point};

use super::super::round::tests::{
    arcs, assert_volume, block, checked, counts, document, flat, placed, reversed, solid, strips,
    upright, SIDES,
};
use super::super::ROUND_FACES;
use super::*;

const RED: [u8; 4] = [255, 0, 0, 255];

/// An upright cone between two heights with a radius at each. Its strips are the faces from number
/// `first` on.
pub(in crate::sketchup) fn upright_cone(
    [x, y]: [f64; 2],
    ends: [(f64, f64); 2],
    (from, sweep): (f64, f64),
    outward: bool,
    first: usize,
) -> Cone {
    let full = sweep == TAU;
    let count = if full { SIDES } else { SIDES / 4 };
    let corners = if full { count } else { count + 1 };
    let rim = |(z, radius): (f64, f64)| -> Vec<Point> {
        let corners = if radius == 0.0 { 1 } else { corners };
        (0..corners)
            .map(|i| {
                let (sin, cos) = (from + sweep * i as f64 / count as f64).sin_cos();
                [x + radius * cos, y + radius * sin, z]
            })
            .collect()
    };
    Cone {
        radii: ends.map(|(_, radius)| radius),
        axis: [0.0, 0.0, 1.0],
        centers: ends.map(|(z, _)| [x, y, z]),
        start: [from.cos(), from.sin(), 0.0],
        sweep,
        outward,
        faces: (first..first + count).collect(),
        rims: ends.map(rim),
        shared: [false; 2],
    }
}

/// The flat facets a cone stands for.
pub(in crate::sketchup) fn facets(cone: &Cone) -> Vec<Face> {
    let [low, high] = &cone.rims;
    let at = |rim: &[Point], i: usize| rim[if rim.len() == 1 { 0 } else { i % rim.len() }];
    (0..cone.faces.len())
        .map(|i| {
            let mut outer = vec![at(low, i), at(low, i + 1), at(high, i + 1), at(high, i)];
            outer.dedup();
            if !cone.outward {
                outer.reverse();
            }
            flat(outer, Vec::new())
        })
        .collect()
}

/// A pin of 20 mm that stands on its wider end, with a radius of 10 mm there.
fn pin(top: f64) -> Body {
    let cone = upright_cone([0.0; 2], [(0.0, 10.0), (20.0, top)], (0.0, TAU), true, 2);
    let [low, high] = &cone.rims;
    let mut faces = vec![flat(reversed(low), Vec::new())];
    let mut cone = cone.clone();
    if high.len() > 1 {
        faces.push(flat(high.clone(), Vec::new()));
    } else {
        cone.faces = (1..=SIDES).collect();
    }
    faces.extend(facets(&cone));
    Body {
        cones: vec![cone],
        ..solid(faces, Vec::new())
    }
}

/// The block with a hole of radius 5 mm that opens to 8 mm over the last 3 mm. The cone starts
/// `turn` steps further around than the hole.
fn countersunk(turn: usize) -> Body {
    let mut faces = block();
    let mut hole = upright([20.0, 15.0, 0.0], (5.0, 7.0), (0.0, TAU), false, 6);
    let from = TAU * turn as f64 / SIDES as f64;
    let ends = [(7.0, 5.0), (10.0, 8.0)];
    let mut sink = upright_cone([20.0, 15.0], ends, (from, TAU), false, 6 + SIDES);
    // The corners that both have are the same to the last bit.
    sink.rims[0] = hole.rims[1].clone();
    sink.rims[0].rotate_left(turn);
    (hole.shared, sink.shared) = ([false, true], [true, false]);
    faces[0].holes.push(hole.rims[0].clone());
    faces[1].holes.push(reversed(&sink.rims[1]));
    faces.extend(strips(&hole));
    faces.extend(facets(&sink));
    Body {
        cones: vec![sink],
        ..solid(faces, vec![hole])
    }
}

const COUNTERSUNK: f64 = 12_000.0 - PI * (25.0 * 7.0 + 129.0);

/// How many cylinders and cones the notes say were written, and the model.
fn written(document: &dutchman_skp::Document) -> (CadIr, [usize; 2]) {
    let (ir, report) = checked(document, &[ROUND_FACES, CONES]);
    let said = [ROUND_FACES, CONES].map(|code| {
        let mut losses = report.losses().iter();
        let note = losses.find(|loss| loss.code.as_deref() == Some(code));
        note.map_or(0, |note| {
            note.detail.split(' ').next().unwrap().parse().unwrap()
        })
    });
    (ir, said)
}

/// The radius at the origin and the half angle of each cone.
fn cones(ir: &CadIr) -> Vec<(f64, f64)> {
    let surfaces = ir.geometry.surfaces.iter();
    surfaces
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) => {
                Some((cone.radius().get(), cone.half_angle().get()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_tapered_pin_is_two_half_cones() {
    let document = document(pin(5.0));
    let (ir, said) = written(&document);
    assert_eq!(said, [0, 1]);
    assert_eq!(counts(&ir), [4, 6, 4]);
    assert_eq!(arcs(&ir), 4);
    let [(radius, angle)] = cones(&ir).try_into().unwrap();
    assert_eq!(radius, 10.0);
    assert!((angle - 0.25_f64.atan()).abs() < 1e-12);
    assert_volume(&ir, &document, PI * 20.0 * 175.0 / 3.0);
}

#[test]
fn a_pointed_pin_keeps_its_tip() {
    let document = document(pin(0.0));
    let (ir, said) = written(&document);
    assert_eq!(said, [0, 1]);
    // The base and two halves, with two arcs and two lines to the tip.
    assert_eq!(counts(&ir), [3, 4, 3]);
    assert_volume(&ir, &document, PI * 2000.0 / 3.0);
}

#[test]
fn two_triangles_stand_for_one_facet() {
    let mut body = pin(5.0);
    let quads = body.faces.split_off(2);
    for (i, quad) in quads.iter().enumerate() {
        // The diagonal runs one way or the other.
        let [a, b, c, d] = quad.outer.clone().try_into().unwrap();
        let halves = if i.is_multiple_of(2) {
            [[a, b, c], [a, c, d]]
        } else {
            [[b, c, d], [d, a, b]]
        };
        for half in halves {
            body.faces.push(flat(half.to_vec(), Vec::new()));
        }
    }
    body.cones[0].faces = (2..2 + 2 * SIDES).collect();
    let document = document(body);
    let (ir, said) = written(&document);
    assert_eq!(said, [0, 1]);
    assert_eq!(counts(&ir), [4, 6, 4]);
    assert_volume(&ir, &document, PI * 20.0 * 175.0 / 3.0);
}

#[test]
fn a_countersink_shares_its_rim_with_the_hole() {
    let document = document(countersunk(0));
    let (ir, said) = written(&document);
    assert_eq!(said, [1, 1]);
    // The block has 12 edges. There are three circles of two arcs, and four seams.
    assert_eq!(counts(&ir), [10, 22, 14]);
    assert_eq!(arcs(&ir), 6);
    assert_volume(&ir, &document, COUNTERSUNK);
}

#[test]
fn a_shared_rim_is_split_where_either_surface_is() {
    let document = document(countersunk(5));
    let (ir, said) = written(&document);
    assert_eq!(said, [1, 1]);
    assert_eq!(counts(&ir), [10, 24, 16]);
    assert_eq!(arcs(&ir), 8);
    assert_volume(&ir, &document, COUNTERSUNK);
}

#[test]
fn both_sides_of_a_shared_rim_stay_flat_when_one_has_to() {
    for face in [7, 7 + SIDES] {
        let mut body = countersunk(0);
        body.faces[face].color = Some(RED);
        let (ir, said) = written(&document(body));
        assert_eq!((said, arcs(&ir)), ([0, 0], 0));
        assert_eq!(ir.geometry.faces.len(), 6 + 2 * SIDES);
    }
    // The reader may have left the cone out.
    let mut body = countersunk(0);
    body.cones.clear();
    let (ir, said) = written(&document(body));
    assert_eq!((said, arcs(&ir)), ([0, 0], 0));
}

#[test]
fn mirrored_and_evenly_scaled_placements_keep_both() {
    for (size, turned) in [(1.0, -1.0), (2.0, 1.0), (2.0, -1.0)] {
        let axes = [
            [size * turned, 0.0, 0.0],
            [0.0, size, 0.0],
            [0.0, 0.0, size],
        ];
        let document = placed(axes, countersunk(5));
        let (ir, said) = written(&document);
        assert_eq!(said, [1, 1]);
        assert_eq!(counts(&ir), [10, 24, 16]);
        assert_volume(&ir, &document, COUNTERSUNK * size.powi(3));
    }
}

#[test]
fn one_color_is_kept_on_a_cone() {
    let mut body = pin(5.0);
    for facet in &mut body.faces[2..] {
        facet.color = Some(RED);
    }
    let (ir, said) = written(&document(body));
    assert_eq!(said, [0, 1]);
    // One for each half.
    assert_eq!(ir.model.appearance_bindings.len(), 2);
}

#[test]
fn part_of_a_cone_is_one_face() {
    // A quarter of the pin, with its two flat sides.
    let ends = [(0.0, 10.0), (20.0, 5.0)];
    let cone = upright_cone([0.0; 2], ends, (0.0, FRAC_PI_2), true, 4);
    let [low, high] = &cone.rims;
    let (bottom, top) = ([0.0, 0.0, 0.0], [0.0, 0.0, 20.0]);
    let (last, count) = (low.len() - 1, cone.faces.len());
    let with = |rim: &[Point], middle: Point| [rim, &[middle]].concat();
    let mut faces = vec![
        flat(reversed(&with(low, bottom)), Vec::new()),
        flat(with(high, top), Vec::new()),
        flat(vec![bottom, low[0], high[0], top], Vec::new()),
        flat(vec![low[last], bottom, top, high[last]], Vec::new()),
    ];
    faces.extend(facets(&cone));
    assert_eq!(faces.len(), 4 + count);
    let document = document(Body {
        cones: vec![cone],
        ..solid(faces, Vec::new())
    });
    let (ir, said) = written(&document);
    assert_eq!(said, [0, 1]);
    assert_eq!(counts(&ir), [5, 9, 6]);
    assert_eq!(arcs(&ir), 2);
    assert_volume(&ir, &document, PI * 20.0 * 175.0 / 12.0);
}

#[test]
fn a_cone_in_two_colors_stays_flat() {
    let mut body = pin(5.0);
    body.faces[7].color = Some(RED);
    let (ir, said) = written(&document(body));
    assert_eq!((said, arcs(&ir)), ([0, 0], 0));
    assert_eq!(ir.geometry.faces.len(), 2 + SIDES);
    assert_eq!(ir.model.appearance_bindings.len(), 1);
}

#[test]
fn a_tapered_hollow_is_found_in_its_own_shell() {
    let ends = [(2.0, 5.0), (8.0, 2.0)];
    let hollow = upright_cone([20.0, 15.0], ends, (0.0, TAU), false, 6 + 2);
    let [low, high] = &hollow.rims;
    // The faces look into the hollow.
    let mut faces = vec![
        flat(low.clone(), Vec::new()),
        flat(reversed(high), Vec::new()),
    ];
    faces.extend(facets(&hollow));
    let document = document(Body {
        cones: vec![hollow],
        cavities: vec![Cavity {
            faces,
            ..Default::default()
        }],
        ..solid(block(), Vec::new())
    });
    let (ir, said) = written(&document);
    assert_eq!(said, [0, 1]);
    assert_eq!(ir.geometry.shells.len(), 2);
    assert_eq!(counts(&ir), [6 + 4, 12 + 6, 8 + 4]);
    assert_volume(&ir, &document, 12_000.0 - PI * 6.0 * 39.0 / 3.0);
}

#[test]
fn a_pin_without_a_top_is_a_round_surface() {
    let mut body = pin(5.0);
    body.closed = false;
    body.faces.remove(1);
    body.cones[0].faces = (1..=SIDES).collect();
    let (ir, said) = written(&document(body));
    assert_eq!(said, [0, 1]);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(counts(&ir), [3, 6, 4]);
}
