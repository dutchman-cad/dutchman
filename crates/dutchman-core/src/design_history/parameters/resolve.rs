//! Numbers that Dutchman works out itself. The decoded document is never edited.
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{cache_value, evaluate, kind_value, Value as Evaluated};
use cadmpeg_ir::design::expr::{Expression, Neutral};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::units::ValueKind;
use serde_json::Value;

use super::{kind, payload, text, MAX_RECORDS, MAX_TEXT};

/// A parameter whose number the source does not store, worked out from its expression.
pub(super) struct Evaluation {
    pub(super) name: String,
    pub(super) value: f64,
    /// The declared kind, which the expression is proven to give.
    pub(super) kind: ValueKind,
}

/// The evaluated numbers by parameter id.
pub(super) fn resolve_expressions(design: &Value) -> BTreeMap<String, Evaluation> {
    let Some(rows) = design.get("parameters").and_then(Value::as_array) else {
        return BTreeMap::new();
    };
    if rows.len() > MAX_RECORDS {
        return BTreeMap::new();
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
    let mut evaluated = BTreeMap::new();
    for (id, row) in &index {
        if stated(row).is_some()
            || resolve(id, &index, &ranks, &mut caches, &mut BTreeSet::new()).is_none()
        {
            continue;
        }
        let value = caches
            .get(id)
            .and_then(Option::as_ref)
            .and_then(|value| serde_json::to_value(value).ok())
            .and_then(|value| payload(&value).as_f64())
            .filter(|value| value.is_finite());
        if let Some(value) = value {
            let Some(kind) = row
                .get("kind")
                .and_then(|kind| serde_json::from_value(kind.clone()).ok())
            else {
                continue;
            };
            let name = text(row, "name").unwrap_or(id).to_owned();
            evaluated.insert(id.clone(), Evaluation { name, value, kind });
        }
    }
    evaluated
}

/// The number an expression that names nothing gives for the parameter `row`, and the kind the row
/// declares.
pub(super) fn constant(row: &Value, wire: &Value) -> Option<(f64, ValueKind)> {
    let declared: ValueKind = serde_json::from_value(row.get("kind")?.clone()).ok()?;
    if kind(wire) != Some("neutral") {
        return None;
    }
    let neutral = payload(wire);
    if text(neutral, "text")?.len() > MAX_TEXT
        || !neutral.get("measures")?.as_array()?.is_empty()
        || !neutral.get("refs")?.as_array()?.is_empty()
    {
        return None;
    }
    let Expression::Neutral(Neutral(node)) = serde_json::from_value(wire.clone()).ok()? else {
        return None;
    };
    let value = evaluate(&node, &mut |_: &ParameterRef| None).ok()?;
    let value = serde_json::to_value(kind_value(&declared, value).ok()?).ok()?;
    let number = payload(&value).as_f64().filter(|value| value.is_finite())?;
    Some((number, declared))
}

fn stated(row: &Value) -> Option<&Value> {
    super::stated_value(row).filter(|value| !value.is_null())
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
        if let Some(value) = stated(row) {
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
