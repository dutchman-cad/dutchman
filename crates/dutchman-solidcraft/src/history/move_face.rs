//! Faces moved along their normal, as SolidCraft's offset-face feature, or shifted and turned, as
//! its transform-face feature.
//!
//! CADIR gives the faces as faces of the feature's own input topology, known by the geometry of
//! the edges around them ([`super::face_profile`]). SolidCraft picks a face by a point on it, on
//! the body as it rebuilds it before the feature, so each face is written as a point inside it.
//! Its offset is a distance along the outward normal, which is the motion CADIR calls an offset:
//! a positive one makes a boss larger and a hole smaller.
//! For current targets, the unique earlier named body in this part scopes the pick so an
//! overlapping local face in another part cannot capture it. Ambiguous ownership is refused.
//! SolidCraft 0.52 adds translation and rotation of one proven planar or whole cylindrical face.
//!
//! Offsets of round or free-form faces, shifts of several faces, and shifts of a cone
//! ([`face_profile::moved`]) also have their result compared with the body the source has after the
//! step. Without a match the step is refused.

use std::collections::BTreeSet;

use serde_json::{json, Map, Value};

use super::sketch::{dot, number, unit, v3, V3};
use super::{extrude, face_profile, infer, name, Context};
use crate::VersionGate;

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
/// The refusal of a shift when the replay does not have one of its faces.
const SHIFT_UNPROVEN: &str = "a face it moves is not found with its whole boundary on the body SolidCraft rebuilds before it, so the move is not written";

pub(super) fn map(feature: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    if VersionGate::SeveralFaceMoves.supported(ctx.target_version)
        && (shifts_several(definition) || shifts_cone(feature, definition, ctx))
    {
        return shift_each(feature, definition, ctx);
    }
    let refusal = match definition.pointer("/motion/kind").and_then(Value::as_str) {
        Some("translate") if !says_why(definition, ctx) => Some(TRANSLATE_REFUSAL),
        Some("rotate") => Some(ROTATE_REFUSAL),
        _ => None,
    };
    map_motion(feature, definition, ctx).map_err(|reason| refusal.map_or(reason, str::to_owned))
}

/// Whether the step shifts faces of its own input topology.
fn shifts(definition: &Value) -> bool {
    let text = |at: &str| definition.pointer(at).and_then(Value::as_str);
    text("/motion/kind") == Some("translate") && text("/faces/kind") == Some("historical")
}

/// Whether a refused shift gives its own reason. Older targets keep the one for every shift.
fn says_why(definition: &Value, ctx: &Context) -> bool {
    VersionGate::SeveralFaceMoves.supported(ctx.target_version) && shifts(definition)
}

/// Whether the step shifts one face that the source states as a cone.
fn shifts_cone(feature: &Value, definition: &Value, ctx: &Context) -> bool {
    shifts(definition)
        && super::faces::historical_surface(ctx, feature, definition.pointer("/faces/value"))
            == Some("cone")
}

/// Every edge around `face` in the input of `feature`, by the states the source stores.
fn edges_around(feature: &Value, ctx: &Context, face: &str) -> Option<BTreeSet<String>> {
    let id = feature.get("id").and_then(Value::as_str)?;
    ctx.states()?.input_face_edges(id, face)
}

/// Whether the step shifts two or more faces of its own input topology.
fn shifts_several(definition: &Value) -> bool {
    shifts(definition)
        && definition
            .pointer("/faces/value/faces")
            .and_then(Value::as_array)
            .is_some_and(|faces| faces.len() > 1)
}

/// Whether a written feature moves faces of a body.
pub(super) fn moves_faces(feature: &Value) -> bool {
    matches!(
        feature.get("type").and_then(Value::as_str),
        Some("offset_face" | "transform_face")
    )
}

/// Whether a written face move still waits for the comparison of its result.
pub(super) fn compares_result(feature: &Value) -> bool {
    moves_faces(feature) && feature.get(extrude::SPLIT_RESULT).is_some()
}

/// Why a face move is refused after `fit`, the comparison of its result with the body the source
/// has after it; `None` when they match.
pub(super) fn unconfirmed(fit: Result<infer::Fit, String>) -> Option<String> {
    match fit {
        Ok(infer::Fit::Matches(_)) => None,
        Ok(infer::Fit::Exhausted(why)) => Some(why),
        Ok(infer::Fit::Differs(why)) => Some(format!(
            "the body its moved faces give differs from the source's: {why}"
        )),
        Ok(infer::Fit::Unknown) => Some(
            "its moved faces need a comparison with the source's body, which is unavailable"
                .to_owned(),
        ),
        Err(why) => Some(format!(
            "its moved faces are not confirmed by the body the source has after it: {why}"
        )),
    }
}

/// Keeps `row`, the last feature written for the step, only if its result matches the source's.
/// Goes after the proofs of the step's faces, since the comparison runs with the last proof.
fn compare_result(row: &mut Map<String, Value>, ctx: &mut Context) {
    row.insert(extrude::SPLIT_RESULT.to_owned(), json!(true));
    row.insert(extrude::SHAPE_RESULT.to_owned(), json!(true));
    ctx.blends.push(extrude::result_only());
    ctx.topological_replay_required = true;
}

/// How far, in millimeters along each axis, a `translate` motion goes.
fn translation(motion: &Value) -> Result<V3, String> {
    let direction = v3(motion.get("direction"))
        .and_then(unit)
        .ok_or("the direction its faces move is not resolved")?;
    let distance =
        number(motion.get("distance")).ok_or("the distance its faces move is not resolved")?;
    let translate = direction.map(|v| v * distance);
    if translate.iter().any(|v| !v.is_finite()) {
        return Err("its face translation exceeds finite coordinates".into());
    }
    Ok(translate)
}

/// Translating a plane changes only its normal coordinate. Dropping the tangential part
/// prevents a face transform from shearing the walls beside a planar face. Curved faces keep
/// the full translation, and their result comparison decides whether the move is supported.
fn planar_translation(feature: &Value, value: &Value, ctx: &Context, translate: V3) -> V3 {
    if !VersionGate::SeveralFaceMoves.supported(ctx.target_version) {
        return translate;
    }
    match face_profile::planar_normal(feature, value, ctx) {
        Ok(normal) => normal.map(|v| {
            let shifted = v * dot(normal, translate);
            if shifted == 0.0 {
                0.0
            } else {
                shifted
            }
        }),
        Err(_) => translate,
    }
}

/// The fields of a transform-face feature that moves nothing yet.
fn at_rest() -> Map<String, Value> {
    let mut fields = Map::new();
    fields.insert("translate".into(), json!(["0 mm", "0 mm", "0 mm"]));
    fields.insert("rotate_axis".into(), json!([0.0, 0.0, 1.0]));
    fields.insert("origin".into(), json!([0.0, 0.0, 0.0]));
    fields.insert("angle".into(), json!("0 rad"));
    fields
}

/// Shifts faces that are apart from each other, each with a transform-face feature of its own.
fn shift_each(feature: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    let motion = definition
        .get("motion")
        .ok_or("the motion of its faces is not given")?;
    let selection = definition.get("faces").ok_or("its faces are not given")?;
    let translate = translation(motion)?;
    let value = selection.get("value").unwrap_or(&Value::Null);
    let edges_of = |face: &str| edges_around(feature, ctx, face);
    let faces = face_profile::moved::separate(feature, value, &edges_of, ctx)?;
    let count = faces.len();
    let mut last = None;
    for (at, face) in faces.into_iter().enumerate() {
        let proofs = ctx.blends.len();
        let body = match owner_body(feature, selection, ctx)? {
            Owner::Named(owner) => Some(owner),
            Owner::Only => Some(only_live_body(ctx).ok_or(UNNAMED)?),
            Owner::Unnamed => {
                face_profile::carried::queue_owner(feature, &face.one, UNNAMED, ctx)?;
                None
            }
        };
        if !face.cone {
            face_profile::transform_proof(feature, &face.one, ctx, SHIFT_UNPROVEN)?;
        }
        let id = ctx.id();
        let base = name(feature)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("MoveFace{id}"));
        let mut row = at_rest();
        let translate = planar_translation(feature, &face.one, ctx, translate);
        row.insert(
            "translate".into(),
            json!(translate.map(|v| format!("{v} mm"))),
        );
        row.insert("id".into(), json!(id));
        row.insert("type".into(), json!("transform_face"));
        row.insert("suppressed".into(), json!(false));
        row.insert("face".into(), json!(face.point));
        row.insert("body".into(), json!(body));
        let place = at.saturating_add(1);
        if place < count {
            row.insert("name".into(), json!(format!("{base} (face {place})")));
            // The face is found on the body as the shifts before this one leave it.
            let queued = ctx.blends.len();
            extrude::prove_next_extra(ctx, proofs..queued);
            ctx.extra.push(Value::Object(row));
        } else {
            row.insert("name".into(), json!(base));
            last = Some(row);
        }
    }
    let mut last = last.ok_or("its face selection is empty")?;
    compare_result(&mut last, ctx);
    Ok(Value::Object(last))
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
    let mut proofs = Vec::new();
    let mut compared = false;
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
        Some("historical") => {
            let value = selection.get("value").unwrap_or(&Value::Null);
            let several = VersionGate::SeveralFaceMoves.supported(ctx.target_version);
            // A selection of whole cylinders only has the stricter check: the distance has to
            // leave a radius, and no other face may lie on a picked cylinder.
            match face_profile::moved_cylinder::offset_points(feature, value, ctx, distance) {
                Ok((points, Some(proof))) => {
                    cylinders = Some(proof);
                    points
                }
                Err(why) if !several || face_profile::moved_cylinder::leaves_no_radius(&why) => {
                    return Err(why)
                }
                _ if !several => face_profile::offset_planar_points(feature, value, ctx)?,
                _ => {
                    let edges_of = |face: &str| edges_around(feature, ctx, face);
                    let found = face_profile::moved::offset(feature, value, &edges_of, ctx)?;
                    proofs = found.proofs;
                    compared = found.compared;
                    found.points
                }
            }
        }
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
            Owner::Only => Some(only_live_body(ctx).ok_or("its offset face target is not a unique earlier named body; selecting among several input bodies is not supported yet")?),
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
        let mut fields = at_rest();
        if kind == Some("translate") {
            let translate = translation(motion)?;
            let translate = if carried {
                translate
            } else {
                planar_translation(
                    feature,
                    selection.get("value").unwrap_or(&Value::Null),
                    ctx,
                    translate,
                )
            };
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
            let unproven = if kind == Some("rotate") {
                ROTATE_REFUSAL
            } else if says_why(definition, ctx) {
                SHIFT_UNPROVEN
            } else {
                TRANSLATE_REFUSAL
            };
            face_profile::transform_proof(
                feature,
                selection.get("value").unwrap_or(&Value::Null),
                ctx,
                unproven,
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
    if compared {
        for proof in proofs {
            let mut pending = extrude::result_only();
            pending.face = Some(proof);
            ctx.blends.push(pending);
        }
        compare_result(&mut out, ctx);
    }
    Ok(Value::Object(out))
}

/// The one live written body, when earlier steps name exactly one.
fn only_live_body(ctx: &Context) -> Option<String> {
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
            if let Some(name) = only_live_body(ctx) {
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

    use crate::history::{prove_blends, History, Mapping, ResultCheck};
    use crate::verify::{Replay, ReplayedCylinder, ReplayedEdge, ReplayedFace};
    use dutchman_core::{FeatureOutcome, FeatureStatus, InferredAgainst, Report};
    use std::collections::BTreeMap;

    fn xyz(p: V3) -> Value {
        json!({"x": p[0], "y": p[1], "z": p[2]})
    }

    /// The edges of a square top 10 mm wide from `x` at the height `z`, each beside its own side.
    fn top(face: &str, x: f64, z: f64) -> Vec<(String, V3, V3)> {
        let corners = [
            [x, 0.0, z],
            [x + 10.0, 0.0, z],
            [x + 10.0, 10.0, z],
            [x, 10.0, z],
        ];
        (0..4)
            .map(|k| {
                (
                    format!("{face}|{face}{k}"),
                    corners[k],
                    corners[(k + 1) % 4],
                )
            })
            .collect()
    }

    /// The input of a step on the tops `a` and `b` of two blocks, both 10 mm high.
    fn two_tops() -> Value {
        two_squares([("a", 0.0, 10.0), ("b", 20.0, 10.0)], "plane")
    }

    /// The input of a step on the faces `a` and `b`, each a square from its x at its height, on
    /// surfaces of `kind`.
    fn two_squares(squares: [(&str, f64, f64); 2], kind: &str) -> Value {
        let edges: Vec<Value> = squares
            .into_iter()
            .flat_map(|(face, x, z)| top(face, x, z))
            .map(|(name, start, end)| {
                let faces: Vec<&str> = name.split('|').collect();
                let middle: V3 = std::array::from_fn(|k| (start[k] + end[k]) / 2.0);
                let along: V3 = std::array::from_fn(|k| (end[k] - start[k]) / 10.0);
                json!({"edge": faces[1], "faces": faces, "start": xyz(start), "end": xyz(end),
                    "interior": xyz(middle), "tangent": xyz(along)})
            })
            .collect();
        let plane = json!({"kind": kind});
        json!({"feature_input_topologies": [{"id": "s", "input_of": "step",
            "faces": ["a", "b"], "edge_geometry": edges, "face_geometry": [
                {"face": "a", "surface": plane}, {"face": "b", "surface": plane}]}]})
    }

    /// The blocks as SolidCraft rebuilds them, with their tops at these heights.
    fn rebuilt_tops(a: f64, b: f64) -> Replay {
        let mut edges = Vec::new();
        let mut faces = Vec::new();
        for (face, x, z) in [("a", 0.0, a), ("b", 20.0, b)] {
            edges.extend(
                top(face, x, z)
                    .into_iter()
                    .map(|(name, start, end)| ReplayedEdge {
                        start,
                        end,
                        mid: std::array::from_fn(|k| (start[k] + end[k]) / 2.0),
                        length: 10.0,
                        name,
                        index: None,
                        circle: None,
                    }),
            );
            faces.push(ReplayedFace {
                name: face.to_owned(),
                area: 100.0,
                normal: Some([0.0, 0.0, 1.0]),
                cylinder: None,
                point: [x, 0.0, z],
            });
        }
        Replay {
            bodies: vec![("Body 1".to_owned(), edges)],
            faces: vec![faces],
        }
    }

    /// The input of a step on the wall of a hole of radius 4 through a plate 10 mm thick.
    fn hole() -> Value {
        let rims: Vec<Value> = [0.0, 10.0]
            .into_iter()
            .map(|z| {
                json!({"edge": format!("rim{z}"), "faces": ["wall", format!("side{z}")],
                    "start": xyz([4.0, 0.0, z]), "end": xyz([4.0, 0.0, z]),
                    "interior": xyz([-4.0, 0.0, z]), "tangent": xyz([0.0, -1.0, 0.0])})
            })
            .collect();
        json!({"feature_input_topologies": [{"id": "s", "input_of": "step",
            "faces": ["wall"], "edge_geometry": rims,
            "face_geometry": [{"face": "wall", "surface": {"kind": "cylinder"}}]}]})
    }

    /// The input of [`hole`] with the flat top `a` of a block beside it.
    fn hole_and_top() -> Value {
        let mut model = hole();
        let mut tops = two_tops();
        for list in ["edge_geometry", "face_geometry"] {
            let rows = tops["feature_input_topologies"][0][list].take();
            let rows = rows.as_array().unwrap().iter().filter(|row| {
                row["face"] == "a" || row["faces"].as_array().is_some_and(|f| f[0] == "a")
            });
            model["feature_input_topologies"][0][list]
                .as_array_mut()
                .unwrap()
                .extend(rows.cloned());
        }
        model["feature_input_topologies"][0]["faces"] = json!(["wall", "a"]);
        model
    }

    fn rebuilt_hole(radius: f64) -> Replay {
        let edges = [0.0, 10.0]
            .into_iter()
            .map(|z| ReplayedEdge {
                start: [radius, 0.0, z],
                end: [radius, 0.0, z],
                mid: [-radius, 0.0, z],
                length: std::f64::consts::TAU * radius,
                name: format!("wall|side{z}"),
                index: None,
                circle: None,
            })
            .collect();
        Replay {
            bodies: vec![("Body 1".to_owned(), edges)],
            faces: vec![vec![ReplayedFace {
                name: "wall".to_owned(),
                area: std::f64::consts::TAU * radius * 10.0,
                normal: None,
                cylinder: Some(ReplayedCylinder {
                    origin: [0.0; 3],
                    axis: [0.0, 0.0, 1.0],
                    radius,
                }),
                point: [radius, 0.0, 5.0],
            }]],
        }
    }

    fn picked(faces: &[&str], motion: Value) -> Value {
        json!({"faces": {"kind": "historical", "value": {"state": "s", "faces": faces}},
            "motion": motion})
    }

    fn shift() -> Value {
        json!({"kind": "translate", "direction": xyz([0.0, 0.0, 1.0]), "distance": 2.0})
    }

    fn mapped<'a>(
        model: &'a Value,
        definition: &Value,
        target: &str,
    ) -> (Context<'a>, Result<Value, String>) {
        let mut ctx = Context::testing(model);
        ctx.target_version = target.parse().unwrap();
        ctx.named_bodies.push(("body".into(), "Body 1".into()));
        let row = map(&json!({"id": "step", "name": "Step"}), definition, &mut ctx);
        (ctx, row)
    }

    /// Maps `definition` after a block and proves it: `before` gives the body as it stands after
    /// the feature with an id, and `fit` what the comparison of the result finds. Returns the
    /// written features, or the reason the history stops at the step.
    fn written(
        model: &Value,
        definition: &Value,
        before: impl Fn(u64) -> Replay,
        fit: Result<infer::Fit, String>,
    ) -> Result<Vec<Value>, String> {
        const BLOCK: u64 = 1000;
        let (mut ctx, row) = mapped(model, definition, "0.69.0");
        let row = row?;
        let step = row["id"].as_u64().unwrap();
        // Whole cylinders on their own are confirmed on the finished history.
        let later = ctx.offset_cylinders.contains(&step);
        let mut features = vec![json!({"id": BLOCK, "name": "Block", "type": "extrude"})];
        features.append(&mut ctx.extra);
        features.push(row);
        let main = features.len() - 1;
        let mut blends = std::mem::take(&mut ctx.blends);
        for pending in &mut blends {
            pending.feature = pending.extra.map_or(main, |extra| extra + 1);
            pending.outcome = 1;
        }
        let sources: BTreeMap<u64, usize> = features
            .iter()
            .enumerate()
            .map(|(at, row)| (row["id"].as_u64().unwrap(), at.min(1)))
            .collect();
        let outcome = |kind: &str| FeatureOutcome {
            body_unchecked: false,
            source_id: None,
            selected_face_ids: Vec::new(),
            fillet_order_evidence: None,
            blend_diagnostics: Vec::new(),
            output: Default::default(),
            name: None,
            kind: kind.to_owned(),
            status: FeatureStatus::Mapped,
            reason: None,
            ordinal: None,
            variant: None,
            profile_unverified: false,
            reapplied: false,
            final_body: false,
            inferred: None,
            stated: None,
        };
        let mut mapping = Mapping {
            withdrawn: Vec::new(),
            notes: Report::default(),
            result: Ok(History {
                features,
                sources,
                blends,
                next_id: 1001,
                ..History::default()
            }),
            features: vec![outcome("extrude"), outcome("move_face")],
            references: History::default(),
            keep_sketches: true,
        };
        let mut compared = Vec::new();
        prove_blends(
            &mut mapping,
            |_, after, _| Ok(after.iter().map(|id| Ok(before(*id))).collect()),
            |_, _| infer::Fit::Unknown,
            |_, id, last, check| {
                compared.push((id, last, check));
                fit.clone()
            },
            |_, _, _| Ok(infer::Fit::Unknown),
            |_, _| Err("no emboss in this history".to_owned()),
            |_| None,
        );
        let history = mapping.result.unwrap();
        if let Some(reason) = mapping.features[1].reason.clone() {
            assert_eq!(history.features.len(), 1, "{:?}", history.features);
            return Err(reason);
        }
        // One comparison, after the whole step.
        let expected = [(step, true, ResultCheck::Shape)];
        assert_eq!(compared, if later { &[][..] } else { &expected[..] });
        for row in &history.features {
            let fields = row.as_object().unwrap();
            assert!(fields.keys().all(|key| !key.starts_with('_')), "{row}");
        }
        Ok(history.features)
    }

    fn matches() -> Result<infer::Fit, String> {
        Ok(infer::Fit::Matches(infer::Measure {
            against: InferredAgainst::StoredBodies,
            deviation: None,
        }))
    }

    #[test]
    fn a_hole_wall_moves_along_its_outward_normal_when_the_result_matches() {
        // The normal of the wall points at the axis, so 1 mm along it leaves a radius of 3.
        for (model, faces) in [
            (hole(), &["wall"][..]),
            (hole_and_top(), &["wall", "a"][..]),
        ] {
            for (distance, text) in [(1.0, "1 mm"), (-1.0, "-1 mm")] {
                let step = picked(faces, json!({"kind": "offset", "distance": distance}));
                let features = written(&model, &step, |_| rebuilt_hole(4.0), matches()).unwrap();
                let step = &features[1];
                assert_eq!(step["type"], "offset_face");
                assert_eq!(step["distance"], text);
                assert_eq!(step["body"], "Body 1");
                assert_eq!(step["faces"].as_array().unwrap().len(), faces.len());
                let at: V3 = serde_json::from_value(step["faces"][0].clone()).unwrap();
                assert!((at[0].hypot(at[1]) - 4.0).abs() < 1e-9 && (at[2] - 5.0).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn a_round_offset_without_its_wall_or_a_matching_result_is_refused() {
        let step = picked(&["wall", "a"], json!({"kind": "offset", "distance": 1.0}));
        let model = hole_and_top();
        let reason = written(&model, &step, |_| rebuilt_hole(4.5), matches()).unwrap_err();
        assert!(!reason.contains("moved faces"), "{reason}");
        for (fit, expected) in [
            (
                Ok(infer::Fit::Differs("too small".to_owned())),
                "differs from the source's: too small",
            ),
            (Ok(infer::Fit::Unknown), "unavailable"),
            (Err("nothing stored".to_owned()), "nothing stored"),
        ] {
            let reason = written(&model, &step, |_| rebuilt_hole(4.0), fit).unwrap_err();
            assert!(
                reason.contains("moved faces") && reason.contains(expected),
                "{reason}"
            );
        }
    }

    #[test]
    fn a_wall_without_a_stated_surface_needs_a_cylinder_in_the_replay() {
        let mut model = hole();
        model["feature_input_topologies"][0]["face_geometry"] = json!([]);
        let step = picked(&["wall"], json!({"kind": "offset", "distance": 1.0}));
        let features = written(&model, &step, |_| rebuilt_hole(4.0), matches()).unwrap();
        assert_eq!(features[1]["type"], "offset_face");
        // Two equal circles also bound a barrel, which SolidCraft gives as no cylinder.
        let barrel = |_: u64| {
            let mut replay = rebuilt_hole(4.0);
            replay.faces[0][0].cylinder = None;
            replay
        };
        assert!(written(&model, &step, barrel, matches()).is_err());
        let (_, row) = mapped(&model, &step, "0.68.0");
        let reason = row.unwrap_err();
        assert!(reason.contains("needs SolidCraft 0.69"), "{reason}");
    }

    #[test]
    fn two_opposite_flat_faces_are_offset_in_one_step() {
        // The top and the bottom of one block. Both move out of it by the one distance.
        let model = two_squares([("a", 0.0, 10.0), ("b", 0.0, 0.0)], "plane");
        let step = picked(&["a", "b"], json!({"kind": "offset", "distance": 2.0}));
        let (ctx, row) = mapped(&model, &step, "0.69.0");
        let row = row.unwrap();
        assert_eq!(row["type"], "offset_face");
        assert_eq!(row["distance"], "2 mm");
        let points: Vec<V3> = serde_json::from_value(row["faces"].clone()).unwrap();
        let heights: Vec<f64> = points.iter().map(|point| point[2]).collect();
        assert_eq!(heights, [10.0, 0.0]);
        // Flat faces are written as before, without a comparison.
        assert!(ctx.extra.is_empty() && ctx.blends.is_empty());
        assert!(!compares_result(&row));
    }

    #[test]
    fn free_form_faces_with_flat_edges_are_offset_only_when_the_result_matches() {
        let model = two_squares([("a", 0.0, 10.0), ("b", 20.0, 10.0)], "nurbs");
        let step = picked(&["a", "b"], json!({"kind": "offset", "distance": 2.0}));
        let before = |_: u64| rebuilt_tops(10.0, 10.0);
        let features = written(&model, &step, before, matches()).unwrap();
        assert_eq!(features[1]["faces"].as_array().unwrap().len(), 2);
        let bulged = Ok(infer::Fit::Differs("a face bulges".to_owned()));
        let reason = written(&model, &step, before, bulged).unwrap_err();
        assert!(reason.contains("a face bulges"), "{reason}");
    }

    #[test]
    fn two_separate_faces_are_shifted_one_after_the_other() {
        let step = picked(&["a", "b"], shift());
        // The second top is looked for on the body with the first one already 2 mm higher.
        let before = |id: u64| rebuilt_tops(if id == 1000 { 10.0 } else { 12.0 }, 10.0);
        let features = written(&two_tops(), &step, before, matches()).unwrap();
        let [_, first, second] = features.as_slice() else {
            panic!("{features:?}");
        };
        assert_eq!(first["name"], "Step (face 1)");
        assert_eq!(second["name"], "Step");
        for (row, from) in [(first, 0.0), (second, 20.0)] {
            assert_eq!(row["type"], "transform_face");
            assert_eq!(row["body"], "Body 1");
            assert_eq!(row["translate"], json!(["0 mm", "0 mm", "2 mm"]));
            assert_eq!(row["angle"], "0 rad");
            let at: V3 = serde_json::from_value(row["face"].clone()).unwrap();
            assert!(at[0] > from && at[0] < from + 10.0 && (at[2] - 10.0).abs() < 1e-9);
        }
        // A top that is not there, and a result that is not the source's.
        let gone = written(&two_tops(), &step, |_| rebuilt_tops(10.0, 11.0), matches());
        assert!(gone.unwrap_err().contains(SHIFT_UNPROVEN));
        let other = written(
            &two_tops(),
            &step,
            before,
            Ok(infer::Fit::Differs("2 mm off".to_owned())),
        );
        assert!(other.unwrap_err().contains("2 mm off"));
    }

    #[test]
    fn a_shift_of_neighbors_or_of_two_bodies_names_the_reason() {
        let mut model = two_tops();
        // The tops now border one common side.
        let state = &mut model["feature_input_topologies"][0];
        state["edge_geometry"][1]["faces"][1] = json!("between");
        state["edge_geometry"][7]["faces"][1] = json!("between");
        let step = picked(&["a", "b"], shift());
        let (_, row) = mapped(&model, &step, "0.69.0");
        let reason = row.unwrap_err();
        assert!(
            reason.contains("picked faces 1 and 2 of 2 border the same face"),
            "{reason}"
        );
        let mut model = two_tops();
        let state = &mut model["feature_input_topologies"][0];
        state["bodies"] = json!(["one", "two"]);
        state["face_owners"] = json!([{"face": "a", "body": "one"}, {"face": "b", "body": "two"}]);
        for motion in [shift(), json!({"kind": "offset", "distance": 2.0})] {
            let (_, row) = mapped(&model, &picked(&["a", "b"], motion), "0.69.0");
            let reason = row.unwrap_err();
            assert!(reason.contains("belong to several bodies"), "{reason}");
        }
    }

    #[test]
    fn turns_of_several_faces_and_older_targets_keep_their_refusal() {
        let model = two_tops();
        let turn = json!({"kind": "rotate", "axis_origin": xyz([0.0; 3]),
            "axis_dir": xyz([0.0, 0.0, 1.0]), "angle": 0.1});
        for (motion, target, expected) in [
            (turn, "0.69.0", ROTATE_REFUSAL),
            (shift(), "0.68.0", TRANSLATE_REFUSAL),
        ] {
            let (_, row) = mapped(&model, &picked(&["a", "b"], motion), target);
            assert_eq!(row, Err(expected.to_owned()));
        }
    }

    #[test]
    fn a_shifted_cone_needs_every_edge_around_it() {
        // The same rows as the hole, with a cone stated and a narrower top.
        let mut model = hole();
        let state = &mut model["feature_input_topologies"][0];
        state["face_geometry"][0]["surface"] = json!({"kind": "cone",
            "origin": xyz([0.0; 3]), "axis": xyz([0.0, 0.0, 1.0])});
        for (key, x) in [("start", 3.0), ("end", 3.0), ("interior", -3.0)] {
            state["edge_geometry"][1][key]["x"] = json!(x);
        }
        let step = picked(&["wall"], shift());
        let (_, row) = mapped(&model, &step, "0.69.0");
        let reason = row.unwrap_err();
        assert!(
            reason.contains("the file doesn't list every edge around it"),
            "{reason}"
        );
        let (_, row) = mapped(&model, &step, "0.68.0");
        assert_eq!(row, Err(TRANSLATE_REFUSAL.to_owned()));
    }

    #[test]
    fn a_refused_shift_of_one_face_says_why_on_a_new_target() {
        // A quarter of a cylinder of radius 5, 10 mm high, between two straight sides.
        let half = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
        let along = std::f64::consts::FRAC_1_SQRT_2;
        let mut rows: Vec<Value> = [0.0, 10.0]
            .into_iter()
            .map(|z| {
                json!({"edge": format!("arc{z}"), "faces": ["wall", format!("cap{z}")],
                    "start": xyz([5.0, 0.0, z]), "interior": xyz([half, half, z]),
                    "end": xyz([0.0, 5.0, z]), "tangent": xyz([-along, along, 0.0])})
            })
            .collect();
        for (side, x, y) in [("s", 5.0, 0.0), ("t", 0.0, 5.0)] {
            rows.push(json!({"edge": side, "faces": ["wall", side],
                "start": xyz([x, y, 0.0]), "interior": xyz([x, y, 5.0]),
                "end": xyz([x, y, 10.0]), "tangent": xyz([0.0, 0.0, 1.0])}));
        }
        let mut model = hole();
        model["feature_input_topologies"][0]["edge_geometry"] = json!(rows);
        let step = picked(&["wall"], shift());
        for (target, expected) in [
            ("0.68.0", TRANSLATE_REFUSAL),
            (
                "0.69.0",
                "transforming part of a cylinder is not supported yet",
            ),
        ] {
            let (_, row) = mapped(&model, &step, target);
            assert_eq!(row, Err(expected.to_owned()));
        }
        // A flat face that the rebuilt body has 1 mm lower.
        let flat = two_tops();
        let (ctx, row) = mapped(&flat, &picked(&["a"], shift()), "0.69.0");
        assert!(row.is_ok());
        let proof = ctx.blends[0].face.as_ref().unwrap();
        assert_eq!(proof.transform_refusal, Some(SHIFT_UNPROVEN));
        assert!(face_profile::prove_for_outcome(proof, &rebuilt_tops(9.0, 10.0), None).is_err());
    }

    #[test]
    fn one_shifted_face_is_still_written_as_before() {
        let model = two_tops();
        let (ctx, row) = mapped(&model, &picked(&["b"], shift()), "0.69.0");
        let row = row.unwrap();
        assert_eq!(row["type"], "transform_face");
        assert!(row
            .as_object()
            .unwrap()
            .keys()
            .all(|key| !key.starts_with('_')));
        assert!(ctx.extra.is_empty() && !ctx.topological_replay_required);
        assert_eq!(ctx.blends.len(), 1);
    }
    #[test]
    fn a_free_form_offset_is_never_emitted_without_a_result_comparison() {
        let model = two_squares([("a", 0.0, 10.0), ("b", 20.0, 10.0)], "nurbs");
        let step = picked(&["a"], json!({"kind": "offset", "distance": 1.0}));
        let (_, row) = mapped(&model, &step, "0.68.0");
        let reason = row.unwrap_err();
        assert!(
            reason.contains("free-form") && reason.contains("comparison"),
            "{reason}"
        );
        let reason = written(
            &model,
            &step,
            |_| rebuilt_tops(10.0, 10.0),
            Ok(infer::Fit::Unknown),
        )
        .unwrap_err();
        assert!(reason.contains("unavailable"), "{reason}");
    }
    #[test]
    fn an_oblique_shift_changes_only_the_coordinate_normal_to_a_plane() {
        let model = two_tops();
        let motion = json!({"kind": "translate", "direction": xyz([3.0, 0.0, 2.0]),
            "distance": 13.0_f64.sqrt()});
        for faces in [vec!["a"], vec!["a", "b"]] {
            let (ctx, row) = mapped(&model, &picked(&faces, motion.clone()), "0.69.0");
            let row = row.unwrap();
            for row in ctx.extra.iter().chain(std::iter::once(&row)) {
                let moved = row["translate"].as_array().unwrap();
                let values: Vec<f64> = moved
                    .iter()
                    .map(|v| v.as_str().unwrap().trim_end_matches(" mm").parse().unwrap())
                    .collect();
                assert!(values[0].abs() < 1e-9 && values[1].abs() < 1e-9);
                assert!((values[2] - 2.0).abs() < 1e-9);
            }
        }
    }
}
