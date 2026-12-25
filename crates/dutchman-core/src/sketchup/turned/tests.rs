use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::CadIr;
use dutchman_skp::{Body, Cavity, Document, Face, Point};

use super::super::cones::tests::{facets as slopes, upright_cone};
use super::super::round::tests::{
    arcs, block, checked, counts, document, flat, placed, reversed, solid, strips, upright, volume,
    SIDES,
};
use super::super::{CONES, ROUND_FACES};
use super::*;

const RED: [u8; 4] = [255, 0, 0, 255];

/// Part of a sphere or a torus about the z axis at `center`, as `rows` strips along a profile of
/// 10 mm that starts and turns by these angles. Its strips are the faces from number `first` on.
fn about_z(
    center: Point,
    ring: f64,
    (from, along): (f64, f64),
    rows: usize,
    sweep: f64,
    first: usize,
) -> Turned {
    let (full, whole) = (sweep == TAU, along == TAU);
    let columns = if full { SIDES } else { SIDES / 4 };
    let [x, y, z] = center;
    let rim = |row: usize| -> Vec<Point> {
        let (up, out) = (from + along * row as f64 / rows as f64).sin_cos();
        let across = ring + 10.0 * out;
        if across.abs() < 1e-9 {
            return vec![[x, y, z + 10.0 * up]];
        }
        (0..columns + usize::from(!full))
            .map(|i| {
                let (sin, cos) = (sweep * i as f64 / columns as f64).sin_cos();
                [x + across * cos, y + across * sin, z + 10.0 * up]
            })
            .collect()
    };
    Turned {
        center,
        axis: [0.0, 0.0, 1.0],
        ring_radius: ring,
        profile_radius: 10.0,
        start: [1.0, 0.0, 0.0],
        sweep,
        profile_start: from,
        profile_sweep: along,
        outward: true,
        profile_from_file: true,
        faces: (first..first + rows * columns).collect(),
        rims: (0..rows + usize::from(!whole)).map(rim).collect(),
        set: 0,
        beside: Vec::new(),
        beside_cones: Vec::new(),
    }
}

/// The flat facets it stands for.
fn facets(turned: &Turned) -> Vec<Face> {
    let rims = &turned.rims;
    let at = |row: usize, column: usize| {
        let rim = &rims[row % rims.len()];
        rim[column % rim.len()]
    };
    let columns = if turned.sweep == TAU {
        SIDES
    } else {
        SIDES / 4
    };
    let cell = |i: usize| {
        let (row, column) = (i / columns, i % columns);
        let mut outer = vec![
            at(row, column),
            at(row, column + 1),
            at(row + 1, column + 1),
            at(row + 1, column),
        ];
        outer.dedup();
        if !turned.outward {
            outer.reverse();
        }
        flat(outer, Vec::new())
    };
    (0..turned.faces.len()).map(cell).collect()
}

fn with(turned: Turned, mut faces: Vec<Face>) -> Body {
    faces.extend(facets(&turned));
    Body {
        turned: vec![turned],
        ..solid(faces, Vec::new())
    }
}

fn ball() -> Body {
    let ball = about_z([0.0; 3], 0.0, (-FRAC_PI_2, PI), SIDES / 2, TAU, 0);
    with(ball, Vec::new())
}

/// A rod of 20 mm with a half ball on top.
fn domed() -> Body {
    let rod = upright([0.0; 3], (10.0, 20.0), (0.0, TAU), true, 1);
    let quarter = (0.0, FRAC_PI_2);
    let mut dome = about_z([0.0, 0.0, 20.0], 0.0, quarter, SIDES / 4, TAU, 1 + SIDES);
    // The corners that both have are the same to the last bit.
    dome.rims[0] = rod.rims[1].clone();
    let mut faces = vec![flat(reversed(&rod.rims[0]), Vec::new())];
    faces.extend(strips(&rod));
    dome.beside = vec![rod];
    with(dome, faces)
}

const DOMED: f64 = PI * (2000.0 + 2000.0 / 3.0);

/// How many cylinders, and how many spheres and tori, the notes say were written, and the model.
fn written(document: &Document) -> (CadIr, [usize; 2]) {
    let (ir, report) = checked(document, &[ROUND_FACES, SPHERES_AND_TORI]);
    let said = [ROUND_FACES, SPHERES_AND_TORI].map(|code| {
        let mut losses = report.losses().iter();
        let note = losses.find(|loss| loss.code.as_deref() == Some(code));
        note.map_or(0, |note| {
            note.detail.split(' ').next().unwrap().parse().unwrap()
        })
    });
    (ir, said)
}

fn assert_near(measured: f64, wanted: f64) {
    assert!(
        (measured - wanted).abs() < 1e-6 * wanted,
        "{measured} is not {wanted}"
    );
}

fn tori(ir: &CadIr) -> Vec<(f64, f64)> {
    let surfaces = ir.geometry.surfaces.iter();
    surfaces
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)) => {
                Some((torus.major_radius().get(), torus.minor_radius().get()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_ball_is_two_halves() {
    let (ir, said) = written(&document(ball()));
    assert_eq!(said, [0, 1]);
    // Two arcs from pole to pole.
    assert_eq!(counts(&ir), [2, 2, 2]);
    assert_eq!(arcs(&ir), 2);
    assert_near(volume(&ir), PI * 4000.0 / 3.0);
}

#[test]
fn a_dome_shares_its_rim_with_the_rod_below() {
    let (ir, said) = written(&document(domed()));
    assert_eq!(said, [1, 1]);
    // Two circles of two arcs, two seams on the rod, and two arcs to the pole.
    assert_eq!(counts(&ir), [5, 8, 5]);
    assert_eq!(arcs(&ir), 6);
    assert_near(volume(&ir), DOMED);
}

/// The top of a ball that goes on into a taper without a crease, down to a flat floor.
fn tapered() -> Body {
    let start = FRAC_PI_2 / 3.0;
    let (sin, cos) = start.sin_cos();
    let rows = SIDES / 6;
    let profile = (start, FRAC_PI_2 - start);
    let mut dome = about_z([0.0, 0.0, 20.0], 0.0, profile, rows, TAU, 1 + SIDES);
    // 20 mm along the slope.
    let ends = [
        (20.0 + 10.0 * sin - 20.0 * cos, 10.0 * cos + 20.0 * sin),
        (20.0 + 10.0 * sin, 10.0 * cos),
    ];
    let mut cone = upright_cone([0.0; 2], ends, (0.0, TAU), true, 1);
    // The corners that both have are the same to the last bit.
    cone.rims[1] = dome.rims[0].clone();
    let mut faces = vec![flat(reversed(&cone.rims[0]), Vec::new())];
    faces.extend(slopes(&cone));
    dome.beside_cones = vec![cone];
    with(dome, faces)
}

#[test]
fn a_dome_goes_on_into_its_taper() {
    let (ir, report) = checked(&document(tapered()), &[CONES, SPHERES_AND_TORI]);
    for code in [CONES, SPHERES_AND_TORI] {
        let mut losses = report.losses().iter();
        assert!(losses.any(|loss| loss.code.as_deref() == Some(code)));
    }
    // The floor, and two faces for each of the two surfaces.
    assert_eq!(counts(&ir), [5, 8, 5]);
    let (sin, cos) = (FRAC_PI_2 / 3.0).sin_cos();
    let (low, high) = (10.0 * cos + 20.0 * sin, 10.0 * cos);
    let slope = 20.0 * cos * (low * low + low * high + high * high) / 3.0;
    // A cap of a ball of 10 mm that is 5 mm high.
    assert_near(volume(&ir), PI * (slope + 25.0 * 25.0 / 3.0));
}

#[test]
fn a_taper_stays_flat_with_the_dome_it_goes_with() {
    let mut body = tapered();
    body.turned[0].profile_from_file = false;
    let (ir, said) = written(&document(body));
    assert_eq!((said, arcs(&ir)), ([0, 0], 0));
}

#[test]
fn a_barrel_stays_flat() {
    // Its arc has its center 5 mm beyond the axis.
    let middle = (-FRAC_PI_2 / 3.0, FRAC_PI_2 / 1.5);
    let barrel = about_z([0.0; 3], -5.0, middle, SIDES / 6, TAU, 2);
    let ends = [&barrel.rims[0], &barrel.rims[SIDES / 6]];
    let faces = vec![
        flat(reversed(ends[0]), Vec::new()),
        flat(ends[1].clone(), Vec::new()),
    ];
    let (ir, said) = written(&document(with(barrel, faces)));
    assert_eq!((said, arcs(&ir)), ([0, 0], 0));
    assert_eq!(ir.geometry.faces.len(), 2 + SIDES * SIDES / 6);
}

#[test]
fn mirrored_and_evenly_scaled_placements_keep_a_dome() {
    for (size, turned) in [(1.0, -1.0), (2.0, 1.0), (2.0, -1.0)] {
        let axes = [
            [size * turned, 0.0, 0.0],
            [0.0, size, 0.0],
            [0.0, 0.0, size],
        ];
        let (ir, said) = written(&placed(axes, domed()));
        assert_eq!(said, [1, 1]);
        assert_eq!(counts(&ir), [5, 8, 5]);
        assert_near(volume(&ir), DOMED * size.powi(3));
    }
}

#[test]
fn an_unevenly_scaled_ball_stays_flat() {
    let wide = [[2.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let (ir, said) = written(&placed(wide, ball()));
    assert_eq!((said, arcs(&ir)), ([0, 0], 0));
    assert_eq!(ir.geometry.faces.len(), SIDES * SIDES / 2);
}

#[test]
fn a_ring_is_four_faces() {
    let ring = about_z([0.0; 3], 30.0, (0.0, TAU), SIDES, TAU, 0);
    let (ir, said) = written(&document(with(ring, Vec::new())));
    assert_eq!(said, [0, 1]);
    assert_eq!(counts(&ir), [4, 8, 4]);
    assert_eq!(arcs(&ir), 8);
    assert_eq!(tori(&ir), [(30.0, 10.0)]);
    assert_near(volume(&ir), TAU * 30.0 * PI * 100.0);
}

#[test]
fn a_bent_rod_ends_in_two_flat_circles() {
    let bend = about_z([0.0; 3], 30.0, (0.0, TAU), SIDES, FRAC_PI_2, 2);
    let end = |column: usize| -> Vec<Point> { bend.rims.iter().map(|rim| rim[column]).collect() };
    let faces = vec![
        flat(end(0), Vec::new()),
        flat(reversed(&end(SIDES / 4)), Vec::new()),
    ];
    let (ir, said) = written(&document(with(bend, faces)));
    assert_eq!(said, [0, 1]);
    assert_eq!(counts(&ir), [4, 6, 4]);
    assert_eq!(arcs(&ir), 6);
    assert_near(volume(&ir), FRAC_PI_2 * 30.0 * PI * 100.0);
}

#[test]
fn a_quarter_of_a_ball_ends_in_the_arcs_of_its_profile() {
    let part = about_z([0.0; 3], 0.0, (-FRAC_PI_2, PI), SIDES / 2, FRAC_PI_2, 2);
    // The poles have one corner, which is the first and the last.
    let first = |rim: &Vec<Point>| rim[0];
    let last = |rim: &Vec<Point>| rim[rim.len() - 1];
    let faces = vec![
        flat(part.rims.iter().map(first).collect(), Vec::new()),
        flat(part.rims.iter().rev().map(last).collect(), Vec::new()),
    ];
    let (ir, said) = written(&document(with(part, faces)));
    assert_eq!(said, [0, 1]);
    // Two arcs, and the line between the poles.
    assert_eq!(counts(&ir), [3, 3, 2]);
    assert_eq!(arcs(&ir), 2);
    assert_near(volume(&ir), PI * 1000.0 / 3.0);
}

#[test]
fn a_profile_that_the_file_does_not_state_stays_flat() {
    let mut body = domed();
    body.turned[0].profile_from_file = false;
    let (ir, said) = written(&document(body));
    assert_eq!((said, arcs(&ir)), ([0, 0], 0));
    assert_eq!(ir.geometry.faces.len(), 1 + SIDES + SIDES * SIDES / 4);
}

#[test]
fn a_set_stays_flat_when_a_part_of_it_has_to() {
    // One strip of the rod, and one facet of the dome.
    for face in [3, 1 + SIDES + 3] {
        let mut body = domed();
        body.faces[face].color = Some(RED);
        let (ir, said) = written(&document(body));
        assert_eq!((said, arcs(&ir)), ([0, 0], 0));
    }
}

#[test]
fn what_states_no_surface_refuses_its_whole_set() {
    let sound = domed().turned.remove(0);
    assert_eq!(grids(std::slice::from_ref(&sound)).len(), 2);

    let mut off = sound.clone();
    off.rims[1][2][0] += 0.01;
    assert!(grids(&[sound.clone(), off]).is_empty());

    // It would cross itself at the axis.
    let mut crossed = about_z([0.0; 3], 5.0, (0.0, FRAC_PI_2), 6, TAU, 0);
    assert!(grids(&[sound.clone(), crossed.clone()]).is_empty());
    crossed.set = 1;
    assert_eq!(grids(&[sound, crossed]).len(), 2);
}

/// A block of 120 x 90 x 40 mm with this hollow in it.
fn around(mut hollow: Turned) -> Document {
    hollow.outward = false;
    let mut faces = block();
    for at in faces.iter_mut().flat_map(|face| &mut face.outer) {
        let [x, y, z] = *at;
        *at = [3.0 * x, 3.0 * y, 4.0 * z];
    }
    document(Body {
        cavities: vec![Cavity {
            faces: facets(&hollow),
            ..Default::default()
        }],
        turned: vec![hollow],
        ..solid(faces, Vec::new())
    })
}

const AROUND: f64 = 120.0 * 90.0 * 40.0;

#[test]
fn a_ball_shaped_hollow_is_found_in_its_own_shell() {
    let ball = (-FRAC_PI_2, PI);
    let hollow = about_z([60.0, 45.0, 20.0], 0.0, ball, SIDES / 2, TAU, 6);
    let (ir, said) = written(&around(hollow));
    assert_eq!(said, [0, 1]);
    assert_eq!(ir.geometry.shells.len(), 2);
    assert_eq!(counts(&ir), [6 + 2, 12 + 2, 8 + 2]);
    assert_near(volume(&ir), AROUND - PI * 4000.0 / 3.0);
}

#[test]
fn a_ring_shaped_hollow_is_found_in_its_own_shell() {
    let hollow = about_z([60.0, 45.0, 20.0], 30.0, (0.0, TAU), SIDES, TAU, 6);
    let (ir, said) = written(&around(hollow));
    assert_eq!(said, [0, 1]);
    assert_eq!(counts(&ir), [6 + 4, 12 + 8, 8 + 4]);
    assert_eq!(tori(&ir), [(30.0, 10.0)]);
    assert_near(volume(&ir), AROUND - TAU * 30.0 * PI * 100.0);
}

#[test]
fn a_dome_without_a_floor_is_a_round_surface() {
    let quarter = (0.0, FRAC_PI_2);
    let dome = about_z([0.0; 3], 0.0, quarter, SIDES / 4, TAU, 0);
    let mut body = with(dome, Vec::new());
    body.closed = false;
    let (ir, said) = written(&document(body));
    assert_eq!(said, [0, 1]);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Sheet);
    // A circle of two arcs, and two arcs to the pole.
    assert_eq!(counts(&ir), [2, 4, 3]);
}
