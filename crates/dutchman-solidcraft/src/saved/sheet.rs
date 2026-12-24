//! A sheet step names its sheet rule only. The rows carry the rule's thickness and bend radius,
//! so that a writer can build the step as a plain solid.

use serde_json::{json, Map, Value};

use super::{list, text};

/// Adds `sheet_rule` to every base flange and edge flange whose rule can be told. A rule or a
/// design in another unit than millimeters is left out, because a bare number in it would not be
/// millimeters.
pub(super) fn rules(document: &mut Value) {
    if text(document, "units").unwrap_or("mm") != "mm" {
        return;
    }
    let Some(sheet) = document.get("sheet") else {
        return;
    };
    let active = text(sheet, "active").map(str::to_owned);
    let rules = list(sheet, "rules").to_vec();
    let rule = |name: Option<&str>| -> Option<Value> {
        let name = name.or(active.as_deref())?;
        let rule = rules.iter().find(|rule| text(rule, "name") == Some(name))?;
        if !matches!(text(rule, "units"), None | Some("" | "mm")) {
            return None;
        }
        let mut found = Map::new();
        for key in ["thickness", "bend_radius"] {
            found.insert(key.to_owned(), json!(text(rule, key)?));
        }
        Some(Value::Object(found))
    };
    // A flange follows the rule of the sheet it stands on, which is told only when every base
    // flange of the design follows the same one.
    let mut bases = list(document, "features")
        .iter()
        .filter(|row| text(row, "type") == Some("sheet_base"))
        .map(|row| rule(text(row, "rule")));
    let shared = bases
        .next()
        .flatten()
        .filter(|first| bases.all(|other| other.as_ref() == Some(first)));
    let found: Vec<Option<Value>> = list(document, "features")
        .iter()
        .map(|row| match text(row, "type") {
            Some("sheet_base") => rule(text(row, "rule")),
            Some("sheet_flange") => shared.clone(),
            _ => None,
        })
        .collect();
    let Some(rows) = document.get_mut("features").and_then(Value::as_array_mut) else {
        return;
    };
    for (row, found) in rows.iter_mut().zip(found) {
        if let (Some(fields), Some(found)) = (row.as_object_mut(), found) {
            fields.insert("sheet_rule".to_owned(), found);
        }
    }
}
