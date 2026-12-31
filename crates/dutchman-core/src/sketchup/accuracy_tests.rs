//! The accuracy stated for models that this adapter builds.

use std::f64::consts::{FRAC_PI_2, TAU};

use dutchman_skp::{Body, Cavity, Document, Face, Instance, Limits, Part, Point};

use super::round::tests::{block, reversed, strips, upright};
use super::{build, with_rigid_placements};
use crate::{stated_accuracy, Model, Report};

/// The side of the boxes, long enough for the reader to take a face as flat with corners off its
/// plane by a little.
const SIDE: f64 = 10_000.0;

/// How much the last corner is moved up. Its face then passes through that corner and the one
/// across, and leaves the two others half as far off.
const RAISED: f64 = 0.000_9;

/// A box from the origin, looking outward, with its last corner moved up by `raised`.
fn sides(raised: f64) -> Vec<Face> {
    let corner = |bits: usize| -> Point {
        let [x, y, z] = [1, 2, 4].map(|bit| if bits & bit == 0 { 0.0 } else { SIDE });
        [x, y, if bits == 7 { z + raised } else { z }]
    };
    [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ]
    .map(|side| Face {
        outer: side.map(corner).to_vec(),
        ..Default::default()
    })
    .to_vec()
}

fn solid(faces: Vec<Face>) -> Body {
    Body {
        faces,
        closed: true,
        ..Default::default()
    }
}

fn part(bodies: Vec<Body>) -> Part {
    Part {
        name: "Block".to_owned(),
        bodies,
        ..Default::default()
    }
}

/// The first part, placed at a size.
fn placed(scale: f64) -> Instance {
    let mut transform = [0.0; 16];
    for at in [0, 5, 10] {
        transform[at] = scale;
    }
    transform[15] = 1.0;
    Instance {
        part: 0,
        parent: None,
        name: None,
        transform,
        layer: None,
        hidden: false,
        color: None,
        material: None,
        attributes: Vec::new(),
    }
}

fn model(document: &Document) -> Model {
    let document = with_rigid_placements(document, &Limits::default()).unwrap();
    Model {
        ir: build(&document, &mut Report::default()).unwrap().into(),
        preview: None,
        linked_copies: Default::default(),
        fidelity: None,
        name: "Blocks".to_owned(),
        source_file: Some("blocks.skp".to_owned()),
        assembly: None,
        source_step: None,
        merge_bodies: false,
        openscad: None,
        configuration_geometry: Default::default(),
    }
}

fn loose(bodies: Vec<Body>) -> Model {
    model(&Document {
        parts: vec![part(bodies)],
        root: Some(0),
        ..Default::default()
    })
}

/// That the accuracy is the one for corners this far off: 20 times as much, rounded up.
fn assert_states(found: Option<f64>, off: f64) {
    let (found, wanted) = (found.unwrap(), off * 20.0);
    assert!(
        found >= wanted * (1.0 - 1e-6),
        "{found} is less than {wanted}"
    );
    assert!(found <= wanted * 1.1, "{found} is far more than {wanted}");
}

#[test]
fn an_exact_box_keeps_the_accuracy_of_the_model() {
    let model = loose(vec![solid(sides(0.0))]);
    assert_eq!(stated_accuracy(&model.ir), None);
}

#[test]
fn a_box_with_a_corner_off_its_plane_states_a_value_with_room() {
    let model = loose(vec![solid(sides(RAISED))]);
    assert_states(stated_accuracy(&model.ir), RAISED / 2.0);
    // What the checks and the STEP writer decide by is not looser for it.
    let exact = loose(vec![solid(sides(0.0))]);
    assert_eq!(model.ir.tolerances, exact.ir.tolerances);
}

#[test]
fn a_cavity_counts_too() {
    let mut inner = sides(RAISED);
    for face in &mut inner {
        for point in &mut face.outer {
            *point = point.map(|value| value + SIDE);
        }
        face.outer.reverse();
    }
    let mut outer = sides(0.0);
    for face in &mut outer {
        for point in &mut face.outer {
            *point = point.map(|value| value * 3.0);
        }
    }
    let mut hollow = solid(outer);
    hollow.cavities = vec![Cavity {
        faces: inner,
        ..Default::default()
    }];
    let model = loose(vec![hollow]);
    assert_states(stated_accuracy(&model.ir), RAISED / 2.0);
}

#[test]
fn an_arc_counts_between_its_ends() {
    // The top leans along X by 0.0001, about the line across the middle of the hole.
    let mut faces = block();
    for point in faces.iter_mut().flat_map(|face| &mut face.outer) {
        if point[2] == 10.0 {
            point[2] += (point[0] - 20.0) * 1e-4;
        }
    }
    // The two corners that the rim keeps are on that line, and so on the face.
    let place = [20.0, 15.0, 0.0];
    let hole = upright(place, (5.0, 10.0), (FRAC_PI_2, TAU), false, faces.len());
    let [low, high] = &hole.rims;
    faces[0].holes.push(low.clone());
    faces[1].holes.push(reversed(high));
    faces.extend(strips(&hole));
    let model = loose(vec![Body {
        cylinders: vec![hole],
        ..solid(faces)
    }]);
    // The hole is round, in two halves.
    assert_eq!(model.ir.geometry.faces.len(), 8);
    assert_states(stated_accuracy(&model.ir), 5.0 * 1e-4);
}

#[test]
fn never_more_than_a_thousandth_of_an_inch_is_stated() {
    // Built as it is: the reader would split such a face.
    let document = Document {
        parts: vec![part(vec![solid(sides(1.0))])],
        root: Some(0),
        ..Default::default()
    };
    let ir = build(&document, &mut Report::default()).unwrap();
    assert_eq!(stated_accuracy(&ir), Some(0.0254));
}

#[test]
fn a_short_edge_keeps_the_value_below_it() {
    let mut small = sides(0.0);
    for point in small.iter_mut().flat_map(|face| &mut face.outer) {
        *point = point.map(|value| value / SIDE * 0.03);
    }
    let model = loose(vec![solid(sides(RAISED)), solid(small)]);
    let found = stated_accuracy(&model.ir).unwrap();
    // A quarter of 0.03, rounded up, and still more than the corners are off.
    assert!((0.007_5 - 1e-9..0.007_7).contains(&found), "{found}");
}

#[test]
fn each_placed_part_states_its_own_accuracy_at_its_own_size() {
    let model = model(&Document {
        parts: vec![part(vec![solid(sides(RAISED))])],
        instances: vec![placed(1.0), placed(2.0)],
        ..Default::default()
    });
    assert_states(stated_accuracy(&model.ir), RAISED);
    let assembly = crate::local_assembly(&model).unwrap().unwrap();
    let mut found: Vec<f64> = assembly
        .parts
        .iter()
        .filter_map(|part| stated_accuracy(&part.ir))
        .collect();
    found.sort_by(f64::total_cmp);
    assert_eq!(found.len(), 2);
    assert_states(Some(found[0]), RAISED / 2.0);
    assert_states(Some(found[1]), RAISED);
}

#[test]
fn a_body_taken_out_of_the_model_states_its_own_accuracy() {
    let model = loose(vec![solid(sides(0.0)), solid(sides(RAISED))]);
    let bodies = model.ir.geometry.bodies.iter();
    let found: Vec<Option<f64>> = bodies
        .map(|body| {
            let alone = crate::with_bodies(&model, &[body.id.as_str()], "Block".to_owned());
            stated_accuracy(&alone.unwrap().ir)
        })
        .collect();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0], None);
    assert_states(found[1], RAISED / 2.0);
}
