//! Consumer-side caches: the decoded document itself is never edited.
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{cache_value, evaluate, kind_value, Value as Evaluated};
use cadmpeg_ir::design::expr::{Expression, Neutral};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::units::ValueKind;
use serde_json::Value;

use super::{kind, payload, text, MAX_RECORDS, MAX_TEXT};

pub(super) fn resolve_expressions(design: &mut Value) -> BTreeSet<String> {
    let Some(rows) = design.get("parameters").and_then(Value::as_array) else {
        return BTreeSet::new();
    };
    if rows.len() > MAX_RECORDS {
        return BTreeSet::new();
    }
    let order = super::super::timeline::order(design).ok();
    let ranks: BTreeMap<&str, usize> = order
        .as_ref()
        .map(|order| {
            order
                .members
                .iter()
                .enumerate()
                .map(|(at, id)| (id.as_str(), at))
                .collect()
        })
        .unwrap_or_default();
    let mut index = BTreeMap::new();
    let mut duplicates = BTreeSet::new();
    for row in rows {
        if let Some(id) = text(row, "id") {
            if index.insert(id.to_owned(), row).is_some() {
                duplicates.insert(id.to_owned());
            }
        }
    }
    for feature in super::super::json::rows(design, "features") {
        let unavailable = text(feature, "id").is_some_and(|id| {
            order.as_ref().is_some_and(|order| {
                order.rolled_back.contains(id) || order.refusals.contains_key(id)
            })
        });
        if unavailable
            || feature
                .pointer("/suppressed/value")
                .and_then(Value::as_bool)
                == Some(true)
        {
            if let Some(owner) = text(feature, "id") {
                for row in rows {
                    if row.pointer("/owner/value").and_then(Value::as_str) == Some(owner) {
                        if let Some(id) = text(row, "id") {
                            duplicates.insert(id.to_owned());
                        }
                    }
                }
            }
        }
    }
    for id in duplicates {
        index.remove(&id);
    }
    let mut caches = BTreeMap::new();
    let mut evaluated = BTreeSet::new();
    for (id, row) in &index {
        if row.get("value").is_none_or(Value::is_null)
            && resolve(id, &index, &ranks, &mut caches, &mut BTreeSet::new()).is_some()
        {
            evaluated.insert(id.clone());
        }
    }
    let names = evaluated
        .iter()
        .filter_map(|id| {
            let row = index.get(id)?;
            Some(text(row, "name").unwrap_or(id).to_owned())
        })
        .collect();
    if let Some(rows) = design.get_mut("parameters").and_then(Value::as_array_mut) {
        for row in rows {
            let Some(id) = text(row, "id") else { continue };
            if evaluated.contains(id) {
                if let Some(value) = caches
                    .get(id)
                    .and_then(Option::as_ref)
                    .and_then(|value| serde_json::to_value(value).ok())
                {
                    if let Some(row) = row.as_object_mut() {
                        row.insert("value".into(), value);
                    }
                }
            }
        }
    }
    names
}

fn resolve(
    id: &str,
    index: &BTreeMap<String, &Value>,
    ranks: &BTreeMap<&str, usize>,
    caches: &mut BTreeMap<String, Option<ParameterValue>>,
    visiting: &mut BTreeSet<String>,
) -> Option<Evaluated> {
    let row = *index.get(id)?;
    let declared: ValueKind = serde_json::from_value(row.get("kind")?.clone()).ok()?;
    if let Some(cached) = caches.get(id) {
        return cache_value(&declared, cached.as_ref()?);
    }
    // Bound recursive work independently of expression-parser limits.
    if super::amount(row).is_err() {
        return None;
    }
    if visiting.len() >= 128 || !visiting.insert(id.to_owned()) {
        return None;
    }
    let result = (|| {
        if let Some(value) = row.get("value").filter(|value| !value.is_null()) {
            let cache = serde_json::from_value(value.clone()).ok()?;
            cache_value(&declared, &cache)?;
            return Some(cache);
        }
        let definition = row.get("definition")?;
        if kind(definition) != Some("expression") {
            return None;
        }
        let wire = payload(definition);
        if kind(wire) != Some("neutral") {
            return None;
        }
        let neutral = payload(wire);
        if text(neutral, "text")?.len() > MAX_TEXT
            || !neutral.get("measures")?.as_array()?.is_empty()
            || neutral.get("refs")?.as_array()?.len() > MAX_RECORDS
        {
            return None;
        }
        let Expression::Neutral(Neutral(node)) = serde_json::from_value(wire.clone()).ok()? else {
            return None;
        };
        let mut value_of = |reference: &ParameterRef| {
            if reference.through.is_some() {
                return None;
            }
            let RefTarget::Parameter(target) = &reference.target else {
                return None;
            };
            let target_row = *index.get(target.as_str())?;
            if row.get("scope") != target_row.get("scope") {
                return None;
            }
            let owner = row.pointer("/owner/value").and_then(Value::as_str);
            let target_owner = target_row.pointer("/owner/value").and_then(Value::as_str);
            if owner == target_owner {
                if let (Some(position), Some(target_position)) = (
                    row.get("position").and_then(Value::as_u64),
                    target_row.get("position").and_then(Value::as_u64),
                ) {
                    if target_position >= position {
                        return None;
                    }
                }
            }
            if let Some(target_owner) = target_owner {
                let target_rank = ranks.get(target_owner)?;
                let owner_rank = ranks.get(owner?)?;
                if target_rank > owner_rank {
                    return None;
                }
            }
            resolve(target.as_str(), index, ranks, caches, visiting)
        };
        for reference in neutral.get("refs")?.as_array()? {
            let reference: ParameterRef = serde_json::from_value(reference.clone()).ok()?;
            value_of(&reference)?;
        }
        let value = evaluate(&node, &mut value_of).ok()?;
        kind_value(&declared, value).ok()
    })();
    visiting.remove(id);
    caches.insert(id.to_owned(), result.clone());
    cache_value(&declared, result.as_ref()?)
}
