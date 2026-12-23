//! Shells selected on the feature's historical input, never on its final faces.

use serde_json::{json, Value};

use super::live::Slot;
use super::sketch::number;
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
    // The faces to open on each body, one shell each; no body when SolidCraft finds it.
    let shells = if carried {
        // The rebuilt body its faces are found on, written once they are.
        vec![(None, points)]
    } else if let Some(selection) = definition.get("bodies").filter(|v| !v.is_null()) {
        let names = super::modify::body_names(feature, selection, ctx)?;
        match names.as_slice() {
            [name] => vec![(Some(name.clone()), points)],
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
            [name] => vec![(Some((*name).clone()), points)],
            // No name to state, and no other body that could be meant.
            [] if on_the_only_body(selection, ctx, preceding) => vec![(None, points)],
            _ => by_owner(feature, selection, points, ctx)
                .ok_or("its shell target is not a unique earlier named body")?,
        }
    };
    let offered = super::live::expression(ctx, feature, Slot::ShellThickness, thickness);
    let mut made: Option<Value> = None;
    for (body, points) in shells {
        let id = ctx.id();
        let mut out = json!({"id": id,
            "name": name(feature).map(str::to_owned).unwrap_or_else(|| format!("Shell{id}")),
            "type": "shell", "suppressed": false, "faces": points,
            "thickness": format!("{thickness} mm"),
            "direction": direction, "tangent_chain": false});
        if let (Some(body), Some(fields)) = (body, out.as_object_mut()) {
            fields.insert("body".to_owned(), json!(body));
        }
        if let (Some(name), Some(fields)) = (offered.clone(), out.as_object_mut()) {
            super::live::offer(fields, "thickness", name);
        }
        ctx.extra.extend(made.replace(out));
    }
    made.ok_or_else(|| "its removed faces are not given".to_owned())
}

/// The points of the removed faces, grouped by the body the feature's input state says holds
/// each face. One wall thickness hollows each of those bodies on its own, so one shell per
/// body is the source's shell. `None` when a face's body is not a unique earlier named one.
fn by_owner(
    feature: &Value,
    selection: &Value,
    points: Vec<[f64; 3]>,
    ctx: &Context,
) -> Option<Vec<(Option<String>, Vec<[f64; 3]>)>> {
    if selection.get("kind").and_then(Value::as_str) != Some("historical") {
        return None;
    }
    let value = selection.get("value")?;
    let faces = value.get("faces")?.as_array()?;
    if faces.len() != points.len() {
        return None;
    }
    let mut shells: Vec<(Option<String>, Vec<[f64; 3]>)> = Vec::new();
    for (face, point) in faces.iter().zip(points) {
        let one = json!({"state": value.get("state"), "faces": [face]});
        let body = Some(super::modify::face_owner(feature, Some(&one), ctx)?);
        match shells.iter_mut().find(|(known, _)| *known == body) {
            Some((_, points)) => points.push(point),
            None => shells.push((body, vec![point])),
        }
    }
    Some(shells)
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
        face_profile::carried::Fill::Faces { body: true },
    )
}

#[cfg(test)]
mod tests {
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
                        "origin": [0.0, 0.0, 4.0], "normal": [0.0, 0.0, 1.0]}}]}});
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

    /// The square top faces of boxes T and B, both opened by one shell.
    fn shelled(owners: Value) -> Result<(Value, Vec<Value>), String> {
        let at = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
        let corners = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let mut edges = Vec::new();
        for (face, z) in [("t-top", 10.0), ("b-top", 30.0)] {
            for (n, (a, b)) in corners
                .iter()
                .zip(corners.iter().cycle().skip(1))
                .enumerate()
            {
                edges.push(
                    json!({"edge": format!("{face}-{n}"), "faces": [face], "supports": [],
                    "start": at(a.0, a.1, z), "end": at(b.0, b.1, z),
                    "interior": at((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, z),
                    "tangent": at((b.0 - a.0) / 10.0, (b.1 - a.1) / 10.0, 0.0)}),
                );
            }
        }
        let model = json!({"bodies": [{"id": "t", "name": "T"}, {"id": "b", "name": "B"}],
            "feature_input_topologies": [{"id": "s", "input_of": "shell",
                "bodies": ["t", "b"], "faces": ["t-top", "b-top"],
                "face_owners": owners, "edge_geometry": edges}]});
        let mut ctx = Context::testing(&model);
        ctx.named_bodies.push(("t".into(), "T".into()));
        ctx.named_bodies.push(("b".into(), "B".into()));
        let definition = json!({"thickness": 1.0, "outward": false,
            "removed_faces": {"kind": "historical",
                "value": {"state": "s", "faces": ["t-top", "b-top"]}}});
        let last = map(&json!({"id": "shell"}), &definition, &mut ctx, &[])?;
        Ok((last, ctx.extra.clone()))
    }

    #[test]
    fn a_shell_with_open_faces_on_two_bodies_is_one_shell_each() {
        let (last, first) =
            shelled(json!([{"face": "t-top", "body": "t"}, {"face": "b-top", "body": "b"}]))
                .unwrap();
        assert_eq!(first.len(), 1);
        for (shell, body, height) in [(&first[0], "T", 10.0), (&last, "B", 30.0)] {
            assert_eq!(shell["type"], "shell");
            assert_eq!(shell["body"], body);
            assert_eq!(shell["thickness"], "1 mm");
            assert_eq!(shell["direction"], "inside");
            assert_eq!(shell["faces"].as_array().map(Vec::len), Some(1));
            assert_eq!(shell["faces"][0][2], height);
        }
        assert_ne!(first[0]["id"], last["id"]);

        // A face no body holds leaves the whole shell out.
        let why = shelled(json!([{"face": "t-top", "body": "t"}])).unwrap_err();
        assert!(why.contains("not a unique earlier named body"), "{why}");
    }
}
