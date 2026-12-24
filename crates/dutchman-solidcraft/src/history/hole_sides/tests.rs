#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::f64::consts::{PI, TAU};

use super::super::sketch::synthesized;
use super::*;
use crate::verify::{Replay, ReplayedEdge};
use dutchman_core::FeatureOutcome;

const TWO: [[f64; 2]; 2] = [[3.0, 4.0], [7.0, 6.0]];

/// Sketch `s` (feature 7) parallel to XY at `height`, with a point at each of `points`.
pub(in super::super) fn with_sketch(ctx: &mut Context, height: f64, points: &[[f64; 2]]) {
    let entities: Vec<Value> = points
        .iter()
        .enumerate()
        .map(|(k, at)| {
            json!({"id": format!("point{k}"), "construction": false, "geometry": {
                "kind": "point", "position": {"u": at[0], "v": at[1]}}})
        })
        .collect();
    let frame = ([0.0, 0.0, height], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let (_, mapped) = synthesized(7, "Points", frame, &entities).unwrap();
    ctx.sketches.insert("s".to_owned(), mapped);
    ctx.target_version = "0.69.0".parse().unwrap();
}

/// A through-all hole of radius 2 to both sides, whose stated side is down.
fn both(change: impl FnOnce(&mut Value)) -> Value {
    let mut value = json!({"both_sides": true,
        "profile": {"kind": "sketch", "value": "s"}, "profile_filter": "points",
        "direction": {"x": 0.0, "y": 0.0, "z": -1.0},
        "shape": {"diameter": 4.0,
            "construction": {"kind": "form", "value": {"kind": {"kind": "simple"}}}},
        "extent": {"kind": "through_all"}});
    change(&mut value);
    value
}

fn feature() -> Value {
    json!({"id": "bore", "name": "Bore", "ordinal": 1})
}

/// The holes written for `definition` in a plate from z = 0 to z = 10.
fn written(definition: &Value, height: f64, points: &[[f64; 2]]) -> (Vec<Value>, Report) {
    let model = json!({"features": [{"id": "plate", "ordinal": 0,
        "definition": {"kind": "operation", "value": {"kind": "block", "value": {
            "op": "new_body", "dimensions": [10.0, 10.0, 10.0],
            "placement": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]}}}}]});
    let mut ctx = Context::testing(&model);
    ctx.feature_names
        .insert("plate".to_owned(), "Plate".to_owned());
    with_sketch(&mut ctx, height, points);
    let mut report = Report::default();
    let last = map(&feature(), definition, &mut ctx, &mut report).unwrap();
    let mut rows = std::mem::take(&mut ctx.extra);
    rows.push(last);
    (rows, report)
}

fn refused(definition: &Value) -> String {
    let model = json!({});
    let mut ctx = Context::testing(&model);
    with_sketch(&mut ctx, 5.0, &TWO);
    map(&feature(), definition, &mut ctx, &mut Report::default()).unwrap_err()
}

#[test]
fn a_plane_inside_the_material_gets_one_hole_for_each_side_at_the_same_points() {
    let (rows, report) = written(&both(|_| {}), 5.0, &TWO);
    let [first, second] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    assert_eq!(first["name"], "Bore (first side)");
    assert_eq!(second["name"], "Bore");
    assert_ne!(first["id"], second["id"]);
    assert_eq!(first["direction"], json!([0.0, 0.0, -1.0]));
    assert_eq!(second["direction"], json!([0.0, 0.0, 1.0]));
    assert_eq!(first["points"]["ids"], second["points"]["ids"]);
    assert_eq!(first["points"]["ids"].as_array().unwrap().len(), 2);
    assert!(first["points"].get("flip").is_none());
    assert_eq!(second["points"]["flip"], true);
    assert!(rows.iter().all(|row| row.get("depth").is_none()));
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.detail.contains("one hole for each side")));
}

#[test]
fn a_plane_on_a_face_drills_one_side_and_keeps_the_empty_one_open() {
    for (height, down_is_empty) in [(10.0, false), (0.0, true)] {
        let (rows, report) = written(&both(|_| {}), height, &TWO[..1]);
        let flips: Vec<bool> = rows
            .iter()
            .map(|row| row["points"].get("flip").is_some())
            .collect();
        assert_eq!(flips, [down_is_empty, !down_is_empty], "{height}");
        // The pair does cut the plate, so no note may say that the hole changes nothing.
        assert!(!report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("changes nothing")));
    }
}

#[test]
fn only_the_stated_side_gets_the_entry_form_and_the_thread() {
    let counterbore = both(|hole| {
        hole["shape"]["construction"]["value"] = json!({
            "kind": {"kind": "counterbore", "diameter": 8.0, "depth": 2.0},
            "specification": {"kind": "threaded", "designation": "M5", "hand": "left",
                "class": "6H", "modeled": false}});
    });
    let (rows, _) = written(&counterbore, 5.0, &TWO);
    assert_eq!(rows[0]["hole"]["type"], "counterbore");
    assert_eq!(rows[0]["thread"], "M5x0.8");
    assert_eq!(rows[1]["hole"], json!({"type": "simple"}));
    for key in ["thread", "hand", "thread_class", "thread_depth"] {
        assert!(rows[1].get(key).is_none(), "{key}");
    }
    let countersink = both(|hole| {
        hole["shape"]["construction"]["value"]["kind"] =
            json!({"kind": "countersink", "diameter": 8.0, "angle": 1.5});
    });
    let (rows, _) = written(&countersink, 5.0, &TWO);
    assert_eq!(rows[0]["hole"]["type"], "countersink");
    assert_eq!(rows[1]["hole"], json!({"type": "simple"}));
}

#[test]
fn a_placed_hole_follows_its_direction_on_each_side() {
    let placed = both(|hole| {
        hole.as_object_mut().unwrap().remove("profile");
        hole["placements"] = json!([{"kind": "directed",
            "position": {"x": 3.0, "y": 4.0, "z": 5.0},
            "direction": {"x": 0.0, "y": 0.0, "z": -1.0}}]);
    });
    let (rows, _) = written(&placed, 5.0, &TWO);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["position"], rows[1]["position"]);
    assert_eq!(rows[1]["direction"], json!([0.0, 0.0, 1.0]));
}

#[test]
fn what_both_sides_cannot_state_is_refused_with_a_reason() {
    for (extent, why) in [
        (json!({"kind": "blind", "length": 4.0}), "fixed depth"),
        (json!({"kind": "to_last"}), "chosen face"),
        (json!({"kind": "unresolved"}), "did not resolve"),
        (json!(null), "extent is not resolved"),
    ] {
        let reason = refused(&both(|hole| hole["extent"] = extent));
        assert!(reason.contains(why), "{reason}");
    }
    let axis = both(|hole| hole["placements"] = json!([{"kind": "axis"}]));
    assert!(refused(&axis).contains("stated drilling direction"));

    let model = json!({});
    let mut ctx = Context::testing(&model);
    with_sketch(&mut ctx, 5.0, &TWO);
    ctx.target_version = "0.54.0".parse().unwrap();
    let old = map(&feature(), &both(|_| {}), &mut ctx, &mut Report::default()).unwrap_err();
    assert!(old.contains("0.69"), "{old}");
}

/// One solid with a whole cylindrical wall of radius 2 at each point of `walls`, from its first
/// height to its second. A wall marked `open` has only half of its upper rim.
pub(in super::super) fn bored(walls: &[([f64; 2], [f64; 2], bool)]) -> Value {
    let vector = |[x, y]: [f64; 2], z: f64| json!({"x": x, "y": y, "z": z});
    let mut model = json!({"bodies": [{"id": "body", "kind": "solid"}],
        "regions": [{"id": "region", "body": "body"}],
        "shells": [{"id": "shell", "region": "region"}],
        "faces": [], "surfaces": [], "loops": [], "coedges": [], "edges": [], "curves": []});
    let mut add = |arena: &str, row: Value| model[arena].as_array_mut().unwrap().push(row);
    for (k, (at, heights, open)) in walls.iter().enumerate() {
        let id = |part: &str, end: usize| format!("{part}{k}-{end}");
        add(
            "faces",
            json!({"id": id("face", 0), "shell": "shell", "sense": "reversed",
                "surface": id("surface", 0), "loops": {"loops": [id("loop", 0), id("loop", 1)]}}),
        );
        add(
            "surfaces",
            json!({"id": id("surface", 0), "geometry": {"value": {"kind": "cylinder",
                "radius": 2.0, "origin": vector(*at, 0.0), "axis": vector([0.0; 2], 1.0)}}}),
        );
        for (end, height) in heights.iter().enumerate() {
            let sweep = if *open && end == 1 { PI } else { TAU };
            add(
                "loops",
                json!({"id": id("loop", end), "boundary": {"coedges": [id("coedge", end)]}}),
            );
            add(
                "coedges",
                json!({"id": id("coedge", end), "edge": id("edge", end)}),
            );
            add(
                "edges",
                json!({"id": id("edge", end),
                    "carrier": {"curve": id("curve", end), "param_range": [0.0, sweep]}}),
            );
            add(
                "curves",
                json!({"id": id("curve", end), "geometry": {"value": {"kind": "circle",
                    "radius": 2.0, "center": vector(*at, *height), "axis": vector([0.0; 2], 1.0)}}}),
            );
        }
    }
    model
}

/// The holes of a next-face hole to both sides from z = 5, given the stored `walls`.
fn next(
    walls: &[([f64; 2], [f64; 2], bool)],
    points: &[[f64; 2]],
) -> Result<(Vec<Value>, Report), String> {
    let model = bored(walls);
    let mut ctx = Context::testing(&model);
    with_sketch(&mut ctx, 5.0, points);
    let definition = both(|hole| hole["extent"] = json!({"kind": "to_first"}));
    let mut report = Report::default();
    let last = map(&feature(), &definition, &mut ctx, &mut report)?;
    let mut rows = std::mem::take(&mut ctx.extra);
    rows.push(last);
    Ok((rows, report))
}

#[test]
fn a_next_face_hole_ends_each_side_where_its_stored_wall_ends() {
    let (rows, report) = next(
        &[(TWO[0], [1.0, 8.0], false), (TWO[1], [1.0, 8.0], false)],
        &TWO,
    )
    .unwrap();
    assert_eq!(rows.len(), 2);
    // The stated side is down.
    assert_eq!(rows[0]["to"], json!([3.0, 4.0, 1.0]));
    assert_eq!(rows[1]["to"], json!([3.0, 4.0, 8.0]));
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.detail.contains("terminating face is not kept")));

    // The two halves of the wall can also be two faces that meet at the plane.
    let halves = [(TWO[0], [1.0, 5.0], false), (TWO[0], [5.0, 8.0], false)];
    let (rows, _) = next(&halves, &TWO[..1]).unwrap();
    assert_eq!(rows[0]["to"], json!([3.0, 4.0, 1.0]));
    assert_eq!(rows[1]["to"], json!([3.0, 4.0, 8.0]));
}

#[test]
fn a_next_face_hole_with_one_empty_side_is_one_hole() {
    for (wall, end) in [([1.0, 5.0], 1.0), ([5.0, 8.0], 8.0)] {
        let (rows, report) = next(&[(TWO[0], wall, false)], &TWO[..1]).unwrap();
        let [hole] = rows.as_slice() else {
            panic!("{rows:?}")
        };
        assert_eq!(hole["name"], "Bore");
        assert_eq!(hole["to"], json!([3.0, 4.0, end]));
        assert!(report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("no bore on one side")));
    }
}

#[test]
fn a_next_face_hole_without_a_clear_wall_is_refused() {
    let whole = (TWO[0], [1.0, 8.0], false);
    for (walls, points) in [
        // No wall at all, and none at the second point.
        (vec![], &TWO[..1]),
        (vec![whole], &TWO[..]),
        // Another length at the second point.
        (vec![whole, (TWO[1], [2.0, 8.0], false)], &TWO[..]),
        // A rim that is not whole.
        (vec![(TWO[0], [1.0, 8.0], true)], &TWO[..1]),
        // A wall beyond a gap on the side where none starts at the plane.
        (
            vec![(TWO[0], [1.0, 5.0], false), (TWO[0], [7.0, 9.0], false)],
            &TWO[..1],
        ),
    ] {
        assert_eq!(next(&walls, points).unwrap_err(), NEXT);
    }
}

/// How the stand-in for SolidCraft picks the side of a sketch-point hole without a flip.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Picks {
    Down,
    Up,
    /// A side that still has material at the point, down first.
    Material,
    /// It starts at the top face and drills down through everything.
    Everything,
}

/// A plate from `low` to `high` around the sketch plane z = 0. Each row gives the rims of the
/// bore, as SolidCraft would leave them with that pick.
fn drilled(history: &History, after: &[u64], picks: Picks, low: f64, high: f64) -> Replayed {
    let rim = |z: f64| ReplayedEdge {
        start: [2.0, 0.0, z],
        end: [2.0, 0.0, z],
        mid: [-2.0, 0.0, z],
        length: 4.0 * PI,
        name: String::new(),
        index: None,
        circle: None,
        trace: Vec::new(),
    };
    Ok(after
        .iter()
        .map(|last| {
            let (mut down, mut up) = (low == 0.0, high == 0.0);
            for hole in history
                .features
                .iter()
                .filter(|row| row["type"] == "hole" && row["id"].as_u64() <= Some(*last))
            {
                let flip = hole["points"]["flip"] == true;
                if picks == Picks::Everything {
                    (down, up) = (true, true);
                    continue;
                }
                let picked_down = match picks {
                    Picks::Up => false,
                    Picks::Material => !down,
                    _ => true,
                };
                if picked_down != flip {
                    down = true;
                } else {
                    up = true;
                }
            }
            let mut rims = Vec::new();
            if down && low != 0.0 {
                rims.push(rim(low));
            }
            if up && high != 0.0 {
                rims.push(rim(high));
            }
            // A bore from one side only starts at the plane.
            if rims.len() == 1 {
                rims.push(rim(0.0));
            }
            Ok(Replay {
                bodies: vec![("Plate".to_owned(), rims)],
                faces: Vec::new(),
            })
        })
        .collect())
}

/// A plate and a pair of holes down and up, as [`map`] writes them inside the material.
fn mapping(form: &str) -> Mapping {
    let hole = |id: u64, z: f64, form: &str, flip: bool| {
        let mut row = json!({"id": id, "name": format!("Bore {id}"), "type": "hole",
            "position": [0.0, 0.0, 0.0], "direction": [0.0, 0.0, z], "hole": {"type": form},
            "points": {"sketch": 2, "ids": ["p1"]}});
        if flip {
            row["points"]["flip"] = json!(true);
        }
        row
    };
    let mut history = History {
        features: vec![
            json!({"id": 1, "name": "Plate", "type": "extrude"}),
            json!({"id": 2, "name": "Points", "type": "sketch"}),
            hole(3, -1.0, form, false),
            hole(4, 1.0, "simple", true),
        ],
        next_id: 5,
        sources: [(1, 0), (2, 1), (3, 2), (4, 2)].into(),
        ..History::default()
    };
    note(&mut history, 2);
    let outcome = |kind: &str| FeatureOutcome {
        source_id: None,
        selected_face_ids: Vec::new(),
        fillet_order_evidence: None,
        blend_diagnostics: Vec::new(),
        output: Default::default(),
        name: Some(kind.to_owned()),
        kind: kind.to_owned(),
        status: FeatureStatus::Mapped,
        reason: None,
        ordinal: None,
        variant: None,
        profile_unverified: false,
        body_unchecked: false,
        reapplied: false,
        final_body: false,
        inferred: None,
        stated: None,
    };
    Mapping {
        notes: Report::default(),
        result: Ok(history),
        features: ["extrude", "sketch", "hole"].map(outcome).to_vec(),
        references: History::default(),
        keep_sketches: false,
        withdrawn: Vec::new(),
    }
}

fn flips(mapping: &Mapping) -> [bool; 2] {
    let features = &mapping.result.as_ref().unwrap().features;
    [2, 3].map(|at: usize| features[at]["points"].get("flip").is_some())
}

#[test]
fn the_replay_settles_which_side_each_hole_drills() {
    for (picks, want) in [
        (Picks::Down, [false, true]),
        (Picks::Up, [true, false]),
        (Picks::Material, [false, false]),
    ] {
        let mut mapping = mapping("counterbore");
        let stop = settle(
            &mut mapping,
            &mut |history: &History, after: &[u64], _: bool| {
                drilled(history, after, picks, -5.0, 5.0)
            },
        );
        assert_eq!(stop, None, "{picks:?}");
        assert_eq!(flips(&mapping), want, "{picks:?}");
        let history = mapping.result.as_ref().unwrap();
        assert!(history.hole_sides.is_empty());
        let both = drilled(history, &[4], picks, -5.0, 5.0).unwrap();
        let rims = &both[0].as_ref().unwrap().bodies[0].1;
        assert_eq!(rims.len(), 2);
        assert!(rims.iter().all(|rim| rim.start[2] != 0.0), "{picks:?}");
    }
}

#[test]
fn an_empty_side_keeps_the_holes_as_written() {
    let mut mapping = mapping("simple");
    let stop = settle(
        &mut mapping,
        &mut |history: &History, after: &[u64], _: bool| {
            drilled(history, after, Picks::Down, -5.0, 0.0)
        },
    );
    assert_eq!(stop, None);
    assert_eq!(flips(&mapping), [false, true]);
}

/// [`mapping`] with plain holes that each end 5 mm along their stated direction.
fn ended() -> Mapping {
    let mut mapping = mapping("simple");
    let history = mapping.result.as_mut().unwrap();
    for (at, z) in [(2, -5.0), (3, 5.0)] {
        history.features[at]["to"] = json!([0.0, 0.0, z]);
    }
    mapping
}

/// SolidCraft on a sketch inside the material: a hole drills down, or up with `flip`, and is
/// refused when its end lies the other way. `reachable` is false where no setting reaches it.
fn reaches(history: &History, after: &[u64], reachable: bool) -> Replayed {
    Ok(after
        .iter()
        .map(|last| {
            for hole in history
                .features
                .iter()
                .filter(|row| row["type"] == "hole" && row["id"].as_u64() <= Some(*last))
            {
                let up = hole["points"]["flip"] == true;
                if !reachable || up != (hole["to"][2].as_f64() > Some(0.0)) {
                    return Err(format!(
                        "feature {} failed there: the hole's To object is not ahead of the hole",
                        hole["name"]
                    ));
                }
            }
            Ok(Replay {
                bodies: Vec::new(),
                faces: Vec::new(),
            })
        })
        .collect())
}

#[test]
fn a_hole_whose_end_lies_behind_it_is_turned_toward_the_end() {
    // Both holes as written, both wrong, and each one wrong alone.
    for written in [[false, true], [true, false], [true, true], [false, false]] {
        let mut mapping = ended();
        let history = mapping.result.as_mut().unwrap();
        for (at, flipped) in [2, 3].into_iter().zip(written) {
            if flipped
                != history.features[at]["points"]["flip"]
                    .as_bool()
                    .unwrap_or(false)
            {
                flip(&mut history.features[at]);
            }
        }
        let stops = settle_ends(&mut mapping, &mut |history: &History, after: &[u64], _| {
            reaches(history, after, true)
        });
        assert!(stops.is_empty(), "{written:?}: {stops:?}");
        assert_eq!(flips(&mapping), [false, true], "{written:?}");
    }
}

#[test]
fn a_hole_that_no_side_takes_to_its_end_stops_as_written() {
    let mut mapping = ended();
    let stops = settle_ends(&mut mapping, &mut |history: &History, after: &[u64], _| {
        reaches(history, after, false)
    });
    // The second hole is not tried while the first one fails.
    assert_eq!(stops, [(3, NO_SIDE.to_owned())]);
    assert_eq!(flips(&mapping), [false, true]);
}

#[test]
fn a_turned_hole_that_fails_another_way_stops_with_that_refusal() {
    let mut mapping = ended();
    let stops = settle_ends(&mut mapping, &mut |history: &History, after: &[u64], _| {
        if history.features[2]["points"]["flip"] == true {
            return Ok(vec![Err(
                "feature \"Bore 3\" failed there: nothing to cut".to_owned()
            )]);
        }
        reaches(history, after, false)
    });
    let [(3, why)] = stops.as_slice() else {
        panic!("{stops:?}")
    };
    assert!(why.ends_with("nothing to cut"), "{why}");
    assert_eq!(flips(&mapping), [false, true]);
}

#[test]
fn a_hole_the_replay_does_not_try_stays_as_written() {
    for answer in [
        None,
        Some("feature \"Plate\" failed there: the hole's To object is not ahead of the hole"),
        Some("feature \"Bore 3\" failed there: nothing to cut"),
    ] {
        let mut mapping = ended();
        let stops = settle_ends(
            &mut mapping,
            &mut |_: &History, _: &[u64], _| match answer {
                None => Err("no replay".to_owned()),
                Some(why) => Ok(vec![Err(why.to_owned())]),
            },
        );
        assert!(stops.is_empty(), "{answer:?}: {stops:?}");
        assert_eq!(flips(&mapping), [false, true], "{answer:?}");
    }
}

#[test]
fn a_pair_without_a_replay_waits() {
    let mut mapping = mapping("counterbore");
    let stop = settle(&mut mapping, &mut |_: &History, _: &[u64], _: bool| {
        Err("no replay".to_owned())
    });
    assert_eq!(stop, None);
    assert_eq!(flips(&mapping), [false, true]);
    assert_eq!(mapping.result.as_ref().unwrap().hole_sides.len(), 1);
}

#[test]
fn an_unsettled_pair_stops_only_where_the_side_shows() {
    for (form, thread, stops) in [
        ("simple", false, false),
        ("simple", true, true),
        ("counterbore", false, true),
        ("countersink", false, true),
    ] {
        let mut mapping = mapping(form);
        if thread {
            mapping.result.as_mut().unwrap().features[2]["thread"] = json!("M5x0.8");
        }
        let stop = unsettled(&mapping);
        assert_eq!(stop.is_some(), stops, "{form} {thread}");
        stop_at(&mut mapping, stop);
        assert_eq!(mapping.features[2].status == FeatureStatus::Blocked, stops);
    }
}

#[test]
fn an_entry_form_away_from_the_sketch_plane_stops_the_history_there() {
    for (form, stops) in [("simple", false), ("counterbore", true)] {
        let mut mapping = mapping(form);
        let stop = settle(
            &mut mapping,
            &mut |history: &History, after: &[u64], _: bool| {
                drilled(history, after, Picks::Everything, -5.0, 5.0)
            },
        );
        assert_eq!(stop.is_some(), stops, "{form}");
        stop_at(&mut mapping, stop);
        assert_eq!(mapping.features[2].status == FeatureStatus::Blocked, stops);
        if stops {
            assert_eq!(mapping.features[2].reason.as_deref(), Some(ENTRY));
            let kept = &mapping.result.as_ref().unwrap().features;
            assert!(kept.iter().all(|row| row["type"] != "hole"));
        }
    }
}
