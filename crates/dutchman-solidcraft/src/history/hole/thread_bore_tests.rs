#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::super::hole_sides::tests::{bored, with_sketch};
use super::super::live::NAMES;
use super::super::thread::tests::stored_around;
use super::*;

/// The drill size typed for the hole, and its thread's minor diameter.
const DRILL: f64 = 4.2;
const MINOR: f64 = 4.194;
const TWO: [[f64; 2]; 2] = [[3.0, 4.0], [7.0, 6.0]];
/// The first step of [`stored_around`], whose hole runs from z = 0 to z = 8 about the Z axis.
const HOLE: &str = "test:design:feature#1";

/// One solid with a hole's wall at each place, from its first height to its second, of the given
/// diameter.
fn finished(walls: &[([f64; 2], [f64; 2], f64)]) -> Value {
    let places: Vec<_> = walls
        .iter()
        .map(|(at, heights, _)| (*at, *heights, false))
        .collect();
    let mut model = bored(&places);
    for (k, (_, _, diameter)) in walls.iter().enumerate() {
        let radius = json!(diameter / 2.0);
        model["surfaces"][k]["geometry"]["value"]["radius"] = radius.clone();
        for rim in [2 * k, 2 * k + 1] {
            model["curves"][rim]["geometry"]["value"]["radius"] = radius.clone();
        }
    }
    model
}

/// A tapped hole 6 mm down from sketch `s`.
fn tapped(change: impl FnOnce(&mut Value)) -> Value {
    let mut value = json!({
        "profile": {"kind": "sketch", "value": "s"}, "profile_filter": "points",
        "direction": {"x": 0.0, "y": 0.0, "z": -1.0},
        "shape": {"diameter": DRILL, "construction": {"kind": "form", "value": {
            "kind": {"kind": "simple"},
            "specification": {"kind": "threaded", "designation": "M5x0.8", "pitch": 0.8,
                "modeled": false}}}},
        "bottom": {"kind": "flat"},
        "extent": {"kind": "blind", "length": 6.0}});
    change(&mut value);
    value
}

fn literal(value: Value) -> Value {
    json!({"kind": "literal", "value": value})
}

/// The design record of the hole `id`, whose drill size is the parameter `p`.
fn design(id: &str, change: impl FnOnce(&mut Value)) -> Value {
    let mut thread = json!({"pitch": literal(json!(0.8)), "minor_diameter": literal(json!(MINOR)),
        "modeled": literal(json!(false))});
    change(&mut thread);
    json!({
        "features": [{"id": id, "definition": {"operation": {"kind": "hole", "value": {
            "shape": {"kind": "bore", "diameter": {"kind": "parameter", "value": "p"}},
            "thread": thread}}}}],
        "parameters": [{"id": "p", "kind": {"kind": "quantity",
                "value": {"length": 1, "mass": 0, "angle": 0, "time": 0}},
            "value": {"kind": "number", "value": DRILL}}]})
}

/// The hole and the report, from a sketch at z = 10 with a point at each of `points`, in a source
/// whose hole sizes can follow their parameters.
fn written(
    model: &Value,
    design: &Value,
    points: &[[f64; 2]],
    definition: &Value,
) -> Result<(Value, String), String> {
    let source = crate::testing::from_format("creo");
    let mut ctx = Context::testing(model);
    ctx.source = Some(&source);
    ctx.design = design;
    ctx.params.insert("p".to_owned(), "drill".to_owned());
    with_sketch(&mut ctx, 10.0, points);
    let mut report = Report::default();
    let row = map(
        &json!({"id": "bore", "name": "Bore", "ordinal": 1}),
        definition,
        &mut ctx,
        &mut report,
    )?;
    Ok((row, format!("{report:?}")))
}

/// Asserts that the hole keeps its drill size, with the same output as without a minor diameter.
fn keeps_the_drill_size(model: &Value, points: &[[f64; 2]], definition: &Value) {
    let stated = design("bore", |_| {});
    let silent = design("bore", |thread| {
        thread.as_object_mut().unwrap().remove("minor_diameter");
    });
    let found = written(model, &stated, points, definition).unwrap();
    assert_eq!(found, written(model, &silent, points, definition).unwrap());
    assert_eq!(found.0["diameter"], "4.2 mm");
    assert_eq!(found.0[NAMES]["diameter"], "drill");
    assert!(!found.1.contains("drill size"), "{}", found.1);
}

/// The size of the hole of [`stored_around`] and the report, given the finished part and the
/// diameter of the hole in the state stored right after it.
fn from_states(model: &Value, stored: Option<f64>) -> (Value, String) {
    let source = stored_around([stored.map(|diameter| diameter / 2.0), None]);
    let record = design(HOLE, |_| {});
    let placed = tapped(|hole| {
        hole.as_object_mut().unwrap().remove("profile");
        hole["placements"] = json!([{"kind": "directed",
            "position": {"x": 0.0, "y": 0.0, "z": 8.0},
            "direction": {"x": 0.0, "y": 0.0, "z": -1.0}}]);
    });
    let mut ctx = Context::testing(model);
    ctx.target_version = "0.69.0".parse().unwrap();
    ctx.design = &record;
    ctx.set_source(&source);
    let mut report = Report::default();
    let row = map(&json!({"id": HOLE}), &placed, &mut ctx, &mut report).unwrap();
    (row["diameter"].clone(), format!("{report:?}"))
}

#[test]
fn a_wall_of_the_threads_size_in_the_finished_part_sets_the_bore() {
    let model = finished(&[(TWO[0], [4.0, 10.0], MINOR)]);
    let (row, report) =
        written(&model, &design("bore", |_| {}), &TWO[..1], &tapped(|_| {})).unwrap();
    assert_eq!(row["diameter"], "4.194 mm");
    assert_eq!(row["thread"], "M5x0.8");
    assert_eq!(row["depth"], "6 mm");
    assert!(row.pointer(&format!("/{NAMES}/diameter")).is_none());
    assert!(
        report.contains("the typed drill size, 4.2 mm, no longer drives it"),
        "{report}"
    );
}

#[test]
fn a_wall_of_the_threads_size_in_the_state_after_the_hole_sets_the_bore() {
    let gone = finished(&[]);
    let (size, report) = from_states(&gone, Some(MINOR));
    assert_eq!(size, "4.194 mm");
    assert!(report.contains("no longer drives it"), "{report}");
    for stored in [Some(DRILL), Some(4.3), None] {
        let (size, report) = from_states(&gone, stored);
        assert_eq!(size, "4.2 mm", "{stored:?}");
        assert!(!report.contains("no longer drives it"), "{report}");
    }
}

#[test]
fn a_state_with_the_drill_size_outweighs_a_narrower_finished_wall() {
    let narrower = finished(&[([0.0; 2], [0.0, 8.0], MINOR)]);
    assert_eq!(from_states(&narrower, None).0, "4.194 mm");
    assert_eq!(from_states(&narrower, Some(DRILL)).0, "4.2 mm");
}

#[test]
fn a_wall_of_the_drill_size_keeps_the_drill_size() {
    let model = finished(&[(TWO[0], [4.0, 10.0], DRILL)]);
    keeps_the_drill_size(&model, &TWO[..1], &tapped(|_| {}));
}

#[test]
fn a_hole_without_a_wall_of_either_size_keeps_the_drill_size() {
    let mut pin = finished(&[(TWO[0], [4.0, 10.0], MINOR)]);
    pin["faces"][0]["sense"] = json!("forward");
    let mut moved = finished(&[(TWO[0], [4.0, 10.0], MINOR)]);
    moved["bodies"][0]["transform"] = json!([[1.0, 0.0, 0.0, 5.0]]);
    for model in [
        finished(&[]),
        // Another place, another size, and another hole on the axis, past the end of this one.
        finished(&[(TWO[1], [4.0, 10.0], MINOR)]),
        finished(&[(TWO[0], [4.0, 10.0], 4.19)]),
        finished(&[(TWO[0], [-9.0, -2.0], MINOR)]),
        pin,
        moved,
    ] {
        keeps_the_drill_size(&model, &TWO[..1], &tapped(|_| {}));
    }
}

#[test]
fn walls_that_disagree_keep_the_drill_size() {
    for model in [
        // Both sizes on one axis.
        finished(&[(TWO[0], [7.0, 10.0], DRILL), (TWO[0], [4.0, 7.0], MINOR)]),
        // One size at each position.
        finished(&[(TWO[0], [4.0, 10.0], MINOR), (TWO[1], [4.0, 10.0], DRILL)]),
    ] {
        keeps_the_drill_size(&model, &TWO, &tapped(|_| {}));
    }
}

#[test]
fn a_position_without_a_wall_follows_the_others() {
    let model = finished(&[(TWO[1], [4.0, 10.0], MINOR)]);
    let (row, _) = written(&model, &design("bore", |_| {}), &TWO, &tapped(|_| {})).unwrap();
    assert_eq!(row["diameter"], "4.194 mm");
    assert_eq!(row["points"]["ids"].as_array().unwrap().len(), 2);
}

#[test]
fn a_thread_that_does_not_settle_its_size_keeps_the_drill_size() {
    let model = finished(&[(TWO[0], [4.0, 10.0], MINOR)]);
    for (key, value) in [
        ("minor_diameter", Value::Null),
        (
            "minor_diameter",
            json!({"kind": "parameter", "value": "minor"}),
        ),
        ("minor_diameter", literal(json!(0.0))),
        ("modeled", Value::Null),
        ("modeled", literal(json!(true))),
    ] {
        let record = design("bore", |thread| thread[key] = value.clone());
        let (row, report) = written(&model, &record, &TWO[..1], &tapped(|_| {})).unwrap();
        assert_eq!(row["diameter"], "4.2 mm", "{key} {value}");
        assert!(!report.contains("drill size"), "{report}");
    }
}

#[test]
fn a_modeled_thread_is_still_refused() {
    let model = finished(&[(TWO[0], [4.0, 10.0], MINOR)]);
    let modeled = tapped(|hole| {
        hole["shape"]["construction"]["value"]["specification"]["modeled"] = json!(true);
    });
    let why = written(&model, &design("bore", |_| {}), &TWO[..1], &modeled).unwrap_err();
    assert_eq!(why, "a hole with a modeled thread is not mapped yet");
}

#[test]
fn a_drill_point_starts_where_the_written_bore_puts_it() {
    let angle = 118_f64.to_radians();
    let pointed = tapped(|hole| {
        hole["bottom"] = json!({"kind": "angled", "included_angle": angle, "depth_to_tip": true});
    });
    for size in [MINOR, DRILL] {
        let model = finished(&[(TWO[0], [5.0, 10.0], size)]);
        let (row, _) = written(&model, &design("bore", |_| {}), &TWO[..1], &pointed).unwrap();
        assert_eq!(row["diameter"], format!("{size} mm"));
        let depth: f64 = row["depth"]
            .as_str()
            .unwrap()
            .trim_end_matches(" mm")
            .parse()
            .unwrap();
        let point = size / 2.0 / (angle / 2.0).tan();
        assert!((depth - (6.0 - point)).abs() < 1e-9, "{size}: {depth}");
    }
}

#[test]
fn an_entry_recess_keeps_its_own_diameter() {
    // The bore's wall starts at the floor of the counterbore, 2 mm down.
    let model = finished(&[(TWO[0], [4.0, 8.0], MINOR)]);
    let recessed = tapped(|hole| {
        hole["shape"]["construction"]["value"]["kind"] =
            json!({"kind": "counterbore", "diameter": 9.0, "depth": 2.0});
    });
    let (row, _) = written(&model, &design("bore", |_| {}), &TWO[..1], &recessed).unwrap();
    assert_eq!(row["diameter"], "4.194 mm");
    assert_eq!(row["hole"]["cb_diameter"], "9 mm");
    assert_eq!(row["hole"]["cb_depth"], "2 mm");
}

#[test]
fn a_tapped_hole_to_the_first_face_ends_with_its_own_wall() {
    let model = finished(&[(TWO[0], [3.0, 10.0], MINOR)]);
    let first = tapped(|hole| hole["extent"] = json!({"kind": "to_first"}));
    let (row, _) = written(&model, &design("bore", |_| {}), &TWO[..1], &first).unwrap();
    assert_eq!(row["diameter"], "4.194 mm");
    assert_eq!(row["depth"], "7 mm");
}

#[test]
fn an_axis_starts_the_bore_at_the_height_of_the_hole() {
    let axis = |x: f64, z: f64| {
        json!({"kind": "axis", "origin": {"x": x, "y": 0.0, "z": z},
            "axis": {"x": 0.0, "y": 0.0, "z": 1.0}})
    };
    let definition = json!({"placements": [axis(1.0, 10.0), axis(5.0, -3.0)]});
    let model = json!({});
    let found = starts(
        Some(&json!({"sketch": 99, "ids": ["a", "b"]})),
        [1.0, 0.0, 10.0],
        [0.0, 0.0, -1.0],
        &definition,
        &Context::testing(&model),
    );
    assert_eq!(found, Some(vec![[1.0, 0.0, 10.0], [5.0, 0.0, 10.0]]));
}

#[test]
fn a_wall_of_the_drill_size_counts_only_along_the_hole() {
    // The hole runs from z = 10 to z = 4. Another one on its axis runs from z = -2 to z = -9.
    let mut model = finished(&[
        (TWO[0], [4.0, 10.0], MINOR),
        (TWO[0], [-9.0, -2.0], DRILL),
    ]);
    for turned in [false, true] {
        if turned {
            // The same walls, on cylinders that start elsewhere and run the other way.
            for wall in 0..2 {
                let surface = &mut model["surfaces"][wall]["geometry"]["value"];
                surface["origin"]["z"] = json!(20.0);
                surface["axis"]["z"] = json!(-1.0);
            }
        }
        let (row, _) =
            written(&model, &design("bore", |_| {}), &TWO[..1], &tapped(|_| {})).unwrap();
        assert_eq!(row["diameter"], "4.194 mm", "{turned}");
        // A hole through all reaches the other one as well.
        let through = tapped(|hole| hole["extent"] = json!({"kind": "through_all"}));
        keeps_the_drill_size(&model, &TWO[..1], &through);
    }
}

#[test]
fn a_tapped_hole_through_all_takes_the_threads_size() {
    let model = finished(&[(TWO[0], [0.0, 10.0], MINOR)]);
    let through = tapped(|hole| hole["extent"] = json!({"kind": "through_all"}));
    let (row, report) = written(&model, &design("bore", |_| {}), &TWO[..1], &through).unwrap();
    assert_eq!(row["diameter"], "4.194 mm");
    assert!(row.get("depth").is_none());
    assert!(report.contains("no longer drives it"), "{report}");
}

#[test]
fn a_wall_that_a_later_step_cut_open_still_shows_its_size() {
    // Its lower rim is half a circle, so where it ends along the axis isn't known.
    let open = |walls: &[([f64; 2], [f64; 2], f64)]| {
        let mut model = finished(walls);
        let rim = 2 * walls.len() - 2;
        model["edges"][rim]["carrier"]["param_range"] = json!([0.0, std::f64::consts::PI]);
        model
    };
    let narrow = open(&[(TWO[0], [4.0, 10.0], MINOR)]);
    let (row, _) = written(&narrow, &design("bore", |_| {}), &TWO[..1], &tapped(|_| {})).unwrap();
    assert_eq!(row["diameter"], "4.194 mm");
    // One of the drill size can lie anywhere on the axis, so also along the hole.
    let both = open(&[
        (TWO[0], [4.0, 10.0], MINOR),
        (TWO[0], [-9.0, -2.0], DRILL),
    ]);
    keeps_the_drill_size(&both, &TWO[..1], &tapped(|_| {}));
}

#[test]
fn a_countersink_keeps_its_own_diameter_and_angle() {
    // At 90 degrees, the cone from 9 mm to the bore is 2.403 mm deep.
    let model = finished(&[(TWO[0], [4.0, 7.597], MINOR)]);
    let recessed = tapped(|hole| {
        hole["shape"]["construction"]["value"]["kind"] = json!({"kind": "countersink",
            "diameter": 9.0, "angle": std::f64::consts::FRAC_PI_2});
    });
    let (row, _) = written(&model, &design("bore", |_| {}), &TWO[..1], &recessed).unwrap();
    assert_eq!(row["diameter"], "4.194 mm");
    assert_eq!(row["hole"]["cs_diameter"], "9 mm");
    assert_eq!(row["hole"]["cs_angle"], "90");
}

#[test]
fn a_thread_wider_than_the_entry_recess_keeps_the_drill_size() {
    let model = finished(&[(TWO[0], [4.0, 8.0], 4.4)]);
    let record = design("bore", |thread| {
        thread["minor_diameter"] = literal(json!(4.4));
    });
    let recessed = |entry: f64| {
        tapped(|hole| {
            hole["shape"]["construction"]["value"]["kind"] =
                json!({"kind": "counterbore", "diameter": entry, "depth": 2.0});
        })
    };
    for (entry, size) in [(4.3, "4.2 mm"), (9.0, "4.4 mm")] {
        let (row, _) = written(&model, &record, &TWO[..1], &recessed(entry)).unwrap();
        assert_eq!(row["diameter"], size, "{entry}");
    }
}

#[test]
fn every_hole_of_several_depths_gets_the_threads_size() {
    let model = finished(&[(TWO[0], [3.0, 10.0], MINOR), (TWO[1], [5.0, 10.0], MINOR)]);
    let record = design("bore", |_| {});
    let source = crate::testing::from_format("creo");
    let mut ctx = Context::testing(&model);
    ctx.source = Some(&source);
    ctx.design = &record;
    ctx.params.insert("p".to_owned(), "drill".to_owned());
    with_sketch(&mut ctx, 10.0, &TWO);
    let last = map(
        &json!({"id": "bore", "name": "Bore", "ordinal": 1}),
        &tapped(|hole| hole["extent"] = json!({"kind": "to_first"})),
        &mut ctx,
        &mut Report::default(),
    )
    .unwrap();
    let mut rows = std::mem::take(&mut ctx.extra);
    rows.push(last);
    let depths: Vec<_> = rows.iter().map(|row| row["depth"].clone()).collect();
    assert_eq!(depths, ["5 mm", "7 mm"]);
    for row in &rows {
        assert_eq!(row["diameter"], "4.194 mm");
        assert_eq!(row["thread"], "M5x0.8");
        assert!(row.pointer(&format!("/{NAMES}/diameter")).is_none());
    }
}

#[test]
fn a_hole_to_both_sides_keeps_the_drill_size() {
    // Its two sides are written apart, so its walls are not compared here.
    let model = finished(&[(TWO[0], [0.0, 10.0], MINOR)]);
    let both = tapped(|hole| {
        hole["both_sides"] = json!(true);
        hole["extent"] = json!({"kind": "through_all"});
    });
    keeps_the_drill_size(&model, &TWO[..1], &both);
}
