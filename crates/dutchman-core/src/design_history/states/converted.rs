//! What the stored states show of a step that makes solids of a mesh, or that works on a mesh
//! only. The mesh itself is in no state: only the solids on both sides of the step are.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::topology::{BodyKind, Sense};

use super::{
    body_records, faces, record_count, timeline_start, Place, StateBody, StateIndex, Touched,
};

const MISSING: &str = "its input or output state is missing";
const ASSUMED: &str = "the reader only assumed a stored state beside it";

/// What a step did to the solids, as the states on both sides of it show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::design_history) struct MeshChange {
    /// It made, changed or removed a body.
    pub changes: bool,
    /// The model holds a body before it.
    pub beside: bool,
    /// The file stores no state for it: the reader carried on the one before it.
    pub carried: bool,
}

impl<'a> StateIndex<'a> {
    /// What `feature` did to the solids.
    pub(in crate::design_history) fn mesh_change(
        &self,
        feature: &str,
    ) -> Result<MeshChange, String> {
        let touched = self.touched_around(feature)?;
        Ok(MeshChange {
            changes: !(touched.made.is_empty()
                && touched.changed.is_empty()
                && touched.gone.is_empty()),
            beside: !touched.held.is_empty(),
            carried: self.doubts.step_carried(feature),
        })
    }

    /// The solids `feature` made, when the states show that it did nothing else to any body and
    /// that each is stored whole. Each has to belong to `component`, unless that is `None`: the
    /// states of one part of a design name no owners.
    pub(in crate::design_history) fn converted_solids(
        &self,
        feature: &str,
        component: Option<&str>,
    ) -> Result<Vec<String>, String> {
        if self.doubts.step_carried(feature) {
            return Err("the file stores no state for it".into());
        }
        let touched = self.touched_around(feature)?;
        if !touched.changed.is_empty() || !touched.gone.is_empty() {
            return Err("the stored states show it changing or removing another body".into());
        }
        if touched.made.is_empty() {
            return Err("the stored states show no new body after it".into());
        }
        let place = self.outputs.places.get(feature).ok_or(MISSING)?;
        let after = self.step_state(place, true)?;
        for body in &touched.made {
            whole_solid(after.records(), body)?;
        }
        if let Some(component) = component {
            // An assumed owner matters only where there is another component.
            let several = self.ir.model.product_definitions.len() > 1;
            let ours = |body: &String| {
                !(several && self.doubts.owner_assumed(body))
                    && after
                        .owners()
                        .iter()
                        .any(|(id, owner)| id.as_str() == body && owner.as_str() == component)
            };
            if !touched.made.iter().all(ours) {
                return Err(
                    "the stored states don't show for certain that its solid belongs to the component of this step"
                        .into(),
                );
            }
        }
        Ok(touched.made)
    }

    /// The bodies `ids` as they stood right after `feature`. `None` when the state stored there
    /// doesn't hold every one of them with faces, or none is stored there.
    pub fn standing_after(&self, feature: &str, ids: &[&str]) -> Option<Vec<StateBody>> {
        let place = self.outputs.places.get(feature)?;
        let (evaluation, state) = self.state_after(place).ok()?;
        ids.iter()
            .map(|id| {
                let mut rows = state.state.records().bodies.iter();
                let body = rows.find(|body| body.id.as_str() == *id)?;
                (!state.faces(id).is_empty()).then(|| self.state_body(evaluation, body))
            })
            .collect()
    }

    /// [`Self::touched_bodies`] of a step whose states are the file's own and small enough to
    /// compare. A model that no earlier step can have put a body in counts as empty, though no
    /// state says so.
    fn touched_around(&self, feature: &str) -> Result<Touched, String> {
        let place = self.outputs.places.get(feature).ok_or(MISSING)?;
        let previous = match &place.before {
            Position::After(Member::Feature(id)) => Some(id.as_str()),
            _ => None,
        };
        let anchor = place.input_after.as_ref().map(|id| id.as_str());
        if std::iter::once(feature)
            .chain(previous)
            .chain(anchor)
            .any(|id| self.doubts.step_assumed(id))
        {
            return Err(ASSUMED.into());
        }
        let after = self.step_state(place, true)?;
        let before = if self.starts_empty(place) {
            None
        } else {
            Some(self.step_state(place, false)?)
        };
        for state in before.iter().chain([&after]) {
            let records = state.records();
            // More than is kept at hand for comparing.
            if record_count(records) > self.record_room {
                return Err(format!(
                    "a state stored beside it holds {} faces, which is too large to compare; make the mesh coarser in the source design before it is converted",
                    records.faces.len()
                ));
            }
        }
        if self.rests_on_assumed(feature) {
            return Err("a body in the stored states around it is only assumed there".into());
        }
        if before.is_some() {
            return self.touched_bodies(feature);
        }
        if self.evaluations.any_stale(place.scope) {
            return Err("a stored state of its component is not current".into());
        }
        Ok(Touched {
            held: Vec::new(),
            changed: Vec::new(),
            gone: Vec::new(),
            made: after
                .records()
                .bodies
                .iter()
                .map(|body| body.id.as_str().to_owned())
                .collect(),
        })
    }

    #[cfg(test)]
    pub(in crate::design_history) fn keep_records(&mut self, room: usize) {
        self.record_room = room;
    }

    /// Whether `place` is before any step that can make a body, in a scope that stores states,
    /// but none up to there, and lists no body that no step makes.
    fn starts_empty(&self, place: &Place<'a>) -> bool {
        let Some(rank) = self.outputs.positions.get(&place.before) else {
            return false;
        };
        let scope = place.scope.definition.as_str();
        place.scope.unproduced.is_empty()
            && self.opens_history(place)
            && self
                .scope_evaluations
                .get(scope)
                .is_some_and(|states| states.range(..=*rank).next().is_none())
            && timeline_start(place).is_some_and(|start| {
                self.evaluations
                    .states_at(place.scope, &start)
                    .next()
                    .is_none()
            })
            && self
                .evaluations
                .states_at(place.scope, &place.before)
                .next()
                .is_none()
    }
}

/// Whether `records` hold all of the closed solid `body`; what is wrong with it, else.
fn whole_solid(records: &Topology, body: &str) -> Result<(), String> {
    let row = records
        .bodies
        .iter()
        .find(|row| row.id.as_str() == body)
        .ok_or(MISSING)?;
    if row.kind != BodyKind::Solid {
        return Err(
            "the stored state holds a surface after it, not a closed solid, which is not supported yet"
                .into(),
        );
    }
    let regions: BTreeSet<&str> = records
        .regions
        .iter()
        .filter(|region| region.body.as_str() == body)
        .map(|region| region.id.as_str())
        .collect();
    let shells: Vec<_> = records
        .shells
        .iter()
        .filter(|shell| regions.contains(shell.region.as_str()))
        .collect();
    let own = faces(records, body);
    let stated = row.unstated.is_none()
        && !own.is_empty()
        && shells.iter().all(|shell| shell.unstated.is_none())
        && records
            .regions
            .iter()
            .filter(|region| region.body.as_str() == body)
            .all(|region| region.unstated.is_none());
    let read: BTreeSet<&str> = records
        .surfaces
        .iter()
        .filter(|surface| {
            !matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            )
        })
        .map(|surface| surface.id.as_str())
        .collect();
    let bounded = records
        .faces
        .iter()
        .filter(|face| own.contains(face.id.as_str()))
        .all(|face| !face.loops.is_partial() && read.contains(face.surface.as_str()));
    let loops: BTreeSet<&str> = records
        .loops
        .iter()
        .filter(|ring| own.contains(ring.face.as_str()))
        .map(|ring| ring.id.as_str())
        .collect();
    // A closed boundary runs along each edge as often one way as the other.
    let mut runs: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for coedge in &records.coedges {
        if loops.contains(coedge.owner_loop.as_str()) {
            let (along, against) = runs.entry(coedge.edge.as_str()).or_default();
            let count = if coedge.sense == Sense::Forward {
                along
            } else {
                against
            };
            *count = count.saturating_add(1);
        }
    }
    let open = runs
        .values()
        .filter(|(along, against)| along != against)
        .count();
    if !stated || !bounded || runs.is_empty() || open > 0 {
        return Err("the solid stored after it is not complete".into());
    }
    Ok(())
}
