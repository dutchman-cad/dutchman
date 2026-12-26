//! Steps of a PartDesign Body that has a Placement of its own.
#![cfg(feature = "freecad")]
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

#[path = "../support/freecad_placed_body.rs"]
#[allow(dead_code)]
mod support;

use dutchman_core::{ir_wire, read, Format, Model, Report};
use serde_json::Value;
use support::{tilted, Document, Stand, LEVEL};

fn read_document(document: &Document) -> Model {
    let dir = tempfile::tempdir().unwrap();
    let path = document.write(dir.path());
    read(Format::FreeCadDocument, &path, &mut Report::default()).unwrap()
}

fn one_body(stand: &Stand) -> Model {
    let mut document = Document::fixture();
    document.place("Body", "Body.Shape.brp", stand);
    read_document(&document)
}

fn wire(model: &Model) -> Value {
    ir_wire::to_value(&model.ir).unwrap()
}

fn numbers(value: &Value) -> [f64; 3] {
    ["x", "y", "z"].map(|axis| {
        value[axis]
            .as_f64()
            .unwrap_or_else(|| panic!("no {axis} in {value}"))
    })
}

fn assert_near(actual: [f64; 3], expected: [f64; 3], what: &str) {
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-9),
        "{what}: {actual:?} instead of {expected:?}"
    );
}

/// The origin, normal, and X axis of the plane of the sketch object called `name`. The name is in
/// the sketch's id; the sketch row itself has none.
fn plane(wire: &Value, name: &str) -> [[f64; 3]; 3] {
    let sketch = wire["model"]["sketches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|sketch| {
            let id = sketch["id"].as_str().unwrap();
            id.rsplit_once('#')
                .is_some_and(|(_, object)| object == name)
        })
        .unwrap_or_else(|| panic!("no sketch {name} in {}", wire["model"]["sketches"]));
    let frame = &sketch["placement"]["frame"];
    [&frame["origin"], &frame["normal"], &frame["u_axis"]].map(numbers)
}

fn assert_plane(wire: &Value, name: &str, expected: [[f64; 3]; 3]) {
    let actual = plane(wire, name);
    for (index, what) in ["origin", "normal", "X axis"].into_iter().enumerate() {
        assert_near(actual[index], expected[index], &format!("{name} {what}"));
    }
}

const T: f64 = 1.0 / 3.0;
/// Where the tilt of [`tilted`] takes Z and X, worked out by hand.
const TILTED_Z: [f64; 3] = [2.0 * T, -T, 2.0 * T];
const TILTED_X: [f64; 3] = [2.0 * T, 2.0 * T, -T];

#[test]
fn the_sketches_of_a_turned_and_moved_body_stand_where_the_body_does() {
    let wire = wire(&one_body(&Stand::new([10.0, 20.0, 30.0], tilted())));
    assert_plane(&wire, "PadSketch", [[10.0, 20.0, 30.0], TILTED_Z, TILTED_X]);
    // The pocket starts 10 mm up the pad: 10 * (2, -1, 2)/3 further.
    assert_plane(
        &wire,
        "PocketSketch",
        [
            [10.0 + 20.0 * T, 20.0 - 10.0 * T, 30.0 + 20.0 * T],
            TILTED_Z,
            TILTED_X,
        ],
    );
}

#[test]
fn the_finished_shape_of_a_placed_body_is_placed_once() {
    let stand = Stand::new([10.0, 20.0, 30.0], tilted());
    let model = one_body(&stand);
    let rows = model.ir.geometry.bodies[0].transform.unwrap().affine_rows();
    for (row, (turn, move_by)) in rows.iter().zip(stand.rows.iter().zip(stand.position)) {
        assert_near([row[0], row[1], row[2]], *turn, "turn");
        assert!((row[3] - move_by).abs() < 1e-9);
    }
}

#[test]
fn a_body_that_is_only_moved_keeps_its_directions() {
    let wire = wire(&one_body(&Stand::new([10.0, 20.0, 30.0], LEVEL)));
    let (z, x) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    assert_plane(&wire, "PadSketch", [[10.0, 20.0, 30.0], z, x]);
    assert_plane(&wire, "PocketSketch", [[10.0, 20.0, 40.0], z, x]);
}

#[test]
fn a_body_that_is_only_turned_keeps_its_origin() {
    let wire = wire(&one_body(&Stand::new([0.0; 3], tilted())));
    assert_plane(&wire, "PadSketch", [[0.0; 3], TILTED_Z, TILTED_X]);
    assert_plane(
        &wire,
        "PocketSketch",
        [[20.0 * T, -10.0 * T, 20.0 * T], TILTED_Z, TILTED_X],
    );
}

#[test]
fn two_bodies_with_different_placements_each_take_their_own() {
    let mut document = Document::fixture();
    document.add_second_body();
    document.place(
        "Body",
        "Body.Shape.brp",
        &Stand::new([10.0, 20.0, 30.0], tilted()),
    );
    document.place(
        "BodyB",
        "B_Body.Shape.brp",
        &Stand::new([-50.0, 0.0, 5.0], LEVEL),
    );
    let wire = wire(&read_document(&document));
    let (z, x) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    assert_plane(&wire, "PadSketch", [[10.0, 20.0, 30.0], TILTED_Z, TILTED_X]);
    assert_plane(&wire, "PadSketchB", [[-50.0, 0.0, 5.0], z, x]);
    assert_plane(&wire, "PocketSketchB", [[-50.0, 0.0, 15.0], z, x]);
}

#[test]
fn a_body_without_a_placement_keeps_its_steps_where_they_are() {
    let mut report = Report::default();
    let dir = tempfile::tempdir().unwrap();
    let path = Document::fixture().write(dir.path());
    let model = read(Format::FreeCadDocument, &path, &mut report).unwrap();
    assert!(model.ir.geometry.bodies[0].transform.is_none());
    let wire = wire(&model);
    let (z, x) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    assert_eq!(plane(&wire, "PadSketch"), [[0.0; 3], z, x]);
    assert_eq!(plane(&wire, "PocketSketch"), [[0.0, 0.0, 10.0], z, x]);
}

/// The part a file places, and where: the transforms on the way down, composed.
fn placed_part(model: &Model, above: Stand) -> (&Model, Stand) {
    let Some(assembly) = &model.assembly else {
        return (model, above);
    };
    assert_eq!(assembly.placements.len(), 1);
    let placement = &assembly.placements[0];
    let rows = placement.transform;
    let column = |axis: usize| above.direction([rows[0][axis], rows[1][axis], rows[2][axis]]);
    let (x, y, z) = (column(0), column(1), column(2));
    let here = Stand {
        position: above.point([rows[0][3], rows[1][3], rows[2][3]]),
        quaternion: above.quaternion,
        rows: [0, 1, 2].map(|row| [x[row], y[row], z[row]]),
    };
    placed_part(&assembly.parts[placement.part], here)
}

#[test]
fn a_body_in_an_app_part_is_placed_by_its_component_alone() {
    let mut document = Document::fixture();
    document.place(
        "Body",
        "Body.Shape.brp",
        &Stand::new([10.0, 20.0, 30.0], tilted()),
    );
    document.put_in_a_part(100.0);
    let model = read_document(&document);
    assert!(model.assembly.is_some());
    let (part, stand) = placed_part(&model, Stand::new([0.0; 3], LEVEL));
    // The component carries both placements, and the steps in it stay in the Body's frame.
    assert_near(stand.position, [110.0, 20.0, 30.0], "component position");
    assert_near(stand.direction([0.0, 0.0, 1.0]), TILTED_Z, "component Z");
    let wire = wire(part);
    let (z, x) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    assert_plane(&wire, "PadSketch", [[0.0; 3], z, x]);
    assert_plane(&wire, "PocketSketch", [[0.0, 0.0, 10.0], z, x]);
}

/// The edges and faces of the shapes stored before each step, as the step's picks are looked
/// up in them.
#[test]
fn the_stored_shapes_a_step_picks_from_stand_with_the_body() {
    let stand = Stand::new([10.0, 20.0, 30.0], tilted());
    let flat = wire(&read_document(&Document::fixture()));
    let placed = wire(&one_body(&stand));
    let states = |wire: &Value| {
        wire["model"]["feature_input_topologies"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let (flat, placed) = (states(&flat), states(&placed));
    assert_eq!(flat.len(), placed.len());
    // An id ends in the number of the location its shape is placed by. A Body with a Placement
    // has more locations in its file, so that number differs for the same edge or face.
    let same = |flat: &Value, placed: &Value| {
        let base = |id: &Value| {
            let id = id.as_str().unwrap();
            id.split_once("%40location")
                .map_or(id, |(base, _)| base)
                .to_owned()
        };
        assert_eq!(base(flat), base(placed));
    };
    let (mut edges, mut planes, mut again) = (0, 0, 0);
    for (flat, placed) in flat.iter().zip(&placed) {
        let rows = |state: &Value, key: &str| state[key].as_array().unwrap().clone();
        for key in ["edge_geometry", "face_geometry"] {
            assert_eq!(rows(flat, key).len(), rows(placed, key).len(), "{key}");
        }
        for (flat, placed) in rows(flat, "edge_geometry")
            .iter()
            .zip(&rows(placed, "edge_geometry"))
        {
            same(&flat["edge"], &placed["edge"]);
            let expected = stand.point(numbers(&flat["start"]));
            assert_near(numbers(&placed["start"]), expected, "edge start");
            edges += 1;
        }
        for (flat, placed) in rows(flat, "face_geometry")
            .iter()
            .zip(&rows(placed, "face_geometry"))
        {
            same(&flat["face"], &placed["face"]);
            assert_eq!(flat["surface"]["kind"], placed["surface"]["kind"]);
            if flat["surface"]["kind"] == "plane" {
                let origin = stand.point(numbers(&flat["surface"]["origin"]));
                assert_near(numbers(&placed["surface"]["origin"]), origin, "face origin");
                let normal = stand.direction(numbers(&flat["surface"]["normal"]));
                assert_near(numbers(&placed["surface"]["normal"]), normal, "face normal");
                planes += 1;
            }
            // The far end of the pad is its near end, placed again.
            if flat["surface"]["kind"] == "transformed" {
                assert_eq!(flat["surface"]["basis"], placed["surface"]["basis"]);
                let origin = |face: &Value| {
                    [0, 1, 2].map(|row| face["surface"]["transform"][row][3].as_f64().unwrap())
                };
                assert_near(origin(placed), stand.point(origin(flat)), "placed face");
                again += 1;
            }
        }
    }
    assert!(
        edges > 0 && planes > 0 && again > 0,
        "{edges} edges, {planes} planes, {again} placed again"
    );
}
