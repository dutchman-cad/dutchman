//! The stored history states a component's slice keeps.
//!
//! A design stores each state of its history as the difference from another state, and the first
//! of them from the bodies the whole design ends with. No row a slice keeps names a state, and a
//! state copied whole would name bodies the slice does not hold, which the reader refuses. So a
//! slice restates the states of its own timeline over the bodies its steps change, read or end
//! with. Selecting the same records from every state keeps each difference exact: a record is
//! stated, removed or inherited in the slice where it is in the source.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Bound;

use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position, RecordRef};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::document::{Design, Topology};
use cadmpeg_ir::CadIr;
use serde_json::Value;

use crate::ir_retain;
use crate::text_values::each_text;

/// The records of a whole document by the bodies they belong to, in every state that holds them.
/// Built once and shared by all component slices.
pub(super) struct Index {
    ids: HashMap<String, usize>,
    /// Changed bodies followed to final identities. Unresolved historical identities remain
    /// in the set, so that a known output cannot hide an unproven one during adoption.
    pub feature_bodies: BTreeMap<String, BTreeSet<String>>,
    /// The primitives whose stated frame is proven to be in the coordinates of the one body
    /// they made.
    pub framed: BTreeSet<String>,
    /// What the body an extrude or revolve changed says of where its sketch lies, for a step of
    /// another component than the one that holds the body.
    pub evidence: BTreeMap<String, super::profile_frame::Evidence>,
    /// The features with two stored states that only they stand between, so that the difference
    /// shows everything they change.
    pub isolated: BTreeSet<String>,
    /// The final bodies, or the unresolved identity, each body followed to.
    descendants: BTreeMap<usize, BTreeSet<String>>,
    /// The bodies whose geometry reaches a record, in any state.
    bodies_of: Vec<Vec<usize>>,
    /// The records each body reaches in any state, itself included.
    reach: BTreeMap<usize, Vec<usize>>,
    /// The evaluations that state or remove a record.
    touched: Vec<Vec<usize>>,
    /// The records of each current state an evaluation starts from, by that evaluation.
    extents: BTreeMap<usize, Extent>,
    /// The bodies each evaluation changes: those that reach a record it states or removes.
    changes: Vec<Vec<usize>>,
    /// The evaluation each one is stated from, when it is stated from one the design holds.
    bases: Vec<Option<usize>>,
    /// How many evaluations each one is composed of, itself included. `None` for one that
    /// can't be composed.
    depths: Vec<Option<usize>>,
}

/// One question to the stored states.
enum Read<'a> {
    /// The records of a state.
    State(&'a Evaluation),
    /// The bodies a step made.
    Step(&'a str),
}

/// The current state a chain of evaluations starts from.
struct Extent {
    records: Vec<usize>,
    names: BTreeMap<EntityRef, cadmpeg_ir::design::names::NameEntry>,
}

/// The bodies of the current geometry that are the state right after `feature`, when a scope
/// states that its current state stands there. A source stores no other state after the last
/// step of a timeline.
fn current_bodies<'a>(design: &'a Design, feature: &str) -> Option<BTreeSet<&'a str>> {
    design
        .scopes
        .iter()
        .flat_map(|scope| &scope.current)
        .find(|current| {
            current.status == EvaluationStatus::Current
                && matches!(&current.at, Position::After(Member::Feature(id)) if id.as_str() == feature)
        })
        .map(|current| current.bodies.iter().map(|id| id.as_str()).collect())
}

/// The bodies a cut or an intersection works on, when it names every one of them and each is in
/// `finals`. Such a step changes no other body. `None` when the source leaves any of them open.
fn named_targets(
    feature: &cadmpeg_ir::design::feature::Feature,
    finals: &BTreeSet<&str>,
) -> Option<BTreeSet<String>> {
    let row = serde_json::to_value(feature).ok()?;
    let boolean = row.pointer("/definition/operation/value/output/boolean")?;
    let text = |at: &str| boolean.pointer(at).and_then(serde_json::Value::as_str);
    if text("/kind") != Some("apply")
        || !matches!(text("/op/kind"), Some("cut" | "intersect"))
        || text("/targets/kind") != Some("selected")
        || text("/targets/picks/kind") != Some("named")
    {
        return None;
    }
    let picks = boolean.pointer("/targets/picks/value")?.as_array()?;
    let named = picks
        .iter()
        .map(|pick| {
            let [body] = pick.get("resolved")?.as_array()?.as_slice() else {
                return None;
            };
            let id = body.get("value")?.as_str()?;
            (body.get("kind")?.as_str() == Some("body") && finals.contains(id))
                .then(|| id.to_owned())
        })
        .collect::<Option<BTreeSet<String>>>()?;
    (!named.is_empty()).then_some(named)
}

/// The record that owns `row`, for the arenas whose records have one owner.
fn owners(topology: &Topology) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    out.extend(
        topology
            .regions
            .iter()
            .map(|r| (r.id.as_str(), r.body.as_str())),
    );
    out.extend(
        topology
            .shells
            .iter()
            .map(|r| (r.id.as_str(), r.region.as_str())),
    );
    out.extend(
        topology
            .faces
            .iter()
            .map(|r| (r.id.as_str(), r.shell.as_str())),
    );
    out.extend(
        topology
            .loops
            .iter()
            .map(|r| (r.id.as_str(), r.face.as_str())),
    );
    out.extend(
        topology
            .coedges
            .iter()
            .map(|r| (r.id.as_str(), r.owner_loop.as_str())),
    );
    out
}

/// Calls `read` with every record of `topology` that belongs to a body, down to the coedges, and
/// that body.
fn each_in_body<'t>(topology: &'t Topology, read: &mut dyn FnMut(&'t str, &'t str)) {
    let bodies: HashSet<&str> = topology.bodies.iter().map(|b| b.id.as_str()).collect();
    let rows = owners(topology);
    // The rows come from the regions down, so a row's owner is known before the row. Unless an
    // id repeats or an owner is missing, that says it all.
    let mut found: HashMap<&str, &str> = HashMap::with_capacity(rows.len());
    let plain = rows.iter().all(|(id, owner)| {
        let body = bodies.get(owner).or_else(|| found.get(owner)).copied();
        !bodies.contains(id) && body.is_some_and(|body| found.insert(*id, body).is_none())
    });
    if plain {
        for body in bodies {
            read(body, body);
        }
        for (record, body) in found {
            read(record, body);
        }
        return;
    }
    let owner_of: HashMap<&str, &str> = rows.into_iter().collect();
    for &record in owner_of.keys().chain(bodies.iter()) {
        let mut at = record;
        for _ in 0..super::MAX_DEPTH {
            if bodies.contains(at) {
                read(record, at);
                break;
            }
            let Some(owner) = owner_of.get(at) else { break };
            at = owner;
        }
    }
}

/// The number of evaluations each of `rows` is composed of, itself included. `bases` holds the
/// row each is stated from, and `current` says whether the current state one starts from can be
/// read. `None` for a row whose chain ends nowhere, or in itself.
fn depths(
    rows: &[Evaluation],
    bases: &[Option<usize>],
    current: &dyn Fn(usize) -> bool,
) -> Vec<Option<usize>> {
    let mut known: HashMap<usize, Option<usize>> = HashMap::with_capacity(rows.len());
    for start in 0..rows.len() {
        let mut path = Vec::new();
        let mut met = HashSet::new();
        let mut at = start;
        let mut depth = loop {
            if let Some(depth) = known.get(&at) {
                break *depth;
            }
            if !met.insert(at) {
                break None;
            }
            path.push(at);
            match rows.get(at).and_then(|row| row.content.as_ref()) {
                None => break None,
                Some(content) => match &content.base {
                    StateBase::Empty => break Some(0),
                    StateBase::Current(_) => break current(at).then_some(0),
                    StateBase::Evaluation(_) => match bases.get(at).copied().flatten() {
                        Some(base) => at = base,
                        None => break None,
                    },
                },
            }
        };
        for at in path.into_iter().rev() {
            depth = depth.map(|below: usize| below.saturating_add(1));
            known.insert(at, depth);
        }
    }
    (0..rows.len())
        .map(|at| known.get(&at).copied().flatten())
        .collect()
}

fn removed_id(record: &RecordRef) -> &str {
    match record {
        RecordRef::Body(id) => id.as_str(),
        RecordRef::Region(id) => id.as_str(),
        RecordRef::Shell(id) => id.as_str(),
        RecordRef::Face(id) => id.as_str(),
        RecordRef::Loop(id) => id.as_str(),
        RecordRef::Coedge(id) => id.as_str(),
        RecordRef::Edge(id) => id.as_str(),
        RecordRef::Vertex(id) => id.as_str(),
        RecordRef::Point(id) => id.as_str(),
        RecordRef::Surface(id) => id.as_str(),
        RecordRef::Curve(id) => id.as_str(),
        RecordRef::Subd(id) => id.as_str(),
        RecordRef::Pcurve(id) => id.as_str(),
        RecordRef::ProceduralSurface(id) => id.as_str(),
        RecordRef::ProceduralCurve(id) => id.as_str(),
    }
}

impl Index {
    pub fn new(ir: &CadIr) -> Result<Self, String> {
        let mut index = Self {
            ids: HashMap::new(),
            feature_bodies: BTreeMap::new(),
            framed: BTreeSet::new(),
            evidence: BTreeMap::new(),
            isolated: BTreeSet::new(),
            descendants: BTreeMap::new(),
            bodies_of: Vec::new(),
            reach: BTreeMap::new(),
            touched: Vec::new(),
            extents: BTreeMap::new(),
            changes: Vec::new(),
            bases: Vec::new(),
            depths: Vec::new(),
        };
        if ir
            .design
            .evaluations
            .iter()
            .all(|evaluation| evaluation.content.is_none())
        {
            return Ok(index);
        }
        let held: Vec<&Topology> = std::iter::once(&ir.geometry)
            .chain(
                ir.design
                    .evaluations
                    .iter()
                    .filter_map(|evaluation| Some(&evaluation.content.as_ref()?.delta.records)),
            )
            .collect();
        for topology in &held {
            ir_retain::each_identity(topology, &mut |id| {
                let next = index.ids.len();
                index.ids.entry(id.to_owned()).or_insert(next);
            });
        }
        let count = index.ids.len();
        index.touched = vec![Vec::new(); count];
        for (at, evaluation) in ir.design.evaluations.iter().enumerate() {
            let Some(content) = &evaluation.content else {
                continue;
            };
            let (ids, touched) = (&index.ids, &mut index.touched);
            let mut touch = |id: &str| {
                if let Some(list) = ids.get(id).and_then(|id| touched.get_mut(*id)) {
                    if list.last() != Some(&at) {
                        list.push(at);
                    }
                }
            };
            ir_retain::each_identity(&content.delta.records, &mut touch);
            for removed in &content.delta.removed {
                touch(removed_id(removed));
            }
            for entity in content.delta.names.keys() {
                touch(entity.id());
            }
        }
        index.reaches(&held)?;
        index.current_extents(ir);
        index.follow(&ir.design.evaluations);
        index.attribute_features(ir);
        Ok(index)
    }

    /// Reads what each of `rows` changes and is stated from.
    fn follow(&mut self, rows: &[Evaluation]) {
        self.changes = rows
            .iter()
            .map(|row| {
                let mut changed = BTreeSet::new();
                if let Some(content) = &row.content {
                    ir_retain::each_identity(&content.delta.records, &mut |id| {
                        changed.extend(self.bodies(id));
                    });
                    for record in &content.delta.removed {
                        changed.extend(self.bodies(removed_id(record)));
                    }
                }
                changed.into_iter().collect()
            })
            .collect();
        // The first of a repeated id is the one meant.
        let mut by_id: HashMap<&str, usize> = HashMap::with_capacity(rows.len());
        for (at, row) in rows.iter().enumerate() {
            by_id.entry(row.id.as_str()).or_insert(at);
        }
        self.bases = rows
            .iter()
            .map(|row| match &row.content.as_ref()?.base {
                StateBase::Evaluation(id) => by_id.get(id.as_str()).copied(),
                StateBase::Empty | StateBase::Current(_) => None,
            })
            .collect();
        self.depths = depths(rows, &self.bases, &|at| self.extents.contains_key(&at));
    }

    /// A stored difference proves ownership only when exactly one shape step lies between
    /// its endpoints. Shared record identities follow historical bodies to final bodies;
    /// carrier geometry shared by adjacent bodies never establishes that relationship.
    fn attribute_features(&mut self, ir: &CadIr) {
        let Some(histories) = crate::design_history::histories(&ir.design) else {
            return;
        };
        let shape: BTreeSet<&str> = ir
            .design
            .features
            .iter()
            .filter(|f| {
                serde_json::to_value(f).ok().is_some_and(|row| {
                    !matches!(
                        row.pointer("/definition/operation/kind")
                            .and_then(Value::as_str),
                        Some(
                            "sketch"
                                | "spatial_sketch"
                                | "datum"
                                | "assembly_joint"
                                | "insert_component"
                                | "component_transfer"
                        )
                    ) && !matches!(
                        row.pointer("/definition/operation/value/kind")
                            .and_then(Value::as_str),
                        Some("f3d:NewComponent" | "f3d:Position")
                    )
                })
            })
            .map(|f| f.id.as_str())
            .collect();
        let stored = crate::design_history::states::StateIndex::new(ir);
        let mut record_bodies: HashMap<String, BTreeSet<String>> = HashMap::new();
        let mut observe = |topology: &Topology| {
            // Most records stand in one state as they did in the last.
            each_in_body(topology, &mut |record, body| {
                match record_bodies.get_mut(record) {
                    Some(known) if known.contains(body) => {}
                    Some(known) => {
                        known.insert(body.to_owned());
                    }
                    None => {
                        let bodies = BTreeSet::from([body.to_owned()]);
                        record_bodies.insert(record.to_owned(), bodies);
                    }
                }
            });
        };
        observe(&ir.geometry);
        // A state is a copy of the whole model, composed from the one it is stored as a change
        // of. All questions about one are asked while it is at hand.
        let states = ir
            .design
            .evaluations
            .iter()
            .filter(|evaluation| {
                ir.design.scopes.iter().any(|scope| {
                    scope.definition == evaluation.scope
                        && scope.active_configuration == evaluation.configuration
                })
            })
            .map(|evaluation| (stored.result_visit(evaluation), Read::State(evaluation)));
        let steps = shape
            .iter()
            .map(|&feature| (stored.step_visit(feature), Read::Step(feature)));
        let mut reads: Vec<(usize, Read<'_>)> = states.chain(steps).collect();
        reads.sort_by_key(|(visit, _)| *visit);
        let mut readable: BTreeSet<&str> = BTreeSet::new();
        let mut made = Vec::new();
        for (_, read) in reads {
            match read {
                Read::State(evaluation) => {
                    if let Some(state) = stored.resolved_state(evaluation) {
                        observe(state.records());
                        readable.insert(evaluation.id.as_str());
                    }
                }
                Read::Step(feature) => made.push((feature, stored.proven_made_by(feature))),
            }
        }
        let mut links: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for bodies in record_bodies.values() {
            let Some(first) = bodies.first() else {
                continue;
            };
            for body in bodies {
                links
                    .entry(first.as_str())
                    .or_default()
                    .insert(body.as_str());
                links
                    .entry(body.as_str())
                    .or_default()
                    .insert(first.as_str());
            }
        }
        let finals: BTreeSet<&str> = ir.geometry.bodies.iter().map(|b| b.id.as_str()).collect();
        let mut descendants: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        for (body, &number) in &self.ids {
            if !self.reach.contains_key(&number) {
                continue;
            }
            let mut pending = vec![body.as_str()];
            let mut seen = BTreeSet::new();
            while let Some(body) = pending.pop() {
                if seen.insert(body) {
                    pending.extend(links.get(body).into_iter().flatten().copied());
                }
            }
            let targets: BTreeSet<String> = seen
                .intersection(&finals)
                .map(|id| (*id).to_owned())
                .collect();
            // An unresolved historical body must prevent adoption, rather than disappear
            // from a feature that also changes a known body.
            descendants.insert(
                number,
                if targets.is_empty() {
                    BTreeSet::from([body.clone()])
                } else {
                    targets
                },
            );
        }
        let evaluations: BTreeMap<&str, &Evaluation> = ir
            .design
            .evaluations
            .iter()
            .map(|e| (e.id.as_str(), e))
            .collect();
        for (feature, bodies) in made {
            for body in bodies {
                let targets = self.ids.get(&body.id).and_then(|id| descendants.get(id));
                self.feature_bodies
                    .entry(feature.to_owned())
                    .or_default()
                    .extend(
                        targets
                            .cloned()
                            .unwrap_or_else(|| BTreeSet::from([body.id])),
                    );
            }
        }
        for history in &histories {
            let ranks: BTreeMap<&str, usize> = history
                .members
                .iter()
                .enumerate()
                .map(|(i, id)| (id.as_str(), i.saturating_add(1)))
                .collect();
            let mut shaping: Vec<(usize, &str)> = ranks
                .iter()
                .filter(|(id, _)| shape.contains(**id))
                .map(|(id, rank)| (*rank, *id))
                .collect();
            shaping.sort_unstable();
            let rank = |p: &Position| match p {
                Position::Start(id) => ir
                    .design
                    .scopes
                    .iter()
                    .find(|scope| scope.definition.as_str() == history.definition)
                    .filter(|scope| scope.roots.contains(id))
                    .map(|_| 0),
                Position::After(Member::Feature(id)) => ranks.get(id.as_str()).copied(),
                Position::After(Member::Container(_)) => None,
            };
            for (at, evaluation) in ir.design.evaluations.iter().enumerate() {
                if evaluation.scope.as_str() != history.definition
                    || !ir.design.scopes.iter().any(|scope| {
                        scope.definition == evaluation.scope
                            && scope.active_configuration == evaluation.configuration
                    })
                {
                    continue;
                }
                let Some(content) = &evaluation.content else {
                    continue;
                };
                if !readable.contains(evaluation.id.as_str()) {
                    continue;
                }
                let Evaluated::State(position) = &evaluation.of else {
                    continue;
                };
                let base = match &content.base {
                    StateBase::Empty => Some(0),
                    StateBase::Current(p) => rank(p),
                    StateBase::Evaluation(id) => evaluations
                        .get(id.as_str())
                        .filter(|e| {
                            e.scope == evaluation.scope
                                && e.configuration == evaluation.configuration
                        })
                        .and_then(|e| match &e.of {
                            Evaluated::State(p) => rank(p),
                            _ => None,
                        }),
                };
                let (Some(a), Some(b)) = (rank(position), base) else {
                    continue;
                };
                let first = shaping.partition_point(|(rank, _)| *rank <= a.min(b));
                let mut steps = shaping
                    .get(first..)
                    .unwrap_or_default()
                    .iter()
                    .take_while(|(rank, _)| *rank <= a.max(b));
                let Some((_, feature)) = steps.next() else {
                    continue;
                };
                if steps.next().is_some() {
                    continue;
                }
                self.isolated.insert((*feature).to_owned());
                let targets = self
                    .feature_bodies
                    .entry((*feature).to_owned())
                    .or_default();
                for body in self.changes.get(at).into_iter().flatten() {
                    targets.extend(descendants.get(body).into_iter().flatten().cloned());
                }
            }
        }
        for feature in &ir.design.features {
            let Some(changed) = self.feature_bodies.get_mut(feature.id.as_str()) else {
                continue;
            };
            // A state difference also holds bodies that only stood between two steps.
            if changed.iter().all(|body| finals.contains(body.as_str())) {
                continue;
            }
            if named_targets(feature, &finals)
                .is_some_and(|targets| targets.iter().all(|body| changed.contains(body)))
            {
                changed.retain(|body| finals.contains(body.as_str()));
            }
        }
        let mut features: Vec<_> = ir.design.features.iter().collect();
        features.sort_by_cached_key(|feature| stored.step_visit(feature.id.as_str()));
        for feature in &features {
            let id = feature.id.as_str();
            if !matches!(
                feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Primitive(_)
            ) {
                continue;
            }
            let Some(changed) = self
                .feature_bodies
                .get(id)
                .filter(|changed| changed.len() == 1)
            else {
                continue;
            };
            let Some((body, records)) = stored.sole_new_body(id) else {
                continue;
            };
            let same = self
                .ids
                .get(&body)
                .and_then(|body| descendants.get(body))
                .is_some_and(|targets| targets == changed);
            if same && super::primitive_frame::matches_body(feature, &body, &records) {
                self.framed.insert(id.to_owned());
            }
        }
        let mut homes: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for part in &ir.model.product_definitions {
            for body in &part.bodies {
                homes
                    .entry(body.as_str())
                    .or_default()
                    .insert(part.id.as_str());
            }
        }
        let timelines: BTreeMap<&str, &str> = histories
            .iter()
            .flat_map(|history| {
                history
                    .members
                    .iter()
                    .map(|id| (id.as_str(), history.definition.as_str()))
            })
            .collect();
        let mut evidence = BTreeMap::new();
        for feature in features {
            let id = feature.id.as_str();
            if !matches!(
                feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Extrude(_)
                    | cadmpeg_ir::design::feature::FeatureOperation::Revolve(_)
            ) {
                continue;
            }
            let Some(changed) = self
                .feature_bodies
                .get(id)
                .filter(|changed| changed.len() == 1)
            else {
                continue;
            };
            let owner = feature
                .component
                .as_ref()
                .map(|id| id.as_str())
                .or_else(|| timelines.get(id).copied());
            let home = |body: &String| {
                homes
                    .get(body.as_str())
                    .is_some_and(|parts| owner.is_some_and(|owner| parts.contains(owner)))
            };
            if changed.iter().any(home) {
                continue;
            }
            let after = stored.records_after(id);
            let current = current_bodies(&ir.design, id);
            let Some(records) = after.as_deref().or(current.as_ref().map(|_| &ir.geometry)) else {
                continue;
            };
            let mut held = records.bodies.iter().filter(|body| {
                (after.is_some()
                    || current
                        .as_ref()
                        .is_some_and(|current| current.contains(body.id.as_str())))
                    && self
                        .ids
                        .get(body.id.as_str())
                        .and_then(|number| descendants.get(number))
                        .is_some_and(|targets| targets == changed)
            });
            let (Some(body), None) = (held.next(), held.next()) else {
                continue;
            };
            if let Some(found) =
                super::profile_frame::Evidence::of(feature, &ir.design, body.id.as_str(), &records)
            {
                evidence.insert(id.to_owned(), found);
            }
        }
        self.evidence = evidence;
        self.descendants = descendants;
    }

    /// Follows each body down through its regions, shells, faces, loops and coedges, and from
    /// those to the edges and carriers they name. A record that another body owns is not followed:
    /// a reference to an adjacent body does not bring that body along.
    fn reaches(&mut self, held: &[&Topology]) -> Result<(), String> {
        let count = self.ids.len();
        let mut below: Vec<Vec<usize>> = vec![Vec::new(); count];
        let mut owned = vec![false; count];
        for topology in held {
            for body in &topology.bodies {
                if let Some(&id) = self.ids.get(body.id.as_str()) {
                    self.reach.entry(id).or_default();
                    if let Some(flag) = owned.get_mut(id) {
                        *flag = true;
                    }
                }
            }
            for (child, parent) in owners(topology) {
                let Some(&child) = self.ids.get(child) else {
                    continue;
                };
                if let Some(flag) = owned.get_mut(child) {
                    *flag = true;
                }
                if let Some(list) = self
                    .ids
                    .get(parent)
                    .and_then(|parent| below.get_mut(*parent))
                {
                    list.push(child);
                }
            }
        }
        for topology in held {
            ir_retain::each_text(topology, &mut |own, text| {
                let Some(&to) = self.ids.get(text) else {
                    return;
                };
                if owned.get(to).copied().unwrap_or_default() {
                    return;
                }
                let Some(&from) = self.ids.get(own).filter(|from| **from != to) else {
                    return;
                };
                if let Some(list) = below.get_mut(from) {
                    list.push(to);
                }
            })?;
        }
        for list in &mut below {
            list.sort_unstable();
            list.dedup();
        }
        self.bodies_of = vec![Vec::new(); count];
        for (&body, reach) in &mut self.reach {
            let mut seen = BTreeSet::from([body]);
            let mut pending = vec![body];
            while let Some(id) = pending.pop() {
                for &next in below.get(id).into_iter().flatten() {
                    if seen.insert(next) {
                        pending.push(next);
                    }
                }
            }
            for &id in &seen {
                if let Some(list) = self.bodies_of.get_mut(id) {
                    list.push(body);
                }
            }
            *reach = seen.into_iter().collect();
        }
        Ok(())
    }

    /// Reads the current state of every evaluation stated against one. One the reader refuses is
    /// left out, with the evaluations that build on it.
    fn current_extents(&mut self, ir: &CadIr) {
        let mut resolver = ir.evaluation_resolver().with_max_cached_states(0);
        for (at, evaluation) in ir.design.evaluations.iter().enumerate() {
            let Some(StateBase::Current(position)) =
                evaluation.content.as_ref().map(|content| &content.base)
            else {
                continue;
            };
            let Ok(state) = resolver.resolve_current(&evaluation.scope, position) else {
                continue;
            };
            let mut records = Vec::new();
            ir_retain::each_identity(state.records(), &mut |id| {
                records.extend(self.ids.get(id).copied());
            });
            records.sort_unstable();
            self.extents.insert(
                at,
                Extent {
                    records,
                    names: state.names().clone(),
                },
            );
        }
    }

    /// The final bodies, or unresolved identities, of the bodies that reach the record `id`.
    pub fn holders(&self, id: &str) -> BTreeSet<String> {
        self.bodies(id)
            .filter_map(|body| self.descendants.get(&body))
            .flatten()
            .cloned()
            .collect()
    }

    fn bodies(&self, id: &str) -> impl Iterator<Item = usize> + '_ {
        self.ids
            .get(id)
            .and_then(|id| self.bodies_of.get(*id))
            .into_iter()
            .flatten()
            .copied()
    }
}

/// A chain of differences read as one: what a state holds instead of its base's records.
#[derive(Default)]
struct Difference {
    records: Topology,
    removed: BTreeMap<String, RecordRef>,
    names: BTreeMap<EntityRef, Option<cadmpeg_ir::design::names::NameEntry>>,
}

impl Difference {
    /// Applies `delta`, of which only the records `keep` accepts belong to the slice.
    fn apply(&mut self, delta: &StateDelta, keep: &dyn Fn(&str) -> bool) {
        for record in &delta.removed {
            let id = removed_id(record);
            if keep(id) {
                self.removed.insert(id.to_owned(), record.clone());
            }
        }
        let gone = &self.removed;
        ir_retain::retain_geometry(&mut self.records, &|id| !gone.contains_key(id));
        let stated = ir_retain::geometry(&delta.records, keep);
        ir_retain::each_identity(&stated, &mut |id| {
            self.removed.remove(id);
        });
        ir_retain::overlay(&mut self.records, stated);
        for (entity, entry) in &delta.names {
            if keep(entity.id()) {
                self.names.insert(entity.clone(), entry.clone());
            }
        }
    }

    fn delta(mut self, from_nothing: bool) -> StateDelta {
        if from_nothing {
            self.removed.clear();
            self.names.retain(|_, entry| entry.is_some());
        }
        StateDelta {
            records: self.records,
            removed: self.removed.into_values().collect(),
            names: self.names,
            ..StateDelta::default()
        }
    }
}

/// The timeline a slice restates its states on.
pub(super) struct Timeline<'a> {
    /// The scope the slice keeps, as the slice states it.
    pub scope: &'a DesignScope,
    /// The scope's configuration in the source.
    pub configuration: Option<&'a cadmpeg_ir::design::ids::ConfigurationId>,
    /// The members of the scope's source history, in order.
    pub members: &'a [String],
    /// The container the slice's kept features stand in.
    pub container: &'a ContainerId,
}

/// The stored states of `timeline` over the bodies of `slice`, for the features `slice` keeps.
pub(super) fn retain(
    slice: &Design,
    kept_bodies: &Topology,
    source: &CadIr,
    index: &Index,
    timeline: &Timeline<'_>,
) -> Result<Vec<Evaluation>, String> {
    let rows = &source.design.evaluations;
    // The number of members of the source history that stand before a position.
    let ranks: HashMap<&str, usize> = timeline
        .members
        .iter()
        .enumerate()
        .map(|(at, id)| (id.as_str(), at.saturating_add(1)))
        .collect();
    let start = source
        .design
        .scopes
        .iter()
        .find(|scope| scope.definition == timeline.scope.definition)
        .and_then(|scope| scope.roots.first());
    let rank = |position: &Position| match position {
        Position::Start(id) => (start == Some(id)).then_some(0),
        Position::After(Member::Feature(id)) => ranks.get(id.as_str()).copied(),
        Position::After(Member::Container(_)) => None,
    };
    let state = |at: usize| -> Option<(&Evaluation, &StateContent, &Position)> {
        let row = rows.get(at)?;
        let Evaluated::State(position) = &row.of else {
            return None;
        };
        (row.scope == timeline.scope.definition
            && row.configuration.as_ref() == timeline.configuration)
            .then_some((row, row.content.as_ref()?, position))
    };
    let kept: BTreeMap<usize, &str> = slice
        .features
        .iter()
        .filter_map(|feature| Some((*ranks.get(feature.id.as_str())?, feature.id.as_str())))
        .collect();
    if kept.is_empty() {
        return Ok(Vec::new());
    }

    // The bodies of the slice: those it ends with, those its features name, and those its
    // features change.
    let mut bodies: BTreeSet<usize> = kept_bodies
        .bodies
        .iter()
        .filter_map(|body| index.ids.get(body.id.as_str()).copied())
        .collect();
    for feature in &slice.features {
        each_text(feature, &mut |id| bodies.extend(index.bodies(id)))
            .map_err(|err| err.to_string())?;
    }
    let mut candidates = Vec::new();
    for at in 0..rows.len() {
        let Some((_, content, position)) = state(at) else {
            continue;
        };
        let here = rank(position);
        if let Some(here) = here {
            candidates.push((here, at));
        }
        let base = match &content.base {
            StateBase::Empty => Some(0),
            StateBase::Current(position) => rank(position),
            StateBase::Evaluation(_) => index
                .bases
                .get(at)
                .copied()
                .flatten()
                .and_then(state)
                .and_then(|(_, _, position)| rank(position)),
        };
        // The difference between two states is the work of the members between them.
        let (Some(here), Some(base)) = (here, base) else {
            continue;
        };
        let (from, to) = (here.min(base), here.max(base));
        let mut between = kept.range((Bound::Excluded(from), Bound::Included(to)));
        if between.next().is_none() {
            continue;
        }
        bodies.extend(index.changes.get(at).into_iter().flatten());
    }
    candidates.sort_unstable();
    let ids: BTreeSet<usize> = bodies
        .iter()
        .filter_map(|body| index.reach.get(body))
        .flatten()
        .copied()
        .collect();
    let keep = |id: &str| index.ids.get(id).is_some_and(|id| ids.contains(id));
    let touched: BTreeSet<usize> = ids
        .iter()
        .filter_map(|id| index.touched.get(*id))
        .flatten()
        .copied()
        .collect();

    // One state per position of the slice's timeline. After a kept feature that is the state the
    // source holds there, else the first one it holds before the next kept feature. The members
    // left out before the first kept feature all stand at the timeline's start.
    let mut chosen: BTreeMap<usize, (usize, Position)> = BTreeMap::new();
    for &(at_rank, at) in &candidates {
        match kept.range(..=at_rank).next_back() {
            None => {
                chosen.insert(0, (at, Position::Start(timeline.container.clone())));
            }
            Some((&feature_rank, feature)) => {
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    chosen.entry(feature_rank)
                {
                    let member = serde_json::from_value(Value::String((*feature).to_owned()))
                        .map_err(|err| err.to_string())?;
                    entry.insert((at, Position::After(Member::Feature(member))));
                }
            }
        }
    }

    // The chosen states whose chain of differences is complete. A state is written after the one
    // it builds on, so a base is always one already written.
    let mut chains: Vec<(usize, usize, Position)> = chosen
        .into_values()
        .filter_map(|(at, position)| {
            let depth = index.depths.get(at).copied().flatten()?;
            Some((depth, at, position))
        })
        .collect();
    chains.sort_by_key(|(depth, ..)| *depth);
    let mut written: BTreeSet<usize> = BTreeSet::new();
    let mut out = Vec::new();
    for (_, at, position) in chains {
        let Some(row) = rows.get(at) else { continue };
        // Its differences back to the nearest state already written, or to the start.
        let mut links = Vec::new();
        let mut next = Some(at);
        let mut base = None;
        while let Some(link) = next {
            if written.contains(&link) {
                base = rows.get(link);
                break;
            }
            links.push(link);
            next = index.bases.get(link).copied().flatten();
        }
        let mut difference = Difference::default();
        if base.is_none() {
            if let Some(extent) = links.last().and_then(|root| index.extents.get(root)) {
                difference.records = ir_retain::geometry(&source.geometry, &|id| {
                    keep(id)
                        && index
                            .ids
                            .get(id)
                            .is_some_and(|id| extent.records.binary_search(id).is_ok())
                });
                difference.names = extent
                    .names
                    .iter()
                    .filter(|(entity, _)| keep(entity.id()))
                    .map(|(entity, entry)| (entity.clone(), Some(entry.clone())))
                    .collect();
            }
        }
        for link in links.iter().rev() {
            if !touched.contains(link) {
                continue;
            }
            if let Some(content) = rows.get(*link).and_then(|row| row.content.as_ref()) {
                difference.apply(&content.delta, &keep);
            }
        }
        out.push(Evaluation {
            id: row.id.clone(),
            scope: timeline.scope.definition.clone(),
            configuration: timeline.scope.active_configuration.clone(),
            of: Evaluated::State(position),
            status: row.status,
            content: Some(StateContent {
                base: base.map_or(StateBase::Empty, |base| {
                    StateBase::Evaluation(base.id.clone())
                }),
                delta: difference.delta(base.is_none()),
            }),
            native_ref: row.native_ref.clone(),
        });
        written.insert(at);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use std::collections::BTreeSet;

    use cadmpeg_ir::design::evaluation::Evaluation;
    use cadmpeg_ir::document::Topology;
    use serde_json::{json, Value};

    use super::{depths, each_in_body};

    fn row(n: u32, base: &Value) -> Evaluation {
        let nothing = serde_json::to_value(Topology::default()).unwrap();
        serde_json::from_value(json!({
            "id": format!("test:design:evaluation#{n}"),
            "scope": "test:design:product-definition#1", "status": "current",
            "of": {"kind": "state", "value": {"kind": "after",
                "value": {"kind": "feature", "value": format!("test:design:feature#{n}")}}},
            "content": {"base": base, "delta": {"records": nothing, "removed": [],
                "names": [], "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}
        }))
        .unwrap()
    }

    #[test]
    fn a_state_is_composed_of_its_whole_chain() {
        let on = |n: u32| json!({"kind": "evaluation", "value": format!("test:design:evaluation#{n}")});
        let current = json!({"kind": "current", "value": {"kind": "after",
            "value": {"kind": "feature", "value": "test:design:feature#9"}}});
        let rows = [
            row(0, &on(1)),
            row(1, &on(2)),
            row(2, &current),
            row(3, &json!({"kind": "empty"})),
            // Two that are stated from each other, and one from them.
            row(4, &on(5)),
            row(5, &on(4)),
            row(6, &on(4)),
            // From one the design doesn't hold.
            row(7, &on(99)),
        ];
        let bases = [
            Some(1),
            Some(2),
            None,
            None,
            Some(5),
            Some(4),
            Some(4),
            None,
        ];
        assert_eq!(
            depths(&rows, &bases, &|at| at == 2),
            [Some(3), Some(2), Some(1), Some(1), None, None, None, None]
        );
        // A current state that can't be read takes all built on it along.
        assert_eq!(
            depths(&rows, &bases, &|_| false)[..4],
            [None, None, None, Some(1)]
        );
    }

    #[test]
    fn every_record_is_told_with_its_body() {
        let cube = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
        let told = |topology: &Topology| {
            let mut found = BTreeSet::new();
            each_in_body(topology, &mut |record, body| {
                found.insert((record.to_owned(), body.to_owned()));
            });
            found
        };
        let all = told(&cube);
        let records = [
            cube.bodies.len(),
            cube.regions.len(),
            cube.shells.len(),
            cube.faces.len(),
            cube.loops.len(),
            cube.coedges.len(),
        ];
        assert_eq!(all.len(), records.iter().sum::<usize>());
        assert!(all.iter().all(|(_, body)| *body == cube.bodies[0].id.as_str()));
        // A repeated record is looked up the long way, with the same answer.
        let mut twice = cube.clone();
        twice.faces.push(cube.faces[0].clone());
        assert_eq!(told(&twice), all);
        // Without its shell nothing says whose the faces are.
        let mut apart = cube.clone();
        apart.shells.clear();
        assert_eq!(told(&apart).len(), 1 + cube.regions.len());
    }
}
