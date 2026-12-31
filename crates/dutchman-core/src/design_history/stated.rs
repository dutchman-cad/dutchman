//! What the design states about a feature that cannot be projected whole.
//!
//! One pick the source leaves unread stops a feature: its row stays `native`, so no mapper can
//! build a step from it. The feature's kind and the values the design does state are kept here
//! instead, beside the rows and keyed by feature id. Nothing here is ever written to a row: a
//! reader that searches rows for the ids they use must not find those of an incomplete feature.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::json::{kind, payload, text, vector};
use super::parameters::Binder;

/// The value of a selection, or of one of its picks, the source does not resolve.
const UNREAD: &str = "unread";

/// The most values kept for one feature.
const MAX_VALUES: usize = 256;
/// The most picks kept for one selection.
const MAX_PICKS: usize = 64;
/// The longest text kept, in bytes.
const MAX_TEXT: usize = 256;
/// The deepest operand read.
const MAX_DEPTH: usize = 32;

/// Fields that hold a reader's own notes, never an operand of the operation.
const NOTES: [&str; 5] = [
    "native",
    "native_options",
    "resolved_in",
    "source_settings",
    "witness",
];

/// The kind and values the design states for a feature with an operand that was not read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatedFeature {
    /// The kind of operation the design states (`fillet`, `extrude`, …).
    pub kind: String,
    /// Why the feature was not projected. `None` when its row was projected without the operand,
    /// so the mapper decides what is missing and gives its own reason.
    pub reason: Option<String>,
    /// Each stated value by its place in the operation (`sets.0.section.size.radius`): a number
    /// in millimeters or radians, a flag, a word, or the ids a selection picks.
    pub values: BTreeMap<String, Value>,
    /// Whether some values were left out, because there are too many or one is too long.
    pub truncated: bool,
}

impl StatedFeature {
    /// `operation`'s kind, and no values yet. `None` when its kind is not stated.
    pub(super) fn of(operation: &Value, reason: Option<&str>) -> Option<Self> {
        let kind = kind(operation)
            .filter(|kind| !matches!(*kind, "native" | "unresolved") && kind.len() <= MAX_TEXT)?;
        Some(Self {
            kind: kind.to_owned(),
            reason: reason.map(str::to_owned),
            ..Self::default()
        })
    }

    /// Reads the values `operation` states. A dimension bound to a parameter with no resolved
    /// value states none.
    pub(super) fn read(&mut self, operation: &Value, binder: &Binder<'_>) {
        self.walk("", payload(operation), binder, 0);
    }

    fn keep(&mut self, path: &str, value: Value) {
        if path.is_empty() || value.is_null() {
            return;
        }
        let long = value.as_str().is_some_and(|word| word.len() > MAX_TEXT);
        if long || self.values.len() >= MAX_VALUES {
            self.truncated = true;
            return;
        }
        self.values.insert(path.to_owned(), value);
    }

    fn walk(&mut self, path: &str, value: &Value, binder: &Binder<'_>, depth: usize) {
        if depth >= MAX_DEPTH || self.values.len() >= MAX_VALUES {
            self.truncated = true;
            return;
        }
        let depth = depth.saturating_add(1);
        match value {
            Value::Object(fields) => {
                if let Some(picks) = selection(value) {
                    let picked = self.picked(picks);
                    self.keep(path, picked);
                    return;
                }
                if fields.len() == 3 {
                    if let Some(point) = vector(value) {
                        self.keep(path, json!(point));
                        return;
                    }
                }
                let tag = kind(value);
                match tag {
                    Some("literal") => {
                        if let Some(literal) = fields.get("value") {
                            self.walk(path, literal, binder, depth);
                        }
                        return;
                    }
                    Some("parameter" | "negated") => {
                        if let Ok(number) = binder.number(value) {
                            self.keep(path, json!(number));
                        }
                        return;
                    }
                    Some(tag) => match fields.get("value") {
                        Some(inner) => self.walk(&join(path, tag), inner, binder, depth),
                        None => self.keep(path, json!(tag)),
                    },
                    None => {}
                }
                for (key, field) in fields {
                    if NOTES.contains(&key.as_str())
                        || (tag.is_some() && matches!(key.as_str(), "kind" | "value"))
                    {
                        continue;
                    }
                    self.walk(&join(path, key), field, binder, depth);
                }
            }
            Value::Array(rows) => {
                for (index, row) in rows.iter().enumerate() {
                    if self.values.len() >= MAX_VALUES {
                        self.truncated = true;
                        return;
                    }
                    self.walk(&join(path, &index.to_string()), row, binder, depth);
                }
            }
            scalar => self.keep(path, scalar.clone()),
        }
    }

    /// The ids `picks` resolves to, or [`UNREAD`].
    fn picked(&mut self, picks: &Value) -> Value {
        let Some(rows) = pick_rows(picks) else {
            return json!(UNREAD);
        };
        let ids: Vec<Value> = rows
            .iter()
            .take(MAX_PICKS)
            .flat_map(named)
            .take(MAX_PICKS.saturating_add(1))
            .collect();
        self.truncated |= rows.len() > MAX_PICKS || ids.len() > MAX_PICKS;
        Value::Array(ids.into_iter().take(MAX_PICKS).collect())
    }
}

/// The picks a selection names, or those its rule resolved to. `None` when it states neither.
fn pick_rows(picks: &Value) -> Option<&Vec<Value>> {
    match kind(picks) {
        Some("named") => payload(picks).as_array(),
        Some("rule") => payload(picks).get("resolved").and_then(Value::as_array),
        _ => None,
    }
}

/// The picks of a selection.
fn selection(value: &Value) -> Option<&Value> {
    value.get("at")?;
    value.get("picks")
}

/// What one pick resolves to: its resolved entities, else the target it names.
fn named(pick: &Value) -> Vec<Value> {
    if let Some(resolved) = pick
        .get("resolved")
        .and_then(Value::as_array)
        .filter(|resolved| !resolved.is_empty())
    {
        return resolved.iter().take(MAX_PICKS).map(entity).collect();
    }
    vec![pick
        .get("target")
        .filter(|target| kind(target) != Some("native"))
        .map_or_else(|| json!(UNREAD), entity)]
}

/// The id a typed reference names. One named inside a step or a sketch gives that step's or
/// sketch's id; any other gives its kind.
fn entity(reference: &Value) -> Value {
    let target = payload(reference);
    target
        .as_str()
        .or_else(|| {
            [target, payload(target)]
                .into_iter()
                .find_map(|owner| text(owner, "feature").or_else(|| text(owner, "sketch")))
        })
        .filter(|id| id.len() <= MAX_TEXT)
        .or_else(|| kind(reference))
        .map_or_else(|| json!(UNREAD), |id| json!(id))
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

/// Whether an operand of `value` is a selection the source leaves unread.
pub(super) fn leaves_unread(value: &Value) -> bool {
    fn unread(value: &Value, depth: usize) -> bool {
        if depth >= MAX_DEPTH {
            return false;
        }
        let depth = depth.saturating_add(1);
        if let Some(picks) = selection(value) {
            return pick_rows(picks).is_none_or(|rows| {
                rows.iter()
                    .any(|pick| named(pick).iter().any(|id| id == UNREAD))
            });
        }
        match value {
            Value::Object(fields) => fields
                .iter()
                .any(|(key, field)| !NOTES.contains(&key.as_str()) && unread(field, depth)),
            Value::Array(rows) => rows.iter().any(|row| unread(row, depth)),
            _ => false,
        }
    }
    unread(value, 0)
}

#[cfg(test)]
mod tests;
