//! Where components sit in the world, looked up in one reading of the occurrences.
//!
//! Every part asks this for each step and sketch of the design, so walking the occurrences
//! each time costs parts times steps times occurrences.

use std::collections::HashMap;

use serde_json::Value;

use super::{compose, definition_key, poses, scope, transform, Placement3x4, IDENTITY, MAX_DEPTH};

/// The occurrences of a design by what they place and by their own identity.
#[derive(Default)]
pub(super) struct Worlds<'a> {
    /// The local occurrences of each component, in the order of the file.
    local: HashMap<&'a str, Vec<&'a Value>>,
    /// The keys of the other occurrences.
    foreign: std::collections::HashSet<&'a str>,
    /// Each occurrence by its id; the first one where an id repeats.
    by_id: HashMap<&'a str, &'a Value>,
}

impl<'a> Worlds<'a> {
    pub fn new(occurrences: &'a [Value]) -> Self {
        let mut out = Self::default();
        for row in occurrences {
            if let Some(id) = row.get("id").and_then(Value::as_str) {
                out.by_id.entry(id).or_insert(row);
            }
            let Some(key) = definition_key(row) else {
                continue;
            };
            if scope(row) == Some("local") {
                out.local.entry(key).or_default().push(row);
            } else {
                out.foreign.insert(key);
            }
        }
        out
    }

    /// The occurrences of a design's JSON view.
    pub fn of_document(document: &'a Value) -> Self {
        Self::new(
            document
                .pointer("/model/occurrences")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice),
        )
    }

    fn local(&self, definition: &str) -> &[&'a Value] {
        self.local.get(definition).map_or(&[][..], Vec::as_slice)
    }

    /// The occurrence `row` is placed in: `None` for one at the top, `Some(None)` when the file
    /// holds no occurrence of that id.
    fn above(&self, row: &Value) -> Option<Option<&'a Value>> {
        let parent = row.pointer("/parent/occurrence").and_then(Value::as_str)?;
        Some(self.by_id.get(parent).copied())
    }

    /// Whether any occurrence has the key `definition`.
    pub fn places(&self, definition: &str) -> bool {
        self.local.contains_key(definition) || self.foreign.contains(definition)
    }

    /// Where the one instance of component `definition` sits in the world, when the design has
    /// exactly one: one local occurrence places it, and one places each component around it.
    /// `None` for a component placed more than once (or not at all), whose instances differ, or
    /// for a placement that is not rigid. The design's root (`None`) is the world itself.
    pub fn single(&self, definition: Option<&str>) -> Option<Placement3x4> {
        let Some(definition) = definition else {
            return Some(IDENTITY);
        };
        let [mut row] = *self.local(definition) else {
            return None;
        };
        let mut world = transform(row).ok()?;
        for _ in 0..MAX_DEPTH {
            // The design's own root occurrence, when the file stores one, places nothing else.
            let Some(above) = self.above(row).flatten() else {
                return Some(world);
            };
            if definition_key(above).is_some_and(|key| self.local(key).len() != 1) {
                return None;
            }
            world = compose(&transform(above).ok()?, &world);
            row = above;
        }
        None
    }

    /// Where component `definition` sits in the component `holder` around it, when every place of
    /// `definition` is inside a `holder` and all of them agree. `None` otherwise, and for a
    /// placement that is not rigid.
    pub fn inside(&self, definition: &str, holder: &str) -> Option<Placement3x4> {
        let mut found: Option<Placement3x4> = None;
        for placed in self.local(definition) {
            let mut row = *placed;
            let mut pose = transform(row).ok()?;
            let mut depth = 0;
            loop {
                row = self.above(row)??;
                if definition_key(row) == Some(holder) {
                    break;
                }
                pose = compose(&transform(row).ok()?, &pose);
                depth += 1;
                if depth > MAX_DEPTH {
                    return None;
                }
            }
            match &found {
                Some(known) if !poses::close(known, &pose) => return None,
                Some(_) => {}
                None => found = Some(pose),
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(id: &str, kind: &str, definition: &str, parent: Option<&str>, x: f64) -> Value {
        let prototype = match kind {
            "local" => json!({"kind": kind, "definition": definition}),
            _ => json!({"kind": kind, "document": {"kind": "path", "path": definition}}),
        };
        let parent = parent.map_or(
            json!({"kind": "root"}),
            |up| json!({"kind": "occurrence", "occurrence": up}),
        );
        json!({
            "id": id,
            "prototype": prototype,
            "parent": parent,
            "transform": [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
        })
    }

    fn x(place: Option<Placement3x4>) -> Option<f64> {
        place.map(|by| by[0][3])
    }

    /// A component has one place in the world only when it and everything around it is placed
    /// once. An inserted design around it is no local component, so it leaves the place open.
    #[test]
    fn a_component_has_a_world_place_only_when_everything_around_it_is_placed_once() {
        let rows = [
            row("o#frame", "local", "frame", None, 10.0),
            row("o#arm", "local", "arm", Some("o#frame"), 5.0),
            row("o#pin-1", "local", "pin", Some("o#arm"), 1.0),
            row("o#pin-2", "local", "pin", Some("o#arm"), 2.0),
            row("o#tip", "local", "tip", Some("o#pin-1"), 0.5),
            row("o#lost", "local", "lost", Some("o#missing"), 7.0),
            row("o#linked", "external", "linked.f3d", None, 100.0),
            row("o#guest", "local", "guest", Some("o#linked"), 3.0),
        ];
        let worlds = Worlds::new(&rows);
        assert_eq!(x(worlds.single(None)), Some(0.0));
        assert_eq!(x(worlds.single(Some("frame"))), Some(10.0));
        assert_eq!(x(worlds.single(Some("arm"))), Some(15.0));
        // Placed twice, or in something placed twice.
        assert_eq!(x(worlds.single(Some("pin"))), None);
        assert_eq!(x(worlds.single(Some("tip"))), None);
        // Its holder is not in the file, so nothing above it is known to move it.
        assert_eq!(x(worlds.single(Some("lost"))), Some(7.0));
        // Inside an inserted design, which is no local component.
        assert_eq!(x(worlds.single(Some("guest"))), None);
        assert_eq!(x(worlds.single(Some("nowhere"))), None);

        assert!(worlds.places("pin") && worlds.places("o#linked"));
        assert!(!worlds.places("nowhere") && !worlds.places("linked.f3d"));
    }

    /// The place inside a holder is one only when every copy sits in it the same way.
    #[test]
    fn a_component_sits_in_its_holder_only_when_every_copy_agrees() {
        let rows = [
            row("o#left", "local", "arm", None, 0.0),
            row("o#right", "local", "arm", None, 50.0),
            row("o#pin-l", "local", "pin", Some("o#left"), 4.0),
            row("o#pin-r", "local", "pin", Some("o#right"), 4.0),
            row("o#cap-l", "local", "cap", Some("o#pin-l"), 1.0),
            row("o#cap-r", "local", "cap", Some("o#pin-r"), 2.0),
            row("o#free", "local", "free", None, 9.0),
        ];
        let worlds = Worlds::new(&rows);
        assert_eq!(x(worlds.inside("pin", "arm")), Some(4.0));
        assert_eq!(x(worlds.inside("cap", "arm")), None);
        assert_eq!(x(worlds.inside("free", "arm")), None);
        assert_eq!(x(worlds.inside("nowhere", "arm")), None);
    }

    /// Where an id repeats, the first occurrence of the file is the one meant.
    #[test]
    fn a_repeated_occurrence_id_means_the_first() {
        let rows = [
            row("o#up", "local", "first", None, 1.0),
            row("o#up", "local", "second", None, 2.0),
            row("o#pin", "local", "pin", Some("o#up"), 10.0),
        ];
        assert_eq!(x(Worlds::new(&rows).single(Some("pin"))), Some(11.0));
    }
}
