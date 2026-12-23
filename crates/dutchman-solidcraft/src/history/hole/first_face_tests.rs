#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::super::hole_sides::tests::{bored, with_sketch};
use super::*;

const TWO: [[f64; 2]; 2] = [[3.0, 4.0], [7.0, 6.0]];

/// A bore of radius 2 from sketch `s` down to the first face.
fn down(change: impl FnOnce(&mut Value)) -> Value {
    let mut value = json!({
        "profile": {"kind": "sketch", "value": "s"}, "profile_filter": "points",
        "direction": {"x": 0.0, "y": 0.0, "z": -1.0},
        "shape": {"diameter": 4.0,
            "construction": {"kind": "form", "value": {"kind": {"kind": "simple"}}}},
        "bottom": {"kind": "flat"},
        "extent": {"kind": "to_first"}});
    change(&mut value);
    value
}

/// The holes written for `definition` from a sketch at z = 10, given the stored `walls`. With
/// `later`, a cut follows the hole.
fn holes(
    walls: &[([f64; 2], [f64; 2], bool)],
    points: &[[f64; 2]],
    later: bool,
    definition: &Value,
) -> Result<(Vec<Value>, Report), String> {
    let mut model = bored(walls);
    model["features"] = if later {
        json!([{"id": "later", "ordinal": 2,
            "definition": {"kind": "operation", "value": {"kind": "extrude", "value": {}}}}])
    } else {
        json!([])
    };
    let mut ctx = Context::testing(&model);
    with_sketch(&mut ctx, 10.0, points);
    let mut report = Report::default();
    let feature = json!({"id": "bore", "name": "Bore", "ordinal": 1});
    let last = map(&feature, definition, &mut ctx, &mut report)?;
    let mut rows = std::mem::take(&mut ctx.extra);
    rows.push(last);
    Ok((rows, report))
}

fn recessed(kind: Value) -> Value {
    down(|hole| hole["shape"]["construction"]["value"]["kind"] = kind)
}

#[test]
fn one_depth_at_every_point_is_one_hole() {
    let walls = [(TWO[0], [3.0, 10.0], false), (TWO[1], [3.0, 10.0], false)];
    let (rows, report) = holes(&walls, &TWO, false, &down(|_| {})).unwrap();
    let [hole] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    assert_eq!(hole["name"], "Bore");
    assert_eq!(hole["depth"], "7 mm");
    assert_eq!(hole["points"]["ids"].as_array().unwrap().len(), 2);
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.detail.contains("terminating face is not kept")));
}

#[test]
fn each_depth_gets_its_own_hole_with_a_stable_name() {
    let points = [[3.0, 4.0], [7.0, 6.0], [13.0, 4.0], [17.0, 6.0]];
    let walls = [
        (points[0], [3.0, 10.0], false),
        (points[1], [6.0, 10.0], false),
        (points[2], [3.0, 10.0], false),
        (points[3], [8.0, 10.0], false),
    ];
    let (rows, report) = holes(&walls, &points, false, &down(|_| {})).unwrap();
    let seen: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row["name"].as_str().unwrap(),
                row["depth"].as_str().unwrap(),
                row["points"]["ids"].as_array().unwrap().len(),
                row["position"].clone(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("Bore (depth 2)", "4 mm", 1, json!([7.0, 6.0, 10.0])),
            ("Bore (depth 3)", "2 mm", 1, json!([17.0, 6.0, 10.0])),
            ("Bore", "7 mm", 2, json!([3.0, 4.0, 10.0])),
        ]
    );
    let ids: BTreeSet<_> = rows.iter().map(|row| row["id"].as_u64()).collect();
    assert_eq!(ids.len(), 3);
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.detail.contains("3 different depths")));
}

#[test]
fn an_unstated_body_is_proven_for_every_depth() {
    let points = [[3.0, 4.0], [7.0, 6.0], [13.0, 4.0]];
    let model = bored(&[
        (points[0], [3.0, 10.0], false),
        (points[1], [6.0, 10.0], false),
        (points[2], [8.0, 10.0], false),
    ]);
    let mut ctx = Context::testing(&model);
    with_sketch(&mut ctx, 10.0, &points);
    let definition = down(|hole| hole["infer_target_body"] = json!(true));
    map(
        &json!({"name": "Bore", "ordinal": 1}),
        &definition,
        &mut ctx,
        &mut Report::default(),
    )
    .unwrap();
    let extras: Vec<_> = ctx.blends.iter().map(|proof| proof.extra).collect();
    assert_eq!(extras, [Some(0), Some(1), None]);
    assert_eq!(ctx.extra.len(), 2);
}

#[test]
fn an_entry_recess_is_added_to_the_bore_below_it() {
    // The counterbore is 2 mm deep, so the bore wall runs from z = 8 to z = 3.
    let wall = [(TWO[0], [3.0, 8.0], false)];
    let counterbore = recessed(json!({"kind": "counterbore", "diameter": 8.0, "depth": 2.0}));
    let (rows, _) = holes(&wall, &TWO[..1], false, &counterbore).unwrap();
    assert_eq!(rows[0]["depth"], "7 mm");
    assert_eq!(rows[0]["hole"]["cb_depth"], "2 mm");
    // A cone of 90 degrees from diameter 8 to diameter 4 is 2 mm deep.
    let countersink = recessed(json!({"kind": "countersink", "diameter": 8.0,
        "angle": std::f64::consts::FRAC_PI_2}));
    let (rows, _) = holes(&wall, &TWO[..1], false, &countersink).unwrap();
    assert_eq!(rows[0]["depth"], "7 mm");
    assert_eq!(rows[0]["hole"]["cs_diameter"], "8 mm");
    // A wall that starts at another height does not belong to this recess.
    let deeper = recessed(json!({"kind": "counterbore", "diameter": 8.0, "depth": 3.0}));
    let why = holes(&wall, &TWO[..1], false, &deeper).unwrap_err();
    assert!(why.contains("floor of its entry recess"), "{why}");
}

#[test]
fn a_position_without_its_wall_is_refused_with_the_reason() {
    let whole = (TWO[0], [3.0, 10.0], false);
    // The second position is outside every wall.
    let why = holes(&[whole], &TWO, false, &down(|_| {})).unwrap_err();
    assert!(why.contains("without such a wall: 1 of 2"), "{why}");
    assert!(!why.contains("later feature"), "{why}");
    // The same loss with a later cut names that cut as a possible cause.
    let why = holes(&[whole], &TWO, true, &down(|_| {})).unwrap_err();
    assert!(why.contains("may have removed the wall"), "{why}");
}

#[test]
fn a_wall_that_a_later_feature_can_have_cut_is_refused() {
    let partial = [(TWO[0], [3.0, 10.0], true)];
    let why = holes(&partial, &TWO[..1], true, &down(|_| {})).unwrap_err();
    assert!(why.contains("may have cut the wall"), "{why}");
    // Two walls of one bore: a later groove through it, or another bore behind a gap.
    let split = [(TWO[0], [7.0, 10.0], false), (TWO[0], [1.0, 5.0], false)];
    let why = holes(&split, &TWO[..1], true, &down(|_| {})).unwrap_err();
    assert!(why.contains("may have cut the wall"), "{why}");
    // Without a later feature the gap was there before the hole.
    let (rows, _) = holes(&split, &TWO[..1], false, &down(|_| {})).unwrap();
    assert_eq!(rows[0]["depth"], "3 mm");
}

#[test]
fn a_drill_point_at_the_first_face_is_refused() {
    let walls = [(TWO[0], [3.0, 10.0], false)];
    let pointed = down(|hole| {
        hole["bottom"] = json!({"kind": "angled", "included_angle": 2.0, "depth_to_tip": false});
    });
    let why = holes(&walls, &TWO[..1], false, &pointed).unwrap_err();
    assert!(why.contains("drill point"), "{why}");
}

#[test]
fn too_many_depths_are_refused_with_their_count() {
    let ends: Vec<f64> = (1..=65).map(f64::from).collect();
    assert_eq!(by_depth(&ends[..64]).unwrap().len(), 64);
    assert!(by_depth(&ends).unwrap_err().contains("65 different depths"));
}
