//! The stored history states a component's slice keeps.
//!
//! A design stores each state of its history as the difference from another state, and the first
//! of them from the bodies the whole design ends with. No row a slice keeps names a state, and a
//! state copied whole would name bodies the slice does not hold, which the reader refuses. So a
//! slice restates the states of its own timeline over the bodies its steps change, read or end
//! with. Selecting the same records from every state keeps each difference exact: a record is
//! stated, removed or inherited in the slice where it is in the source.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position, RecordRef};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::document::{Design, Topology};
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::strings;
use crate::design_history::states::measures::only_occurrences;
use crate::design_history::states::Doubts;
use crate::ir_retain;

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
    /// The same for a step of the component that holds the body, whose sketch another component
    /// builds: that component can have been elsewhere when the step was made.
    pub borrowed: BTreeMap<String, super::profile_frame::Evidence>,
    /// The circular patterns of steps that `evidence` is about, with what their body says of where
    /// they turn.
    pub turned: BTreeMap<String, super::pattern_frame::Turned>,
    /// The body a step made, where the states around it leave out the bodies of another history.
    pub born: BTreeMap<String, String>,
    /// The faces of the part right after a step that takes a solved plane of another component.
    pub faces: BTreeMap<String, super::solved_plane::Faces>,
    /// The features with two stored states that only they stand between, so that the difference
    /// shows everything they change.
    pub isolated: BTreeSet<String>,
    /// The final bodies, or the unresolved identity, each body followed to.
    descendants: BTreeMap<usize, BTreeSet<String>>,
    /// The steps whose whole change is known: the states on both sides of them are complete, or
    /// they state every body they add.
    pub settled: BTreeSet<String>,
    /// The steps that can change a body and whose change no stored state shows. `None` when the
    /// design has no stored history to ask, or its states leave no body out, so that nothing asks.
    unshown: Option<BTreeSet<String>>,
    /// The differences several steps share.
    shared: super::shared_change::Shared,
    /// The bodies the first shape step of a history left behind it, by that step.
    opened: BTreeMap<String, BTreeSet<String>>,
    /// The bodies of the finished design.
    finals: BTreeSet<String>,
    /// The bodies the history made that are gone at its end, and the steps that use them.
    pub consumed: super::consumed::Consumed,
    /// The bodies whose geometry reaches a record, in any state.
    bodies_of: Vec<Vec<usize>>,
    /// The records each body reaches in any state, itself included.
    reach: BTreeMap<usize, Vec<usize>>,
    /// The evaluations that state or remove a record.
    touched: Vec<Vec<usize>>,
    /// The records of each current state an evaluation starts from, by that evaluation.
    extents: BTreeMap<usize, Extent>,
}

/// One question to the stored states.
enum Read<'a> {
    /// The records of a state.
    State(&'a Evaluation),
    /// The bodies a step made.
    Step(&'a str),
}

/// What is noted of a stored state while it is at hand.
struct Stated {
    /// Whether it states every body of the model at its position.
    complete: bool,
    /// Its bodies that the finished design does not have.
    gone: Vec<String>,
    /// Its bodies.
    holds: Vec<String>,
}

/// The bodies a state stored against the finished design `last` restates only to leave out their
/// name, color and visibility: a source can state those for the finished design alone. That is no
/// change a step made.
fn dressed<'a>(content: &'a StateContent, last: &Topology) -> BTreeSet<&'a str> {
    if !matches!(content.base, StateBase::Current(_)) {
        return BTreeSet::new();
    }
    let rows = &content.delta.records.bodies;
    rows.iter()
        .filter(|row| row.name.is_none() && row.color.is_none() && row.visible.is_none())
        .filter(|row| {
            last.bodies
                .iter()
                .find(|body| body.id == row.id)
                .is_some_and(|body| {
                    let mut plain = body.clone();
                    (plain.name, plain.color, plain.visible) = (None, None, None);
                    plain == **row
                })
        })
        .map(|row| row.id.as_str())
        .collect()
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

/// Whether the scope of `definition` states its current state at `position`, up to date.
fn current_state(design: &Design, definition: &str, position: &Position) -> bool {
    design
        .scopes
        .iter()
        .filter(|scope| scope.definition.as_str() == definition)
        .flat_map(|scope| &scope.current)
        .any(|current| current.status == EvaluationStatus::Current && current.at == *position)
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
    /// What is kept beside the document for the readers after the slices.
    pub fn step_bodies(&self) -> super::consumed::StepBodies {
        super::consumed::StepBodies {
            feature_bodies: self.feature_bodies.clone(),
            settled: self.settled.clone(),
            consumed: self.consumed.clone(),
        }
    }

    #[cfg(test)]
    pub fn new(ir: &CadIr) -> Result<Self, String> {
        Self::doubting(ir, &Doubts::default())
    }

    /// [`Index::new`], with what the reader reported as assumed in the states.
    pub fn doubting(ir: &CadIr, doubts: &Doubts) -> Result<Self, String> {
        let mut index = Self {
            ids: HashMap::new(),
            feature_bodies: BTreeMap::new(),
            framed: BTreeSet::new(),
            evidence: BTreeMap::new(),
            borrowed: BTreeMap::new(),
            turned: BTreeMap::new(),
            born: BTreeMap::new(),
            faces: BTreeMap::new(),
            isolated: BTreeSet::new(),
            descendants: BTreeMap::new(),
            settled: BTreeSet::new(),
            unshown: None,
            shared: super::shared_change::Shared::new(&ir.design.features),
            opened: BTreeMap::new(),
            finals: ir
                .geometry
                .bodies
                .iter()
                .map(|body| body.id.as_str().to_owned())
                .collect(),
            consumed: super::consumed::Consumed::default(),
            bodies_of: Vec::new(),
            reach: BTreeMap::new(),
            touched: Vec::new(),
            extents: BTreeMap::new(),
        };
        if ir
            .design
            .evaluations
            .iter()
            .all(|evaluation| evaluation.content.is_none())
        {
            index.imports(ir);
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
        index.attribute_features(ir, doubts);
        Ok(index)
    }

    /// Gives an import whose change no stored state shows the bodies it states itself. A source
    /// stores no separate state for one whose bodies the finished design still has: its scope
    /// says that they stand right after the step, as the design now holds them.
    fn imports(&mut self, ir: &CadIr) {
        for feature in &ir.design.features {
            let cadmpeg_ir::design::feature::FeatureOperation::Stored {
                bodies: Some(added),
                ..
            } = &feature.definition.operation
            else {
                continue;
            };
            let id = feature.id.as_str();
            let known = self
                .feature_bodies
                .get(id)
                .is_some_and(|bodies| !bodies.is_empty());
            if known
                || added.is_empty()
                || feature.suppressed == Some(Dimension::Literal(true))
                || !added.iter().all(|body| self.finals.contains(body.as_str()))
            {
                continue;
            }
            let stands = current_bodies(&ir.design, id)
                .is_some_and(|now| added.iter().all(|body| now.contains(body.as_str())));
            if stands {
                self.feature_bodies.insert(
                    id.to_owned(),
                    added.iter().map(|body| body.as_str().to_owned()).collect(),
                );
                self.settled.insert(id.to_owned());
            }
        }
    }

    /// A stored difference proves ownership only when exactly one shape step lies between
    /// its endpoints. Shared record identities follow historical bodies to final bodies;
    /// carrier geometry shared by adjacent bodies never establishes that relationship.
    fn attribute_features(&mut self, ir: &CadIr, doubts: &Doubts) {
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
                                | "mirror_components"
                        )
                    ) && !row
                        .pointer("/definition/operation/value/kind")
                        .and_then(Value::as_str)
                        .is_some_and(crate::is_native_occurrence_item)
                }) && !only_occurrences(&f.definition.operation)
            })
            .map(|f| f.id.as_str())
            .collect();
        let mut stored = crate::design_history::states::StateIndex::new(ir);
        stored.doubt(doubts.clone());
        // The bodies by their number, for the questions only a design with left-out bodies asks.
        let named: Option<HashMap<usize, String>> =
            (!crate::design_history::omitted::OmittedBodies::of(ir).is_empty()).then(|| {
                self.ids
                    .iter()
                    .filter(|(_, number)| self.reach.contains_key(number))
                    .map(|(id, number)| (*number, id.clone()))
                    .collect()
            });
        let mut shared = super::shared_bodies::SharedBodies::default();
        let mut observe = |topology: &Topology| {
            shared.read(
                topology.bodies.iter().map(|body| body.id.as_str()),
                owners(topology).into_iter(),
            );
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
        let finals: BTreeSet<&str> = ir.geometry.bodies.iter().map(|b| b.id.as_str()).collect();
        let mut stated: BTreeMap<&str, Stated> = BTreeMap::new();
        let mut made = Vec::new();
        for (_, read) in reads {
            match read {
                Read::State(evaluation) => {
                    if let Some(state) = stored.resolved_state(evaluation) {
                        observe(state.records());
                        stored.note_assumed(evaluation, state.records());
                        let gone = state.records().bodies.iter().map(|body| body.id.as_str());
                        let gone = gone.filter(|id| !finals.contains(id)).map(str::to_owned);
                        stated.insert(
                            evaluation.id.as_str(),
                            Stated {
                                complete: stored.complete(evaluation),
                                gone: gone.collect(),
                                holds: if named.is_some() {
                                    let bodies = state.records().bodies.iter();
                                    bodies.map(|body| body.id.as_str().to_owned()).collect()
                                } else {
                                    Vec::new()
                                },
                            },
                        );
                    }
                }
                Read::Step(feature) => {
                    if named.is_some() {
                        if let Some(body) = stored.born_beside_omitted(feature) {
                            self.born.insert(feature.to_owned(), body);
                        }
                    }
                    made.push((feature, stored.proven_made_by(feature)));
                }
            }
        }
        let shared = shared.finals(&finals);
        let mut descendants: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        for (body, &number) in &self.ids {
            if !self.reach.contains_key(&number) {
                continue;
            }
            let targets = shared.of(body);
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
        // The imports that state no body and no mesh change nothing beside another step.
        let adds_nothing: BTreeSet<&str> = ir
            .design
            .features
            .iter()
            .filter(|feature| {
                matches!(
                    &feature.definition.operation,
                    cadmpeg_ir::design::feature::FeatureOperation::Stored {
                        bodies: Some(bodies),
                        tessellations,
                        ..
                    } if bodies.is_empty() && tessellations.is_empty()
                )
            })
            .map(|feature| feature.id.as_str())
            .collect();
        // The later of two current states that a step stands between alone: its evaluation, or
        // `None` for the final geometry. Nothing after the step changed a body before it.
        let mut later_state: BTreeMap<&str, Option<&str>> = BTreeMap::new();
        let mut lives = super::consumed::Lives::default();
        let mut opening: BTreeSet<&str> = BTreeSet::new();
        for history in &histories {
            let ranks: BTreeMap<&str, usize> = history
                .members
                .iter()
                .enumerate()
                .map(|(i, id)| (id.as_str(), i.saturating_add(1)))
                .collect();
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
            // Nothing stands before the first shape step of a history that starts without a body,
            // so any body right after it shows its change.
            let mut begins = ranks
                .iter()
                .filter(|(id, _)| shape.contains(**id))
                .map(|(id, rank)| (*rank, *id))
                .collect::<Vec<_>>();
            begins.sort_unstable();
            let first = begins.first().copied();
            let second = begins.get(1).map(|(rank, _)| *rank);
            let mut starts_empty = true;
            let mut opened: BTreeSet<String> = BTreeSet::new();
            for evaluation in &ir.design.evaluations {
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
                let Some(state) = stated.get(evaluation.id.as_str()) else {
                    continue;
                };
                let Evaluated::State(position) = &evaluation.of else {
                    continue;
                };
                if let Some(at) = rank(position) {
                    lives.read(&history.definition, at, state.complete, &state.gone);
                    if !state.holds.is_empty() {
                        if first.is_some_and(|(rank, _)| at < rank) {
                            starts_empty = false;
                        } else if second.is_none_or(|rank| at < rank)
                            && evaluation.status == EvaluationStatus::Current
                        {
                            opened.extend(state.holds.iter().cloned());
                        }
                    }
                }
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
                let mut steps: Vec<&str> = ranks
                    .iter()
                    .filter(|(id, r)| **r > a.min(b) && **r <= a.max(b) && shape.contains(**id))
                    .map(|(id, _)| *id)
                    .collect();
                if steps.len() > 1 {
                    steps.retain(|id| !adds_nothing.contains(id));
                }
                let based = match &content.base {
                    StateBase::Evaluation(id) => evaluations
                        .get(id.as_str())
                        .is_some_and(|base| base.status == EvaluationStatus::Current),
                    StateBase::Empty => true,
                    StateBase::Current(at) => {
                        current_state(&ir.design, evaluation.scope.as_str(), at)
                    }
                };
                let current = based && evaluation.status == EvaluationStatus::Current;
                let [feature] = steps.as_slice() else {
                    let last = steps
                        .iter()
                        .find(|id| ranks.get(**id) == Some(&a.max(b)))
                        .filter(|id| current && !history.rolled_back.contains(**id));
                    if let Some(named) = named.as_ref().filter(|_| !steps.is_empty()) {
                        let owners = self.owners_changed(content, &ir.geometry, named);
                        self.shared.add(&steps, last.copied(), owners);
                    }
                    continue;
                };
                let feature = *feature;
                self.isolated.insert(feature.to_owned());
                if current && !history.rolled_back.contains(feature) {
                    let later = match &content.base {
                        StateBase::Evaluation(id) if b > a => Some(id.as_str()),
                        StateBase::Current(_) if b > a => None,
                        _ => Some(evaluation.id.as_str()),
                    };
                    later_state.entry(feature).or_insert(later);
                }
                let from_complete = match &content.base {
                    StateBase::Empty => true,
                    StateBase::Current(_) => !stored.omits_in(&history.definition),
                    StateBase::Evaluation(id) => evaluations.get(id.as_str()).is_some_and(|base| {
                        stated
                            .get(id.as_str())
                            .map_or_else(|| stored.complete(base), |state| state.complete)
                    }),
                };
                if state.complete && from_complete && !stored.rests_on_assumed(feature) {
                    self.settled.insert(feature.to_owned());
                }
                let mut changed = BTreeSet::new();
                let dressed = dressed(content, &ir.geometry);
                ir_retain::each_identity(&content.delta.records, &mut |id| {
                    if !dressed.contains(id) {
                        changed.extend(self.bodies(id));
                    }
                });
                for record in &content.delta.removed {
                    changed.extend(self.bodies(removed_id(record)));
                }
                let targets = self.feature_bodies.entry(feature.to_owned()).or_default();
                for body in changed {
                    targets.extend(descendants.get(&body).into_iter().flatten().cloned());
                }
            }
            if let Some((_, first)) = first.filter(|_| starts_empty && !opened.is_empty()) {
                opening.insert(first);
                self.opened.insert(first.to_owned(), opened);
            }
        }
        self.imports(ir);
        if named.is_some() {
            self.shared.read(&ir.design.features);
            self.unshown = Some(
                ir.design
                    .features
                    .iter()
                    .filter(|step| step.suppressed != Some(Dimension::Literal(true)))
                    .map(|step| step.id.as_str())
                    .filter(|id| {
                        shape.contains(id)
                            && !opening.contains(id)
                            && self.feature_bodies.get(*id).is_none_or(BTreeSet::is_empty)
                    })
                    .map(str::to_owned)
                    .collect(),
            );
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
        for feature in &ir.design.features {
            // An import adds the bodies it states and changes no other.
            if let cadmpeg_ir::design::feature::FeatureOperation::Stored {
                bodies: Some(added),
                ..
            } = &feature.definition.operation
            {
                let id = feature.id.as_str();
                if !added.is_empty()
                    && self.feature_bodies.get(id).is_some_and(|changed| {
                        added.iter().all(|body| changed.contains(body.as_str()))
                    })
                {
                    self.settled.insert(id.to_owned());
                }
            }
        }
        let names: HashMap<usize, &str> = self
            .ids
            .iter()
            .filter(|(_, number)| self.reach.contains_key(number))
            .map(|(id, number)| (*number, id.as_str()))
            .collect();
        let consumed = super::consumed::find(
            ir,
            &histories,
            &lives,
            &self.feature_bodies,
            &|id| {
                self.bodies(id)
                    .filter_map(|number| names.get(&number))
                    .map(|id| (*id).to_owned())
                    .collect()
            },
            &|scope| stored.omits_in(scope),
        );
        self.consumed = consumed;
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
        let holders: BTreeMap<&str, &str> = ir
            .design
            .features
            .iter()
            .filter_map(|feature| {
                let id = feature.id.as_str();
                let stated = feature.component.as_ref().map(|id| id.as_str());
                Some((id, stated.or_else(|| timelines.get(id).copied())?))
            })
            .collect();
        for feature in &features {
            let id = feature.id.as_str();
            let Some(changed) = self.feature_bodies.get(id) else {
                continue;
            };
            let away = serde_json::to_value(&feature.definition).is_ok_and(|definition| {
                super::solved_plane::uses(&definition, &ir.design)
                    .iter()
                    .any(|used| holders.get(used.datum.as_str()) != holders.get(id))
            });
            // Bodies the reader only assumed around the step don't show which faces it made.
            if !away || stored.rests_on_assumed(id) {
                continue;
            }
            let mut parts = changed.iter().map(|body| homes.get(body.as_str()));
            let Some(Some(part)) = parts.next() else {
                continue;
            };
            if part.len() != 1 || !parts.all(|other| other == Some(part)) {
                continue;
            }
            let Some(before) = stored.faces_before(id) else {
                continue;
            };
            let after = stored.records_after(id);
            let current = current_bodies(&ir.design, id);
            let Some(records) = after.as_deref().or(current.as_ref().map(|_| &ir.geometry)) else {
                continue;
            };
            let bodies: BTreeSet<&str> = records
                .bodies
                .iter()
                .map(|body| body.id.as_str())
                .filter(|body| {
                    self.ids
                        .get(*body)
                        .and_then(|number| descendants.get(number))
                        .is_some_and(|targets| {
                            targets
                                .iter()
                                .all(|body| homes.get(body.as_str()) == Some(part))
                        })
                })
                .collect();
            if let Some(found) = super::solved_plane::Faces::of(&bodies, records, &before) {
                self.faces.insert(id.to_owned(), found);
            }
        }
        let owner_of = |feature: &cadmpeg_ir::design::feature::Feature| {
            let own = feature.component.as_ref().map(|id| id.as_str().to_owned());
            own.or_else(|| {
                timelines
                    .get(feature.id.as_str())
                    .map(|id| (*id).to_owned())
            })
        };
        // The components whose steps build each sketch. A sketch without a step of its own is
        // built by the step that owns it.
        let mut builders: BTreeMap<&str, BTreeSet<Option<String>>> = BTreeMap::new();
        for sketch in &ir.design.sketches {
            if let Some(feature) = ir
                .design
                .features
                .iter()
                .find(|feature| feature.id == sketch.owner)
            {
                builders
                    .entry(sketch.id.as_str())
                    .or_default()
                    .insert(owner_of(feature));
            }
        }
        for feature in &ir.design.features {
            if let cadmpeg_ir::design::feature::FeatureOperation::Sketch(sketch) =
                &feature.definition.operation
            {
                builders
                    .entry(sketch.as_str())
                    .or_default()
                    .insert(owner_of(feature));
            }
        }
        let mut evidence = BTreeMap::new();
        for feature in features {
            let id = feature.id.as_str();
            if !matches!(
                feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Extrude(_)
                    | cadmpeg_ir::design::feature::FeatureOperation::Revolve(_)
                    | cadmpeg_ir::design::feature::FeatureOperation::Pattern(_)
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
            let owner = owner_of(feature);
            let home = |body: &String| {
                homes.get(body.as_str()).is_some_and(|parts| {
                    owner.as_deref().is_some_and(|owner| parts.contains(owner))
                })
            };
            let at_home = changed.iter().any(home);
            if at_home {
                let Ok(row) = serde_json::to_value(&feature.definition) else {
                    continue;
                };
                let mut named = Vec::new();
                strings(&row, &mut named);
                let borrows = named.iter().any(|id| {
                    builders
                        .get(*id)
                        .is_some_and(|owners| !owners.contains(&owner))
                });
                if !borrows {
                    continue;
                }
            }
            let bound = later_state.get(id).copied();
            let after = stored
                .records_after(id)
                .or_else(|| stored.records(bound.flatten()?));
            let current = if after.is_none() && bound != Some(None) {
                current_bodies(&ir.design, id)
            } else {
                None
            };
            let records: &Topology = match &after {
                Some(records) => records,
                None if bound == Some(None) || current.is_some() => &ir.geometry,
                None => continue,
            };
            let mut held = records.bodies.iter().filter(|body| {
                current
                    .as_ref()
                    .is_none_or(|current| current.contains(body.id.as_str()))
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
                super::profile_frame::Evidence::of(feature, &ir.design, body.id.as_str(), records)
            {
                if at_home {
                    self.borrowed.insert(id.to_owned(), found);
                } else {
                    evidence.insert(id.to_owned(), found);
                }
            } else if at_home {
                // Only the place of a sketch is asked for a step of the part's own component.
            } else if let Some(found) =
                super::pattern_frame::Turned::of(feature, &ir.design, body.id.as_str(), records)
            {
                self.turned.insert(id.to_owned(), found);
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
            ir_retain::each_record(topology, &mut |id, row: Value| {
                let Some(&from) = self.ids.get(id) else {
                    return;
                };
                let mut refs = Vec::new();
                strings(&row, &mut refs);
                if let Some(list) = below.get_mut(from) {
                    list.extend(
                        refs.into_iter()
                            .filter_map(|to| self.ids.get(to).copied())
                            .filter(|to| {
                                *to != from && !owned.get(*to).copied().unwrap_or_default()
                            }),
                    );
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

    /// The bodies each record that `content` changes belongs to, in any state.
    fn owners_changed(
        &self,
        content: &StateContent,
        last: &Topology,
        names: &HashMap<usize, String>,
    ) -> BTreeSet<BTreeSet<String>> {
        let mut out = BTreeSet::new();
        let mut add = |id: &str| {
            let named = |number: usize| names.get(&number).cloned();
            out.insert(self.bodies(id).filter_map(named).collect());
        };
        let dressed = dressed(content, last);
        ir_retain::each_identity(&content.delta.records, &mut |id| {
            if !dressed.contains(id) {
                add(id);
            }
        });
        for record in &content.delta.removed {
            add(removed_id(record));
        }
        out
    }

    /// Whether the stored states show what `step` changed in `part`, or it can change no body.
    pub fn shows(&self, step: &str, part: &super::shared_change::Part) -> bool {
        self.unshown.as_ref().is_some_and(|unshown| {
            !unshown.contains(step)
                || self
                    .shared
                    .shows(step, part, &|body| self.apart(step, body, part))
        })
    }

    /// Whether `body` has nothing to do with `part`: it became only final bodies of others, or it
    /// is gone, the steps known to have changed it are all outside, and no step of the part shares
    /// a difference that holds it, beside the one `step` ends.
    fn apart(&self, step: &str, body: &str, part: &super::shared_change::Part) -> bool {
        let became = self.holders(body);
        !became.is_empty()
            && became.iter().all(|id| {
                if self.finals.contains(id) {
                    return !part.bodies.contains(id);
                }
                let opened = part.steps.iter().filter_map(|step| self.opened.get(step));
                let mut known = self
                    .feature_bodies
                    .iter()
                    .filter(|(_, changed)| changed.contains(id))
                    .map(|(step, _)| step)
                    .peekable();
                !self.shared.held_with(step, part, id)
                    && known.peek().is_some()
                    && known.all(|step| !part.steps.contains(step))
                    && !opened.flatten().any(|held| held == id)
            })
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
    /// The features that picks of the slice are pinned to and the slice leaves out.
    pub pins: &'a BTreeSet<String>,
}

/// What a slice keeps of the stored states.
#[derive(Default)]
pub(super) struct Retained {
    pub evaluations: Vec<Evaluation>,
    /// Steps whose output would require choosing between states stored at the same position.
    pub refused: BTreeMap<String, &'static str>,
    /// The kept feature after which the slice holds the state that the source holds after a
    /// feature of [`Timeline::pins`], by that feature. Only where the source stores both, up to
    /// date, and nothing that leads from one to the other changes the slice's bodies.
    pub same: BTreeMap<String, String>,
}

/// The stored states of `timeline` over the bodies of `slice`, for the features `slice` keeps.
pub(super) fn retain(
    slice: &Design,
    kept_bodies: &Topology,
    source: &CadIr,
    index: &Index,
    timeline: &Timeline<'_>,
) -> Result<Retained, String> {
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
    let by_id: HashMap<&str, usize> = rows
        .iter()
        .enumerate()
        .rev()
        .map(|(at, row)| (row.id.as_str(), at))
        .collect();
    let kept: BTreeMap<usize, &str> = slice
        .features
        .iter()
        .filter_map(|feature| Some((*ranks.get(feature.id.as_str())?, feature.id.as_str())))
        .collect();
    if kept.is_empty() {
        return Ok(Retained::default());
    }

    // The bodies of the slice: those it ends with, those its features name, and those its
    // features change.
    let mut bodies: BTreeSet<usize> = kept_bodies
        .bodies
        .iter()
        .filter_map(|body| index.ids.get(body.id.as_str()).copied())
        .collect();
    for feature in &slice.features {
        let row = serde_json::to_value(feature).map_err(|err| err.to_string())?;
        let mut refs = Vec::new();
        strings(&row, &mut refs);
        for id in refs {
            bodies.extend(index.bodies(id));
        }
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
            StateBase::Evaluation(id) => by_id
                .get(id.as_str())
                .and_then(|at| state(*at))
                .and_then(|(_, _, position)| rank(position)),
        };
        // The difference between two states is the work of the members between them.
        let (Some(here), Some(base)) = (here, base) else {
            continue;
        };
        let (from, to) = (here.min(base), here.max(base));
        if !kept
            .keys()
            .any(|rank| (from..to).contains(&rank.saturating_sub(1)))
        {
            continue;
        }
        let dressed = dressed(content, &source.geometry);
        ir_retain::each_identity(&content.delta.records, &mut |id| {
            if !dressed.contains(id) {
                bodies.extend(index.bodies(id));
            }
        });
        for record in &content.delta.removed {
            bodies.extend(index.bodies(removed_id(record)));
        }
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

    // Restating just the first of several states at one source position would turn an
    // ambiguous output into a unique one. Keep no such output, and refuse its step instead.
    // Even equal duplicates are ambiguous to the other readers of stored states.
    let mut seen = BTreeSet::new();
    let mut repeated = BTreeSet::new();
    for row in rows {
        if row.scope != timeline.scope.definition
            || row.configuration.as_ref() != timeline.configuration
        {
            continue;
        }
        let Evaluated::State(position) = &row.of else {
            continue;
        };
        if let Some(rank) = rank(position) {
            if !seen.insert(rank) {
                repeated.insert(rank);
            }
        }
    }
    let mut refused = BTreeMap::new();
    chosen.retain(|feature_rank, (at, _)| {
        let ambiguous = state(*at)
            .and_then(|(_, _, position)| rank(position))
            .is_some_and(|rank| repeated.contains(&rank));
        if ambiguous {
            let feature = kept.get(feature_rank).or_else(|| kept.values().next());
            if let Some(feature) = feature {
                refused.insert(
                    (*feature).to_owned(),
                    "the source stores more than one state at this step's body position; choosing \
                     between them is not supported yet",
                );
            }
        }
        !ambiguous
    });

    // A state's chain back to the one its source chain starts from.
    let chain = |at: usize| {
        let mut chain = vec![at];
        let mut seen = BTreeSet::from([at]);
        let mut current = at;
        loop {
            match &rows.get(current)?.content.as_ref()?.base {
                StateBase::Empty => return Some(chain),
                StateBase::Current(_) => {
                    return index.extents.contains_key(&current).then_some(chain)
                }
                StateBase::Evaluation(id) => {
                    let base = *by_id.get(id.as_str())?;
                    if !seen.insert(base) {
                        return None;
                    }
                    chain.push(base);
                    current = base;
                }
            }
        }
    };
    // Two states hold the slice's bodies alike when their chains start from one state and no
    // difference that only one of them has touches those bodies. A state or a difference that is
    // not up to date proves nothing.
    let alike = |one: usize, other: usize| {
        let (Some(first), Some(second)) = (chain(one), chain(other)) else {
            return false;
        };
        let start = |chain: &[usize]| {
            let root = rows.get(*chain.last()?)?;
            Some((&root.scope, &root.content.as_ref()?.base))
        };
        let current = |at: usize| {
            rows.get(at)
                .is_some_and(|row| row.status == EvaluationStatus::Current)
        };
        let differs = |chain: &[usize], from: &[usize]| {
            chain
                .iter()
                .any(|at| !from.contains(at) && (touched.contains(at) || !current(*at)))
        };
        current(one)
            && current(other)
            && (first.last() == second.last() || start(&first) == start(&second))
            && !differs(&first, &second)
            && !differs(&second, &first)
    };
    // The state stored at a position. Two there say nothing, as for every other reader.
    let only = |rank: usize| {
        if repeated.contains(&rank) {
            return None;
        }
        let mut there = candidates.iter().filter(|(at, _)| *at == rank);
        let (_, state) = there.next()?;
        there.next().is_none().then_some(*state)
    };
    let mut same = BTreeMap::new();
    for pin in timeline.pins {
        let Some(&there) = ranks.get(pin.as_str()) else {
            continue;
        };
        let Some((feature_rank, feature)) = kept.range(..there).next_back() else {
            continue;
        };
        let Some((at, _)) = chosen.get(feature_rank) else {
            continue;
        };
        // The part's own feature must have a state of its own, not merely borrow the first
        // one stored after an omitted feature. That borrowed state cannot prove a moved pin.
        let here = only(*feature_rank).filter(|here| here == at);
        if let (Some(here), Some(stored)) = (here, only(there)) {
            if alike(here, stored) {
                same.insert(pin.clone(), (here, (*feature).to_owned()));
            }
        }
    }

    let mut chains: Vec<_> = chosen
        .into_values()
        .filter_map(|(at, position)| Some((chain(at)?, position)))
        .collect();
    // A state is written after the one it builds on, so a base is always one already written.
    chains.sort_by_key(|(chain, _)| chain.len());
    let mut written: BTreeSet<usize> = BTreeSet::new();
    let mut out = Vec::new();
    for (chain, position) in chains {
        let Some(&at) = chain.first() else { continue };
        let Some(row) = rows.get(at) else { continue };
        let split = chain
            .iter()
            .position(|link| written.contains(link))
            .unwrap_or(chain.len());
        let base = chain.get(split).and_then(|link| rows.get(*link));
        let mut difference = Difference::default();
        if base.is_none() {
            if let Some(extent) = chain.last().and_then(|root| index.extents.get(root)) {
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
        for link in chain.iter().take(split).rev() {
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
    Ok(Retained {
        evaluations: out,
        refused,
        same: same
            .into_iter()
            .filter(|(_, (at, _))| written.contains(at))
            .map(|(pin, (_, feature))| (pin, feature))
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
    use std::path::{Path, PathBuf};

    use super::*;

    /// Two stored states at one source position must not become one certain output merely
    /// because a component slice keeps only the first row. Also cover a state moved from a
    /// step the part leaves out, and ambiguity at the start of the part's timeline.
    #[test]
    fn a_slice_refuses_duplicate_output_states_in_either_storage_order() {
        use crate::design_history::tests as design;
        use serde_json::json;

        for position in [0, 1, 2] {
            for duplicate in ["equal", "different", "no content"] {
                for reverse in [false, true] {
                    let mut source = design::scopes(
                        (1..=3)
                            .map(|n| {
                                design::feature(
                                    n,
                                    "Step",
                                    design::extrude(
                                        1,
                                        Some(design::blind(2.0)),
                                        design::new_body(),
                                    ),
                                )
                            })
                            .collect(),
                        vec![design::square_sketch(1, 1)],
                        &[],
                    );
                    let scope = source.design.scopes[0].definition.clone();
                    let records = serde_json::to_value(&source.geometry).unwrap();
                    let after = |n| {
                        json!({"kind": "after", "value": {
                            "kind": "feature", "value": design::feature_id(n)}})
                    };
                    let place = if position == 0 {
                        json!({"kind": "start", "value": design::FIRST_TIMELINE})
                    } else {
                        after(position)
                    };
                    let state = |n, place: Value, records: Value| {
                        json!({"id": format!("test:design:evaluation#{n}"), "scope": scope,
                            "status": "current", "of": {"kind": "state", "value": place},
                            "content": {"base": {"kind": "empty"}, "delta": {
                                "records": records, "removed": [], "names": [], "owners": {},
                                "members": {}, "instance_bodies": [], "poses": []}}})
                    };
                    let mut second = records.clone();
                    if duplicate == "different" {
                        second["points"][0]["position"]["x"] = json!(-2.0);
                    }
                    let mut evaluations = vec![
                        state(1, place.clone(), records.clone()),
                        state(2, place, second),
                        state(3, after(3), records),
                    ];
                    if duplicate == "no content" {
                        evaluations[1].as_object_mut().unwrap().remove("content");
                    }
                    if reverse {
                        evaluations.reverse();
                    }
                    source.design.evaluations = serde_json::from_value(json!(evaluations)).unwrap();
                    let index = Index::new(&source).unwrap();
                    let mut slice = source.design.clone();
                    slice.features.retain(|feature| {
                        feature.id.as_str() == design::feature_id(1)
                            || feature.id.as_str() == design::feature_id(3)
                    });
                    let members: Vec<_> = (1..=3).map(design::feature_id).collect();
                    let container =
                        serde_json::from_value(json!("dutchman:slice:container#timeline")).unwrap();
                    let pins = BTreeSet::from([design::feature_id(2)]);
                    let retained = retain(
                        &slice,
                        &source.geometry,
                        &source,
                        &index,
                        &Timeline {
                            scope: &source.design.scopes[0],
                            configuration: None,
                            members: &members,
                            container: &container,
                            pins: &pins,
                        },
                    )
                    .unwrap();
                    let case = format!("{position} {duplicate} {reverse}");
                    assert!(
                        retained.refused.contains_key(&design::feature_id(1)),
                        "{case}"
                    );
                    assert!(retained.same.is_empty(), "{case}");
                    assert_eq!(retained.evaluations.len(), 1, "{case}");
                    assert!(
                        retained.evaluations.iter().all(|evaluation| {
                            evaluation.of
                                == Evaluated::State(Position::After(Member::Feature(
                                    serde_json::from_value(json!(design::feature_id(3))).unwrap(),
                                )))
                        }),
                        "{case}"
                    );
                }
            }
        }
    }

    /// The final bodies connected to each body, from a list of the bodies every record was in.
    fn from_record_lists(topologies: &[&Topology]) -> BTreeMap<String, BTreeSet<String>> {
        let mut record_bodies: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for topology in topologies {
            let parents: BTreeMap<&str, &str> = owners(topology).into_iter().collect();
            let bodies: BTreeSet<&str> = topology.bodies.iter().map(|b| b.id.as_str()).collect();
            for &record in parents.keys().chain(&bodies) {
                let mut at = record;
                let mut depth = 0;
                loop {
                    if bodies.contains(at) {
                        record_bodies.entry(record).or_default().insert(at);
                        break;
                    }
                    let Some(parent) = parents.get(at) else { break };
                    at = parent;
                    depth += 1;
                    assert!(depth < super::super::MAX_DEPTH, "{record} is {depth} deep");
                }
            }
        }
        let mut links: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for bodies in record_bodies.values() {
            let Some(first) = bodies.first() else {
                continue;
            };
            for body in bodies {
                links.entry(first).or_default().insert(body);
                links.entry(body).or_default().insert(first);
            }
        }
        let finals: BTreeSet<&str> = topologies
            .first()
            .into_iter()
            .flat_map(|last| last.bodies.iter().map(|b| b.id.as_str()))
            .collect();
        links
            .keys()
            .map(|&body| {
                let mut pending = vec![body];
                let mut seen = BTreeSet::new();
                while let Some(body) = pending.pop() {
                    if seen.insert(body) {
                        pending.extend(links.get(body).into_iter().flatten().copied());
                    }
                }
                let found = seen.intersection(&finals).map(|id| (*id).to_owned());
                (body.to_owned(), found.collect())
            })
            .collect()
    }

    /// Compares both ways over the states of one file: the states read, the bodies compared, and
    /// the bodies connected to a final body of another name.
    fn compare(path: &Path) -> Option<[usize; 3]> {
        let format = crate::Format::from_path(path)?;
        let model = crate::read(format, path, &mut crate::Report::default()).ok()?;
        let ir: &CadIr = &model.ir;
        let index = crate::design_history::states::StateIndex::new(ir);
        let states: Vec<_> = ir
            .design
            .evaluations
            .iter()
            .filter_map(|evaluation| index.resolved_state(evaluation))
            .collect();
        let topologies: Vec<&Topology> = std::iter::once(&ir.geometry)
            .chain(states.iter().map(|state| state.records()))
            .collect();
        let mut shared = super::super::shared_bodies::SharedBodies::default();
        for topology in &topologies {
            shared.read(
                topology.bodies.iter().map(|body| body.id.as_str()),
                owners(topology).into_iter(),
            );
        }
        let finals: BTreeSet<&str> = ir.geometry.bodies.iter().map(|b| b.id.as_str()).collect();
        let shared = shared.finals(&finals);
        let expected = from_record_lists(&topologies);
        let mut joined = 0;
        for (body, want) in &expected {
            assert_eq!(&shared.of(body), want, "{body} in {}", path.display());
            joined += usize::from(want.iter().any(|id| id != body));
        }
        Some([states.len(), expected.len(), joined])
    }

    #[test]
    fn stored_states_join_the_bodies_that_share_a_record() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let mut total = [0; 3];
        for name in [
            "design_copy_paste.f3d",
            "extrude_two_sided_signs.f3d",
            "fusion_split_body_origin.f3d",
            "fusion_split_body_plane.f3d",
            "fusion_split_extended_two_posts.f3d",
            "fusion_split_face_plane.f3d",
        ] {
            let found = compare(&fixtures.join(name)).unwrap_or_else(|| panic!("{name} is read"));
            total = std::array::from_fn(|at| total[at] + found[at]);
        }
        assert!(total.iter().all(|&count| count > 0), "{total:?}");
    }

    #[test]
    #[ignore = "reads the designs that the list DUTCHMAN_TEST_DESIGNS names, run on demand"]
    fn listed_designs_join_the_bodies_that_share_a_record() {
        let list = std::env::var("DUTCHMAN_TEST_DESIGNS").expect("DUTCHMAN_TEST_DESIGNS is set");
        let list = std::fs::read_to_string(list).unwrap();
        let mut total = [0; 3];
        let (mut read, mut unread) = (0, 0);
        for path in list.lines().map(PathBuf::from) {
            let Some(found) = compare(&path) else {
                unread += 1;
                continue;
            };
            read += 1;
            total = std::array::from_fn(|at| total[at] + found[at]);
        }
        eprintln!("designs {read}, not read {unread}, [states, bodies, joined] {total:?}");
        assert!(read > 0);
    }
}
