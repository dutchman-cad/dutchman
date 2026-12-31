//! What a step refers to: the planes, axes, points and sketches its operands name.
//!
//! Every operation names such an operand the same way, as the target of a pick: the tool of a
//! split, the start and end of an extrude, a profile, a mirror plane, an axis, the plane a
//! sketch lies on and the curves projected into it. One walk over the picks therefore answers
//! for every kind of operation, also for one that isn't converted yet.

use std::collections::BTreeSet;

use serde_json::Value;

use super::json::{kind, payload, text};

/// The most nested values read of one step.
const MAX_DEPTH: usize = 64;

/// What one operand names.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Target {
    /// A feature as an object: a datum, or a feature whose result is picked.
    Feature(String),
    /// A sketch as a whole.
    Sketch(String),
    /// One region of a sketch, or its plane, axes or origin.
    SketchPart(String),
    /// One curve or point of a sketch.
    SketchEntity(String),
}

/// One operand of a step.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Reference {
    pub target: Target,
    /// The step states the result of the reference itself (a solved plane or curve), so it does
    /// not need the operand to be there.
    pub solved: bool,
}

/// What the step `feature` refers to. `sketch` is the sketch it builds, if any, and `entities`
/// that sketch's curves.
pub(crate) fn of<'v>(
    feature: &Value,
    sketch: Option<&Value>,
    entities: impl IntoIterator<Item = &'v Value>,
) -> BTreeSet<Reference> {
    let mut found = BTreeSet::new();
    let operation = feature
        .pointer("/definition/operation")
        .unwrap_or(&Value::Null);
    // The operation of a sketch step names the sketch it builds, which is no reference.
    if kind(operation) != Some("sketch") {
        // The tool of a split is read by its identity, also beside a solved plane.
        let trusts_solved = kind(operation) != Some("split");
        walk(payload(operation), false, trusts_solved, 0, &mut found);
    }
    if let Some(placement) = feature.get("placement") {
        walk(placement, false, true, 0, &mut found);
    }
    if let Some(plane) = sketch.and_then(|sketch| sketch.get("plane")) {
        walk(plane, false, true, 0, &mut found);
    }
    for entity in entities {
        let definition = entity.get("definition").unwrap_or(&Value::Null);
        if kind(definition) != Some("defined") {
            continue;
        }
        let body = payload(definition);
        let solved = body.get("solved").is_some_and(|curve| !curve.is_null());
        if let Some(form) = body.get("form") {
            walk(form, solved, true, 0, &mut found);
        }
    }
    found
}

fn walk(
    value: &Value,
    solved: bool,
    trusts_solved: bool,
    depth: usize,
    found: &mut BTreeSet<Reference>,
) {
    if depth > MAX_DEPTH {
        return;
    }
    match value {
        Value::Array(values) => {
            for value in values {
                walk(value, solved, trusts_solved, depth + 1, found);
            }
        }
        Value::Object(fields) => {
            // A construction states its result in `resolved`, a pick the entities it means.
            let solved =
                solved || (trusts_solved && fields.get("resolved").is_some_and(Value::is_object));
            for (key, value) in fields {
                match key.as_str() {
                    // A state the pick is read in, and records that have no design meaning.
                    "at" | "native" | "resolved" | "resolved_in" | "witness" | "native_options"
                    | "source_settings" => {}
                    "target" if kind(value).is_some() => {
                        if let Some(target) = target(value) {
                            found.insert(Reference { target, solved });
                        }
                    }
                    _ => walk(value, solved, trusts_solved, depth + 1, found),
                }
            }
        }
        _ => {}
    }
}

/// What a pick's target names. Entities of a body are left out: the body states them.
fn target(value: &Value) -> Option<Target> {
    let named = payload(value);
    match kind(value)? {
        "datum" => Some(Target::Feature(text(named, "feature")?.to_owned())),
        "feature" | "feature_result" => Some(Target::Feature(named.as_str()?.to_owned())),
        "sketch" => Some(Target::Sketch(named.as_str()?.to_owned())),
        "sketch_region" | "sketch_loop_region" | "sketch_frame" => {
            Some(Target::SketchPart(text(named, "sketch")?.to_owned()))
        }
        "sketch_entity" => Some(Target::SketchEntity(named.as_str()?.to_owned())),
        // A pick known only by its native name can still state what it lies in.
        "native" => match named.get("within")? {
            within if kind(within) == Some("sketch") => {
                Some(Target::Sketch(payload(within).as_str()?.to_owned()))
            }
            within if kind(within) == Some("feature") => {
                Some(Target::Feature(payload(within).as_str()?.to_owned()))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Whether the step `definition` states the result of a plane without telling whose it is: what
/// it is taken from is missing or wasn't read, or it is an origin plane of a stated container.
/// The faces of a body are where the body is, and a sketch and a datum state their own place.
pub(crate) fn takes_unread_plane(definition: &Value) -> bool {
    let operation = definition.get("operation").unwrap_or(&Value::Null);
    !matches!(
        kind(operation),
        None | Some("sketch" | "spatial_sketch" | "datum" | "native" | "unresolved")
    ) && states_unread_plane(payload(operation), 0)
}

fn states_unread_plane(value: &Value, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    match value {
        Value::Array(values) => values
            .iter()
            .any(|value| states_unread_plane(value, depth + 1)),
        Value::Object(fields) => {
            if value.pointer("/resolved/normal").is_some() {
                let mut picks = Vec::new();
                picked(fields.get("inputs").unwrap_or(&Value::Null), 0, &mut picks);
                let known = !picks.is_empty()
                    && picks.iter().all(|pick| match kind(pick) {
                        Some("native") => target(pick).is_some(),
                        Some("principal") => payload(pick)
                            .get("container")
                            .is_none_or(|container| !super::ops::stated(container)),
                        kind => kind.is_some(),
                    });
                if !known {
                    return true;
                }
            }
            fields.iter().any(|(key, value)| {
                !matches!(
                    key.as_str(),
                    "at" | "native"
                        | "resolved"
                        | "resolved_in"
                        | "witness"
                        | "native_options"
                        | "source_settings"
                ) && states_unread_plane(value, depth + 1)
            })
        }
        _ => false,
    }
}

/// The targets of the picks in the inputs of a construction.
fn picked<'v>(value: &'v Value, depth: usize, found: &mut Vec<&'v Value>) {
    if depth > MAX_DEPTH {
        return;
    }
    match value {
        Value::Array(values) => values
            .iter()
            .for_each(|value| picked(value, depth + 1, found)),
        Value::Object(fields) => {
            for (key, value) in fields {
                match key.as_str() {
                    "at" | "native" | "resolved" | "resolved_in" | "witness" => {}
                    "target" => found.push(value),
                    _ => picked(value, depth + 1, found),
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use serde_json::json;

    use super::*;

    fn picks(target: Value) -> Value {
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":target}]}})
    }

    fn plane(target: Value, resolved: bool) -> Value {
        let mut plane = json!({"inputs":[{"role":{"subject":"whole",
            "relation":{"kind":"coincident"}},
            "reference":{"kind":"picks","value":picks(target)}}],"after":[],"resolved_in":{}});
        if resolved {
            plane["resolved"] = json!({"origin":{"x":0.0,"y":0.0,"z":0.0}});
        }
        plane
    }

    fn step(kind: &str, value: Value) -> Value {
        json!({"id":"step","definition":{"operation":{"kind":kind,"value":value}}})
    }

    fn names(found: BTreeSet<Reference>) -> Vec<(String, bool)> {
        found
            .into_iter()
            .map(|reference| {
                let name = match reference.target {
                    Target::Feature(id) => format!("feature {id}"),
                    Target::Sketch(id) => format!("sketch {id}"),
                    Target::SketchPart(id) => format!("part of sketch {id}"),
                    Target::SketchEntity(id) => format!("curve {id}"),
                };
                (name, reference.solved)
            })
            .collect()
    }

    fn datum() -> Value {
        json!({"kind":"datum","value":{"feature":"plane"}})
    }

    #[test]
    fn every_kind_of_operation_names_its_planes_and_sketches() {
        let none = || std::iter::empty::<&Value>();
        let needed = |name: &str| vec![(name.to_owned(), false)];
        let mut tools = plane(datum(), false);
        tools["kind"] = json!("plane");
        for (what, step, expected) in [
            (
                "split tool",
                step("split", json!({"mode":{"kind":"by_tools","tools":tools}})),
                needed("feature plane"),
            ),
            (
                "extrude end",
                step(
                    "extrude",
                    json!({"span":{"kind":"between","start":{"kind":"at_origin"},
                        "end":{"kind":"to_plane","value":plane(datum(), false)}}}),
                ),
                needed("feature plane"),
            ),
            (
                "extrude start",
                step(
                    "extrude",
                    json!({"origin":{"kind":"plane","value":plane(datum(), false)}}),
                ),
                needed("feature plane"),
            ),
            (
                "profile",
                step(
                    "extrude",
                    json!({"profile":picks(json!({"kind":"sketch_region","value":{
                        "sketch":"layout","region":{"outer":[{"entity":"line"}],"holes":[]}}}))}),
                ),
                needed("part of sketch layout"),
            ),
            (
                "mirror plane",
                step("mirror", json!({"plane":plane(datum(), false)})),
                needed("feature plane"),
            ),
            (
                "axis",
                step(
                    "revolve",
                    json!({"axis":plane(json!({"kind":"sketch_entity","value":"line"}), false)}),
                ),
                needed("curve line"),
            ),
            (
                "sketch frame",
                step(
                    "revolve",
                    json!({"axis":plane(json!({"kind":"sketch_frame",
                        "value":{"sketch":"layout","entity":"x_axis"}}), false)}),
                ),
                needed("part of sketch layout"),
            ),
        ] {
            assert_eq!(names(of(&step, None, none())), expected, "{what}");
        }
    }

    #[test]
    fn a_sketch_refers_to_its_plane_and_to_what_is_projected_into_it() {
        let step = step("sketch", json!("own"));
        let sketch = |resolved| {
            let mut plane = plane(datum(), resolved);
            plane["kind"] = json!("placed");
            json!({"id":"own","plane":plane})
        };
        let projected = |solved: bool| {
            let mut value = json!({"form":{"kind":"derived","value":{"mode":{"kind":"project"},
                "source":picks(json!({"kind":"sketch_entity","value":"line"}))}}});
            if solved {
                value["solved"] = json!({"kind":"point","value":{"u":0.0,"v":0.0}});
            }
            json!({"definition":{"kind":"defined","value":value}})
        };
        for solved in [false, true] {
            let entity = projected(solved);
            assert_eq!(
                names(of(&step, Some(&sketch(solved)), [&entity])),
                [
                    ("feature plane".to_owned(), solved),
                    ("curve line".to_owned(), solved)
                ]
            );
        }
    }

    #[test]
    fn a_solved_plane_is_enough_except_for_a_split() {
        let extrude = step(
            "extrude",
            json!({"span":{"end":{"kind":"to_plane","value":plane(datum(), true)}}}),
        );
        let split = step("split", json!({"mode":{"tools":plane(datum(), true)}}));
        let none = || std::iter::empty::<&Value>();
        assert_eq!(
            names(of(&extrude, None, none())),
            [("feature plane".to_owned(), true)]
        );
        assert_eq!(
            names(of(&split, None, none())),
            [("feature plane".to_owned(), false)]
        );
    }

    #[test]
    fn positions_bodies_and_records_are_no_references() {
        let mut selection = picks(json!({"kind":"entity","value":{"kind":"generated",
            "value":{"target":datum()}}}));
        selection["at"] = json!({"kind":"pinned","value":{"kind":"after",
            "value":{"kind":"feature","value":"earlier"}}});
        let step = step(
            "fillet",
            json!({"edges":selection,"native_options":{"x":{"target":datum()}}}),
        );
        assert!(of(&step, None, std::iter::empty::<&Value>()).is_empty());
    }
}
