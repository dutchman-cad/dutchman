//! Which of the controls an Onshape hole keeps without a design field change the hole that is
//! written.

use serde_json::Value;

const UNKNOWN: &str = "the reader assumed missing hole controls; replay of these unstated \
                       controls is not supported yet";

/// Why a hole the reader marks as leaving something unstated cannot be written. `None` when
/// every control it keeps has no effect on this hole.
pub(super) fn refusal(feature: &Value) -> Option<String> {
    let Some(settings) = feature
        .pointer("/definition/operation/value/source_settings")
        .and_then(Value::as_object)
    else {
        return Some(UNKNOWN.into());
    };
    let through = feature
        .pointer("/definition/operation/value/extent/kind")
        .and_then(Value::as_str)
        == Some("through_all");
    let mut named = false;
    let mut changing = Vec::new();
    for (key, setting) in settings {
        let Some(control) = key.strip_prefix("onshape:") else {
            continue;
        };
        if control == "dependency_operation_ids" {
            continue;
        }
        named = true;
        let value = setting.pointer("/value/value");
        let harmless = match control {
            // The record's version, what the dialog displays, and which record layout it is.
            "asVersion" | "showTappedDepth" | "showThreadClass" | "isV2" => true,
            // The hole is written from its sketch plane. Through all, the start depth moves
            // nothing.
            "startFromSketch" => through || value.and_then(Value::as_bool) == Some(true),
            "startStyle" => through || value.and_then(Value::as_str) == Some("SKETCH"),
            _ => false,
        };
        if !harmless {
            changing.push(control);
        }
    }
    // Without a single kept control, nothing says which one was not read.
    if !named {
        return Some(UNKNOWN.into());
    }
    (!changing.is_empty()).then(|| {
        format!(
            "the reader does not read its hole setting {}; not supported yet",
            changing.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;
    use serde_json::json;

    fn hole(extent: &str, controls: &[(&str, Value)]) -> Value {
        let settings: serde_json::Map<String, Value> = controls
            .iter()
            .map(|(name, value)| {
                let kind = if value.is_boolean() { "bool" } else { "text" };
                (
                    format!("onshape:{name}"),
                    json!({"kind": kind, "value": {"kind": "literal", "value": value}}),
                )
            })
            .collect();
        json!({"definition": {"operation": {"kind": "hole", "value": {
            "extent": {"kind": extent}, "source_settings": settings}}}})
    }

    #[test]
    fn controls_without_effect_on_this_hole_do_not_stop_it() {
        let version = ("asVersion", json!("V1"));
        let display = ("showTappedDepth", json!(true));
        let start = |value: bool| ("startFromSketch", json!(value));
        assert_eq!(
            refusal(&hole("amount", &[version.clone(), display, start(true)])),
            None
        );
        assert_eq!(
            refusal(&hole("through_all", &[version.clone(), start(false)])),
            None
        );
        // A blind depth measured from the part instead of the sketch is another hole.
        assert!(refusal(&hole("amount", &[version, start(false)]))
            .unwrap()
            .contains("startFromSketch"));
    }

    #[test]
    fn an_unknown_control_or_none_at_all_stops_the_hole() {
        assert!(
            refusal(&hole("through_all", &[("tapClearance", json!(true))]))
                .unwrap()
                .contains("tapClearance")
        );
        assert_eq!(refusal(&hole("through_all", &[])), Some(UNKNOWN.to_owned()));
    }
}
