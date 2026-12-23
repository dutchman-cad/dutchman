//! The one pass over the stored states of a history.
//!
//! A state holds the whole geometry of the model at a step, so only a few are kept, and one that
//! is asked for again is composed again. Everything the projection reads from the states is
//! therefore read here, state by state in the order they build on each other, and only the
//! answers stay: the input topologies, which are part of the rows, the proofs a reader of one
//! step asks for, and the ids of the bodies each step made.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::evaluation::Evaluation;
use serde_json::{json, Value};

use super::json::{kind, payload, text};
use super::states::StateIndex;
use super::{imported, pinned_selections, Plan};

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

/// One read, for the member at an index, the pin or the extent at an index, or a feature.
enum Read<'r> {
    Input(usize),
    Pinned(usize),
    Extent(usize),
    ShellResult(usize),
    Result(usize, &'r Evaluation),
    MayHoldBodies(usize),
    Step(usize),
    Producer(&'r str),
    Window(&'r str),
}

/// The most features whose input state is sampled. With more, none is.
const INPUT_READERS: usize = 10_000;

/// Reads the states into `plan`, and returns what they say of each member of the timeline.
/// `may_be_empty` holds the members to compare the states around.
pub(super) fn read(
    plan: &mut Plan<'_>,
    index: &StateIndex<'_>,
    may_be_empty: &BTreeSet<String>,
) -> BTreeMap<String, Step> {
    let members = &plan.order.members;
    // Count consumers before resolving or cloning any stored input topology.
    let mut readers: Vec<usize> = members
        .iter()
        .enumerate()
        .filter(|(_, id)| plan.reads_input_topology(id))
        .map(|(at, _)| at)
        .take(INPUT_READERS.saturating_add(1))
        .collect();
    let limit_exceeded = readers.len() > INPUT_READERS;
    let mut pins = Vec::new();
    if limit_exceeded {
        readers.clear();
    } else {
        pins = self::pins(plan);
    }
    let extents = plan.pinned_extents();
    let producers = plan.named_producers();
    let windows = index.windows(&producers);
    let first_import = imported::first(plan);

    let mut reads = Vec::new();
    for at in readers {
        let Some(id) = members.get(at) else { continue };
        let visit = if reads_bodies_only(plan, id) {
            index.before_visit(id)
        } else {
            index.input_visit(id)
        };
        reads.push((visit, Read::Input(at)));
        if operation(plan, id).and_then(kind) == Some("shell") {
            reads.push((index.after_visit(id), Read::ShellResult(at)));
        }
    }
    for (at, (id, pin)) in pins.iter().enumerate() {
        reads.push((index.pinned_visit(id, pin), Read::Pinned(at)));
    }
    for (at, extent) in extents.iter().enumerate() {
        let visit = index.pinned_visit(&extent.feature, extent.at);
        reads.push((visit, Read::Extent(at)));
    }
    for (at, id) in members.iter().enumerate() {
        if operation(plan, id).and_then(kind) == Some("extrude") {
            if let Some(evaluation) = index.result_evaluation(id) {
                let visit = index.result_visit(evaluation);
                reads.push((visit, Read::Result(at, evaluation)));
            }
        }
        if plan.joins_unread_targets(id) {
            reads.push((index.nearest_visit(id), Read::MayHoldBodies(at)));
        }
        reads.push((index.step_visit(id), Read::Step(at)));
    }
    for id in &producers {
        reads.push((index.step_visit(id), Read::Producer(id)));
        reads.push((index.window_visit(&windows, id), Read::Window(id)));
    }
    // A stable sort: the samples of one state follow each other, so it is sampled once.
    reads.sort_by_key(|(visit, _)| *visit);

    let mut inputs = BTreeMap::new();
    let mut pinned = BTreeMap::new();
    let mut extent_faces = BTreeMap::new();
    let mut shell_results = BTreeMap::new();
    let mut corner_changes = BTreeSet::new();
    let mut result_samples = BTreeMap::new();
    let mut result_bodies = BTreeMap::new();
    let mut steps = BTreeMap::new();
    let mut stored_inputs = BTreeSet::new();
    let mut proven_joins = BTreeMap::new();
    let mut hole_targets: BTreeMap<String, Result<String, String>> = BTreeMap::new();
    let mut target_producers = BTreeMap::new();
    let mut target_windows = BTreeMap::new();
    let mut datum_inputs = BTreeSet::new();
    let mut imports = imported::Answers::default();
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
            Read::Extent(at) => {
                if let Some(faces) = extents.get(at).and_then(|extent| {
                    index.pinned_faces(&extent.feature, extent.at, &extent.faces)
                }) {
                    extent_faces.insert(at, faces);
                }
            }
            Read::ShellResult(at) => {
                if let Some(result) = members.get(at).and_then(|id| index.shell_result(id)) {
                    shell_results.insert(at, result);
                }
            }
            Read::Result(at, evaluation) => {
                if let Some(sample) = members
                    .get(at)
                    .and_then(|id| index.result_topology_of(id, evaluation))
                {
                    result_samples.insert(at, sample);
                }
            }
            Read::MayHoldBodies(at) => {
                // Read from the states themselves: a state too large to sample has no
                // topology row, and still holds its bodies.
                if let Some(id) = members.get(at).filter(|id| index.input_may_hold_bodies(id)) {
                    stored_inputs.insert(id.clone());
                }
            }
            Read::Producer(id) => {
                if let Some(bodies) = index.new_bodies(id) {
                    target_producers.insert(id.to_owned(), bodies);
                }
            }
            Read::Window(id) => {
                if let Some(window) = index.body_window(&windows, id) {
                    target_windows.insert(id.to_owned(), window);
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
                if changes_a_corner(plan, id) && index.changes_topology(id) {
                    corner_changes.insert(at);
                }
                if plan.has_unread_hole_targets(id) && index.input_may_hold_several(id) {
                    hole_targets.insert(id.clone(), index.unique_hole_target(id));
                }
                if first_import.is_some_and(|first| at >= first) {
                    imports.read(plan, index, id);
                }
                let (step, bodies) = step(index, id, may_be_empty.contains(id));
                result_bodies.insert(at, bodies);
                steps.insert(id.clone(), step);
            }
        }
    }
    for (at, input) in &mut inputs {
        let Some(fields) = input.as_object_mut() else {
            continue;
        };
        if let Some(result) = shell_results.remove(at) {
            fields.insert("shell_result".into(), result);
        }
        if corner_changes.contains(at) {
            fields.insert("corner_changes".into(), json!(true));
        }
    }
    let result_topologies = members
        .iter()
        .enumerate()
        .filter_map(|(at, id)| {
            let bodies = result_bodies.remove(&at).unwrap_or_default();
            result_row(id, &bodies, result_samples.remove(&at))
        })
        .collect();

    plan.input_topology_limit_exceeded = limit_exceeded;
    // The rows keep the order of the timeline, the pinned states after the implicit ones.
    plan.input_topologies = inputs.into_values().chain(pinned.into_values()).collect();
    for (row, state) in plan.input_topologies.iter().enumerate() {
        if let Some(feature) = text(state, "input_of") {
            plan.input_topologies_by_feature
                .entry(feature.to_owned())
                .or_default()
                .push(row);
        }
    }
    plan.result_topologies = result_topologies;
    plan.stored_inputs = stored_inputs;
    plan.proven_joins = proven_joins;
    plan.target_producers = target_producers;
    plan.target_windows = target_windows;
    plan.datum_inputs = datum_inputs;
    // These two ask the collected inputs which of their answers count.
    plan.collect_hole_proofs(|id| {
        hole_targets
            .get(id)
            .cloned()
            .unwrap_or_else(|| index.unique_hole_target(id))
    });
    plan.collect_pinned_faces(&extents, extent_faces);
    imported::prepare(plan, index.document(), &imports);
    index.release_states();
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
    operation(plan, id).and_then(kind) == Some("pattern")
}

fn changes_a_corner(plan: &Plan<'_>, id: &str) -> bool {
    operation(plan, id)
        .and_then(|operation| operation.pointer("/value/kind/kind"))
        .and_then(Value::as_str)
        == Some("unchanged_corner")
}

/// The faces and edges a pick can only name in the state just before its feature.
fn input(plan: &Plan<'_>, index: &StateIndex<'_>, id: &str) -> Option<Value> {
    if reads_bodies_only(plan, id) {
        return index.input_bodies(id);
    }
    let topology = index.input_topology(id).or_else(|| {
        operation(plan, id)
            .and_then(kind)
            .filter(|kind| matches!(*kind, "transform_bodies" | "delete_bodies"))
            .and_then(|_| index.input_bodies(id))
    })?;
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

/// The historical positions picks are pinned to, each once for a feature: those of the blends,
/// then those of the extent and face selections of other features. They are kept separate from
/// the implicit input so a missing pin cannot use a nearby state.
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
    for id in &plan.order.members {
        let Some(operation) = operation(plan, id)
            .filter(|operation| !matches!(kind(operation), Some("fillet" | "chamfer")))
        else {
            continue;
        };
        let mut own = Vec::new();
        pinned_selections(payload(operation), 0, &mut own);
        pins.extend(own.into_iter().map(|at| (id.clone(), at)));
    }
    pins
}

/// What the states say of the step `id`, and the bodies of its result.
fn step(index: &StateIndex<'_>, id: &str, may_be_empty: bool) -> (Step, Vec<String>) {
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
        made.clone()
    } else {
        identities
    };
    let step = Step {
        final_outputs,
        named_outputs,
        made,
        unchanged,
    };
    (step, bodies)
}

/// The result row of the feature `id`: `sample` when its end state was sampled, else the
/// identities of its bodies alone. Tool identities stay independent of the sampled model state.
fn result_row(id: &str, bodies: &[String], sample: Option<Value>) -> Option<Value> {
    let members: Vec<Value> = bodies
        .iter()
        .map(|body| json!({"kind":"body","id":body}))
        .collect();
    if let Some(mut topology) = sample {
        topology
            .as_object_mut()?
            .insert("members".into(), json!(members));
        return Some(topology);
    }
    (!members.is_empty())
        .then(|| json!({"id":format!("design-result:{id}"),"output_of":id,"members":members}))
}
