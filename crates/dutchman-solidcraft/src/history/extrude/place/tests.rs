#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

const TRAVEL: V3 = [1.0, 0.0, 0.0];

/// A cylinder of radius 5 about Z.
fn round(band: Option<(f64, f64)>) -> Cylinder {
    Cylinder {
        origin: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        radius: 5.0,
        band,
    }
}

#[test]
fn outline_points_beside_a_cylinder_do_not_put_its_middle_ahead() {
    let cylinder = round(Some((0.0, 8.0)));
    // A profile 14 mm wide that starts inside: every outline point passes beside the cylinder.
    let wide = |x: f64| Start {
        samples: vec![[x, -7.0, 1.0], [x, 7.0, 1.0], [x, 7.0, 2.0], [x, -7.0, 2.0]],
        hull: Vec::new(),
        area: 14.0,
    };
    assert!(!cylinder.settle(TRAVEL, &wide(-2.0), false, 0.0).enters);
    assert!(cylinder.settle(TRAVEL, &wide(-6.0), false, 0.0).enters);
    assert!(!cylinder.settle(TRAVEL, &wide(-6.0), true, 0.0).enters);
    assert!(
        !cylinder
            .settle(TRAVEL, &Start::default(), false, 0.0)
            .enters
    );
    // Without a proven enclosure nothing is settled.
    let open = cylinder.settle(TRAVEL, &wide(-6.0), false, 0.0);
    assert!(!open.once && !open.covered);
}

#[test]
fn an_offset_that_brings_the_face_closer_leaves_less_room_to_start_in() {
    let once = |x: f64, inset: f64| {
        let start = Start::around([x, 0.0, 4.0]);
        round(None).settle(TRAVEL, &start, false, inset).once
    };
    // Moved in by 2 mm, the end surface has a radius of 3 mm and the start lies outside it.
    assert!(once(-4.0, 0.0));
    assert!(!once(-4.0, 2.0));
    assert!(once(-1.0, 2.0));
    let sphere = Sphere {
        center: [0.0; 3],
        radius: 5.0,
    };
    let start = Start::around([-4.0, 0.0, 0.0]);
    assert!(sphere.settle(TRAVEL, &start, 0.0).once);
    assert!(!sphere.settle(TRAVEL, &start, 2.0).once);
}

#[test]
fn the_two_places_are_as_far_apart_as_the_shortest_line_between_them() {
    let sphere = Sphere {
        center: [0.0, 0.0, 4.0],
        radius: 5.0,
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    // The outermost lines pass 3.1 mm beside the axis, and 0.1 mm of height besides.
    let start = Start::around([-9.0, 3.0, 4.0]);
    let apart = round(None).settle(TRAVEL, &start, false, 0.0).apart;
    assert!(near(apart, 2.0 * (25.0_f64 - 3.1 * 3.1).sqrt()), "{apart}");
    let apart = sphere.settle(TRAVEL, &start, 0.0).apart;
    assert!(near(apart, 2.0 * (25.0_f64 - 3.1 * 3.1 - 0.01).sqrt()));
    assert!(near(start.volume(apart), 0.04 * apart));
    // Beside the round, and from inside it, nothing is known to lie between two places.
    for at in [[-9.0, 5.0, 4.0], [-4.95, 0.0, 4.0], [0.0, 0.0, 4.0]] {
        let start = Start::around(at);
        let settled = round(None).settle(TRAVEL, &start, false, 0.0);
        assert_eq!(settled.apart, 0.0, "{at:?}");
        assert_eq!(sphere.settle(TRAVEL, &start, 0.0).apart, 0.0, "{at:?}");
    }
}

#[test]
fn a_band_covers_only_a_profile_between_its_rims() {
    let covered = |start: V3, travel: V3| {
        let start = Start::around(start);
        round(Some((0.0, 8.0)))
            .settle(travel, &start, true, 0.0)
            .covered
    };
    assert!(covered([-9.0, 0.0, 4.0], TRAVEL));
    assert!(!covered([-9.0, 0.0, 8.0], TRAVEL));
    assert!(!covered([-9.0, 4.95, 4.0], TRAVEL));
    // A slanted sweep meets the cylinder at another height than it starts at.
    assert!(!covered([-9.0, 0.0, 4.0], [0.8, 0.0, 0.6]));
}

#[test]
fn a_start_offset_moves_every_point_of_a_thin_profile() {
    let line = |id: &str, a: [f64; 2], b: [f64; 2]| {
        json!({"id": id, "sketch": "sketch", "geometry": {"kind": "line",
            "start": {"u": a[0], "v": a[1]}, "end": {"u": b[0], "v": b[1]}}})
    };
    let model = json!({
        "sketches": [{"id": "sketch", "placement": {"kind": "resolved", "frame": {
            "origin": {"x": -9.0, "y": 0.0, "z": 0.0}, "u_axis": {"x": 0.0, "y": 1.0, "z": 0.0},
            "normal": {"x": 1.0, "y": 0.0, "z": 0.0}}}}],
        "sketch_entities": [line("a", [0.0, 1.0], [1.0, 1.0]), line("b", [1.0, 1.0], [1.0, 2.0])],
    });
    let ctx = Context::testing(&model);
    // The definition of a thin extrude picks curves and states its own start.
    let start = |offset: f64| {
        let definition = json!({"profile": {"kind": "planar", "value": {"kind": "sketch_entities",
                "value": {"sketch": "sketch", "entities": ["a", "b"]}}},
            "start": {"kind": "offset_profile_plane", "offset": offset}});
        Start::of(&definition, "sketch", &ctx, TRAVEL, false)
    };
    for (offset, x, enters) in [(0.0, -9.0, true), (9.0, 0.0, false)] {
        let start = start(offset);
        assert!(start.samples.len() > 2 && start.hull.is_empty());
        assert!(start
            .samples
            .iter()
            .all(|point| (point[0] - x).abs() < 1e-9));
        let settled = round(Some((0.0, 8.0))).settle(TRAVEL, &start, false, 0.0);
        assert_eq!(settled.enters, enters);
        // The walls reach past the curves, so the curves prove nothing.
        assert!(!settled.once && !settled.covered);
    }
    let elsewhere = json!({"start": {"kind": "from_face"}});
    let unknown = Start::of(&elsewhere, "sketch", &ctx, TRAVEL, true);
    assert!(unknown.samples.is_empty() && unknown.hull.is_empty());
}

fn xyz([x, y, z]: V3) -> Value {
    json!({"x": x, "y": y, "z": z})
}

/// Reads the face `f` of radius 5 about Z between whole or part circles at these heights.
fn read(heights: [f64; 2], turn: f64, transform: Value) -> Option<Round> {
    let edge = |k: usize, z: f64| {
        (
            json!({"id": format!("c{k}"), "edge": format!("e{k}")}),
            json!({"id": format!("e{k}"),
                "carrier": {"curve": format!("u{k}"), "param_range": [0.0, turn]}}),
            json!({"id": format!("u{k}"), "geometry": {"kind": "solved", "value": {
                "kind": "circle", "center": xyz([0.0, 0.0, z]), "radius": 5.0,
                "axis": xyz([0.0, 0.0, 1.0])}}}),
        )
    };
    let [low, high] = heights;
    let (a, b) = (edge(0, low), edge(1, high));
    let model = json!({
        "bodies": [{"id": "b", "transform": transform}],
        "regions": [{"id": "r", "body": "b", "shells": ["shell"]}],
        "faces": [{"id": "f", "shell": "shell", "surface": "s", "loops": {"loops": ["l"]}}],
        "surfaces": [{"id": "s", "geometry": {"kind": "solved", "value": {"kind": "cylinder",
            "origin": xyz([0.0; 3]), "axis": xyz([0.0, 0.0, 1.0]), "radius": 5.0}}}],
        "loops": [{"id": "l", "boundary": {"coedges": ["c0", "c1"]}}],
        "coedges": [a.0, b.0], "edges": [a.1, b.1], "curves": [a.2, b.2],
    });
    let mut ctx = Context::testing(&model);
    ctx.named_bodies = vec![("b".into(), "Body".into())];
    Round::read(&ctx, Some(&json!({"kind": "faces", "value": ["f"]})))
}

#[test]
fn a_face_of_the_finished_design_covers_nothing_at_an_earlier_step() {
    use std::f64::consts::{FRAC_PI_2, TAU};
    let found = read([0.0, 8.0], TAU, Value::Null).unwrap();
    let start = Start::around([-9.0, 0.0, 4.0]);
    // The same band in the step's input covers the profile.
    let input = round(Some((0.0, 8.0)));
    for far in [true, false] {
        let settled = found.settle(TRAVEL, &start, far, 0.0);
        assert!(!settled.once && !settled.covered);
        assert!(input.settle(TRAVEL, &start, far, 0.0).covered);
        let Round::Cylinder(cylinder) = &found else {
            panic!("the face lies on a cylinder");
        };
        let x = if far { 5.0 } else { -5.0 };
        assert_eq!(cylinder.pick(TRAVEL, settled), Some([x, 0.0, 4.0]));
    }
    // A quarter that a later step left says nothing of the half it cut away.
    let part = read([0.0, 8.0], FRAC_PI_2, Value::Null).unwrap();
    let settled = part.settle(TRAVEL, &start, false, 0.0);
    assert!(!settled.once && !settled.covered);
    // The cylinder itself still says that a sweep from inside it meets it once.
    let inside = Start::around([0.0, 0.0, 4.0]);
    assert!(part.settle(TRAVEL, &inside, false, 0.0).once);
    // A moved body has its faces elsewhere.
    let moved = json!([
        [1.0, 0.0, 0.0, 9.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0]
    ]);
    assert!(read([0.0, 8.0], TAU, moved).is_none());
}

#[test]
fn a_known_area_leaves_out_what_it_cannot_measure() {
    let square = |name: &str, low: f64, high: f64| -> (Vec<Value>, Value) {
        let corners = [[low, low], [high, low], [high, high], [low, high]];
        let ids: Vec<String> = (0..4).map(|k| format!("{name}{k}")).collect();
        let lines = (0..4)
            .map(|k| {
                let (a, b) = (corners[k], corners[(k + 1) % 4]);
                json!({"id": ids[k], "sketch": "sketch", "geometry": {"kind": "line",
                    "start": {"u": a[0], "v": a[1]}, "end": {"u": b[0], "v": b[1]}}})
            })
            .collect();
        (
            lines,
            json!(ids
                .iter()
                .map(|id| json!({"entity": id}))
                .collect::<Vec<_>>()),
        )
    };
    let (mut lines, outer) = square("outer", 0.0, 4.0);
    let (inner, hole) = square("inner", 1.0, 2.0);
    lines.extend(inner);
    let model = json!({"sketches": [{"id": "sketch", "profiles": [outer, hole]}],
        "sketch_entities": lines});
    let ctx = Context::testing(&model);
    let ring = json!({"kind": "loops", "outer": 0, "holes": [1]});
    let area = |regions: Value| {
        let profile = json!({"kind": "sketch_regions",
            "value": {"sketch": "sketch", "regions": regions}});
        profile::known_area(Some(&profile), &ctx)
    };
    assert!((area(json!([ring])) - 15.0).abs() < 1e-9);
    assert!((area(json!([ring, {"kind": "trimmed"}])) - 15.0).abs() < 1e-9);
    assert_eq!(area(json!([{"kind": "trimmed"}])), 0.0);
    assert_eq!(profile::known_area(None, &ctx), 0.0);
}
