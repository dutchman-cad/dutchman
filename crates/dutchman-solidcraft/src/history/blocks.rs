//! Insert reusable sketch geometry using explicit feature dependencies.
use super::{operation, operation_kind, Context};
use serde_json::{json, Value};

/// Expand only explicitly bound hosts; reader-assembled profiles already contain the instances.
pub(super) fn expand(model: &mut Value) {
    let additions = {
        let ctx = Context::new(model);
        let mut additions = Vec::new();
        for feature in ctx
            .arena("features")
            .iter()
            .filter(|f| operation_kind(f) == Some("sketch"))
        {
            let Some(host) = operation(feature)
                .pointer("/sketch/sketch")
                .and_then(Value::as_str)
            else {
                continue;
            };
            if host.contains("#block-profile:") {
                continue;
            }
            if let Ok(entities) = entities(feature, &ctx) {
                for mut entity in entities {
                    if let Some(fields) = entity.as_object_mut() {
                        fields.insert("sketch".to_owned(), json!(host));
                    }
                    additions.push(entity);
                }
            }
        }
        additions
    };
    if !additions.is_empty() {
        if let Some(fields) = model.as_object_mut() {
            if let Some(rows) = fields
                .entry("sketch_entities")
                .or_insert_with(|| json!([]))
                .as_array_mut()
            {
                rows.extend(additions);
            }
        }
    }
}

fn resolved<'a>(
    definition: &Value,
    ctx: &'a Context<'_>,
) -> Result<(&'a str, [[f64; 4]; 3]), String> {
    let block = definition.get("block").and_then(Value::as_str).ok_or(
        "its sketch block instance has no resolved block definition; this is not supported yet",
    )?;
    let placement = definition
        .get("placement")
        .filter(|v| !v.is_null())
        .ok_or("its sketch block instance has no resolved placement; this is not supported yet")?;
    let rows: [[f64; 4]; 3] = serde_json::from_value(placement.clone())
        .map_err(|_| "its sketch block placement has no finite affine coefficients".to_owned())?;
    let [a, b, [zx, zy, _, tz]] = rows;
    if !rows.iter().flatten().all(|v| v.is_finite())
        || zx != 0.0
        || zy != 0.0
        || tz != 0.0
        || (a.first().copied().unwrap_or(0.0) * b.get(1).copied().unwrap_or(0.0)
            - a.get(1).copied().unwrap_or(0.0) * b.first().copied().unwrap_or(0.0))
        .abs()
            < 1e-12
    {
        return Err("its sketch block placement leaves the sketch plane or collapses its geometry; this is not supported yet".to_owned());
    }
    let feature = ctx
        .arena("features")
        .iter()
        .find(|f| f.get("id").and_then(Value::as_str) == Some(block))
        .filter(|f| {
            operation_kind(f) == Some("sketch_block_definition")
                && f.get("suppressed").and_then(Value::as_bool) != Some(true)
        })
        .ok_or("its sketch block definition is missing; this is not supported yet")?;
    let sketch = operation(feature)
        .get("sketch")
        .and_then(Value::as_str)
        .ok_or(
        "its sketch block definition has no resolved sketch geometry; this is not supported yet",
    )?;
    Ok((sketch, rows))
}

pub(super) fn validate(definition: &Value, ctx: &Context<'_>) -> Result<(), String> {
    let (sketch, rows) = resolved(definition, ctx)?;
    let mut count = 0usize;
    for entity in ctx
        .arena("sketch_entities")
        .iter()
        .filter(|e| e.get("sketch").and_then(Value::as_str) == Some(sketch))
    {
        transform(entity, rows)?;
        count += 1;
    }
    if count == 0 {
        return Err(
            "its sketch block definition has no resolved entities; this is not supported yet"
                .to_owned(),
        );
    }
    Ok(())
}

pub(super) fn entities(feature: &Value, ctx: &Context<'_>) -> Result<Vec<Value>, String> {
    let mut result = Vec::new();
    for dependency in feature
        .get("dependencies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(instance) = ctx
            .arena("features")
            .iter()
            .find(|f| f.get("id") == Some(dependency))
            .filter(|f| {
                operation_kind(f) == Some("sketch_block_instance")
                    && f.get("suppressed").and_then(Value::as_bool) != Some(true)
            })
        else {
            continue;
        };
        let (sketch, rows) = resolved(operation(instance), ctx)?;
        for entity in ctx
            .arena("sketch_entities")
            .iter()
            .filter(|e| e.get("sketch").and_then(Value::as_str) == Some(sketch))
        {
            if result.len() >= 100_000 {
                return Err("its sketch block expansion exceeds 100000 entities".to_owned());
            }
            let mut entity = transform(entity, rows)?;
            if let Some(fields) = entity.as_object_mut() {
                fields.insert(
                    "id".to_owned(),
                    json!(format!(
                        "{}:{}",
                        instance
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default(),
                        fields.get("id").and_then(Value::as_str).unwrap_or_default()
                    )),
                );
                // Definition endpoint identities cannot be shared between placements.
                fields.remove("start_point");
                fields.remove("end_point");
                fields.remove("endpoint_refs");
            }
            result.push(entity);
        }
    }
    Ok(result)
}

fn transform(entity: &Value, rows: [[f64; 4]; 3]) -> Result<Value, String> {
    let [a, b, _] = rows;
    let [ax, ay, _, tx] = a;
    let [bx, by, _, ty] = b;
    let point = |value: &Value| -> Result<Value, String> {
        let u = value
            .get("u")
            .and_then(Value::as_f64)
            .ok_or("its block curve has no resolved point")?;
        let v = value
            .get("v")
            .and_then(Value::as_f64)
            .ok_or("its block curve has no resolved point")?;
        let (u, v) = (ax * u + ay * v + tx, bx * u + by * v + ty);
        if !u.is_finite() || !v.is_finite() {
            return Err("its sketch block placement exceeds finite coordinates".to_owned());
        }
        Ok(json!({"u":u,"v":v}))
    };
    let mut out = entity.clone();
    let geometry = out
        .get_mut("geometry")
        .and_then(Value::as_object_mut)
        .ok_or("its block entity has no resolved geometry")?;
    let keys: &[&str] = match geometry.get("kind").and_then(Value::as_str) {
        Some("line") => &["start", "end"],
        Some("point") => &["position"],
        Some("circle")
            if (ax * ay + bx * by).abs() < 1e-9
                && (ax * ax + bx * bx - ay * ay - by * by).abs() < 1e-9 =>
        {
            let radius = geometry
                .get("radius")
                .and_then(Value::as_f64)
                .ok_or("its block circle has no radius")?
                * ax.hypot(bx);
            if !radius.is_finite() {
                return Err("its sketch block radius exceeds finite coordinates".to_owned());
            }
            geometry.insert("radius".to_owned(), json!(radius));
            &["center"]
        }
        _ => {
            return Err(
                "its sketch block curve under this affine placement is not supported yet"
                    .to_owned(),
            )
        }
    };
    for key in keys {
        let value = point(geometry.get(*key).unwrap_or(&Value::Null))?;
        geometry.insert((*key).to_owned(), value);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::{sketch, Context};
    use super::*;
    use dutchman_core::Report;

    #[test]
    fn rectangle_instances_keep_scaled_and_rotated_positions() {
        let definition = json!({"id":"block", "definition":{"kind":"operation", "value":{"kind":"sketch_block_definition", "value":{"sketch":"definition"}}}});
        let instance = |id: &str, placement: Value| json!({"id":id, "definition":{"kind":"operation", "value":{"kind":"sketch_block_instance", "value":{"block":"block", "placement":placement}}}});
        let scaled = instance(
            "scaled",
            json!([[2, 0, 0, 10], [0, 3, 0, 20], [0, 0, 1, 0]]),
        );
        let rotated = instance(
            "rotated",
            json!([[0, -1, 0, 30], [1, 0, 0, 40], [0, 0, 1, 0]]),
        );
        let corners = [[0, 0], [4, 0], [4, 2], [0, 2], [0, 0]];
        let entities: Vec<Value> = corners.windows(2).enumerate().map(|(i,w)| json!({"id":format!("edge{i}"),"sketch":"definition","geometry":{"kind":"line","start":{"u":w[0][0],"v":w[0][1]},"end":{"u":w[1][0],"v":w[1][1]}}})).collect();
        let mut model = json!({"features":[definition,scaled,rotated],"sketch_entities":entities,"sketches":[{"id":"host","placement":{"kind":"resolved","frame":{"origin":{"x":0,"y":0,"z":0},"normal":{"x":0,"y":0,"z":1},"u_axis":{"x":1,"y":0,"z":0}}}}]});
        let ctx = Context::testing(&model);
        let host = json!({"dependencies":["scaled","rotated"]});
        let expanded = super::entities(&host, &ctx).unwrap();
        assert_eq!(expanded.len(), 8);
        assert_eq!(expanded[0]["geometry"]["start"], json!({"u":10.0,"v":20.0}));
        assert_eq!(expanded[1]["geometry"]["end"], json!({"u":18.0,"v":26.0}));
        assert_eq!(expanded[5]["geometry"]["end"], json!({"u":28.0,"v":44.0}));
        drop(ctx);
        let mut host_feature = host.clone();
        host_feature["definition"] = json!({"kind":"operation","value":{"kind":"sketch","value":{"sketch":{"kind":"planar","sketch":"host"}}}});
        model["features"].as_array_mut().unwrap().push(host_feature);
        expand(&mut model);
        let mut ctx = Context::testing(&model);
        let mapped = sketch::map(
            &host,
            &json!({"sketch":{"kind":"planar","sketch":"host"}}),
            &mut ctx,
            &mut Report::default(),
        )
        .unwrap();
        assert_eq!(mapped["type"], "sketch");
        assert_eq!(ctx.sketches["host"].shapes.len(), 8);
        let extrude = super::super::extrude::map(
            &json!({"name":"Extrude"}),
            &json!({
                "profile":{"kind":"sketch","value":"host"},
                "extent":{"kind":"one_sided","side":{"termination":{"kind":"through_all"}}},
                "op":"new_body"
            }),
            &mut ctx,
            &[mapped],
        )
        .unwrap();
        assert_eq!(extrude["type"], "extrude");
        assert_eq!(extrude["extent"]["through_all"], true);
    }

    #[test]
    fn models_without_blocks_are_unchanged() {
        let mut model = json!({"features":[],"sketches":[],"sketch_entities":[]});
        let original = model.clone();
        expand(&mut model);
        assert_eq!(model, original);
    }

    #[test]
    fn unresolved_and_unrepresentable_instances_name_the_gap() {
        let model = json!({});
        let ctx = Context::testing(&model);
        assert!(validate(&json!({}), &ctx)
            .unwrap_err()
            .contains("no resolved block definition"));
        assert!(validate(&json!({"block":"block"}), &ctx)
            .unwrap_err()
            .contains("no resolved placement"));
        assert!(validate(
            &json!({"block":"block","placement":[[1,0,0,0],[0,1,0,0],[0,0,1,2]]}),
            &ctx
        )
        .unwrap_err()
        .contains("leaves the sketch plane"));
    }
}
