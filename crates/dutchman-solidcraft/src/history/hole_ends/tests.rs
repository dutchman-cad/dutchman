#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::f64::consts::TAU;

use super::super::hole_sides::tests::with_sketch;
use super::*;

const TWO: [[f64; 2]; 2] = [[2.5, 3.0], [7.5, 7.0]];

/// A through hole of radius 1 at the points of sketch `s`, drilled down.
fn down(change: impl FnOnce(&mut Value)) -> Value {
    let mut value = json!({
        "profile": {"kind": "sketch", "value": "s"}, "profile_filter": "points",
        "direction": {"x": 0.0, "y": 0.0, "z": -1.0},
        "shape": {"diameter": 2.0,
            "construction": {"kind": "form", "value": {"kind": {"kind": "simple"}}}},
        "extent": {"kind": "through_all"}});
    change(&mut value);
    value
}

fn treated(exit: Value) -> Value {
    down(|hole| hole["shape"]["exit_kind"] = exit)
}

/// A plate from z = 0 to z = 10 as the only body before the hole.
fn plate() -> Value {
    json!({"features": [{"id": "plate", "ordinal": 0,
        "definition": {"kind": "operation", "value": {"kind": "block", "value": {
            "op": "new_body", "dimensions": [10.0, 10.0, 10.0],
            "placement": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]}}}}]})
}

/// Every step written for `definition` in `model`, from a sketch at z = 10.
fn steps_for(
    model: &Value,
    definition: &Value,
    points: &[[f64; 2]],
    version: &str,
) -> Result<(Vec<Value>, Report), String> {
    let mut ctx = Context::testing(model);
    ctx.feature_names
        .insert("plate".to_owned(), "Plate".to_owned());
    with_sketch(&mut ctx, 10.0, points);
    ctx.target_version = version.parse().unwrap();
    let mut report = Report::default();
    let feature = json!({"id": "bore", "name": "Bore", "ordinal": 1});
    let last = map(&feature, definition, &mut ctx, &mut report)?;
    let mut steps = std::mem::take(&mut ctx.extra);
    steps.push(last);
    Ok((steps, report))
}

fn steps(definition: &Value, points: &[[f64; 2]]) -> Vec<Value> {
    steps_for(&plate(), definition, points, "0.69.0").unwrap().0
}

fn refused(definition: &Value) -> String {
    steps_for(&plate(), definition, &TWO[..1], "0.69.0").unwrap_err()
}

fn types(steps: &[Value]) -> Vec<&str> {
    steps
        .iter()
        .map(|step| step["type"].as_str().unwrap())
        .collect()
}

/// The number in a written size such as `3 mm`.
fn size(value: &Value) -> f64 {
    let text = value.as_str().unwrap();
    text.split(' ').next().unwrap().parse().unwrap()
}

fn triple(value: &Value) -> V3 {
    vector(Some(value)).unwrap()
}

/// How far a written step cuts from the vertical line through `at`, at height `z`. It reads
/// only what the step and its sketch state.
fn reach(steps: &[Value], step: &Value, at: [f64; 2], z: f64) -> f64 {
    if step["type"] == "hole" {
        // Only straight bores through the plate are read here.
        assert_eq!(step["hole"], json!({"type": "simple"}));
        assert!(step.get("depth").is_none() && step.get("to").is_none());
        return size(&step["diameter"]) / 2.0;
    }
    let sketch = steps
        .iter()
        .find(|row| row["type"] == "sketch" && row["id"] == step["sketch"])
        .unwrap();
    let plane = &sketch["plane"]["plane"];
    let (origin, x, y) = (
        triple(&plane["origin"]),
        triple(&plane["x_dir"]),
        triple(&plane["y_dir"]),
    );
    let point = |index: &Value| -> V3 {
        let index = usize::try_from(index.as_u64().unwrap()).unwrap();
        let pos = &sketch["sketch"]["points"][index]["pos"];
        let on_x = add(origin, x, pos[0].as_f64().unwrap());
        add(on_x, y, pos[1].as_f64().unwrap())
    };
    let curves = sketch["sketch"]["curves"].as_array().unwrap();
    if step["type"] == "revolve" {
        let axis = triple(&step["axis"]["origin"]);
        if (axis[0] - at[0]).hypot(axis[1] - at[1]) > 1e-9 {
            return 0.0;
        }
        // The widest crossing of the profile with the height.
        return curves
            .iter()
            .filter_map(|line| {
                let (a, b) = (point(&line["a"]), point(&line["b"]));
                let part = (z - a[2]) / (b[2] - a[2]);
                (0.0..=1.0).contains(&part).then(|| {
                    let on: V3 = std::array::from_fn(|i| a[i] + part * (b[i] - a[i]));
                    (on[0] - axis[0]).hypot(on[1] - axis[1])
                })
            })
            .fold(0.0, f64::max);
    }
    let extent = &step["extent"];
    let normal = cross(x, y);
    let along = if extent["direction"] == "negative" {
        -1.0
    } else {
        1.0
    };
    let travel = (z - origin[2]) * normal[2] * along;
    if !(0.0..=size(&extent["distance"])).contains(&travel) {
        return 0.0;
    }
    let draft = extent
        .get("taper")
        .map_or(0.0, |taper| size(taper).to_radians().tan());
    curves
        .iter()
        .filter(|circle| {
            let center = point(&circle["c"]);
            (center[0] - at[0]).hypot(center[1] - at[1]) < 1e-9
        })
        .map(|circle| circle["r"].as_f64().unwrap() + travel * draft)
        .fold(0.0, f64::max)
}

/// The volume that the written steps cut out of the plate around the line through `at`.
fn removed(steps: &[Value], at: [f64; 2]) -> f64 {
    const SLICES: u32 = 2_000;
    let thick = 10.0 / f64::from(SLICES);
    (0..SLICES)
        .map(|slice| {
            let z = (f64::from(slice) + 0.5) * thick;
            let widest = steps
                .iter()
                .filter(|step| step["type"] != "sketch")
                .map(|step| reach(steps, step, at, z))
                .fold(0.0, f64::max);
            PI * widest * widest * thick
        })
        .sum()
}

/// The volume of a round section that changes evenly from one radius to the other.
fn frustum(a: f64, b: f64, height: f64) -> f64 {
    PI * height / 3.0 * (a * a + a * b + b * b)
}

fn assert_volume(steps: &[Value], at: [f64; 2], expected: f64) {
    let found = removed(steps, at);
    assert!((found - expected).abs() < 1e-3, "{found} {expected}");
}

#[test]
fn an_exit_countersink_is_a_cut_of_its_own_on_the_exit_face() {
    // From radius 1 to radius 2 at 45 degrees: 1 deep.
    let expected = PI * 9.0 + frustum(1.0, 2.0, 1.0);
    for exit in [
        json!({"kind": "countersink", "diameter": 4.0, "angle": FRAC_PI_2}),
        json!({"kind": "chamfer", "diameter": 4.0, "angle": FRAC_PI_2}),
        json!({"kind": "chamfer", "diameter": 4.0, "depth": 1.0}),
        json!({"kind": "chamfer", "depth": 1.0, "angle": FRAC_PI_2}),
    ] {
        let steps = steps(&treated(exit), &TWO[..1]);
        assert_eq!(types(&steps), ["hole", "sketch", "extrude"]);
        assert_eq!(steps[0]["name"], "Bore (bore)");
        assert_eq!(steps[2]["name"], "Bore");
        assert_eq!(steps[2]["operation"], "cut");
        assert_eq!(steps[1]["plane"]["plane"]["origin"], json!([2.5, 3.0, 0.0]));
        assert_volume(&steps, TWO[0], expected);
    }
}

#[test]
fn an_exit_counterbore_is_a_straight_cut_on_the_exit_face() {
    let exit = json!({"kind": "counterbore", "diameter": 3.0, "depth": 2.0});
    let steps = steps(&treated(exit), &TWO[..1]);
    assert_eq!(types(&steps), ["hole", "sketch", "extrude"]);
    assert!(steps[2]["extent"].get("taper").is_none());
    assert_volume(&steps, TWO[0], PI * 8.0 + PI * 1.5 * 1.5 * 2.0);
}

#[test]
fn two_holes_in_one_step_share_one_exit_cut() {
    let exit = json!({"kind": "chamfer", "diameter": 4.0, "angle": FRAC_PI_2});
    let steps = steps(&treated(exit), &TWO);
    assert_eq!(types(&steps), ["hole", "sketch", "extrude"]);
    assert_eq!(steps[0]["points"]["ids"].as_array().unwrap().len(), 2);
    assert_eq!(steps[1]["sketch"]["curves"].as_array().unwrap().len(), 2);
    for at in TWO {
        assert_volume(&steps, at, PI * 9.0 + frustum(1.0, 2.0, 1.0));
    }
}

#[test]
fn exits_that_meet_are_cut_one_after_the_other() {
    let exit = json!({"kind": "chamfer", "diameter": 4.0, "angle": FRAC_PI_2});
    let close = [[4.0, 5.0], [7.0, 5.0]];
    let steps = steps(&treated(exit), &close);
    assert_eq!(
        types(&steps),
        ["hole", "sketch", "extrude", "sketch", "extrude"]
    );
    assert_eq!(steps[2]["name"], "Bore (exit 1)");
    assert_eq!(steps[4]["name"], "Bore");
}

#[test]
fn a_taper_narrows_or_widens_the_bore_along_its_direction() {
    // A change of 0.5 in the radius over the 10 mm of the plate.
    let angle = 0.05_f64.atan();
    for (taper, end) in [(angle, 0.5), (-angle, 1.5)] {
        let tapered = down(|hole| hole["taper_angle"] = json!(taper));
        let steps = steps(&tapered, &TWO);
        assert_eq!(types(&steps), ["sketch", "extrude"]);
        assert_eq!(steps[1]["name"], "Bore");
        assert_eq!(size(&steps[1]["extent"]["taper"]) < 0.0, taper > 0.0);
        for at in TWO {
            assert_volume(&steps, at, frustum(1.0, end, 10.0));
        }
    }
}

#[test]
fn a_blind_tapered_bore_keeps_its_depth_and_its_drill_point() {
    let slope = 0.05_f64;
    let blind = |bottom: Value| {
        down(|hole| {
            hole["taper_angle"] = json!(slope.atan());
            hole["extent"] = json!({"kind": "blind", "length": 6.0});
            hole["bottom"] = bottom;
        })
    };
    let flat = steps(&blind(json!({"kind": "flat"})), &TWO[..1]);
    assert_eq!(types(&flat), ["sketch", "extrude"]);
    assert_volume(&flat, TWO[0], frustum(1.0, 0.7, 6.0));
    let point = |to_tip: bool| {
        json!({"kind": "angled", "included_angle": FRAC_PI_2, "depth_to_tip": to_tip})
    };
    // The 90 degree point starts 0.7 wide and is 0.7 high.
    let shoulder = steps(&blind(point(false)), &TWO);
    assert_eq!(types(&shoulder), ["sketch", "revolve", "sketch", "revolve"]);
    for at in TWO {
        assert_volume(
            &shoulder,
            at,
            frustum(1.0, 0.7, 6.0) + frustum(0.7, 0.0, 0.7),
        );
    }
    // The shoulder lies where its depth and the radius there add up to the 6 mm.
    let depth = 5.0 / (1.0 - slope);
    let end = 1.0 - slope * depth;
    let tip = steps(&blind(point(true)), &TWO[..1]);
    assert_volume(
        &tip,
        TWO[0],
        frustum(1.0, end, depth) + frustum(end, 0.0, end),
    );
}

#[test]
fn a_tapered_bore_can_have_a_treated_exit() {
    let slope = 0.05_f64;
    let definition = down(|hole| {
        hole["taper_angle"] = json!(slope.atan());
        hole["shape"]["exit_kind"] = json!({"kind": "chamfer", "diameter": 3.0, "angle": FRAC_PI_2});
    });
    let steps = steps(&definition, &TWO[..1]);
    assert_eq!(types(&steps), ["sketch", "extrude", "sketch", "extrude"]);
    assert_eq!(steps[1]["name"], "Bore (bore)");
    assert_eq!(steps[3]["name"], "Bore");
    // The 45 degree cone from radius 1.5 meets the wall that is 0.5 wide at the exit.
    let depth = 1.0 / (1.0 + slope);
    let meets = 0.5 + slope * depth;
    assert_volume(
        &steps,
        TWO[0],
        frustum(1.0, meets, 10.0 - depth) + frustum(meets, 1.5, depth),
    );
}

#[test]
fn a_blind_hole_with_an_exit_treatment_stays_refused() {
    let exit = json!({"kind": "chamfer", "diameter": 4.0, "angle": FRAC_PI_2});
    for (extent, reason) in [
        (json!({"kind": "blind", "length": 6.0}), "a blind hole"),
        (
            json!({"kind": "to_point", "point": [2.5, 3.0, 4.0]}),
            "does not run through all",
        ),
    ] {
        let mut definition = treated(exit.clone());
        definition["extent"] = extent;
        let why = refused(&definition);
        assert!(why.contains(reason), "{why}");
    }
}

#[test]
fn sizes_that_make_no_treated_exit_or_taper_stay_refused() {
    for (exit, reason) in [
        (json!({"kind": "chamfer"}), "size of its exit treatment"),
        (
            json!({"kind": "chamfer", "diameter": 4.0}),
            "size of its exit treatment",
        ),
        (
            json!({"kind": "chamfer", "diameter": 2.0, "angle": 1.5}),
            "greater than its bore",
        ),
        (
            json!({"kind": "counterbore", "diameter": 1.5, "depth": 2.0}),
            "greater than its bore",
        ),
        (
            json!({"kind": "countersink", "diameter": 4.0, "angle": PI}),
            "180 degrees",
        ),
        (
            json!({"kind": "counterbore", "diameter": 4.0, "depth": 10.0}),
            "reaches the entry",
        ),
        (json!({"kind": "native"}), "this exit treatment"),
    ] {
        let why = refused(&treated(exit));
        assert!(why.contains(reason), "{why}");
    }
    for (taper, reason) in [
        (FRAC_PI_2, "90 degrees or more"),
        (-FRAC_PI_2, "90 degrees or more"),
        (2.0, "90 degrees or more"),
        // The bore closes 5 mm down.
        (0.2_f64.atan(), "narrows to nothing"),
    ] {
        let why = refused(&down(|hole| hole["taper_angle"] = json!(taper)));
        assert!(why.contains(reason), "{why}");
    }
    let recessed = down(|hole| {
        hole["taper_angle"] = json!(0.05);
        hole["shape"]["construction"]["value"]["kind"] =
            json!({"kind": "counterbore", "diameter": 4.0, "depth": 2.0});
    });
    assert!(refused(&recessed).contains("counterbore or countersink"));
}

#[test]
fn a_taper_of_zero_is_a_plain_hole_and_older_targets_keep_the_original() {
    let plain = steps(&down(|hole| hole["taper_angle"] = json!(0.0)), &TWO[..1]);
    assert_eq!(types(&plain), ["hole"]);
    assert_eq!(plain[0]["name"], "Bore");
    let tapered = down(|hole| hole["taper_angle"] = json!(0.05));
    let why = steps_for(&plate(), &tapered, &TWO[..1], "0.68.0").unwrap_err();
    assert!(why.contains("0.69 or newer"), "{why}");
}

#[test]
fn a_hole_that_points_away_from_the_plate_stays_refused() {
    let exit = json!({"kind": "chamfer", "diameter": 4.0, "angle": FRAC_PI_2});
    let mut away = treated(exit);
    away["direction"]["z"] = json!(1.0);
    assert!(refused(&away).contains("away from the material"));
}

/// One stored solid with a round wall for each of `walls`: its two heights with their radii.
fn stored(walls: &[[(f64, f64); 2]]) -> Value {
    let xyz = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
    let mut model = json!({"features": [], "bodies": [{"id": "body", "kind": "solid"}],
        "regions": [{"id": "region", "body": "body"}],
        "shells": [{"id": "shell", "region": "region"}],
        "faces": [], "surfaces": [], "loops": [], "coedges": [], "edges": [], "curves": []});
    let mut put = |arena: &str, row: Value| model[arena].as_array_mut().unwrap().push(row);
    for (k, wall) in walls.iter().enumerate() {
        let id = |part: &str, end: usize| format!("{part}{k}-{end}");
        let kind = if wall[0].1 == wall[1].1 {
            "cylinder"
        } else {
            "cone"
        };
        put(
            "faces",
            json!({"id": id("face", 0), "shell": "shell", "sense": "reversed",
                "surface": id("surface", 0), "loops": {"loops": [id("loop", 0), id("loop", 1)]}}),
        );
        put(
            "surfaces",
            json!({"id": id("surface", 0), "geometry": {"value": {"kind": kind,
                "radius": wall[0].1, "origin": xyz(2.5, 3.0, wall[0].0),
                "axis": xyz(0.0, 0.0, 1.0)}}}),
        );
        for (end, (height, radius)) in wall.iter().enumerate() {
            put(
                "loops",
                json!({"id": id("loop", end), "boundary": {"coedges": [id("coedge", end)]}}),
            );
            put(
                "coedges",
                json!({"id": id("coedge", end), "edge": id("edge", end)}),
            );
            put(
                "edges",
                json!({"id": id("edge", end),
                    "carrier": {"curve": id("curve", end), "param_range": [0.0, TAU]}}),
            );
            put(
                "curves",
                json!({"id": id("curve", end), "geometry": {"value": {"kind": "circle",
                    "radius": radius, "center": xyz(2.5, 3.0, *height),
                    "axis": xyz(0.0, 0.0, 1.0)}}}),
            );
        }
    }
    model
}

#[test]
fn the_wall_of_the_treatment_proves_the_exit_face_after_other_steps() {
    let exit = json!({"kind": "chamfer", "diameter": 4.0, "angle": FRAC_PI_2});
    let bore = [(3.0, 1.0), (10.0, 1.0)];
    let written = |walls: &[[(f64, f64); 2]]| {
        steps_for(&stored(walls), &treated(exit.clone()), &TWO[..1], "0.69.0")
    };
    let (steps, _) = written(&[bore, [(2.0, 2.0), (3.0, 1.0)]]).unwrap();
    assert_eq!(steps[1]["plane"]["plane"]["origin"], json!([2.5, 3.0, 2.0]));
    // Without the wall, with one that a later step cut short, and with two of them, the exit
    // face is not known.
    for walls in [
        vec![bore],
        vec![bore, [(2.5, 1.5), (3.0, 1.0)]],
        vec![bore, [(2.0, 2.0), (3.0, 1.0)], [(-5.0, 2.0), (-4.0, 1.0)]],
    ] {
        assert!(written(&walls).unwrap_err().contains("not proven"));
    }
}

#[test]
fn a_stored_tapered_wall_proves_its_exit_only_as_the_last_step() {
    let tapered = down(|hole| hole["taper_angle"] = json!(0.05_f64.atan()));
    let mut model = stored(&[[(0.0, 0.5), (10.0, 1.0)]]);
    let (steps, _) = steps_for(&model, &tapered, &TWO[..1], "0.69.0").unwrap();
    assert_volume(&steps, TWO[0], frustum(1.0, 0.5, 10.0));
    model["features"] = json!([{"id": "later", "ordinal": 2,
        "definition": {"kind": "operation", "value": {"kind": "extrude", "value": {}}}}]);
    let why = steps_for(&model, &tapered, &TWO[..1], "0.69.0").unwrap_err();
    assert!(why.contains("not proven"), "{why}");
    // A wall of another taper is not this bore.
    let other = stored(&[[(0.0, 0.7), (10.0, 1.0)]]);
    assert!(steps_for(&other, &tapered, &TWO[..1], "0.69.0").is_err());
}

#[test]
fn a_hole_to_the_first_face_ends_at_the_proven_exit() {
    let to_first = |mut definition: Value| {
        definition["extent"] = json!({"kind": "to_first"});
        definition
    };
    let tapered = to_first(down(|hole| hole["taper_angle"] = json!(0.05_f64.atan())));
    let exit = json!({"kind": "chamfer", "diameter": 4.0, "angle": FRAC_PI_2});
    let treated = to_first(treated(exit));
    // In the plate the first face is the far side.
    assert_volume(&steps(&tapered, &TWO), TWO[1], frustum(1.0, 0.5, 10.0));
    let both = steps(&treated, &TWO[..1]);
    assert_eq!(types(&both), ["hole", "sketch", "extrude"]);
    assert_volume(&both, TWO[0], PI * 9.0 + frustum(1.0, 2.0, 1.0));
    // Elsewhere the stored wall ends there: 4 mm down, where the bore is 0.8 wide.
    let model = stored(&[[(6.0, 0.8), (10.0, 1.0)]]);
    let (short, _) = steps_for(&model, &tapered, &TWO[..1], "0.69.0").unwrap();
    assert_volume(&short, TWO[0], frustum(1.0, 0.8, 4.0));
    // The wall of a treatment does not say that it is at the first face.
    let model = stored(&[[(3.0, 1.0), (10.0, 1.0)], [(2.0, 2.0), (3.0, 1.0)]]);
    let why = steps_for(&model, &treated, &TWO[..1], "0.69.0").unwrap_err();
    assert!(why.contains("does not run through all"), "{why}");
    for mut pointed in [tapered, treated] {
        pointed["bottom"] = json!({"kind": "angled", "included_angle": 2.0});
        assert!(refused(&pointed).contains("with a drill point"));
    }
}

#[test]
fn a_thread_on_a_tapered_bore_is_left_out_and_reported() {
    let threaded = down(|hole| {
        hole["taper_angle"] = json!(0.05);
        hole["shape"]["construction"]["value"]["specification"] =
            json!({"kind": "threaded", "standard": "ISO", "designation": "M3"});
    });
    let (_, report) = steps_for(&plate(), &threaded, &TWO[..1], "0.69.0").unwrap();
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.severity == Severity::Degraded && loss.detail.contains("thread")));
}

#[test]
fn a_pattern_repeats_every_step_of_the_hole() {
    let exit = json!({"kind": "chamfer", "diameter": 4.0, "angle": FRAC_PI_2});
    let written = steps(&treated(exit), &TWO[..1]);
    let (last, earlier) = written.split_last().unwrap();
    assert_eq!(last[PARTS], true);
    assert_eq!(parts(earlier.iter()), ["Bore (bore)"]);
}
