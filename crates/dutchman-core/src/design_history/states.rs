//! The bodies the stored states of the design layer hold that the final geometry does not: the
//! body a feature made and a later feature consumed, and the earlier state of a body a later
//! feature changed.
//!
//! The design layer states each stored state as an evaluation of a position of the history: the
//! model after a member, or at the start of a container. The bodies a feature's input state
//! holds and its own state does not are the bodies it consumed; the bodies its own state holds
//! and its input state does not are the bodies it made. A body the final geometry does not hold,
//! or holds with other faces, exists only in these states, so a conversion that wants it reads
//! the state again through [`topology`].

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::evaluation::Evaluation;
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::names::{GenerationRole, NameKind, TopoName};
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

/// Resolve through the active conversion's bounded immutable-document cache.
///
/// # Errors
/// Returns cadmpeg's original resolution error without changing limits or semantics.
#[doc(hidden)]
pub fn resolved_evaluation_state(
    ir: &CadIr,
    id: &cadmpeg_ir::design::ids::EvaluationId,
    limits: &ResourceLimits,
) -> Result<
    Rc<cadmpeg_ir::design::edit::state_view::ResolvedState>,
    cadmpeg_ir::design::edit::state_view::StateResolutionError,
> {
    super::resolution_cache::resolve(ir, id, limits)
}

/// A body only a stored state of the history holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateBody {
    /// The body's id in the state that holds it.
    pub id: String,
    /// The body's name, when the state gives it one.
    pub name: Option<String>,
    /// The evaluation that holds the state.
    pub evaluation: String,
    /// The body of the final geometry this is an earlier state of, when the final geometry holds
    /// a body of the same id with other faces.
    pub state_of: Option<String>,
}

/// Where a feature stands: its scope, the position before it and the position after it.
struct Place<'a> {
    scope: &'a DesignScope,
    before: Position,
    after: Position,
}

/// The members of `container` in order, nested containers flattened, as `(feature, the position
/// before it, the position after it)`.
fn walk(
    containers: &BTreeMap<&str, &Container>,
    id: &ContainerId,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<(FeatureId, Position, Position)>,
    positions: &mut BTreeMap<Position, usize>,
) {
    if !seen.insert(id.as_str().to_owned()) {
        return;
    }
    let Some(container) = containers.get(id.as_str()) else {
        return;
    };
    let members: Vec<&Member> = match container {
        Container::Ordered { members, .. } => members.iter().collect(),
        // No order is stated in a container of another kind, so no position before a member of
        // it is.
        Container::Unordered { .. } | Container::Unstated { .. } => return,
    };
    let mut before = Position::Start(id.clone());
    positions.insert(before.clone(), out.len());
    for member in members {
        let after = Position::After(member.clone());
        match member {
            Member::Feature(feature) => out.push((feature.clone(), before.clone(), after.clone())),
            Member::Container(inner) => walk(containers, inner, seen, out, positions),
        }
        positions.insert(after.clone(), out.len());
        before = after;
    }
}

/// Timeline positions shared by all output lookups in one projection.
pub(super) struct OutputIndex<'a> {
    places: BTreeMap<String, Place<'a>>,
    named: BTreeMap<&'a str, Vec<String>>,
    positions: BTreeMap<Position, usize>,
}

impl<'a> OutputIndex<'a> {
    pub(super) fn new(ir: &'a CadIr) -> Self {
        let containers: BTreeMap<&str, &Container> = ir
            .design
            .containers
            .iter()
            .map(|container| (container.id().as_str(), container))
            .collect();
        let mut places = BTreeMap::new();
        let mut positions = BTreeMap::new();
        let mut order = Vec::new();
        for scope in &ir.design.scopes {
            let first = order.len();
            let mut seen = BTreeSet::new();
            for root in &scope.roots {
                walk(&containers, root, &mut seen, &mut order, &mut positions);
            }
            for (id, before, after) in order.iter().skip(first) {
                // The scan returned the first occurrence, including across scopes.
                places.entry(id.as_str().to_owned()).or_insert(Place {
                    scope,
                    before: before.clone(),
                    after: after.clone(),
                });
            }
        }
        let mut named: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for (entity, entry) in ir.design.names.entries() {
            if let (
                EntityRef::Body(body),
                Some(TopoName::Generated {
                    kind: NameKind::Body,
                    feature,
                    role: Some(GenerationRole::Body),
                    ..
                }),
            ) = (entity, &entry.name)
            {
                named
                    .entry(feature.as_str())
                    .or_default()
                    .push(body.as_str().to_owned());
            }
        }
        Self {
            places,
            named,
            positions,
        }
    }

    #[cfg(test)]
    pub(super) fn final_outputs(&self, ir: &CadIr, feature: &str) -> Vec<String> {
        StateIndex::new(ir).final_outputs(feature)
    }

    pub(super) fn named_outputs(&self, feature: &str) -> Vec<String> {
        self.named.get(feature).cloned().unwrap_or_default()
    }
}

/// Borrowed evaluation lookups. Keep source order within buckets, including duplicate ids:
/// the former scans selected the first matching record.
struct Evaluations<'a> {
    /// The scopes with any evaluation at all.
    scopes: BTreeSet<&'a str>,
    ids: BTreeMap<&'a str, &'a Evaluation>,
    states: BTreeMap<(&'a str, u8, &'a str), Vec<&'a Evaluation>>,
    tools: BTreeMap<&'a str, Vec<&'a Evaluation>>,
    #[cfg(test)]
    visited: std::cell::Cell<usize>,
}

fn position_key(position: &Position) -> (u8, &str) {
    match position {
        Position::Start(id) => (0, id.as_str()),
        Position::After(Member::Feature(id)) => (1, id.as_str()),
        Position::After(Member::Container(id)) => (2, id.as_str()),
    }
}

impl<'a> Evaluations<'a> {
    fn new(evaluations: &'a [Evaluation]) -> Self {
        let mut index = Self {
            scopes: evaluations.iter().map(|e| e.scope.as_str()).collect(),
            ids: BTreeMap::new(),
            states: BTreeMap::new(),
            tools: BTreeMap::new(),
            #[cfg(test)]
            visited: std::cell::Cell::new(0),
        };
        for evaluation in evaluations {
            index
                .ids
                .entry(evaluation.id.as_str())
                .or_insert(evaluation);
            match &evaluation.of {
                Evaluated::State(position) if evaluation.content.is_some() => {
                    let (kind, id) = position_key(position);
                    index
                        .states
                        .entry((evaluation.scope.as_str(), kind, id))
                        .or_default()
                        .push(evaluation);
                }
                Evaluated::Tool(feature) => {
                    index
                        .tools
                        .entry(feature.as_str())
                        .or_default()
                        .push(evaluation);
                }
                _ => {}
            }
        }
        index
    }

    fn at(&self, scope: &DesignScope, position: &Position) -> Option<&'a Evaluation> {
        let (kind, id) = position_key(position);
        self.states
            .get(&(scope.definition.as_str(), kind, id))?
            .iter()
            .copied()
            .find(|evaluation| {
                #[cfg(test)]
                self.visited.set(self.visited.get() + 1);
                evaluation.configuration == scope.active_configuration
            })
    }
}

/// Stored evaluation records shared by all feature and body reads of one immutable document.
/// Failed resolutions are cached too; no cache survives the caller's conversion.
pub struct StateIndex<'a> {
    ir: &'a CadIr,
    resolver: Option<super::resolution_cache::Handle>,
    outputs: OutputIndex<'a>,
    evaluations: Evaluations<'a>,
    resolved: RefCell<BTreeMap<String, Option<Rc<ProjectionState>>>>,
    full_records: RefCell<BTreeMap<String, Option<std::rc::Weak<Topology>>>>,
    input_evaluations: BTreeMap<usize, Option<&'a Evaluation>>,
    pinned_evaluations: BTreeMap<Position, Option<&'a Evaluation>>,
    final_bodies: BTreeSet<&'a str>,
    final_faces: OnceCell<BodyFaces>,
    resolution_calls: std::cell::Cell<usize>,
    body_counts: RefCell<BTreeMap<String, Option<usize>>>,
}

#[derive(serde::Serialize)]
pub(super) struct ProjectionState {
    records: BodyRecords,
    names: Vec<Value>,
    has_faces: BTreeSet<String>,
    matches_final: BTreeSet<String>,
    #[serde(skip)]
    sampled: OnceCell<Option<Value>>,
}
#[derive(serde::Serialize)]
struct BodyRecords {
    bodies: Vec<BodyInfo>,
}
#[derive(serde::Serialize)]
struct BodyInfo {
    id: String,
    name: Option<String>,
}
impl ProjectionState {
    pub(super) fn write_cache(
        &self,
        mut writer: impl std::io::Write,
    ) -> Result<(), serde_json::Error> {
        serde_json::to_writer(&mut writer, self)?;
        serde_json::to_writer(writer, &self.sampled.get().and_then(Option::as_ref))
    }
}

struct StoredState<'a> {
    records: &'a Topology,
    names: Vec<Value>,
    name_count: usize,
    faces: OnceCell<BodyFaces>,
    sampled: OnceCell<Option<Value>>,
}

/// Face membership is independent of body placement. Build it once per queried topology,
/// rather than scanning all regions, shells and faces for every body.
#[derive(Default)]
struct BodyFaces {
    by_body: BTreeMap<String, BTreeSet<String>>,
    empty: BTreeSet<String>,
}

impl BodyFaces {
    fn new(topology: &Topology) -> Self {
        // Keep all links for duplicate identities, matching the former set-based scans.
        let mut regions: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for region in &topology.regions {
            regions
                .entry(region.id.as_str())
                .or_default()
                .insert(region.body.as_str());
        }
        let mut shells: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for shell in &topology.shells {
            if let Some(bodies) = regions.get(shell.region.as_str()) {
                shells.entry(shell.id.as_str()).or_default().extend(bodies);
            }
        }
        let mut index = Self::default();
        for face in &topology.faces {
            if let Some(bodies) = shells.get(face.shell.as_str()) {
                for body in bodies {
                    index
                        .by_body
                        .entry((*body).to_owned())
                        .or_default()
                        .insert(face.id.as_str().to_owned());
                }
            }
        }
        index
    }

    fn get(&self, body: &str) -> &BTreeSet<String> {
        self.by_body.get(body).unwrap_or(&self.empty)
    }
}

impl StoredState<'_> {
    fn faces(&self) -> &BodyFaces {
        self.faces.get_or_init(|| BodyFaces::new(self.records))
    }
}

impl<'a> StateIndex<'a> {
    /// Index the timeline once, resolving each evaluation only on its first use.
    pub fn new(ir: &'a CadIr) -> Self {
        let outputs = OutputIndex::new(ir);
        let mut input_evaluations = BTreeMap::new();
        let mut pinned_evaluations = BTreeMap::new();
        let active_scopes: BTreeSet<_> = ir
            .design
            .scopes
            .iter()
            .map(|scope| (&scope.definition, &scope.active_configuration))
            .collect();
        for evaluation in &ir.design.evaluations {
            let Evaluated::State(position) = &evaluation.of else {
                continue;
            };
            if evaluation.content.is_none()
                || !active_scopes.contains(&(&evaluation.scope, &evaluation.configuration))
            {
                continue;
            }
            let Some(rank) = outputs.positions.get(position) else {
                continue;
            };
            pinned_evaluations
                .entry(position.clone())
                .and_modify(|entry| *entry = None)
                .or_insert(Some(evaluation));
            // Two evaluations at the same global boundary do not establish a unique input.
            input_evaluations
                .entry(*rank)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(evaluation));
        }
        Self {
            ir,
            resolver: super::resolution_cache::handle(ir),
            outputs,
            evaluations: Evaluations::new(&ir.design.evaluations),
            resolved: RefCell::new(BTreeMap::new()),
            full_records: RefCell::new(BTreeMap::new()),
            input_evaluations,
            pinned_evaluations,
            final_bodies: ir
                .geometry
                .bodies
                .iter()
                .map(|body| body.id.as_str())
                .collect(),
            final_faces: OnceCell::new(),
            resolution_calls: std::cell::Cell::new(0),
            body_counts: RefCell::new(BTreeMap::new()),
        }
    }

    fn final_faces(&self) -> &BodyFaces {
        self.final_faces
            .get_or_init(|| BodyFaces::new(&self.ir.geometry))
    }

    fn resolve(&self, evaluation: &Evaluation) -> Option<Rc<ProjectionState>> {
        let mut resolved = self.resolved.borrow_mut();
        resolved
            .entry(evaluation.id.as_str().to_owned())
            .or_insert_with(|| {
                // cadmpeg selects the first id, including duplicate evaluation ids.
                self.evaluations
                    .ids
                    .get(evaluation.id.as_str())?
                    .content
                    .as_ref()?;
                if let Some(summary) = super::resolution_cache::derived_get(
                    self.ir,
                    &evaluation.id,
                    self.resolver.as_ref(),
                ) {
                    return Some(summary);
                }
                self.resolution_calls
                    .set(self.resolution_calls.get().saturating_add(1));
                let state = super::resolution_cache::resolve_bound(
                    self.ir,
                    &evaluation.id,
                    &ResourceLimits::default(),
                    self.resolver.as_ref(),
                )
                .ok()?;
                let full = StoredState {
                    records: state.records(),
                    faces: OnceCell::new(),
                    sampled: OnceCell::new(),
                    name_count: state.names().len(),
                    names: if state.records().bodies.len() <= SAMPLED_EDGES
                        && state.records().faces.len() <= SAMPLED_EDGES
                        && state.names().len() <= SAMPLED_EDGES
                    {
                        state
                            .names()
                            .iter()
                            .map(|(entity, entry)| {
                                json!({"entity": entity, "name": entry.name, "native": entry.native})
                            })
                            .collect()
                    } else {
                        Vec::new()
                    },
                };
                // Extract both visits' requirements while the full state is live.
                let _ = full.sampled.get_or_init(|| sample_input(&full));
                let faces = full.faces();
                let bodies: Vec<_> = full
                    .records
                    .bodies
                    .iter()
                    .map(|body| BodyInfo {
                        id: body.id.as_str().to_owned(),
                        name: body.name.clone(),
                    })
                    .collect();
                let has_faces = bodies
                    .iter()
                    .filter(|body| !faces.get(&body.id).is_empty())
                    .map(|body| body.id.clone())
                    .collect();
                let matches_final = bodies
                    .iter()
                    .filter(|body| {
                        self.final_bodies.contains(body.id.as_str())
                            && faces.get(&body.id) == self.final_faces().get(&body.id)
                    })
                    .map(|body| body.id.clone())
                    .collect();
                let summary = Rc::new(ProjectionState {
                    records: BodyRecords { bodies },
                    names: full.names,
                    has_faces,
                    matches_final,
                    sampled: full.sampled,
                });
                super::resolution_cache::derived_put(
                    self.ir,
                    &evaluation.id,
                    self.resolver.as_ref(),
                    Rc::clone(&summary),
                );
                Some(summary)
            })
            .clone()
    }

    /// Bodies made by a feature, using the shared state resolutions.
    /// The bodies a feature's tool result names without stating any geometry for them. They
    /// prove which body the feature made, and nothing about its shape.
    pub(super) fn identity_results(&self, feature: &str) -> Vec<String> {
        let Some(place) = self.outputs.places.get(feature) else {
            return Vec::new();
        };
        let mut found = BTreeSet::new();
        for evaluation in self.evaluations.tools.get(feature).into_iter().flatten() {
            if evaluation.scope != place.scope.definition
                || evaluation.configuration != place.scope.active_configuration
            {
                continue;
            }
            let Some(state) = self.resolve(evaluation) else {
                continue;
            };
            for body in &state.records.bodies {
                let id = body.id.as_str();
                if !state.has_faces.contains(id)
                    && !self.ir.geometry.bodies.iter().any(|b| b.id.as_str() == id)
                {
                    found.insert(id.to_owned());
                }
            }
        }
        found.into_iter().collect()
    }

    pub fn made_by(&self, feature: &str) -> Vec<StateBody> {
        let mut found = made_by_in(self, feature);
        // A producer may have both a state-transition output and a separately
        // captured tool result. Neither form of evidence replaces the other.
        let mut seen: BTreeSet<String> = found.iter().map(|body| body.id.clone()).collect();
        // A feature's unmerged tool can retain its full result after a later
        // input checkpoint replaces the model state at the same position.
        let Some(place) = self.outputs.places.get(feature) else {
            return found;
        };
        let tools = self
            .evaluations
            .tools
            .get(feature)
            .into_iter()
            .flatten()
            .copied()
            .filter(|evaluation| {
                matches!(&evaluation.of, Evaluated::Tool(id) if id.as_str() == feature)
                    && evaluation.scope == place.scope.definition
                    && evaluation.configuration == place.scope.active_configuration
            })
            .filter_map(|evaluation| Some((evaluation, self.resolve(evaluation)?)))
            .flat_map(|(evaluation, state)| {
                state
                    .records
                    .bodies
                    .iter()
                    .filter_map(|body| {
                        let id = body.id.as_str();
                        if !state.has_faces.contains(id) {
                            return None;
                        }
                        let final_body = self.final_bodies.contains(id);
                        if final_body && state.matches_final.contains(id) {
                            return None;
                        }
                        Some(StateBody {
                            id: id.to_owned(),
                            name: body.name.clone(),
                            evaluation: evaluation.id.as_str().to_owned(),
                            state_of: final_body.then(|| id.to_owned()),
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|body| seen.insert(body.id.clone()));
        found.extend(tools);
        found
    }
    /// Bodies consumed by a feature, using the shared state resolutions.
    pub fn consumed_by(&self, feature: &str) -> Vec<StateBody> {
        consumed_by_in(self, feature)
    }
    /// Full records, shared weakly while callers hold them; projection uses compact summaries.
    pub fn records(&self, id: &str) -> Option<Rc<Topology>> {
        if let Some(saved) = self.full_records.borrow().get(id) {
            if let Some(records) = saved.as_ref()?.upgrade() {
                return Some(records);
            }
        }
        let evaluation = self.evaluations.ids.get(id)?;
        let records = super::resolution_cache::resolve_bound(
            self.ir,
            &evaluation.id,
            &ResourceLimits::default(),
            self.resolver.as_ref(),
        )
        .ok()
        .map(|state| Rc::new(state.records().clone()));
        if records.is_none() {
            self.resolved.borrow_mut().insert(id.to_owned(), None);
        }
        let mut saved = self.full_records.borrow_mut();
        if saved.len() < 8192 || saved.contains_key(id) {
            saved.insert(id.to_owned(), records.as_ref().map(Rc::downgrade));
        }
        records
    }
    /// Records held by a historical body, fetched only when geometry is requested.
    pub fn topology(&self, body: &StateBody) -> Option<Topology> {
        Some(self.records(&body.evaluation)?.as_ref().clone())
    }
    pub(super) fn final_outputs(&self, feature: &str) -> Vec<String> {
        final_outputs_at(self, self.outputs.places.get(feature))
    }
    pub(super) fn named_outputs(&self, feature: &str) -> Vec<String> {
        let local = self
            .outputs
            .places
            .get(feature)
            .and_then(|place| self.evaluations.at(place.scope, &place.after))
            .and_then(|evaluation| self.resolve(evaluation))
            .map(|state| {
                state
                    .names
                    .iter()
                    .filter_map(|entry| {
                        (entry.pointer("/entity/kind").and_then(Value::as_str) == Some("body")
                            && entry.pointer("/name/value/feature").and_then(Value::as_str)
                                == Some(feature))
                        .then(|| {
                            entry
                                .pointer("/entity/value")
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                        })
                        .flatten()
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if local.is_empty() {
            self.outputs.named_outputs(feature)
        } else {
            local
        }
    }
    /// A unique join witnessed by adjacent stored states: one body gains faces
    /// while retaining an earlier face, and every other body's face inventory stays put.
    pub(super) fn unique_join(&self, feature: &str) -> Option<String> {
        let place = self.outputs.places.get(feature)?;
        let (input_id, before, _) = bodies(self, place.scope, &place.before)?;
        let (output_id, after, _) = bodies(self, place.scope, &place.after)?;
        if before.is_empty() || !before.keys().eq(after.keys()) {
            return None;
        }
        let input = self.records(&input_id)?;
        let output = self.records(&output_id)?;
        let input_faces = BodyFaces::new(&input);
        let output_faces = BodyFaces::new(&output);
        let mut target = None;
        for id in before.keys() {
            let old = input_faces.get(id);
            let new = output_faces.get(id);
            if old == new {
                continue;
            }
            if target.is_some() || old.is_disjoint(new) || new.difference(old).next().is_none() {
                return None;
            }
            target = Some(id.clone());
        }
        target
    }

    /// Exact equality of two uniquely stored, current states, including topology,
    /// names, ownership, membership, and placements. Missing content is no proof.
    pub(super) fn unchanged(&self, feature: &str) -> bool {
        let Some(place) = self.outputs.places.get(feature) else {
            return false;
        };
        // A stale base is not evidence, even if the endpoint claims to be current.
        if self.ir.design.evaluations.iter().any(|evaluation| {
            evaluation.scope == place.scope.definition
                && evaluation.configuration == place.scope.active_configuration
                && evaluation.status != cadmpeg_ir::design::evaluation::EvaluationStatus::Current
        }) {
            return false;
        }
        let unique = |position: &Position| {
            let mut matches = self.ir.design.evaluations.iter().filter(|evaluation| {
                evaluation.scope == place.scope.definition
                    && evaluation.configuration == place.scope.active_configuration
                    && evaluation.of == Evaluated::State(position.clone())
            });
            let evaluation = matches.next()?;
            if matches.next().is_some() || evaluation.content.is_none() {
                return None;
            }
            super::resolution_cache::resolve_bound(
                self.ir,
                &evaluation.id,
                &ResourceLimits::default(),
                self.resolver.as_ref(),
            )
            .ok()
        };
        match (unique(&place.before), unique(&place.after)) {
            (Some(before), Some(after)) => before == after,
            _ => false,
        }
    }

    /// Counts of the stored model bodies immediately before and after a feature.
    pub fn body_counts(&self, feature: &str) -> Option<(usize, usize)> {
        let place = self.outputs.places.get(feature)?;
        let count = |position: &Position| {
            let evaluation = self.evaluations.at(place.scope, position)?;
            if let Some(count) = super::resolution_cache::body_count(
                self.ir,
                &evaluation.id,
                &ResourceLimits::default(),
                self.resolver.as_ref(),
            ) {
                return count;
            }
            if let Some(state) = self.resolved.borrow().get(evaluation.id.as_str()) {
                return state.as_ref().map(|state| {
                    state
                        .records
                        .bodies
                        .iter()
                        .map(|body| body.id.as_str())
                        .collect::<BTreeSet<_>>()
                        .len()
                });
            }
            // Counts do not need a StoredState, a topology copy, sampled JSON,
            // or generated-name JSON. Memoize the compact result even outside a convert.
            *self
                .body_counts
                .borrow_mut()
                .entry(evaluation.id.as_str().to_owned())
                .or_insert_with(|| {
                    self.resolution_calls
                        .set(self.resolution_calls.get().saturating_add(1));
                    let state = super::resolution_cache::resolve_bound(
                        self.ir,
                        &evaluation.id,
                        &ResourceLimits::default(),
                        self.resolver.as_ref(),
                    )
                    .ok()?;
                    Some(
                        state
                            .records()
                            .bodies
                            .iter()
                            .map(|body| body.id.as_str())
                            .collect::<BTreeSet<_>>()
                            .len(),
                    )
                })
        };
        Some((count(&place.before)?, count(&place.after)?))
    }
    /// Body inventory for a pattern, including states with several bodies so the
    /// mapper can report the ambiguity rather than falling back to final identities.
    pub(super) fn input_bodies(&self, feature: &str) -> Option<Value> {
        let place = self.outputs.places.get(feature)?;
        let (id, held, _) = bodies(self, place.scope, &place.before)?;
        Some(
            json!({"id":id,"input_of":feature,"bodies":held.into_keys().collect::<Vec<_>>(),
            "faces":[],"edges":[],"vertices":[],"edge_geometry":[],"face_owners":[],"face_geometry":[],"body_writers":[]}),
        )
    }
    pub(super) fn has_current_input(&self, feature: &str) -> bool {
        let Some(place) = self.outputs.places.get(feature) else {
            return false;
        };
        self.evaluations
            .at(place.scope, &place.before)
            .is_some_and(|evaluation| {
                evaluation.status == cadmpeg_ir::design::evaluation::EvaluationStatus::Current
                    && self.resolve(evaluation).is_some()
            })
    }

    /// Whether the design layer stores any evaluation in `feature`'s scope.
    pub(super) fn has_evaluations(&self, feature: &str) -> bool {
        self.outputs.places.get(feature).is_some_and(|place| {
            self.evaluations
                .scopes
                .contains(place.scope.definition.as_str())
        })
    }

    /// Whether the anchor has a stored state, without sampling or requiring body geometry.
    pub(crate) fn selection_has_anchor(&self, feature: &str, at: &Value) -> bool {
        let Some(place) = self.outputs.places.get(feature) else {
            return false;
        };
        let evaluation = match at.get("kind").and_then(Value::as_str) {
            Some("input") => self.evaluations.at(place.scope, &place.before),
            Some("pinned") => {
                let Some(position) = at
                    .get("value")
                    .and_then(|v| serde_json::from_value::<Position>(v.clone()).ok())
                else {
                    return false;
                };
                self.evaluations.at(place.scope, &position)
            }
            _ => return true,
        };
        evaluation.is_some_and(|evaluation| self.resolve(evaluation).is_some())
    }

    /// The exact stored input evaluation projected to selection topology.
    pub fn input_topology(&self, feature: &str) -> Option<Value> {
        input_topology_in(self, feature, None)
    }
    /// A pinned selection names an exact position, never a nearest-state fallback.
    pub(super) fn pinned_input_topology(&self, feature: &str, at: &Value) -> Option<Value> {
        let position: Position = serde_json::from_value(at.get("value")?.clone()).ok()?;
        let mut topology = input_topology_in(self, feature, Some(&position))?;
        topology
            .as_object_mut()?
            .insert("selection_at".into(), at.clone());
        Some(topology)
    }
}

/// A stored state's evaluation id, body names by body id, and records.
type StateBodies = (
    String,
    BTreeMap<String, Option<String>>,
    Rc<ProjectionState>,
);

/// The bodies of the state of `scope` at `position`, with their names, when it is stored and
/// resolves.
fn bodies(index: &StateIndex<'_>, scope: &DesignScope, position: &Position) -> Option<StateBodies> {
    let evaluation = index.evaluations.at(scope, position)?;
    let state = index.resolve(evaluation)?;
    let named = state
        .records
        .bodies
        .iter()
        .map(|body| (body.id.as_str().to_owned(), body.name.clone()))
        .collect();
    Some((evaluation.id.as_str().to_owned(), named, state))
}

/// The ids of the faces of `body` in `topology`.
#[cfg(test)]
fn faces(topology: &Topology, body: &str) -> BTreeSet<String> {
    let regions: BTreeSet<&str> = topology
        .regions
        .iter()
        .filter(|region| region.body.as_str() == body)
        .map(|region| region.id.as_str())
        .collect();
    let shells: BTreeSet<&str> = topology
        .shells
        .iter()
        .filter(|shell| regions.contains(shell.region.as_str()))
        .map(|shell| shell.id.as_str())
        .collect();
    topology
        .faces
        .iter()
        .filter(|face| shells.contains(face.shell.as_str()))
        .map(|face| face.id.as_str().to_owned())
        .collect()
}

/// The bodies the state after `feature` holds that the state before it does not, and the final
/// geometry does not hold either (or holds with other faces): the bodies the feature made that
/// only the history keeps. Empty when the design layer stores no state on either side of it.
pub fn made_by(ir: &CadIr, feature: &str) -> Vec<StateBody> {
    StateIndex::new(ir).made_by(feature)
}

fn made_by_in(index: &StateIndex<'_>, feature: &str) -> Vec<StateBody> {
    let Some(place) = index.outputs.places.get(feature) else {
        return Vec::new();
    };
    let Some((evaluation, after, records)) = bodies(index, place.scope, &place.after) else {
        return Vec::new();
    };
    if after.is_empty() {
        return Vec::new();
    }
    let before = bodies(index, place.scope, &place.before)
        .map(|(_, bodies, _)| bodies)
        .unwrap_or_default();
    let mut found = Vec::new();
    for (id, name) in after {
        if before.contains_key(&id) {
            continue;
        }
        let state_of = if index.final_bodies.contains(id.as_str()) {
            // The final geometry holds this body: the state is only of use when a later feature
            // has changed it.
            if records.matches_final.contains(&id) {
                continue;
            }
            Some(id.clone())
        } else {
            None
        };
        found.push(StateBody {
            id,
            name,
            evaluation: evaluation.clone(),
            state_of,
        });
    }
    found
}

/// Final bodies first appearing in the stored state after this feature. These are
/// ordinary output bindings, rather than historical bodies requiring an import.
#[cfg(test)]
pub(super) fn final_outputs(ir: &CadIr, feature: &str) -> Vec<String> {
    StateIndex::new(ir).final_outputs(feature)
}

fn final_outputs_at(index: &StateIndex<'_>, place: Option<&Place<'_>>) -> Vec<String> {
    let Some(place) = place else {
        return Vec::new();
    };
    let Some((_, after, records)) = bodies(index, place.scope, &place.after) else {
        return Vec::new();
    };
    if after.is_empty() {
        return Vec::new();
    }
    let before = bodies(index, place.scope, &place.before)
        .map(|(_, bodies, _)| bodies)
        .unwrap_or_default();
    after
        .into_keys()
        .filter(|id| {
            !before.contains_key(id)
                && index.final_bodies.contains(id.as_str())
                && records.matches_final.contains(id)
        })
        .collect()
}

/// Final bodies the design layer's name table states `feature` generated as a body. A source
/// with no stored states binds its parts through these names.
#[cfg(test)]
pub(super) fn named_outputs(ir: &CadIr, feature: &str) -> Vec<String> {
    ir.design
        .names
        .entries()
        .iter()
        .filter_map(|(entity, entry)| match (entity, &entry.name) {
            (
                EntityRef::Body(body),
                Some(TopoName::Generated {
                    kind: NameKind::Body,
                    feature: producer,
                    role: Some(GenerationRole::Body),
                    ..
                }),
            ) if producer.as_str() == feature => Some(body.as_str()),
            _ => None,
        })
        .filter(|id| {
            ir.geometry
                .bodies
                .iter()
                .any(|body| body.id.as_str() == *id)
        })
        .map(str::to_owned)
        .collect()
}

/// The bodies the state before `feature` holds that the state after it does not: the bodies the
/// feature consumed. Empty when the design layer stores no state on either side of it.
pub fn consumed_by(ir: &CadIr, feature: &str) -> Vec<StateBody> {
    StateIndex::new(ir).consumed_by(feature)
}

fn consumed_by_in(index: &StateIndex<'_>, feature: &str) -> Vec<StateBody> {
    let Some(place) = index.outputs.places.get(feature) else {
        return Vec::new();
    };
    let Some((_, after, _)) = bodies(index, place.scope, &place.after) else {
        return Vec::new();
    };
    let Some((evaluation, before, _)) = bodies(index, place.scope, &place.before) else {
        return Vec::new();
    };
    before
        .into_iter()
        .filter(|(id, _)| !after.contains_key(id))
        .map(|(id, name)| StateBody {
            id,
            name,
            evaluation: evaluation.clone(),
            state_of: None,
        })
        .collect()
}

/// The records of the stored state that holds `body`.
pub fn topology(ir: &CadIr, body: &StateBody) -> Option<Topology> {
    StateIndex::new(ir).topology(body)
}

/// The most edges of a stored input state the projection samples.
const SAMPLED_EDGES: usize = 2_000;

/// The input topology of `feature` as the history mappers read it: the faces and edges of the
/// state stored just before it, with each edge sampled and the faces beside it named. A face
/// that borders an edge the projection cannot sample (a carrier other than a line or a circle)
/// is left out, so a pick of it is refused rather than read from a partial boundary. `None`
/// when the design layer stores no state before the feature, or the state exceeds the sampling bounds.
#[cfg(test)]
pub(crate) fn input_topology(ir: &CadIr, feature: &str) -> Option<Value> {
    StateIndex::new(ir).input_topology(feature)
}

fn input_evaluation<'a>(
    index: &StateIndex<'a>,
    feature: &str,
    pinned: Option<&Position>,
) -> Option<&'a Evaluation> {
    let place = index.outputs.places.get(feature)?;
    let rank = index.outputs.positions.get(&place.before)?;
    let evaluation = if let Some(position) = pinned {
        if index.outputs.positions.get(position)? > rank {
            return None;
        }
        (*index.pinned_evaluations.get(position)?)?
    } else {
        let (_, evaluation) = index.input_evaluations.range(..=*rank).next_back()?;
        (*evaluation)?
    };
    Some(evaluation)
}

/// Full topology from the same input evaluation used by blend selection projection.
pub(super) fn blend_input(ir: &CadIr, feature: &str) -> Option<Value> {
    let index = StateIndex::new(ir);
    let evaluation = input_evaluation(&index, feature, None)?;
    let records = index.records(evaluation.id.as_str())?;
    serde_json::to_value(records.as_ref()).ok()
}

fn input_topology_in(
    index: &StateIndex<'_>,
    feature: &str,
    pinned: Option<&Position>,
) -> Option<Value> {
    let evaluation = input_evaluation(index, feature, pinned)?;
    let state = index.resolve(evaluation)?;
    let mut topology = state.sampled.get()?.clone()?;
    let fields = topology.as_object_mut()?;
    fields.insert(
        "id".into(),
        json!(if pinned.is_some() {
            format!("{feature}:{}:design-input", evaluation.id.as_str())
        } else {
            format!("{feature}:design-input")
        }),
    );
    fields.insert("input_of".into(), json!(feature));
    Some(topology)
}

fn sample_input(state: &StoredState<'_>) -> Option<Value> {
    // A state past the sampling bound is never sampled. Decide that on the typed
    // records before copying them to JSON: the copy of a
    // whole assembly's geometry for each blend ran a large assembly out of memory.
    if state.records.bodies.is_empty()
        || state.records.bodies.len() > SAMPLED_EDGES
        || state.records.faces.len() > SAMPLED_EDGES
    {
        return None;
    }
    if state.name_count > SAMPLED_EDGES {
        return None;
    }
    let entity_names = &state.names;
    let records = state.records;
    let rows = serde_json::to_value(records).ok()?;
    let by_id = |arena: &str| -> BTreeMap<&str, &Value> {
        rows.get(arena)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|row| Some((row.get("id")?.as_str()?, row)))
            .collect()
    };
    let (bodies, faces, loops, coedges, surfaces) = (
        by_id("bodies"),
        by_id("faces"),
        by_id("loops"),
        by_id("coedges"),
        by_id("surfaces"),
    );
    let regions = by_id("regions");
    let shells = by_id("shells");
    let owner = |face: &str| -> Option<&str> {
        let shell = faces.get(face)?.get("shell")?.as_str()?;
        let region = shells.get(shell)?.get("region")?.as_str()?;
        let body = regions.get(region)?.get("body")?.as_str()?;
        bodies.contains_key(body).then_some(body)
    };
    if faces.len() > SAMPLED_EDGES {
        return None;
    }
    let text = |row: &Value, key: &str| row.get(key).and_then(Value::as_str).map(str::to_owned);
    // The faces each edge borders.
    let mut edge_faces: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (&face, row) in &faces {
        let loop_ids: Vec<&Value> = match row.get("loops") {
            Some(set) if set.get("kind").and_then(Value::as_str) == Some("classified") => {
                let mut ids = vec![set.get("outer")?];
                ids.extend(set.get("inner")?.as_array()?);
                ids
            }
            Some(set) => set.get("loops")?.as_array()?.iter().collect(),
            None => return None,
        };
        for id in loop_ids {
            let ring = loops.get(id.as_str()?)?;
            for coedge in ring.pointer("/boundary/coedges")?.as_array()? {
                let edge = text(coedges.get(coedge.as_str()?)?, "edge")?;
                edge_faces.entry(edge).or_default().push(face);
            }
        }
    }
    // Wire edges are input geometry too, even when no face borders them.
    let stored_edges = by_id("edges");
    if stored_edges.len() > SAMPLED_EDGES {
        return None;
    }
    for edge in stored_edges.keys() {
        edge_faces.entry((*edge).to_owned()).or_default();
    }
    if edge_faces.len() > SAMPLED_EDGES {
        return None;
    }
    let mut sampled = Vec::new();
    let mut unsampled: BTreeSet<&str> = BTreeSet::new();
    let mut geometry_ir = CadIr::empty();
    geometry_ir.geometry = records.clone();
    for (edge, beside) in &edge_faces {
        // Shared carriers can border faces from different bodies. Sampling is
        // unambiguous only when those bodies have the same placement. A wire edge
        // borders no face, so every body of the state is a candidate for it.
        let owning: Vec<&str> = if beside.is_empty() {
            bodies.keys().copied().collect()
        } else {
            beside.iter().filter_map(|face| owner(face)).collect()
        };
        let first_body = bodies.keys().next().copied()?;
        let edge_body = owning.first().copied().unwrap_or(first_body);
        let placement = |body: &str| {
            geometry_ir
                .geometry
                .bodies
                .iter()
                .find(|row| row.id.as_str() == body)
                .map(|row| {
                    row.transform
                        .unwrap_or_else(cadmpeg_ir::transform::Transform::identity)
                })
        };
        let same_placement = owning
            .iter()
            .all(|body| placement(body) == placement(edge_body));
        match same_placement
            .then(|| crate::input_edges::sample(&geometry_ir, edge, edge_body))
            .flatten()
        {
            Some(mut sample) => {
                if let Some(fields) = sample.as_object_mut() {
                    fields.insert("faces".to_owned(), json!(beside));
                    // Which vertex each sampled end is, for selections that name a vertex.
                    if let Some(ends) = stored_edges.get(edge.as_str()).and_then(|e| e.get("ends"))
                    {
                        fields.insert("ends_vertices".to_owned(), ends.clone());
                    }
                }
                sampled.push(sample);
            }
            None => unsampled.extend(beside.iter().copied()),
        }
    }
    let mut kept = Vec::new();
    let mut face_geometry = Vec::new();
    let mut owners = Vec::new();
    for (&face, row) in &faces {
        if let Some(body) = owner(face) {
            owners.push(json!({"face": face, "body": body}));
        }
        if unsampled.contains(face) {
            continue;
        }
        let Some(surface) = text(row, "surface")
            .and_then(|id| surfaces.get(id.as_str()).copied())
            .and_then(|surface| surface.pointer("/geometry/value"))
        else {
            continue;
        };
        let reversed = match row.get("sense").and_then(Value::as_str) {
            Some("forward") => false,
            Some("reversed") => true,
            _ => continue,
        };
        kept.push(face);
        face_geometry.push(json!({"face": face, "surface": surface, "reversed": reversed}));
    }
    let edges: Vec<&str> = edge_faces.keys().map(String::as_str).collect();
    Some(json!({
        "bodies": bodies.keys().collect::<Vec<_>>(),
        "faces": kept, "edges": edges, "edge_geometry": sampled, "entity_names": entity_names,
        "face_geometry": face_geometry, "face_owners": owners,
        "body_writers": [], "vertices": [],
    }))
}

#[cfg(test)]
mod tests;
