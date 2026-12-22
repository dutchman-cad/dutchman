//! Native names are provenance. Only explicit neutral resolutions select geometry.
use serde_json::{json, Value};

use super::json::kind;

pub(super) enum Resolved {
    Sketch(Value),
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
    super::ops::refuse_stated(selection, &["at", "picks"], &[])?;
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
            return Err("a native profile pick has no resolved sketch region, boundary curves, or input face; reading this selection is not supported yet".into());
        }
        if pick.get("witness").is_some_and(|v| !v.is_null()) {
            return Err(
                "witnessed native sketch resolutions are not supported yet on this path".into(),
            );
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
                Some("face") => return Err("native face profiles are not supported yet on this path".into()),
                Some("edge") => return Err("a native profile resolves to a model edge, without a sketch boundary identity; this is not supported yet".into()),
                Some("body") => return Err("a native profile resolves to a body rather than a sketch region or face; this is not supported yet".into()),
                Some("vertex") => return Err("a native profile resolves to a vertex rather than a region; this is not supported yet".into()),
                _ => return Err("a native profile resolves to an entity kind that is not supported yet".into()),
            }
        }
    }
    // The region projection reads only the region picks, so a whole sketch beside one
    // would be dropped.
    if projected.len() > 1
        && projected
            .iter()
            .any(|pick| pick.get("target").and_then(kind) == Some("sketch"))
    {
        return Err(
            "a whole sketch picked together with other profile picks is not supported yet".into(),
        );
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
    fn a_whole_sketch_beside_a_region_is_not_narrowed_to_the_region() {
        let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
            {"target":{"kind":"native"},"resolved":[{"kind":"sketch","value":"s"}]},
            {"target":{"kind":"native"},"resolved":[{"kind":"sketch_region",
                "value":{"sketch":"s","region":{"outer":[{"entity":"a"}],"holes":[]}}}]}]}});
        assert!(resolve(&selection)
            .err()
            .is_some_and(|reason| reason.contains("whole sketch")));
    }
    #[test]
    fn faces_and_edges_each_get_a_specific_refusal() {
        let mut selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"native"},"resolved":[{"kind":"face","value":"f"}]}]}});
        assert!(resolve(&selection)
            .err()
            .is_some_and(|reason| reason.contains("native face profiles")));
        selection["picks"]["value"][0]["resolved"][0]["kind"] = json!("edge");
        assert!(resolve(&selection)
            .err()
            .is_some_and(|reason| reason.contains("model edge")));
    }
}

#[cfg(test)]
mod witness_tests {
    use super::*;
    #[test]
    fn a_resolution_never_discards_a_witness() {
        let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"native"},"resolved":[{"kind":"sketch","value":"s"}],
            "witness":{"point":{"x":0.0,"y":0.0,"z":0.0}}}]}});
        assert!(resolve(&selection).is_err());
    }
}
