use serde_json::{json, Value};

use super::*;

fn xyz(x: f64, y: f64, z: f64) -> Value {
    json!({"x": x, "y": y, "z": z})
}

fn close(a: Option<V3>, b: V3) -> bool {
    a.is_some_and(|a| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9))
}

#[test]
fn a_point_of_an_offset_surface_projects_back_onto_its_source() {
    let cylinder = json!({"kind": "cylinder", "origin": xyz(0.0, 0.0, 0.0),
        "axis": xyz(0.0, 1.0, 0.0), "radius": 10.0});
    assert!(close(
        project(&cylinder, [0.0, 4.0, -13.0]),
        [0.0, 4.0, -10.0]
    ));
    let sphere = json!({"kind": "sphere", "center": xyz(1.0, 0.0, 0.0), "radius": -2.0});
    assert!(close(project(&sphere, [6.0, 0.0, 0.0]), [3.0, 0.0, 0.0]));
    // A tube of radius 2 about a ring of radius 10, offset to radius 5.
    let torus = json!({"kind": "torus", "center": xyz(0.0, 0.0, 0.0), "axis": xyz(0.0, 0.0, 1.0),
        "major_radius": 10.0, "minor_radius": 2.0});
    assert!(close(project(&torus, [10.0, 0.0, 5.0]), [10.0, 0.0, 2.0]));
    assert_eq!(project(&json!({"kind": "nurbs"}), [0.0; 3]), None);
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

/// The end at the quarter face, as an offset of a coaxial cylinder of `radius`.
fn end_from(radius: f64, distance: f64) -> Value {
    json!({"kind": "to_offset_surface", "distance": distance, "faces": [{"face": "f",
        "source": {"kind": "cylinder", "origin": xyz(0.0, 0.0, 0.0), "axis": xyz(0.0, 0.0, 1.0),
            "radius": radius}}]})
}

#[test]
fn the_offset_runs_past_the_copied_face_or_stops_short_of_it() {
    let model = quarter();
    let ctx = Context::testing(&model);
    // A source of radius 2 lies 3 mm inside the end face, one of radius 8 lies 3 mm outside it.
    for (radius, travel, sign) in [
        (2.0, 1.0, 1.0),
        (2.0, -1.0, -1.0),
        (8.0, 1.0, -1.0),
        (8.0, -1.0, 1.0),
    ] {
        let (point, offset) = side(&end_from(radius, 3.0), &ctx, [travel, 0.0, 0.0]).unwrap();
        let half = radius * std::f64::consts::FRAC_1_SQRT_2;
        assert!((point[0] - half).abs() < 1e-9 && (point[1] - half).abs() < 1e-9);
        assert_eq!(offset, sign * 3.0);
    }
}

#[test]
fn an_end_that_gives_no_single_face_or_side_is_refused() {
    let model = quarter();
    let ctx = Context::testing(&model);
    let why = side(&end_from(2.0, 3.0), &ctx, [0.0, 0.0, 1.0]).unwrap_err();
    assert!(why.contains("along the extrusion"), "{why}");
    // The end face is not 3 mm from this source, so it copies another face.
    let why = side(&end_from(4.0, 3.0), &ctx, [1.0, 0.0, 0.0]).unwrap_err();
    assert!(why.contains("several different faces"), "{why}");
    let mut older = Context::testing(&model);
    older.target_version = "0.64.0".parse().unwrap();
    let why = side(&end_from(2.0, 3.0), &older, [1.0, 0.0, 0.0]).unwrap_err();
    assert!(why.contains("SolidCraft 0.65"), "{why}");
}

#[test]
fn a_stated_place_picks_the_copied_face_on_its_half() {
    // Two quarters of a cylinder of radius 5 on opposite sides of Z, 3 mm outside their source.
    let mut model = quarter();
    let mut other = quarter();
    for point in other["points"].as_array_mut().unwrap() {
        for key in ["x", "y"] {
            point["position"][key] = json!(-point["position"][key].as_f64().unwrap());
        }
    }
    for (arena, rows) in other.as_object_mut().unwrap() {
        for row in rows.as_array_mut().unwrap() {
            let renamed = row.to_string();
            let mut renamed = renamed.replace("\"f\"", "\"g\"").replace("\"l\"", "\"m\"");
            for k in 0..4 {
                for name in ["c", "e", "v", "p"] {
                    renamed =
                        renamed.replace(&format!("\"{name}{k}\""), &format!("\"other-{name}{k}\""));
                }
            }
            if arena != "surfaces" {
                let row = serde_json::from_str(&renamed).unwrap();
                model[arena].as_array_mut().unwrap().push(row);
            }
        }
    }
    let ctx = Context::testing(&model);
    let mut end = end_from(2.0, 3.0);
    let mut second = end["faces"][0].clone();
    second["face"] = json!("g");
    end["faces"].as_array_mut().unwrap().push(second);
    let travel = [1.0, 0.0, 0.0];
    let (plain, offset) = side(&end, &ctx, travel).unwrap();
    assert!(plain[0] > 0.0 && offset > 0.0);
    // Nothing is known of the start, so the half that the sweep leaves by stays.
    for far in [true, false] {
        let placed = placed_side(&end, &ctx, travel, &Start::default(), far).unwrap();
        assert_eq!((placed.0, placed.1, placed.2.once), (plain, offset, false));
    }
    // From in front, the nearest place is on the other half.
    let before = Start::around([-9.0, 0.0, 4.0]);
    let near = placed_side(&end, &ctx, travel, &before, false).unwrap();
    assert!(near.0[0] < 0.0 && near.1 < 0.0 && !near.2.once, "{near:?}");
    let far = placed_side(&end, &ctx, travel, &before, true).unwrap();
    assert_eq!((far.0, far.1, far.2.once), (plain, offset, false));
    // With the leaving half listed last, an end at the nearest place that no volume can prove takes
    // the same copied face as one that states no place.
    let mut turned = end.clone();
    turned["faces"].as_array_mut().unwrap().reverse();
    for (end, start) in [(&end, &Start::default()), (&turned, &Start::default())] {
        let expected = side(end, &ctx, travel).unwrap();
        let mut stated = end.clone();
        stated["kind"] = json!("to_offset_surface");
        stated["far"] = json!(false);
        let stated = json!({"termination": stated});
        let mut ctx = Context::testing(&model);
        let got = super::super::side(&json!({}), Some(&stated), &mut ctx, travel, travel, start);
        let super::super::Side::ToObject(point, offset) = got.unwrap() else {
            panic!("the end waits for a proof");
        };
        assert_eq!((point, offset), (expected.0, Some(expected.1)));
    }
    // From the axis, both are the one place ahead.
    for far in [true, false] {
        let inside = Start::around([0.0, 0.0, 4.0]);
        let once = placed_side(&end, &ctx, travel, &inside, far).unwrap();
        assert_eq!((once.0, once.1, once.2.once), (plain, offset, true));
    }
}
