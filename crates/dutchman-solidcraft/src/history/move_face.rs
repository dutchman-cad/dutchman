//! Planar faces, and whole cylinders being offset, moved along their normal, as SolidCraft's offset-face feature.
//!
//! CADIR gives the faces as faces of the feature's own input topology, known by the geometry of
//! the edges around them ([`super::face_profile`]). SolidCraft picks a face by a point on it, on
//! the body as it rebuilds it before the feature, so each face is written as a point inside it.
//! Its offset is a distance along the outward normal, which is the motion CADIR calls an offset.
//! For current targets, the unique earlier named body in this part scopes the pick so an
//! overlapping local face in another part cannot capture it. Ambiguous ownership is refused.
//! SolidCraft 0.52 adds translation and rotation of one proven planar or whole cylindrical face.

use std::collections::BTreeSet;

use serde_json::{json, Map, Value};

use super::sketch::{number, unit, v3};
use super::{face_profile, name, Context};

const TRANSLATE_REFUSAL: &str = "translating faces along a direction is not supported yet; only a move along the face normal is";
const ROTATE_REFUSAL: &str = "rotating faces is not supported yet";
const UNNAMED: &str =
    "its faces' owner body is not one body an earlier feature named; this is not supported yet";

const OFF_BODY: &str = "a face it moves is not on the imported body it moves it on, so that body \
     is not stored as this step took it; this is not supported yet";

/// The body whose faces move.
#[derive(Debug, PartialEq, Eq)]
enum Owner {
    /// The input state holds no other body.
    Only,
    /// One body of several, by its written name.
    Named(String),
    /// One body of several that no earlier step names.
    Unnamed,
}

pub(super) fn map(feature: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    let refusal = match definition.pointer("/motion/kind").and_then(Value::as_str) {
        Some("translate") => Some(TRANSLATE_REFUSAL),
        Some("rotate") => Some(ROTATE_REFUSAL),
        _ => None,
    };
    map_motion(feature, definition, ctx).map_err(|reason| refusal.map_or(reason, str::to_owned))
}

fn map_motion(feature: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    let motion = definition
        .get("motion")
        .ok_or("the motion of its faces is not given")?;
    let kind = motion.get("kind").and_then(Value::as_str);
    let affine = matches!(kind, Some("translate" | "rotate"))
        && crate::VersionGate::TransformFace.supported(ctx.target_version);
    let distance = match motion.get("kind").and_then(Value::as_str) {
        Some("offset") => {
            number(motion.get("distance")).ok_or("the distance its faces move is not resolved")?
        }
        Some("translate" | "rotate") if affine => 0.0,
        Some("translate") => return Err(TRANSLATE_REFUSAL.to_owned()),
        Some("rotate") => return Err(ROTATE_REFUSAL.to_owned()),
        _ => return Err("the motion of its faces is not resolved".to_owned()),
    };
    let selection = definition.get("faces").ok_or("its faces are not given")?;
    let carried = selection.get("kind").and_then(Value::as_str) == Some("carrier_face");
    let owner = if ctx.target_version >= crate::SolidCraftVersion::V0_45_0 {
        owner_body(feature, selection, ctx)?
    } else {
        Owner::Only
    };
    // Set when whole cylinders are offset, which SolidCraft's replay has to confirm.
    let mut cylinders = None;
    let points = match selection.get("kind").and_then(Value::as_str) {
        Some("carrier_face") => {
            // Its points and body are those of the faces found on the rebuilt body.
            face_profile::carried::queue(
                selection,
                ctx,
                if affine {
                    face_profile::carried::Fill::Face
                } else {
                    face_profile::carried::Fill::Faces { several: true }
                },
            )?;
            Vec::new()
        }
        Some("historical") if affine => {
            let value = selection.get("value").unwrap_or(&Value::Null);
            face_profile::transform_points(feature, value, ctx)?
        }
        Some("historical") if kind == Some("offset") => {
            let value = selection.get("value").unwrap_or(&Value::Null);
            let (points, proof) =
                face_profile::moved_cylinder::offset_points(feature, value, ctx, distance)?;
            cylinders = proof;
            points
        }
        Some("historical") => face_profile::planar_points(
            feature,
            selection.get("value").unwrap_or(&Value::Null),
            ctx,
        )?,
        found @ Some("native" | "unresolved") => {
            return Err(super::unsupported_selection("face", found))
        }
        Some("historical_partial") => {
            return Err("some of its faces are not resolved in its input topology".to_owned())
        }
        _ => return Err("moved faces must come from the feature's own input topology".to_owned()),
    };
    // A part's local coordinates can overlap another part evaluated earlier. Scope
    // the pick to its live historical body, never to a body inferred from the point
    // or the feature's final output. Older targets retain their existing encoding.
    let body = if ctx.target_version >= crate::SolidCraftVersion::V0_45_0 {
        match owner {
            Owner::Named(name) => Some(name),
            Owner::Only if carried => None,
            // One body owns the faces, but no earlier step names it: it is the rebuilt body that
            // has exactly these faces.
            Owner::Unnamed => {
                face_profile::carried::queue_owner(
                    feature,
                    selection.get("value").unwrap_or(&Value::Null),
                    UNNAMED,
                    ctx,
                )?;
                None
            }
            Owner::Only => Some(only_live(ctx).ok_or("its offset face target is not a unique earlier named body; selecting among several input bodies is not supported yet")?),
        }
    } else {
        None
    };
    // SolidCraft finds each face by its point, on the body as the design holds it. An
    // imported body can be checked here; a point off it would fail the rebuild.
    if !affine {
        if let Some(records) = body.as_deref().and_then(|name| ctx.imported.get(name)) {
            if !super::faces::hold_points(records, &points) {
                return Err(OFF_BODY.to_owned());
            }
        }
    }
    if affine {
        let point = match points.as_slice() {
            [point] => *point,
            [] if carried => [0.0; 3],
            _ => return Err("transforming several faces is not supported yet".into()),
        };
        let mut fields = Map::new();
        fields.insert("translate".into(), json!(["0 mm", "0 mm", "0 mm"]));
        fields.insert("rotate_axis".into(), json!([0.0, 0.0, 1.0]));
        fields.insert("origin".into(), json!([0.0, 0.0, 0.0]));
        fields.insert("angle".into(), json!("0 rad"));
        if kind == Some("translate") {
            let direction = v3(motion.get("direction"))
                .and_then(unit)
                .ok_or("the direction its faces move is not resolved")?;
            let distance = number(motion.get("distance"))
                .ok_or("the distance its faces move is not resolved")?;
            let translate = direction.map(|v| v * distance);
            if translate.iter().any(|v| !v.is_finite()) {
                return Err("its face translation exceeds finite coordinates".into());
            }
            fields.insert(
                "translate".into(),
                json!(translate.map(|v| format!("{v} mm"))),
            );
        } else {
            let axis = v3(motion.get("axis_dir"))
                .and_then(unit)
                .ok_or("its rotation axis is not resolved")?;
            let origin =
                v3(motion.get("axis_origin")).ok_or("its rotation pivot is not resolved")?;
            let angle = number(motion.get("angle")).ok_or("its rotation angle is not resolved")?;
            fields.insert("rotate_axis".into(), json!(axis));
            fields.insert("origin".into(), json!(origin));
            fields.insert("angle".into(), json!(format!("{angle} rad")));
        }
        if !carried {
            face_profile::transform_proof(
                feature,
                selection.get("value").unwrap_or(&Value::Null),
                ctx,
                if kind == Some("rotate") {
                    ROTATE_REFUSAL
                } else {
                    TRANSLATE_REFUSAL
                },
            )?;
        }
        let id = ctx.id();
        fields.insert("id".into(), json!(id));
        fields.insert("type".into(), json!("transform_face"));
        fields.insert(
            "name".into(),
            json!(name(feature)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("MoveFace{id}"))),
        );
        fields.insert("suppressed".into(), json!(false));
        fields.insert("face".into(), json!(point));
        fields.insert("body".into(), json!(body));
        return Ok(Value::Object(fields));
    }
    let id = ctx.id();
    if let Some(proof) = cylinders {
        // The offset shows only in the result: check it against the stored bodies.
        ctx.topological_replay_required = true;
        ctx.offset_cylinders.push(id);
        ctx.blends.push(proof);
    }
    let mut out = Map::new();
    out.insert("type".to_owned(), json!("offset_face"));
    out.insert("suppressed".to_owned(), json!(false));
    out.insert("faces".to_owned(), json!(points));
    if let Some(body) = body {
        out.insert("body".to_owned(), json!(body));
    }
    out.insert("distance".to_owned(), json!(format!("{distance} mm")));
    out.insert("id".to_owned(), json!(id));
    out.insert(
        "name".to_owned(),
        json!(name(feature)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("MoveFace{id}"))),
    );
    Ok(Value::Object(out))
}

/// The one live written body, when earlier steps name exactly one.
fn only_live(ctx: &Context) -> Option<String> {
    // Import and historical source IDs can name the same live written body.
    // Keep those aliases for identity resolution, but count each body once.
    let live: BTreeSet<_> = ctx
        .named_bodies
        .iter()
        .map(|(_, name)| name)
        .chain(ctx.generated_bodies.iter().map(|(_, name)| name))
        .collect();
    let mut live = live.into_iter();
    match (live.next(), live.next()) {
        (Some(name), None) => Some(name.clone()),
        _ => None,
    }
}

/// Whether the source model of the part holds exactly one body.
fn one_body(ctx: &Context) -> bool {
    let bodies = ctx.geometry.get("bodies").and_then(Value::as_array);
    bodies.is_some_and(|bodies| bodies.len() == 1)
}

/// The written name of the body that owns the faces a step picks by points. `None` where the
/// replay gives it: with the points of a carried pick, or by the faces of a body no earlier step
/// names. Also `None` for the one body of a part that names none, which has no other to mix up;
/// such a step does not join an assembly ([`super::automatic::keep_own_bodies`]).
pub(super) fn picked_body(
    feature: &Value,
    selection: &Value,
    ctx: &mut Context,
) -> Result<Option<String>, String> {
    if selection.get("kind").and_then(Value::as_str) == Some("carrier_face") {
        return Ok(None);
    }
    match owner_body(feature, selection, ctx)? {
        Owner::Named(name) => return Ok(Some(name)),
        Owner::Only => {
            if let Some(name) = only_live(ctx) {
                return Ok(Some(name));
            }
            if ctx.named_bodies.is_empty() && ctx.generated_bodies.is_empty() && one_body(ctx) {
                return Ok(None);
            }
        }
        Owner::Unnamed => {}
    }
    let value = selection.get("value").unwrap_or(&Value::Null);
    face_profile::carried::queue_owner(feature, value, UNNAMED, ctx)?;
    Ok(None)
}

/// The body that owns every selected face, when the input state holds several bodies. The
/// state's `face_owners` bind each face to one body; faces of two bodies and an unowned face
/// refuse.
fn owner_body(feature: &Value, selection: &Value, ctx: &Context) -> Result<Owner, String> {
    let Some(state) = selection
        .pointer("/value/state")
        .and_then(Value::as_str)
        .and_then(|state| ctx.row("feature_input_topologies", state))
    else {
        return Ok(Owner::Only);
    };
    let state = ctx.whole(state);
    let state: &Value = &state;
    let held = state
        .get("bodies")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    if held.len() < 2 {
        return Ok(Owner::Only);
    }
    let faces = selection
        .pointer("/value/faces")
        .and_then(Value::as_array)
        .filter(|faces| !faces.is_empty())
        .ok_or("its face selection is empty")?;
    let owners = state
        .get("face_owners")
        .and_then(Value::as_array)
        .filter(|owners| !owners.is_empty())
        .ok_or("its input topology holds several bodies without face ownership; this is not supported yet")?;
    let mut owner: Option<&Value> = None;
    for face in faces {
        let mut found = owners
            .iter()
            .filter(|row| row.get("face") == Some(face))
            .filter_map(|row| row.get("body"));
        let (Some(body), None) = (found.next(), found.next()) else {
            return Err("one of its faces has no single owner body in its input topology; this is not supported yet".to_owned());
        };
        if owner.is_some_and(|known| known != body) {
            return Err("its faces belong to several bodies; changing faces of several bodies in one step is not supported yet".to_owned());
        }
        owner = Some(body);
    }
    let owner = owner.ok_or("its face selection is empty")?;
    // A body that no earlier step names is found on the replay, by all its selected faces.
    Ok(
        match super::modify::held_body_name(feature, state, held, owner, ctx) {
            Some(name) => Owner::Named(name),
            None => Owner::Unnamed,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unresolved_face_transforms_keep_their_original_refusal() {
        let model = json!({});
        for (motion, expected) in [
            (json!({"kind": "rotate", "axis_origin": {"x":0.0,"y":0.0,"z":0.0},
                "axis_dir": {"x":0.0,"y":0.0,"z":1.0}, "angle":0.1}),
                "rotating faces is not supported yet"),
            (json!({"kind": "translate", "direction": {"x":1.0,"y":0.0,"z":0.0}, "distance":2.0}),
                "translating faces along a direction is not supported yet; only a move along the face normal is"),
        ] {
            let mut ctx = Context::testing(&model);
            ctx.target_version = crate::SolidCraftVersion::V0_52_0;
            let definition = json!({"motion": motion, "faces": {"kind": "native", "value": "synthetic"}});
            assert_eq!(map(&json!({}), &definition, &mut ctx), Err(expected.to_owned()));
        }
    }

    /// Two bodies in the input of an offset of a face of `one`, each made by its own step.
    fn two_bodies(results: Value) -> Value {
        json!({"features": [{"id": "f:one", "ordinal": 1, "outputs": ["end-one"]},
                {"id": "f:two", "ordinal": 2, "outputs": ["end-two"]},
                {"id": "f:offset", "ordinal": 3, "outputs": []}],
            "bodies": [{"id": "end-one"}, {"id": "end-two"}],
            "feature_input_topologies": [{"id": "s", "input_of": "f:offset",
                "bodies": ["one", "two"], "faces": ["top", "side"], "face_owners": [
                    {"face": "top", "body": "one"}, {"face": "side", "body": "two"}]}],
            "feature_result_topologies": results})
    }

    fn made(by: &str, body: &str) -> Value {
        json!({"id": format!("r:{by}"), "output_of": by,
            "members": [{"kind": "body", "id": body}]})
    }

    fn owner(model: &Value, named: &[(&str, &str)], unnamed: bool) -> Result<Owner, String> {
        let mut ctx = Context::testing(model);
        for step in ["f:one", "f:two"] {
            ctx.feature_names.insert(step.into(), step.into());
        }
        for (id, name) in named {
            ctx.named_bodies.push(((*id).into(), (*name).into()));
        }
        ctx.unnamed_bodies = unnamed;
        let faces = json!({"kind": "historical", "value": {"state": "s", "faces": ["top"]}});
        owner_body(&json!({"id": "f:offset", "ordinal": 3}), &faces, &ctx)
    }

    const NAMED: [(&str, &str); 2] = [("end-one", "Body 1"), ("end-two", "Body 2")];

    #[test]
    fn the_owner_of_offset_faces_is_named_by_the_one_step_that_made_it() {
        let model = two_bodies(json!([made("f:one", "one"), made("f:two", "two")]));
        assert_eq!(
            owner(&model, &NAMED, false),
            Ok(Owner::Named("Body 1".to_owned()))
        );
        // Two steps that may have made it, and no name for the other body either.
        let twice = two_bodies(json!([made("f:one", "one"), made("f:two", "one")]));
        assert_eq!(owner(&twice, &NAMED, false), Ok(Owner::Unnamed));
    }

    #[test]
    fn the_owner_of_offset_faces_is_the_only_body_left_without_a_name() {
        let model = two_bodies(json!([made("f:two", "two")]));
        assert_eq!(
            owner(&model, &NAMED, false),
            Ok(Owner::Named("Body 1".to_owned()))
        );
        let open = |model: &Value, named: &[(&str, &str)], unnamed: bool| {
            owner(model, named, unnamed) == Ok(Owner::Unnamed)
        };
        // Two names are left, a body has no name, or neither body has a known maker.
        let three = [NAMED[0], NAMED[1], ("end-three", "Body 3")];
        assert!(open(&model, &three, false));
        assert!(open(&model, &NAMED, true));
        assert!(open(&two_bodies(json!([])), &NAMED, false));
        // Another step than the one behind the name left made the owner.
        let mut other = two_bodies(json!([made("f:two", "two"), made("f:zero", "one")]));
        other["features"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "f:zero", "ordinal": 0, "outputs": []}));
        assert!(open(&other, &NAMED, false));
    }

    #[test]
    fn a_moved_face_takes_the_body_the_step_that_made_it_named() {
        let state = json!({"id": "before", "input_of": "move", "bodies": ["body:4", "body:6"],
            "face_owners": [{"face": "face", "body": "body:6"}]});
        let model = json!({"feature_input_topologies": [state]});
        let feature = json!({"id": "move", "ordinal": 3});
        let selection = json!({"kind": "historical",
            "value": {"state": "before", "faces": ["face"]}});
        let mut ctx = Context::testing(&model);
        assert_eq!(owner_body(&feature, &selection, &ctx), Ok(Owner::Unnamed));
        let made = |step: &str, body: &str, name: &str| {
            ((step.to_owned(), body.to_owned()), name.to_owned())
        };
        ctx.generated_bodies = vec![made("a", "body:4", "Low"), made("b", "body:6", "High")];
        assert_eq!(
            owner_body(&feature, &selection, &ctx),
            Ok(Owner::Named("High".to_owned()))
        );
        // Two steps that list the body leave its name open.
        ctx.generated_bodies.push(made("c", "body:6", "Other"));
        assert_eq!(owner_body(&feature, &selection, &ctx), Ok(Owner::Unnamed));
    }

    #[test]
    fn a_step_that_picks_by_points_names_its_body_or_is_refused() {
        let model = two_bodies(json!([made("f:one", "one"), made("f:two", "two")]));
        let feature = json!({"id": "f:offset", "ordinal": 3});
        let of = |state: &str| json!({"kind": "historical", "value": {"state": state, "faces": ["top"]}});
        let mut ctx = Context::testing(&model);
        for step in ["f:one", "f:two"] {
            ctx.feature_names.insert(step.into(), step.into());
        }
        // Two bodies without a name: which one it is stays open, and the step is refused.
        assert!(picked_body(&feature, &of("one"), &mut ctx).is_err());
        let mut single = model.clone();
        single["bodies"] = json!([{"id": "end-one"}]);
        let mut alone = Context::testing(&single);
        assert_eq!(picked_body(&feature, &of("one"), &mut alone), Ok(None));
        ctx.named_bodies.push(("end-one".into(), "Body 1".into()));
        // One name is live, twice over.
        ctx.generated_bodies = vec![(("f:one".into(), "one".into()), "Body 1".into())];
        let only = Ok(Some("Body 1".to_owned()));
        assert_eq!(picked_body(&feature, &of("one"), &mut ctx), only);
        ctx.named_bodies.push(("end-two".into(), "Body 2".into()));
        ctx.generated_bodies.clear();
        assert_eq!(picked_body(&feature, &of("s"), &mut ctx), only);
        // Several names are live and nothing says which: these faces state no boundary to find
        // the body by, so the step is refused, not written without a body.
        assert!(picked_body(&feature, &of("one"), &mut ctx).is_err());
        // A carried pick is found on the rebuilt body, and takes its name from there.
        let carried = json!({"kind": "carrier_face", "value": {}});
        assert_eq!(picked_body(&feature, &carried, &mut ctx), Ok(None));
    }

    #[test]
    fn affine_face_moves_are_never_written_as_normal_offsets() {
        // A raw matrix has no decoded motion or pivot. Do not infer a normal
        // offset or decompose the matrix here, even on a target with Transform Face.
        // A body Move would move unrelated faces too.
        for transform in [
            json!([
                [1.0, 2e-31, 0.0, -7.0],
                [-2e-31, 1.0, 0.0, 3.0],
                [0.0, 0.0, 1.0, 0.0]
            ]),
            json!([
                [0.0, -1.0, 0.0, -7.0],
                [1.0, 0.0, 0.0, 3.0],
                [0.0, 0.0, 1.0, 0.0]
            ]),
        ] {
            let model = json!({});
            let mut ctx = Context::testing(&model);
            let definition = json!({"motion": {"kind": "transform", "transform": transform}});
            assert_eq!(
                map(&json!({}), &definition, &mut ctx),
                Err("the motion of its faces is not resolved".to_owned())
            );
        }
    }
}
