//! Booleans whose operands are named only by the step that made them.
//!
//! FreeCAD's Part workbench combines whole objects. An object that a Boolean used up is hidden
//! and the file stores no body for it, so nothing but the step names the operand. The timeline
//! says where that step stands and what later uses it, which is enough to follow its one body.
//!
//! A SolidCraft Combine changes its target in place and either keeps or uses up all its tools.
//! An object that is also shown, or that a later step uses, must outlive the Boolean. One
//! Boolean is therefore written as, in this order and only where needed:
//!
//! 1. a copy of the base, when the base must stay;
//! 2. a Combine with the tools nothing else needs, which uses them up;
//! 3. a Combine with the tools that must stay, which keeps them;
//! 4. a move of the result, when the Boolean itself is placed.
//!
//! Only a Boolean with at least one operand that states no body comes here. Every other one
//! keeps the selection paths of the parent module.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::super::json::{kind, payload, text, xyz};
use super::super::sketch::Sketches;
use super::super::{
    primitive, set_dependencies, set_operation, suppressed, unsupported_envelope, Header, Plan,
    Rows,
};
use crate::{Report, Severity};

/// The loss code of a join that SolidCraft needs no Combine for.
const CODE_APART: &str = "design-history/join-of-separate-solids";

/// The most operands one Boolean may name.
const MAX_OPERANDS: usize = 10_000;

/// How far a placement may be from a rotation and a shift.
const RIGID: f64 = 1e-9;

/// The body a step's result is, under the step and identity that first named it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Body {
    feature: String,
    local: String,
}

/// A row written beside the Boolean's own.
#[derive(Clone, Debug)]
pub(in super::super) struct Extra {
    id: String,
    name: String,
    operation: Value,
    dependencies: Vec<String>,
    outputs: Vec<String>,
}

/// The rows one Boolean is written as.
#[derive(Clone, Debug)]
pub(in super::super) struct Combine {
    before: Vec<Extra>,
    operation: Value,
    dependencies: Vec<String>,
    after: Vec<Extra>,
    /// How many solids the join leaves apart, when it is written without a Combine.
    apart: Option<usize>,
}

/// The Booleans of a timeline that name an operand only by its step.
#[derive(Default)]
pub(in super::super) struct Steps {
    pub(in super::super) combines: BTreeMap<String, Result<Combine, String>>,
    /// Result rows of the steps whose bodies the source does not store.
    pub(in super::super) results: Vec<Value>,
}

/// What a step does to an object it names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Base,
    Tool { kept: bool },
    Change,
    Read,
}

/// The steps a selection names, each with whether the source also resolved a body for it.
/// `None` when the selection has any other form; an absent selection names none.
fn picks(selection: Option<&Value>) -> Option<Vec<(&str, bool)>> {
    let Some(selection) = selection.filter(|value| !value.is_null()) else {
        return Some(Vec::new());
    };
    if selection
        .as_object()?
        .keys()
        .any(|key| !matches!(key.as_str(), "at" | "picks" | "native"))
        || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
    {
        return None;
    }
    let at = selection.get("at")?;
    let pinned = match kind(at)? {
        "input" | "current" if at.as_object()?.len() == 1 => None,
        "pinned" if at.as_object()?.len() == 2 => {
            let position = payload(at);
            if kind(position) != Some("after")
                || position.as_object()?.len() != 2
                || position.pointer("/value/kind")?.as_str()? != "feature"
                || position.get("value")?.as_object()?.len() != 2
            {
                return None;
            }
            Some(position.pointer("/value/value")?.as_str()?)
        }
        _ => return None,
    };
    selection
        .pointer("/picks/value")?
        .as_array()
        .filter(|picks| picks.len() <= MAX_OPERANDS)?
        .iter()
        .map(|pick| {
            // The source's own name for the pick says nothing the target does not.
            if pick
                .as_object()?
                .keys()
                .any(|key| !matches!(key.as_str(), "target" | "resolved" | "native"))
            {
                return None;
            }
            let target = pick.get("target")?;
            if target.as_object()?.len() != 2 {
                return None;
            }
            (kind(target) == Some("feature_result"))
                .then(|| payload(target).as_str())
                .flatten()
                .filter(|step| pinned.is_none_or(|pinned| pinned == *step))
                .map(|step| {
                    let resolved = pick
                        .get("resolved")
                        .and_then(Value::as_array)
                        .is_some_and(|bodies| !bodies.is_empty());
                    (step, resolved)
                })
        })
        .collect()
}

fn operation<'p>(plan: &'p Plan, id: &str) -> Option<&'p Value> {
    plan.features.get(id)?.pointer("/definition/operation")
}

/// Whether the source runs the step. A state it does not state is an active step.
fn active(plan: &Plan, id: &str) -> bool {
    plan.features
        .get(id)
        .is_some_and(|feature| matches!(suppressed(feature), Ok(None | Some(false))))
}

/// Whether a Boolean names an operand by its step alone, and every other one by its step too.
fn applies(plan: &Plan, id: &str) -> bool {
    let Some(operation) = operation(plan, id).filter(|op| kind(op) == Some("combine")) else {
        return false;
    };
    let value = payload(operation);
    let (Some(target), Some(tools)) = (picks(value.get("target")), picks(value.get("tools")))
    else {
        return false;
    };
    active(plan, id) && target.iter().chain(&tools).any(|(_, resolved)| !resolved)
}

/// The steps whose final bodies [`collect`] asks for.
pub(in super::super) fn named(plan: &Plan) -> BTreeSet<String> {
    let mut named = BTreeSet::new();
    for id in plan.order.members.iter().filter(|id| applies(plan, id)) {
        named.insert(id.clone());
        let value = operation(plan, id).map_or(&Value::Null, payload);
        for selection in ["target", "tools"] {
            named.extend(
                picks(value.get(selection))
                    .into_iter()
                    .flatten()
                    .map(|(step, _)| step.to_owned()),
            );
        }
    }
    named
}

/// Follows the bodies through the timeline. `shown` holds the bodies of the final model that
/// each step in [`named`] made.
pub(in super::super) fn collect(
    plan: &Plan,
    sketches: &Sketches<'_>,
    shown: &BTreeMap<String, Vec<String>>,
) -> Steps {
    let wanted: Vec<&String> = plan
        .order
        .members
        .iter()
        .filter(|id| applies(plan, id))
        .collect();
    if wanted.is_empty() {
        return Steps::default();
    }
    let mut stored: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for row in &plan.result_topologies {
        if let Some(step) = text(row, "output_of") {
            stored.entry(step).or_default().extend(
                super::super::json::rows(row, "members")
                    .filter(|member| kind(member) == Some("body"))
                    .filter_map(|member| text(member, "id")),
            );
        }
    }
    let mut walk = Walk {
        plan,
        sketches,
        shown,
        stored,
        uses: uses(plan),
        results: BTreeMap::new(),
        makers: BTreeMap::new(),
    };
    let mut combines = BTreeMap::new();
    for id in wanted {
        let built = walk.combine(id);
        combines.insert(id.clone(), built);
    }
    let results = walk
        .makers
        .iter()
        .filter(|(maker, _)| {
            walk.stored
                .get(maker.as_str())
                .is_none_or(|bodies| bodies.is_empty())
        })
        .map(|(maker, local)| {
            json!({"id":format!("design-result:{maker}"),"output_of":maker,
                "members":[{"kind":"body","id":local}]})
        })
        .collect();
    Steps { combines, results }
}

/// Every active step that uses the result of an earlier one as a body, by the step it uses.
fn uses(plan: &Plan) -> BTreeMap<String, Vec<(usize, String, Use)>> {
    let mut uses: BTreeMap<String, Vec<(usize, String, Use)>> = BTreeMap::new();
    for (position, id) in plan.order.members.iter().enumerate() {
        let Some(operation) = operation(plan, id).filter(|_| active(plan, id)) else {
            continue;
        };
        let value = payload(operation);
        let mut found: Vec<(&str, Use)> = Vec::new();
        let within = |value: &Value, how: Use| {
            let mut names = Vec::new();
            crate::assembly::strings(value, &mut names);
            names
                .into_iter()
                .filter(|name| *name != id.as_str())
                .filter_map(|name| Some((plan.features.get_key_value(name)?.0.as_str(), how)))
                .collect::<BTreeMap<_, _>>()
        };
        match kind(operation) {
            Some("combine") => {
                let kept = text(value, "tools_after") == Some("kept");
                for (selection, how) in [("target", Use::Base), ("tools", Use::Tool { kept })] {
                    if let Some(selection) = value.get(selection) {
                        found.extend(within(selection, how));
                    }
                }
            }
            Some(
                "fillet" | "chamfer" | "shell" | "draft" | "offset" | "thread" | "hole"
                | "move_faces" | "delete_faces" | "replace_faces" | "split" | "transform_bodies",
            ) => found.extend(within(value, Use::Change)),
            Some("pattern") => found.extend(within(value, Use::Read)),
            // A profile or an end taken from a body leaves the body alone; a Boolean result
            // changes the bodies it names.
            Some(
                "primitive" | "extrude" | "revolve" | "sweep" | "helical_sweep" | "loft" | "coil",
            ) => {
                if let Some(output) = value.get("output") {
                    found.extend(within(output, Use::Change));
                }
            }
            _ => {}
        }
        for (step, how) in found {
            uses.entry(step.to_owned())
                .or_default()
                .push((position, id.clone(), how));
        }
    }
    uses
}

struct Walk<'p, 's> {
    plan: &'p Plan,
    sketches: &'p Sketches<'s>,
    shown: &'p BTreeMap<String, Vec<String>>,
    /// The result bodies the source stores, by step.
    stored: BTreeMap<&'p str, Vec<&'p str>>,
    uses: BTreeMap<String, Vec<(usize, String, Use)>>,
    /// The body each Boolean followed so far leaves, or none when it was refused.
    results: BTreeMap<String, Option<Body>>,
    /// The steps that made a body an operand is, with the body's identity.
    makers: BTreeMap<String, String>,
}

/// One operand, once it is proven to be one body at the Boolean's place in the timeline.
struct Operand {
    step: String,
    body: Body,
    /// The final model shows it.
    shown: bool,
    /// A later step uses it, or the source says it stays.
    needed: bool,
}

impl Operand {
    fn stays(&self) -> bool {
        self.shown || self.needed
    }
}

impl Walk<'_, '_> {
    fn name(&self, id: &str) -> String {
        self.plan
            .features
            .get(id)
            .and_then(|feature| text(feature, "name"))
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(id)
            .to_owned()
    }

    fn shown(&self, id: &str) -> &[String] {
        self.shown.get(id).map_or(&[], Vec::as_slice)
    }

    /// The bodies the source states the step made: those it stores and those it shows.
    fn stated(&self, id: &str) -> BTreeSet<&str> {
        self.stored
            .get(id)
            .into_iter()
            .flatten()
            .copied()
            .chain(self.shown(id).iter().map(String::as_str))
            .collect()
    }

    fn used_after(&self, id: &str, position: usize) -> bool {
        self.uses
            .get(id)
            .into_iter()
            .flatten()
            .any(|(at, _, _)| *at > position)
    }

    fn combine(&mut self, id: &str) -> Result<Combine, String> {
        // A refused Boolean has no body a later one could use.
        self.results.insert(id.to_owned(), None);
        let plan = self.plan;
        let feature = plan.features.get(id).ok_or("its feature is missing")?;
        if let Some(reason) = plan.order.refusals.get(id) {
            return Err(reason.clone());
        }
        // The result's own placement is read below; everything else is refused as usual.
        let mut unplaced = feature.clone();
        if let Some(fields) = unplaced.as_object_mut() {
            fields.remove("placement");
        }
        if let Some(reason) = unsupported_envelope(&unplaced) {
            return Err(reason);
        }
        let value = operation(plan, id).ok_or("its operation is missing")?;
        let normalized = super::normalize(value)?;
        let op = text(payload(&normalized), "op")
            .filter(|op| matches!(*op, "join" | "cut" | "intersect"))
            .ok_or("its boolean operation is not supported yet")?
            .to_owned();
        let kept = payload(&normalized)
            .get("keep_tools")
            .and_then(Value::as_bool)
            == Some(true);
        let motion = motion(feature)?;
        let value = payload(value);
        let malformed = "its Boolean operands are not named by their steps";
        let target = picks(value.get("target")).ok_or(malformed)?;
        let tools = picks(value.get("tools")).ok_or(malformed)?;
        if target.iter().chain(&tools).any(|(_, resolved)| *resolved) {
            return Err(
                "mixing resolved bodies with step-only Boolean operands is not supported yet"
                    .into(),
            );
        }
        // A cut has one base and it comes first. A join or an intersection has equal
        // operands, which a source may list on either side.
        if op == "cut" && target.len() != 1 {
            return Err(format!(
                "its cut names {} base objects; exactly one is supported",
                target.len()
            ));
        }
        let bases = target.len();
        let mut operands: Vec<Operand> = Vec::new();
        for (index, (step, resolved)) in target.into_iter().chain(tools).enumerate() {
            let operand = self.operand(step, id, kept && index >= bases, resolved)?;
            if operands
                .iter()
                .any(|known| known.step == operand.step || known.body == operand.body)
            {
                return Err(format!("it uses “{}” twice", self.name(step)));
            }
            operands.push(operand);
        }
        if operands.len() < 2 {
            return Err("it names fewer than two objects to combine".into());
        }
        let position = plan
            .positions
            .get(id)
            .copied()
            .ok_or("its place in the timeline is missing")?;
        let used = self.used_after(id, position);
        let made = self.stated(id).len();
        if op == "join" && made > 1 {
            return self.apart(id, &operands, made, used || motion.is_some());
        }
        if made > 1 {
            return Err(format!(
                "“{}” is {made} separate bodies in the source; a multi-body {op} result is not supported yet",
                self.name(id)
            ));
        }
        let first = if op == "cut" {
            0
        } else {
            operands
                .iter()
                .position(|operand| !operand.stays())
                .unwrap_or(0)
        };
        let base = operands.remove(first);
        let tools = operands;
        let mut dependencies: BTreeSet<String> = tools
            .iter()
            .flat_map(|tool| [tool.step.clone(), tool.body.feature.clone()])
            .chain([base.step.clone(), base.body.feature.clone()])
            .collect();
        let mut before = Vec::new();
        let mut body = base.body.clone();
        // Where nothing states the Boolean's own result, the final body under its base's name
        // is that result, as in a source whose Booleans change their target in place.
        if base.needed || (base.shown && (used || !self.shown(id).is_empty())) {
            let copy = format!("{id}/copy");
            let output = match self.shown(id) {
                [output] => output.clone(),
                _ => format!("{copy}/body"),
            };
            before.push(Extra {
                id: copy.clone(),
                name: format!("Copy of {}", self.name(&base.step)),
                operation: json!({"kind":"move_body","value":{"bodies":generated([&base.body]),
                    "copies":1,"translation":xyz([0.0; 3])}}),
                dependencies: vec![base.body.feature.clone()],
                outputs: vec![output.clone()],
            });
            dependencies.insert(copy.clone());
            self.makers.insert(copy.clone(), output.clone());
            body = Body {
                feature: copy,
                local: output,
            };
        }
        let (stay, go): (Vec<&Operand>, Vec<&Operand>) =
            tools.iter().partition(|tool| tool.stays());
        let combined = |tools: &[&Operand], keep: bool| {
            json!({"kind":"combine","value":{"op":op,"keep_tools":keep,"operands":{
                "target":generated([&body]),
                "tools":generated(tools.iter().map(|tool| &tool.body))}}})
        };
        let operation = if op == "intersect" {
            // Combine intersects the target with the UNION of its tools. Common
            // and MultiCommon instead require the intersection of every operand.
            let mut intersections: Vec<_> = go
                .iter()
                .map(|tool| (*tool, false))
                .chain(stay.iter().map(|tool| (*tool, true)))
                .collect();
            let (last, keep) = intersections
                .pop()
                .ok_or("it names no intersection tools")?;
            for (index, (tool, keep)) in intersections.into_iter().enumerate() {
                let step = format!("{id}/intersection/{index}");
                before.push(Extra {
                    id: step.clone(),
                    name: format!("{} (operand {})", self.name(id), index + 1),
                    operation: combined(&[tool], keep),
                    dependencies: vec![body.feature.clone(), tool.body.feature.clone()],
                    outputs: Vec::new(),
                });
                dependencies.insert(step);
            }
            combined(&[last], keep)
        } else if stay.is_empty() {
            combined(&go, false)
        } else {
            if !go.is_empty() {
                let tools = format!("{id}/tools");
                before.push(Extra {
                    id: tools.clone(),
                    name: format!("{} (used up)", self.name(id)),
                    operation: combined(&go, false),
                    dependencies: go
                        .iter()
                        .map(|tool| tool.body.feature.clone())
                        .chain([body.feature.clone()])
                        .collect(),
                    outputs: Vec::new(),
                });
                dependencies.insert(tools);
            }
            combined(&stay, true)
        };
        let after = motion
            .map(|(translation, rotation)| {
                let mut value = json!({"bodies":generated([&body]),"copies":0,
                    "translation":translation});
                if let (Some(rotation), Some(fields)) = (rotation, value.as_object_mut()) {
                    fields.insert("rotation".into(), rotation);
                }
                Extra {
                    id: format!("{id}/placement"),
                    name: format!("Placement of {}", self.name(id)),
                    operation: json!({"kind":"move_body","value":value}),
                    dependencies: vec![id.to_owned(), body.feature.clone()],
                    outputs: Vec::new(),
                }
            })
            .into_iter()
            .collect();
        self.results.insert(id.to_owned(), Some(body));
        Ok(Combine {
            before,
            operation,
            dependencies: dependencies.into_iter().collect(),
            after,
            apart: None,
        })
    }

    /// A join the source keeps as several bodies. SolidCraft's Combine gives one body, so it is
    /// written only where the join changes nothing: each operand is one connected solid, and
    /// there are as many results as operands, so no two of them meet.
    fn apart(
        &self,
        id: &str,
        operands: &[Operand],
        made: usize,
        followed: bool,
    ) -> Result<Combine, String> {
        let connected = operands.iter().all(|operand| {
            operation(self.plan, &operand.step).is_some_and(|op| kind(op) != Some("combine"))
        });
        if made != operands.len() || !connected || followed || operands.iter().any(Operand::stays) {
            return Err(format!(
                "“{}” is {made} separate bodies in the source, and a SolidCraft Combine gives one",
                self.name(id)
            ));
        }
        Ok(Combine {
            before: Vec::new(),
            operation: json!({"kind":"tree_node","value":{}}),
            dependencies: operands
                .iter()
                .map(|operand| operand.step.clone())
                .collect(),
            after: Vec::new(),
            apart: Some(made),
        })
    }

    /// Proves that `step` is one earlier step of the same part whose one body still exists,
    /// unchanged, where `consumer` stands.
    fn operand(
        &mut self,
        step: &str,
        consumer: &str,
        kept: bool,
        resolved: bool,
    ) -> Result<Operand, String> {
        let plan = self.plan;
        let name = self.name(step);
        let (Some(position), Some(_)) =
            (plan.positions.get(step).copied(), plan.features.get(step))
        else {
            return Err(format!("its operand “{name}” is not a step of this design"));
        };
        let at = plan
            .positions
            .get(consumer)
            .copied()
            .ok_or("its place in the timeline is missing")?;
        if position >= at {
            return Err(format!(
                "its operand “{name}” does not come earlier in the timeline"
            ));
        }
        if plan.owners.get(step) != plan.owners.get(consumer) {
            return Err(format!("its operand “{name}” belongs to another part"));
        }
        if let Some(reason) = plan.order.refusals.get(step) {
            return Err(format!("its operand “{name}” is not rebuilt: {reason}"));
        }
        if !active(plan, step) {
            return Err(format!("its operand “{name}” is suppressed"));
        }
        let made = self.stated(step).len();
        if made > 1 {
            return Err(format!(
                "its operand “{name}” made {made} bodies; exactly one is supported"
            ));
        }
        for (between, user, how) in self.uses.get(step).into_iter().flatten() {
            // A Boolean followed here leaves whatever a later step needs.
            if *between <= position || *between >= at || self.results.contains_key(user) {
                continue;
            }
            let what = match how {
                Use::Base | Use::Change => "changed",
                Use::Tool { kept: false } => "used up",
                Use::Tool { kept: true } | Use::Read => continue,
            };
            return Err(format!(
                "“{}” already {what} its operand “{name}”",
                self.name(user)
            ));
        }
        let body = self.body_of(step)?;
        // A source that keeps every object can state a tool as kept and store no body for it:
        // the tool is then hidden, and used up as far as the model shows.
        let stored = resolved
            || self
                .stored
                .get(step)
                .is_some_and(|bodies| !bodies.is_empty());
        Ok(Operand {
            step: step.to_owned(),
            body,
            shown: !self.shown(step).is_empty(),
            needed: self.used_after(step, at) || (kept && stored),
        })
    }

    /// The body a step leaves. A Boolean leaves its base, so its body is that of the step the
    /// chain of bases starts with.
    fn body_of(&mut self, step: &str) -> Result<Body, String> {
        let plan = self.plan;
        let mut current = step;
        loop {
            let name = self.name(current);
            if let Some(result) = self.results.get(current) {
                return result
                    .clone()
                    .ok_or_else(|| format!("its operand “{name}” could not be rebuilt"));
            }
            let value = operation(plan, current)
                .ok_or_else(|| format!("its operand “{name}” states no operation"))?;
            if kind(value) == Some("combine") {
                // The parent module wrote this one from the bodies the source resolved.
                let base = picks(payload(value).get("target"))
                    .as_deref()
                    .and_then(|bases| match bases {
                        [(base, _)] => Some(*base),
                        _ => None,
                    })
                    .filter(|base| {
                        matches!(
                            (plan.positions.get(*base), plan.positions.get(current)),
                            (Some(base), Some(current)) if base < current
                        )
                    })
                    .and_then(|base| plan.features.get_key_value(base))
                    .ok_or_else(|| {
                        format!("its operand “{name}” does not name the step its base comes from")
                    })?;
                current = base.0;
                continue;
            }
            self.one_solid(current, value, &name)?;
            let local = self
                .stated(current)
                .into_iter()
                .next()
                .map_or_else(|| format!("{current}/body"), str::to_owned);
            self.makers.insert(current.to_owned(), local.clone());
            return Ok(Body {
                feature: current.to_owned(),
                local,
            });
        }
    }

    /// Whether the step makes one solid of its own.
    fn one_solid(&self, id: &str, value: &Value, name: &str) -> Result<(), String> {
        let label = kind(value).unwrap_or("unknown");
        if !matches!(label, "primitive" | "extrude" | "revolve") {
            return Err(format!(
                "its operand “{name}” is made by a {label} step; only primitives, extrusions, revolutions, and Booleans are supported"
            ));
        }
        let output = payload(value).get("output").unwrap_or(&Value::Null);
        if output.get("boolean").and_then(kind) != Some("new_body") {
            return Err(format!(
                "its operand “{name}” does not make a body of its own"
            ));
        }
        if output
            .get("body")
            .is_some_and(|body| kind(body) != Some("solid"))
        {
            return Err(format!("its operand “{name}” is not a solid"));
        }
        // A profile of several separate regions makes a solid from each.
        if label != "primitive"
            && self.stated(id).is_empty()
            && !self.sketches.one_region(payload(value).get("profile"))
        {
            return Err(format!(
                "its operand “{name}” is not proven to be one solid: its profile is not one region"
            ));
        }
        Ok(())
    }
}

fn generated<'b>(bodies: impl IntoIterator<Item = &'b Body>) -> Value {
    let bodies: Vec<Value> = bodies
        .into_iter()
        .map(|body| json!({"feature":body.feature,"local_id":body.local}))
        .collect();
    json!({"kind":"generated","value":{"bodies":bodies}})
}

/// The shift, and the turn about the origin before it, that a feature's own placement moves its
/// result by. `None` when it has none or it moves nothing. The operands carry their own
/// placements, so this is the only motion the Boolean adds.
fn motion(feature: &Value) -> Result<Option<(Value, Option<Value>)>, String> {
    if feature.get("placement").is_none_or(Value::is_null) {
        return Ok(None);
    }
    let refusal = "the placement of its result is not resolved";
    let primitive::Frame { origin, x, y, z } =
        primitive::frame(feature).map_err(|_| refusal.to_owned())?;
    let dot = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let ([a, b, c], [d, e, f]) = (x, y);
    let normal = [b * f - c * e, c * d - a * f, a * e - b * d];
    if [dot(x, x), dot(y, y), dot(z, normal), dot(z, z)]
        .iter()
        .any(|length| (length - 1.0).abs() > RIGID)
        || dot(x, y).abs() > RIGID
    {
        return Err("the placement of its result is not a rotation and a shift".into());
    }
    let turn = rotation([x, y, z]);
    if turn.is_none() && origin.iter().all(|length| *length == 0.0) {
        return Ok(None);
    }
    Ok(Some((
        xyz(origin),
        turn.map(
            |(axis, angle)| json!({"origin":xyz([0.0; 3]),"direction":xyz(axis),"angle":angle}),
        ),
    )))
}

/// The axis and angle of the rotation that takes the model axes to `x`, `y` and `z`, or `None`
/// for no rotation. The largest part of the quaternion is found first, so a half turn keeps
/// its axis.
fn rotation([x, y, z]: [[f64; 3]; 3]) -> Option<([f64; 3], f64)> {
    let ([xx, xy, xz], [yx, yy, yz], [zx, zy, zz]) = (x, y, z);
    // Four times the products of each pair of the quaternion's parts, as (w, i, j, k) rows.
    let rows = [
        [1.0 + xx + yy + zz, yz - zy, zx - xz, xy - yx],
        [yz - zy, 1.0 + xx - yy - zz, xy + yx, zx + xz],
        [zx - xz, xy + yx, 1.0 - xx + yy - zz, yz + zy],
        [xy - yx, zx + xz, yz + zy, 1.0 - xx - yy + zz],
    ];
    let length = |row: &[f64; 4]| row.iter().map(|part| part * part).sum::<f64>();
    let row = rows
        .into_iter()
        .max_by(|a, b| length(a).total_cmp(&length(b)))?;
    let [w, i, j, k] = if row[0] < 0.0 {
        row.map(|part| -part)
    } else {
        row
    };
    let sine = i.hypot(j).hypot(k);
    let angle = 2.0 * sine.atan2(w);
    (angle > 1e-12).then_some(([i / sine, j / sine, k / sine], angle))
}

/// Writes the rows of one Boolean in timeline order.
pub(in super::super) fn write(
    combine: &Combine,
    header: Header,
    operation: &Value,
    out: &mut Rows,
    report: &mut Report,
) {
    let extra = |row: &Extra, out: &mut Rows| {
        let mut written = out.row(&Header {
            id: row.id.clone(),
            name: row.name.clone(),
            suppressed: header.suppressed,
            rolled_back: header.rolled_back,
            native_ref: None,
            bound: Vec::new(),
            owner: header.owner.clone(),
        });
        set_dependencies(&mut written, &row.dependencies);
        set_operation(&mut written, row.operation.clone());
        if let Some(fields) = written.as_object_mut() {
            fields.insert("outputs".into(), json!(row.outputs));
        }
        out.features.push(written);
    };
    for row in &combine.before {
        extra(row, out);
    }
    if let Some(count) = combine.apart {
        report.push_coded(
            Severity::Info,
            &header.name,
            CODE_APART,
            format!("its {count} solids do not meet and stay {count} bodies, so the join needs no step of its own"),
        );
    }
    let main = Header {
        id: header.id.clone(),
        name: header.name.clone(),
        suppressed: header.suppressed,
        rolled_back: header.rolled_back,
        native_ref: header.native_ref.clone(),
        bound: header.bound.clone(),
        owner: header.owner.clone(),
    };
    out.operation_feature(
        main,
        operation,
        Ok((combine.operation.clone(), combine.dependencies.clone())),
        report,
    );
    for row in &combine.after {
        extra(row, out);
    }
}

#[cfg(test)]
mod tests;
