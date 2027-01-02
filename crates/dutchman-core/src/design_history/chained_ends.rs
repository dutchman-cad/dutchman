//! Fusion extrude ends at a picked face and the faces that adjoin it.

use serde_json::{json, Value};

use super::json::{kind, payload, text};

/// Set to true on a step whose end was restated here. Nothing in the design says that the faces
/// beside the picked one play no part, so only a comparison with stored bodies can prove the step.
const MARK: &str = "neighbors_left_out";

/// Restates each such end of a Fusion extrude as an end at the picked face, and marks the step.
///
/// The faces beside the pick matter only where the profile passes its bounds. The decoder
/// reports its reading of this option as assumed, and that note stays in the report.
pub(crate) fn settle(design: &mut Value) {
    let Some(features) = design.get_mut("features").and_then(Value::as_array_mut) else {
        return;
    };
    for feature in features {
        if !text(feature, "id").is_some_and(|id| id.starts_with("f3d:")) {
            continue;
        }
        let Some(operation) = feature.pointer_mut("/definition/operation") else {
            continue;
        };
        if kind(operation) != Some("extrude") {
            continue;
        }
        let Some(span) = operation.pointer_mut("/value/span") else {
            continue;
        };
        if kind(span) != Some("between") {
            continue;
        }
        let mut restated = false;
        for side in ["start", "end"] {
            let limit = span.get_mut(side);
            if let Some(limit) = limit.filter(|limit| kind(limit) == Some("to_geometry")) {
                if let Some(picks) = limit.pointer_mut("/value/target/picks") {
                    if let Some(picked) = picked_alone(picks) {
                        *picks = picked;
                        restated = true;
                    }
                }
            }
        }
        if let Some(fields) = feature.as_object_mut().filter(|_| restated) {
            fields.insert(MARK.to_owned(), Value::Bool(true));
        }
    }
}

/// The picks of a rule that takes explicit picks and the faces connected to them, without the
/// connected ones. `None` for every other rule, and for one that limits the connection.
pub(crate) fn picked_alone(picks: &Value) -> Option<Value> {
    if kind(picks) != Some("rule") {
        return None;
    }
    let rule = payload(picks);
    let nothing = |field: &str| {
        rule.get(field)
            .is_none_or(|v| v.is_null() || v.as_array().is_some_and(Vec::is_empty))
    };
    if !nothing("excluded") || rule.get("resolved").is_some_and(|v| !v.is_null()) {
        return None;
    }
    let [term] = rule.get("terms")?.as_array()?.as_slice() else {
        return None;
    };
    let connected = term.get("propagation")?;
    let limits = connected.get("value").and_then(Value::as_object);
    if kind(connected) != Some("connected")
        || limits.is_some_and(|limits| limits.values().any(|limit| !limit.is_null()))
        || term.get("rule").and_then(kind) != Some("explicit")
    {
        return None;
    }
    let seeds = term.get("seeds")?.as_array()?;
    (!seeds.is_empty()).then(|| json!({"kind": "named", "value": seeds}))
}

/// The picks of a limit that names its faces, or that takes one with the faces connected to it.
pub(crate) fn named(picks: &Value) -> Option<Vec<&Value>> {
    let seeds = if picked_alone(picks).is_some() {
        picks.pointer("/value/terms/0/seeds")
    } else {
        picks.get("value")
    };
    Some(seeds?.as_array()?.iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::selection::{Ordered, Picks};

    fn seeds() -> Value {
        json!([{"target": {"kind": "native", "value": {}},
            "native": {"codec": "synthetic", "value": {"kind": "text", "value": "face"}}}])
    }

    fn rule() -> Value {
        json!({"kind": "rule", "value": {"terms": [{"rule": {"kind": "explicit"},
            "seeds": seeds(), "propagation": {"kind": "connected", "value": {}}}],
            "excluded": []}})
    }

    fn design(id: &str, operation: &str, side: &str, picks: &Value) -> Value {
        let mut span = json!({"kind": "between", "start": {"kind": "at_origin"},
            "end": {"kind": "at_origin"}});
        span[side] = json!({"kind": "to_geometry", "value": {"target":
            {"at": {"kind": "input"}, "picks": picks}, "offset": {"kind": "translated"}}});
        json!({"features": [{"id": id, "definition": {"operation":
            {"kind": operation, "value": {"span": span}}}}]})
    }

    #[test]
    fn an_end_at_a_face_and_its_neighbors_is_an_end_at_the_face() {
        let named = json!({"kind": "named", "value": seeds()});
        for side in ["start", "end"] {
            let mut read = design("f3d:a", "extrude", side, &rule());
            settle(&mut read);
            let mut stated = design("f3d:a", "extrude", side, &named);
            stated["features"][0][MARK] = json!(true);
            assert_eq!(read, stated);
        }
    }

    #[test]
    fn every_other_rule_step_and_source_stays_as_stated() {
        let changed = |change: &dyn Fn(&mut Value)| {
            let mut picks = rule();
            change(&mut picks);
            design("f3d:a", "extrude", "end", &picks)
        };
        for stated in [
            design("inventor:a", "extrude", "end", &rule()),
            design("f3d:a", "revolve", "end", &rule()),
            changed(&|p| p["value"]["excluded"] = seeds()),
            changed(&|p| p["value"]["resolved"] = seeds()),
            changed(&|p| p["value"]["terms"][0]["rule"]["kind"] = json!("all")),
            changed(&|p| p["value"]["terms"][0]["propagation"] = json!({"kind": "minimal"})),
            changed(&|p| p["value"]["terms"][0]["propagation"]["value"]["gap"] = json!(1.0)),
            changed(&|p| p["value"]["terms"][0]["seeds"] = json!([])),
            changed(&|p| {
                let term = p["value"]["terms"][0].clone();
                p["value"]["terms"] = json!([term, term]);
            }),
            json!({"features": [{"id": "f3d:a"}]}),
            json!({}),
        ] {
            let mut read = stated.clone();
            settle(&mut read);
            assert_eq!(read, stated);
        }
    }

    #[test]
    fn the_history_and_the_design_beside_it_state_the_same_end() {
        use crate::design_history::tests as design;
        let span = json!({"kind": "between", "start": {"kind": "at_origin"},
            "end": {"kind": "to_geometry", "value": {"target":
                {"at": {"kind": "input"}, "picks": rule()}}}});
        let ir = design::design_only(
            vec![design::feature(
                1,
                "Extrude",
                design::extrude(1, Some(span), design::new_body()),
            )],
            vec![design::square_sketch(1, 1)],
            None,
        );
        let step = "f3d:design:feature#1";
        let wire = serde_json::to_string(&ir).unwrap();
        assert!(wire.contains("connected"));
        let ir = crate::ir_wire::from_str(&wire.replace(&design::feature_id(1), step)).unwrap();
        let read = crate::design_history::history_design(&ir).unwrap();
        let shown = crate::ir_wire::with_rows(&ir, None).unwrap();
        for design in [&read, &shown["design"]] {
            let row = &design["features"][0];
            assert_eq!(row["id"], step);
            let end = &row["definition"]["operation"]["value"]["span"]["end"];
            assert_eq!(end["value"]["target"]["picks"]["kind"], "named");
            assert_eq!(row[MARK], true);
        }
    }

    /// The forms above are the ones the reader's own types write.
    #[test]
    fn the_reader_writes_the_rule_in_this_form() {
        let typed: Picks<Ordered> = serde_json::from_value(rule()).unwrap();
        let written = serde_json::to_value(&typed).unwrap();
        let named = picked_alone(&written).unwrap();
        assert!(matches!(
            serde_json::from_value(named).unwrap(),
            Picks::<Ordered>::Named(_)
        ));
    }
}
