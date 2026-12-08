//! Internal visibility snapshot; never called by conversion.
use std::collections::BTreeSet;
use serde_json::Value;
use crate::ir_read::{ReadView, Scope, ScopeRead};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hidden {
    pub bodies: BTreeSet<String>,
    pub suppressed_features: BTreeSet<String>,
    /// Preserve the occurrence authoring state, including unstated values.
    pub occurrences: Value,
}

pub fn read(view: &ReadView, definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<Hidden>) -> ScopeRead<Hidden, String> {
    view.read_design_first(definition, legacy, |scope, record| {
        let mut strings = Vec::new();
        super::retention::references(record, 0, &mut strings)?;
        if record.get("active_configuration").is_some()
            || record.get("active_arrangements").and_then(Value::as_array).is_some_and(|v| !v.is_empty()) {
            return Err("configured visibility is not supported yet".into());
        }
        let occurrences = record.get("occurrences").filter(|v| v.is_object())
            .ok_or("scope occurrence state is not stated")?.clone();
        if occurrences.as_object().is_some_and(|v| !v.is_empty()) {
            return Err("occurrence visibility overrides are not supported yet".into());
        }
        // Current body visibility remains a geometry fact, not a feature output guess.
        let mut bodies = BTreeSet::new();
        let owned = scope.model.find("product_definitions", definition)
            .and_then(|row| row.get("bodies")).and_then(Value::as_array)
            .ok_or("scope body membership is not stated")?;
        if owned.len() > 100_000 { return Err("visibility membership limit reached".into()); }
        let geometry = scope.geometry.rows("bodies");
        if geometry.len() > 100_000 { return Err("visibility body limit reached".into()); }
        let mut seen = BTreeSet::new();
        for body in geometry {
            let id = body.get("id").and_then(Value::as_str).ok_or("a body has no identity")?;
            if !seen.insert(id) { return Err("a body identity is repeated".into()); }
            if owned.iter().any(|body| body.as_str() == Some(id))
                && body.get("visible").and_then(Value::as_bool) == Some(false) { bodies.insert(id.to_owned()); }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != crate::ir_read::Source::Design {
            return Err(format!("visibility timeline is incomplete: {:?}", timeline.fallback));
        }
        let members: BTreeSet<_> = timeline.rows.iter().flat_map(|r| r.members.iter()).collect();
        let mut suppressed_features = BTreeSet::new();
        for feature in scope.design.rows("features") {
            let id = feature.get("id").and_then(Value::as_str).ok_or("a feature has no identity")?;
            if !members.iter().any(|member| member.as_str() == id) { continue; }
            let suppressed = super::suppressed(feature)?
                .ok_or("feature suppression is not stated")?;
            if suppressed { suppressed_features.insert(id.to_owned()); }
        }
        Ok(vec![Hidden { bodies, suppressed_features, occurrences }])
    })
}
