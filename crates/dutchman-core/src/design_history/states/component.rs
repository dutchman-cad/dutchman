//! The last explicitly owned shape of a component whose bodies are gone at the end.

use super::*;

/// The last shape of every component, read from the stored states in one pass: a design can
/// have hundreds of components without a body, and each stored state is large.
pub(crate) struct LastBodies<'a> {
    model: &'a crate::Model,
    /// The components some stored state can give a body the finished design does not have.
    owners: BTreeSet<&'a str>,
    /// Read for the first component in `owners`. Empty when a state is unread or states no owner
    /// for one of its bodies: then no component's last shape is certain.
    shapes: OnceCell<BTreeMap<String, Topology>>,
}

impl<'a> LastBodies<'a> {
    pub(crate) fn new(model: &'a crate::Model) -> Self {
        Self {
            model,
            owners: owners_of_consumed(&model.ir),
            shapes: OnceCell::new(),
        }
    }

    /// The one last stored body owned by `definition`, with the geometry it reaches.
    pub(crate) fn of(&self, definition: &str) -> Option<Topology> {
        // Composing every state of a large design takes long, so the entries are asked first.
        if !self.owners.contains(definition) {
            return None;
        }
        self.shapes
            .get_or_init(|| {
                // The index and the states it keeps are freed as soon as the shapes are read.
                let mut states = StateIndex::new(&self.model.ir);
                states.doubt(self.model.ir.doubts().as_ref().clone());
                states.last_component_shapes()
            })
            .get(definition)
            .cloned()
    }

    #[cfg(test)]
    pub(crate) fn has_read_states(&self) -> bool {
        self.shapes.get().is_some()
    }
}

/// Every definition that can own a body in a stored state which the finished design does not
/// have, read from the changes the states are stored as. It can name too many, never too few: the
/// owner of a body is the one a change states, else the definition that lists the body, else the
/// scope of the state.
fn owners_of_consumed(ir: &CadIr) -> BTreeSet<&str> {
    let finished: BTreeSet<&str> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect();
    let mut owners = BTreeSet::new();
    let mut unstated = false;
    for content in ir
        .design
        .evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref())
    {
        let delta = &content.delta;
        for (body, owner) in &delta.owners {
            if !finished.contains(body.as_str()) {
                match owner {
                    Some(owner) => {
                        owners.insert(owner.as_str());
                    }
                    None => unstated = true,
                }
            }
        }
        unstated |= delta.records.bodies.iter().any(|body| {
            !finished.contains(body.id.as_str()) && !delta.owners.contains_key(&body.id)
        });
    }
    for definition in &ir.model.product_definitions {
        if definition
            .bodies
            .iter()
            .any(|body| !finished.contains(body.as_str()))
        {
            owners.insert(definition.id.as_str());
        }
    }
    if unstated {
        owners.extend(
            ir.design
                .evaluations
                .iter()
                .map(|evaluation| evaluation.scope.as_str()),
        );
    }
    owners
}

impl<'a> StateIndex<'a> {
    /// The last own shape of each component that has exactly one and lost it.
    fn last_component_shapes(&self) -> BTreeMap<String, Topology> {
        let mut last: Vec<_> = self
            .last_component_states()
            .unwrap_or_default()
            .into_iter()
            .collect();
        last.sort_by_key(|(_, evaluation)| self.result_visit(evaluation));
        last.into_iter()
            .filter_map(|(definition, evaluation)| {
                let shape = self.component_body(evaluation, &definition)?;
                Some((definition, shape))
            })
            .collect()
    }

    /// The evaluation with the last own body of each component that has exactly one. Timelines
    /// are independent: two possible last states give a component no last shape. Neither has a
    /// component whose body a later state gives to another one: a body no state entry and no
    /// component names belongs to the whole file, so an entry that is missing reads as a move.
    fn last_component_states(&self) -> Option<BTreeMap<String, &'a Evaluation>> {
        if self.doubts.owners_unsure {
            return None;
        }
        let ir = self.ir;
        let inactive = crate::design_history::inactive(&ir.design);
        let mut last = BTreeMap::<String, BTreeMap<_, (_, &'a Evaluation, Vec<String>)>>::new();
        // Where each body was last seen with each of its owners.
        let mut seen = BTreeMap::<String, BTreeMap<(String, _), _>>::new();
        let mut read = Vec::new();
        for evaluation in &ir.design.evaluations {
            let Evaluated::State(Position::After(Member::Feature(feature))) = &evaluation.of else {
                continue;
            };
            if inactive.contains(feature.as_str()) {
                continue;
            }
            let place = self.outputs.places.get(feature.as_str())?;
            if evaluation.scope != place.scope.definition
                || evaluation.configuration != place.scope.active_configuration
            {
                continue;
            }
            // Known without composing a state, so asked of all of them first.
            if !self.current(evaluation) {
                return None;
            }
            read.push((evaluation, place));
        }
        // Each state right after the one it is stored as a change of, so none is composed twice.
        read.sort_by_key(|(evaluation, _)| self.result_visit(evaluation));
        for (evaluation, place) in read {
            // Do not skip a missing or ambiguous state and silently use an older shape.
            let (unique, state) = self.state_after(place).ok()?;
            if unique.id != evaluation.id
                || !self.complete(evaluation)
                || self.note_assumed(evaluation, state.state.records())
            {
                return None;
            }
            let owners = state.state.owners();
            let rank = *self.outputs.positions.get(&place.after)?;
            let timeline = (evaluation.scope.as_str(), place.timeline);
            let mut own = BTreeMap::<&str, Vec<String>>::new();
            for body in &state.state.records().bodies {
                let owner = owners.get(&body.id)?.as_str();
                let id = body.id.as_str().to_owned();
                let at = seen
                    .entry(id.clone())
                    .or_default()
                    .entry((owner.to_owned(), timeline))
                    .or_insert(rank);
                *at = rank.max(*at);
                own.entry(owner).or_default().push(id);
            }
            for (definition, bodies) in own {
                let timelines = last.entry(definition.to_owned()).or_default();
                if timelines.get(&timeline).is_none_or(|held| rank > held.0) {
                    timelines.insert(timeline, (rank, evaluation, bodies));
                }
            }
        }
        Some(
            last.into_iter()
                .filter_map(|(definition, timelines)| {
                    let mut candidates = timelines.into_iter();
                    let (timeline, (rank, evaluation, bodies)) = candidates.next()?;
                    let [body] = bodies.as_slice() else {
                        return None;
                    };
                    if ir.geometry.bodies.iter().any(|end| end.id.as_str() == body) {
                        return None;
                    }
                    let given_away = seen.get(body)?.iter().any(|((owner, at), last_seen)| {
                        *owner != definition && (*at != timeline || *last_seen > rank)
                    });
                    (candidates.next().is_none() && !given_away).then_some((definition, evaluation))
                })
                .collect(),
        )
    }

    /// The body `definition` owns in the state of `evaluation`, when it has faces.
    fn component_body(&self, evaluation: &Evaluation, definition: &str) -> Option<Topology> {
        let state = self.resolved_state(evaluation)?;
        let body = state.records().bodies.iter().find(|body| {
            state
                .owners()
                .get(&body.id)
                .is_some_and(|owner| owner.as_str() == definition)
        })?;
        if faces(state.records(), body.id.as_str()).is_empty() {
            return None;
        }
        // Only the rows of this body are copied: the state around it can be hundreds of times larger.
        let keep = body_rows::Rows::new(state.records()).reached(body.id.as_str())?;
        let records = crate::ir_retain::geometry(state.records(), &|id| keep.contains(id));
        // A topology reference must not bring another owned body into the reference part.
        (records.bodies.len() == 1).then_some(records)
    }
}
