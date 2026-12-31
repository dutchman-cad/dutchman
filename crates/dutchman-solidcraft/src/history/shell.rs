//! Shells selected on the feature's historical input, never on its final faces.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::live::Slot;
use super::sketch::{number, V3};
use super::{face_profile, name, Context};

pub(super) fn map(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    preceding: &[Value],
) -> Result<Value, String> {
    let selection = definition
        .get("removed_faces")
        .ok_or("its removed faces are not given")?;
    let mut carried = false;
    let points = match selection.get("kind").and_then(Value::as_str) {
        Some("historical") => face_profile::interior_points(feature,
            selection.get("value").unwrap_or(&Value::Null), ctx)?,
        Some("carrier_face") => {
            queue_carried(definition, selection, ctx)?;
            carried = true;
            Vec::new()
        }
        found @ Some("native" | "unresolved") => return Err(super::unsupported_selection("face", found)),
        Some("historical_partial") => return Err("some shell input faces are not resolved yet".to_owned()),
        Some("produced") => {
            let value = selection.get("value").unwrap_or(&Value::Null);
            match super::produced::points(value, ctx) {
                Ok(points) => points,
                // Where no point can be picked, the face may still be found by its plane on
                // the rebuilt body.
                Err(why) => {
                    let Some(carrier) = value.get("carrier") else {
                        return Err(why);
                    };
                    queue_carried(definition, carrier, ctx).map_err(|_| why)?;
                    carried = true;
                    Vec::new()
                }
            }
        }
        _ => return Err("shell requires faces from its own input topology; final-body faces are not supported yet".to_owned()),
    };
    let thickness = number(definition.get("thickness"))
        .filter(|v| *v > 0.0)
        .ok_or("its shell thickness is not resolved")?;
    // Unstated SolidWorks directions reach here only after infer measured both readings.
    // BothSides states the direction itself; the one-sided outward flag is
    // optional in CADIR and must never be defaulted when no mode states it.
    let direction = match definition.get("mode").and_then(Value::as_str) {
        Some("both_sides") => "both",
        None | Some("skin") => match definition.get("outward").and_then(Value::as_bool) {
            Some(true) => "outside",
            Some(false) => "inside",
            None => return Err("its shell direction is not resolved".to_owned()),
        },
        _ => return Err("this shell offset mode is not supported yet".to_owned()),
    };
    if definition
        .get("join")
        .is_some_and(|v| !v.is_null() && v.as_str() != Some("intersection"))
    {
        return Err("this shell corner continuation is not supported yet".to_owned());
    }
    let body = if carried {
        // The rebuilt body its faces are found on, written once they are.
        None
    } else if let Some(selection) = definition.get("bodies").filter(|v| !v.is_null()) {
        let names = super::modify::body_names(feature, selection, ctx)?;
        match names.as_slice() {
            [name] => Some(name.clone()),
            _ => return Err("shelling several bodies at once is not supported yet".to_owned()),
        }
    } else {
        // SolidCraft can choose the unique earlier body. With several it needs an
        // explicit source scope so an overlapping face cannot select another body.
        let names: std::collections::BTreeSet<_> = ctx
            .named_bodies
            .iter()
            .map(|(_, name)| name)
            .chain(ctx.generated_bodies.iter().map(|(_, name)| name))
            .collect();
        match names.into_iter().collect::<Vec<_>>().as_slice() {
            [name] => Some((*name).clone()),
            // No name to state, and no other body that could be meant.
            [] if on_the_only_body(selection, ctx, preceding) => None,
            _ => return Err("its shell target is not a unique earlier named body".to_owned()),
        }
    };
    let walls = own_walls(feature, definition, ctx, thickness, direction)?;
    // With walls of their own, the offsets below hold differences from this thickness, so a
    // parameter here would move those walls too, which the source does not do.
    let offered = walls
        .is_empty()
        .then(|| super::live::expression(ctx, feature, Slot::ShellThickness, thickness))
        .flatten();
    let id = ctx.id();
    let mut out = json!({"id": id,
        "name": name(feature).map(str::to_owned).unwrap_or_else(|| format!("Shell{id}")),
        "type": "shell", "suppressed": false, "faces": points,
        "thickness": format!("{thickness} mm"),
        "direction": direction, "tangent_chain": false});
    if let (Some(body), Some(fields)) = (body.as_ref(), out.as_object_mut()) {
        fields.insert("body".to_owned(), json!(body));
    }
    if let (Some(name), Some(fields)) = (offered, out.as_object_mut()) {
        super::live::offer(fields, "thickness", name);
    }
    if walls.is_empty() {
        return Ok(out);
    }
    Ok(offset_walls(feature, out, body, walls, ctx))
}

/// The walls of another thickness than the shell's: how far the inner face of each moves after
/// the shell (mm, positive thickens), and a point on each of those faces.
type Walls = Vec<(f64, Vec<V3>)>;

/// Reads the faces with their own thickness. SolidCraft's shell takes one thickness, so each of
/// these walls is the common shell with one face offset by the difference. That is the same
/// solid only where walls meet at square, sharp corners, which is proven on the input body.
fn own_walls(
    feature: &Value,
    definition: &Value,
    ctx: &Context,
    thickness: f64,
    direction: &str,
) -> Result<Walls, String> {
    const UNREAD: &str = "its shell face thicknesses are not resolved";
    let Some(own) = definition.get("face_thickness") else {
        return Ok(Vec::new());
    };
    let own = own
        .as_array()
        .filter(|sets| !sets.is_empty() && sets.len() <= 64)
        .ok_or(UNREAD)?;
    if direction == "both" {
        return Err(
            "a shell to both sides whose faces have their own thickness is not supported yet"
                .to_owned(),
        );
    }
    let removed = definition
        .get("removed_faces")
        .filter(|v| v.get("kind").and_then(Value::as_str) == Some("historical"))
        .and_then(|v| v.get("value"))
        .ok_or("its faces with their own thickness need removed faces from its input topology")?;
    let state = removed.get("state").ok_or(UNREAD)?;
    let mut seen: BTreeSet<&str> = removed
        .get("faces")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut sets = Vec::new();
    let mut reach = thickness;
    for set in own {
        let own = number(set.get("thickness"))
            .filter(|v| *v > 0.0)
            .ok_or(UNREAD)?;
        let faces = set
            .get("faces")
            .filter(|v| v.get("kind").and_then(Value::as_str) == Some("historical"))
            .and_then(|v| v.get("value"))
            .filter(|v| v.get("state") == Some(state))
            .and_then(|v| v.get("faces"))
            .and_then(Value::as_array)
            .filter(|faces| !faces.is_empty())
            .ok_or(UNREAD)?;
        reach = reach.max(own);
        sets.push((own, faces));
    }
    let state = state.as_str().ok_or(UNREAD)?;
    let mut walls: Walls = Vec::new();
    let mut count = 0usize;
    for (own, faces) in sets {
        let mut points = Vec::new();
        for face in faces {
            let id = face.as_str().ok_or(UNREAD)?;
            count = count.saturating_add(1);
            if count > 64 || !seen.insert(id) {
                return Err(
                    "a face of its shell has two thicknesses, or is also removed".to_owned(),
                );
            }
            let (point, inward) = face_profile::wall_point(feature, state, id, ctx, reach)?;
            // The inner face of an inward wall lies in the body; that of an outward wall is
            // its new outer face.
            let depth = if direction == "inside" {
                thickness
            } else {
                -thickness
            };
            let mut inner = point;
            for (value, normal) in inner.iter_mut().zip(inward) {
                *value += normal * depth;
            }
            points.push(inner);
        }
        // A wall as thick as the shell needs no offset.
        if (own - thickness).abs() > crate::tolerances::FACE_POSITION_MM {
            walls.push((own - thickness, points));
        }
    }
    Ok(walls)
}

/// Writes the shell before the offsets of its walls. The last offset is the step that stands for
/// the source feature.
fn offset_walls(
    feature: &Value,
    mut shell: Value,
    body: Option<String>,
    walls: Walls,
    ctx: &mut Context,
) -> Value {
    let base = name(feature).map(str::to_owned).unwrap_or_else(|| {
        format!(
            "Shell{}",
            shell.get("id").and_then(Value::as_u64).unwrap_or(0)
        )
    });
    if let Some(fields) = shell.as_object_mut() {
        fields.insert("name".to_owned(), json!(format!("{base} common wall")));
    }
    let mut steps = vec![shell];
    let count = walls.len();
    for (index, (distance, points)) in walls.into_iter().enumerate() {
        let step = if index.saturating_add(1) == count {
            base.clone()
        } else {
            format!("{base} own wall {}", index.saturating_add(1))
        };
        let mut offset = json!({"id": ctx.id(), "name": step, "type": "offset_face",
            "suppressed": false, "faces": points, "distance": format!("{distance} mm")});
        if let (Some(body), Some(fields)) = (body.as_ref(), offset.as_object_mut()) {
            fields.insert("body".to_owned(), json!(body));
        }
        steps.push(offset);
    }
    // `walls` is not empty, so the last step is an offset.
    let last = steps.pop().unwrap_or(Value::Null);
    ctx.extra.extend(steps);
    last
}

/// Whether a Creo shell whose removed faces are named by their extrude can only mean the body of
/// that extrude. Creo files don't say which body a step makes, so the extrude leaves its body
/// without a name. Its profile must be one region, and nothing else before the shell may make,
/// join, cut or split a body.
fn on_the_only_body(selection: &Value, ctx: &Context, preceding: &[Value]) -> bool {
    if !super::sheet::from_creo(ctx)
        || selection.get("kind").and_then(Value::as_str) != Some("produced")
    {
        return false;
    }
    let value = selection.get("value").unwrap_or(&Value::Null);
    let Some(extrude) = value
        .get("feature")
        .and_then(Value::as_str)
        .and_then(|id| ctx.feature_ids.get(id))
    else {
        return false;
    };
    let mut made = false;
    for step in preceding {
        match step.get("type").and_then(Value::as_str) {
            Some("fillet" | "chamfer") => {}
            Some("extrude")
                if !made
                    && step.get("id").and_then(Value::as_u64) == Some(*extrude)
                    && step.get("operation").and_then(Value::as_str) == Some("new_body")
                    && step.get("suppressed").and_then(Value::as_bool) != Some(true) =>
            {
                made = true;
            }
            _ if super::keeps_bodies(step) => {}
            _ => return false,
        }
    }
    made && super::produced::one_region(value, ctx)
}

/// Queues the faces of a `carrier_face` selection for a shell.
fn queue_carried(definition: &Value, selection: &Value, ctx: &mut Context) -> Result<(), String> {
    // The body is the one the faces are found on; a stated one could not be checked.
    if definition.get("bodies").is_some_and(|v| !v.is_null()) {
        return Err("a shell that names its bodies and states its faces only by their planes is not supported yet".to_owned());
    }
    face_profile::carried::queue(
        selection,
        ctx,
        face_profile::carried::Fill::Faces { several: true },
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    #[test]
    fn a_face_no_point_can_be_picked_on_is_found_by_its_plane() {
        let shell = |carrier: bool| {
            let mut ctx = Context::testing(&Value::Null);
            ctx.target_version = crate::SolidCraftVersion::V0_69_0;
            // Its extrude was not rebuilt here, so no point can be picked.
            let mut definition = json!({"removed_faces": {"kind": "produced",
                "value": {"feature": "block", "surfaces": []}},
                "thickness": 1.0, "outward": false});
            if carrier {
                definition["removed_faces"]["value"]["carrier"] = json!({"kind": "carrier_face",
                    "value": {"faces": [{"plane": {
                        "origin": {"x": 0.0, "y": 0.0, "z": 4.0},
                        "normal": {"x": 0.0, "y": 0.0, "z": 1.0}}}]}});
            }
            let mapped = map(&json!({}), &definition, &mut ctx, &[]);
            (mapped, ctx.blends.len())
        };
        let (mapped, queued) = shell(true);
        assert_eq!(mapped.unwrap()["faces"], json!([]));
        assert_eq!(queued, 1);
        let (mapped, queued) = shell(false);
        assert!(mapped.unwrap_err().contains("was not rebuilt"));
        assert_eq!(queued, 0);
    }

    /// The input state of a 40 by 30 by 20 box, faces named by the side they are on.
    fn box_state() -> Value {
        let size: [f64; 3] = [40.0, 30.0, 20.0];
        let sides = [["x0", "x1"], ["y0", "y1"], ["z0", "z1"]];
        let mut edges = Vec::new();
        for (along, length) in size.iter().enumerate() {
            let (a, b) = ((along + 1) % 3, (along + 2) % 3);
            for (i, j) in [(0_usize, 0_usize), (0, 1), (1, 0), (1, 1)] {
                let at = |t: f64| {
                    let mut p = [0.0; 3];
                    p[along] = t;
                    p[a] = if i == 0 { 0.0 } else { size[a] };
                    p[b] = if j == 0 { 0.0 } else { size[b] };
                    json!({"x": p[0], "y": p[1], "z": p[2]})
                };
                edges.push(json!({"edge": format!("e{along}{i}{j}"),
                    "faces": [sides[a][i], sides[b][j]],
                    "start": at(0.0), "interior": at(length / 2.0), "end": at(*length)}));
            }
        }
        json!({"id": "s", "input_of": "f", "faces": ["x0", "x1", "y0", "y1", "z0", "z1"],
            "edge_geometry": edges})
    }

    fn walls(own: &[(&str, f64)], outward: bool) -> (Result<Value, String>, Vec<Value>) {
        let model = json!({"feature_input_topologies": [box_state()]});
        let mut ctx = Context::testing(&model);
        ctx.target_version = crate::SolidCraftVersion::V0_69_0;
        ctx.named_bodies
            .push(("block".to_owned(), "Body1".to_owned()));
        let pick =
            |face: &str| json!({"kind": "historical", "value": {"state": "s", "faces": [face]}});
        let mut definition = json!({"removed_faces": pick("z1"), "thickness": 3.0,
            "outward": outward});
        if !own.is_empty() {
            definition["face_thickness"] = own
                .iter()
                .map(|(face, thickness)| json!({"faces": pick(face), "thickness": thickness}))
                .collect();
        }
        let mapped = map(&json!({"id": "f"}), &definition, &mut ctx, &[]);
        (mapped, std::mem::take(&mut ctx.extra))
    }

    fn assert_on_plane(step: &Value, axis: usize, at: f64) {
        let value = step["faces"][0][axis].as_f64().unwrap();
        assert!((value - at).abs() < 1e-9, "{step}");
    }

    #[test]
    fn walls_of_their_own_thickness_are_offsets_of_a_common_shell() {
        let (mapped, before) = walls(&[("x0", 5.0), ("y0", 2.0)], false);
        let last = mapped.unwrap();
        assert_eq!(before.len(), 2);
        assert_eq!(before[0]["type"], "shell");
        assert_eq!(before[0]["thickness"], "3 mm");
        for (step, axis, distance) in [(&before[1], 0, "2 mm"), (&last, 1, "-1 mm")] {
            assert_eq!(step["type"], "offset_face");
            assert_eq!(step["distance"], distance);
            assert_eq!(step["body"], "Body1");
            assert_on_plane(step, axis, 3.0);
        }
        let (mapped, before) = walls(&[("x0", 5.0)], true);
        assert_eq!(before.len(), 1);
        assert_on_plane(&mapped.unwrap(), 0, -3.0);
    }

    #[test]
    fn a_wall_that_cannot_be_proven_refuses_the_whole_shell() {
        for own in [("gone", 5.0), ("z1", 5.0), ("x0", 16.0)] {
            let (mapped, before) = walls(&[own], false);
            assert!(mapped.is_err(), "{own:?}");
            assert!(before.is_empty());
        }
    }

    #[test]
    fn a_shell_of_one_thickness_stays_one_step() {
        for own in [&[][..], &[("x0", 3.0)]] {
            let (mapped, before) = walls(own, false);
            assert_eq!(mapped.unwrap()["type"], "shell");
            assert!(before.is_empty());
        }
    }
}
