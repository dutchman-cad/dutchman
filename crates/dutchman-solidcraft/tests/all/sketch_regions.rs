//! Synthetic boundaries taken through design projection, writing, and optional kernel replay.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::{
    common, convert, cube_with_history, evaluated, history_line, pinched_region_writer, solidcraft,
    written_with,
};
use dutchman_core::{Model, Report, Writer};
use dutchman_solidcraft::{SolidCraftVersion, SolidCraftWriter, Verification, VersionGate};
use serde_json::{json, Value};

fn id(key: u32) -> String {
    format!("synthetic:design:sketch-entity#1.{key}")
}

fn model(curves: Vec<Value>, profile: Value) -> Model {
    let mut operation = common::extrude(1, Some(common::blind(3.0)), common::new_body());
    operation["value"]["profile"] = profile;
    let sketch = common::sketch_on(1, 1, "Outline", [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    common::with_design(
        cube_with_history(
            3.0,
            json!({"kind":"sketch_profiles","value":{"sketch":super::SKETCH,"profiles":[0]}}),
            None,
        ),
        vec![
            common::feature(
                1,
                "Outline",
                json!({"kind":"sketch","value":common::sketch_id(1)}),
            ),
            common::feature(2, "Prism", operation),
        ],
        vec![(sketch, curves)],
        vec![],
    )
}

fn rectangle() -> Vec<Value> {
    let corners = [[0., 0.], [20., 0.], [20., 10.], [0., 10.]];
    (0..4)
        .map(|i| common::line(1, i as u32 + 1, corners[i], corners[(i + 1) % 4]))
        .collect()
}

/// All loops are stated in one boundary: projection must discover which are holes.
fn touching_holes(two: bool) -> Model {
    let mut curves = rectangle();
    let centers = if two {
        vec![[7., 5.], [9., 5.]]
    } else {
        vec![[4., 1.]]
    };
    for (index, center) in centers.iter().enumerate() {
        curves.push(common::entity(
            1,
            index as u32 + 5,
            json!({"kind":"circle","value":{
            "center":{"u":center[0],"v":center[1]},"radius":1.0}}),
        ));
    }
    let outer: Vec<_> = (1..=curves.len() as u32)
        .map(|key| json!({"entity":id(key)}))
        .collect();
    let profile = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"sketch_region","value":{"sketch":common::sketch_id(1),
            "region":{"outer":outer,"holes":[]}}}}]}});
    model(curves, profile)
}

#[test]
fn touching_holes_reach_the_writer_as_one_region_outside_every_hole() {
    let _integration_test = crate::parallel_test();
    for two in [false, true] {
        let (document, report) = convert(
            &touching_holes(two),
            &pinched_region_writer("0.69.0".parse().unwrap()),
        );
        assert!(
            history_line(&report).starts_with("2 of 2 features rebuilt"),
            "{report:?}"
        );
        let extrude = document["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["type"] == "extrude")
            .unwrap();
        assert_eq!(extrude["profiles"]["type"], "points", "{extrude}");
        let points = extrude["profiles"]["points"].as_array().unwrap();
        assert_eq!(points.len(), 1);
        let (u, v) = (
            points[0][0].as_f64().unwrap(),
            points[0][1].as_f64().unwrap(),
        );
        assert!(u > 0. && u < 20. && v > 0. && v < 10.);
        let centers = if two {
            vec![[7., 5.], [9., 5.]]
        } else {
            vec![[4., 1.]]
        };
        assert!(centers.iter().all(|[x, y]| (u - x).hypot(v - y) > 1.));
    }
}

/// The divider runs past both sides. A native pick states a point in the lower region.
fn crossed_rectangle(picked: bool) -> Model {
    let mut curves = rectangle();
    curves.push(common::line(1, 5, [-5., 4.], [25., 4.]));
    let mut pick = json!({"target":{"kind":"native","value":{"within":{
        "kind":"sketch","value":common::sketch_id(1)}}}});
    if picked {
        pick["witness"] = json!({"curves":[],"point":{"x":2.,"y":2.,"z":0.}});
    }
    let mut result = model(
        curves,
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[pick]}}),
    );
    // The cube the model starts from matches neither region, so it can't choose one on behalf of
    // the source. Without a pick there is no body at all.
    if !picked {
        result.ir.geometry.bodies.clear();
    }
    result
}

#[test]
fn a_crossed_rectangle_requires_the_sources_region_pick() {
    let _integration_test = crate::parallel_test();
    let writer = SolidCraftWriter::new().verification(Verification::Off);
    let (document, report) = convert(&crossed_rectangle(true), &writer);
    assert!(
        history_line(&report).starts_with("2 of 2 features rebuilt"),
        "{report:?}"
    );
    assert!(document["features"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["type"] == "extrude"));
    // With no selected point and no stored body, a reason is required even when nothing can be written.
    let mut report = Report::default();
    let mut bytes = Vec::new();
    let result = writer.write(&crossed_rectangle(false), &mut bytes, &mut report);
    assert!(
        result.is_err() || !history_line(&report).starts_with("2 of 2 features rebuilt"),
        "{report:?}"
    );
    assert!(
        report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("region") || loss.detail.contains("boundary")),
        "{result:?}: {report:?}"
    );
}

fn check_body(measured: &Value, volume: f64, high: [f64; 3]) {
    let bodies = measured["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{measured}");
    // Circles are measured from a mesh, so permit tessellation error without losing a hole.
    assert!(
        (bodies[0]["volume_mm3"].as_f64().unwrap() - volume).abs() < 0.02,
        "{measured}: {volume}"
    );
    for (axis, expected) in high.into_iter().enumerate() {
        assert!(
            bodies[0]["bbox"]["min"][axis].as_f64().unwrap().abs() < 1e-6,
            "{measured}"
        );
        assert!(
            (bodies[0]["bbox"]["max"][axis].as_f64().unwrap() - expected).abs() < 1e-6,
            "{measured}"
        );
    }
}

#[test]
fn solidcraft_replays_touching_holes_and_the_picked_crossed_rectangle() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = solidcraft() else { return };
    let version: SolidCraftVersion =
        dutchman_solidcraft::solidcraft_version(&Verification::With(cli.clone()))
            .and_then(|line| {
                line.split_whitespace()
                    .last()?
                    .trim_start_matches('v')
                    .parse()
                    .ok()
            })
            .unwrap();
    if VersionGate::PinchedRegion.supported(version) {
        for two in [false, true] {
            let writer = pinched_region_writer(SolidCraftVersion::V0_54_0);
            let (bytes, _) = written_with(&touching_holes(two), &writer);
            // Rectangle area 200, minus one or two unit discs, times the height 3.
            let holes = if two { 2.0 } else { 1.0 };
            check_body(
                &evaluated(&cli, &bytes),
                (200. - holes * std::f64::consts::PI) * 3.,
                [20., 10., 3.],
            );
        }
    }
    let writer = SolidCraftWriter::new().verification(Verification::Off);
    let (bytes, _) = written_with(&crossed_rectangle(true), &writer);
    // Lower rectangle: width 20, height 4, extruded 3 => 240 mm³.
    check_body(&evaluated(&cli, &bytes), 240., [20., 4., 3.]);
}
