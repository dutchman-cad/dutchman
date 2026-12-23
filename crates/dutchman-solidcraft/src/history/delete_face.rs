//! Faces deleted from a body, as SolidCraft's delete-face feature.
//!
//! CADIR gives the faces as faces of the feature's own input topology, known by the geometry of
//! the edges around them ([`super::face_profile`]). SolidCraft picks a face by a point on it,
//! on the body as it rebuilds it before the feature, so each face is written as a point inside
//! it. A face the source states only by its plane is found on that body
//! ([`face_profile::carried`]). A selection cadmpeg leaves native or unresolved is refused for that reason.
//!
//! Where SolidCraft refused the picked faces, a later pass picks every face the source's stored
//! states show the step removed ([`super::remedy`]).

use serde_json::{json, Map, Value};

use super::{face_profile, name, remedy::Remedy, Context};

pub(super) fn map(feature: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    let selection = definition.get("faces").ok_or("its faces are not given")?;
    let points = match selection.get("kind").and_then(Value::as_str) {
        Some("historical") => {
            let picked = selection.get("value").unwrap_or(&Value::Null);
            match ctx.remedy(feature) {
                Some(Remedy::RemovedFaces) => {
                    face_profile::interior_points(feature, &removed(feature, picked, ctx)?, ctx)?
                }
                _ => face_profile::interior_points(feature, picked, ctx)?,
            }
        }
        Some("carrier_face") => {
            face_profile::carried::queue(
                selection,
                ctx,
                face_profile::carried::Fill::Faces { body: false },
            )?;
            Vec::new()
        }
        found @ Some("native" | "unresolved") => {
            return Err(super::unsupported_selection("face", found))
        }
        Some("historical_partial") => {
            return Err("some of its faces are not resolved in its input topology".to_owned())
        }
        _ => {
            return Err("deleted faces must come from the feature's own input topology".to_owned())
        }
    };
    let heal = definition
        .get("heal")
        .and_then(Value::as_bool)
        .ok_or("whether it heals the gap is not given")?;
    let id = ctx.id();
    let mut out = Map::new();
    out.insert("type".to_owned(), json!("delete_face"));
    out.insert("suppressed".to_owned(), json!(false));
    out.insert("faces".to_owned(), json!(points));
    out.insert("heal".to_owned(), json!(heal));
    out.insert("id".to_owned(), json!(id));
    out.insert(
        "name".to_owned(),
        json!(name(feature)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("DeleteFace{id}"))),
    );
    Ok(Value::Object(out))
}

/// `picked` with every other face the step removed after it, by the states the source stores
/// before and after the step. The picked faces must be among those.
fn removed(feature: &Value, picked: &Value, ctx: &Context) -> Result<Value, String> {
    const UNPROVEN: &str = "the file does not store which faces it removed besides the picked ones";
    let mut faces = picked
        .get("faces")
        .and_then(Value::as_array)
        .cloned()
        .ok_or(UNPROVEN)?;
    let mut others = feature
        .get("id")
        .and_then(Value::as_str)
        .and_then(|id| ctx.states()?.removed_faces(id))
        .ok_or(UNPROVEN)?;
    for face in &faces {
        if !face.as_str().is_some_and(|face| others.remove(face)) {
            return Err(UNPROVEN.to_owned());
        }
    }
    faces.extend(others.into_iter().map(Value::String));
    Ok(json!({"state": picked.get("state"), "faces": faces}))
}
