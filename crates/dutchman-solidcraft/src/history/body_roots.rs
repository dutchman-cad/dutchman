//! A part whose bodies each have their own history, such as several `FreeCAD` Bodies.
//!
//! The projection marks each step with the root that lists it, and only for roots that hold
//! exactly one solid by definition. A step is written to change that solid and no other: the
//! first step of a later root makes it, and every step after that names it. The first root's
//! steps come before any other solid exists, so they are written as for a part of one body.

use std::collections::{BTreeMap, BTreeSet};

use dutchman_core::{FeatureOutcome, FeatureStatus, Report, Severity};
use serde_json::{json, Value};

use super::{keeps_bodies, Context, History};

/// The roots of a history whose bodies are kept apart. Empty for every other history.
#[derive(Clone, Debug, Default)]
pub(crate) struct Bodies {
    /// The root of each source step, by source feature id.
    pub(crate) steps: BTreeMap<String, String>,
    /// The root of each written feature, by its id.
    written: BTreeMap<u64, String>,
    /// The name of each later root's body.
    names: BTreeMap<String, String>,
    /// The root whose steps come first.
    first: Option<String>,
    /// A step names the body of a later root, which only `SolidCraft` output can keep to.
    pub(crate) scoped: bool,
}

/// What mapping holds for each root while it works through them.
#[derive(Default)]
pub(super) struct Turns {
    pub(super) bodies: Bodies,
    current: Option<String>,
    /// Whether each root has a body, and why its history stopped.
    state: BTreeMap<Option<String>, (bool, Option<String>)>,
    first_stop: Option<String>,
    built: bool,
    /// The target can't name the bodies a step works on.
    older: bool,
}

fn root_of(feature: &Value) -> Option<&str> {
    feature
        .pointer("/source_properties/body_root")
        .and_then(Value::as_str)
}

impl Turns {
    pub(super) fn of(features: &[&Value], target: crate::SolidCraftVersion) -> Self {
        let older = target < crate::SolidCraftVersion::V0_60_0;
        let mut bodies = Bodies {
            first: features
                .iter()
                .find_map(|feature| root_of(feature))
                .map(str::to_owned),
            ..Bodies::default()
        };
        if !older {
            bodies.steps = features
                .iter()
                .filter_map(|feature| {
                    let id = feature.get("id")?.as_str()?;
                    Some((id.to_owned(), root_of(feature)?.to_owned()))
                })
                .collect();
        }
        Self {
            bodies,
            older,
            ..Self::default()
        }
    }

    /// Whether the current step is one of several bodies'.
    pub(super) fn rooted(&self) -> bool {
        self.current.is_some()
    }

    /// Whether the current step belongs to a root after the first.
    pub(super) fn later(&self) -> bool {
        self.current.is_some() && self.current != self.bodies.first
    }

    /// Moves to the root of `feature`. `builds` and `blocked` are each root's own, so a root
    /// that stops does not stop another, and no root takes another's body for its own.
    pub(super) fn turn(
        &mut self,
        feature: &Value,
        builds: &mut bool,
        blocked: &mut Option<String>,
    ) {
        let next = root_of(feature).map(str::to_owned);
        if next == self.current {
            return;
        }
        let left = std::mem::replace(&mut self.current, next);
        self.built |= *builds;
        if self.first_stop.is_none() {
            self.first_stop.clone_from(blocked);
        }
        self.state.insert(left, (*builds, blocked.take()));
        let (has_body, stop) = self.state.remove(&self.current).unwrap_or_default();
        *builds = has_body;
        *blocked = stop;
    }

    /// Puts together what the whole history holds: a body when any root has one, and the
    /// first stop.
    pub(super) fn finish(&mut self, builds: &mut bool, blocked: &mut Option<String>) {
        *builds |= self.built;
        if self.first_stop.is_some() {
            *blocked = self.first_stop.take();
        }
    }

    /// Records the root of the written feature `id`.
    pub(super) fn written(&mut self, id: u64) {
        if let Some(root) = self.current.as_ref().filter(|_| !self.older) {
            self.bodies.written.insert(id, root.clone());
        }
    }

    /// Keeps the features of one step of a later root on that root's body: those in
    /// `emitted`, those waiting in `ctx.extra` and `last`. `named` counts the bodies `ctx` had
    /// named, and had generated names for, before the step.
    pub(super) fn place(
        &mut self,
        emitted: &mut [Value],
        last: Option<&mut Value>,
        ctx: &mut Context,
        named: (usize, usize),
    ) -> Result<(), String> {
        let Some(root) = self.current.clone().filter(|_| self.later()) else {
            return Ok(());
        };
        if self.older {
            ctx.named_bodies.truncate(named.0);
            return Err(format!(
                "the independent root {root} is kept as imported geometry; multiple modeling timelines are not supported yet by this SolidCraft version"
            ));
        }
        let had_name = self.bodies.names.contains_key(&root);
        let mut extra = std::mem::take(&mut ctx.extra);
        // Names in use before this step: the step's own are not a reason to rename it.
        let taken: BTreeSet<String> = self
            .bodies
            .names
            .values()
            .chain(
                ctx.named_bodies
                    .iter()
                    .take(named.0)
                    .map(|(_, known)| known),
            )
            .chain(
                ctx.generated_bodies
                    .iter()
                    .take(named.1)
                    .map(|(_, known)| known),
            )
            .cloned()
            .collect();
        let result = emitted
            .iter_mut()
            .chain(extra.iter_mut())
            .chain(last)
            .try_for_each(|feature| self.keep(&root, feature, &taken, ctx, named));
        ctx.extra = extra;
        if result.is_err() {
            ctx.named_bodies.truncate(named.0);
            ctx.generated_bodies.truncate(named.1);
            if !had_name {
                self.bodies.names.remove(&root);
            }
        }
        result
    }

    /// Writes into one feature of the later root `root` which body it works on.
    fn keep(
        &mut self,
        root: &str,
        feature: &mut Value,
        taken: &BTreeSet<String>,
        ctx: &mut Context,
        named: (usize, usize),
    ) -> Result<(), String> {
        if keeps_bodies(feature) || feature.get("suppressed").and_then(Value::as_bool) == Some(true)
        {
            return Ok(());
        }
        let kind = feature
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let makes = kind == "import"
            || feature.get("operation").and_then(Value::as_str) == Some("new_body");
        let Some(name) = self.bodies.names.get(root).cloned() else {
            if !makes {
                return Err("its body's first step makes no body that later steps can name; this is not supported yet beside other bodies".to_owned());
            }
            let stated =
                match feature.get("body_names").and_then(Value::as_array) {
                    None => None,
                    Some(names) => match names.as_slice() {
                        [one] => one.as_str().map(str::to_owned),
                        _ => return Err(
                            "it makes several bodies, and its source body holds exactly one solid"
                                .to_owned(),
                        ),
                    },
                };
            if stated.is_none() && kind == "import" {
                return Err("the body it imports has no name that later steps can use".to_owned());
            }
            // `Body1` and on are the names SolidCraft gives bodies nothing names.
            let base = stated.clone().unwrap_or_else(|| "Timeline body".to_owned());
            let default = base.strip_prefix("Body").is_some_and(|number| {
                !number.is_empty()
                    && !number.starts_with('0')
                    && number.bytes().all(|byte| byte.is_ascii_digit())
            });
            let mut name = base.clone();
            let mut next = 2_usize;
            while taken.contains(&name) || (default && name == base) {
                name = format!("{base} ({next})");
                next = next.saturating_add(1);
            }
            if let Some(old) = stated.filter(|old| *old != name) {
                let new = ctx.named_bodies.iter_mut().skip(named.0);
                let generated = ctx.generated_bodies.iter_mut().skip(named.1);
                for known in new
                    .map(|(_, known)| known)
                    .chain(generated.map(|(_, known)| known))
                {
                    if *known == old {
                        known.clone_from(&name);
                    }
                }
                if let Some(look) = ctx.looks.remove(&old) {
                    ctx.looks.insert(name.clone(), look);
                }
            }
            if let Some(fields) = feature.as_object_mut() {
                fields.insert("body_names".to_owned(), json!([name]));
            }
            self.bodies.names.insert(root.to_owned(), name);
            return Ok(());
        };
        if makes {
            return Err(
                "it starts a second body, and its source body holds exactly one solid".to_owned(),
            );
        }
        let (key, value) = match kind.as_str() {
            "extrude" | "revolve" | "sweep" | "loft" | "hole" | "coil" => {
                ("targets", json!([name]))
            }
            "box" | "cylinder" | "cone" | "sphere" | "torus" => ("participants", json!([name])),
            "pattern" | "mirror" if feature.get("bodies").is_none() => {
                ("participants", json!([name]))
            }
            "fillet" | "chamfer" => ("body", json!(name)),
            _ => {
                return Err(format!(
                    "a {kind} step can't be kept on one of several bodies yet"
                ))
            }
        };
        // What the step already names has to be this body.
        for stated in ["targets", "participants", "body", "target"] {
            if feature
                .get(stated)
                .is_some_and(|other| *other != json!([name]) && *other != json!(name))
            {
                return Err(
                    "it names a body of another root, and a step changes only the body of its own"
                        .to_owned(),
                );
            }
        }
        if let Some(fields) = feature.as_object_mut() {
            fields.insert(key.to_owned(), value);
        }
        self.bodies.scoped = true;
        Ok(())
    }
}

/// A step's stored state holds only its own root's body, while a replay also holds the
/// bodies of the roots before it. Adds those as each stood after its last kept step. Where
/// one of them has no stored state, the step has none either.
pub(super) fn add_earlier_bodies(history: &mut History) {
    let mut last = BTreeMap::new();
    for feature in &history.features {
        if keeps_bodies(feature) {
            continue;
        }
        let Some(id) = feature.get("id").and_then(Value::as_u64) else {
            continue;
        };
        let Some(root) = history.roots.written.get(&id) else {
            continue;
        };
        let own = history.stored_bodies.get(&id).cloned();
        if let Some(own) = &own {
            let mut all = own.clone();
            let mut complete = true;
            for (other, bodies) in &last {
                if *other == root {
                    continue;
                }
                match bodies {
                    Some(bodies) => all.extend(Vec::clone(bodies)),
                    None => complete = false,
                }
            }
            if complete {
                history.stored_bodies.insert(id, all);
            } else {
                history.stored_bodies.remove(&id);
            }
        }
        last.insert(root, own);
    }
}

/// Says how many steps of each body were rebuilt.
pub(crate) fn report(history: &History, outcomes: &[FeatureOutcome], report: &mut Report) {
    let mut counts: Vec<(&str, usize, usize)> = Vec::new();
    for outcome in outcomes {
        let Some(root) = outcome
            .source_id
            .as_deref()
            .and_then(|id| history.roots.steps.get(id))
        else {
            continue;
        };
        if outcome.status == FeatureStatus::NotNeeded {
            continue;
        }
        let rebuilt = usize::from(matches!(
            outcome.status,
            FeatureStatus::Mapped | FeatureStatus::Frozen
        ));
        match counts.iter_mut().find(|(known, ..)| *known == root) {
            Some((_, done, total)) => {
                *done = done.saturating_add(rebuilt);
                *total = total.saturating_add(1);
            }
            None => counts.push((root, rebuilt, 1)),
        }
    }
    for (number, (root, done, total)) in counts.iter().enumerate() {
        let label = history.roots.names.get(*root).map_or_else(
            || format!("{}", number.saturating_add(1)),
            |name| format!("\"{name}\""),
        );
        report.push(
            Severity::Info,
            "body history",
            format!("body {label}: {done} of {total} steps rebuilt"),
        );
    }
}

/// For an output that writes no body targets: where a later root has a step that needs one,
/// its steps are not written. Returns why, for the history.
pub(crate) fn without_targets(roots: &Bodies, outcomes: &mut [FeatureOutcome]) -> Option<String> {
    if !roots.scoped {
        return None;
    }
    let mut why = None;
    for outcome in outcomes {
        let Some(root) = outcome
            .source_id
            .as_deref()
            .and_then(|id| roots.steps.get(id))
        else {
            continue;
        };
        if roots.first.as_ref() == Some(root)
            || !matches!(
                outcome.status,
                FeatureStatus::Mapped | FeatureStatus::Frozen
            )
        {
            continue;
        }
        let reason = format!(
            "the independent root {root} is kept as imported geometry; multiple modeling timelines are not supported yet in this output"
        );
        why.get_or_insert_with(|| {
            format!(
                "{}: {reason}",
                outcome.name.as_deref().unwrap_or("Unnamed step")
            )
        });
        outcome.status = FeatureStatus::Blocked;
        outcome.reason = Some(reason);
    }
    why
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn step(root: &str, id: &str) -> Value {
        json!({"id": id, "source_properties": {"body_root": root}})
    }

    fn turns(features: &[&Value]) -> Turns {
        Turns::of(features, crate::SolidCraftVersion::V0_60_0)
    }

    fn pad(operation: &str, name: Option<&str>) -> Value {
        let mut pad = json!({"type": "extrude", "operation": operation});
        if let Some(name) = name {
            pad["body_names"] = json!([name]);
        }
        pad
    }

    /// Maps one step of the root of `feature` that writes `built`.
    fn place(
        turns: &mut Turns,
        ctx: &mut Context,
        feature: &Value,
        mut built: Value,
    ) -> Result<Value, String> {
        let (mut builds, mut blocked) = (ctx.builds, None);
        turns.turn(feature, &mut builds, &mut blocked);
        turns.place(&mut [], Some(&mut built), ctx, (0, 0))?;
        Ok(built)
    }

    #[test]
    fn each_later_body_is_made_by_its_first_step_and_named_by_every_other() {
        let (a, b, c) = (step("a", "1"), step("b", "2"), step("c", "3"));
        let model = json!({});
        let mut ctx = Context::testing(&model);
        let mut turns = turns(&[&a, &b, &c]);
        // The first root is written as for a part of one body.
        let first = place(&mut turns, &mut ctx, &a, pad("new_body", Some("A"))).unwrap();
        assert!(first.get("targets").is_none());
        place(&mut turns, &mut ctx, &b, pad("new_body", Some("B"))).unwrap();
        // B overlaps A in the source; its cut still names B alone.
        let cut = place(&mut turns, &mut ctx, &b, pad("cut", None)).unwrap();
        assert_eq!(cut["targets"], json!(["B"]));
        let round = place(&mut turns, &mut ctx, &b, json!({"type": "fillet"})).unwrap();
        assert_eq!(round["body"], "B");
        let copies = place(&mut turns, &mut ctx, &b, json!({"type": "pattern"})).unwrap();
        assert_eq!(copies["participants"], json!(["B"]));
        place(&mut turns, &mut ctx, &c, pad("new_body", None)).unwrap();
        let join = place(&mut turns, &mut ctx, &c, pad("join", None)).unwrap();
        assert_eq!(join["targets"], json!(["Timeline body"]));
        assert!(turns.bodies.scoped);
    }

    #[test]
    fn a_step_that_needs_another_body_is_refused() {
        let (a, b) = (step("a", "1"), step("b", "2"));
        let model = json!({});
        let mut ctx = Context::testing(&model);
        let mut turns = turns(&[&a, &b]);
        assert!(place(&mut turns, &mut ctx, &b, pad("cut", None)).is_err());
        place(&mut turns, &mut ctx, &b, pad("new_body", Some("B"))).unwrap();
        let mut cut = pad("cut", None);
        cut["targets"] = json!(["B", "A"]);
        let why = place(&mut turns, &mut ctx, &b, cut).unwrap_err();
        assert!(why.contains("another root"), "{why}");
        assert!(place(&mut turns, &mut ctx, &b, pad("new_body", None)).is_err());
        assert!(place(&mut turns, &mut ctx, &b, json!({"type": "shell"})).is_err());
    }

    #[test]
    fn a_default_name_is_not_taken_over() {
        let (a, b) = (step("a", "1"), step("b", "2"));
        let model = json!({});
        let mut ctx = Context::testing(&model);
        let mut turns = turns(&[&a, &b]);
        let made = place(&mut turns, &mut ctx, &b, pad("new_body", Some("Body1"))).unwrap();
        assert_eq!(made["body_names"], json!(["Body1 (2)"]));
    }

    #[test]
    fn a_root_that_stops_costs_only_itself() {
        let (a, b, c) = (step("a", "1"), step("b", "2"), step("c", "3"));
        let mut turns = turns(&[&a, &b, &c]);
        let (mut builds, mut blocked) = (false, None);
        turns.turn(&a, &mut builds, &mut blocked);
        builds = true;
        turns.turn(&b, &mut builds, &mut blocked);
        assert!(!builds && blocked.is_none());
        blocked = Some("refused".to_owned());
        turns.turn(&c, &mut builds, &mut blocked);
        assert!(!builds && blocked.is_none());
        turns.finish(&mut builds, &mut blocked);
        assert!(builds);
        assert_eq!(blocked.as_deref(), Some("refused"));
    }

    #[test]
    fn a_part_of_one_body_is_left_alone() {
        let feature = json!({"id": "1", "source_properties": {}});
        let model = json!({});
        let mut ctx = Context::testing(&model);
        let mut turns = turns(&[&feature]);
        let cut = place(&mut turns, &mut ctx, &feature, pad("cut", None)).unwrap();
        assert_eq!(cut, pad("cut", None));
        assert!(turns.bodies.steps.is_empty());
    }
}
