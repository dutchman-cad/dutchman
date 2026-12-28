//! Input rows for the steps whose stored input state is too large to sample whole.
//!
//! Such a step is projected without any input row first, by what the timeline and its own picks
//! say. Only one that fails that way, or keeps an operand open, gets a row with the bodies it
//! works on. A step that names a face the finished design no longer has, or leaves a pick in the
//! source's own terms, may still be written, so its row is kept only when it has that face or
//! settles that pick. A row never takes the place of an answer that a step has without it.

use std::collections::BTreeSet;

use serde_json::Value;

use super::json::{kind, rows};
use super::parameters::Binder;
use super::sketch::Sketches;
use super::states::{StateIndex, Unread};
use super::{ops, Plan};

/// What a step without an input row leaves open, the least first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Open {
    /// A pick only in the source's own terms.
    Native,
    /// A face or edge that the finished design doesn't have.
    Gone,
    /// An operand, or the whole step.
    Missing,
}

/// Reads the rows of [`Plan::large_inputs`] that are needed, or why one can't be read. `finals`
/// holds the faces and edges of the finished design.
pub(super) fn read(
    plan: &mut Plan<'_>,
    index: &StateIndex<'_>,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
    finals: &BTreeSet<&str>,
) {
    let mut needed: Vec<(String, Open)> = plan
        .large_inputs
        .iter()
        .filter_map(|id| {
            let open = if plan.body_targets.refused(id) {
                Some(Open::Missing)
            } else if plan.order.refusals.contains_key(id) {
                None
            } else {
                left_open(id, plan, sketches, binder, &|id| finals.contains(id))
            };
            Some((id.clone(), open?))
        })
        .collect();
    // The steps that stop without a row come first, so that no row another step may not keep takes
    // their room. The states build on each other: in this order few are composed twice.
    needed.sort_by_key(|(id, open)| {
        (
            *open != Open::Missing,
            index.input_visit(id),
            plan.positions.get(id).copied(),
        )
    });
    for (id, open) in needed {
        let Some(operation) = operation(&id, plan) else {
            continue;
        };
        // A Combine needs only the list of bodies, which no limit is for.
        let limited = kind(operation) != Some("combine");
        let read = if limited {
            index.picked_input(&id, operation)
        } else if let Some(mut row) = index.moved_input(&id) {
            // It names no face, so no reader may take it for the whole model.
            if let Some(fields) = row.as_object_mut() {
                let bodies = fields.get("bodies").cloned().unwrap_or_default();
                fields.insert(crate::state_parts::UNREAD_BODIES.to_owned(), bodies);
            }
            Ok(row)
        } else {
            continue;
        };
        let row = match read {
            Ok(row) => row,
            Err(why) => {
                if why == Unread::Spent && plan.short_of_rows.is_none() {
                    plan.short_of_rows = Some(if open == Open::Missing {
                        super::Need::Sure
                    } else {
                        super::Need::Possible
                    });
                }
                if open > Open::Native {
                    plan.unread_inputs.insert(id, why);
                }
                continue;
            }
        };
        let wires = plan
            .names_boolean_targets(&id)
            .then(|| index.input_wires(&id))
            .filter(|wires| !wires.is_empty());
        if let Some(wires) = wires {
            plan.input_wires.insert(id.clone(), wires);
        }
        let at = plan.input_topologies.len();
        plan.input_topologies.push(row);
        // A step can have rows of states that its picks pin beside this one.
        plan.input_topologies_by_feature
            .entry(id.clone())
            .or_default()
            .push(at);
        // A step projected before has filled it without this row.
        plan.input_index.take();
        if open < Open::Missing && !helps(&id, open, plan, sketches, binder, finals) {
            if let Some(row) = plan.input_topologies.pop().filter(|_| limited) {
                index.give_back(&row);
            }
            if let Some(places) = plan.input_topologies_by_feature.get_mut(&id) {
                places.pop();
            }
            plan.input_wires.remove(&id);
            plan.input_index.take();
            continue;
        }
        if let Some(row) = plan.input_topologies.last_mut().filter(|_| limited) {
            // Only what the row adds to the shared entries stays, and only that counts.
            index.give_back(row);
            let held = plan.parts.len();
            plan.parts.share(row);
            index.charge(row, plan.parts.since(held));
        }
        if plan.body_targets.refused(&id) {
            plan.order.refusals.remove(&id);
        }
    }
}

fn operation<'p>(id: &str, plan: &Plan<'p>) -> Option<&'p Value> {
    plan.features.get(id)?.pointer("/definition/operation")
}

/// Whether the row read last leaves less of its step `id` open than `open`. The writer finds a
/// face that a later step removed in the row, also where the projection only names it.
fn helps(
    id: &str,
    open: Open,
    plan: &Plan<'_>,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
    finals: &BTreeSet<&str>,
) -> bool {
    let held: BTreeSet<&str> = plan
        .input_topologies
        .last()
        .into_iter()
        .flat_map(|row| rows(row, "faces").chain(rows(row, "edges")))
        .filter_map(Value::as_str)
        .collect();
    let known = |id: &str| finals.contains(id) || held.contains(id);
    left_open(id, plan, sketches, binder, &known) < Some(open)
}

/// What the step `id` leaves open when it is projected with the rows there are. `known` says
/// which faces and edges can be found.
fn left_open(
    id: &str,
    plan: &Plan<'_>,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
    known: &dyn Fn(&str) -> bool,
) -> Option<Open> {
    let (normalized, _) = ops::without_no_effect_options(operation(id, plan)?);
    let built = ops::project(&normalized, id, plan, sketches, binder);
    // What this trial bound is not the step's.
    let _ = binder.take();
    match built {
        Ok((row, _)) => open_in(&row, known),
        Err(_) => Some(Open::Missing),
    }
}

/// What `row` leaves open. A face or edge is picked by a list of ids under the kind `faces`, or
/// under a key of that name beside any other kind; one that names the state it was read in needs
/// nothing more.
fn open_in(row: &Value, known: &dyn Fn(&str) -> bool) -> Option<Open> {
    let gone = |ids: Option<&Value>| {
        ids.and_then(Value::as_array)
            .is_some_and(|ids| ids.iter().filter_map(Value::as_str).any(|id| !known(id)))
    };
    let mut found = None;
    let mut open = vec![row];
    while let Some(value) = open.pop() {
        let here = match kind(value) {
            Some("unresolved" | "historical_partial") => Some(Open::Missing),
            Some("faces" | "edges") if gone(value.get("value")) => Some(Open::Gone),
            _ if value.get("state").is_none()
                && (gone(value.get("faces")) || gone(value.get("edges"))) =>
            {
                Some(Open::Gone)
            }
            Some("native") => Some(Open::Native),
            _ => None,
        };
        found = found.max(here);
        match value {
            Value::Object(fields) => open.extend(fields.values()),
            Value::Array(rows) => open.extend(rows),
            _ => {}
        }
    }
    found
}

/// `built`, with `why` for the reason where the step only misses its input row. An operand that is
/// kept open for that stays open: a later reader may still settle it.
pub(super) fn explained(built: ops::Projection, why: &str) -> ops::Projection {
    const MISSING: &str = "topology is missing";
    let (mut row, dependencies) = built.map_err(|reason| {
        if reason.contains(MISSING) {
            why.to_owned()
        } else {
            reason
        }
    })?;
    let mut open = vec![&mut row];
    while let Some(value) = open.pop() {
        match value {
            Value::Object(fields) => {
                if let Some(Value::String(reason)) = fields.get_mut("reason") {
                    if reason.contains(MISSING) {
                        why.clone_into(reason);
                    }
                }
                open.extend(fields.values_mut());
            }
            Value::Array(rows) => open.extend(rows),
            _ => {}
        }
    }
    Ok((row, dependencies))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_pick_is_open_in_every_form_that_can_name_a_face_the_design_lost() {
        let known = |id: &str| ["a", "e"].contains(&id);
        let open = |face: Value| open_in(&json!({"value": {"extent": {"face": face}}}), &known);
        let resolved = |ids: Value| {
            json!({"kind": "resolved",
                "value": {"faces": ids, "native": "design limit face"}})
        };
        for (face, expected) in [
            (json!({"kind": "faces", "value": ["a"]}), None),
            (
                json!({"kind": "faces", "value": ["a", "gone"]}),
                Some(Open::Gone),
            ),
            (resolved(json!(["a"])), None),
            (resolved(json!(["gone"])), Some(Open::Gone)),
            (json!({"kind": "resolved", "value": {"edges": ["e"]}}), None),
            (
                json!({"kind": "resolved", "value": {"edges": ["gone"]}}),
                Some(Open::Gone),
            ),
            (
                json!({"kind": "native", "value": "design limit face"}),
                Some(Open::Native),
            ),
            (json!({"kind": "unresolved"}), Some(Open::Missing)),
            (json!({"kind": "historical_partial"}), Some(Open::Missing)),
            // A row says which state it means, so it stands whatever a later step removes.
            (
                json!({"kind": "historical", "value": {"state": "s", "faces": ["gone"]}}),
                None,
            ),
        ] {
            assert_eq!(open(face.clone()), expected, "{face}");
        }
        let both = json!([{"kind": "native"}, {"kind": "unresolved"}]);
        assert_eq!(open_in(&both, &known), Some(Open::Missing));
    }

    #[test]
    fn only_a_missing_input_row_gets_the_reason_of_the_large_state() {
        let why = "it is too large";
        let failed = |reason: &str| explained(Err(reason.to_owned()), why).unwrap_err();
        assert_eq!(failed("its input topology is missing"), why);
        assert_eq!(failed("its sketch is open"), "its sketch is open");
        let row = json!({"kind": "fillet", "value": {"groups": [{"edges": {"kind": "unresolved",
            "value": {"reason": "its resolved historical input topology is missing"}}}]}});
        let (row, _) = explained(Ok((row, Vec::new())), why).unwrap();
        assert_eq!(row["value"]["groups"][0]["edges"]["value"]["reason"], why);
        assert_eq!(row["value"]["groups"][0]["edges"]["kind"], "unresolved");
    }
}
