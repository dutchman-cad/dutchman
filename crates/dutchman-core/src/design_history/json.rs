//! Readers of the design layer's JSON wire form.
//!
//! A tagged value is `{"kind": name, "value": payload}`; a unit variant has no payload. A
//! dimension is a tagged literal or a parameter binding. Lengths are millimeters and angles
//! radians, as in the legacy rows.

use serde_json::{json, Value};

/// The rows of a design arena, empty when the design has none.
pub(super) fn rows<'a>(design: &'a Value, arena: &str) -> impl Iterator<Item = &'a Value> {
    design
        .get(arena)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// The text of a field.
pub(super) fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// The variant name of a tagged value.
pub(super) fn kind(value: &Value) -> Option<&str> {
    value.get("kind").and_then(Value::as_str)
}

/// The payload of a tagged value, null for a unit variant.
pub(super) fn payload(value: &Value) -> &Value {
    value.get("value").unwrap_or(&Value::Null)
}

/// Whether a selection anchor is the consumer's input state: `input`, or the state right after
/// `input_after`, the feature the stored input state follows. Any other anchor is not.
pub(super) fn at_input(at: &Value, input_after: Option<&str>) -> bool {
    at == &json!({"kind":"input"})
        || input_after.is_some_and(|feature| {
            at == &json!({"kind":"pinned","value":{"kind":"after","value":{"kind":"feature","value":feature}}})
        })
}

/// The feature a stored input state follows, when it states one.
pub(super) fn state_input_after(state: &Value) -> Option<&str> {
    state.get("input_after").and_then(Value::as_str)
}

/// The kind and id of a container member.
pub(super) fn member(value: &Value) -> Option<(&str, &str)> {
    Some((kind(value)?, payload(value).as_str()?))
}

/// The value of a dimension that states a literal, `None` for a parameter binding.
pub(super) fn literal(dimension: &Value) -> Option<&Value> {
    (kind(dimension) == Some("literal")).then(|| payload(dimension))
}

/// The number of a dimension that states a finite literal.
pub(super) fn number(dimension: &Value) -> Result<f64, String> {
    match literal(dimension) {
        Some(value) => value
            .as_f64()
            .filter(|value| value.is_finite())
            .ok_or_else(|| "a value is not a finite number".to_owned()),
        None => Err("a value is bound to a parameter, which is not projected yet".to_owned()),
    }
}

/// Three coordinates, from `{x, y, z}` or `[x, y, z]`.
pub(super) fn vector(value: &Value) -> Option<[f64; 3]> {
    if let Some(list) = value.as_array() {
        let mut parts = list.iter().map(Value::as_f64);
        let v = [parts.next()??, parts.next()??, parts.next()??];
        return parts.next().is_none().then_some(v);
    }
    Some([
        value.get("x")?.as_f64()?,
        value.get("y")?.as_f64()?,
        value.get("z")?.as_f64()?,
    ])
}

/// A model-history point or vector.
pub(super) fn xyz(v: [f64; 3]) -> Value {
    json!({"x": v[0], "y": v[1], "z": v[2]})
}

/// Native text on a named pick, in the current tagged target or the legacy annotation.
pub(super) fn native_pick_text(pick: &Value) -> Option<&str> {
    let target = pick.get("target")?;
    if kind(target) != Some("native") {
        return None;
    }
    let value = payload(target).get("value");
    if let Some(value) = value.filter(|value| kind(value) == Some("text")) {
        return payload(value).as_str();
    }
    let legacy = pick.pointer("/native/value")?;
    (kind(legacy) == Some("text"))
        .then(|| payload(legacy).as_str())
        .flatten()
}

/// A clear target may carry an opaque codec name, but no other pick semantics.
/// Text, integer, and byte names identify source records, not design identities;
/// comparing their spelling with a typed ID would invent a contradiction.
pub(super) fn clear_pick(pick: &Value) -> Result<(), String> {
    let fields = pick.as_object().ok_or("its pick is not an object")?;
    if !fields.contains_key("target") || fields.keys().any(|k| k != "target" && k != "native") {
        return Err("its pick states qualifiers beyond its target and native label, which are not supported yet".into());
    }
    if let Some(native) = fields.get("native") {
        if !matches!(
            pick.get("target").and_then(kind),
            Some("sketch" | "sketch_entity" | "sketch_region" | "sketch_loop_region" | "native")
        ) {
            return Err("a native label beside this target is not supported yet".into());
        }
        serde_json::from_value::<cadmpeg_ir::design::names::NativeName>(native.clone())
            .map_err(|_| "its native label states more than an opaque codec name or contradicts the clear target; not supported yet".to_owned())?;
    }
    Ok(())
}

/// Append only a bounded kind/family label, never a feature or entity name.
pub(super) fn kind_reason(reason: &str, label: Option<&str>) -> String {
    match label.filter(|label| {
        !label.trim().is_empty()
            && label.len() <= 64
            && label.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':' | b'.' | b' ')
            })
    }) {
        Some(label) => format!("{reason} (\"{label}\")"),
        None => reason.to_owned(),
    }
}

#[cfg(test)]
mod reason_tests {
    use super::*;

    #[test]
    fn labels_are_bounded_ascii_kinds() {
        for label in [
            "sldprt:synthetic_kind-1.0",
            "synthetic family",
            &"a".repeat(64),
        ] {
            assert_eq!(
                kind_reason("stop", Some(label)),
                format!("stop (\"{label}\")")
            );
        }
        for label in ["", " ", "a/b", "a\n", "a\t", "a\"b", "é", &"a".repeat(65)] {
            assert_eq!(kind_reason("stop", Some(label)), "stop");
        }
        assert_eq!(kind_reason("stop", None), "stop");
    }
}

#[cfg(test)]
mod clear_pick_tests {
    use super::*;
    #[test]
    fn revolve_native_labels_are_opaque_and_qualifiers_still_refuse() {
        for target in [
            json!({"kind":"sketch","value":"s"}),
            json!({"kind":"sketch_entity","value":"e"}),
            json!({"kind":"sketch_region","value":{"sketch":"s"}}),
            json!({"kind":"sketch_loop_region","value":{"sketch":"s"}}),
        ] {
            for label in [
                json!({"kind":"text","value":"source name"}),
                json!({"kind":"integers","value":[42]}),
                json!({"kind":"bytes","value":"AQI="}),
            ] {
                let mut pick = json!({"target":target,"native":{"codec":"f3d","value":label}});
                assert!(clear_pick(&pick).is_ok());
                pick["orientation"] = json!("reverse");
                assert!(clear_pick(&pick).is_err());
            }
        }
    }
}
