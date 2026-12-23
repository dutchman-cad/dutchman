#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::f64::consts::PI;

use super::*;

/// Maps one drawn primitive placed at (1, 2, 3), its x axis along model y.
fn drawn(solid: Value) -> Result<(Vec<Value>, Value), String> {
    let model = json!({});
    let mut ctx = Context::testing(&model);
    ctx.target_version = crate::SolidCraftVersion::V0_60_0;
    ctx.builds = true;
    let mut solid = solid;
    solid["drawn"] = json!(true);
    let definition = json!({"op": "cut", "solid": solid, "placement": [
        [0.0, -1.0, 0.0, 1.0], [1.0, 0.0, 0.0, 2.0], [0.0, 0.0, 1.0, 3.0]]});
    let out = primitive(
        &json!({"id": "fcstd:design:feature#Solid", "name": "Solid"}),
        &definition,
        &mut ctx,
    )?;
    Ok((std::mem::take(&mut ctx.extra), out))
}

/// Area enclosed by a sketch of lines and arcs that make one outline in drawing order.
fn area(entities: &[Value]) -> f64 {
    let at = |point: &Value| [point["u"].as_f64().unwrap(), point["v"].as_f64().unwrap()];
    let mut twice = 0.0;
    for entity in entities {
        let geometry = &entity["geometry"];
        let (center, along, across, turn, bounds) = match geometry["kind"].as_str().unwrap() {
            "line" => {
                let ([a, b], [c, d]) = (at(&geometry["start"]), at(&geometry["end"]));
                twice += a * d - c * b;
                continue;
            }
            "arc" => {
                let radius = geometry["radius"].as_f64().unwrap();
                let ends = [&geometry["start_angle"], &geometry["end_angle"]];
                (at(&geometry["center"]), radius, radius, 0.0, ends)
            }
            "ellipse" => (
                at(&geometry["center"]),
                geometry["major_radius"].as_f64().unwrap(),
                geometry["minor_radius"].as_f64().unwrap(),
                geometry["major_angle"].as_f64().unwrap(),
                [&geometry["bounds"][0], &geometry["bounds"][1]],
            ),
            other => panic!("{other}"),
        };
        let [from, to] = bounds.map(|bound| bound.as_f64().unwrap());
        let place = |t: f64| {
            let (u, v) = (along * t.cos(), across * t.sin());
            [
                center[0] + u * turn.cos() - v * turn.sin(),
                center[1] + u * turn.sin() + v * turn.cos(),
            ]
        };
        const STEPS: usize = 20_000;
        for step in 0..STEPS {
            let t = |n: usize| from + (to - from) * n as f64 / STEPS as f64;
            let ([a, b], [c, d]) = (place(t(step)), place(t(step + 1)));
            twice += a * d - c * b;
        }
    }
    (twice / 2.0).abs()
}

#[test]
fn an_arc_and_its_corners_close_on_the_sector_they_bound() {
    let sector = Round::circle([0.0, 0.0], 4.0).closed(0.0, 2.0, &[[0.0, 0.0]]);
    assert_eq!(sector.len(), 3);
    assert!((area(&sector) - 16.0).abs() < 1e-5);
    // Half a circle ends on the axis, so only the axis itself closes it.
    let half = Round::circle([0.0, 0.0], 4.0).closed(0.0, PI, &[[-4.0, 0.0], [4.0, 0.0]]);
    assert_eq!(half.len(), 2);
    assert!((area(&half) - 8.0 * PI).abs() < 1e-5);
}

#[test]
fn both_ways_an_ellipse_lies_enclose_half_of_it() {
    for (along, across) in [(3.0, 5.0), (5.0, 3.0)] {
        let round = Round {
            center: [0.0, 0.0],
            along,
            across,
        };
        let half = round.closed(0.0, PI, &[[-along, 0.0], [along, 0.0]]);
        assert!((area(&half) - 7.5 * PI).abs() < 1e-5);
    }
}

#[test]
fn a_part_sphere_turns_half_its_section_about_its_own_axis() {
    let (sketches, out) = drawn(
        json!({"kind": "sphere", "radius": 4.0, "latitudes": [-0.5, 1.0], "longitude": PI / 2.0}),
    )
    .unwrap();
    let [sketch] = sketches.as_slice() else {
        panic!("{sketches:?}")
    };
    assert_eq!(sketch["plane"]["plane"]["origin"], json!([1.0, 2.0, 3.0]));
    assert_eq!(sketch["plane"]["plane"]["x_dir"], json!([0.0, 0.0, 1.0]));
    assert_eq!(sketch["plane"]["plane"]["y_dir"], json!([0.0, 1.0, 0.0]));
    assert_eq!(sketch["sketch"]["curves"].as_array().unwrap().len(), 4);
    assert_eq!(out["type"], "revolve");
    assert_eq!(out["name"], "Solid");
    assert_eq!(out["operation"], "cut");
    assert_eq!(out["angle"], "90 deg");
    assert_eq!(out["sketch"], sketch["id"]);
    assert_eq!(out["axis"]["dir"], json!([0.0, 0.0, 1.0]));
}

#[test]
fn boxes_and_prisms_are_extruded_and_wedges_lofted() {
    let (sketches, out) = drawn(json!({"kind": "box", "size": [8.0, 6.0, 4.0]})).unwrap();
    assert_eq!(sketches[0]["sketch"]["curves"].as_array().unwrap().len(), 4);
    assert_eq!(out["extent"]["distance"], "4 mm");
    let (sketches, out) =
        drawn(json!({"kind": "prism", "sides": 6.0, "radius": 4.0, "height": 5.0})).unwrap();
    assert_eq!(sketches[0]["sketch"]["curves"].as_array().unwrap().len(), 6);
    assert_eq!(out["type"], "extrude");
    let (sketches, out) = drawn(json!({"kind": "wedge", "y": [1.0, 5.0],
        "base": [0.0, 8.0, 0.0, 8.0], "top": [2.0, 6.0, 2.0, 6.0]}))
    .unwrap();
    assert_eq!(out["type"], "loft");
    assert_eq!(out["sections"].as_array().unwrap().len(), 2);
    // The wedge's own y runs along model -x.
    assert_eq!(
        sketches[0]["plane"]["plane"]["origin"],
        json!([0.0, 2.0, 3.0])
    );
    assert_eq!(
        sketches[1]["plane"]["plane"]["origin"],
        json!([-4.0, 2.0, 3.0])
    );
}

#[test]
fn shapes_that_cannot_be_drawn_are_refused() {
    for (solid, reason) in [
        (
            json!({"kind": "wedge", "y": [0.0, 4.0], "base": [0.0, 8.0, 0.0, 8.0],
                "top": [2.0, 2.0, 2.0, 6.0]}),
            "narrows",
        ),
        (
            json!({"kind": "torus", "radii": [2.0, 3.0], "latitudes": [-PI, PI],
                "longitude": 1.0}),
            "reaches its own axis",
        ),
        (
            json!({"kind": "prism", "sides": 2.5, "radius": 4.0, "height": 5.0}),
            "number of sides",
        ),
        (
            json!({"kind": "box", "size": [8.0, 0.0, 4.0]}),
            "zero or negative size",
        ),
    ] {
        assert!(drawn(solid).unwrap_err().contains(reason), "{reason}");
    }
}
