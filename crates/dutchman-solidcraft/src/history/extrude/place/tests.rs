#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

const TRAVEL: V3 = [1.0, 0.0, 0.0];

/// A cylinder of radius 5 about Z.
fn round(band: Option<(f64, f64)>, corners: &[V3]) -> Cylinder {
    Cylinder {
        origin: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        radius: 5.0,
        band,
        corners: corners.to_vec(),
    }
}

#[test]
fn outline_points_beside_a_cylinder_do_not_put_its_middle_ahead() {
    let cylinder = round(Some((0.0, 8.0)), &[]);
    // A profile 14 mm wide that starts inside: every outline point passes beside the cylinder.
    let wide = |x: f64| Start {
        samples: vec![[x, -7.0, 1.0], [x, 7.0, 1.0], [x, 7.0, 2.0], [x, -7.0, 2.0]],
        hull: Vec::new(),
    };
    assert!(!cylinder.settle(TRAVEL, &wide(-2.0), false).enters);
    assert!(cylinder.settle(TRAVEL, &wide(-6.0), false).enters);
    assert!(!cylinder.settle(TRAVEL, &wide(-6.0), true).enters);
    assert!(!cylinder.settle(TRAVEL, &Start::default(), false).enters);
    // Without a proven enclosure nothing is settled.
    let open = cylinder.settle(TRAVEL, &wide(-6.0), false);
    assert!(!open.once && !open.covered);
}

#[test]
fn a_part_of_a_cylinder_on_one_half_is_met_once() {
    let far = [[4.0, 3.0, 0.0], [4.0, -3.0, 0.0], [4.0, 3.0, 8.0]];
    let both = [[4.0, 3.0, 0.0], [-4.0, 3.0, 0.0], [-4.0, 3.0, 8.0]];
    let before = Start::around([-9.0, 0.0, 4.0]);
    for place in [true, false] {
        assert!(round(None, &far).settle(TRAVEL, &before, place).once);
        assert!(
            round(None, &far)
                .settle([-1.0, 0.0, 0.0], &before, place)
                .once
        );
        assert!(!round(None, &both).settle(TRAVEL, &before, place).once);
    }
}

#[test]
fn a_band_covers_only_a_profile_between_its_rims() {
    let covered = |start: V3, travel: V3| {
        let start = Start::around(start);
        round(Some((0.0, 8.0)), &[])
            .settle(travel, &start, true)
            .covered
    };
    assert!(covered([-9.0, 0.0, 4.0], TRAVEL));
    assert!(!covered([-9.0, 0.0, 8.0], TRAVEL));
    assert!(!covered([-9.0, 4.95, 4.0], TRAVEL));
    // A slanted sweep meets the cylinder at another height than it starts at.
    assert!(!covered([-9.0, 0.0, 4.0], [0.8, 0.0, 0.6]));
}

#[test]
fn only_the_nearest_place_on_a_sphere_agrees_with_solidcraft() {
    let sphere = |rims| Sphere {
        center: [0.0; 3],
        radius: 5.0,
        rims,
    };
    let settle = |rims, start: V3, far| sphere(rims).settle(TRAVEL, &Start::around(start), far);
    // The whole sphere, the half that is met first, the other half, and a face with an unread
    // boundary.
    let first = Some(vec![([0.0; 3], [-1.0, 0.0, 0.0])]);
    let last = Some(vec![([0.0; 3], [1.0, 0.0, 0.0])]);
    for (rims, covered) in [
        (Some(Vec::new()), true),
        (first, true),
        (last, false),
        (None, false),
    ] {
        let near = settle(rims.clone(), [-9.0, 0.0, 0.0], false);
        assert_eq!((near.once, near.covered), (false, covered), "{rims:?}");
        let far = settle(rims.clone(), [-9.0, 0.0, 0.0], true);
        assert_eq!((far.once, far.covered), (false, false), "{rims:?}");
        // From inside there is one place, whatever the face covers.
        for place in [true, false] {
            assert!(settle(rims.clone(), [0.0; 3], place).once);
        }
    }
    // Beside the sphere, and from a start that is not clear of it.
    let whole = Some(Vec::new());
    assert!(!settle(whole.clone(), [-9.0, 4.95, 0.0], false).covered);
    assert!(!settle(whole, [-4.0, 0.0, 0.0], false).covered);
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
        let settled = round(Some((0.0, 8.0)), &[]).settle(TRAVEL, &start, false);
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

/// Reads the face `f` on `surface`, bounded by `edges`, with a point inside it.
fn read(surface: Value, edges: &[Value], transform: Value, pick: V3) -> Option<Round> {
    let ids: Vec<String> = (0..edges.len()).map(|k| k.to_string()).collect();
    let named = |name: &str| -> Vec<String> { ids.iter().map(|k| format!("{name}{k}")).collect() };
    let rows = |row: &dyn Fn(usize) -> Value| (0..edges.len()).map(row).collect::<Vec<_>>();
    let model = json!({
        "bodies": [{"id": "b", "transform": transform}],
        "regions": [{"id": "r", "body": "b", "shells": ["shell"]}],
        "faces": [{"id": "f", "shell": "shell", "surface": "s", "loops": {"loops": ["l"]}}],
        "surfaces": [{"id": "s", "geometry": {"kind": "solved", "value": surface}}],
        "loops": [{"id": "l", "boundary": {"coedges": named("c")}}],
        "coedges": rows(&|k| json!({"id": format!("c{k}"), "edge": format!("e{k}")})),
        "curves": rows(&|k| json!({"id": format!("u{k}"),
            "geometry": {"kind": "solved", "value": edges[k]["curve"]}})),
        "edges": rows(&|k| json!({"id": format!("e{k}"),
            "carrier": {"curve": format!("u{k}"), "param_range": edges[k]["range"]},
            "ends": {"start": format!("a{k}"), "end": format!("b{k}")}})),
        "vertices": rows(&|k| json!({"id": format!("a{k}"), "point": format!("p{k}")}))
            .into_iter()
            .chain(rows(&|k| json!({"id": format!("b{k}"), "point": format!("q{k}")})))
            .collect::<Vec<_>>(),
        "points": rows(&|k| json!({"id": format!("p{k}"), "position": edges[k]["from"]}))
            .into_iter()
            .chain(rows(&|k| json!({"id": format!("q{k}"), "position": edges[k]["to"]})))
            .collect::<Vec<_>>(),
    });
    let mut ctx = Context::testing(&model);
    ctx.named_bodies = vec![("b".into(), "Body".into())];
    Round::read(&ctx, Some(&json!({"kind": "faces", "value": ["f"]})), pick)
}

fn circle(center: V3, radius: f64, turn: f64) -> Value {
    json!({"curve": {"kind": "circle", "center": xyz(center), "radius": radius,
            "axis": xyz([0.0, 0.0, 1.0])},
        "range": [0.0, turn], "from": xyz([radius, 0.0, center[2]]),
        "to": xyz([radius * turn.cos(), radius * turn.sin(), center[2]])})
}

#[test]
fn a_face_is_read_with_what_its_boundary_proves() {
    use std::f64::consts::{FRAC_PI_4, TAU};
    let cylinder = json!({"kind": "cylinder", "origin": xyz([0.0; 3]),
        "axis": xyz([0.0, 0.0, 1.0]), "radius": 5.0});
    let rims = [
        circle([0.0; 3], 5.0, TAU),
        circle([0.0, 0.0, 8.0], 5.0, TAU),
    ];
    let Some(Round::Cylinder(band)) = read(cylinder.clone(), &rims, Value::Null, [5.0, 0.0, 4.0])
    else {
        panic!("a whole band is a cylinder");
    };
    assert_eq!(band.band, Some((0.0, 8.0)));
    let entered = Settled {
        enters: true,
        ..Default::default()
    };
    assert_eq!(band.pick(TRAVEL, entered), Some([-5.0, 0.0, 4.0]));
    assert_eq!(band.pick(TRAVEL, Settled::default()), Some([5.0, 0.0, 4.0]));
    // Two short arcs keep only corners, and a long one proves nothing.
    let arcs = |turn: f64| {
        let edges = [
            circle([0.0; 3], 5.0, turn),
            circle([0.0, 0.0, 8.0], 5.0, turn),
        ];
        let Some(Round::Cylinder(part)) =
            read(cylinder.clone(), &edges, Value::Null, [5.0, 0.0, 4.0])
        else {
            panic!("a part of a cylinder is one");
        };
        assert_eq!(part.band, None);
        part.corners.len()
    };
    assert_eq!(arcs(FRAC_PI_4), 4);
    assert_eq!(arcs(4.0), 0);
    // A moved body has its faces elsewhere.
    let moved = json!([
        [1.0, 0.0, 0.0, 9.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0]
    ]);
    assert!(read(cylinder, &rims, moved, [5.0, 0.0, 4.0]).is_none());

    // The normal of a rim points to the side the face is on.
    let sphere = json!({"kind": "sphere", "center": xyz([0.0; 3]), "radius": 5.0});
    for (pick, normal) in [([0.0, 0.0, 5.0], 1.0), ([0.0, 0.0, -5.0], -1.0)] {
        let rim = [circle([0.0; 3], 5.0, TAU)];
        let Some(Round::Sphere(half)) = read(sphere.clone(), &rim, Value::Null, pick) else {
            panic!("half a sphere is one");
        };
        let rims = half.rims.unwrap();
        assert_eq!(rims.len(), 1);
        assert!((rims[0].1[2] - normal).abs() < 1e-12);
    }
}
