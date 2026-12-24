//! What a stored body states beside its bodies. A stored step brings the source's geometry over
//! as it is, so a fact about that geometry that is not read can be lost without a sign: a body
//! that leaves its component would be written twice. Anything not listed here stops the step.

use serde_json::Value;

use super::json::{kind, payload};

/// Options that leave the stored bodies as they are: the file an import read, the settings of a
/// shape binder, whose result is stored, and the scales of a part copy.
const HARMLESS: &[&str] = &[
    "fcstd:FileName",
    "fcstd:format",
    "fcstd:TraceSupport",
    "fcstd:Relative",
    "fcstd:Fuse",
    "fcstd:MakeFace",
    "fcstd:Context",
    "fcstd:Placement",
    "fcstd:Offset",
    "fcstd:OffsetFill",
    "fcstd:OffsetOpenResult",
    "fcstd:OffsetIntersection",
    "fcstd:OffsetJoinType",
    "fcstd:BindCopyOnChange",
    "fcstd:BindMode",
    "solidedge:copy_scale_x",
    "solidedge:copy_scale_y",
    "solidedge:copy_scale_z",
    "solidedge:copy_double_4",
];

/// Options that say the source bodies leave their place at this step.
const MOVES: &[&str] = &[
    "f3d:source_removed",
    "f3d:moved_body_suffixes",
    "f3d:moved_body_transforms_cm",
];

/// The fields of a link, beside the kind of its origin.
const LINK: &[&str] = &[
    "source",
    "document",
    "transform",
    "scale",
    "associative",
    "state",
    "native_ref",
];

const MOVED: &str = "it moves bodies out of their component, as a cut and paste does, which is not supported yet: the history would keep each body in both places";

const UNKNOWN_OPTION: &str =
    "it states a setting of its source that is not read, which is not supported yet";

/// The note for options that carry the source's own names, which cannot be listed.
const KEPT: &str = "its source states settings that the history does not read; its stored geometry is carried as it is";

/// Whether an option under a name of the source's own is a value of the step's source, and not a
/// statement about other bodies. SolidWorks keeps a linked or imported body's parameters this
/// way, Fusion the parameters that a step owns, which are numbers and texts.
fn source_value(key: &str, option: &Value) -> bool {
    key.starts_with("sldprt:")
        || (key.starts_with("f3d:")
            && matches!(
                kind(option),
                Some("length" | "angle" | "real" | "integer" | "text" | "blank")
            ))
}

/// Refuses a stored operation that states what is not read, and gives the note to report for one
/// that is carried with unread source settings. Every other operation passes.
pub(super) fn check(operation: &Value) -> Result<Option<&'static str>, String> {
    if kind(operation) != Some("stored") {
        return Ok(None);
    }
    let stored = payload(operation);
    if let Some(origin) = stored.get("origin") {
        let fields = match kind(origin) {
            Some("base" | "imported" | "snapshot") => &[][..],
            Some("linked") => LINK,
            _ => {
                return Err(
                    "where its stored geometry comes from is not of a supported kind yet"
                        .to_owned(),
                )
            }
        };
        let unknown = origin
            .as_object()
            .into_iter()
            .flatten()
            .find(|(key, _)| key.as_str() != "kind" && !fields.contains(&key.as_str()));
        if let Some((key, _)) = unknown {
            return Err(format!(
                "its origin states {key}, which is not supported yet"
            ));
        }
    }
    let mut note = None;
    for (key, option) in stored
        .get("native_options")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        if MOVES.contains(&key.as_str()) {
            return Err(MOVED.to_owned());
        }
        if !HARMLESS.contains(&key.as_str()) {
            if !source_value(key, option) {
                return Err(UNKNOWN_OPTION.to_owned());
            }
            note = Some(KEPT);
        }
    }
    Ok(note)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use serde_json::json;

    fn stored(origin: Value, options: Value) -> Result<Option<&'static str>, String> {
        check(
            &json!({"kind":"stored","value":{"bodies":["b"],"tessellations":[],
            "origin":origin,"native_options":options,"source_settings":{}}}),
        )
    }

    fn option(kind: &str) -> Value {
        json!({"kind":kind,"value":{"kind":"literal","value":1}})
    }

    #[test]
    fn a_body_that_leaves_its_component_stops_the_step() {
        for key in MOVES {
            let why = stored(json!({"kind":"linked"}), json!({*key: option("bool")})).unwrap_err();
            assert!(why.contains("both places"), "{why}");
        }
    }

    #[test]
    fn an_unknown_option_or_origin_field_stops_the_step() {
        for (key, kind) in [
            ("f3d:some_flag", "bool"),
            ("fcstd:Unknown", "bool"),
            ("nx:anything", "integer"),
        ] {
            let why = stored(json!({"kind":"base"}), json!({key: option(kind)})).unwrap_err();
            assert_eq!(why, UNKNOWN_OPTION);
        }
        for origin in [
            json!({"kind":"linked","source_removed":true}),
            json!({"kind":"base","source":{}}),
            json!({"kind":"moved"}),
        ] {
            assert!(stored(origin, json!({})).is_err());
        }
    }

    #[test]
    fn what_readers_state_today_is_kept() {
        let link = json!({"kind":"linked","source":{},"document":{},"transform":{},"scale":2.0,
            "associative":true,"state":{},"native_ref":"r"});
        for origin in [
            link,
            json!({"kind":"base"}),
            json!({"kind":"imported"}),
            json!({"kind":"snapshot"}),
        ] {
            assert_eq!(stored(origin, json!({})), Ok(None));
        }
        for key in HARMLESS {
            let options = json!({*key: option("integer")});
            assert_eq!(stored(json!({"kind":"base"}), options), Ok(None));
        }
        for options in [
            json!({"sldprt:Synthetic option": option("bool")}),
            json!({"f3d:d1": option("length")}),
        ] {
            assert_eq!(stored(json!({"kind":"base"}), options), Ok(Some(KEPT)));
        }
    }
}
