//! Offset Faces of whole cylinders, such as holes and round bosses.
//!
//! SolidCraft picks a face by a point on it and moves it along its outward normal, so a positive
//! distance makes a boss bigger and a hole smaller. The face is picked only when the whole
//! selection is whole cylinders, and the step stays only when SolidCraft's replay of the history
//! before it shows each of them: its axis, its radius and both its ends.

use serde_json::Value;

use super::super::sketch::{cross, dot, unit, V3};
use super::super::Context;
use super::{
    boundaries, cylinder_carrier, cylinder_pick, norm, plane, samples, scale, sub, EntryFace,
    Proof, Replay, ANGLE, MOVE_NOT_FLAT, NEAR, TAU,
};

const CLOSES_HOLE: &str = "its distance would close the hole, which is not supported yet";
const USES_UP_BOSS: &str = "its distance would use up the round boss, which is not supported yet";
const SIDE_UNKNOWN: &str = "its input does not say whether a cylindrical face is a hole or a boss, so its distance cannot be checked; this is not supported yet";

/// Whether `why` refuses the distance itself, which no other way of writing the step can mend.
pub(in crate::history) fn leaves_no_radius(why: &str) -> bool {
    [CLOSES_HOLE, USES_UP_BOSS, SIDE_UNKNOWN].contains(&why)
}

/// A point on each selected face, and the proof to queue when they are cylinders.
pub(in crate::history) type Moved = (Vec<V3>, Option<super::super::blend::Pending>);

/// The faces an Offset Face of `distance` moves: planar ones as before, or else whole cylinders.
pub(in crate::history) fn offset_points(
    feature: &Value,
    value: &Value,
    ctx: &Context,
    distance: f64,
) -> Result<Moved, String> {
    let why = match super::planar_points(feature, value, ctx) {
        Ok(points) => return Ok((points, None)),
        Err(why) if why == MOVE_NOT_FLAT => why,
        Err(why) => return Err(why),
    };
    // Every face must be a whole cylinder; anything else refuses the step as a whole.
    // Faces that share an edge, as a wall and its cap do, cannot be read together.
    let mut faces = boundaries(feature, value, ctx).map_err(|_| why.clone())?;
    let mut points = Vec::new();
    let mut radii = Vec::new();
    let mut first = None;
    for face in &mut faces {
        if plane(std::slice::from_ref(face), &samples(face)).is_ok() {
            return Err(why);
        }
        let cylinder = cylinder_carrier(face, false).map_err(|_| why.clone())?;
        if !cylinder.curved.iter().all(|c| c.3) {
            return Err(why);
        }
        face.area = TAU * cylinder.radius * (cylinder.high - cylinder.low);
        radii.push((face.source_id.clone(), cylinder.radius));
        let (center, axis) = (cylinder.origin, cylinder.axis);
        let point = cylinder_pick(cylinder).map_err(|_| why.clone())?;
        let delta = sub(point, center);
        let Some(normal) = unit(sub(delta, scale(axis, dot(delta, axis)))) else {
            return Err(why);
        };
        first.get_or_insert((point, normal));
        points.push(point);
    }
    let Some((origin, normal)) = first else {
        return Err(why);
    };
    if !crate::VersionGate::OffsetCylinders.supported(ctx.target_version) {
        return Err(format!(
            "offsetting a whole cylindrical face needs SolidCraft 0.69 or newer (target {})",
            ctx.target_version.minor()
        ));
    }
    for (face, radius) in &radii {
        fits(is_hole(value, face.as_deref(), ctx), *radius, distance)?;
    }
    let helper = if normal[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let Some(x) = unit(cross(helper, normal)) else {
        return Err(why);
    };
    let proof = Proof {
        sketch: 0,
        name: String::new(),
        origin,
        x,
        y: cross(normal, x),
        faces,
        entry: None,
        placements: Vec::new(),
        cylindrical_terminal: true,
        // Also what tells [`moves_others`] that this proof is an Offset Face.
        transform_refusal: Some(MOVE_NOT_FLAT),
        input_faces: Vec::new(),
        inferred_target: false,
        inferred_body: false,
        mirrored_start: None,
        world_side: false,
        inferred_point_side: false,
        datum_entry: false,
        carried: None,
    };
    let pending = EntryFace {
        point: origin,
        normal,
        rings: Vec::new(),
        sagitta: 0.0,
        proof,
    }
    .existing();
    Ok((points, Some(pending)))
}

/// Whether the input state says the cylinder `face` faces its own axis, as a hole's wall does.
fn is_hole(value: &Value, face: Option<&str>, ctx: &Context) -> Option<bool> {
    let state = value.get("state").and_then(Value::as_str)?;
    let state = ctx.whole(ctx.row("feature_input_topologies", state)?);
    state
        .get("face_geometry")?
        .as_array()?
        .iter()
        .find(|row| row.get("face").and_then(Value::as_str) == face)?
        .get("reversed")?
        .as_bool()
}

/// Refuses a `distance` that leaves no radius: a hole shrinks by it, a boss grows by it.
fn fits(hole: Option<bool>, radius: f64, distance: f64) -> Result<(), String> {
    match hole {
        Some(true) if radius - distance <= NEAR => Err(CLOSES_HOLE.to_owned()),
        Some(false) if radius + distance <= NEAR => Err(USES_UP_BOSS.to_owned()),
        None if radius - distance.abs() <= NEAR => Err(SIDE_UNKNOWN.to_owned()),
        _ => Ok(()),
    }
}

/// Whether SolidCraft's Offset Face would move a face the source did not select: it also moves
/// every face on the surface of a picked one. `matched` are the rebuilt faces of `proof`.
pub(super) fn moves_others(
    proof: &Proof,
    replay: &Replay,
    matched: &[(usize, usize)],
) -> Result<bool, String> {
    if proof.transform_refusal != Some(MOVE_NOT_FLAT) {
        return Ok(false);
    }
    for face in &proof.faces {
        let source = cylinder_carrier(face, false)?;
        for (body, faces) in replay.faces.iter().enumerate() {
            for (index, candidate) in faces.iter().enumerate() {
                if candidate.cylinder.is_some_and(|rebuilt| {
                    let delta = sub(rebuilt.origin, source.origin);
                    (dot(rebuilt.axis, source.axis).abs() - 1.0).abs() <= ANGLE
                        && (rebuilt.radius - source.radius).abs() <= NEAR
                        && norm(sub(delta, scale(source.axis, dot(delta, source.axis)))) <= NEAR
                }) && !matched.contains(&(body, index))
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const WALL: &str = "wall";

    /// The two rims of a whole cylinder of `radius` about Z, and `flat`, a square.
    fn state(radius: f64, reversed: Option<bool>) -> Value {
        let at = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
        let mut edges: Vec<Value> = [0.0, 10.0]
            .into_iter()
            .enumerate()
            .map(|(i, z)| {
                json!({"edge": format!("rim{i}"), "faces": [WALL],
                    "start": at(radius, 0.0, z), "end": at(radius, 0.0, z),
                    "interior": at(-radius, 0.0, z), "tangent": at(0.0, 1.0, 0.0)})
            })
            .collect();
        let corners = [(20.0, 0.0), (30.0, 0.0), (30.0, 10.0), (20.0, 10.0)];
        for (i, (&a, &b)) in corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .enumerate()
        {
            edges.push(json!({"edge": format!("side{i}"), "faces": ["flat"],
                "start": at(a.0, a.1, 0.0), "end": at(b.0, b.1, 0.0),
                "interior": at((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, 0.0)}));
        }
        // A cap on the wall's second rim, and another whole cylinder further along X.
        edges[1]["faces"] = json!([WALL, "cap"]);
        for (i, z) in [0.0, 10.0].into_iter().enumerate() {
            edges.push(json!({"edge": format!("other{i}"), "faces": ["other"],
                "start": at(50.0 + radius, 0.0, z), "end": at(50.0 + radius, 0.0, z),
                "interior": at(50.0 - radius, 0.0, z), "tangent": at(0.0, 1.0, 0.0)}));
        }
        // A cone's wall: whole rims of two radii.
        for (i, (r, z)) in [(2.0, 20.0), (4.0, 30.0)].into_iter().enumerate() {
            edges.push(json!({"edge": format!("cone{i}"), "faces": ["cone"],
                "start": at(r, 0.0, z), "end": at(r, 0.0, z),
                "interior": at(-r, 0.0, z), "tangent": at(0.0, 1.0, 0.0)}));
        }
        let geometry: Vec<Value> = reversed
            .map(|reversed| json!({"face": WALL, "reversed": reversed}))
            .into_iter()
            .collect();
        json!({"feature_input_topologies": [{"id": "state", "input_of": "move",
            "faces": [WALL, "flat", "cone", "cap", "other"], "edge_geometry": edges,
            "face_geometry": geometry}]})
    }

    fn offset(
        model: &Value,
        faces: &[&str],
        distance: f64,
        target: crate::SolidCraftVersion,
    ) -> Result<usize, String> {
        let mut ctx = Context::testing(model);
        ctx.target_version = target;
        let value = json!({"state": "state", "faces": faces});
        offset_points(&json!({"id": "move"}), &value, &ctx, distance).map(|(points, proof)| {
            assert_eq!(proof.is_some(), faces != ["flat"]);
            points.len()
        })
    }

    fn current(model: &Value, faces: &[&str], distance: f64) -> Result<usize, String> {
        offset(model, faces, distance, crate::SolidCraftVersion::V0_69_0)
    }

    #[test]
    fn a_distance_that_leaves_no_radius_is_refused() {
        for (reversed, closing, reason) in [
            (Some(true), 3.0, CLOSES_HOLE),
            (Some(false), -3.0, USES_UP_BOSS),
        ] {
            let model = state(3.0, reversed);
            assert_eq!(current(&model, &[WALL], closing), Err(reason.to_owned()));
            assert_eq!(
                current(&model, &[WALL], closing * 2.0),
                Err(reason.to_owned())
            );
            // The other way only grows the radius.
            assert_eq!(current(&model, &[WALL], -closing), Ok(1));
            assert_eq!(current(&model, &[WALL], closing / 3.0), Ok(1));
        }
        let unknown = state(3.0, None);
        assert_eq!(current(&unknown, &[WALL], 1.0), Ok(1));
        for distance in [3.0, -3.0] {
            assert_eq!(
                current(&unknown, &[WALL], distance),
                Err(SIDE_UNKNOWN.to_owned())
            );
        }
    }

    #[test]
    fn a_cylinder_is_never_moved_with_a_face_of_another_kind() {
        let model = state(3.0, Some(false));
        for faces in [
            [WALL, "cone"],
            ["cone", WALL],
            [WALL, "flat"],
            ["flat", WALL],
            [WALL, "cap"],
            ["cap", WALL],
        ] {
            assert_eq!(
                current(&model, &faces, 1.0),
                Err(MOVE_NOT_FLAT.to_owned()),
                "{faces:?}"
            );
        }
        assert_eq!(current(&model, &["flat"], 1.0), Ok(1));
    }

    #[test]
    fn several_whole_cylinders_are_moved_together() {
        let model = state(3.0, Some(false));
        assert_eq!(current(&model, &[WALL, "other"], 1.0), Ok(2));
    }

    #[test]
    fn older_targets_name_the_release_a_cylinder_needs() {
        let model = state(3.0, Some(false));
        let error = offset(&model, &[WALL], 1.0, crate::SolidCraftVersion::V0_52_0).unwrap_err();
        assert!(error.contains("needs SolidCraft 0.69 or newer"), "{error}");
    }

    #[test]
    fn a_second_face_on_a_picked_cylinder_refuses_the_move() {
        let model = state(3.0, Some(false));
        let mut ctx = Context::testing(&model);
        ctx.target_version = crate::SolidCraftVersion::V0_69_0;
        let value = json!({"state": "state", "faces": [WALL]});
        let (_, pending) = offset_points(&json!({"id": "move"}), &value, &ctx, 1.0).unwrap();
        let proof = pending.and_then(|pending| pending.face).unwrap();
        let wall = |height: f64, radius: f64| crate::verify::ReplayedFace {
            name: String::new(),
            area: 1.0,
            normal: None,
            cylinder: Some(crate::verify::ReplayedCylinder {
                origin: [0.0, 0.0, height],
                axis: [0.0, 0.0, 1.0],
                radius,
            }),
            point: [radius, 0.0, height],
        };
        let moves = |faces| {
            let replay = Replay {
                bodies: vec![("Body".to_owned(), Vec::new())],
                faces: vec![faces],
            };
            moves_others(&proof, &replay, &[(0, 0)]).unwrap()
        };
        assert!(!moves(vec![wall(0.0, 3.0), wall(0.0, 4.0)]));
        // Another piece of the same surface, further along the axis.
        assert!(moves(vec![wall(0.0, 3.0), wall(40.0, 3.0)]));
    }
}
