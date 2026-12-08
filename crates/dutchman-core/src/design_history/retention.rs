//! Experimental dependency closure for reproduction and scoped retention.
use std::collections::{BTreeMap, BTreeSet};
use serde_json::Value;
use crate::ir_read::{ReadView, Scope, ScopeRead};

const MAX_RECORDS: usize = 100_000;
const MAX_DEPTH: usize = 64;

/// Retained identities, including design-only records and their scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retained {
    pub ids: BTreeSet<String>,
}

/// Build a complete closure before publishing any retained identities.
pub fn read(
    view: &ReadView,
    definition: &str,
    seeds: &[String],
    legacy: impl FnOnce(Scope<'_>) -> Vec<Retained>,
) -> ScopeRead<Retained, String> {
    view.read_design_first(definition, legacy, |scope, record| {
        if record.get("active_configuration").is_some()
            || record.get("active_arrangements").and_then(Value::as_array).is_some_and(|v| !v.is_empty())
        {
            return Err("configured retention is not supported yet".into());
        }
        let mut rows = BTreeMap::new();
        for arena in ["scopes", "containers", "features", "sketches", "sketch_entities",
            "sketch_constraints", "spatial_sketches", "spatial_sketch_entities",
            "spatial_sketch_constraints", "parameters", "spreadsheets", "evaluations"] {
            for row in scope.design.rows(arena) {
                if rows.len() >= MAX_RECORDS {
                    return Err("retention record limit reached".into());
                }
                // Containers use a tagged payload; scopes are keyed by definition.
                let value = row.get("value").filter(|v| v.is_object()).unwrap_or(row);
                let id = value.get("id").or_else(|| value.get("definition"))
                    .and_then(Value::as_str).ok_or("a retained record has no identity")?;
                if rows.insert(id, row).is_some() {
                    return Err("a retained identity is repeated".into());
                }
            }
        }
        let mut ids = BTreeSet::new();
        let mut queue = seeds.to_vec();
        queue.push(definition.to_owned());
        while let Some(id) = queue.pop() {
            if ids.contains(&id) { continue; }
            let row = rows.get(id.as_str()).ok_or("a retention seed is missing")?;
            ids.insert(id);
            let mut strings = Vec::new();
            references(row, 0, &mut strings)?;
            for reference in strings {
                if rows.contains_key(reference) && !ids.contains(reference) {
                    queue.push(reference.to_owned());
                }
            }
            if queue.len() > MAX_RECORDS { return Err("retention reference limit reached".into()); }
        }
        Ok(vec![Retained { ids }])
    })
}

pub(super) fn references<'a>(value: &'a Value, depth: usize, out: &mut Vec<&'a str>) -> Result<(), String> {
    let mut pending = vec![(value, depth)];
    let mut count = 0usize;
    while let Some((value, depth)) = pending.pop() {
        count = count.checked_add(1).ok_or("retention value limit reached")?;
        if depth > MAX_DEPTH || count > MAX_RECORDS || out.len() >= MAX_RECORDS {
            return Err("retention value limit reached".into());
        }
        match value {
            Value::String(s) => out.push(s),
            Value::Array(values) => {
                if values.len() > MAX_RECORDS.saturating_sub(pending.len()) {
                    return Err("retention value limit reached".into());
                }
                pending.extend(values.iter().map(|value| (value, depth + 1)));
            }
            Value::Object(values) => {
                if values.len() > MAX_RECORDS.saturating_sub(pending.len()) {
                    return Err("retention value limit reached".into());
                }
                pending.extend(values.values().map(|value| (value, depth + 1)));
            }
            _ => {}
        }
    }
    Ok(())
}
