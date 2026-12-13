//! Explicit connected G1 edge rules over stored input vertex identities.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::Value;

use super::json::{kind, payload, vector};

// Match blend.rs::parallel and dutchman-solidcraft::tolerances::EDGE_DIRECTION:
// 1 - abs(dot(unit tangents)) <= 1e-6, accepting either orientation.
const ANGLE: f64 = 1e-6;
const LIMIT: usize = 10_000;

fn edge_id(pick: &Value) -> Result<&str, String> {
    if ["context", "domain"]
        .iter()
        .any(|k| pick.get(*k).is_some_and(|v| !v.is_null()))
    {
        return Err("its connected rule seed is not a whole edge".into());
    }
    let target = pick.get("target").unwrap_or(pick);
    if kind(target) == Some("edge") {
        return payload(target)
            .as_str()
            .ok_or_else(|| "its rule edge identity is missing".into());
    }
    let rows = pick.get("resolved").and_then(Value::as_array);
    match rows.map(Vec::as_slice) {
        Some([row]) if kind(row) == Some("edge") => payload(row)
            .as_str()
            .ok_or_else(|| "its rule edge identity is missing".into()),
        _ => Err("its connected rule seed has no unique resolved input edge identity".into()),
    }
}

fn tangent(sample: &Value, start: bool) -> Result<[f64; 3], String> {
    if sample.pointer("/carrier/curve").is_none() {
        return Err("its connected rule reaches an edge without a stored curve carrier".into());
    }
    let [x, y, z] = sample
        .get(if start {
            "start_tangent"
        } else {
            "end_tangent"
        })
        .and_then(vector)
        .ok_or("its connected rule edge has no stored endpoint tangent")?;
    let norm = (x * x + y * y + z * z).sqrt();
    if !norm.is_finite() || norm <= 0.0 {
        return Err("its connected rule endpoint tangent cannot be normalized".into());
    }
    Ok([x / norm, y / norm, z / norm])
}

fn parallel(a: [f64; 3], b: [f64; 3]) -> bool {
    (a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>().abs() - 1.0).abs() <= ANGLE
}

pub(super) fn evaluate(selection: &Value, state: &Value) -> Result<Vec<String>, String> {
    let rule = selection
        .pointer("/picks/value")
        .ok_or("its connected rule is missing")?;
    let terms = rule
        .get("terms")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty() && v.len() <= 256)
        .ok_or("its connected rule terms are missing or exceed the limit")?;
    for term in terms {
        if term.get("rule") != Some(&serde_json::json!({"kind":"explicit"}))
            || term.get("propagation")
                != Some(
                    &serde_json::json!({"kind":"connected","value":{"continuity":{"kind":"g1"}}}),
                )
            || term.as_object().is_none_or(|fields| {
                fields
                    .keys()
                    .any(|key| !matches!(key.as_str(), "rule" | "seeds" | "propagation"))
            })
        {
            return Err(format!(
                "its edge rule {} with propagation {} is not supported yet",
                term.get("rule").unwrap_or(&Value::Null),
                term.get("propagation").unwrap_or(&Value::Null)
            ));
        }
    }
    let members = state
        .get("edges")
        .and_then(Value::as_array)
        .filter(|v| v.len() <= LIMIT)
        .ok_or("its connected rule input state is missing or exceeds the limit")?;
    let samples = state
        .get("edge_geometry")
        .and_then(Value::as_array)
        .filter(|v| v.len() <= LIMIT)
        .ok_or("its connected rule input carriers are missing")?;
    let topology = state
        .get("edge_vertices")
        .and_then(Value::as_array)
        .filter(|v| v.len() == members.len() && v.len() <= LIMIT)
        .ok_or("its connected rule input vertex topology is missing")?;
    let mut geometry = BTreeMap::new();
    for sample in samples {
        let id = sample
            .get("edge")
            .and_then(Value::as_str)
            .ok_or("its input curve has no edge identity")?;
        if geometry.insert(id, sample).is_some() {
            return Err("its connected rule input edge has repeated carriers".into());
        }
    }
    let member_ids: BTreeSet<_> = members.iter().filter_map(Value::as_str).collect();
    if member_ids.len() != members.len() {
        return Err("its connected rule input edges are not unique identities".into());
    }
    let mut ends = BTreeMap::new();
    let mut adjacent: BTreeMap<&str, Vec<(&str, bool)>> = BTreeMap::new();
    for row in topology {
        let id = row
            .get("edge")
            .and_then(Value::as_str)
            .ok_or("its input edge identity is missing")?;
        if !member_ids.contains(id) {
            return Err("its connected rule edge is not a unique input member".into());
        }
        let a = row
            .get("start")
            .and_then(Value::as_str)
            .ok_or("its input start vertex is missing")?;
        let b = row
            .get("end")
            .and_then(Value::as_str)
            .ok_or("its input end vertex is missing")?;
        if ends.insert(id, [a, b]).is_some() {
            return Err("its connected rule repeats an input edge".into());
        }
        adjacent.entry(a).or_default().push((id, true));
        adjacent.entry(b).or_default().push((id, false));
    }
    let mut selected = BTreeSet::new();
    for term in terms {
        let seeds = term
            .get("seeds")
            .and_then(Value::as_array)
            .filter(|v| !v.is_empty() && v.len() <= 256)
            .ok_or("its connected rule seeds are missing or exceed the limit")?;
        let mut queue = VecDeque::new();
        let mut chain = BTreeSet::new();
        for seed in seeds {
            let id = edge_id(seed)?;
            if !ends.contains_key(id) {
                return Err("its rule seed is not in the stated input topology".into());
            }
            if chain.insert(id) {
                queue.push_back(id);
            }
        }
        while let Some(id) = queue.pop_front() {
            let sample = geometry
                .get(id)
                .ok_or("its connected rule reaches an edge without a stored curve carrier")?;
            let vertices = ends
                .get(id)
                .ok_or("its chain edge vertex topology is missing")?;
            for (side, vertex) in vertices.iter().enumerate() {
                let direction = tangent(sample, side == 0)?;
                for &(other, start) in adjacent.get(vertex).into_iter().flatten() {
                    if chain.contains(other) {
                        continue;
                    }
                    let candidate = geometry.get(other).ok_or(
                        "its connected rule junction has an edge without a stored curve carrier",
                    )?;
                    if parallel(direction, tangent(candidate, start)?) && chain.insert(other) {
                        if chain.len() > 256 {
                            return Err("its connected rule exceeds the blend edge limit".into());
                        }
                        queue.push_back(other);
                    }
                }
            }
        }
        selected.extend(chain);
        if selected.len() > 256 {
            return Err("its connected rule exceeds the blend edge limit".into());
        }
    }
    let excluded = rule
        .get("excluded")
        .and_then(Value::as_array)
        .filter(|v| v.len() <= 256)
        .ok_or("its connected rule exclusions are missing or exceed the limit")?;
    for pick in excluded {
        let id = edge_id(pick)?;
        if !ends.contains_key(id) {
            return Err("its excluded edge is not in the stated input topology".into());
        }
        selected.remove(id);
    }
    if selected.is_empty() || selected.len() > 256 {
        return Err("its connected rule result is empty or exceeds the blend limit".into());
    }
    Ok(selected.into_iter().map(str::to_owned).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn selection() -> Value {
        json!({"picks":{"kind":"rule","value":{"terms":[{
            "rule":{"kind":"explicit"},
            "seeds":[{"target":{"kind":"native"},"resolved":[{"kind":"edge","value":"e0"}]}],
            "propagation":{"kind":"connected","value":{"continuity":{"kind":"g1"}}}
        }],"excluded":[]}}})
    }

    fn loop_state(tangents: &[([f64; 3], [f64; 3])]) -> Value {
        let mut edges = Vec::new();
        let mut vertices = Vec::new();
        let mut geometry = Vec::new();
        for (i, (a, b)) in tangents.iter().enumerate() {
            let edge = format!("e{i}");
            edges.push(edge.clone());
            vertices.push(json!({"edge":edge,"start":format!("v{i}"),"end":format!("v{}",(i+1)%tangents.len())}));
            geometry.push(json!({"edge":edge,"start_tangent":a,"end_tangent":b,
                "carrier":{"curve":{"kind":if a == b {"line"} else {"circle"}}}}));
        }
        json!({"id":"input","edges":edges,"edge_vertices":vertices,"edge_geometry":geometry})
    }

    fn box_state() -> Value {
        let mut edges = Vec::new();
        let mut vertices = Vec::new();
        let mut geometry = Vec::new();
        for axis in 0..3 {
            let bit = 1 << axis;
            for vertex in 0..8 {
                if vertex & bit != 0 {
                    continue;
                }
                let id = format!("e{}", edges.len());
                let direction = match axis {
                    0 => [1., 0., 0.],
                    1 => [0., 1., 0.],
                    _ => [0., 0., 1.],
                };
                vertices.push(
                    json!({"edge":id,"start":format!("v{vertex}"),"end":format!("v{}",vertex|bit)}),
                );
                geometry.push(json!({"edge":id,"start_tangent":direction,"end_tangent":direction,"carrier":{"curve":{"kind":"line"}}}));
                edges.push(id);
            }
        }
        json!({"id":"input","edges":edges,"edge_vertices":vertices,"edge_geometry":geometry})
    }

    #[test]
    fn rounded_rectangle_expands_to_all_eight_edges_and_applies_exclusions() {
        let x = [1., 0., 0.];
        let y = [0., 1., 0.];
        let nx = [-1., 0., 0.];
        let ny = [0., -1., 0.];
        // Four lines joined by four quarter-circle corner carriers.
        let state = loop_state(&[
            (x, x),
            (x, y),
            (y, y),
            (y, nx),
            (nx, nx),
            (nx, ny),
            (ny, ny),
            (ny, x),
        ]);
        let mut rule = selection();
        assert_eq!(evaluate(&rule, &state).unwrap().len(), 8);
        rule["picks"]["value"]["excluded"] = json!([{"kind":"edge","value":"e2"}]);
        let edges = evaluate(&rule, &state).unwrap();
        assert_eq!(edges.len(), 7);
        assert!(!edges.iter().any(|id| id == "e2"));
        let mut missing = state.clone();
        missing["edge_geometry"][1]
            .as_object_mut()
            .unwrap()
            .remove("carrier");
        assert!(evaluate(&rule, &missing).unwrap_err().contains("carrier"));
        assert!(evaluate(&rule, &json!({})).is_err());
    }

    #[test]
    fn sharp_box_corners_stop_at_the_seed_edge() {
        let state = box_state();
        assert_eq!(state["edges"].as_array().unwrap().len(), 12);
        assert_eq!(evaluate(&selection(), &state).unwrap(), vec!["e0"]);
        let mut rule = selection();
        rule["picks"]["value"]["terms"][0]["rule"] =
            json!({"kind":"native","value":"synthetic:unknown"});
        assert!(evaluate(&rule, &state)
            .unwrap_err()
            .contains("synthetic:unknown"));
    }

    #[test]
    fn g1_uses_the_blend_direction_tolerance() {
        assert!(parallel([1., 0., 0.], [-1., 0., 0.]));
        let small = ANGLE.sqrt();
        let large = 2.0 * small;
        assert!(parallel([1., 0., 0.], [small.cos(), small.sin(), 0.]));
        assert!(!parallel([1., 0., 0.], [large.cos(), large.sin(), 0.]));
    }
}
