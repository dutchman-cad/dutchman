#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

/// The half of a cylinder of radius 9 about Z, from Z 0 to 26, on the side of positive Y.
fn half() -> Patch {
    Patch::read(&end()).unwrap()
}

fn end() -> Value {
    json!({"kind": "to_round_face", "face": "wall",
        "surface": {"kind": "cylinder", "origin": {"x": 0.0, "y": 0.0, "z": 0.0},
            "axis": {"x": 0.0, "y": 0.0, "z": 1.0}, "radius": 9.0},
        "patch": {"low": 0.0, "high": 26.0, "from": {"x": 1.0, "y": 0.0, "z": 0.0}, "turn": PI}})
}

fn profile(x: [f64; 2], y: f64, z: [f64; 2]) -> Vec<V3> {
    [(0, 0), (1, 0), (1, 1), (0, 1)]
        .map(|(i, k)| [x[i], y, z[k]])
        .to_vec()
}

const DOWN: V3 = [0.0, -1.0, 0.0];
const UP: V3 = [0.0, 1.0, 0.0];

fn refused(corners: &[V3], travel: V3, why: &str) {
    let reason = meet(&half(), corners, travel).unwrap_err();
    assert!(reason.contains(why), "{why}: {reason}");
}

#[test]
fn a_profile_that_meets_the_face_ends_on_it() {
    let met = meet(&half(), &profile([-4.0, 3.0], 31.0, [8.0, 15.0]), DOWN).unwrap();
    assert!(!met.past_a_rim);
    let [x, y, z] = met.point;
    assert!((x.hypot(y) - 9.0).abs() < 1e-9 && y > 8.0 && (-4.0..3.0).contains(&x));
    assert!((z - 11.5).abs() < 1e-9);
    // From inside the cylinder there is only one wall ahead.
    let met = meet(&half(), &profile([-4.0, 3.0], -2.0, [8.0, 15.0]), UP).unwrap();
    assert!(met.point[1] > 8.0);
}

#[test]
fn a_profile_past_a_rim_is_told_apart_and_picks_a_point_of_the_face() {
    for z in [[20.0, 33.0], [30.0, 40.0], [-6.0, 4.0]] {
        let met = meet(&half(), &profile([-4.0, 3.0], 31.0, z), DOWN).unwrap();
        assert!(met.past_a_rim);
        assert!((2.0..=24.0).contains(&met.point[2]), "{met:?}");
    }
}

#[test]
fn a_profile_that_misses_the_face_says_which_part_does() {
    let z = [8.0, 15.0];
    refused(
        &profile([-4.0, 9.5], 31.0, z),
        DOWN,
        "beside the whole cylinder",
    );
    refused(&profile([-4.0, 3.0], 8.5, z), DOWN, "inside the cylinder");
    refused(&profile([-4.0, 3.0], 31.0, z), UP, "not on the side");
    // From below, the missing half of the cylinder comes first.
    refused(&profile([-4.0, 3.0], -31.0, z), UP, "far side");
    refused(
        &[[20.0, -3.0, 8.0], [20.0, 5.0, 8.0], [20.0, 5.0, 15.0]],
        [-1.0, 0.0, 0.0],
        "a straight side",
    );
    let across = profile([-4.0, 3.0], 31.0, z);
    refused(&across, [0.0, 0.0, 1.0], "runs along");
    refused(&across, [0.0, -0.8, 0.6], "at a slant");
    refused(&[], DOWN, "no known outline");
}

#[test]
fn only_an_extended_round_face_is_settled_here() {
    let model = json!({});
    let ctx = Context::testing(&model);
    let feature = json!({"id": "extrude"});
    assert!(face(&feature, &end(), &ctx).unwrap().is_ok());
    let mut bad = end();
    bad["patch"]["turn"] = json!(-1.0);
    assert!(face(&feature, &bad, &ctx).unwrap().is_err());
    for other in [
        json!({"kind": "blind", "length": 3.0}),
        json!({"kind": "to_face", "face": {"kind": "historical", "value": {}}}),
    ] {
        assert!(face(&feature, &other, &ctx).is_none());
    }
}

/// A join of a rectangle from X -4 to 3 at Y 31, extruded down onto the half cylinder.
fn joined(z: [f64; 2], target: crate::SolidCraftVersion) -> (Result<Value, String>, usize) {
    let corners = [[-4.0, z[0]], [3.0, z[0]], [3.0, z[1]], [-4.0, z[1]]];
    let at = |[u, v]: [f64; 2]| json!({"u": u, "v": v});
    let entities: Vec<Value> = (0..4)
        .map(|n| {
            json!({"id": format!("line{n}"), "sketch": "profile", "geometry": {"kind": "line",
                "start": at(corners[n]), "end": at(corners[(n + 1) % 4])}})
        })
        .collect();
    let model = json!({"sketches": [{"id": "profile", "placement": {"kind": "resolved",
            "frame": {"origin": {"x": 0.0, "y": 31.0, "z": 0.0},
                "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0},
                "normal": {"x": 0.0, "y": -1.0, "z": 0.0}}}}],
        "sketch_entities": entities});
    let mut ctx = Context::testing(&model);
    ctx.target_version = target;
    ctx.builds = true;
    let id = ctx.id();
    let frame = ([0.0, 31.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let (_, sketch) = crate::history::sketch::synthesized(id, "Profile", frame, &entities).unwrap();
    ctx.sketches.insert("profile".into(), sketch);
    let definition = json!({"profile": {"kind": "sketch", "value": "profile"}, "op": "join",
        "solid": true, "start": {"kind": "profile_plane"},
        "direction": {"kind": "profile_normal"},
        "extent": {"kind": "one_sided", "side": {"termination": end()}}});
    let seed = json!({"type": "extrude", "operation": "new_body", "name": "Seed"});
    let feature = json!({"id": "boss", "name": "Boss", "ordinal": 1});
    let out = super::super::map(&feature, &definition, &mut ctx, &[seed]);
    (out, ctx.terminal_faces.len())
}

#[test]
fn an_extrude_ends_at_the_face_and_a_rim_it_passes_needs_the_stored_result() {
    let target = crate::SolidCraftVersion::V0_69_0;
    let (out, proofs) = joined([8.0, 15.0], target);
    let out = out.unwrap();
    let to = out["extent"]["to"].as_array().unwrap();
    assert!(to[1].as_f64().unwrap() > 8.0 && (to[2].as_f64().unwrap() - 11.5).abs() < 1e-9);
    assert_eq!(out["extent"]["direction"], "positive");
    assert_eq!(proofs, 1);
    assert!(out.get(super::super::SHAPE_RESULT).is_none());
    let (out, proofs) = joined([20.0, 33.0], target);
    assert_eq!(out.unwrap()[super::super::SHAPE_RESULT], true);
    assert_eq!(proofs, 1);
}

#[test]
fn an_older_target_says_which_version_the_end_needs() {
    let (out, proofs) = joined([8.0, 15.0], crate::SolidCraftVersion::V0_68_0);
    let reason = out.unwrap_err();
    assert!(reason.contains("needs SolidCraft 0.69"), "{reason}");
    assert_eq!(proofs, 0);
}
