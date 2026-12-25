//! What a stored difference that several steps share says about one of them.
//!
//! A step whose state the source does not store shares the difference around it with the next
//! step that has one. Such a difference is no step's own. For one part it still shows the change
//! of the part's step when none of the others can have made it.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::Feature;
use serde_json::Value;

/// The differences several steps share.
#[derive(Default)]
pub(super) struct Shared {
    spans: Vec<Span>,
    works: BTreeMap<String, Works>,
    components: BTreeMap<String, String>,
    /// Whether an item can give a body to another component, so that where a body was made does
    /// not say where it ends.
    gives: bool,
}

struct Span {
    /// The step whose current state ends it.
    ends: Option<String>,
    /// Its other steps.
    others: BTreeSet<String>,
    /// The bodies each changed record belongs to, in any state.
    owners: BTreeSet<BTreeSet<String>>,
}

/// The bodies a step can change beside the ones it makes.
#[derive(Default)]
struct Works {
    makes: bool,
    bodies: BTreeSet<String>,
    /// The steps that made a body this one names by its maker.
    makers: BTreeSet<String>,
}

/// The part a question is about: its steps and its final bodies.
pub(super) struct Part {
    pub steps: BTreeSet<String>,
    pub bodies: BTreeSet<String>,
}

impl Shared {
    pub fn new(features: &[Feature]) -> Self {
        let gives = features.iter().any(|step| {
            crate::design_history::states::measures::gives_bodies(&step.definition.operation)
        });
        Self {
            gives,
            ..Self::default()
        }
    }

    /// Notes the difference `steps` share, which the current state of the step `ends` ends.
    pub fn add(&mut self, steps: &[&str], ends: Option<&str>, owners: BTreeSet<BTreeSet<String>>) {
        let others = steps.iter().filter(|id| Some(**id) != ends);
        self.spans.push(Span {
            ends: ends.map(str::to_owned),
            others: others.map(|id| (*id).to_owned()).collect(),
            owners,
        });
    }

    /// Whether another difference than the one `step` ends holds `body` and has a step of `part`,
    /// which can then have made or changed it.
    pub fn held_with(&self, step: &str, part: &Part, body: &str) -> bool {
        self.spans.iter().any(|span| {
            span.ends.as_deref() != Some(step)
                && span
                    .others
                    .iter()
                    .chain(&span.ends)
                    .any(|id| part.steps.contains(id))
                && span.owners.iter().any(|owners| owners.contains(body))
        })
    }

    /// Reads what the steps of the noted differences work on.
    pub fn read(&mut self, features: &[Feature]) {
        if self.spans.is_empty() {
            return;
        }
        for feature in features {
            let id = feature.id.as_str();
            if let Some(component) = &feature.component {
                self.components
                    .insert(id.to_owned(), component.as_str().to_owned());
            }
            let works = serde_json::to_value(&feature.definition)
                .ok()
                .and_then(|row| works(&row));
            if let Some(works) = works {
                self.works.insert(id.to_owned(), works);
            }
        }
    }

    /// Whether the difference `step` ends shows its change to a body of `part`: a record that only
    /// bodies of the part ever hold changed, and no other step there can have done it. `apart`
    /// says whether a body has nothing to do with the part.
    pub fn shows(&self, step: &str, part: &Part, apart: &dyn Fn(&str) -> bool) -> bool {
        let mut spans = self
            .spans
            .iter()
            .filter(|span| span.ends.as_deref() == Some(step));
        let (Some(span), None) = (spans.next(), spans.next()) else {
            return false;
        };
        let own = |owners: &BTreeSet<String>| {
            !owners.is_empty() && owners.iter().all(|body| part.bodies.contains(body))
        };
        !self.gives
            && span.owners.iter().any(own)
            && span.others.iter().all(|other| {
                !part.steps.contains(other)
                    && self.works.get(other).is_some_and(|works| {
                        (!works.makes || self.elsewhere(step, other, part))
                            && works.bodies.iter().all(|body| apart(body))
                            && works.makers.iter().all(|by| {
                                span.others.contains(by) && self.elsewhere(step, by, part)
                            })
                    })
            })
    }

    /// Whether `maker` made its body in another component than `step`'s and outside the part. That
    /// is where the body still is only when `maker` stands in the same difference, whose steps are
    /// all asked: before it, a step could have joined the body to one of the part's.
    fn elsewhere(&self, step: &str, maker: &str, part: &Part) -> bool {
        let component = |id: &str| self.components.get(id);
        !part.steps.contains(maker)
            && self.works.get(maker).is_some_and(|works| works.makes)
            && component(maker)
                .zip(component(step))
                .is_some_and(|(theirs, ours)| theirs != ours)
    }
}

/// What the step with the definition `row` works on. `None` when it doesn't say all of it.
fn works(row: &Value) -> Option<Works> {
    let text = |at: &str| row.pointer(at).and_then(Value::as_str);
    match text("/operation/kind")? {
        "extrude" | "revolve" => match text("/operation/value/output/boolean/kind")? {
            "new_body" => Some(Works {
                makes: true,
                ..Works::default()
            }),
            "apply" => {
                let targets = row.pointer("/operation/value/output/boolean/targets")?;
                (targets.get("kind")?.as_str()? == "selected").then_some(())?;
                picked(targets)
            }
            _ => None,
        },
        "delete_bodies" => {
            (text("/operation/value/retain")? == "delete_selected").then_some(())?;
            picked(row.pointer("/operation/value/bodies")?)
        }
        _ => None,
    }
}

/// The bodies a selection names, each by its id or by the step that made it.
fn picked(selection: &Value) -> Option<Works> {
    let picks = selection.get("picks")?;
    (picks.get("kind")?.as_str()? == "named").then_some(())?;
    let picks = picks.get("value")?.as_array()?;
    let mut out = Works::default();
    for pick in picks {
        let resolved = pick.get("resolved").and_then(Value::as_array);
        if let Some(resolved) = resolved.filter(|rows| !rows.is_empty()) {
            for row in resolved {
                out.bodies.insert(body(row)?.to_owned());
            }
            continue;
        }
        let target = pick.get("target")?;
        let text = |at: &str| target.pointer(at).and_then(Value::as_str);
        match (text("/kind")?, text("/value/kind")) {
            ("entity", Some("generated")) => {
                (text("/value/value/kind")? == "body").then_some(())?;
                out.makers.insert(text("/value/value/feature")?.to_owned());
            }
            ("entity", Some("body")) => {
                out.bodies.insert(body(target.get("value")?)?.to_owned());
            }
            _ => return None,
        }
    }
    (!picks.is_empty()).then_some(out)
}

/// The id of a body `row` refers to.
fn body(row: &Value) -> Option<&str> {
    (row.get("kind")?.as_str()? == "body").then_some(())?;
    row.get("value")?.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A step that makes a body in the shared difference can only be left out of account when
    /// that body is known to be in another component.
    #[test]
    fn a_body_made_in_the_shared_difference_is_elsewhere_only_when_its_component_says_so() {
        let set = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect();
        let part = Part {
            steps: set(&["step"]),
            bodies: set(&["body"]),
        };
        let shows = |component: Option<&str>| {
            let mut shared = Shared::default();
            shared.add(
                &["maker", "step"],
                Some("step"),
                BTreeSet::from([set(&["body"])]),
            );
            let makes = Works {
                makes: true,
                ..Works::default()
            };
            shared.works.insert("maker".to_owned(), makes);
            let stated = [("step", Some("ours")), ("maker", component)];
            for (id, component) in stated {
                let component = component.map(|component| (id.to_owned(), component.to_owned()));
                shared.components.extend(component);
            }
            shared.shows("step", &part, &|_| true)
        };
        assert!(shows(Some("other")));
        // The part's own component, though the part does not hold the step.
        assert!(!shows(Some("ours")));
        assert!(!shows(None));
    }
}
