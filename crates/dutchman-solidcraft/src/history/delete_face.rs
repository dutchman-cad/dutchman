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

use std::cell::OnceCell;
use std::collections::BTreeMap;

use dutchman_core::design_history::states::FaceEdges;
use serde_json::{json, Map, Value};

use super::{face_profile, name, remedy::Remedy, Context};

pub(super) fn map(feature: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    let selection = definition.get("faces").ok_or("its faces are not given")?;
    let points = match selection.get("kind").and_then(Value::as_str) {
        Some("historical") => {
            let picked = selection.get("value").unwrap_or(&Value::Null);
            // Read only for a face the pick fails on, and then once for the step.
            let healed: OnceCell<Option<BTreeMap<String, FaceEdges>>> = OnceCell::new();
            let edges_of = |face: &str| {
                healed
                    .get_or_init(|| {
                        let id = feature.get("id").and_then(Value::as_str)?;
                        ctx.states()?.healed_faces(id)
                    })
                    .as_ref()?
                    .get(face)
                    .cloned()
            };
            let widened;
            let faces = match ctx.remedy(feature) {
                Some(Remedy::RemovedFaces) => {
                    widened = removed(feature, picked, ctx)?;
                    &widened
                }
                _ => picked,
            };
            let points = face_profile::removed_points(feature, faces, &edges_of, ctx)?;
            // Such a pick takes each side's three points for its course. Only the replay shows
            // that nothing between them reaches the picked point.
            let compared = healed.get().is_some();
            ctx.topological_replay_required |= compared;
            points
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

#[cfg(test)]
mod stored_tests;

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    /// A round wall of radius 5 and height 8 between two circles, whose surface the source
    /// calls `surface`.
    fn wall(surface: &str) -> Value {
        let rims: Vec<Value> = [0.0, 8.0]
            .into_iter()
            .map(|z| {
                json!({"edge": format!("rim{z}"), "faces": ["wall"],
                    "start": {"x": 5.0, "y": 0.0, "z": z}, "end": {"x": 5.0, "y": 0.0, "z": z},
                    "interior": {"x": -5.0, "y": 0.0, "z": z},
                    "tangent": {"x": 0.0, "y": -1.0, "z": 0.0}})
            })
            .collect();
        json!({"feature_input_topologies": [{"id": "input", "input_of": "delete",
            "faces": ["wall"], "edge_geometry": rims,
            "face_geometry": [{"face": "wall", "surface": {"kind": surface}}]}]})
    }

    fn deleted(model: &Value) -> Result<Value, String> {
        let feature = json!({"id": "delete"});
        let definition = json!({"heal": true, "faces": {"kind": "historical",
            "value": {"state": "input", "faces": ["wall"]}}});
        map(&feature, &definition, &mut Context::testing(model))
    }

    #[test]
    fn a_whole_cylinder_without_a_seam_is_deleted_by_a_point_on_it() {
        let row = deleted(&wall("cylinder")).unwrap();
        let points = row["faces"].as_array().unwrap();
        assert_eq!(points.len(), 1);
        let p: Vec<f64> = points[0]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        assert!((p[0].hypot(p[1]) - 5.0).abs() < 1e-9, "{p:?}");
        assert!((p[2] - 4.0).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn a_band_of_a_cone_is_picked_only_when_the_shapes_show_the_gap_closed() {
        let model = wall("cone");
        let reason = deleted(&model).unwrap_err();
        assert!(
            reason.contains("don't show its neighbors closing the gap"),
            "{reason}"
        );
    }

    #[test]
    fn two_circles_around_another_surface_are_not_taken_for_a_cylinder() {
        for surface in ["sphere", "torus", "nurbs"] {
            assert!(deleted(&wall(surface))
                .unwrap_err()
                .contains("other than a plane or a cylinder"));
        }
    }
}
