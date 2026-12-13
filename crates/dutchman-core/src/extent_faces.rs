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
    if features.len() > 10_000 {
        return Err("its extent face lookup exceeds the feature limit".into());
    }
    let Some(feature_id) = feature.get("id").and_then(Value::as_str) else {
        return Ok(None);
    };
    let Some(id) = selected_id(design, features, feature_id, selection)? else {
        return Ok(None);
    };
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

// A legacy native reference can retain the authoritative decoded pick as its
// value. Unwrap only structured selections; never parse native reference text.
fn embedded_pick(selection: &Value) -> Result<Option<&Value>, String> {
    let mut row = selection;
    for _ in 0..32 {
        if row.get("resolved").is_some() {
            return Ok(Some(row));
        }
        if let Some(picks) = row.pointer("/picks/value").and_then(Value::as_array) {
            if row.pointer("/picks/kind").and_then(Value::as_str) != Some("named") {
                return Ok(None);
            }
            return match picks.as_slice() {
                [pick] => Ok(Some(pick)),
                _ => {
                    Err("an extent selection without exactly one pick is not supported yet".into())
                }
            };
        }
        match row.get("value").filter(|value| value.is_object()) {
            Some(value) => row = value,
            None => return Ok(None),
        }
    }
    Err("its extent pick nesting exceeds the depth limit".into())
}

fn selected_id<'a>(
    design: &'a Value,
    features: &[Value],
    feature_id: &str,
    selection: &'a Value,
) -> Result<Option<&'a str>, String> {
    if let Some(pick) = embedded_pick(selection)? {
        let resolved = pick
            .get("resolved")
            .and_then(Value::as_array)
            .ok_or("its wrapped extent pick has no resolved entities")?;
        let [face] = resolved.as_slice() else {
            return Err(
                "an extent selection without exactly one resolved face is not supported yet".into(),
            );
        };
        if face.get("kind").and_then(Value::as_str) != Some("face") {
            return Err("its resolved extent entity is not a face".into());
        }
        return face
            .get("value")
            .and_then(Value::as_str)
            .map(Some)
            .ok_or_else(|| "its resolved extent face has no identity".into());
    }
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
    collect(
        record.get("definition").unwrap_or(&Value::Null),
        selection,
        0,
        &mut 100_000,
        &mut picks,
    )?;
    let Some(id) = picks.first().copied() else {
        return Ok(None);
    };
    if picks.iter().any(|other| *other != id) {
        return Err("its extent face pick is ambiguous".into());
    }
    Ok(Some(id))
}

/// Counts-only diagnostics for the actual extent binder call. Never returns source IDs,
/// names, native reference contents, witness coordinates, or error text.
pub fn diagnostics(
    design: &Value,
    features: &[Value],
    feature: &Value,
    selection: &Value,
) -> Value {
    use serde_json::json;
    let kind = |value: Option<&str>| match value {
        Some("native") => "native",
        Some("resolved") => "resolved",
        Some("faces") => "faces",
        Some("face") => "face",
        Some("edge") => "edge",
        Some("body") => "body",
        Some("witness") => "witness",
        None => "absent",
        _ => "other",
    };
    let pick = embedded_pick(selection).ok().flatten().or_else(|| {
        let id = feature.get("id")?;
        let rows = design.get("features")?.as_array()?;
        if rows.len() > 10_000 {
            return None;
        }
        let record = rows.iter().find(|row| row.get("id") == Some(id))?;
        let mut stack = vec![(record, 0usize)];
        let mut remaining = 100_000usize;
        while let Some((row, depth)) = stack.pop() {
            remaining = remaining.checked_sub(1)?;
            if depth > 32 {
                return None;
            }
            if row.pointer("/at/kind").and_then(Value::as_str) == Some("input") {
                let mut ids = Vec::new();
                collect(row, selection, 0, &mut remaining, &mut ids).ok()?;
                if !ids.is_empty() {
                    return row.pointer("/picks/value")?.as_array()?.first();
                }
                continue;
            }
            match row {
                Value::Object(fields) => stack.extend(fields.values().map(|row| (row, depth + 1))),
                Value::Array(items) => stack.extend(items.iter().map(|row| (row, depth + 1))),
                _ => (),
            }
            if stack.len() > 100_000 {
                return None;
            }
        }
        None
    });
    let mut candidates = Vec::new();
    let mut candidate_faces = Vec::new();
    if let Some(record) = design
        .get("features")
        .and_then(Value::as_array)
        .filter(|rows| rows.len() <= 10_000)
        .and_then(|rows| rows.iter().find(|row| row.get("id") == feature.get("id")))
    {
        let mut stack = vec![(record, 0usize)];
        let mut work = 100_000usize;
        while let Some((row, depth)) = stack.pop() {
            let Some(remaining) = work.checked_sub(1) else {
                break;
            };
            work = remaining;
            if depth > 32 || candidates.len() >= 256 {
                break;
            }
            if let Some(picks) = row.pointer("/picks/value").and_then(Value::as_array) {
                for candidate in picks.iter().take(256) {
                    let entities = candidate.get("resolved").and_then(Value::as_array);
                    candidate_faces.push(
                        entities
                            .filter(|rows| rows.len() == 1)
                            .and_then(|rows| rows.first())
                            .filter(|row| row.get("kind").and_then(Value::as_str) == Some("face"))
                            .and_then(|row| row.get("value"))
                            .and_then(Value::as_str),
                    );
                    candidates.push(json!({
                        "target_kind":kind(candidate.pointer("/target/kind").and_then(Value::as_str)),
                        "resolved_count":entities.map_or(0, Vec::len),
                        "resolved_entity_kind":kind(entities.and_then(|rows| rows.first()).and_then(|row| row.get("kind")).and_then(Value::as_str)),
                        "witness_exists":candidate.get("witness").is_some_and(|value| !value.is_null()),
                        "native_target_matches":selection.get("value").is_some() && selection.get("value") == candidate.pointer("/target/value")
                    }));
                }
                continue;
            }
            match row {
                Value::Object(fields) => stack.extend(fields.values().map(|row| (row, depth + 1))),
                Value::Array(items) => stack.extend(items.iter().map(|row| (row, depth + 1))),
                _ => (),
            }
            if stack.len() > 100_000 {
                break;
            }
        }
    }
    let resolved = pick
        .and_then(|pick| pick.get("resolved"))
        .and_then(Value::as_array);
    let feature_id = feature.get("id").and_then(Value::as_str);
    let ordinal = feature.get("ordinal").and_then(Value::as_u64);
    let selected =
        feature_id.and_then(|id| selected_id(design, features, id, selection).ok().flatten());
    let mut output = json!({
        "selection_kind":kind(selection.get("kind").and_then(Value::as_str)),
        "design_pick_counts":candidates,
        "wrapped_pick":embedded_pick(selection).ok().flatten().is_some(),
        "design_feature_match_count":design.get("features").and_then(Value::as_array).map_or(0, |rows| rows.iter().filter(|row| row.get("id") == feature.get("id")).count()),
        "scope_count":design.get("scopes").and_then(Value::as_array).map_or(0, Vec::len),
        "resolved_count":resolved.map_or(0, Vec::len),
        "resolved_entity_kind":kind(resolved.and_then(|rows| rows.first()).and_then(|row| row.get("kind")).and_then(Value::as_str)),
        "witness_exists":pick.is_some_and(|pick| pick.get("witness").is_some_and(|value| !value.is_null())),
        "resolved_face_bound":selected.is_some(),
        "feature_ordinal":ordinal,
        "latest_evaluation_ordinal":null,
        "face_in_latest_evaluation":null,
        "evaluations":[],
        "evaluation_probe":"unavailable"
    });
    let Some(evaluations) = design.get("evaluations").and_then(Value::as_array) else {
        return output;
    };
    let Some(scopes) = design.get("scopes").and_then(Value::as_array) else {
        return output;
    };
    let [scope] = scopes.as_slice() else {
        return output;
    };
    let Some(scope_id) = scope.get("definition").and_then(Value::as_str) else {
        return output;
    };
    if features.len() > 10_000 {
        return output;
    }
    let positions: BTreeMap<_, _> = features
        .iter()
        .filter_map(|row| Some((row.get("id")?.as_str()?, row.get("ordinal")?.as_u64()?)))
        .collect();
    let Ok(mut forest) = Forest::new(evaluations) else {
        return output;
    };
    let configuration = scope.get("active_configuration").and_then(Value::as_str);
    let mut latest = None;
    let mut rows = Vec::new();
    let mut complete = true;
    for evaluation in evaluations {
        if evaluation.get("scope").and_then(Value::as_str) != Some(scope_id)
            || evaluation.get("configuration").and_then(Value::as_str) != configuration
        {
            continue;
        }
        let position = evaluation
            .pointer("/of/value/value/value")
            .and_then(Value::as_str)
            .and_then(|id| positions.get(id))
            .copied();
        let after = match evaluation.pointer("/of/value/kind").and_then(Value::as_str) {
            Some("before") => false,
            Some("after") => true,
            _ => continue,
        };
        let Some(position) = position else { continue };
        let Some(id) = evaluation.get("id").and_then(Value::as_str) else {
            continue;
        };
        let state = forest.resolve(id, scope_id, configuration);
        let present = state.as_ref().ok().is_some_and(|state| {
            selected.is_some_and(|id| {
                state
                    .records
                    .get("faces")
                    .is_some_and(|faces| faces.contains_key(id))
            })
        });
        let before = ordinal.is_some_and(|ordinal| (position, after) <= (ordinal, false));
        if before && latest.is_none_or(|(key, _)| (position, after) > key) {
            latest = Some(((position, after), present));
        }
        rows.push(json!({"ordinal":position,"position":if after {"after"} else {"before"},
            "relative":if before {"input_or_earlier"} else {"later"},
            "face_present":if selected.is_some() && state.is_ok() {Some(present)} else {None},
            "design_candidate_faces_present":candidate_faces.iter().map(|id| state.as_ref().ok().and_then(|state| id.map(|id| state.records.get("faces").is_some_and(|faces| faces.contains_key(id))))).collect::<Vec<_>>(),
            "composition":if state.is_ok() {"ok"} else {"error"}}));
        if state.is_err() {
            complete = false;
            break;
        }
    }
    if let Some(((ordinal, _), present)) = latest {
        output["latest_evaluation_ordinal"] = json!(ordinal);
        output["face_in_latest_evaluation"] = json!(selected.map(|_| present));
    }
    output["evaluations"] = json!(rows);
    output["evaluation_probe"] = json!(if complete { "complete" } else { "partial" });
    output
}
