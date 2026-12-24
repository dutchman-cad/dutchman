#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::verify::{Replay, ReplayedEdge};

fn feature() -> Value {
    json!({"id": "solidedge:model:feature#9", "name": "Bore", "ordinal": 1})
}

/// A blind hole of radius 2, 6 mm down from each of `starts`.
fn definition(starts: &[[f64; 3]]) -> Value {
    let placements: Vec<Value> = starts
        .iter()
        .map(|[x, y, z]| {
            json!({"kind": "directed", "position": {"x": x, "y": y, "z": z},
                "direction": {"x": 0.0, "y": 0.0, "z": -1.0}})
        })
        .collect();
    json!({"placements": placements,
        "shape": {"diameter": 4.0,
            "construction": {"kind": "form", "value": {"kind": {"kind": "simple"}}}},
        "extent": {"kind": "blind", "length": 6.0}})
}

fn written(definition: &Value) -> Vec<Value> {
    let model = json!({});
    let mut ctx = Context::testing(&model);
    ctx.target_version = "0.60.0".parse().unwrap();
    let last = map(&feature(), definition, &mut ctx, &mut Report::default()).unwrap();
    let mut rows = std::mem::take(&mut ctx.extra);
    rows.push(last);
    rows
}

#[test]
fn each_position_is_one_hole_measured_from_its_position() {
    let rows = written(&definition(&[[3.0, 4.0, 7.0], [7.0, 6.0, 7.0]]));
    let [first, second] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    assert_eq!(first["name"], "Bore (position 1)");
    assert_eq!(second["name"], "Bore");
    assert_eq!(first["position"], json!([3.0, 4.0, 7.0]));
    assert_eq!(second["position"], json!([7.0, 6.0, 7.0]));
    assert!(rows
        .iter()
        .all(|row| row["from_position"] == true && row["depth"] == "6 mm"));
}

#[test]
fn only_a_solid_edge_placement_without_an_entry_face_starts_at_its_point() {
    let stated = definition(&[[0.0, 0.0, 7.0]]);
    assert!(applies(&feature(), &stated));
    assert!(!applies(&json!({"id": "creo:model:feature#9"}), &stated));
    let mut on_face = stated;
    on_face["face"] = json!({"kind": "faces", "value": ["top"]});
    assert!(!applies(&feature(), &on_face));
}

/// The edge of a circle of radius 2 at height `z`.
fn rim(z: f64) -> ReplayedEdge {
    ReplayedEdge {
        start: [2.0, 0.0, z],
        end: [2.0, 0.0, z],
        mid: [-2.0, 0.0, z],
        length: 4.0 * std::f64::consts::PI,
        name: String::new(),
        index: None,
        circle: None,
        trace: Vec::new(),
    }
}

/// Settles one hole from z = 10 down on a replay that refuses `from_position` with `refusal`,
/// where the plain hole leaves the rims at `rims`.
fn settled(refusal: Option<&str>, rims: &[f64]) -> (Result<bool, String>, Value) {
    let mut history = History {
        features: vec![
            json!({"id": 1}),
            json!({"id": 2, "name": "Bore", "position": [0.0, 0.0, 10.0],
                "direction": [0.0, 0.0, -1.0], "from_position": true}),
        ],
        ..History::default()
    };
    let result = settle_one(&mut history, 1, 2, &mut |history, after, _| {
        Ok(after
            .iter()
            .map(|id| {
                let row = &history.features[1];
                match refusal.filter(|_| *id == 2 && row.get("from_position").is_some()) {
                    Some(why) => Err(why.to_owned()),
                    None => Ok(Replay {
                        bodies: vec![(
                            "Body".to_owned(),
                            if *id == 2 {
                                rims.iter().map(|z| rim(*z)).collect()
                            } else {
                                Vec::new()
                            },
                        )],
                        faces: Vec::new(),
                    }),
                }
            })
            .collect())
    });
    (result, history.features[1].clone())
}

#[test]
fn a_start_on_a_face_is_written_as_the_plain_hole() {
    let on_face =
        "feature \"Bore\" failed there: the hole's position is already on a face. Omit from_position";
    let (result, row) = settled(None, &[]);
    assert_eq!(result, Ok(true));
    assert_eq!(row["from_position"], true);
    let (result, row) = settled(Some(on_face), &[10.0, 4.0]);
    assert_eq!(result, Ok(true));
    assert!(row.get("from_position").is_none());
    // A plain hole that cuts behind the start is not the source's hole.
    let (result, _) = settled(Some(on_face), &[10.0, 16.0]);
    assert_eq!(result, Err(BEHIND.to_owned()));
    let (result, _) = settled(Some("feature \"Bore\" failed there: it meets no face"), &[]);
    assert!(result.is_err());
    let (result, _) = settled(Some("feature \"Other\" failed there: no"), &[]);
    assert_eq!(result, Ok(false));
}

/// Settles the side of a hole at sketch points that drills up from z = 10, on a replay that
/// leaves the rims at `plain` without `flip` and at `flipped` with it.
fn side_settled(plain: &[f64], flipped: &[f64]) -> (Result<bool, String>, Value) {
    let mut history = History {
        features: vec![
            json!({"id": 1}),
            json!({"id": 2, "name": "Bore", "position": [0.0, 0.0, 10.0],
                "direction": [0.0, 0.0, 1.0], "points": {"sketch": 7, "ids": ["p1"]}}),
        ],
        ..History::default()
    };
    let result = settle_one(&mut history, 1, 2, &mut |history, after, _| {
        let flip = history.features[1]["points"].get("flip").is_some();
        let rims = if flip { flipped } else { plain };
        Ok(after
            .iter()
            .map(|id| {
                Ok(Replay {
                    bodies: vec![(
                        "Body".to_owned(),
                        if *id == 2 {
                            rims.iter().map(|z| rim(*z)).collect()
                        } else {
                            Vec::new()
                        },
                    )],
                    faces: Vec::new(),
                })
            })
            .collect())
    });
    (result, history.features[1].clone())
}

#[test]
fn a_hole_at_sketch_points_is_flipped_where_it_drills_against_its_direction() {
    // A sketch on a face: SolidCraft already drills into the material.
    let (result, row) = side_settled(&[10.0, 16.0], &[]);
    assert_eq!(result, Ok(true));
    assert!(row["points"].get("flip").is_none());
    // A sketch plane inside the material: it drills down until flipped.
    let (result, row) = side_settled(&[10.0, 4.0], &[10.0, 16.0]);
    assert_eq!(result, Ok(true));
    assert_eq!(row["points"]["flip"], true);
    let (result, _) = side_settled(&[10.0, 4.0], &[10.0, 4.0]);
    assert_eq!(result, Err(WRONG_SIDE.to_owned()));
}
