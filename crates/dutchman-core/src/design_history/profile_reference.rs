//! Native names are provenance. Only explicit neutral resolutions select geometry.
use serde_json::{json, Value};

use super::json::kind;

pub(super) enum Resolved {
    Sketch(Value),
    Faces,
}

/// Restate resolved sketch identities as ordinary picks, so all existing carrier,
/// input ordering, region-boundary and ambiguity checks still apply. Opaque native
/// values are never parsed or matched to names, indices or final geometry.
pub(super) fn resolve(selection: &Value) -> Result<Option<Resolved>, String> {
    let Some(picks) = selection.pointer("/picks/value").and_then(Value::as_array) else {
        return Ok(None);
    };
    if !picks
        .iter()
        .any(|pick| pick.pointer("/target/kind").and_then(Value::as_str) == Some("native"))
    {
        return Ok(None);
    }
    // A pre-existing explicitly named sketch plus unresolved native sub-picks
    // already has a carrier; keep that writer proof path unchanged.
    if picks
        .first()
        .and_then(|pick| pick.pointer("/target/kind"))
        .and_then(Value::as_str)
        == Some("sketch")
        && picks.iter().all(|pick| pick.get("resolved").is_none())
    {
        return Ok(None);
    }
    let allowed = if selection.get("kind").and_then(Value::as_str) == Some("profile") {
        &["at", "picks", "kind"][..]
    } else {
        &["at", "picks"][..]
    };
    super::ops::refuse_stated(selection, allowed, &[])?;
    if selection.get("at") != Some(&json!({"kind":"input"}))
        || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
    {
        return Err(
            "native profile selections outside the input state are not supported yet".into(),
        );
    }
    if picks.is_empty() || picks.len() > 10_000 {
        return Err("native profile picks exceed the supported limit".into());
    }
    let mut projected = Vec::new();
    let mut faces = 0;
    for pick in picks {
        super::ops::refuse_stated(pick, &["target", "resolved", "witness", "native"], &[])?;
        let target = pick.get("target").ok_or("its profile pick has no target")?;
        if kind(target) != Some("native") {
            projected.push(pick.clone());
            continue;
        }
        let resolved = pick
            .get("resolved")
            .filter(|v| !v.is_null())
            .and_then(Value::as_array);
        if resolved.is_none_or(Vec::is_empty) {
            if pick
                .pointer("/witness/surface")
                .is_some_and(Value::is_object)
            {
                faces += 1;
                continue;
            }
            if target.pointer("/value/kind").and_then(Value::as_str) == Some("sketch")
                && target.pointer("/value/value").is_none_or(Value::is_null)
            {
                return Err("its profile names a sketch without saying which one; this is not supported yet".into());
            }
            return Err("a native profile pick has no resolved sketch region, boundary curves, or input face; reading this selection is not supported yet".into());
        }
        let resolved = resolved.ok_or("its native profile resolution is missing")?;
        if resolved.len() > 10_000 || projected.len().saturating_add(resolved.len()) > 10_000 {
            return Err("native profile resolutions exceed the supported limit".into());
        }
        if resolved.len() > 1
            && !resolved
                .iter()
                .all(|entity| kind(entity) == Some("sketch_entity"))
        {
            return Err("a native profile pick resolves to more than one region or entity kind; this ambiguous selection is not supported yet".into());
        }
        for entity in resolved {
            match kind(entity) {
                Some("sketch_region" | "sketch_entity" | "sketch") => {
                    if projected.iter().any(|pick: &Value| pick.get("target") == Some(entity)) {
                        return Err("a native profile repeats a resolved sketch identity; this is not supported yet".into());
                    }
                    projected.push(json!({"target":entity}));
                }
                Some("face") => faces += 1,
                Some("edge") => return Err("a native profile resolves to a model edge, without a sketch boundary identity; this is not supported yet".into()),
                Some("body") => return Err("a native profile resolves to a body rather than a sketch region or face; this is not supported yet".into()),
                Some("vertex") => return Err("a native profile resolves to a vertex rather than a region; this is not supported yet".into()),
                _ => return Err("a native profile resolves to an entity kind that is not supported yet".into()),
            }
        }
    }
    if faces > 0 {
        if !projected.is_empty() {
            return Err(
                "native profiles mixing faces and sketch regions are not supported yet".into(),
            );
        }
        return Ok(Some(Resolved::Faces));
    }
    // Keep region boundaries and their directions exactly as the design states them.
    let picks = json!({"kind":"named","value":projected});
    Ok(Some(Resolved::Sketch(
        json!({"at":{"kind":"input"},"picks":picks}),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundary_curve_resolutions_preserve_each_identity() {
        let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"native"},"resolved":[
                {"kind":"sketch_entity","value":"a"}, {"kind":"sketch_entity","value":"b"}]}]}});
        let result = resolve(&selection);
        assert!(matches!(result, Ok(Some(Resolved::Sketch(_)))));
        if let Ok(Some(Resolved::Sketch(value))) = result {
            assert_eq!(
                value.pointer("/picks/value/0/target/value"),
                Some(&json!("a"))
            );
            assert_eq!(
                value.pointer("/picks/value/1/target/value"),
                Some(&json!("b"))
            );
        }
    }
    #[test]
    fn faces_keep_the_input_face_proof_path_and_edges_get_a_specific_refusal() {
        let mut selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"native"},"resolved":[{"kind":"face","value":"f"}]}]}});
        assert!(matches!(resolve(&selection), Ok(Some(Resolved::Faces))));
        selection["picks"]["value"][0]["resolved"][0]["kind"] = json!("edge");
        assert!(resolve(&selection)
            .err()
            .is_some_and(|reason| reason.contains("model edge")));
    }
}

#[cfg(test)]
mod missing_sketch_tests {
    use super::*;
    #[test]
    fn an_unnamed_sketch_gets_a_plain_refusal() {
        let selection = json!({"kind":"profile","at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"native","value":{"kind":"sketch"}}}]}});
        assert_eq!(
            resolve(&selection).err().as_deref(),
            Some("its profile names a sketch without saying which one; this is not supported yet")
        );
    }
}
