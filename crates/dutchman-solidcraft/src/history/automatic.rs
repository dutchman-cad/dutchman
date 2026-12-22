//! Stated names for bodies that only SolidCraft has named.
//!
//! A body the source gives no usable name takes SolidCraft's next automatic name when the
//! history replays. A replayed edge or face selection keeps that name. The number counts the
//! bodies of the whole design, so in an assembly the same body has another number, and the
//! selection finds no body or the body of another part. The history of a part must state such
//! a name before it joins an assembly.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::{keeps_bodies, History};
use crate::verify::Placed;

/// The bodies a design holds after a replay: their names, and what was measured of each.
pub(crate) type NamedBodies = Vec<(String, Placed)>;

/// Whether `feature` makes a new body, can state its name, and does not.
fn unnamed_producer(feature: &Value) -> bool {
    feature.get("suppressed").and_then(Value::as_bool) != Some(true)
        && feature.get("body_names").is_none()
        && (feature.get("operation").and_then(Value::as_str) == Some("new_body")
            || feature.get("type").and_then(Value::as_str) == Some("sheet_base"))
}

impl History {
    /// The names its features state for the bodies they make.
    fn stated_bodies(&self) -> BTreeSet<String> {
        self.features
            .iter()
            .filter_map(|feature| feature.get("body_names").and_then(Value::as_array))
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    }

    /// The bodies its features work on that no feature states a name for.
    fn unstated_operands(&self) -> BTreeSet<String> {
        let stated = self.stated_bodies();
        self.features
            .iter()
            .flat_map(|feature| {
                let lists = super::BODY_LISTS
                    .iter()
                    .filter_map(move |key| feature.get(*key).and_then(Value::as_array))
                    .flatten();
                let fields = super::BODY_FIELDS
                    .iter()
                    .filter_map(move |key| feature.get(*key));
                lists.chain(fields)
            })
            .filter_map(Value::as_str)
            .filter(|name| !stated.contains(*name))
            .map(str::to_owned)
            .collect()
    }

    /// Whether the bodies to take away again before the imported rest include one with an
    /// automatic name.
    pub(crate) fn unstated_cleanup(&self) -> bool {
        let stated = self.stated_bodies();
        self.replayed_bodies
            .iter()
            .flatten()
            .any(|name| !stated.contains(name))
    }

    /// States a name for each body that a later feature, or the cleanup of a partial history,
    /// knows only by its automatic name. `replay` gives the bodies a history holds; the feature
    /// that makes a body is the one whose replay adds it. Returns whether the history changed:
    /// when a replay does not settle every operand, it stays as it is.
    pub(crate) fn state_automatic_names(
        &mut self,
        mut replay: impl FnMut(&History) -> Option<NamedBodies>,
    ) -> bool {
        let mut open = self.unstated_operands();
        if self.unstated_cleanup() {
            let stated = self.stated_bodies();
            open.extend(
                self.replayed_bodies
                    .iter()
                    .flatten()
                    .filter(|name| !stated.contains(*name))
                    .cloned(),
            );
        }
        if open.is_empty() || !self.features.iter().any(unnamed_producer) {
            return false;
        }
        let mut taken = self.stated_bodies();
        taken.extend(open.iter().cloned());
        let prefix = |history: &History, count: usize| {
            let mut prefix = history.clone();
            prefix.features.truncate(count);
            prefix
        };
        let source: &History = self;
        let mut named = source.clone();
        let mut given: BTreeMap<String, String> = BTreeMap::new();
        for (at, feature) in source.features.iter().enumerate() {
            if open.is_empty() {
                break;
            }
            if !unnamed_producer(feature) {
                continue;
            }
            // Before the first feature that touches a body there is none to tell apart.
            let before = if source.features.iter().take(at).all(keeps_bodies) {
                Vec::new()
            } else {
                match replay(&prefix(source, at)) {
                    Some(bodies) => bodies,
                    None => return false,
                }
            };
            let Some(after) = replay(&prefix(source, at.saturating_add(1))) else {
                return false;
            };
            let made: NamedBodies = after
                .into_iter()
                .filter(|(name, _)| !before.iter().any(|(known, _)| known == name))
                .collect();
            if made.is_empty() {
                return false;
            }
            let mut names = Vec::new();
            for (old, _) in &made {
                let Some(new) = (1..)
                    .map(|n| format!("Body {n}"))
                    .find(|name| !taken.contains(name))
                else {
                    return false;
                };
                taken.insert(new.clone());
                open.remove(old);
                given.insert(old.clone(), new.clone());
                names.push(new);
            }
            let Some(fields) = named.features.get_mut(at).and_then(Value::as_object_mut) else {
                return false;
            };
            fields.insert("body_names".to_owned(), json!(names));
            // One body takes the one name. The order of several must be seen to be the same.
            if made.len() > 1 {
                let mut check = prefix(&named, at.saturating_add(1));
                check.map_body_names(&|name| given.get(name).cloned());
                let Some(checked) = replay(&check) else {
                    return false;
                };
                let same = made.iter().zip(&names).all(|((_, body), name)| {
                    checked
                        .iter()
                        .any(|(found, placed)| found == name && placed == body)
                });
                if !same {
                    return false;
                }
            }
        }
        named.map_body_names(&|name| given.get(name).cloned());
        if !named.unstated_operands().is_empty() {
            return false;
        }
        *self = named;
        true
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn placed(at: f64) -> Placed {
        Placed {
            lengths: Some([1.0; 3]),
            center: Some([at, 0.0, 0.0]),
            size: Some(1.0),
            volume: Some(1.0),
            faces: Some(6),
        }
    }

    /// Names bodies as SolidCraft does: the stated name, else the next automatic number.
    /// `count` on a feature is how many bodies it makes; the feature's id places them.
    fn numbered(history: &History) -> Option<NamedBodies> {
        let mut bodies = NamedBodies::new();
        for feature in &history.features {
            if feature["operation"] != "new_body" {
                continue;
            }
            for index in 0..feature["count"].as_u64().unwrap_or(1) {
                let name = feature["body_names"][index as usize]
                    .as_str()
                    .map_or_else(|| format!("Body{}", bodies.len() + 1), str::to_owned);
                let at = feature["id"].as_u64().unwrap() * 10 + index;
                bodies.push((name, placed(at as f64)));
            }
        }
        Some(bodies)
    }

    fn history(features: Vec<Value>) -> History {
        History {
            features,
            ..History::default()
        }
    }

    #[test]
    fn a_blend_states_the_body_it_was_proven_on() {
        let mut part = history(vec![
            json!({"id": 1, "type": "sketch"}),
            json!({"id": 2, "type": "extrude", "operation": "new_body"}),
            json!({"id": 3, "type": "chamfer", "body": "Body1"}),
        ]);
        part.replayed_bodies = Some(vec!["Body1".to_owned()]);
        let mut calls = 0;
        assert!(part.state_automatic_names(|history| {
            calls += 1;
            numbered(history)
        }));
        assert_eq!(calls, 1);
        assert_eq!(part.features[1]["body_names"], json!(["Body 1"]));
        assert_eq!(part.features[2]["body"], "Body 1");
        assert_eq!(part.replayed_bodies, Some(vec!["Body 1".to_owned()]));
        assert!(!part.unstated_cleanup());
        // Stated names stay apart in an assembly.
        let mut taken = ["Body 1".to_owned()].into_iter().collect();
        part.rename_bodies("Second", &mut taken);
        assert_eq!(part.features[1]["body_names"], json!(["Body 1 (Second)"]));
        assert_eq!(part.features[2]["body"], "Body 1 (Second)");
    }

    #[test]
    fn each_operand_follows_the_feature_that_makes_its_body() {
        let mut part = history(vec![
            json!({"id": 1, "type": "extrude", "operation": "new_body", "body_names": ["Body 1"]}),
            json!({"id": 2, "type": "extrude", "operation": "new_body"}),
            json!({"id": 3, "type": "revolve", "operation": "new_body", "count": 2}),
            json!({"id": 4, "type": "combine", "target": "Body4", "tools": ["Body2", "Body 1"]}),
        ]);
        assert!(part.state_automatic_names(numbered));
        assert_eq!(part.features[1]["body_names"], json!(["Body 2"]));
        assert_eq!(part.features[2]["body_names"], json!(["Body 3", "Body 4"]));
        assert_eq!(part.features[3]["target"], "Body 4");
        assert_eq!(part.features[3]["tools"], json!(["Body 2", "Body 1"]));
    }

    #[test]
    fn a_history_stays_as_it_is_without_proof_of_every_operand() {
        let features = vec![
            json!({"id": 1, "type": "extrude", "operation": "new_body", "count": 2}),
            json!({"id": 2, "type": "fillet", "body": "Body2"}),
        ];
        let mut part = history(features.clone());
        assert!(!part.state_automatic_names(|_| None));
        assert_eq!(part.features, features);
        // SolidCraft gives the stated names in another order.
        assert!(!part.state_automatic_names(|history| {
            let mut bodies = numbered(history)?;
            if history.features[0].get("body_names").is_some() {
                let first = bodies[0].1;
                bodies[0].1 = bodies[1].1;
                bodies[1].1 = first;
            }
            Some(bodies)
        }));
        assert_eq!(part.features, features);
        // No feature that can state a name makes the body.
        let mut lost = features.clone();
        lost[1]["body"] = json!("Body1 (2)");
        let mut part = history(lost.clone());
        assert!(!part.state_automatic_names(numbered));
        assert_eq!(part.features, lost);
    }

    #[test]
    fn stated_operands_need_no_replay() {
        let mut part = history(vec![
            json!({"id": 1, "type": "extrude", "operation": "new_body", "body_names": ["Block"]}),
            json!({"id": 2, "type": "extrude", "operation": "new_body"}),
            json!({"id": 3, "type": "fillet", "body": "Block"}),
        ]);
        assert!(!part.state_automatic_names(|_| panic!("nothing to settle")));
    }
}
