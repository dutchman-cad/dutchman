//! Faces deleted from a body, as SolidCraft's delete-face feature.
//!
//! CADIR gives the faces as faces of the feature's own input topology, known by the geometry of
//! the edges around them ([`super::face_profile`]). SolidCraft picks a face by a point on it,
//! on the body as it rebuilds it before the feature, so each face is written as a point inside
//! it. A face the source states only by its plane is found on that body
//! ([`face_profile::carried`]). A selection cadmpeg leaves native or unresolved is refused for that reason.
//!
//! The feature names the body it deletes from: without it, SolidCraft takes the face of any part
//! that has one at the point, and parts touch. A body the history does not name is found on the
//! rebuilt body, and a step whose body stays unknown is refused.

use serde_json::{json, Map, Value};

use super::{face_profile, move_face, name, Context};

pub(super) fn map(feature: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    let selection = definition.get("faces").ok_or("its faces are not given")?;
    let points = match selection.get("kind").and_then(Value::as_str) {
        Some("historical") => face_profile::interior_points(
            feature,
            selection.get("value").unwrap_or(&Value::Null),
            ctx,
        )?,
        Some("carrier_face") => {
            face_profile::carried::queue(
                selection,
                ctx,
                face_profile::carried::Fill::Faces { several: false },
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
    let body = move_face::picked_body(feature, selection, ctx)?;
    let id = ctx.id();
    let mut out = Map::new();
    out.insert("type".to_owned(), json!("delete_face"));
    out.insert("suppressed".to_owned(), json!(false));
    out.insert("faces".to_owned(), json!(points));
    if let Some(body) = body {
        out.insert("body".to_owned(), json!(body));
    }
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
