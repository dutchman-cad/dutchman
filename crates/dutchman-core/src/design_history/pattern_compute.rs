//! Fusion patterns of features whose compute option the design does not state.
//!
//! Fusion either copies the seed's result or, with the Adjust option, rebuilds each instance
//! against the model where it lands. A design that states neither cannot be read as a plain
//! copy. A seed of a fixed extent builds the same result both ways, so its pattern stays
//! editable. Any other seed can build a different shape per instance, so the pattern goes on
//! from its stored result, or stops with the reason. No check here proves a copy of such a
//! seed against the state stored after the pattern.

use std::collections::BTreeSet;

use serde_json::Value;

use super::json::{kind, payload};
use super::Plan;

/// Why a Fusion feature pattern with no stated compute option is not known to equal a copy of
/// its seed rows; none when every seed has a fixed extent, and none for other patterns.
pub(super) fn unstated_dependence(
    operation: &Value,
    feature: &str,
    rows: &Value,
    plan: &Plan,
) -> Option<String> {
    // Other formats leave the method out for patterns that are plain copies.
    if !feature.starts_with("f3d:")
        || operation.pointer("/seeds/kind").and_then(Value::as_str) != Some("features")
        || operation
            .pointer("/seeds/method")
            .is_some_and(|method| !method.is_null())
    {
        return None;
    }
    let mut pending: Vec<&str> = rows
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row.get("value").and_then(Value::as_str))
        .collect();
    let mut seen = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(seed) = plan.features.get(id) else {
            return Some("a seed is not stated in the design".to_owned());
        };
        let operation = seed
            .pointer("/definition/operation")
            .unwrap_or(&Value::Null);
        // A pattern of a pattern depends on the model as far as the inner seeds do.
        let checked = if kind(operation) == Some("pattern") {
            match nested_seeds(payload(operation)) {
                Some(inner) => {
                    pending.extend(inner);
                    Ok(())
                }
                None => Err("repeats something other than named features"),
            }
        } else {
            fixed_extent(operation)
        };
        if let Err(reason) = checked {
            let name = seed.get("name").and_then(Value::as_str);
            let name = name.map_or_else(|| "a seed".to_owned(), |name| format!("seed {name}"));
            return Some(format!("{name} {reason}"));
        }
    }
    None
}

/// The features an inner pattern names as its seeds.
fn nested_seeds(pattern: &Value) -> Option<Vec<&str>> {
    pattern
        .pointer("/seeds/features/picks/value")?
        .as_array()
        .filter(|picks| !picks.is_empty())?
        .iter()
        .map(|pick| pick.pointer("/target/value").and_then(Value::as_str))
        .collect()
}

/// Whether a seed's shape reads nothing of the model around it, so that copying its result and
/// rebuilding it elsewhere agree. A reason otherwise, also for a step not known to be fixed.
fn fixed_extent(operation: &Value) -> Result<(), &'static str> {
    let body = payload(operation);
    match kind(operation) {
        Some("sketch" | "datum") => Ok(()),
        Some("primitive") if !picks_model(body) => Ok(()),
        Some("extrude") => {
            if !sketch_profile(body) {
                return Err("extrudes something other than a sketch");
            }
            if !matches!(
                body.get("origin").and_then(kind),
                Some("profile_plane" | "offset")
            ) {
                return Err("starts from a face");
            }
            if !fixed_span(body.get("span")) {
                return Err("ends at the next face, at an object, through all, or at an end that is not read");
            }
            if picks_model(body) {
                return Err("runs in a direction picked from the model");
            }
            Ok(())
        }
        Some("revolve") => {
            if sketch_profile(body) && fixed_span(body.get("span")) && !picks_model(body) {
                Ok(())
            } else {
                Err("does not turn a sketch by a fixed angle about an axis of its own")
            }
        }
        Some("hole") => {
            if body.pointer("/extent/kind").and_then(Value::as_str) != Some("amount") {
                return Err("is a hole with no fixed depth");
            }
            // Its positions and the bodies it cuts do not shape it. A start face, a direction
            // picked from the model, and the stages of a hole through several parts may.
            if body.get("start").is_some_and(|start| !start.is_null())
                || body.get("direction").is_some_and(picks_model)
                || super::json::rows(body, "series").next().is_some()
            {
                return Err("is a hole that starts at a face, follows the model, or has stages");
            }
            Ok(())
        }
        Some("sweep" | "loft" | "helical_sweep") => {
            if picks_model(body) {
                Err("picks faces or edges of the model")
            } else {
                Ok(())
            }
        }
        Some("fillet" | "chamfer" | "shell" | "draft" | "thread") => {
            Err("picks edges or faces of the model")
        }
        _ => Err("is not known to have a fixed extent"),
    }
}

fn sketch_target(kind: &str) -> bool {
    matches!(
        kind,
        "sketch" | "sketch_region" | "sketch_loop_region" | "sketch_entity" | "feature_result"
    )
}

/// Whether the profile has picks, each of them of a sketch.
fn sketch_profile(body: &Value) -> bool {
    body.pointer("/profile/picks/value")
        .and_then(Value::as_array)
        .is_some_and(|picks| !picks.is_empty() && picks.iter().all(of_a_sketch))
}

/// Whether a pick names sketch geometry and nothing else: by its target's kind, by a source name
/// that lies within a sketch, or by what the pick resolves to.
fn of_a_sketch(pick: &Value) -> bool {
    let Some(target) = pick.get("target") else {
        return false;
    };
    let named = kind(target).is_some_and(sketch_target)
        || kind(target) == Some("native")
            && payload(target).get("within").and_then(kind) == Some("sketch");
    let mut resolved = super::json::rows(pick, "resolved").peekable();
    (named || kind(target) == Some("native") && resolved.peek().is_some())
        && resolved.all(|row| kind(row).is_some_and(sketch_target))
}

/// Whether both sides of the span run a stated distance or angle.
fn fixed_span(span: Option<&Value>) -> bool {
    let fixed =
        |limit: Option<&Value>| matches!(limit.and_then(kind), Some("at_origin" | "amount"));
    span.is_some_and(|span| match kind(span) {
        Some("symmetric") => {
            span.get("amount").is_some() && span.get("limit").is_none_or(Value::is_null)
        }
        Some("between") => fixed(span.get("start")) && fixed(span.get("end")),
        _ => false,
    })
}

/// Whether an operand picks geometry other than sketches and datums, or has picks that are not
/// read. The output is left out: the bodies a step joins or cuts are the same for every
/// instance.
fn picks_model(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.iter().any(|(key, value)| match key.as_str() {
            "output" => false,
            "picks" => !of_sketches_and_datums(value),
            _ => picks_model(value),
        }),
        Value::Array(items) => items.iter().any(picks_model),
        _ => false,
    }
}

/// Whether a selection's picks are named, at least one, and each of a sketch or a datum.
fn of_sketches_and_datums(picks: &Value) -> bool {
    kind(picks) == Some("named")
        && picks
            .get("value")
            .and_then(Value::as_array)
            .is_some_and(|picks| {
                !picks.is_empty()
                    && picks.iter().all(|pick| {
                        of_a_sketch(pick) || pick.get("target").and_then(kind) == Some("datum")
                    })
            })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use serde_json::{json, Value};

    use super::super::tests::{
        blind, cut, design_only, extrude, feature, feature_id, new_body, square_sketch,
    };
    use super::super::CODE_FEATURE;
    use super::fixed_extent;
    use crate::Report;

    fn lit(value: f64) -> Value {
        json!({"kind": "literal", "value": value})
    }

    /// A block, the extrusion `seed`, and a circular pattern of it with `method` (none for an
    /// unstated one), in a history whose feature ids are of `format`.
    fn project(format: &str, seed: Value, method: Option<&str>) -> Value {
        let mut seeds = json!({"kind": "features", "features": {"at": {"kind": "input"},
            "picks": {"kind": "named",
                "value": [{"target": {"kind": "feature_result", "value": feature_id(2)}}]}}});
        if let Some(method) = method {
            seeds["method"] = json!({"kind": method});
        }
        let layout = json!({"kind": "circular", "value": {
            "axis": {"inputs": [], "after": [], "resolved_in": {},
                "resolved": {"origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                    "direction": {"x": 0.0, "y": 0.0, "z": 1.0}}},
            "angular": {"increments": [], "spacing": {"kind": "pitch",
                "value": {"count": {"kind": "literal", "value": 4}, "pitch": lit(1.5)}}}}});
        let pattern = json!({"kind": "pattern", "value": {"seeds": seeds, "layout": layout,
            "instances": {"kind": "implicit", "value": []},
            "native_options": {}, "source_settings": {}}});
        let ir = design_only(
            vec![
                feature(1, "Block", extrude(1, Some(blind(5.0)), new_body())),
                feature(2, "Pocket", seed),
                feature(3, "Pattern", pattern),
            ],
            vec![square_sketch(1, 1), square_sketch(2, 2)],
            None,
        );
        let wire = crate::ir_wire::to_value(&ir).unwrap().to_string();
        let wire = wire.replace("test:design:feature#", &format!("{format}:design:feature#"));
        let ir = crate::ir_wire::from_str(&wire).unwrap();
        let mut report = Report::default();
        let _ = super::super::project(&ir, &mut report);
        let wire = crate::ir_wire::to_value(&ir).unwrap();
        let rows = wire["model"]["features"].as_array().unwrap();
        let row = rows
            .iter()
            .find(|row| row["definition"]["value"]["kind"] == "pattern");
        let refusals = report
            .losses()
            .iter()
            .filter(|loss| loss.code.as_deref() == Some(CODE_FEATURE))
            .map(|loss| loss.detail.clone())
            .collect::<Vec<_>>();
        row.unwrap_or_else(|| panic!("{refusals:?}"))["definition"]["value"]["value"].clone()
    }

    fn ending(end: &str) -> Value {
        let span = json!({"kind": "between", "start": {"kind": "at_origin"},
            "end": {"kind": end}});
        extrude(2, Some(span), cut())
    }

    #[test]
    fn a_to_next_seed_with_no_stated_option_is_not_read_as_a_copy() {
        for end in ["next", "through_all"] {
            let value = project("f3d", ending(end), None);
            assert_eq!(value["compute"], "unstated", "{end}");
            let reason = value["compute_reason"].as_str().unwrap();
            assert!(reason.starts_with("seed Pocket ends at"), "{reason}");
        }
    }

    #[test]
    fn a_fixed_seed_with_no_stated_option_stays_a_pattern() {
        let value = project("f3d", extrude(2, Some(blind(2.0)), cut()), None);
        assert!(value.get("compute").is_none(), "{value}");
    }

    #[test]
    fn a_stated_identical_option_and_other_formats_stay_patterns() {
        for (format, method) in [("f3d", Some("identical")), ("sldprt", None)] {
            let value = project(format, ending("next"), method);
            assert!(value.get("compute").is_none(), "{format}: {value}");
        }
    }

    #[test]
    fn a_profile_named_within_a_sketch_is_of_that_sketch() {
        let within = |of: &str| {
            let mut seed = extrude(2, Some(blind(2.0)), cut());
            seed["value"]["profile"]["picks"]["value"][0]["target"] =
                json!({"kind": "native", "value": {"within": {"kind": of, "value": "x"}}});
            seed
        };
        assert!(fixed_extent(&within("sketch")).is_ok());
        assert!(fixed_extent(&within("body")).is_err());
    }

    #[test]
    fn every_pick_and_side_of_a_fixed_seed_is_read() {
        let face = json!({"target": {"kind": "face", "value": "x"}});
        // One sketch pick and one face of the model.
        let mut mixed = extrude(2, Some(blind(2.0)), cut());
        let picks = &mut mixed["value"]["profile"]["picks"]["value"];
        picks.as_array_mut().unwrap().push(face.clone());
        assert!(fixed_extent(&mixed).is_err());
        let mut none = extrude(2, Some(blind(2.0)), cut());
        none["value"]["profile"]["picks"]["value"] = json!([]);
        assert!(fixed_extent(&none).is_err());
        // A direction along an edge of the model.
        let mut along = extrude(2, Some(blind(2.0)), cut());
        along["value"]["direction"] = json!({"kind": "along", "direction": {"inputs": [{
            "reference": {"kind": "picks", "value": {"picks": {"kind": "named",
                "value": [{"target": {"kind": "edge", "value": "x"}}]}}}}]}});
        assert!(fixed_extent(&along).is_err());
        // One side by a distance, and past it to the next face.
        let span = json!({"kind": "symmetric", "amount": lit(2.0), "limit": {"kind": "next"}});
        assert!(fixed_extent(&extrude(2, Some(span), cut())).is_err());
        let started = json!({"kind": "hole", "value": {"extent": {"kind": "amount",
            "value": lit(3.0)}, "start": {"picks": {"kind": "unread"}}}});
        assert!(fixed_extent(&started).is_err());
        let sweep = |picks: Value| {
            json!({"kind": "sweep", "value": {"section": {"kind": "profile",
                "value": {"picks": picks}}}})
        };
        let of_sketch = json!({"target": {"kind": "sketch", "value": "s"}});
        assert!(fixed_extent(&sweep(json!({"kind": "named", "value": [of_sketch]}))).is_ok());
        let both = json!({"kind": "named", "value": [of_sketch, face]});
        assert!(fixed_extent(&sweep(both)).is_err());
        assert!(fixed_extent(&sweep(json!({"kind": "unread"}))).is_err());
    }

    #[test]
    fn only_steps_of_a_fixed_extent_count_as_fixed() {
        let hole = |extent: &str| json!({"kind": "hole", "value": {"extent": {"kind": extent, "value": lit(3.0)}}});
        assert!(fixed_extent(&hole("amount")).is_ok());
        assert!(fixed_extent(&hole("through_all")).is_err());
        for step in ["fillet", "chamfer", "shell", "unheard_of"] {
            assert!(
                fixed_extent(&json!({"kind": step, "value": {}})).is_err(),
                "{step}"
            );
        }
        let mut from_face = extrude(2, Some(blind(2.0)), cut());
        from_face["value"]["origin"] = json!({"kind": "faces", "value": {}});
        assert!(fixed_extent(&from_face).is_err());
    }
}
