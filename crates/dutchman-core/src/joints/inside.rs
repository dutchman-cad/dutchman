//! Finds the part a Fusion joint names by its key inside another component.
//!
//! A joint names a nested part by the occurrences that hold it, outermost first. cadmpeg turns
//! each key into the occurrence it names by way of that occurrence's one parent. A component
//! placed more than once owns its parts once, for all of its placements, so a part in it has no
//! one parent, and its key stays a native step. The component's definition still lists the part,
//! and the steps before it say which placement is meant.
use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::{ReadView, MAX_PATH, MAX_ROWS};

/// The field of a joint row's operand that names the component whose origin it is, when the
/// joint is that component's own.
pub(crate) const ORIGIN_OF: &str = "origin_of";

/// The field of a native step that says why no part was found for it.
pub(super) const UNMATCHED: &str = "unmatched";

const NOTHING: &str =
    "it joins a part inside another component, and no part there has the key the file gives";
const SEVERAL: &str =
    "it joins a part inside another component, and more than one part there has the key the file \
     gives, so it can't tell which is meant";

/// The parts each component holds, with the key its placement record gives each.
pub(super) struct Parts<'a> {
    definitions: BTreeMap<&'a str, &'a Value>,
    occurrences: BTreeMap<&'a str, &'a Value>,
    /// The occurrence key of each placement record, by the record's id.
    records: BTreeMap<&'a str, &'a str>,
}

enum Found<'a> {
    One(&'a str),
    Several,
    Nothing,
    /// The component's contents aren't in the file.
    Elsewhere,
}

impl<'a> Parts<'a> {
    pub(super) fn new(
        view: &'a ReadView,
        definitions: &'a [Value],
        occurrences: &BTreeMap<&'a str, &'a Value>,
    ) -> Self {
        // The records cadmpeg reads a placement's native key from.
        let records = [
            ("design_component_occurrences", "/occurrence_guid"),
            ("xref_references", "/placement_source/occurrence_guid"),
            (
                "design_parameter_scopes",
                "/component_insert_construction/occurrence_key",
            ),
        ]
        .into_iter()
        .flat_map(|(arena, key)| {
            view.document()
                .pointer(&format!("/native/f3d/{arena}"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(move |row| {
                    Some((row.get("id")?.as_str()?, row.pointer(key)?.as_str()?))
                })
        })
        .collect();
        Self {
            definitions: definitions
                .iter()
                .filter_map(|row| Some((row.get("id")?.as_str()?, row)))
                .collect(),
            occurrences: occurrences.clone(),
            records,
        }
    }

    /// The part with `key` inside the component that `holder` places.
    fn find(&self, holder: &str, key: &str) -> Found<'a> {
        let Some(definition) = self.placed_by(holder) else {
            return Found::Elsewhere;
        };
        if definition.pointer("/storage/kind").and_then(Value::as_str) == Some("external") {
            return Found::Elsewhere;
        }
        let mut named = self
            .held(definition)
            .into_iter()
            .filter(|id| self.names(id, key));
        match (named.next(), named.next()) {
            (Some(id), None) => Found::One(id),
            (Some(_), Some(_)) => Found::Several,
            (None, _) => Found::Nothing,
        }
    }

    /// The component an occurrence places.
    fn placed_by(&self, occurrence: &str) -> Option<&'a Value> {
        self.occurrences
            .get(occurrence)
            .and_then(|row| row.get("prototype"))
            .and_then(Value::as_str)
            .and_then(|id| self.definitions.get(id))
            .copied()
    }

    /// The occurrences a component holds. A path never names the root component of an inserted
    /// design, so what that one holds counts as the design's.
    fn held(&self, definition: &'a Value) -> Vec<&'a str> {
        let mut out = Vec::new();
        let mut open = vec![definition];
        for _ in 0..MAX_PATH {
            let Some(at) = open.pop() else {
                break;
            };
            for id in at
                .get("occurrences")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                match self.placed_by(id).filter(|_| is_root(id)) {
                    Some(root) => open.push(root),
                    None => out.push(id),
                }
            }
        }
        out
    }

    /// Whether `key` is the last segment of an occurrence's identity or its native key, as
    /// cadmpeg compares them.
    fn names(&self, occurrence: &str, key: &str) -> bool {
        occurrence
            .rsplit(['#', ':'])
            .next()
            .is_some_and(|own| own.eq_ignore_ascii_case(key))
            || self
                .occurrences
                .get(occurrence)
                .and_then(|row| row.get("native_ref"))
                .and_then(Value::as_str)
                .and_then(|record| self.records.get(record))
                .is_some_and(|own| own.eq_ignore_ascii_case(key))
    }

    /// `path` with the occurrence each native step names in its place. The first step that names
    /// no one part stays, with the reason in [`UNMATCHED`].
    fn resolved(&self, path: &[Value]) -> Vec<Value> {
        let mut out: Vec<Value> = Vec::with_capacity(path.len());
        for (index, step) in path.iter().enumerate() {
            let Some(key) = native_key(step) else {
                out.push(step.clone());
                continue;
            };
            let holder = out.last().and_then(occurrence);
            let reason = match holder.map(|holder| self.find(holder, key)) {
                Some(Found::One(id)) => {
                    out.push(json!({"occurrence": {"kind": "occurrence", "value": id}}));
                    continue;
                }
                Some(Found::Several) => Some(SEVERAL),
                Some(Found::Nothing) => Some(NOTHING),
                Some(Found::Elsewhere) | None => None,
            };
            let mut left = step.clone();
            if let (Some(reason), Some(fields)) = (reason, left.as_object_mut()) {
                fields.insert(UNMATCHED.to_owned(), json!(reason));
            }
            out.push(left);
            out.extend(path.iter().skip(index + 1).cloned());
            break;
        }
        out
    }

    /// `feature` with every joint path in `paths` (from [`keyed_paths`]) resolved.
    pub(super) fn resolve(&self, feature: &Value, paths: &[String]) -> Value {
        let mut feature = feature.clone();
        for pointer in paths {
            if let Some(path) = feature.pointer_mut(pointer).and_then(Value::as_array_mut) {
                *path = self.resolved(path);
            }
        }
        feature
    }
}

/// Whether an occurrence is the one cadmpeg gives the root component of a design.
fn is_root(occurrence: &str) -> bool {
    occurrence.split_once('#').is_some_and(|(_, key)| {
        key.starts_with("root-") || (key.starts_with("stream") && key.contains(":root-"))
    })
}

/// The occurrence a step names.
fn occurrence(step: &Value) -> Option<&str> {
    let named = step.get("occurrence")?;
    (named.get("kind")?.as_str()? == "occurrence")
        .then(|| named.get("value"))
        .flatten()?
        .as_str()
}

/// The key of a step that names a Fusion occurrence natively.
fn native_key(step: &Value) -> Option<&str> {
    let named = step.get("occurrence")?;
    if named.get("kind")?.as_str()? != "native" {
        return None;
    }
    let name = named.get("value")?;
    if name.get("codec")?.as_str()? != "f3d" || name.pointer("/value/kind")?.as_str()? != "text" {
        return None;
    }
    name.pointer("/value/value")?.as_str()
}

/// Where a joint or placement feature states its joints, as pointers into the feature, in the
/// order of the rows they give.
fn stated_joints(feature: &Value) -> Vec<String> {
    let operation = "/definition/operation";
    match feature
        .pointer(&format!("{operation}/kind"))
        .and_then(Value::as_str)
    {
        Some("joint") => vec![format!("{operation}/value")],
        Some("place") => {
            let constraints = format!("{operation}/value/constraints");
            let count = feature
                .pointer(&constraints)
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            (0..count.min(MAX_ROWS))
                .map(|number| format!("{constraints}/{number}"))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Where the joint at `joint` states what one of its sides picks.
fn pick_of(joint: &str, side: usize) -> String {
    format!("{joint}/connectors/{side}/inputs/0/reference/value/picks/value/0")
}

/// Marks each side of `rows`, the rows `feature` gave, that is the origin of `owner`, the
/// component whose joint it is. cadmpeg states no path for a pick in the owning component
/// itself, as for one in the design. A component the design places nowhere is the design.
pub(super) fn mark_own_origins(
    feature: &Value,
    owner: &str,
    occurrences: &BTreeMap<&str, &Value>,
    rows: &mut [Value],
) {
    let joints = stated_joints(feature);
    if joints.is_empty()
        || !occurrences
            .values()
            .any(|row| row.get("prototype").and_then(Value::as_str) == Some(owner))
    {
        return;
    }
    for (joint, row) in joints.iter().zip(rows) {
        for side in [0, 1] {
            let own = feature.pointer(&pick_of(joint, side)).is_some_and(|pick| {
                match pick.get("context") {
                    None | Some(Value::Null) => true,
                    Some(context) => {
                        context.get("kind").and_then(Value::as_str) == Some("occurrence")
                            && context
                                .get("value")
                                .and_then(Value::as_array)
                                .is_some_and(Vec::is_empty)
                    }
                }
            });
            let operand = row
                .pointer_mut(&format!("/operands/value/connectors/{side}/operand"))
                .and_then(Value::as_object_mut);
            if let (true, Some(operand)) = (own, operand) {
                operand.insert(ORIGIN_OF.to_owned(), json!(owner));
            }
        }
    }
}

/// Where a joint or placement feature states a path with a native key in it, as pointers into
/// the feature. Most features have none.
pub(super) fn keyed_paths(feature: &Value) -> Vec<String> {
    stated_joints(feature)
        .iter()
        .flat_map(|joint| [0, 1].map(|side| format!("{}/context/value", pick_of(joint, side))))
        .filter(|pointer| {
            feature
                .pointer(pointer)
                .and_then(Value::as_array)
                .is_some_and(|path| {
                    path.len() <= MAX_PATH && path.iter().any(|step| native_key(step).is_some())
                })
        })
        .collect()
}
