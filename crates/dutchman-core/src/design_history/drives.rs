//! Which parameter sets each size of a feature, by identity.
//!
//! The projection reads a size as the number its parameter resolved to. Many features of one
//! FreeCAD document own a parameter of the same name (`Length`, `Diameter`), so the name kept
//! beside that number does not say which one it was. This module states the identity, under one
//! source property for each size, so a writer can put the parameter where the number is.

use serde_json::Value;

use super::json::{kind, payload, text};
use super::parameters;

/// The prefix of the source properties that name the parameter of a size.
pub const PREFIX: &str = "drives.";

/// The ids this reads: FreeCAD states an expression on the property that holds each size.
const FREECAD: &str = "fcstd:";

/// The sizes of `operation` that a parameter sets, with the parameter's id in `design`.
///
/// A pattern of several stages states none: its stages share one feature, and their sizes have
/// no names of their own.
pub(crate) fn of(operation: &Value, design: &Value) -> Vec<(&'static str, String)> {
    let mut sizes = Sizes {
        design,
        found: Vec::new(),
    };
    let body = payload(operation);
    match kind(operation) {
        Some("hole") => sizes.hole(body),
        Some("pattern") => sizes.pattern(body.get("layout")),
        Some("extrude" | "revolve") => sizes.span(body.get("span")),
        _ => {}
    }
    sizes.found
}

struct Sizes<'a> {
    design: &'a Value,
    found: Vec<(&'static str, String)>,
}

impl Sizes<'_> {
    /// Keep the parameter `dimension` binds, when it binds one that the design states.
    fn add(&mut self, size: &'static str, dimension: Option<&Value>) {
        let Some(dimension) =
            dimension.filter(|d| matches!(kind(d), Some("parameter" | "negated")))
        else {
            return;
        };
        let id = payload(dimension)
            .as_str()
            .filter(|id| id.starts_with(FREECAD));
        let found = id
            .and_then(|id| parameters::find(self.design, id).ok())
            .and_then(|row| text(row, "id"));
        if let Some(id) = found {
            self.found.push((size, id.to_owned()));
        }
    }

    fn hole(&mut self, hole: &Value) {
        let Some(shape) = hole.get("shape") else {
            return;
        };
        self.add("diameter", shape.get("diameter"));
        if let Some(extent) = hole
            .get("extent")
            .filter(|extent| kind(extent) == Some("amount"))
        {
            self.add("depth", extent.get("value"));
        }
        let head = match shape.get("near_chamfer") {
            Some(chamfer) => chamfer,
            None => shape.get("head").map_or(&Value::Null, payload),
        };
        self.add("head_diameter", head.get("diameter"));
        self.add("head_depth", head.get("depth"));
        self.add("head_angle", head.get("angle"));
        if let Some(bottom) = shape
            .get("bottom")
            .filter(|bottom| kind(bottom) == Some("drill_point"))
        {
            self.add("tip_angle", payload(bottom).get("angle"));
        }
    }

    fn pattern(&mut self, layout: Option<&Value>) {
        let Some(layout) = layout else { return };
        let body = payload(layout);
        match kind(layout) {
            Some("linear") => {
                self.run(body.pointer("/first/run"), ["count1", "spacing1", "span1"]);
                self.run(body.pointer("/second/run"), ["count2", "spacing2", "span2"]);
            }
            Some("circular") => {
                self.run(body.get("angular"), ["count", "spacing", "span"]);
            }
            Some("path") => self.run(body.get("run"), ["count", "spacing", "span"]),
            _ => {}
        }
    }

    fn run(&mut self, run: Option<&Value>, [count, pitch, span]: [&'static str; 3]) {
        let Some(spacing) = run.and_then(|run| run.get("spacing")) else {
            return;
        };
        let body = payload(spacing);
        // Without what sets the distance between the copies, a count says nothing about where
        // more of them would go. Copies fitted over a whole turn need only their count.
        let known = self.found.len();
        self.add(pitch, body.get("pitch"));
        self.add(span, body.get("span"));
        if self.found.len() > known || kind(spacing) == Some("fit") {
            self.add(count, body.get("count"));
        }
    }

    /// The first side runs along the direction, and the second against it. A span with one
    /// side has only a first one.
    fn span(&mut self, span: Option<&Value>) {
        let Some(span) = span else { return };
        if kind(span) == Some("symmetric") {
            self.add("first", span.get("amount"));
            return;
        }
        let amount = |end: &str| {
            span.get(end)
                .filter(|limit| kind(limit) == Some("amount"))
                .and_then(|limit| limit.get("value"))
        };
        let one_sided = |other: &str| span.get(other).and_then(kind) == Some("at_origin");
        if one_sided("end") {
            self.add("first", amount("start"));
        } else {
            self.add("first", amount("end"));
            self.add("second", amount("start"));
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use serde_json::json;

    fn bound(name: &str) -> Value {
        json!({"kind": "parameter", "value": format!("fcstd:design:parameter#{name}")})
    }

    fn design(names: &[&str]) -> Value {
        let rows: Vec<Value> = names
            .iter()
            .map(|name| json!({"id": format!("fcstd:design:parameter#{name}"), "name": "Length"}))
            .collect();
        json!({ "parameters": rows })
    }

    fn named(operation: &Value, names: &[&str]) -> Vec<(&'static str, String)> {
        of(operation, &design(names))
            .into_iter()
            .map(|(size, id)| {
                let (_, name) = id.split_once('#').unwrap();
                (size, name.to_owned())
            })
            .collect()
    }

    fn list(expected: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
        expected
            .iter()
            .map(|(size, name)| (*size, (*name).to_owned()))
            .collect()
    }

    #[test]
    fn a_hole_states_the_parameter_of_each_size() {
        let hole = json!({"kind": "hole", "value": {
            "shape": {"kind": "bore", "diameter": bound("a"),
                "head": {"kind": "countersink", "value": {"diameter": bound("b"), "angle": bound("c")}},
                "bottom": {"kind": "drill_point", "value": {"angle": bound("d"), "depth_to": "tip"}}},
            "extent": {"kind": "amount", "value": bound("e")}}});
        assert_eq!(
            named(&hole, &["a", "b", "c", "d", "e"]),
            list(&[
                ("diameter", "a"),
                ("depth", "e"),
                ("head_diameter", "b"),
                ("head_angle", "c"),
                ("tip_angle", "d"),
            ])
        );
        // An id the design does not state names nothing.
        assert_eq!(named(&hole, &["a"]), list(&[("diameter", "a")]));
    }

    #[test]
    fn a_pattern_states_counts_spacings_and_spans() {
        let run = |kind: &str, of: &str, by: &str| json!({"run": {"spacing": {"kind": kind, "value": {"count": bound(of), kind: bound(by)}}}});
        let linear = json!({"kind": "pattern", "value": {"layout": {"kind": "linear", "value": {
            "first": run("pitch", "a", "b"), "second": run("span", "c", "d")}}}});
        assert_eq!(
            named(&linear, &["a", "b", "c", "d"]),
            list(&[
                ("spacing1", "b"),
                ("count1", "a"),
                ("span2", "d"),
                ("count2", "c"),
            ])
        );
        let polar = json!({"kind": "pattern", "value": {"layout": {"kind": "circular", "value": {
            "angular": run("span", "a", "b")["run"]}}}});
        assert_eq!(
            named(&polar, &["a", "b"]),
            list(&[("span", "b"), ("count", "a")])
        );
        // The count alone does not say where another copy goes, except on a whole turn.
        assert_eq!(named(&polar, &["a"]), list(&[]));
        let whole = json!({"kind": "pattern", "value": {"layout": {"kind": "circular", "value": {
            "angular": {"spacing": {"kind": "fit", "value": {"count": bound("a")}}}}}}});
        assert_eq!(named(&whole, &["a"]), list(&[("count", "a")]));
    }

    #[test]
    fn a_span_names_its_sides_as_the_projected_extent_does() {
        let amount = |name: &str| json!({"kind": "amount", "value": bound(name)});
        let extrude = |start: Value, end: Value| json!({"kind": "extrude", "value": {"span": {"kind": "between", "start": start, "end": end}}});
        let origin = json!({"kind": "at_origin"});
        assert_eq!(
            named(&extrude(origin.clone(), amount("a")), &["a"]),
            list(&[("first", "a")])
        );
        assert_eq!(
            named(&extrude(amount("a"), origin), &["a"]),
            list(&[("first", "a")])
        );
        assert_eq!(
            named(&extrude(amount("a"), amount("b")), &["a", "b"]),
            list(&[("first", "b"), ("second", "a")])
        );
    }

    #[test]
    fn a_literal_and_another_format_state_nothing() {
        let hole = |diameter: Value| json!({"kind": "hole", "value": {"shape": {"kind": "bore", "diameter": diameter}}});
        let other = "f3d:model:parameter#1";
        let design = json!({"parameters": [{"id": other}]});
        for diameter in [
            json!({"kind": "literal", "value": 5.0}),
            json!({"kind": "parameter", "value": other}),
        ] {
            assert!(of(&hole(diameter), &design).is_empty());
        }
    }
}
