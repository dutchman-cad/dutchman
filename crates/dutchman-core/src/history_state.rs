//! Stored feature results resolved from CADIR design evaluations.

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::CadIr;

/// One body of a composed scope state, with its original identity.
#[derive(Clone, Debug)]
pub struct StoredBody {
    /// The feature that made the state.
    pub produced_by: Option<FeatureId>,
    /// The feature whose input this state is.
    pub consumed_by: Option<FeatureId>,
    /// The body's identity, also used by later feature selections.
    pub state_of: Option<BodyId>,
    /// The selected body's record.
    pub body: Body,
    /// The selected body's closed topology, retaining evaluation identities.
    pub topology: Topology,
}

/// Resolve every stored result at a feature position. Multiple evaluations remain
/// distinct so callers can refuse an ambiguous configuration instead of guessing.
pub fn produced(ir: &CadIr, feature: &str) -> Result<Vec<StoredBody>, String> {
    let mut outputs = ir
        .model
        .features
        .iter()
        .find(|row| row.id.as_str() == feature)
        .map(|row| row.evaluation.outputs().clone())
        .unwrap_or_default();
    if outputs.is_empty() {
        if let Some(feature) = ir
            .design
            .features
            .iter()
            .find(|row| row.id.as_str() == feature)
        {
            if let cadmpeg_ir::design::feature::FeatureOperation::Stored {
                bodies: Some(bodies),
                ..
            } = &feature.definition.operation
            {
                outputs.clone_from(bodies);
            }
        }
    }
    let outputs: std::collections::BTreeSet<_> = outputs.into_iter().collect();
    let limits = ResourceLimits::desktop();
    let mut found = Vec::new();
    for evaluation in &ir.design.evaluations {
        let Evaluated::State(Position::After(Member::Feature(id))) = &evaluation.of else {
            continue;
        };
        if id.as_str() != feature || evaluation.content.is_none() {
            continue;
        }
        let state = ir
            .resolved_evaluation_state(&evaluation.id, &limits)
            .map_err(|err| format!("stored state {}: {err}", evaluation.id))?;
        let index = BodyIndex::new(state.records())?;
        for body in &state.records().bodies {
            if !outputs.contains(&body.id)
                && !(outputs.is_empty() && state.records().bodies.len() == 1)
            {
                continue;
            }
            found.push(StoredBody {
                produced_by: Some(id.clone()),
                consumed_by: None,
                state_of: Some(body.id.clone()),
                body: body.clone(),
                topology: index.body(&body.id),
            });
        }
    }
    if let Ok(id) = FeatureId::mint(feature) {
        found.extend(declared_current(
            ir,
            &Position::After(Member::Feature(id)),
            &|id| outputs.contains(id),
            outputs.is_empty(),
        )?);
    }
    Ok(found)
}

/// Resolve inputs only from the position immediately before the consuming feature.
/// A missing position is left unavailable; final geometry is never substituted.
pub fn consumed(ir: &CadIr, feature: &str) -> Result<Vec<StoredBody>, String> {
    use cadmpeg_ir::design::container::Container;
    let Some(row) = ir
        .model
        .features
        .iter()
        .find(|row| row.id.as_str() == feature)
    else {
        return Ok(Vec::new());
    };
    let mut before = None;
    for container in &ir.design.containers {
        let Container::Ordered { id, members, .. } = container else {
            continue;
        };
        let mut position = Position::Start(id.clone());
        for member in members {
            if matches!(member, Member::Feature(id) if id.as_str() == feature) {
                before = Some(position.clone());
            }
            let stateless = match member {
                Member::Feature(id) => ir.is_stateless(id, None).unwrap_or(false),
                Member::Container(_) => false,
            };
            if !stateless {
                position = Position::After(member.clone());
            }
        }
    }
    let Some(before) = before else {
        return Ok(Vec::new());
    };
    let definition =
        serde_json::to_value(row.evaluation.definition()).map_err(|err| err.to_string())?;
    let mut inputs = std::collections::BTreeSet::new();
    fn body_ids(value: &serde_json::Value, found: &mut std::collections::BTreeSet<String>) {
        match value {
            serde_json::Value::Object(fields) => {
                if fields.get("kind").and_then(serde_json::Value::as_str) == Some("bodies") {
                    if let Some(ids) = fields.get("value").and_then(serde_json::Value::as_array) {
                        found.extend(
                            ids.iter()
                                .filter_map(serde_json::Value::as_str)
                                .map(str::to_owned),
                        );
                    }
                }
                for (key, value) in fields {
                    if key == "body" {
                        if let Some(id) = value.as_str() {
                            found.insert(id.to_owned());
                        }
                    }
                    if key == "bodies" {
                        if let Some(ids) = value.as_array() {
                            found.extend(
                                ids.iter()
                                    .filter_map(serde_json::Value::as_str)
                                    .map(str::to_owned),
                            );
                        }
                    }
                    body_ids(value, found);
                }
            }
            serde_json::Value::Array(values) => {
                for value in values {
                    body_ids(value, found);
                }
            }
            _ => {}
        }
    }
    body_ids(&definition, &mut inputs);
    let limits = ResourceLimits::desktop();
    let mut found = Vec::new();
    for evaluation in &ir.design.evaluations {
        if evaluation.of != Evaluated::State(before.clone()) || evaluation.content.is_none() {
            continue;
        }
        let state = ir
            .resolved_evaluation_state(&evaluation.id, &limits)
            .map_err(|err| format!("stored input state {}: {err}", evaluation.id))?;
        let index = BodyIndex::new(state.records())?;
        for body in &state.records().bodies {
            if !inputs.contains(body.id.as_str())
                && !(inputs.is_empty() && state.records().bodies.len() == 1)
            {
                continue;
            }
            let producer = match &before {
                Position::After(Member::Feature(id)) => Some(id.clone()),
                _ => None,
            };
            found.push(StoredBody {
                produced_by: producer,
                consumed_by: Some(row.id.clone()),
                state_of: Some(body.id.clone()),
                body: body.clone(),
                topology: index.body(&body.id),
            });
        }
    }
    let mut current = declared_current(
        ir,
        &before,
        &|id| inputs.contains(id.as_str()),
        inputs.is_empty(),
    )?;
    for state in &mut current {
        state.consumed_by = Some(row.id.clone());
    }
    found.extend(current);
    Ok(found)
}

/// A current cache is evidence only where its declared position matches. Never
/// substitute final geometry merely because the document has one body left.
fn declared_current(
    ir: &CadIr,
    at: &Position,
    selected: &dyn Fn(&BodyId) -> bool,
    allow_unique: bool,
) -> Result<Vec<StoredBody>, String> {
    let states: Vec<_> = ir
        .design
        .scopes
        .iter()
        .flat_map(|scope| &scope.current)
        .filter(|state| &state.at == at && !state.bodies.is_empty())
        .collect();
    if states.is_empty() {
        return Ok(Vec::new());
    }
    let index = BodyIndex::new(&ir.geometry)?;
    let mut found = Vec::new();
    for state in states {
        for id in &state.bodies {
            if !selected(id) && !(allow_unique && state.bodies.len() == 1) {
                continue;
            }
            let body = index.body_record(id).ok_or_else(|| format!("history-state/current-body-unavailable: declared state at {at:?} names unavailable body {id}"))?;
            found.push(StoredBody {
                produced_by: match at {
                    Position::After(Member::Feature(id)) => Some(id.clone()),
                    _ => None,
                },
                consumed_by: None,
                state_of: Some(id.clone()),
                body: body.clone(),
                topology: index.body(id),
            });
        }
    }
    Ok(found)
}

/// Index one composed state's geometry once, then copy only the records a body
/// reaches. In particular, never duplicate a whole assembly state per body.
pub(crate) struct BodyIndex<'a> {
    records: &'a Topology,
    references: std::collections::BTreeMap<&'a str, Vec<String>>,
    locations: std::collections::BTreeMap<&'a str, (&'static str, usize)>,
}

impl<'a> BodyIndex<'a> {
    pub(crate) fn new(records: &'a Topology) -> Result<Self, String> {
        use cadmpeg_ir::schema::EntitySchema;
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy {
            limits: ResourceLimits::desktop(),
        };
        let ctx = cadmpeg_core::decode::DecodeContext::for_loaded_input(&arena, &policy, 0)
            .map_err(|err| err.to_string())?;
        let mut references = std::collections::BTreeMap::new();
        let mut locations = std::collections::BTreeMap::new();
        let mut count = 0_usize;
        macro_rules! index {
            ($($field:ident),+ $(,)?) => { $(
                count = count.checked_add(records.$field.len()).ok_or("stored history state size exceeds the supported count")?;
                if count > 1_000_000 { return Err("history-state/record-limit: stored states with over 1,000,000 geometry records are not supported yet".to_owned()); }
                for (position, row) in records.$field.iter().enumerate() {
                    locations.insert(row.identity(), (stringify!($field), position));
                    let mut edges = Vec::new();
                    row.visit_references(&ctx, &mut |target| { edges.push(target.to_owned()); Ok(()) }).map_err(|err| err.to_string())?;
                    references.insert(row.identity(), edges);
                }
            )+ };
        }
        index!(
            bodies,
            regions,
            shells,
            faces,
            loops,
            coedges,
            edges,
            vertices,
            points,
            surfaces,
            curves,
            subds,
            pcurves,
            procedural_surfaces,
            procedural_curves
        );
        // Ownership arenas point toward their owners, so closure needs those
        // three reverse links as well as the forward topology references.
        for region in &records.regions {
            references
                .entry(region.body.as_str())
                .or_default()
                .push(region.id.as_str().to_owned());
        }
        for shell in &records.shells {
            references
                .entry(shell.region.as_str())
                .or_default()
                .push(shell.id.as_str().to_owned());
        }
        for face in &records.faces {
            references
                .entry(face.shell.as_str())
                .or_default()
                .push(face.id.as_str().to_owned());
        }
        ctx.finish_session().map_err(|err| err.to_string())?;
        Ok(Self {
            records,
            references,
            locations,
        })
    }

    fn body_record(&self, body: &BodyId) -> Option<&'a Body> {
        let (arena, position) = self.locations.get(body.as_str())?;
        if *arena != "bodies" {
            return None;
        }
        self.records.bodies.get(*position)
    }

    pub(crate) fn body(&self, body: &BodyId) -> Topology {
        let mut kept = std::collections::BTreeSet::new();
        let mut pending = vec![body.as_str().to_owned()];
        while let Some(id) = pending.pop() {
            if !kept.insert(id.clone()) {
                continue;
            }
            if let Some(edges) = self.references.get(id.as_str()) {
                pending.extend(
                    edges
                        .iter()
                        .filter(|target| self.references.contains_key(target.as_str()))
                        .cloned(),
                );
            }
        }
        // Copy by identity rather than scanning every scope arena for every
        // body. The identity-sorted set also preserves each arena's wire order.
        let mut topology = Topology::default();
        macro_rules! copy_record {
            ($arena:expr, $position:expr, $($field:ident),+ $(,)?) => {
                match $arena {
                    $(stringify!($field) => {
                        if let Some(row) = self.records.$field.get($position) { topology.$field.push(row.clone()); }
                    },)+
                    _ => {}
                }
            };
        }
        for id in kept {
            if let Some((arena, position)) = self.locations.get(id.as_str()) {
                copy_record!(
                    *arena,
                    *position,
                    bodies,
                    regions,
                    shells,
                    faces,
                    loops,
                    coedges,
                    edges,
                    vertices,
                    points,
                    surfaces,
                    curves,
                    subds,
                    pcurves,
                    procedural_surfaces,
                    procedural_curves
                );
            }
        }
        topology
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::evaluation::{StateBase, StateDelta};

    #[test]
    fn compose_a_delta_over_an_earlier_evaluation_without_using_final_geometry() {
        let mut ir = crate::test_history::cube();
        let mut later = ir.design.evaluations[0].clone();
        later.id =
            cadmpeg_ir::design::ids::EvaluationId::mint("test:design:evaluation#later").unwrap();
        let mut point = ir.geometry.points[0].clone();
        let mut wire = serde_json::to_value(&point).unwrap();
        wire["position"] = serde_json::json!({"x":25.0,"y":25.0,"z":25.0});
        point = serde_json::from_value(wire).unwrap();
        let content = later.content.as_mut().unwrap();
        content.base = StateBase::Evaluation(ir.design.evaluations[0].id.clone());
        content.delta = StateDelta::default();
        content.delta.records.points.push(point.clone());
        ir.design.evaluations.push(later);
        let states = produced(&ir, "test:model:feature#base").unwrap();
        assert_eq!(states.len(), 2);
        assert_eq!(states[0].topology.points[0], ir.geometry.points[0]);
        assert!(states[1].topology.points.contains(&point));
        assert_eq!(states[0].body.id, states[1].body.id);
    }

    #[test]
    fn a_current_input_requires_its_declared_position_not_just_a_matching_body() {
        use cadmpeg_ir::design::container::{Container, Rollback};
        let mut ir = crate::test_history::cube();
        let next = FeatureId::mint("test:model:feature#next").unwrap();
        let mut legacy = ir.model.features[0].clone();
        legacy.id = next.clone();
        legacy.ordinal = 1;
        ir.model.features.push(legacy);
        let mut feature = ir.design.features[0].clone();
        feature.id = next.clone();
        ir.design.features.push(feature);
        let before = match &ir.design.evaluations[0].of {
            Evaluated::State(at) => Some(at.clone()),
            _ => None,
        }
        .unwrap();
        ir.design.evaluations.clear();
        let (members, rollback) = match &mut ir.design.containers[0] {
            Container::Ordered {
                members, rollback, ..
            } => Some((members, rollback)),
            _ => None,
        }
        .unwrap();
        members.push(Member::Feature(next.clone()));
        *rollback = Some(Rollback::Before(Member::Feature(next.clone())));
        ir.design.scopes[0].current[0].at = before;
        let states = consumed(&ir, next.as_str()).unwrap();
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].body.id, ir.geometry.bodies[0].id);
        assert_eq!(states[0].consumed_by.as_ref(), Some(&next));
        let rollback = match &mut ir.design.containers[0] {
            Container::Ordered { rollback, .. } => Some(rollback),
            _ => None,
        }
        .unwrap();
        *rollback = Some(Rollback::End);
        ir.design.scopes[0].current[0].at = Position::After(Member::Feature(next.clone()));
        assert!(consumed(&ir, next.as_str()).unwrap().is_empty());
    }

    #[test]
    fn missing_content_never_substitutes_final_geometry() {
        let mut ir = crate::test_history::cube();
        ir.design.evaluations[0].content = None;
        assert!(produced(&ir, "test:model:feature#base").unwrap().is_empty());
    }
}
