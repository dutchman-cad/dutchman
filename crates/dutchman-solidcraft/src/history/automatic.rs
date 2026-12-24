//! Stated names for bodies that only SolidCraft has named.
//!
//! A body the source gives no usable name takes SolidCraft's next automatic name when the
//! history replays. A replayed edge or face selection keeps that name. The number counts the
//! bodies of the whole design, so in an assembly the same body has another number, and the
//! selection finds no body or the body of another part. The history of a part must state such
//! a name before it joins an assembly.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::{keeps_bodies, History, Mapping};
use crate::verify::Placed;

/// Why a history stops before a step that works on a body its part does not name.
pub(crate) const UNNAMED_BODY: &str = "this step works on a body that no step of its part names, \
     so inside an assembly it could change another part's body";

/// Why a history stops before a step that works on a name two of its bodies were given.
pub(crate) const DOUBLED_BODY: &str = "two bodies of this part are given the same name, so it is \
     not certain which one this step works on";

/// What a part's history needed before it could join an assembly.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum OwnBodies {
    /// Its steps and cleanup name only the part's own bodies.
    Kept,
    /// The bodies to take away again cannot be told apart, so none is taken away.
    CleanupDropped,
    /// The history stops before the first step that names a body no step states.
    Cut,
}

/// Leaves in `mapping` nothing that names a body of the whole design: a step or cleanup that
/// works on an automatic name would act on whichever part's body has that number. `one_body`
/// says that the whole history was matched with a part of one body.
pub(crate) fn keep_own_bodies(mapping: &mut Mapping, one_body: bool) -> OwnBodies {
    let Ok(history) = &mut mapping.result else {
        return OwnBodies::Kept;
    };
    if one_body {
        history.state_only_body();
    }
    let unclear = history
        .first_unstated_row()
        .map(|row| (row, UNNAMED_BODY))
        .into_iter()
        .chain(history.first_doubled_row().map(|row| (row, DOUBLED_BODY)))
        .min_by_key(|(row, _)| *row);
    if let Some((row, why)) = unclear {
        super::shorten(mapping, row, why.to_owned());
        if let Ok(history) = &mut mapping.result {
            history.replayed_bodies = None;
        }
        return OwnBodies::Cut;
    }
    let own = history
        .replayed_bodies
        .as_ref()
        .is_none_or(|names| history.owns_bodies(names, |_| false));
    if own {
        OwnBodies::Kept
    } else {
        history.replayed_bodies = None;
        OwnBodies::CleanupDropped
    }
}

/// Whether `feature` only changes the body it is on: it makes none and takes none away.
fn reshapes(feature: &Value) -> bool {
    match feature.get("type").and_then(Value::as_str) {
        Some("fillet" | "chamfer" | "shell" | "hole" | "draft" | "thread") => true,
        Some("extrude" | "revolve") => matches!(
            feature.get("operation").and_then(Value::as_str),
            Some("cut" | "intersect")
        ),
        _ => false,
    }
}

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
            .flat_map(super::order::references)
            .filter_map(|reference| match reference {
                super::order::Reference::Body(name) => Some(name),
                _ => None,
            })
            .filter(|name| !stated.contains(*name))
            .map(str::to_owned)
            .collect()
    }

    /// Whether each of `names`, measured in a replay of the part alone, is a stated name or
    /// SolidCraft's numbered suffix of one, as in "Body 1 (2)", that no body `held` elsewhere
    /// in the design has.
    pub(crate) fn owns_bodies(&self, names: &[String], held: impl Fn(&str) -> bool) -> bool {
        let stated = self.stated_bodies();
        names.iter().all(|name| {
            stated.contains(name)
                || !held(name)
                    && name
                        .strip_suffix(')')
                        .and_then(|name| name.rsplit_once(" ("))
                        .is_some_and(|(base, count)| {
                            count.parse::<u32>().is_ok() && stated.contains(base)
                        })
        })
    }

    /// The source row of the first step that works on a body no step states a name for.
    fn first_unstated_row(&self) -> Option<usize> {
        let stated = self.stated_bodies();
        let step = self.features.iter().find(|feature| {
            super::order::references(feature).iter().any(|reference| {
                matches!(reference, super::order::Reference::Body(name) if !stated.contains(*name))
            })
        })?;
        Some(self.row_of(step))
    }

    /// The source row of `step`. A step with no row of its own stops the whole history.
    fn row_of(&self, step: &Value) -> usize {
        step.get("id")
            .and_then(Value::as_u64)
            .and_then(|id| self.sources.get(&id))
            .copied()
            .unwrap_or(0)
    }

    /// The source row of the first step that works on a name given to a second body while the
    /// first still had it. SolidCraft renames the second, and a step that names it cannot say
    /// which of the two it means.
    fn first_doubled_row(&self) -> Option<usize> {
        let mut live = BTreeSet::new();
        let mut doubled = BTreeSet::new();
        for step in &self.features {
            if step.get("suppressed").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let meant = super::order::references(step).iter().any(|reference| {
                matches!(reference, super::order::Reference::Body(name) if doubled.contains(*name))
            });
            if meant {
                return Some(self.row_of(step));
            }
            let kind = step.get("type").and_then(Value::as_str);
            let gone = match kind {
                Some("remove") => step.get("bodies"),
                Some("combine") if step.get("keep_tools") != Some(&Value::Bool(true)) => {
                    step.get("tools")
                }
                _ => None,
            };
            for name in gone.and_then(Value::as_array).into_iter().flatten() {
                if let Some(name) = name.as_str() {
                    live.remove(name);
                }
            }
            let makes = step.get("operation").and_then(Value::as_str) == Some("new_body")
                || matches!(kind, Some("sheet_base" | "import"));
            let names: Vec<&str> = step
                .get("body_names")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            // A step that makes a body can list every body there is so far before its own.
            // Those are not made again, and SolidCraft versions number a repeat differently.
            let restates = step.get("operation").and_then(Value::as_str) == Some("new_body")
                && live
                    .iter()
                    .all(|name: &String| names.contains(&name.as_str()))
                && names.iter().any(|name| !live.contains(*name));
            for name in names {
                if !live.insert(name.to_owned()) && makes && !restates {
                    doubled.insert(name.to_owned());
                }
            }
        }
        None
    }

    /// States the name of a part's only body without a replay. Where one step makes the body
    /// and every other step only reshapes it, the one automatic name used can mean no other.
    fn state_only_body(&mut self) -> bool {
        let open = self.unstated_operands();
        let (Some(old), 1) = (open.first(), open.len()) else {
            return false;
        };
        if self.stop.is_some() || !self.stated_bodies().is_empty() {
            return false;
        }
        let mut producer = None;
        for (at, feature) in self.features.iter().enumerate() {
            if keeps_bodies(feature) {
                continue;
            }
            if producer.is_none() && unnamed_producer(feature) {
                producer = Some(at);
            } else if producer.is_none() || !reshapes(feature) {
                return false;
            }
        }
        let Some(fields) = producer
            .and_then(|at| self.features.get_mut(at))
            .and_then(Value::as_object_mut)
        else {
            return false;
        };
        let new = "Body 1";
        fields.insert("body_names".to_owned(), json!([new]));
        self.map_body_names(&|name| (name == old).then(|| new.to_owned()));
        true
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
    use dutchman_core::{FeatureOutcome, FeatureStatus, Report};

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

    /// A mapping of `features`, each from the source row of its place in the list.
    fn mapping(features: Vec<Value>) -> Mapping {
        let rows = features
            .iter()
            .map(|feature| FeatureOutcome {
                source_id: None,
                selected_face_ids: Vec::new(),
                fillet_order_evidence: None,
                blend_diagnostics: Vec::new(),
                output: Default::default(),
                name: None,
                kind: feature["type"].as_str().unwrap().to_owned(),
                status: FeatureStatus::Mapped,
                reason: None,
                ordinal: None,
                variant: None,
                profile_unverified: false,
                body_unchecked: false,
                reapplied: false,
                final_body: false,
                inferred: None,
                stated: None,
            })
            .collect();
        let mut part = history(features);
        part.sources = part
            .features
            .iter()
            .enumerate()
            .map(|(row, feature)| (feature["id"].as_u64().unwrap(), row))
            .collect();
        Mapping {
            notes: Report::default(),
            result: Ok(part),
            features: rows,
            references: History::default(),
            keep_sketches: false,
            withdrawn: Vec::new(),
        }
    }

    #[test]
    fn every_step_that_names_an_unstated_body_stops_the_history() {
        let steps = [
            json!({"id": 3, "type": "chamfer", "body": "Body1"}),
            json!({"id": 3, "type": "fillet", "body": "Body1"}),
            json!({"id": 3, "type": "shell", "body": "Body1"}),
            json!({"id": 3, "type": "combine", "target": "Block", "tools": ["Body1"]}),
            json!({"id": 3, "type": "split", "target": "Body1"}),
            json!({"id": 3, "type": "move", "bodies": ["Body1"]}),
            json!({"id": 3, "type": "remove", "bodies": ["Body1"]}),
            json!({"id": 3, "type": "pattern", "bodies": ["Body1"]}),
        ];
        for step in steps {
            // Two unnamed bodies: which one "Body1" is takes a replay.
            let mut part = mapping(vec![
                json!({"id": 1, "type": "extrude", "operation": "new_body",
                    "body_names": ["Block"]}),
                json!({"id": 2, "type": "extrude", "operation": "new_body"}),
                step.clone(),
            ]);
            assert_eq!(keep_own_bodies(&mut part, false), OwnBodies::Cut, "{step}");
            let history = part.result.unwrap();
            assert_eq!(history.features.len(), 2, "{step}");
            assert!(history.stop.is_some(), "{step}");
            assert_eq!(part.features[2].status, FeatureStatus::Blocked, "{step}");
            assert_eq!(part.features[2].reason.as_deref(), Some(UNNAMED_BODY));
        }
    }

    #[test]
    fn a_name_given_to_two_bodies_stops_before_a_step_that_means_one() {
        let made = |id: u64| json!({"id": id, "type": "extrude", "operation": "new_body", "body_names": ["Solid1"]});
        let used = [
            json!({"id": 3, "type": "chamfer", "body": "Solid1"}),
            json!({"id": 3, "type": "remove", "bodies": ["Solid1"]}),
        ];
        for step in used {
            let mut part = mapping(vec![made(1), made(2), step.clone()]);
            assert_eq!(keep_own_bodies(&mut part, false), OwnBodies::Cut, "{step}");
            assert_eq!(part.features[2].reason.as_deref(), Some(DOUBLED_BODY));
        }
        // A name is free again once its body is gone.
        let mut part = mapping(vec![
            made(1),
            json!({"id": 2, "type": "remove", "bodies": ["Solid1"]}),
            made(3),
            json!({"id": 4, "type": "chamfer", "body": "Solid1"}),
        ]);
        assert_eq!(keep_own_bodies(&mut part, false), OwnBodies::Kept);
    }

    #[test]
    fn the_only_body_of_a_part_is_named_without_a_replay() {
        let mut part = mapping(vec![
            json!({"id": 1, "type": "extrude", "operation": "new_body"}),
            json!({"id": 2, "type": "extrude", "operation": "cut"}),
            json!({"id": 3, "type": "chamfer", "body": "Body1"}),
        ]);
        assert_eq!(keep_own_bodies(&mut part, true), OwnBodies::Kept);
        let history = part.result.unwrap();
        assert_eq!(history.features[0]["body_names"], json!(["Body 1"]));
        assert_eq!(history.features[2]["body"], "Body 1");
        assert!(history.stop.is_none());
    }

    #[test]
    fn a_cleanup_that_cannot_be_told_apart_is_dropped() {
        let features = vec![json!({"id": 1, "type": "extrude", "operation": "new_body",
            "body_names": ["Block"]})];
        let mut part = mapping(features.clone());
        let cleanup = vec!["Block".to_owned(), "Block (2)".to_owned()];
        part.result.as_mut().unwrap().replayed_bodies = Some(cleanup.clone());
        assert_eq!(keep_own_bodies(&mut part, false), OwnBodies::Kept);
        assert_eq!(part.result.as_ref().unwrap().replayed_bodies, Some(cleanup));
        let mut part = mapping(features);
        part.result.as_mut().unwrap().replayed_bodies = Some(vec!["Body1".to_owned()]);
        assert_eq!(keep_own_bodies(&mut part, false), OwnBodies::CleanupDropped);
        assert_eq!(part.result.unwrap().replayed_bodies, None);
    }

    #[test]
    fn a_numbered_suffix_is_the_parts_own_unless_another_body_has_it() {
        let part = history(vec![
            json!({"id": 1, "type": "extrude", "operation": "new_body", "body_names": ["Block"]}),
        ]);
        let names = ["Block".to_owned(), "Block (2)".to_owned()];
        assert!(part.owns_bodies(&names, |_| false));
        assert!(!part.owns_bodies(&names, |name| name == "Block (2)"));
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

#[cfg(test)]
mod doubled_tests {
    use super::*;
    use serde_json::json;

    fn made(names: &[&str]) -> Value {
        json!({"type": "extrude", "operation": "new_body", "body_names": names})
    }

    fn fillet(name: &str) -> Value {
        json!({"type": "fillet", "body": name})
    }

    #[test]
    fn a_body_listed_again_is_not_a_second_body() {
        let history = |features| History {
            features,
            ..History::default()
        };
        let restated = history(vec![
            made(&["Main"]),
            made(&["Main", "Flange"]),
            fillet("Main"),
        ]);
        assert_eq!(restated.first_doubled_row(), None);
        let doubled = history(vec![made(&["Main"]), made(&["Main"]), fillet("Main")]);
        assert!(doubled.first_doubled_row().is_some());
    }
}
