use serde_json::{json, Value};

use super::*;

fn xyz(x: f64, y: f64, z: f64) -> Value {
    json!({"x": x, "y": y, "z": z})
}

/// A quarter of a cylinder of radius 5 about Z, from the X axis to the Y axis.
fn quarter() -> Value {
    let corners = [
        [5.0, 0.0, 0.0],
        [0.0, 5.0, 0.0],
        [0.0, 5.0, 10.0],
        [5.0, 0.0, 10.0],
    ];
    let point =
        |k: usize, c: &[f64; 3]| json!({"id": format!("p{k}"), "position": xyz(c[0], c[1], c[2])});
    let ring = 0..corners.len();
    json!({
        "surfaces": [{"id": "s", "geometry": {"kind": "solved", "value": {"kind": "cylinder",
            "origin": xyz(0.0, 0.0, 0.0), "axis": xyz(0.0, 0.0, 1.0),
            "ref_direction": xyz(1.0, 0.0, 0.0), "radius": 5.0}}}],
        "faces": [{"id": "f", "surface": "s", "loops": {"loops": ["l"]}}],
        "loops": [{"id": "l", "boundary": {"coedges": ["c0", "c1", "c2", "c3"]}}],
        "coedges": ring.clone().map(|k| json!({"id": format!("c{k}"), "edge": format!("e{k}")}))
            .collect::<Vec<_>>(),
        "edges": ring.clone().map(|k| json!({"id": format!("e{k}"),
            "ends": {"start": format!("v{k}"), "end": format!("v{}", (k + 1) % 4)}}))
            .collect::<Vec<_>>(),
        "vertices": ring.clone().map(|k| json!({"id": format!("v{k}"), "point": format!("p{k}")}))
            .collect::<Vec<_>>(),
        "points": corners.iter().enumerate().map(|(k, c)| point(k, c)).collect::<Vec<_>>(),
    })
}

/// A step whose stored face `f` lies `distance` from a coaxial cylinder of `radius`.
fn step(radius: f64, distance: f64) -> Value {
    json!({"id": "o", "name": "Skin", "definition": {"kind": "operation", "value": {
        "kind": "surface_offset", "value": {"body": "b", "hidden": true, "distance": distance,
            "faces": [{"face": "f", "source": {"kind": "cylinder", "origin": xyz(0.0, 0.0, 0.0),
                "axis": xyz(0.0, 0.0, 1.0), "radius": radius}}]}}}})
}

#[test]
fn an_offset_surface_picks_the_copied_face_and_keeps_the_side() {
    let model = quarter();
    let mut ctx = Context::testing(&model);
    // The stored face lies 3 mm outside a face of radius 2 and 3 mm inside one of radius 8.
    for (radius, distance) in [(2.0, 3.0), (8.0, -3.0)] {
        let feature = step(radius, distance);
        assert!(builds(&feature, &ctx));
        let row = map(&feature, operation(&feature), &mut ctx).unwrap();
        assert_eq!(row["type"], "surface_offset");
        assert_eq!(row["distance"], format!("{distance} mm"));
        assert_eq!(row["stays_surface"], true);
        assert_eq!(
            ctx.surface_bodies.last().map(|(_, body)| body.as_str()),
            Some("b")
        );
        assert!(row.get("corners").is_none(), "{row}");
        let at = row["faces"][0].as_array().unwrap();
        let half = radius * std::f64::consts::FRAC_1_SQRT_2;
        for coordinate in at.iter().take(2) {
            assert!((coordinate.as_f64().unwrap() - half).abs() < 1e-9, "{row}");
        }
        assert_eq!(
            row["body_names"][0].as_str(),
            ctx.hidden_surfaces.last().map(String::as_str)
        );
    }
}

#[test]
fn an_offset_surface_that_does_not_fit_its_stored_face_stays_left_out() {
    let model = quarter();
    let ctx = Context::testing(&model);
    // The stored face is 1 mm from a face of radius 4, not 3 mm.
    assert!(!builds(&step(4.0, 3.0), &ctx));
    assert!(!builds(&step(2.0, 0.0), &ctx));
}

#[test]
fn a_point_of_a_flat_copy_projects_back_onto_its_plane() {
    let plane =
        json!({"kind": "plane", "origin": xyz(1.0, 1.0, 2.0), "normal": xyz(0.0, 0.0, 2.0)});
    assert_eq!(project(&plane, [4.0, 5.0, 9.0]), Some([4.0, 5.0, 2.0]));
}
