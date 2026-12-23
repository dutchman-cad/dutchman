//! The one pass over the stored states of a history.
//!
//! A state holds the whole geometry of the model at a step, so only a few are kept, and one that
//! is asked for again is composed again. Everything the projection reads from the states is
//! therefore read here, state by state in the order they build on each other, and only the
//! answers stay: the input topologies, which are part of the rows, and the ids of the bodies
//! each step made.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::json::{kind, payload};
use super::states::StateIndex;
use super::Plan;

/// What the states around one step say of it.
#[derive(Default)]
pub(super) struct Step {
    /// The final bodies that first appear after the step.
    pub final_outputs: Vec<String>,
    /// The bodies named as the step's result. Read only when `final_outputs` is empty.
    pub named_outputs: Vec<String>,
    /// The bodies the step made that only the history keeps. Read when the step has no final
    /// output, or no tool result that names its bodies.
    pub made: Vec<String>,
    /// The step may be left out, and the states before and after it are equal.
    pub unchanged: bool,
}

/// One read, for the member at an index, the pin at an index, or a feature.
enum Read<'a> {
    Input(usize),
    Pinned(usize),
    Step(usize),
    Producer(&'a str),
}

/// Reads the states into `plan`, and returns what they say of each member of the timeline.
/// `may_be_empty` holds the members to compare the states around.
pub(super) fn read(
    plan: &mut Plan<'_>,
    index: &StateIndex<'_>,
    may_be_empty: &BTreeSet<String>,
) -> BTreeMap<String, Step> {
    let members = &plan.order.members;
    let pins = pins(plan);
    let mut reads = Vec::new();
    for (at, id) in members.iter().enumerate() {
        if plan.reads_input_topology(id) {
            let visit = if reads_bodies_only(plan, id) {
                index.before_visit(id)
            } else {
                index.input_visit(id)
            };
            reads.push((visit, Read::Input(at)));
        }
    }
    for (at, (id, pin)) in pins.iter().enumerate() {
        reads.push((index.pinned_visit(id, pin), Read::Pinned(at)));
    }
    for (at, id) in members.iter().enumerate() {
        reads.push((index.step_visit(id), Read::Step(at)));
    }
    for id in plan.named_producers() {
        reads.push((index.step_visit(id), Read::Producer(id)));
    }
    // A stable sort: the samples of one state follow each other, so it is sampled once.
    reads.sort_by_key(|(visit, _)| *visit);

    let mut inputs = BTreeMap::new();
    let mut pinned = BTreeMap::new();
    let mut results = BTreeMap::new();
    let mut steps = BTreeMap::new();
    let mut proven_joins = BTreeMap::new();
    let mut target_producers = BTreeMap::new();
    let mut datum_inputs = BTreeSet::new();
    for (_, read) in reads {
        match read {
            Read::Input(at) => {
                if let Some(input) = members.get(at).and_then(|id| input(plan, index, id)) {
                    inputs.insert(at, input);
                }
            }
            Read::Pinned(at) => {
                if let Some(input) = pins
                    .get(at)
                    .and_then(|(id, pin)| index.pinned_input_topology(id, pin))
                {
                    pinned.insert(at, input);
                }
            }
            Read::Producer(id) => {
                if let Some(bodies) = index.new_bodies(id) {
                    target_producers.insert(id.to_owned(), bodies);
                }
            }
            Read::Step(at) => {
                let Some(id) = members.get(at) else { continue };
                if links_a_datum(plan, id) && index.has_current_input(id) {
                    datum_inputs.insert(id.clone());
                }
                if plan.reads_join_proof(id) {
                    if let Some(body) = index.unique_join(id) {
                        proven_joins.insert(id.clone(), body);
                    }
                }
                let (step, result) = step(index, id, may_be_empty.contains(id));
                if let Some(result) = result {
                    results.insert(at, result);
                }
                steps.insert(id.clone(), step);
            }
        }
    }
    index.release_states();
    // The rows keep the order of the timeline, the pinned states after the implicit ones.
    plan.input_topologies = inputs.into_values().chain(pinned.into_values()).collect();
    plan.result_topologies = results.into_values().collect();
    plan.proven_joins = proven_joins;
    plan.target_producers = target_producers;
    plan.datum_inputs = datum_inputs;
    steps
}

fn operation<'a>(plan: &Plan<'a>, id: &str) -> Option<&'a Value> {
    plan.features
        .get(id)
        .and_then(|feature| feature.pointer("/definition/operation"))
}

fn links_a_datum(plan: &Plan<'_>, id: &str) -> bool {
    operation(plan, id).is_some_and(|operation| operation.pointer("/value/link").is_some())
}

/// Whether the feature picks bodies of its input state, and no faces or edges.
fn reads_bodies_only(plan: &Plan<'_>, id: &str) -> bool {
    operation(plan, id)
        .and_then(kind)
        .is_some_and(|kind| matches!(kind, "pattern" | "transform_bodies"))
}

/// The faces and edges a pick can only name in the state just before its feature.
fn input(plan: &Plan<'_>, index: &StateIndex<'_>, id: &str) -> Option<Value> {
    if reads_bodies_only(plan, id) {
        return index.input_bodies(id);
    }
    let topology = index.input_topology(id)?;
    if let Some(operation) =
        operation(plan, id).filter(|operation| kind(operation) == Some("thread"))
    {
        // A nearby base snapshot is not the thread's captured input
        // face. Keep only states containing the selected identity.
        let picks = operation.pointer("/value/face/picks/value")?.as_array()?;
        let [pick] = picks.as_slice() else {
            return None;
        };
        let resolved = pick.get("resolved")?.as_array()?;
        let [face] = resolved.as_slice() else {
            return None;
        };
        if kind(face) != Some("face")
            || !topology
                .get("faces")?
                .as_array()?
                .contains(face.get("value")?)
        {
            return None;
        }
    }
    Some(topology)
}

/// The historical positions blends pin their picks to, each once for a blend. They are kept
/// separate from the implicit input so a missing pin cannot use a nearby state.
fn pins<'a>(plan: &Plan<'a>) -> Vec<(String, &'a Value)> {
    let mut pins = Vec::new();
    for id in &plan.order.members {
        let Some(operation) = operation(plan, id)
            .filter(|operation| matches!(kind(operation), Some("fillet" | "chamfer")))
        else {
            continue;
        };
        let mut own: Vec<&Value> = Vec::new();
        for key in ["sets", "groups"] {
            for group in payload(operation)
                .get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(256)
            {
                if let Some(at) = group
                    .pointer("/edges/at")
                    .filter(|at| kind(at) == Some("pinned"))
                {
                    if !own.contains(&at) {
                        own.push(at);
                    }
                }
            }
        }
        pins.extend(own.into_iter().map(|at| (id.clone(), at)));
    }
    pins
}

/// What the states say of the step `id`, and its result row.
fn step(index: &StateIndex<'_>, id: &str, may_be_empty: bool) -> (Step, Option<Value>) {
    let unchanged = may_be_empty && index.unchanged(id);
    let final_outputs = index.final_outputs(id);
    let named_outputs = if final_outputs.is_empty() {
        index.named_outputs(id)
    } else {
        Vec::new()
    };
    // An explicit tool result names this feature's result independently of the
    // model checkpoint, which may contain unrelated or later sampled bodies.
    let identities = index.identity_results(id);
    let made: Vec<String> = if identities.is_empty() || final_outputs.is_empty() {
        index.made_by(id).into_iter().map(|body| body.id).collect()
    } else {
        Vec::new()
    };
    let bodies = if identities.is_empty() {
        &made
    } else {
        &identities
    };
    let result = (!bodies.is_empty()).then(|| {
        json!({"id":format!("design-result:{id}"),"output_of":id,
            "members":bodies.iter().map(|body| json!({"kind":"body","id":body})).collect::<Vec<_>>()})
    });
    let step = Step {
        final_outputs,
        named_outputs,
        made,
        unchanged,
    };
    (step, result)
}
