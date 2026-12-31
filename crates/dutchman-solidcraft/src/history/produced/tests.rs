use super::*;
use serde_json::json;

fn line(id: &str, a: [f64; 2], b: [f64; 2]) -> Value {
    json!({"id":id,"geometry":{"kind":"line","start":{"u":a[0],"v":a[1]},"end":{"u":b[0],"v":b[1]}}})
}

fn circle(id: &str, radius: f64) -> Value {
    json!({"id":id,"geometry":{"kind":"circle","center":{"u":5.0,"v":5.0},"radius":radius}})
}

/// A 10 mm square with a circular hole, swept 4 mm along Z.
fn square() -> (Value, Vec<Value>, Swept) {
    let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    let mut entities: Vec<Value> = (0..4)
        .map(|i| line(&format!("l{i}"), corners[i], corners[(i + 1) % 4]))
        .collect();
    entities.push(circle("hole", 2.0));
    let outer: Vec<Value> = (0..4).map(|i| json!({"entity":format!("l{i}")})).collect();
    let sketch = json!({"profiles":[outer, [{"entity":"hole"}]]});
    let swept = Swept {
        end: End {
            origin: [0.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
            height: 4.0,
            travel: 1.0,
        },
        base: 0.0,
        sketch: "sketch".into(),
        loops: None,
    };
    (sketch, entities, swept)
}

fn plane(origin: [f64; 3], normal: [f64; 3]) -> Value {
    json!({"kind":"plane","origin":{"x":origin[0],"y":origin[1],"z":origin[2]},
        "normal":{"x":normal[0],"y":normal[1],"z":normal[2]}})
}

fn cylinder(center: [f64; 2], radius: f64) -> Value {
    json!({"kind":"cylinder","origin":{"x":center[0],"y":center[1],"z":9.0},
        "axis":{"x":0.0,"y":0.0,"z":-1.0},"radius":radius})
}

fn found(surface: Value, change: impl FnOnce(&mut Value, &mut Vec<Value>)) -> Result<V3, String> {
    let (mut sketch, mut entities, swept) = square();
    change(&mut sketch, &mut entities);
    point(
        &surface,
        &sketch,
        &entities.iter().collect::<Vec<_>>(),
        &swept,
        Trim::default(),
    )
}

#[test]
fn the_end_and_start_caps_are_clear_of_the_hole() {
    for height in [4.0, 0.0] {
        let p = found(plane([50.0, 50.0, height], [0.0, 0.0, -1.0]), |_, _| {}).unwrap();
        assert_eq!(p[2], height);
        assert!(p[0] > 0.0 && p[0] < 10.0 && p[1] > 0.0 && p[1] < 10.0);
        assert!((p[0] - 5.0).hypot(p[1] - 5.0) > 2.0);
    }
}

#[test]
fn a_side_face_is_the_one_line_on_the_plane() {
    let p = found(plane([10.0, 0.0, 0.0], [1.0, 0.0, 0.0]), |_, _| {}).unwrap();
    assert_eq!(p, [10.0, 5.0, 2.0]);
    let p = found(cylinder([5.0, 5.0], 2.0), |_, _| {}).unwrap();
    assert!(((p[0] - 5.0).hypot(p[1] - 5.0) - 2.0).abs() < 1e-9);
    assert_eq!(p[2], 2.0);
}

#[test]
fn a_surface_that_fits_no_face_is_refused() {
    for surface in [
        plane([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]),
        plane([3.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        plane([0.0, 0.0, 4.0], [0.0, 0.6, 0.8]),
        cylinder([5.0, 5.0], 3.0),
    ] {
        assert_eq!(found(surface, |_, _| {}), Err(NONE.to_owned()));
    }
}

#[test]
fn a_surface_that_fits_two_faces_is_refused() {
    let side = found(plane([0.0, 0.0, 0.0], [0.0, 1.0, 0.0]), |_, entities| {
        entities.splice(2..3, [line("l2", [20.0, 0.0], [30.0, 0.0])]);
    });
    assert_eq!(side, Err(MANY.to_owned()));
    // Two loops side by side sweep two end caps on one plane.
    let cap = found(plane([0.0, 0.0, 4.0], [0.0, 0.0, 1.0]), |_, entities| {
        entities.splice(
            4..,
            [json!({"id":"hole",
                "geometry":{"kind":"circle","center":{"u":50.0,"v":5.0},"radius":2.0}})],
        );
    });
    assert_eq!(cap, Err(MANY.to_owned()));
}

#[test]
fn a_cap_is_told_from_the_other_one_by_its_depth_or_not_at_all() {
    let (sketch, entities, mut swept) = square();
    let entities: Vec<&Value> = entities.iter().collect();
    let mut cap = |base: f64, height: f64, at: f64| {
        swept.base = base;
        swept.end.height = height;
        let surface = plane([0.0, 0.0, at], [0.0, 0.0, 1.0]);
        point(&surface, &sketch, &entities, &swept, Trim::default()).map(|p| p[2])
    };
    // An extrude against its sketch's normal ends below the sketch.
    assert_eq!(cap(0.0, -4.0, -4.0), Ok(-4.0));
    assert_eq!(cap(0.0, -4.0, 0.0), Ok(0.0));
    assert_eq!(cap(0.0, -4.0, 4.0), Err(NONE.to_owned()));
    // Both caps lie on the stated plane as far as it can be told.
    assert_eq!(cap(0.0, NEAR / 2.0, 0.0), Err(MANY.to_owned()));
}

#[test]
fn a_cap_without_a_stated_outline_is_refused() {
    let cap = found(plane([0.0, 0.0, 4.0], [0.0, 0.0, 1.0]), |sketch, _| {
        sketch["profiles"] = json!([]);
    });
    assert_eq!(
        cap,
        Err("its extrude's end cap can't be told from its profile".to_owned())
    );
}

/// A side face of a sweep that runs to both sides of its sketch.
#[test]
fn a_side_of_a_symmetric_sweep_is_picked_at_its_middle() {
    let (sketch, entities, mut swept) = square();
    swept.base = -4.0;
    let entities: Vec<&Value> = entities.iter().collect();
    let side = plane([0.0, 10.0, 0.0], [0.0, 1.0, 0.0]);
    assert_eq!(
        point(&side, &sketch, &entities, &swept, Trim::default()),
        Ok([5.0, 10.0, 0.0])
    );
    let cap = plane([0.0, 0.0, -4.0], [0.0, 0.0, 1.0]);
    assert_eq!(
        point(&cap, &sketch, &entities, &swept, Trim::default()).map(|p| p[2]),
        Ok(-4.0)
    );
}

#[test]
fn a_point_a_blend_may_have_trimmed_is_refused() {
    let (sketch, entities, swept) = square();
    let entities: Vec<&Value> = entities.iter().collect();
    let trimmed = |surface: Value, reach: f64| {
        let trim = Trim {
            reach,
            square_only: true,
        };
        point(&surface, &sketch, &entities, &swept, trim)
    };
    // The side's point is 2 from both caps and 5 from its ends.
    let side = plane([10.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    assert_eq!(trimmed(side.clone(), 1.9), Ok([10.0, 5.0, 2.0]));
    assert_eq!(trimmed(side, 2.0), Err(TRIMMED.to_owned()));
    // The cap's point stands between the square's edges and the hole.
    let cap = plane([0.0, 0.0, 4.0], [0.0, 0.0, 1.0]);
    assert!(trimmed(cap.clone(), 0.5).is_ok());
    assert_eq!(trimmed(cap, 4.0), Err(TRIMMED.to_owned()));
}

#[test]
fn a_sharp_corner_lengthens_what_a_blend_reaches() {
    let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]];
    let sides: Vec<Value> = (0..3)
        .map(|i| line("l", corners[i], corners[(i + 1) % 3]))
        .collect();
    let profile: Vec<&Value> = sides.iter().map(|side| &side["geometry"]).collect();
    // The sharpest corner is 45 degrees.
    let factor = corner_factor(&profile, false).unwrap();
    assert!((factor - 1.0 / (std::f64::consts::FRAC_PI_8).tan()).abs() < 1e-9);
    assert_eq!(corner_factor(&profile, true), None);
    // An open profile has ends with no corner to measure.
    assert_eq!(corner_factor(&profile[..2], false), None);
}
