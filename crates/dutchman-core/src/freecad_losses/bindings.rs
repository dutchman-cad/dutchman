//! Which expressions of a FreeCAD object the converted design does not keep.
//!
//! An expression sets a named property of its object: a sketch dimension, or a size of a
//! feature. The reader states a design parameter for each one it resolves. A sketch dimension
//! uses its parameter by identity, and a feature size through [`drives`]; any other property
//! (a fillet radius, a placement) keeps only its saved number.

use cadmpeg_ir::CadIr;
use serde_json::{json, Value};
use std::collections::BTreeSet;

use crate::design_history::drives;

/// The most paths one message names.
const MAX_NAMED: usize = 8;

/// The features and parameters of a design, read once for all objects.
pub(super) struct Bindings {
    features: Vec<Value>,
    /// The part of the design that states the parameters.
    design: Value,
    /// Parameters, by identity, that follow or are reported apart from their definitions.
    followed: BTreeSet<String>,
}

impl Bindings {
    pub(super) fn new(ir: &CadIr) -> Self {
        let rows = |value: Result<Value, serde_json::Error>| match value {
            Ok(Value::Array(rows)) => rows,
            _ => Vec::new(),
        };
        Self {
            features: rows(serde_json::to_value(&ir.design.features)),
            design: json!({ "parameters": rows(serde_json::to_value(&ir.design.parameters)) }),
            followed: BTreeSet::new(),
        }
    }

    /// Counts `followed`, the copied dimensions of sketches, as kept: the design states a copy
    /// that names a constraint by its position as text alone.
    pub(super) fn following(mut self, followed: &BTreeSet<String>) -> Self {
        self.followed.clone_from(followed);
        self
    }

    /// The paths that `values`, the content of the object's expression property, sets and the
    /// design does not keep an expression for.
    pub(super) fn left_out(&self, object: &str, values: &Value) -> Vec<String> {
        let features: Vec<&Value> = self
            .features
            .iter()
            .filter(|feature| feature.get("native_ref").and_then(Value::as_str) == Some(object))
            .collect();
        let sizes: Vec<String> = features
            .iter()
            .filter_map(|feature| feature.pointer("/definition/operation"))
            .flat_map(|operation| drives::of(operation, &self.design))
            .map(|(_, id)| id)
            .collect();
        expressions(values)
            .filter(|(path, expression)| {
                !self.keeps_added(object, path, expression)
                    && !features
                        .iter()
                        .any(|feature| self.keeps(feature, &sizes, path, expression))
            })
            .map(|(path, _)| path.trim_start_matches('.').to_owned())
            .collect()
    }

    /// Whether `path` is a property someone added to the object, which the design states as a
    /// variable with its expression.
    fn keeps_added(&self, object: &str, path: &str, expression: &str) -> bool {
        let id = crate::freecad_variables::parameter_id(object, path.trim_start_matches('.'));
        self.design
            .get("parameters")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|row| row.get("owner").is_none_or(Value::is_null))
            .filter(|row| row.get("id").and_then(Value::as_str) == Some(id.as_str()))
            .any(|row| !names_object(expression) || references(row.get("definition")))
    }

    fn keeps(&self, feature: &Value, sizes: &[String], path: &str, expression: &str) -> bool {
        let Some(id) = feature.get("id").and_then(Value::as_str) else {
            return false;
        };
        let path = path.trim_start_matches('.');
        let sketch = feature
            .pointer("/definition/operation/kind")
            .and_then(Value::as_str)
            == Some("sketch");
        self.design
            .get("parameters")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|row| row.pointer("/owner/value").and_then(Value::as_str) == Some(id))
            .filter(|row| {
                let name = row.get("name").and_then(Value::as_str);
                if sketch {
                    dimension(path, name, row.get("position").and_then(Value::as_u64))
                } else {
                    name == Some(path)
                        && row
                            .get("id")
                            .and_then(Value::as_str)
                            .is_some_and(|id| sizes.iter().any(|size| size == id))
                }
            })
            .any(|row| {
                !names_object(expression)
                    || references(row.get("definition"))
                    || row
                        .get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| self.followed.contains(id))
            })
    }
}

/// `paths` as a message lists them, with a count in place of a long tail.
pub(super) fn listed(paths: &[String]) -> String {
    let shown = paths.get(..MAX_NAMED).unwrap_or(paths);
    let rest = paths.len().saturating_sub(shown.len());
    let mut out = shown.join(", ");
    if rest > 0 {
        out.push_str(&format!(", and {rest} more"));
    }
    out
}

/// Whether an expression property holds any expression.
pub(super) fn has_expressions(values: &Value) -> bool {
    expressions(values).next().is_some()
}

/// The path of each expression an expression property holds.
pub(super) fn paths(values: &Value) -> Vec<String> {
    expressions(values)
        .map(|(path, _)| path.trim_start_matches('.').to_owned())
        .collect()
}

/// The path and the text of each expression an expression property holds.
fn expressions(values: &Value) -> impl Iterator<Item = (&str, &str)> {
    values
        .as_array()
        .into_iter()
        .flatten()
        .filter(|value| value.get("tag").and_then(Value::as_str) == Some("Expression"))
        .filter_map(|value| {
            let attributes = value.get("attributes")?;
            Some((
                attributes.get("path")?.as_str()?,
                attributes.get("expression")?.as_str()?,
            ))
        })
}

/// Whether `path` is that of the sketch dimension called `name`, or at `position` in the list
/// of constraints (`Constraints.Width`, `Constraints[3]`).
fn dimension(path: &str, name: Option<&str>, position: Option<u64>) -> bool {
    let Some(rest) = path.strip_prefix("Constraints") else {
        return false;
    };
    if let Some(stated) = rest.strip_prefix('.') {
        return name == Some(stated);
    }
    let index = rest
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .and_then(|index| index.trim().parse::<u64>().ok());
    index.is_some() && index == position
}

/// Whether an expression names a property of an object (`Sheet.width`), not only numbers.
fn names_object(expression: &str) -> bool {
    let mut before = None;
    let mut chars = expression.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '.'
            && before.is_some_and(|b: char| b.is_alphanumeric() || b == '_' || b == '>')
            && chars
                .peek()
                .is_some_and(|next| next.is_alphabetic() || *next == '_')
        {
            return true;
        }
        before = Some(c);
    }
    false
}

/// Whether a parameter's definition holds a reference the reader resolved to a parameter.
fn references(definition: Option<&Value>) -> bool {
    let mut open: Vec<&Value> = definition.into_iter().collect();
    while let Some(value) = open.pop() {
        match value {
            Value::Object(fields) => {
                if fields
                    .get("target")
                    .and_then(|target| target.get("kind"))
                    .and_then(Value::as_str)
                    == Some("parameter")
                {
                    return true;
                }
                open.extend(fields.values());
            }
            Value::Array(items) => open.extend(items),
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    fn expression(path: &str, text: &str) -> Value {
        json!({"tag": "Expression", "attributes": {"path": path, "expression": text}})
    }

    fn parameter(key: &str, owner: &str, name: &str, position: u64, resolved: bool) -> Value {
        let refs = if resolved {
            json!([{"target": {"kind": "parameter", "value": "fcstd:design:parameter#Sheet:cell:B1"}}])
        } else {
            json!([])
        };
        json!({"id": format!("fcstd:design:parameter#{key}"), "name": name, "position": position,
            "owner": {"kind": "feature", "value": owner},
            "definition": {"kind": "expression", "value": {"kind": "neutral",
                "value": {"text": "$0", "refs": refs, "measures": []}}}})
    }

    fn bindings() -> Bindings {
        let size = |key: &str| json!({"kind": "parameter", "value": format!("fcstd:design:parameter#{key}")});
        Bindings {
            followed: BTreeSet::new(),
            features: vec![
                json!({"id": "hole", "native_ref": "Hole", "definition": {"operation": {"kind": "hole",
                    "value": {"shape": {"kind": "bore", "diameter": size("d"), "bottom": {"kind": "flat"}},
                        "extent": {"kind": "amount", "value": size("e")}}}}}),
                json!({"id": "sketch", "native_ref": "Sketch",
                    "definition": {"operation": {"kind": "sketch", "value": "s"}}}),
            ],
            design: json!({"parameters": [
                parameter("d", "hole", "Diameter", 1, true),
                parameter("e", "hole", "Depth", 2, false),
                parameter("t", "hole", "ThreadDepth", 3, true),
                parameter("w", "sketch", "Width", 0, true),
                parameter("n", "sketch", "Constraint3", 2, true),
            ]}),
        }
    }

    #[test]
    fn a_size_and_a_dimension_the_design_keeps_are_not_named() {
        let held = bindings();
        let values = json!([
            {"tag": "ExpressionEngine", "attributes": {"count": "3"}},
            expression("Diameter", "Sheet.Bore"),
            expression("ThreadDepth", "Sheet.Bore"),
            expression("Placement.Base.x", "2 mm"),
        ]);
        // A property that sets no size of the design keeps only its number.
        assert_eq!(
            held.left_out("Hole", &values),
            ["ThreadDepth", "Placement.Base.x"]
        );
        let values = json!([
            expression(".Constraints.Width", "Sheet.Width"),
            expression("Constraints[2]", "Sheet.Width"),
            expression("Constraints[4]", "Sheet.Width"),
        ]);
        assert_eq!(held.left_out("Sketch", &values), ["Constraints[4]"]);
        // A copy by position is text to the design, and is followed all the same.
        let by_position = json!([expression("Constraints[4]", "Source.Constraints[1]")]);
        let mut copied = bindings();
        copied.design["parameters"]
            .as_array_mut()
            .unwrap()
            .push(parameter("c", "sketch", "Constraint5", 4, false));
        assert_eq!(copied.left_out("Sketch", &by_position), ["Constraints[4]"]);
        let followed = BTreeSet::from(["fcstd:design:parameter#c".to_owned()]);
        assert!(copied
            .following(&followed)
            .left_out("Sketch", &by_position)
            .is_empty());
        // An object with no feature keeps none.
        assert_eq!(held.left_out("Other", &values).len(), 3);
    }

    #[test]
    fn a_reference_the_reader_did_not_resolve_is_named() {
        let held = bindings();
        let depth = |text: &str| held.left_out("Hole", &json!([expression("Depth", text)]));
        assert_eq!(depth("Sheet.Gone"), ["Depth"]);
        assert_eq!(depth("2.5 mm * 4").len(), 0);
    }

    #[test]
    fn an_added_property_stated_as_a_variable_is_not_named() {
        let mut held = bindings();
        let mut added = parameter("Sketch:Extra", "", "Extra", 0, true);
        added.as_object_mut().unwrap().remove("owner");
        let mut unresolved = parameter("Pad:MyGap", "", "MyGap", 1, false);
        unresolved.as_object_mut().unwrap().remove("owner");
        held.design["parameters"]
            .as_array_mut()
            .unwrap()
            .extend([added, unresolved]);
        let left_out = |object: &str, path: &str| {
            let object = format!("fcstd:document:object#{object}");
            held.left_out(&object, &json!([expression(path, "V.Size * 2")]))
        };
        assert_eq!(left_out("Sketch", "Extra").len(), 0);
        assert_eq!(left_out("Sketch", ".Extra").len(), 0);
        assert_eq!(left_out("Pad", "MyGap"), ["MyGap"]);
        assert_eq!(left_out("Pad", "Extra"), ["Extra"]);
    }

    #[test]
    fn a_long_list_ends_with_a_count() {
        let paths: Vec<String> = (0..10).map(|i| format!("p{i}")).collect();
        assert!(listed(&paths).ends_with("p7, and 2 more"));
        assert_eq!(listed(&paths[..2]), "p0, p1");
    }
}
