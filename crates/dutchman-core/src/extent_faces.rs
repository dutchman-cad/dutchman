//! Bind legacy extent picks to the feature's evaluated input, never final geometry.
use std::collections::BTreeMap;

use serde_json::Value;

use crate::input_edges::stored_state::Forest;

/// Resolve one named extent pick through the latest stored evaluation before the feature.
/// `None` leaves the legacy final-face path and its existing refusal unchanged.
pub fn surface(
    design: &Value,
    features: &[Value],
    feature: &Value,
    selection: &Value,
) -> Result<Option<Value>, String> {
    if !matches!(
        selection.get("kind").and_then(Value::as_str),
        Some("native" | "faces" | "resolved")
    ) {
        return Ok(None);
    }
    let Some(feature_id) = feature.get("id").and_then(Value::as_str) else {
        return Ok(None);
    };
    let Some(rows) = design.get("features").and_then(Value::as_array) else {
        return Ok(None);
    };
    if rows.len() > 10_000 || features.len() > 10_000 {
        return Err("its extent face lookup exceeds the feature limit".into());
    }
    let mut matching = rows
        .iter()
        .filter(|row| row.get("id").and_then(Value::as_str) == Some(feature_id));
    let Some(record) = matching.next() else {
        return Ok(None);
    };
    if matching.next().is_some() {
        return Err("its extent feature identity is ambiguous".into());
    }
    let mut picks = Vec::new();
    let mut budget = 100_000;
    collect(
        record.get("definition").unwrap_or(&Value::Null),
        selection,
        0,
        &mut budget,
        &mut picks,
    )?;
    let Some(id) = picks.first().copied() else {
        return Ok(None);
    };
    if picks.iter().any(|other| *other != id) {
        return Err("its extent face pick is ambiguous".into());
    }
    let Some(scopes) = design.get("scopes").and_then(Value::as_array) else {
        return Ok(None);
    };
    let [scope] = scopes.as_slice() else {
        return Ok(None);
    };
    let Some(scope_id) = scope.get("definition").and_then(Value::as_str) else {
        return Ok(None);
    };
    let configuration = scope.get("active_configuration").and_then(Value::as_str);
    let Some(evaluations) = design.get("evaluations").and_then(Value::as_array) else {
        return Ok(None);
    };
    let mut positions = BTreeMap::new();
    for row in features {
        if let (Some(id), Some(ordinal)) = (
            row.get("id").and_then(Value::as_str),
            row.get("ordinal").and_then(Value::as_u64),
        ) {
            if positions.insert(id, ordinal).is_some() {
                return Err("its extent timeline identity is ambiguous".into());
            }
        }
    }
    let Some(ordinal) = feature.get("ordinal").and_then(Value::as_u64) else {
        return Ok(None);
    };
    let current = (ordinal, false);
    let mut forest = Forest::new(evaluations)?;
    let mut ordered = BTreeMap::new();
    for evaluation in evaluations {
        if evaluation.get("scope").and_then(Value::as_str) != Some(scope_id)
            || evaluation.get("configuration").and_then(Value::as_str) != configuration
        {
            continue;
        }
        if evaluation.pointer("/of/kind").and_then(Value::as_str) != Some("state")
            || evaluation
                .pointer("/of/value/value/kind")
                .and_then(Value::as_str)
                != Some("feature")
        {
            continue;
        }
        let Some(position) = evaluation
            .pointer("/of/value/value/value")
            .and_then(Value::as_str)
            .and_then(|id| positions.get(id))
        else {
            continue;
        };
        let after = match evaluation.pointer("/of/value/kind").and_then(Value::as_str) {
            Some("before") => false,
            Some("after") => true,
            _ => continue,
        };
        if ordered.insert((*position, after), evaluation).is_some() {
            return Err("its extent input evaluation is ambiguous".into());
        }
    }
    if let Some((_, evaluation)) = ordered.range(..=current).next_back() {
        let state = forest.resolve(
            evaluation
                .get("id")
                .and_then(Value::as_str)
                .ok_or("its input evaluation has no identity")?,
            scope_id,
            configuration,
        )?;
        if let Some(face) = state.records.get("faces").and_then(|faces| faces.get(id)) {
            let surface = face
                .get("surface")
                .and_then(Value::as_str)
                .and_then(|id| state.records.get("surfaces").and_then(|rows| rows.get(id)))
                .and_then(|row| row.pointer("/geometry/value"))
                .ok_or("its evaluated extent face surface is missing")?;
            return Ok(Some(surface.clone()));
        }
    }
    // Do not resurrect a face removed by the latest input snapshot, or describe
    // it as first appearing later merely because a later operation restores it.
    for (_, evaluation) in ordered.range(..=current).rev().skip(1) {
        let state = forest.resolve(
            evaluation
                .get("id")
                .and_then(Value::as_str)
                .ok_or("its evaluation has no identity")?,
            scope_id,
            configuration,
        )?;
        if state
            .records
            .get("faces")
            .is_some_and(|faces| faces.contains_key(id))
        {
            return Err("its selected face is absent from the latest input evaluation".into());
        }
    }
    for (_, evaluation) in ordered.range((
        std::ops::Bound::Excluded(current),
        std::ops::Bound::Unbounded,
    )) {
        let state = forest.resolve(
            evaluation
                .get("id")
                .and_then(Value::as_str)
                .ok_or("its evaluation has no identity")?,
            scope_id,
            configuration,
        )?;
        if state
            .records
            .get("faces")
            .is_some_and(|faces| faces.contains_key(id))
        {
            return Err("the face first appears after this feature".into());
        }
    }
    Ok(None)
}

// Match the exact native reference (or resolved identity) of this operand. Never take
// an arbitrary face pick from the same operation: its start and end may differ.
fn collect<'a>(
    row: &'a Value,
    selection: &Value,
    depth: usize,
    budget: &mut usize,
    out: &mut Vec<&'a str>,
) -> Result<(), String> {
    *budget = budget
        .checked_sub(1)
        .ok_or("its extent pick lookup exceeds the work limit")?;
    if depth > 32 {
        return Err("its extent pick nesting exceeds the depth limit".into());
    }
    if row.pointer("/at/kind").and_then(Value::as_str) == Some("input")
        && row.pointer("/picks/kind").and_then(Value::as_str) == Some("named")
    {
        if let Some(picks) = row.pointer("/picks/value").and_then(Value::as_array) {
            if let [pick] = picks.as_slice() {
                let native = selection.get("kind").and_then(Value::as_str) == Some("native")
                    && pick.pointer("/target/kind").and_then(Value::as_str) == Some("native")
                    && selection.get("value").is_some_and(|value| !value.is_null())
                    && selection.get("value") == pick.pointer("/target/value");
                if let Some(resolved) = pick.get("resolved").and_then(Value::as_array) {
                    if let [face] = resolved.as_slice() {
                        let id = face.get("value").and_then(Value::as_str);
                        let ids = selection
                            .pointer("/value/faces")
                            .or_else(|| selection.get("value"))
                            .and_then(Value::as_array);
                        let same = ids
                            .is_some_and(|ids| ids.len() == 1 && ids.first() == face.get("value"));
                        if face.get("kind").and_then(Value::as_str) == Some("face")
                            && (native || same)
                        {
                            if let Some(id) = id {
                                out.push(id);
                            }
                        }
                    }
                }
            }
        }
        return Ok(());
    }
    match row {
        Value::Object(fields) => {
            for child in fields.values() {
                collect(child, selection, depth + 1, budget, out)?;
            }
        }
        Value::Array(items) => {
            for child in items {
                collect(child, selection, depth + 1, budget, out)?;
            }
        }
        _ => (),
    }
    Ok(())
}
