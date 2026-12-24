//! Patterns whose copies are built against the model where each of them lands: the Adjust
//! compute option of Fusion's rectangular and circular patterns.
//!
//! SolidCraft's pattern moves a seed's finished tool to every copy, and drills a hole again at
//! each. That is the same result when nothing about the seed's shape is read from the model
//! around it, so such a pattern is projected like one whose copies are identical. The copies of
//! the other seeds are built one by one, in `adjust_copies`.

use serde_json::Value;

use super::json::{kind, literal, payload, text};
use super::Plan;

/// What every refusal of this module starts with.
const ADJUSTING: &str = "its copies are rebuilt against the model (an adjusting pattern)";

/// A refusal of an adjusting pattern, for `reason`.
pub(super) fn refusal(reason: &str) -> String {
    format!("{ADJUSTING}, and {reason}; this is not supported yet")
}

/// The name a person knows a feature by.
pub(super) fn label<'p>(id: &'p str, plan: &'p Plan) -> &'p str {
    plan.features
        .get(id)
        .and_then(|feature| text(feature, "name"))
        .filter(|name| !name.is_empty())
        .unwrap_or(id)
}

/// Whether a limit is a stated distance or angle from the operation's own origin.
fn fixed(limit: Option<&Value>) -> bool {
    matches!(limit.and_then(kind), Some("at_origin" | "amount"))
}

/// Whether both ends of a span are stated distances or angles.
fn fixed_span(span: Option<&Value>) -> bool {
    let Some(span) = span else {
        return false;
    };
    match kind(span) {
        Some("symmetric") => {
            span.get("amount").is_some_and(|amount| !amount.is_null())
                && span.get("limit").is_none_or(Value::is_null)
        }
        Some("between") => fixed(span.get("start")) && fixed(span.get("end")),
        _ => false,
    }
}

/// Why the copies of seed `id` can differ from the seed, or `None` when each of them must be
/// the seed moved.
pub(super) fn differs(id: &str, plan: &Plan) -> Option<String> {
    let name = label(id, plan);
    let Some(operation) = plan
        .features
        .get(id)
        .and_then(|feature| feature.pointer("/definition/operation"))
    else {
        return Some(format!("its seed {name} is not stated"));
    };
    let body = payload(operation);
    let reason = match kind(operation) {
        Some("extrude") => {
            if !matches!(
                body.get("origin").and_then(kind),
                Some("profile_plane" | "offset")
            ) {
                Some("does not start at its sketch plane or at a distance from it")
            } else if body.get("outside").is_some_and(|outside| {
                !outside.is_null() && literal(outside).and_then(Value::as_bool) != Some(false)
            }) {
                Some("cuts away what lies outside its profile, as far as the model reaches")
            } else if !fixed_span(body.get("span")) {
                Some("ends where the model around it says, not at a stated distance")
            } else {
                None
            }
        }
        Some("revolve") if !fixed_span(body.get("span")) => {
            Some("ends where the model around it says, not at a stated angle")
        }
        Some("revolve" | "primitive") => None,
        // Material that an earlier copy removed cannot change where a hole through everything
        // ends, so it does not matter which copy is drilled first.
        Some("hole") => (!matches!(
            body.get("extent").and_then(kind),
            Some("amount" | "through_all")
        ))
        .then_some("ends where the model around it says, not at a stated depth"),
        _ => Some("is not an extrusion, a revolution, a primitive, or a hole"),
    };
    let reason = reason.or_else(|| {
        let boolean = body.pointer("/output/boolean")?;
        (kind(boolean) == Some("apply")
            && !matches!(boolean.get("op").and_then(kind), Some("join" | "cut")))
        .then_some("keeps only what it shares with the model")
    })?;
    Some(format!("its seed {name} {reason}"))
}

/// Whether every copy of every seed must be the seed moved. The first seed whose copies can
/// differ is the reason otherwise.
pub(super) fn agree(ids: &[String], plan: &Plan) -> Result<(), String> {
    match ids.iter().find_map(|id| differs(id, plan)) {
        Some(reason) => Err(refusal(&reason)),
        None => Ok(()),
    }
}

#[cfg(test)]
pub(super) mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use serde_json::{json, Value};

    use super::super::tests::{
        blind, cut, design_only, extrude, feature, feature_id, new_body, square_sketch,
    };
    use super::super::CODE_FEATURE;
    use super::*;
    use crate::Report;

    pub(crate) fn lit(value: f64) -> Value {
        json!({"kind": "literal", "value": value})
    }

    fn whole(value: u32) -> Value {
        json!({"kind": "literal", "value": value})
    }

    pub(crate) fn xyz(v: [f64; 3]) -> Value {
        json!({"x": v[0], "y": v[1], "z": v[2]})
    }

    pub(crate) fn resolved(value: Value) -> Value {
        json!({"inputs": [], "after": [], "resolved_in": {}, "resolved": value})
    }

    pub(crate) fn apply(op: &str) -> Value {
        json!({"kind": "apply", "op": {"kind": op}})
    }

    pub(crate) fn between(start: Value, end: Value) -> Value {
        json!({"kind": "between", "start": start, "end": end})
    }

    pub(crate) fn at_origin() -> Value {
        json!({"kind": "at_origin"})
    }

    /// `count` copies along x, 20 mm apart.
    pub(crate) fn rectangular(count: u32) -> Value {
        json!({"kind": "linear", "value": {"first": {
            "direction": resolved(xyz([1.0, 0.0, 0.0])),
            "run": {"increments": [], "spacing": {"kind": "pitch",
                "value": {"count": whole(count), "pitch": lit(20.0)}}}}}})
    }

    /// Three copies about the z axis through the origin, a quarter turn apart.
    pub(crate) fn circular() -> Value {
        json!({"kind": "circular", "value": {
            "axis": resolved(json!({"origin": xyz([0.0; 3]), "direction": xyz([0.0, 0.0, 1.0])})),
            "angular": {"increments": [], "spacing": {"kind": "pitch", "value": {
                "count": whole(3), "pitch": lit(std::f64::consts::FRAC_PI_2)}}}}})
    }

    pub(crate) fn pattern(method: Value, layout: Value) -> Value {
        json!({"kind": "pattern", "value": {
            "seeds": {"kind": "features", "method": method, "features": {
                "at": {"kind": "input"}, "picks": {"kind": "named", "value": [
                    {"target": {"kind": "feature_result", "value": feature_id(2)}}]}}},
            "layout": layout, "instances": {"kind": "implicit", "value": []},
            "native_options": {}, "source_settings": {}}})
    }

    pub(crate) fn adjust() -> Value {
        json!({"kind": "adjust", "value": {}})
    }

    /// The rows of a block, the seed (feature 2, of its own sketch), and a pattern of it
    /// (feature 3), and the reasons for the steps that did not project.
    fn history(seed: Value, operation: Value) -> (Vec<Value>, Vec<String>) {
        let ir = design_only(
            vec![
                feature(1, "Block", extrude(1, Some(blind(5.0)), new_body())),
                feature(2, "Pocket", seed),
                feature(3, "Pattern", operation),
            ],
            vec![square_sketch(1, 1), square_sketch(2, 2)],
            None,
        );
        let mut report = Report::default();
        let (model, _) = super::super::project(&ir, &mut report).unwrap();
        let reasons = report
            .losses()
            .iter()
            .filter(|loss| loss.code.as_deref() == Some(CODE_FEATURE))
            .map(|loss| loss.detail.clone())
            .collect();
        (model["features"].as_array().unwrap().clone(), reasons)
    }

    #[test]
    fn fixed_seeds_project_the_row_that_identical_copies_do() {
        let symmetric = json!({"kind": "symmetric", "amount": lit(4.0), "measure": "total"});
        let two_sided = between(
            json!({"kind": "amount", "value": lit(1.0)}),
            json!({"kind": "amount", "value": lit(2.0)}),
        );
        let mut offset = extrude(2, Some(blind(2.0)), cut());
        offset["value"]["origin"] = json!({"kind": "offset", "value": lit(1.0)});
        for seed in [
            extrude(2, Some(blind(2.0)), cut()),
            extrude(2, Some(symmetric), apply("join")),
            extrude(2, Some(two_sided), cut()),
            extrude(2, Some(blind(2.0)), new_body()),
            offset,
        ] {
            for layout in [rectangular(3), circular()] {
                let (adjusting, reasons) = history(seed.clone(), pattern(adjust(), layout.clone()));
                assert!(reasons.is_empty(), "{seed}: {reasons:?}");
                let (identical, _) = history(
                    seed.clone(),
                    pattern(json!({"kind": "identical"}), layout.clone()),
                );
                assert_eq!(adjusting, identical, "{seed}");
                let row = adjusting.last().unwrap();
                assert_eq!(row["definition"]["value"]["kind"], "pattern");
                assert_eq!(
                    row["definition"]["value"]["value"]["seeds"],
                    json!([{"kind": "feature", "value": feature_id(2)}])
                );
            }
        }
    }

    #[test]
    fn a_seed_that_keeps_what_it_shares_with_the_model_is_refused_by_name() {
        for layout in [rectangular(3), circular()] {
            let (rows, reasons) = history(
                extrude(2, Some(blind(2.0)), apply("intersect")),
                pattern(adjust(), layout),
            );
            assert_eq!(rows.last().unwrap()["definition"]["value"]["kind"], "native");
            assert_eq!(reasons.len(), 1);
            assert!(reasons[0].contains("adjusting pattern"), "{reasons:?}");
            assert!(
                reasons[0].contains("Pocket keeps only what it shares"),
                "{reasons:?}"
            );
        }
    }

    /// The answer for a seed of `operation`, read from the design as JSON so that operands a
    /// typed document would complete can stay out.
    fn answer(operation: Value) -> Option<String> {
        let design = json!({"scopes": [{"definition": "part", "roots": ["root"]}],
            "containers": [{"kind": "ordered", "value":
                {"id": "root", "kind": "timeline", "members": []}}]});
        let mut plan = Plan::new(&design).unwrap();
        plan.features.insert(
            "seed".into(),
            json!({"id": "seed", "name": "Seed", "definition": {"operation": operation}}),
        );
        differs("seed", &plan)
    }

    #[test]
    fn only_a_seed_that_reads_nothing_from_the_model_agrees() {
        let amount = || json!({"kind": "amount", "value": lit(2.0)});
        for operation in [
            json!({"kind": "revolve", "value": {"span": between(at_origin(), amount())}}),
            json!({"kind": "primitive", "value": {"shape": {"kind": "sphere"}}}),
            json!({"kind": "hole", "value": {"extent": amount()}}),
            json!({"kind": "hole", "value": {"extent": {"kind": "through_all"}}}),
        ] {
            assert_eq!(answer(operation.clone()), None, "{operation}");
        }
        let extrusion = |origin: &str, end: &str| {
            json!({"kind": "extrude", "value": {"origin": {"kind": origin},
                "span": between(at_origin(), json!({"kind": end})), "output": {}}})
        };
        let mut outside = extrusion("profile_plane", "amount");
        assert_eq!(answer(outside.clone()), None);
        outside["value"]["outside"] = json!({"kind": "literal", "value": true});
        for (operation, reason) in [
            (extrusion("profile_plane", "next"), "stated distance"),
            (extrusion("profile_plane", "through_all"), "stated distance"),
            (extrusion("profile_plane", "to_geometry"), "stated distance"),
            (extrusion("faces", "amount"), "sketch plane"),
            (extrusion("plane", "amount"), "sketch plane"),
            (outside, "outside its profile"),
            (
                json!({"kind": "revolve", "value":
                    {"span": between(at_origin(), json!({"kind": "next"}))}}),
                "stated angle",
            ),
            (
                json!({"kind": "hole", "value": {"extent": {"kind": "to_geometry"}}}),
                "stated depth",
            ),
            (json!({"kind": "hole", "value": {}}), "stated depth"),
            (json!({"kind": "fillet", "value": {}}), "is not an extrusion"),
            (json!({"kind": "pattern", "value": {}}), "is not an extrusion"),
        ] {
            let answer = answer(operation.clone()).unwrap();
            assert!(answer.starts_with("its seed Seed "), "{answer}");
            assert!(answer.contains(reason), "{operation}: {answer}");
        }
    }
}
