//! Brings rows saved in an older format to what they mean today.

use std::collections::HashMap;

use serde_json::{json, Value};

/// Changes `document` in place, and returns the features (by id) that cannot be brought up.
pub(super) fn apply(
    document: &mut Value,
    format: u32,
    notes: &mut Vec<String>,
) -> HashMap<u64, &'static str> {
    let mut blocked = HashMap::new();
    let has_components = document
        .get("components")
        .and_then(Value::as_array)
        .is_some_and(|c| !c.is_empty());
    let mut old_holes = false;
    let Some(features) = document.get_mut("features").and_then(Value::as_array_mut) else {
        return blocked;
    };
    for feature in features {
        // Format 6 turned the XZ plane over; older references keep the frame they had.
        if format < 6 {
            keep_old_xz(feature);
        }
        let id = feature.get("id").and_then(Value::as_u64);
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
        if kind != "extrude" {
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
        let negative = |key: &str| {
            extent.get(key).is_some_and(|d| {
                d.as_str()
                    .map_or_else(|| d.to_string(), str::to_owned)
                    .trim_start()
                    .starts_with('-')
            })
        };
        if format < 51
            && two_sided
            && !through
            && !to
            && !symmetric
            && (negative("distance") || negative("distance2"))
        {
            if let Some(id) = id {
                blocked.insert(
                    id,
                    "a two-sided extrude with a negative distance from an older format is not supported yet; open and save the design in a current SolidCraft",
                );
            }
        }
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
