//! The last explicitly owned shape of a component whose bodies are gone at the end.

use super::*;

/// The last shape of every component, read from the stored states in one pass: a design can
/// have hundreds of components without a body, and each stored state is large.
pub(crate) struct LastBodies<'a> {
    states: StateIndex<'a>,
    /// The one evaluation that holds a component's last body. Empty when a state is unread or
    /// states no owner for one of its bodies: then no component's last shape is certain.
    last: BTreeMap<String, &'a Evaluation>,
}

impl<'a> LastBodies<'a> {
    pub(crate) fn new(states: StateIndex<'a>) -> Self {
        let last = states.last_component_states().unwrap_or_default();
        Self { states, last }
    }

    /// The one last stored body owned by `definition`, with the geometry it reaches.
    pub(crate) fn of(&self, definition: &str) -> Option<Topology> {
        self.states
            .component_body(self.last.get(definition)?, definition)
    }
}

impl<'a> StateIndex<'a> {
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
                    let given_away = seen.get(body)?.iter().any(|((owner, at), last_seen)| {
                        *owner != definition && (*at != timeline || *last_seen > rank)
                    });
                    (candidates.next().is_none() && !given_away).then_some((definition, evaluation))
                })
                .collect(),
        )
    }

    /// The body `definition` owns in the state of `evaluation`, unless the finished design still
    /// has it.
    fn component_body(&self, evaluation: &Evaluation, definition: &str) -> Option<Topology> {
        let state = self.resolved_state(evaluation)?;
        let body = state.records().bodies.iter().find(|body| {
            state
                .owners()
                .get(&body.id)
                .is_some_and(|owner| owner.as_str() == definition)
        })?;
        if self.ir.geometry.bodies.iter().any(|end| end.id == body.id)
            || faces(state.records(), body.id.as_str()).is_empty()
        {
            return None;
        }
        let by_body = body_records(state.records())?;
        let keep = by_body.get(body.id.as_str())?;
        let mut records = state.records().clone();
        crate::ir_retain::retain_geometry(&mut records, &|id| keep.contains_key(id));
        // A topology reference must not bring another owned body into the reference part.
        (records.bodies.len() == 1).then_some(records)
    }
}
