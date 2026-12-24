//! Faces deleted from a body, as SolidCraft's delete-face feature.
//!
//! CADIR gives the faces as faces of the feature's own input topology, known by the geometry of
//! the edges around them ([`super::face_profile`]). SolidCraft picks a face by a point on it,
//! on the body as it rebuilds it before the feature, so each face is written as a point inside
//! it. A face the source states only by its plane is found on that body
//! ([`face_profile::carried`]). A selection cadmpeg leaves native or unresolved is refused for that reason.
//!
//! The rebuilt body can have its faces split or merged in another way than the source's, so the
//! faces are looked for there by their boundaries before the points are kept
//! ([`face_profile::picked`]). Faces of several bodies become one feature for each body.

use serde_json::{json, Map, Value};

use super::sketch::V3;
use super::{face_profile, name, Context};

pub(super) fn map(feature: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    let selection = definition.get("faces").ok_or("its faces are not given")?;
    let value = selection.get("value").unwrap_or(&Value::Null);
    let steps: Vec<(Value, Vec<V3>)> = match selection.get("kind").and_then(Value::as_str) {
        Some("historical") => by_body(value, ctx)
            .into_iter()
            .map(|faces| {
                let points = face_profile::interior_points(feature, &faces, ctx)?;
                Ok((faces, points))
            })
            .collect::<Result<_, String>>()?,
        Some("carrier_face") => {
            face_profile::carried::queue(
                selection,
                ctx,
                face_profile::carried::Fill::Faces { body: false },
            )?;
            vec![(Value::Null, Vec::new())]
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
    let mut last = None;
    for (n, (faces, points)) in steps.iter().enumerate() {
        let main = n.saturating_add(1) == steps.len();
        if !faces.is_null() {
            let extra = (!main).then(|| ctx.extra.len());
            face_profile::picked::queue(feature, faces, points, extra, ctx)?;
        }
        let step = written(feature, points, heal, ctx);
        if main {
            last = Some(step);
        } else {
            ctx.extra.push(step);
        }
    }
    last.ok_or_else(|| "its face selection is empty".to_owned())
}

fn written(feature: &Value, points: &[V3], heal: bool, ctx: &mut Context) -> Value {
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
    Value::Object(out)
}

/// The faces `value` selects, apart for each body that owns some, in the order they are picked.
/// They stay together when the input state does not say which body owns each of them.
fn by_body(value: &Value, ctx: &Context) -> Vec<Value> {
    split_by_body(value, ctx).unwrap_or_else(|| vec![value.clone()])
}

fn split_by_body(value: &Value, ctx: &Context) -> Option<Vec<Value>> {
    if ctx.target_version < face_profile::picked::SINCE {
        return None;
    }
    let faces = value.get("faces")?.as_array()?;
    if faces.len() < 2 {
        return None;
    }
    let state = ctx.row("feature_input_topologies", value.get("state")?.as_str()?)?;
    let state = ctx.whole(state);
    let owners = state.get("face_owners")?.as_array()?;
    let mut bodies: Vec<(&Value, Vec<&Value>)> = Vec::new();
    for face in faces {
        let mut rows = owners
            .iter()
            .filter(|row| row.get("face") == Some(face))
            .filter_map(|row| row.get("body"));
        let (Some(body), None) = (rows.next(), rows.next()) else {
            return None;
        };
        match bodies.iter_mut().find(|(known, _)| *known == body) {
            Some((_, held)) => held.push(face),
            None => bodies.push((body, vec![face])),
        }
    }
    // One body keeps the selection as it is stated.
    (bodies.len() > 1).then(|| {
        bodies
            .into_iter()
            .map(|(_, faces)| {
                let mut one = value.clone();
                if let Some(fields) = one.as_object_mut() {
                    fields.insert("faces".to_owned(), json!(faces));
                }
                one
            })
            .collect()
    })
}

#[cfg(test)]
mod tests;
