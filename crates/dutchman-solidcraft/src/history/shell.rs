//! Shells selected on the feature's historical input, never on its final faces.

use serde_json::{json, Value};

use super::live::Slot;
use super::sketch::{number, V3};
use super::{face_profile, name, Context};

/// What [`target`] answers where the removed faces are on several bodies.
const SEVERAL: &str = "shelling several bodies at once is not supported yet";

/// Why a shell of several bodies is refused where nothing says which body each face is on.
const UNPLACED: &str = "shelling several bodies at once is not supported yet where the file does \
not say which earlier named body holds each removed face";

/// A body to shell, where the step names one, and the points on its removed faces.
type Opened = (Option<String>, Vec<V3>);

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
    let shells: Vec<Opened> = if carried {
        // The rebuilt body its faces are found on, written once they are.
        vec![(None, points)]
    } else if let Some(stated) = definition.get("bodies").filter(|v| !v.is_null()) {
        let names = super::modify::body_names(feature, stated, ctx)?;
        match names.as_slice() {
            [name] => vec![(Some(name.clone()), points)],
            _ => each_body(feature, selection, points, Some(&names), ctx)?,
        }
    } else {
        match target(feature, selection, ctx, preceding) {
            Err(why) if why == SEVERAL => each_body(feature, selection, points, None, ctx)?,
            body => vec![(body?, points)],
        }
    };
    let offered = super::live::expression(ctx, feature, Slot::ShellThickness, thickness);
    let count = shells.len();
    if count > 1 {
        // Every shell has to give the body that the source has.
        ctx.topological_replay_required = true;
    }
    let mut last = None;
    for (n, (body, points)) in shells.into_iter().enumerate() {
        let id = ctx.id();
        let mut label = name(feature)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Shell{id}"));
        if n + 1 < count {
            label = format!("{label} (body {})", n + 1);
        }
        let mut out = json!({"id": id, "name": label,
            "type": "shell", "suppressed": false, "faces": points,
            "thickness": format!("{thickness} mm"),
            "direction": direction, "tangent_chain": false});
        if let (Some(body), Some(fields)) = (body, out.as_object_mut()) {
            fields.insert("body".to_owned(), json!(body));
        }
        if let (Some(name), Some(fields)) = (offered.clone(), out.as_object_mut()) {
            super::live::offer(fields, "thickness", name);
        }
        ctx.extra.extend(last.replace(out));
    }
    last.ok_or_else(|| SEVERAL.to_owned())
}

/// The bodies that a shell of several works on, in the order of their first picked face, each
/// with the points on its own removed faces: a SolidCraft Shell works on one body. Only where the
/// state before the shell says which body holds each face. `stated` are the bodies that the source
/// names; one without a removed face is hollowed without an opening, which is not written here.
fn each_body(
    feature: &Value,
    selection: &Value,
    points: Vec<V3>,
    stated: Option<&[String]>,
    ctx: &Context,
) -> Result<Vec<Opened>, String> {
    /// The most bodies one step may shell.
    const MOST: usize = 64;
    let refused = || UNPLACED.to_owned();
    if ctx.target_version < crate::SolidCraftVersion::V0_69_0 {
        return Err(format!(
            "shelling several bodies at once needs SolidCraft 0.69 or newer (target {})",
            ctx.target_version.minor()
        ));
    }
    let value = selection
        .get("value")
        .filter(|_| selection.get("kind").and_then(Value::as_str) == Some("historical"))
        .ok_or_else(refused)?;
    let faces = value
        .get("faces")
        .and_then(Value::as_array)
        .filter(|faces| faces.len() == points.len())
        .ok_or_else(refused)?;
    let mut shells: Vec<Opened> = Vec::new();
    for (face, point) in faces.iter().zip(points) {
        let one = json!({"kind": "historical",
            "value": {"state": value.get("state"), "faces": [face]}});
        let names = super::draft::face_bodies(feature, &one, ctx, UNPLACED)?;
        let [name] = names.as_slice() else {
            return Err(refused());
        };
        // SolidCraft would take the first body of a name that two have.
        if ctx
            .named_bodies
            .iter()
            .any(|(id, known)| known == name && ctx.body_name_shared(id, name))
        {
            return Err("its body name is not unique".to_owned());
        }
        let known = shells
            .iter()
            .position(|(body, _)| body.as_ref() == Some(name));
        if let Some((_, points)) = known.and_then(|at| shells.get_mut(at)) {
            points.push(point);
        } else if shells.len() < MOST {
            shells.push((Some(name.clone()), vec![point]));
        } else {
            return Err(format!(
                "shelling more than {MOST} bodies at once is not supported yet"
            ));
        }
    }
    let has = |name: &String| shells.iter().any(|(body, _)| body.as_ref() == Some(name));
    if stated.is_some_and(|names| names.len() != shells.len() || !names.iter().all(has)) {
        return Err(
            "shelling several bodies at once is not supported yet where one of them has no removed face"
                .to_owned(),
        );
    }
    Ok(shells)
}

/// The body a shell works on when the source states only the faces it removes. `None` where
/// SolidCraft can take the only body there is.
fn target(
    feature: &Value,
    selection: &Value,
    ctx: &Context,
    preceding: &[Value],
) -> Result<Option<String>, String> {
    const UNKNOWN: &str = "its shell target is not a unique earlier named body";
    // SolidCraft can choose the unique earlier body. With several it needs an
    // explicit source scope so an overlapping face cannot select another body.
    let names: std::collections::BTreeSet<_> = ctx
        .named_bodies
        .iter()
        .map(|(_, name)| name)
        .chain(ctx.generated_bodies.iter().map(|(_, name)| name))
        .collect();
    match names.into_iter().collect::<Vec<_>>().as_slice() {
        [name] => Ok(Some((*name).clone())),
        // No name to state, and no other body that could be meant.
        [] if on_the_only_body(selection, ctx, preceding) => Ok(None),
        // The state before the shell says which body holds each of its faces.
        [_, _, ..] if selection.get("kind").and_then(Value::as_str) == Some("historical") => {
            match super::draft::face_bodies(feature, selection, ctx, UNKNOWN)?.as_slice() {
                // SolidCraft would take the first body of a name that two have.
                [name]
                    if ctx
                        .named_bodies
                        .iter()
                        .any(|(id, known)| known == name && ctx.body_name_shared(id, name)) =>
                {
                    Err(UNKNOWN.to_owned())
                }
                [name] => Ok(Some(name.clone())),
                _ => Err(SEVERAL.to_owned()),
            }
        }
        _ => Err(UNKNOWN.to_owned()),
    }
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
    fn a_removed_face_names_the_one_of_several_bodies_that_holds_it() {
        let model = json!({"feature_input_topologies": [
            {"id": "s", "input_of": "shell", "bodies": ["a", "b"], "face_owners": [
                {"face": "f", "body": "b"}, {"face": "g", "body": "a"},
                {"face": "h", "body": "b"}, {"face": "k", "body": "gone"}]}]});
        let found = |step: &str, kind: &str, faces: &[&str]| {
            let mut ctx = Context::testing(&model);
            for (id, name) in [("a", "Lid"), ("b", "Box")] {
                ctx.named_bodies.push((id.to_owned(), name.to_owned()));
            }
            let selection = json!({"kind": kind, "value": {"state": "s", "faces": faces}});
            target(&json!({"id": step}), &selection, &ctx, &[])
        };
        assert_eq!(found("shell", "historical", &["f"]), Ok(Some("Box".into())));
        assert_eq!(
            found("shell", "historical", &["f", "h"]),
            Ok(Some("Box".into()))
        );
        assert_eq!(found("shell", "historical", &["g"]), Ok(Some("Lid".into())));
        let several = found("shell", "historical", &["f", "g"]).unwrap_err();
        assert!(several.contains("several bodies at once"), "{several}");
        // A face or its body that the state does not hold, another step's state, another pick.
        for (step, kind, face) in [
            ("shell", "historical", "x"),
            ("shell", "historical", "k"),
            ("other", "historical", "f"),
            ("shell", "produced", "f"),
        ] {
            let refused = found(step, kind, &[face]).unwrap_err();
            assert!(refused.contains("not a unique earlier named body"));
        }
    }

    #[test]
    fn a_shell_of_several_bodies_is_one_shell_for_each() {
        // Flat unit squares side by side: two on the lid, one on the box between them.
        let square = |face: &str, x: f64| {
            let at = |u: f64, v: f64| json!({"x": x + u, "y": v, "z": 4.0});
            let ring = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.0)];
            ring.windows(2)
                .enumerate()
                .map(|(k, side)| {
                    let (a, b) = (side[0], side[1]);
                    json!({"edge": format!("{face}{k}"), "faces": [face],
                        "start": at(a.0, a.1), "end": at(b.0, b.1),
                        "interior": at((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0),
                        "tangent": {"x": b.0 - a.0, "y": b.1 - a.1, "z": 0.0}})
                })
                .collect::<Vec<_>>()
        };
        let edges = [square("f", 0.0), square("g", 2.0), square("h", 4.0)].concat();
        let model = json!({"feature_input_topologies": [
            {"id": "s", "input_of": "shell", "bodies": ["a", "b", "c"], "faces": ["f", "g", "h"],
                "edge_geometry": edges, "face_owners": [{"face": "f", "body": "a"},
                    {"face": "g", "body": "b"}, {"face": "h", "body": "a"}]}]});
        let run = |names: [&str; 3], bodies: Value, version: crate::SolidCraftVersion| {
            let mut ctx = Context::testing(&model);
            ctx.target_version = version;
            for (id, name) in ["a", "b", "c"].into_iter().zip(names) {
                ctx.named_bodies.push((id.to_owned(), name.to_owned()));
            }
            let definition = json!({"bodies": bodies, "thickness": 1.0, "outward": false,
                "removed_faces": {"kind": "historical",
                    "value": {"state": "s", "faces": ["f", "g", "h"]}}});
            let last = map(
                &json!({"id": "shell", "name": "Shell"}),
                &definition,
                &mut ctx,
                &[],
            )?;
            assert!(ctx.topological_replay_required);
            let mut all = std::mem::take(&mut ctx.extra);
            all.push(last);
            Ok::<_, String>(all)
        };
        let newest = crate::SolidCraftVersion::V0_69_0;
        let names = ["Lid", "Box", "Pin"];
        let picked = |ids: &[&str]| json!({"kind": "bodies", "value": ids});
        for bodies in [Value::Null, picked(&["b", "a"])] {
            let all = run(names, bodies, newest).unwrap();
            assert_eq!(all.len(), 2);
            assert_eq!(all[0]["name"], "Shell (body 1)");
            assert_eq!(all[1]["name"], "Shell");
            assert_ne!(all[0]["id"], all[1]["id"]);
            assert_eq!(all[0]["body"], "Lid");
            assert_eq!(all[1]["body"], "Box");
            let opened = |shell: &Value| -> Vec<i64> {
                let faces = shell["faces"].as_array().unwrap().iter();
                faces
                    .map(|at| at[0].as_f64().unwrap().floor() as i64)
                    .collect()
            };
            assert_eq!(opened(&all[0]), [0, 4]);
            assert_eq!(opened(&all[1]), [2]);
            assert!(all.iter().all(|shell| shell["thickness"] == "1 mm"));
        }
        // A body without an opening, a name two bodies have, and an older target.
        let why = run(names, picked(&["a", "b", "c"]), newest).unwrap_err();
        assert!(why.contains("no removed face"), "{why}");
        assert!(run(["Lid", "Box", "Box"], Value::Null, newest).is_err());
        let older = crate::SolidCraftVersion::V0_68_0;
        let why = run(names, Value::Null, older).unwrap_err();
        assert!(why.contains("needs SolidCraft 0.69"), "{why}");
        // Stated bodies, and a face whose owner the state leaves out.
        let mut unowned = model.clone();
        unowned["feature_input_topologies"][0]["face_owners"]
            .as_array_mut()
            .unwrap()
            .pop();
        let mut ctx = Context::testing(&unowned);
        ctx.target_version = newest;
        for (id, name) in ["a", "b", "c"].into_iter().zip(names) {
            ctx.named_bodies.push((id.to_owned(), name.to_owned()));
        }
        let definition = json!({"bodies": picked(&["a", "b"]), "thickness": 1.0,
            "outward": false, "removed_faces": {"kind": "historical",
                "value": {"state": "s", "faces": ["f", "g", "h"]}}});
        let why = map(&json!({"id": "shell"}), &definition, &mut ctx, &[]).unwrap_err();
        assert!(why.contains("which earlier named body holds"), "{why}");
    }

    #[test]
    fn a_state_that_only_numbers_its_bodies_names_the_shelled_one_unless_two_share_the_name() {
        let block = |n: u64| {
            json!({"id": format!("block{n}"), "ordinal": n, "outputs": [format!("final{n}")],
                "source_properties": {"affected_bodies": n.to_string()}})
        };
        let model = json!({"features": [block(1), block(2), block(3)],
            "feature_input_topologies": [{"id": "s", "input_of": "shell",
                "bodies": ["held:1", "held:2", "held:3"],
                "face_owners": [{"face": "f", "body": "held:2"}]}]});
        for (names, found) in [
            (["Lid", "Box", "Pin"], Some("Box")),
            (["Box", "Box", "Pin"], None),
            (["Lid", "Box", "Lid"], Some("Box")),
        ] {
            let mut ctx = Context::testing(&model);
            for (n, name) in (1..).zip(names) {
                let body = (format!("final{n}"), name.to_owned());
                ctx.named_bodies.push(body);
            }
            let selection = json!({"kind": "historical", "value": {"state": "s", "faces": ["f"]}});
            let shell = json!({"id": "shell", "ordinal": 4});
            let body = target(&shell, &selection, &ctx, &[]);
            assert_eq!(body.ok().flatten().as_deref(), found, "{names:?}");
        }
    }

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
}
