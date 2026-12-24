//! Patterns whose copies are built against the model where each of them lands: the Adjust
//! compute option of Fusion's rectangular and circular patterns.
//!
//! SolidCraft's pattern moves a seed's finished tool to every copy, and drills a hole again at
//! each. That is the same result when nothing about the seed's shape is read from the model
//! around it, so such a pattern is projected like one whose copies are identical. The copies of
//! the other seeds are built one by one, in `adjust_copies`.

use serde_json::Value;

use super::json::{kind, literal, payload, text, vector};
use super::landing::{dot, parallel, unit};
use super::Plan;

/// What every refusal of this module starts with.
const ADJUSTING: &str = "its copies are rebuilt against the model (an adjusting pattern)";
/// How far (as a cosine) a step may be from square to a hole's direction and still be square.
const SQUARE: f64 = 1e-9;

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

/// Whether an extrude also cuts away what lies outside its profile.
pub(super) fn cuts_outside(extrude: &Value) -> bool {
    extrude.get("outside").is_some_and(|outside| {
        !outside.is_null() && literal(outside).and_then(Value::as_bool) != Some(false)
    })
}

/// Whether a hole states where each of its positions is. A position on an axis alone is where
/// that axis meets the model.
fn placed(hole: &Value) -> bool {
    let Some(positions) = hole
        .get("positions")
        .filter(|positions| kind(positions) == Some("placed"))
    else {
        return true;
    };
    payload(positions)
        .as_array()
        .is_some_and(|rows| rows.iter().all(|row| row.get("resolved").is_some()))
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
            } else if cuts_outside(body) {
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
        Some("hole") => {
            if !matches!(
                body.get("extent").and_then(kind),
                Some("amount" | "through_all")
            ) {
                Some("ends where the model around it says, not at a stated depth")
            } else if !placed(body) {
                Some("starts where the model around it says, not at a stated point")
            } else {
                None
            }
        }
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

/// Whether the copies of every hole that starts on a face or plane start on that same plane,
/// as `layout` places them. A copy that leaves it would start wherever the model is there.
pub(super) fn starts_stay(ids: &[String], layout: &Value, plan: &Plan) -> Result<(), String> {
    for id in ids {
        let Some(hole) = plan
            .features
            .get(id)
            .and_then(|feature| feature.pointer("/definition/operation"))
            .filter(|operation| kind(operation) == Some("hole"))
            .map(payload)
        else {
            continue;
        };
        let Some(start) = hole.get("start").filter(|start| !start.is_null()) else {
            continue;
        };
        let name = label(id, plan);
        if curved(start, id, plan) {
            return Err(refusal(&format!(
                "its seed {name} starts on a face that isn't flat"
            )));
        }
        // A hole is drilled square to the face it starts on.
        let along = hole
            .pointer("/direction/resolved")
            .and_then(vector)
            .and_then(unit)
            .ok_or_else(|| {
                refusal(&format!(
                    "its seed {name} starts on a face and doesn't state its drilling direction"
                ))
            })?;
        if !keeps_plane(layout, along) {
            return Err(refusal(&format!(
                "its seed {name} starts on a face that its copies would leave"
            )));
        }
    }
    Ok(())
}

/// Whether the model stored before seed `id` shows a face of `start` that isn't flat.
fn curved(start: &Value, id: &str, plan: &Plan) -> bool {
    let Some(faces) = super::hole::resolved_faces(start) else {
        return false;
    };
    plan.input_topologies
        .iter()
        .filter(|state| text(state, "input_of") == Some(id))
        .filter_map(|state| state.get("face_geometry").and_then(Value::as_array))
        .flatten()
        .filter(|row| text(row, "face").is_some_and(|face| faces.iter().any(|id| id == face)))
        .any(|row| row.get("surface").and_then(kind) != Some("plane"))
}

/// Whether every step of a projected layout moves within a plane square to `along`.
fn keeps_plane(layout: &Value, along: [f64; 3]) -> bool {
    // The direction of a single instance moves nothing.
    let square = |run: &Value| {
        run.get("count").and_then(Value::as_u64) == Some(1)
            || run
                .get("direction")
                .and_then(vector)
                .and_then(unit)
                .is_some_and(|direction| dot(direction, along).abs() <= SQUARE)
    };
    match kind(layout) {
        Some("linear" | "linear_offsets") => {
            square(layout)
                && layout
                    .get("second")
                    .is_none_or(|second| second.is_null() || square(second))
        }
        Some("circular" | "circular_angles") => layout
            .get("axis_dir")
            .and_then(vector)
            .and_then(unit)
            .is_some_and(|axis| parallel(axis, along)),
        _ => false,
    }
}

#[cfg(test)]
pub(super) mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use serde_json::{json, Value};

    use super::super::tests::{
        blind, cut, design_only, extrude, feature, feature_id, new_body, square_sketch,
    };
    use super::super::parameters::Binder;
    use super::super::sketch::Sketches;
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
    fn a_hole_that_starts_on_a_face_agrees_only_where_its_copies_stay_on_it() {
        let design = json!({"scopes": [{"definition": "part", "roots": ["root"]}],
            "containers": [{"kind": "ordered", "value":
                {"id": "root", "kind": "timeline", "members": []}}]});
        let start = json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [
            {"target": {"kind": "native", "value": "synthetic"},
                "resolved": [{"kind": "face", "value": "top"}]}]}});
        let hole = json!({"extent": {"kind": "through_all"}, "start": start,
            "direction": resolved(xyz([0.0, 0.0, -1.0]))});
        let check = |hole: &Value, surface: &str, layout: &Value| {
            let mut plan = Plan::new(&design).unwrap();
            plan.features.insert(
                "seed".into(),
                json!({"id": "seed", "name": "Seed",
                    "definition": {"operation": {"kind": "hole", "value": hole}}}),
            );
            plan.input_topologies = vec![json!({"input_of": "seed",
                "face_geometry": [{"face": "top", "surface": {"kind": surface}}]})];
            starts_stay(&["seed".to_owned()], layout, &plan)
        };
        let row = |v: [f64; 3]| json!({"kind": "linear", "direction": xyz(v)});
        let about = |v: [f64; 3]| json!({"kind": "circular", "axis_dir": xyz(v)});
        let mut grid = row([1.0, 0.0, 0.0]);
        grid["second"] = json!({"direction": xyz([0.6, 0.8, 0.0])});
        let mut single = grid.clone();
        single["second"] = json!({"direction": xyz([0.0, 0.0, 1.0]), "count": 1});
        for layout in [
            &grid,
            &single,
            &row([0.0, 2.0, 0.0]),
            &about([0.0, 0.0, 1.0]),
        ] {
            assert_eq!(check(&hole, "plane", layout), Ok(()), "{layout}");
        }
        grid["second"] = json!({"direction": xyz([0.0, 0.0, 1.0])});
        for layout in [
            &grid,
            &row([0.0, 0.6, 0.8]),
            &about([1.0, 0.0, 0.0]),
            &json!({"kind": "curve_driven"}),
        ] {
            let refused = check(&hole, "plane", layout).unwrap_err();
            assert!(refused.contains("that its copies would leave"), "{refused}");
        }
        let flat = row([1.0, 0.0, 0.0]);
        let refused = check(&hole, "cylinder", &flat).unwrap_err();
        assert!(refused.contains("isn't flat"), "{refused}");
        let mut undirected = hole.clone();
        undirected.as_object_mut().unwrap().remove("direction");
        let refused = check(&undirected, "plane", &flat).unwrap_err();
        assert!(refused.contains("drilling direction"), "{refused}");
        // Without a start, the tool is only moved.
        undirected.as_object_mut().unwrap().remove("start");
        assert_eq!(check(&undirected, "plane", &row([0.0, 0.0, 1.0])), Ok(()));
    }

    #[test]
    fn a_pattern_row_is_refused_where_a_hole_would_leave_its_start_face() {
        let ir = design_only(
            vec![
                feature(1, "Block", extrude(1, Some(blind(5.0)), new_body())),
                feature(2, "Pocket", extrude(2, Some(blind(2.0)), cut())),
                feature(3, "Pattern", pattern(adjust(), rectangular(3))),
            ],
            vec![square_sketch(1, 1), square_sketch(2, 2)],
            None,
        );
        let project = |method: Value, drill: [f64; 3]| {
            let mut design = serde_json::to_value(&ir.design).unwrap();
            for row in design["features"].as_array_mut().unwrap() {
                if row["id"] == json!(feature_id(2)) {
                    row["definition"]["operation"] = json!({"kind": "hole", "value": {
                        "extent": {"kind": "through_all"},
                        "start": {"at": {"kind": "input"}, "picks": {"kind": "unread"}},
                        "direction": resolved(xyz(drill))}});
                }
            }
            let plan = Plan::new(&design).unwrap();
            super::super::pattern::project(
                &pattern(method, rectangular(3))["value"],
                &feature_id(3),
                &plan,
                &Sketches::new(&design),
                &Binder::new(&design),
            )
        };
        // The copies step along x.
        assert!(project(adjust(), [0.0, 0.0, -1.0]).is_ok());
        let refused = project(adjust(), [1.0, 0.0, 0.0]).unwrap_err();
        assert!(refused.contains("adjusting pattern"), "{refused}");
        assert!(refused.contains("would leave"), "{refused}");
        assert!(project(json!({"kind": "identical"}), [1.0, 0.0, 0.0]).is_ok());
    }

    #[test]
    fn only_a_seed_that_reads_nothing_from_the_model_agrees() {
        let amount = || json!({"kind": "amount", "value": lit(2.0)});
        for operation in [
            json!({"kind": "revolve", "value": {"span": between(at_origin(), amount())}}),
            json!({"kind": "primitive", "value": {"shape": {"kind": "sphere"}}}),
            json!({"kind": "hole", "value": {"extent": amount()}}),
            json!({"kind": "hole", "value": {"extent": {"kind": "through_all"}}}),
            json!({"kind": "hole", "value": {"extent": amount(),
                "positions": {"kind": "placed", "value": [resolved(xyz([1.0, 2.0, 3.0]))]}}}),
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
            (
                json!({"kind": "hole", "value": {"extent": amount(), "positions":
                    {"kind": "placed", "value": [{"inputs": [], "after": []}]}}}),
                "stated point",
            ),
            (json!({"kind": "fillet", "value": {}}), "is not an extrusion"),
            (json!({"kind": "pattern", "value": {}}), "is not an extrusion"),
        ] {
            let answer = answer(operation.clone()).unwrap();
            assert!(answer.starts_with("its seed Seed "), "{answer}");
            assert!(answer.contains(reason), "{operation}: {answer}");
        }
    }
}
