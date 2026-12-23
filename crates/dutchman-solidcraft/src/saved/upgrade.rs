//! Brings rows saved in an older format to what they mean today.

use std::collections::HashMap;

use serde_json::{json, Value};

use super::inputs::InputKind;
use super::{expr, SavedParameter};

/// Changes `document` in place.
pub(super) fn apply(document: &mut Value, format: u32, notes: &mut Vec<String>) {
    let has_components = document
        .get("components")
        .and_then(Value::as_array)
        .is_some_and(|c| !c.is_empty());
    let mut old_holes = false;
    let Some(features) = document.get_mut("features").and_then(Value::as_array_mut) else {
        return;
    };
    for feature in features {
        // Format 6 turned the XZ plane over; older references keep the frame they had.
        if format < 6 {
            keep_old_xz(feature);
        }
        let Some(row) = feature.as_object_mut() else {
            continue;
        };
        let kind = row
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if format < 5 && has_components && kind != "sketch" && !row.contains_key("participants") {
            row.insert("participants".into(), json!(["*"]));
        }
        old_holes |= format < 78 && kind == "hole";
        if kind != "extrude" && kind != "surface_extrude" {
            continue;
        }
        let Some(extent) = row.get_mut("extent").and_then(Value::as_object_mut) else {
            continue;
        };
        let two_sided = extent.get("distance2").is_some_and(|d| !d.is_null());
        let through = extent.get("through_all").and_then(Value::as_bool) == Some(true);
        let to = extent.get("to").is_some_and(|t| !t.is_null());
        let direction = extent.get("direction").and_then(Value::as_str);
        // Two-sided extrudes ignored the direction before format 28.
        if format < 28 && two_sided && direction == Some("negative") {
            extent.insert("direction".into(), json!("positive"));
        }
        let symmetric = extent.get("direction").and_then(Value::as_str) == Some("symmetric");
        // As SolidCraft brings them up: before format 51 the second distance went the other
        // way from wherever the first one went, and [`follow_sides`] writes that as today's
        // rows say it.
        if format < 51 && two_sided && !through && !to && !symmetric {
            extent.insert("second_follows_first".into(), json!(true));
        }
        let negative = |key: &str| {
            extent.get(key).is_some_and(|d| {
                d.as_str()
                    .map_or_else(|| d.to_string(), str::to_owned)
                    .trim_start()
                    .starts_with('-')
            })
        };
        // Through All took its side from the direction alone before format 52.
        if format < 52 && through && !to && negative("distance") {
            extent.insert("distance".into(), json!("0 mm"));
        }
    }
    if old_holes {
        notes.push(
            "holes saved by an older SolidCraft may drill differently; check them, or open and save the design in a current SolidCraft first"
                .to_owned(),
        );
    }
}

/// Writes a two-sided extrude whose second side follows the first (`second_follows_first`) as
/// one whose Direction fixes the sides, which is what the writers build: with a negative first
/// distance, the direction turns over and the distance loses its sign. Returns the features (by
/// id) where that cannot be done.
pub(super) fn follow_sides(
    document: &mut Value,
    parameters: &[SavedParameter],
    notes: &mut Vec<String>,
) -> HashMap<u64, &'static str> {
    const UNTOLD: &str = "the sides of this two-sided extrude cannot be told apart yet; open the design in SolidCraft, set both distances again, and save it";
    let mut blocked = HashMap::new();
    let lookup = |name: &str| {
        parameters.iter().find(|p| p.name == name).map(|p| {
            p.value
                .map(|value| expr::from_reported(value, &p.unit))
                .ok_or_else(|| format!("parameter {name:?} has no value"))
        })
    };
    let Some(features) = document.get_mut("features").and_then(Value::as_array_mut) else {
        return blocked;
    };
    for feature in features {
        let id = feature.get("id").and_then(Value::as_u64);
        // The name of the first distance's parameter, which other expressions may read.
        let named = feature
            .pointer("/param_names/0")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let name = feature
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("extrude")
            .to_owned();
        let Some(extent) = feature.get_mut("extent").and_then(Value::as_object_mut) else {
            continue;
        };
        if extent.remove("second_follows_first") != Some(Value::Bool(true)) {
            continue;
        }
        let set = |key: &str| extent.get(key).is_some_and(|v| !v.is_null());
        let direction = extent.get("direction").and_then(Value::as_str);
        // Through All and To Object follow the first side today too.
        if !set("distance2")
            || set("to")
            || extent.get("through_all").and_then(Value::as_bool) == Some(true)
            || direction == Some("symmetric")
        {
            continue;
        }
        let turned = if direction == Some("negative") {
            "positive"
        } else {
            "negative"
        };
        let source = match extent.get("distance") {
            Some(Value::String(source)) => source.trim().to_owned(),
            Some(Value::Number(number)) => number.to_string(),
            _ => String::new(),
        };
        let value = expr::evaluate(&source, &lookup, InputKind::Length, 1.0);
        let read_elsewhere = named.is_some_and(|named| {
            parameters
                .iter()
                .any(|p| expr::names(&p.expression).contains(&named))
        });
        match value {
            Ok(value) if value >= 0.0 => {}
            Ok(_) if !read_elsewhere => {
                let literal = expr::is_literal(&source);
                let unsigned = source
                    .strip_prefix('-')
                    .filter(|rest| literal && expr::is_literal(rest))
                    .map_or_else(|| format!("-({source})"), str::to_owned);
                extent.insert("distance".into(), json!(unsigned));
                extent.insert("direction".into(), json!(turned));
                if !literal {
                    notes.push(format!(
                        "the sides of {name:?} were written as they are now, so they no longer follow the sign of its first distance"
                    ));
                }
            }
            _ => {
                if let Some(id) = id {
                    blocked.insert(id, UNTOLD);
                }
            }
        }
    }
    blocked
}

fn keep_old_xz(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            let old = fields.get("type").and_then(Value::as_str) == Some("origin")
                && fields.get("name").and_then(Value::as_str).is_some_and(|n| {
                    n.eq_ignore_ascii_case("XZ") || n.eq_ignore_ascii_case("FRONT")
                });
            if old {
                *value = json!({"type": "custom",
                    "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}});
            } else {
                fields.values_mut().for_each(keep_old_xz);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(keep_old_xz),
        _ => {}
    }
}
