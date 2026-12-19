//! Explicit endpoint helpers and derived curves in synthetic sketch fixtures.
use serde_json::{json, Value};

fn endpoint(curve: &Value, role: &str) -> Option<Value> {
    let value = &curve["value"];
    match curve["kind"].as_str()? {
        "line" => value.get(role).cloned(),
        "nurbs" => {
            let degree = usize::try_from(value["degree"].as_u64()?).ok()?;
            let knots = value["knots"].as_array()?;
            let bound = if role == "start" {
                knots.first()?
            } else {
                knots.last()?
            };
            let clamped = if role == "start" {
                knots.iter().take(degree + 1).all(|k| k == bound)
            } else {
                knots.iter().rev().take(degree + 1).all(|k| k == bound)
            };
            if !clamped || value["periodic"] == true {
                return None;
            }
            let points = value["poles"]["points"].as_array()?;
            let point = if role == "start" {
                points.first()?
            } else {
                points.last()?
            };
            Some(point.get("point").unwrap_or(point).clone())
        }
        _ => None,
    }
}
fn locus(locus: &Value, wire: &mut Value) -> Option<Value> {
    let role = locus["kind"].as_str()?;
    if role == "entity" {
        return Some(locus.clone());
    }
    if !matches!(role, "start" | "end") {
        return None;
    }
    let id = &locus["value"];
    let entities = wire["design"]["sketch_entities"].as_array_mut()?;
    let source = entities.iter().find(|e| e["id"] == *id)?.clone();
    let curve = match source["definition"]["kind"].as_str()? {
        "free" => &source["definition"]["value"],
        "defined" => &source["definition"]["value"]["solved"],
        _ => return None,
    };
    // State both endpoints, so their references cannot shift when one is absent.
    for end in ["start", "end"] {
        if entities.iter().any(|e| {
            e["roles"].as_array().is_some_and(|roles| {
                roles
                    .iter()
                    .any(|r| r["of"] == *id && r["role"]["kind"] == end)
            })
        }) {
            continue;
        }
        let point = endpoint(curve, end)?;
        let key = id.as_str()?.replace('#', "_");
        let helper_id = format!("test:endpoint:sketch-entity#{key}-{end}");
        if let Some(existing) = entities.iter_mut().find(|entity| entity["id"] == helper_id) {
            existing["roles"] = json!([{"of":id,"role":{"kind":end}}]);
            continue;
        }
        entities.push(json!({"id":helper_id,
            "sketch":source["sketch"],"construction":true,"roles":[{"of":id,"role":{"kind":end}}],
            "definition":{"kind":"free","value":{"kind":"point","value":point}},
            "native_options":{},"source_settings":{}}));
    }
    let helper = entities.iter().find(|e| {
        e["roles"].as_array().is_some_and(|roles| {
            roles
                .iter()
                .any(|r| r["of"] == *id && r["role"]["kind"] == role)
        })
    })?;
    Some(json!({"kind":"entity","value":helper["id"]}))
}

pub(super) fn prepare(row: &Value, wire: &mut Value) -> Option<Value> {
    let mut row = row.clone();
    let d = &mut row["definition"];
    match d["kind"].as_str()? {
        "projected_copy" => {
            let source = d["source"].clone();
            let target = wire["design"]["sketch_entities"]
                .as_array_mut()?
                .iter_mut()
                .find(|e| e["id"] == d["result"])?;
            let solved = if target["definition"]["kind"] == "defined" {
                target["definition"]["value"]["solved"].clone()
            } else {
                target["definition"]["value"].clone()
            };
            let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
                "target":{"kind":"sketch_entity","value":source}}]}});
            let form =
                json!({"kind":"derived","value":{"mode":{"kind":"project"},"source":selection}});
            target["definition"] = json!({"kind":"defined","value":{"form":form,"solved":solved}});
            return None;
        }
        "coincident_loci" => {
            let input = d["loci"]
                .as_array()
                .cloned()
                .unwrap_or_else(|| vec![d["first"].clone(), d["second"].clone()]);
            let mapped: Option<Vec<_>> = input.iter().map(|value| locus(value, wire)).collect();
            if let Some(mapped) = mapped {
                d["loci"] = json!(mapped);
            }
        }
        "same_coordinate" => {
            for field in ["first", "second"] {
                if let Some(mapped) = locus(&d["relation"][field], wire) {
                    d["relation"][field] = mapped;
                }
            }
        }
        "distance_loci" | "horizontal_distance" | "vertical_distance" | "tangent_loci" => {
            d["first_curve"] = d["first"]["value"].clone();
            d["second_curve"] = d["second"]["value"].clone();
            for field in ["first", "second"] {
                if let Some(mapped) = locus(&d[field], wire) {
                    d[field] = mapped;
                }
            }
        }
        _ => {}
    }
    Some(row)
}
