//! Conservative geometric settlement of explicitly ambiguous source picks.
use super::json::{kind, payload, text, vector};
use serde_json::{json, Value};

pub(super) const NOTE: &str =
    "the edge was chosen from several candidates on one tangent chain, which give the same blend";
const REFUSAL: &str = "one of its edge picks did not resolve to a single edge in its input state: several candidate edges remained, which is not supported yet";

pub(super) fn contains(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.values().any(contains),
        Value::Array(rows) => rows.iter().any(contains),
        Value::String(s) => s == "multiple_candidates",
        _ => false,
    }
}

pub(super) fn settle(
    operation: &mut Value,
    feature: &str,
    states: &[Value],
    assumed: &mut bool,
) -> Result<bool, String> {
    if !contains(operation) {
        return Ok(false);
    }
    if states.len() > 10_000 {
        return Err(REFUSAL.into());
    }
    let original = operation.clone();
    let mut used = std::collections::HashSet::new();
    walk(operation, feature, states, assumed, &mut used)?;
    Ok(*operation != original)
}

fn walk(
    value: &mut Value,
    feature: &str,
    states: &[Value],
    assumed: &mut bool,
    used: &mut std::collections::HashSet<String>,
) -> Result<(), String> {
    if value.get("picks").is_some() && contains(value) {
        let mut matching = states.iter().filter(|s| {
            text(s, "input_of") == Some(feature)
                && match value.pointer("/at/kind").and_then(Value::as_str) {
                    Some("input") => s.get("selection_at").is_none(),
                    Some("pinned") => s.get("selection_at") == value.get("at"),
                    _ => false,
                }
        });
        let state = matching.next().ok_or(REFUSAL)?;
        if matching.next().is_some() {
            return Err(REFUSAL.into());
        }
        let path = if value.pointer("/picks/kind").and_then(Value::as_str) == Some("named") {
            "/picks/value"
        } else {
            "/picks/value/resolved"
        };
        let picks = value
            .pointer_mut(path)
            .and_then(Value::as_array_mut)
            .filter(|p| p.len() <= 256)
            .ok_or(REFUSAL)?;
        for pick in picks {
            if !contains(pick) {
                if pick.pointer("/resolution/kind").and_then(Value::as_str) != Some("alias") {
                    let members = state
                        .get("edges")
                        .and_then(Value::as_array)
                        .ok_or(REFUSAL)?;
                    let id = super::ops::resolve_blend_edge(pick, state, members)?;
                    if !used.insert(id.to_owned()) {
                        return Err(REFUSAL.into());
                    }
                }
                continue;
            }
            let resolution = pick.get("resolution").ok_or(REFUSAL)?;
            let details = resolution.get("value").unwrap_or(resolution);
            if text(details, "reason") != Some("multiple_candidates") {
                return Err(REFUSAL.into());
            }
            let candidates = details
                .get("candidates")
                .and_then(Value::as_array)
                .filter(|r| r.len() >= 2 && r.len() <= 256)
                .ok_or(REFUSAL)?;
            let ids: Option<Vec<&str>> = candidates
                .iter()
                .map(|r| {
                    (kind(r) == Some("edge"))
                        .then(|| payload(r).as_str())
                        .flatten()
                })
                .collect();
            let ids = ids.ok_or(REFUSAL)?;
            let members = state
                .get("edges")
                .and_then(Value::as_array)
                .filter(|r| r.len() <= 10_000)
                .ok_or(REFUSAL)?;
            if ids
                .iter()
                .any(|id| !members.iter().any(|m| m.as_str() == Some(id)))
            {
                return Err(REFUSAL.into());
            }
            let chain = one_chain(state, &ids);
            let chosen = if chain {
                *assumed = true;
                ids.first().copied().ok_or(REFUSAL)?
            } else {
                let after = state.get("blend_after").ok_or(REFUSAL)?;
                let edges = after
                    .get("edges")
                    .and_then(Value::as_array)
                    .ok_or(REFUSAL)?;
                let faces = after
                    .get("faces")
                    .and_then(Value::as_array)
                    .ok_or(REFUSAL)?;
                let old_faces = state
                    .get("faces")
                    .and_then(Value::as_array)
                    .ok_or(REFUSAL)?;
                let survivors: Vec<_> = ids
                    .iter()
                    .copied()
                    .filter(|id| {
                        !edges.iter().any(|e| e.as_str() == Some(id))
                            && sample(state, id)
                                .and_then(|s| s.get("faces"))
                                .and_then(Value::as_array)
                                .is_some_and(|beside| {
                                    beside
                                        .iter()
                                        .any(|f| faces.contains(f) && !old_faces.contains(f))
                                })
                    })
                    .collect();
                match survivors.as_slice() {
                    [id] => *id,
                    _ => return Err(REFUSAL.into()),
                }
            };
            if !used.insert(chosen.to_owned()) {
                return Err(REFUSAL.into());
            }
            let chosen = chosen.to_owned();
            let fields = pick.as_object_mut().ok_or(REFUSAL)?;
            fields.remove("resolution");
            fields.insert("resolved".into(), json!([{"kind":"edge","value":chosen}]));
        }
        return Ok(());
    }
    match value {
        Value::Object(fields) => {
            for child in fields.values_mut() {
                walk(child, feature, states, assumed, used)?;
            }
        }
        Value::Array(rows) => {
            for child in rows {
                walk(child, feature, states, assumed, used)?;
            }
        }
        _ => {}
    }
    Ok(())
}
fn sample<'a>(state: &'a Value, id: &str) -> Option<&'a Value> {
    let rows = state.get("edge_geometry")?.as_array()?;
    if rows.len() > 10_000 {
        return None;
    }
    let mut matches = rows.iter().filter(|r| text(r, "edge") == Some(id));
    let row = matches.next()?;
    matches.next().is_none().then_some(row)
}
fn sub([a, b, c]: [f64; 3], [x, y, z]: [f64; 3]) -> [f64; 3] {
    [a - x, b - y, c - z]
}
fn cross([a, b, c]: [f64; 3], [x, y, z]: [f64; 3]) -> [f64; 3] {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
fn tangent(row: &Value, end: &str) -> Option<[f64; 3]> {
    let a = vector(row.get("start")?)?;
    let b = vector(row.get("end")?)?;
    match text(row, "curve_kind")? {
        "line" => Some(sub(b, a)),
        "circle" => {
            let p = vector(row.get("interior")?)?;
            let u = sub(p, a);
            let v = sub(b, a);
            let n = cross(u, v);
            let denom = 2.0 * dot(n, n);
            if !denom.is_finite() || denom <= 0.0 {
                return None;
            }
            let x = cross(v, n);
            let y = cross(n, u);
            let offset = x
                .into_iter()
                .zip(y)
                .map(|(x, y)| (dot(u, u) * x + dot(v, v) * y) / denom)
                .collect::<Vec<_>>();
            let offset = [*offset.first()?, *offset.get(1)?, *offset.get(2)?];
            Some(cross(n, sub(sub(vector(row.get(end)?)?, a), offset)))
        }
        _ => None,
    }
}
fn connected(a: &Value, b: &Value) -> bool {
    for x in ["start", "end"] {
        for y in ["start", "end"] {
            if a.get("ends_vertices")
                .and_then(|r| r.get(x))
                .and_then(Value::as_str)
                .zip(
                    b.get("ends_vertices")
                        .and_then(|r| r.get(y))
                        .and_then(Value::as_str),
                )
                .is_some_and(|(a, b)| a == b)
            {
                if let Some((u, v)) = tangent(a, x).zip(tangent(b, y)) {
                    let length = (dot(u, u) * dot(v, v)).sqrt();
                    if length.is_finite()
                        && length > 0.0
                        && (1.0 - dot(u, v).abs() / length).abs() <= 1e-6
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}
fn one_chain(state: &Value, ids: &[&str]) -> bool {
    let Some(rows) = state
        .get("edge_geometry")
        .and_then(Value::as_array)
        .filter(|r| r.len() <= 10_000)
    else {
        return false;
    };
    let Some(first) = ids.first().and_then(|id| sample(state, id)) else {
        return false;
    };
    let mut reached = vec![first];
    let mut cursor = 0;
    while let Some(row) = reached.get(cursor).copied() {
        for next in rows {
            if !reached.contains(&next) && connected(row, next) {
                reached.push(next);
            }
        }
        cursor += 1;
    }
    ids.iter()
        .all(|id| reached.iter().any(|r| text(r, "edge") == Some(id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn selection() -> Value {
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"native"},"resolution":{"kind":"unresolved","value":{"reason":"multiple_candidates","candidates":[{"kind":"edge","value":"a"},{"kind":"edge","value":"b"}]}}}]}})
    }
    fn state() -> Value {
        let edge = |id: &str, x: f64, start: &str, end: &str| json!({"edge":id,"curve_kind":"line","start":[x,0.,0.],"end":[x+1.,0.,0.],"ends_vertices":{"start":start,"end":end},"faces":["new"]});
        json!({"input_of":"blend","edges":["a","b"],"faces":["old"],"edge_geometry":[edge("a",0.,"v0","v1"),edge("b",1.,"v1","v2")]})
    }
    #[test]
    fn candidate_tangent_chain_adds_assumption() {
        let mut pick = selection();
        let mut note = false;
        assert!(settle(&mut pick, "blend", &[state()], &mut note).unwrap());
        assert!(note);
        assert_eq!(pick["picks"]["value"][0]["resolved"][0]["value"], "a");
    }
    #[test]
    fn candidate_after_state_selects_one_or_refuses() {
        let mut input = state();
        input["edge_geometry"][1]["ends_vertices"]["start"] = json!("other");
        input["blend_after"] = json!({"edges":["b"],"faces":["old","new"]});
        let mut pick = selection();
        let mut note = false;
        settle(&mut pick, "blend", &[input.clone()], &mut note).unwrap();
        assert!(!note);
        assert_eq!(pick["picks"]["value"][0]["resolved"][0]["value"], "a");
        input["blend_after"]["edges"] = json!([]);
        assert!(
            settle(&mut selection(), "blend", &[input.clone()], &mut note)
                .unwrap_err()
                .contains("several candidate edges remained")
        );
        input["blend_after"]["edges"] = json!(["a", "b"]);
        assert!(settle(&mut selection(), "blend", &[input], &mut note).is_err());
    }
    #[test]
    fn blend_candidates_deleted_edges_with_only_input_faces_refuse() {
        let mut input = state();
        input["edge_geometry"][1]["ends_vertices"]["start"] = json!("other");
        // Input adjacency cannot name a face introduced by the blend.
        for edge in input["edge_geometry"].as_array_mut().unwrap() {
            edge["faces"] = json!(["old"]);
        }
        input["blend_after"] = json!({"edges":[],"faces":["new"]});
        let mut note = false;
        assert!(settle(&mut selection(), "blend", &[input], &mut note).is_err());
        assert!(!note);
    }
    #[test]
    fn single_resolution_is_unchanged() {
        let mut pick = selection();
        pick["picks"]["value"][0]
            .as_object_mut()
            .unwrap()
            .remove("resolution");
        pick["picks"]["value"][0]["resolved"] = json!([{"kind":"edge","value":"b"}]);
        let original = pick.clone();
        assert!(!settle(&mut pick, "blend", &[state()], &mut false).unwrap());
        assert_eq!(pick, original);
    }
}
