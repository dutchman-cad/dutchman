//! Keeps the steps that a pattern or a mirror repeats apart by name across an assembly's parts.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

/// The step names of a design made of several parts' histories.
///
/// A pattern or a mirror names the steps it repeats, and SolidCraft looks a name up in the whole
/// design, not in the pattern's own part.
#[derive(Default)]
pub(crate) struct StepNames {
    /// How many steps of the design are read.
    read: usize,
    given: HashSet<String>,
    repeated: HashSet<String>,
}

impl StepNames {
    /// Renames the steps of `part` that would share a name with a step of `design` where a
    /// pattern or a mirror of either repeats that name.
    pub(crate) fn keep_apart(&mut self, design: &[Value], part: &mut [Value]) {
        for step in design.iter().skip(self.read) {
            self.given.extend(step_name(step).map(str::to_owned));
            self.repeated.extend(repeated(step).map(str::to_owned));
        }
        self.read = design.len();
        let own: HashSet<String> = part
            .iter()
            .filter_map(step_name)
            .map(str::to_owned)
            .collect();
        let used: HashSet<&str> = part.iter().flat_map(repeated).collect();
        let mut renamed: HashMap<String, String> = HashMap::new();
        for name in part.iter().filter_map(step_name) {
            if renamed.contains_key(name)
                || !self.given.contains(name)
                || !used.contains(name) && !self.repeated.contains(name)
            {
                continue;
            }
            let mut number = 2_u64;
            let mut new = format!("{name} ({number})");
            while self.given.contains(&new) || own.contains(&new) {
                number += 1;
                new = format!("{name} ({number})");
            }
            renamed.insert(name.to_owned(), new);
        }
        if renamed.is_empty() {
            return;
        }
        for step in part {
            let repeats = step.get_mut("features").and_then(Value::as_array_mut);
            for name in repeats.into_iter().flatten() {
                rename(name, &renamed);
            }
            if let Some(name) = step.get_mut("name") {
                rename(name, &renamed);
            }
        }
    }
}

fn rename(name: &mut Value, renamed: &HashMap<String, String>) {
    if let Some(new) = name.as_str().and_then(|name| renamed.get(name)) {
        *name = Value::from(new.as_str());
    }
}

fn step_name(step: &Value) -> Option<&str> {
    step.get("name").and_then(Value::as_str)
}

/// The names of the steps `step` repeats.
pub(crate) fn repeated(step: &Value) -> impl Iterator<Item = &str> {
    step.get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn repeated_cut(kind: &str) -> Vec<Value> {
        vec![
            json!({"id": 1, "name": "Base", "type": "extrude"}),
            json!({"id": 2, "name": "Cut", "type": "extrude"}),
            json!({"id": 3, "name": "Copies", "type": kind, "features": ["Cut"]}),
        ]
    }

    #[test]
    fn a_mirror_or_pattern_repeats_the_cut_of_its_own_part() {
        for kind in ["mirror", "pattern"] {
            let mut names = StepNames::default();
            let mut design = Vec::new();
            for _ in 0..3 {
                let mut part = repeated_cut(kind);
                names.keep_apart(&design, &mut part);
                design.append(&mut part);
            }
            let stated: Vec<_> = design.iter().filter_map(step_name).collect();
            assert_eq!(
                stated,
                [
                    "Base", "Cut", "Copies", "Base", "Cut (2)", "Copies", "Base", "Cut (3)",
                    "Copies"
                ]
            );
            let sources: Vec<_> = design.iter().flat_map(repeated).collect();
            assert_eq!(sources, ["Cut", "Cut (2)", "Cut (3)"]);
        }
    }

    #[test]
    fn a_step_does_not_take_the_name_an_earlier_mirror_repeats() {
        let design = repeated_cut("mirror");
        let mut part = vec![
            json!({"id": 4, "name": "Cut", "type": "extrude"}),
            json!({"id": 5, "name": "Cut (2)", "type": "extrude"}),
        ];
        StepNames::default().keep_apart(&design, &mut part);
        assert_eq!(part[0]["name"], "Cut (3)");
        assert_eq!(part[1]["name"], "Cut (2)");
    }

    #[test]
    fn steps_that_nothing_repeats_keep_a_shared_name() {
        let design = vec![json!({"id": 1, "name": "Base", "type": "extrude"})];
        let mut part = design.clone();
        StepNames::default().keep_apart(&design, &mut part);
        assert_eq!(part, design);
    }
}
