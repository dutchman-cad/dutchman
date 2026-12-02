//! Upgrade the earlier internal joint rows into design feature records.
use serde_json::{json, Value};

pub(crate) fn upgrade(document: &mut Value) -> Result<(), String> {
    let mut bindings = std::collections::BTreeMap::new();
    if let Some(features) = document
        .pointer_mut("/model/features")
        .and_then(Value::as_array_mut)
    {
        for feature in features {
            let ordinal = feature.get("ordinal").cloned();
            if feature
                .pointer("/definition/value/kind")
                .and_then(Value::as_str)
                == Some("assembly_joint")
            {
                if let Some(values) = feature
                    .pointer_mut("/definition/value/value")
                    .and_then(Value::as_object_mut)
                {
                    if let Some(Value::String(joint)) = values.remove("joint") {
                        if let Some(ordinal) = ordinal {
                            bindings.insert(joint, ordinal);
                        }
                    }
                }
            }
        }
    }
    let rows = document
        .pointer_mut("/model/assembly_joints")
        .and_then(Value::as_array_mut)
        .map(std::mem::take)
        .unwrap_or_default();
    if let Some(model) = document.get_mut("model").and_then(Value::as_object_mut) {
        model.remove("assembly_joints");
    }
    if rows.is_empty() && bindings.is_empty() {
        return Ok(());
    }
    let design = document
        .get_mut("design")
        .and_then(Value::as_object_mut)
        .ok_or("joint records have no design")?;
    let grounded_ids: std::collections::BTreeSet<String> = design
        .get("scopes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|scope| {
            scope
                .get("occurrences")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
        })
        .filter(|(_, value)| value.get("grounded").and_then(Value::as_bool) == Some(true))
        .map(|(id, _)| id.clone())
        .collect();
    let features = design
        .entry("features")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or("design features are not a list")?;
    for row in rows {
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .ok_or("joint has no identity")?;
        let feature_id = row.get("_feature").and_then(Value::as_str).unwrap_or(id);
        if features
            .iter()
            .any(|feature| feature.get("id").and_then(Value::as_str) == Some(feature_id))
        {
            continue;
        }
        if grounded_ids.contains(id) {
            continue;
        }
        if features
            .iter()
            .any(|feature| feature.get("id").and_then(Value::as_str) == Some(id))
        {
            continue;
        }
        let operands = row.get("operands").ok_or("joint has no operands")?;
        let data = operands.get("value").ok_or("joint has no operand values")?;
        let grounded = operands.get("kind").and_then(Value::as_str) == Some("grounded");
        let mut connectors = if grounded {
            let ground = data.get("connector").ok_or("ground has no connector")?;
            let root = json!({"operand":{"container":{"kind":"root"},"object":"","subelements":[]},"frame":crate::placement::IDENTITY});
            vec![connector(&root)?, connector(ground)?]
        } else {
            data.get("connectors")
                .and_then(Value::as_array)
                .ok_or("joint connectors are absent")?
                .iter()
                .map(connector)
                .collect::<Result<Vec<_>, _>>()?
        };
        let family = if grounded {
            "fixed"
        } else {
            data.pointer("/kind/kind")
                .and_then(Value::as_str)
                .ok_or("joint kind is absent")?
        };
        let old = data.get("kind").unwrap_or(&Value::Null);
        let number = |key: &str| old.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        let opposed = data
            .get("frame_sense")
            .and_then(Value::as_str)
            .unwrap_or("opposed")
            == "opposed";
        let angle = number("angle");
        let translation = old.get("translation_offset").and_then(Value::as_array);
        let mut offset = [0.0; 3];
        for (slot, amount) in offset.iter_mut().zip(translation.into_iter().flatten()) {
            *slot = amount.as_f64().unwrap_or(0.0);
        }
        if matches!(family, "slider" | "cylindrical") {
            if let Some(z) = offset.get_mut(2) {
                *z += number("distance");
            }
        }
        if family == "slider" {
            // A slider's fixed connector attachment is separate from its free
            // coordinate. Keep that attachment in the resolved construction.
            let translation = old
                .get("translation_offset")
                .cloned()
                .unwrap_or_else(|| json!([0.0, 0.0, 0.0]));
            let amounts: [f64; 3] =
                serde_json::from_value(translation).map_err(|err| err.to_string())?;
            if let Some(second) = connectors.get_mut(1) {
                let frame = second
                    .get("resolved")
                    .ok_or("slider connector has no resolved frame")?;
                let mut origin = [0.0; 3];
                for (axis, amount) in ["x_axis", "y_axis", "z_axis"].into_iter().zip(amounts) {
                    let direction: [f64; 3] = serde_json::from_value(
                        frame
                            .get(axis)
                            .cloned()
                            .ok_or("slider connector has no axis")?,
                    )
                    .map_err(|err| err.to_string())?;
                    for (value, component) in origin.iter_mut().zip(direction) {
                        *value += component * amount;
                    }
                }
                if let Some(point) = second
                    .pointer_mut("/resolved/origin")
                    .and_then(Value::as_object_mut)
                {
                    for (key, amount) in ["x", "y", "z"].into_iter().zip(origin) {
                        let value = point
                            .get(key)
                            .and_then(Value::as_f64)
                            .ok_or("slider connector has no origin")?;
                        point.insert(key.to_owned(), json!(value + amount));
                    }
                }
            }
            offset = [0.0, 0.0, number("distance")];
        }
        let [x, y, z] = offset;
        let literal = |value: f64| json!({"kind":"literal","value":value});
        let mut limits = Vec::new();
        for (name, kind) in [
            ("angular_limits", "rotation"),
            ("linear_limits", "translation"),
        ] {
            if let Some(bounds) = old.get(name) {
                let mut range = serde_json::Map::new();
                for (old_key, new_key) in [("minimum", "min"), ("maximum", "max")] {
                    if let Some(number) = bounds.get(old_key).and_then(Value::as_f64) {
                        range.insert(new_key.into(), literal(number));
                    }
                }
                limits.push(json!({"kind":kind,"axis":"z","limits":range}));
            }
        }
        let motion = match family {
            "fixed" => json!({"kind":"rigid"}),
            "revolute" | "slider" | "cylindrical" | "planar" => {
                json!({"kind":family,"value":{"axis":"z"}})
            }
            "ball" => json!({"kind":"ball"}),
            _ => json!({"kind":"native","value":family}),
        };
        let mut joint_kind = match family {
            "fixed" | "revolute" | "slider" | "cylindrical" | "planar" | "ball" => {
                json!({"kind":"motion","value":{"motion":motion,
                "offset":{"x":literal(-angle.cos()*x-angle.sin()*y),"y":literal(if opposed { -angle.sin()*x+angle.cos()*y } else { angle.sin()*x-angle.cos()*y }),"z":literal(if opposed { z } else { -z }),"angle":literal(if opposed { angle } else { -angle })},"limits":limits,"drives":[]}})
            }
            "axis_coincidence" => json!({"kind":"concentric"}),
            "plane_coincidence" => {
                json!({"kind":"coincident","value":{"offset":literal(number("distance"))}})
            }
            "insert" => json!({"kind":"insert","value":{"offset":literal(number("offset"))}}),
            "distance" => {
                json!({"kind":"distance","value":{"distance":literal(number("distance"))}})
            }
            "angle" => json!({"kind":"angle","value":{"angle":literal(number("angle"))}}),
            "parallel" | "perpendicular" => json!({"kind":family}),
            "tangent" => json!({"kind":"tangent","value":{}}),
            "point_on_axis" => {
                json!({"kind":"point_on_axis","value":{"distance":literal(number("distance"))}})
            }
            "rack_pinion" | "screw" | "gears" | "belt" => {
                let kind = if family == "gears" { "gear" } else { family };
                let parameters = match kind {
                    "gear" | "belt" => json!({"radii":[null,null]}),
                    _ => json!({}),
                };
                json!({"kind":"coupling","value":{"coupling":{"kind":kind,"value":parameters}}})
            }
            _ => {
                json!({"kind":"native","value":old.get("name").and_then(Value::as_str).unwrap_or(family)})
            }
        };
        if family == "tangent" {
            if let Some(contact) = old.get("contact").filter(|value| !value.is_null()) {
                if let Some(fields) = joint_kind.get_mut("value").and_then(Value::as_object_mut) {
                    fields.insert("contact".to_owned(), contact.clone());
                }
            }
        }
        let alignment = if family == "insert" {
            old.get("sense")
        } else {
            data.get("frame_sense")
        }
        .and_then(Value::as_str)
        .unwrap_or("opposed");
        features.push(json!({"id":id,"suppressed":{"kind":"literal","value":row.get("suppressed").and_then(Value::as_bool).unwrap_or(false)},
            "definition":{"operation":{"kind":"joint","value":{
            "connectors":connectors,"alignment":{"kind":alignment},"native_options":if grounded { json!({"dutchman:grounded":{"kind":"bool","value":{"kind":"literal","value":true}}}) } else { json!({}) },"source_settings":{},
            "kind":joint_kind}}}}));
        if let (Some(native), Some(fields)) = (
            row.get("native_ref").filter(|value| value.is_string()),
            features.last_mut().and_then(Value::as_object_mut),
        ) {
            fields.insert("native_ref".to_owned(), native.clone());
        }
    }
    for feature in features {
        let ordinal = feature
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| bindings.get(id));
        if let Some(ordinal) = ordinal.cloned() {
            if let Some(options) = feature
                .pointer_mut("/definition/operation/value/native_options")
                .and_then(Value::as_object_mut)
            {
                options.insert(
                    "dutchman:ordinal".to_owned(),
                    json!({"kind":"text","value":{"kind":"literal","value":ordinal.to_string()}}),
                );
            }
        }
    }
    Ok(())
}

fn connector(row: &Value) -> Result<Value, String> {
    let frame: crate::placement::Placement3x4 =
        serde_json::from_value(row.get("frame").cloned().ok_or("connector has no frame")?)
            .map_err(|err| err.to_string())?;
    let [a, b, c] = frame;
    let [xx, yx, zx, ox] = a;
    let [xy, yy, zy, oy] = b;
    let [xz, yz, zz, oz] = c;
    let container = row
        .pointer("/operand/container")
        .ok_or("connector has no container")?;
    let context = if container.get("kind").and_then(Value::as_str) == Some("occurrence") {
        let id = container
            .get("occurrence")
            .cloned()
            .ok_or("connector has no occurrence")?;
        let mut ids = vec![id];
        ids.extend(
            container
                .get("occurrence_path")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .cloned(),
        );
        Some(
            json!({"kind":"occurrence","value":ids.into_iter().map(|id| json!({"occurrence":{"kind":"occurrence","value":id}})).collect::<Vec<_>>()}),
        )
    } else {
        None
    };
    // The earlier neutral wire carries source object/subelement names and
    // external-document operands that are not occurrence contexts. Retain that
    // neutral selection as our own native name, alongside its typed context.
    let operand = row.get("operand").ok_or("connector has no operand")?;
    let mut pick = json!({"target":{"kind":"component"},
        "native":{"codec":"dutchman","value":{"kind":"text","value":serde_json::to_string(operand).map_err(|err| err.to_string())?}}});
    if let Some(context) = context {
        pick.as_object_mut()
            .ok_or("joint pick has no record fields")?
            .insert("context".to_owned(), context);
    }
    Ok(
        json!({"kind":"frame","inputs":[{"reference":{"kind":"picks","value":{
        "at":{"kind":"input"},"picks":{"kind":"named","value":[pick]}}}}],"after":[],"resolved_in":{},
        "resolved":{"origin":{"x":ox,"y":oy,"z":oz},"x_axis":[xx,xy,xz],"y_axis":[yx,yy,yz],"z_axis":[zx,zy,zz]}}),
    )
}
