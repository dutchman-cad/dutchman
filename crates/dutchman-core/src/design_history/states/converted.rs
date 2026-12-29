//! What the stored states show of a step that makes solids of a mesh, or that works on a mesh
//! only. The mesh itself is in no state: only the solids on both sides of the step are.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::topology::{BodyKind, Sense};

use super::{faces, record_count, timeline_start, Place, ResolvedState, StateBody, StateIndex};

const MISSING: &str = "its input or output state is missing";
const ASSUMED: &str = "the reader only assumed a stored state beside it";

/// The most records (faces, edges, points and so on, about ten to a triangle) that are read of
/// the solids beside a step on a mesh, and of those a conversion makes. Writing a design with a
/// synthetic solid of 114,000 records took 9 s in a debug build, and the time grows with their
/// number.
const MOST_RECORDS: usize = 200_000;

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

/// The solids a conversion made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::design_history) struct Converted {
    pub bodies: Vec<String>,
    /// The finished design still holds all that the state after the conversion does, unchanged.
    pub as_it_ends: bool,
}

/// The states on both sides of a step, as the file stores them. There is no state before a step
/// that no earlier one can have put a body in front of.
struct Sides {
    before: Option<Rc<ResolvedState>>,
    after: Rc<ResolvedState>,
}

impl Sides {
    /// Whether every body before the step is there after it, unchanged.
    fn keeps_all(&self) -> bool {
        self.before.as_ref().is_none_or(|before| {
            // A step that stores no change shares the state before it.
            Rc::ptr_eq(before, &self.after) || holds(before.records(), self.after.records())
        })
    }

    /// The bodies only the state after the step holds.
    fn made(&self) -> Vec<String> {
        let held: BTreeSet<&str> = self
            .before
            .iter()
            .flat_map(|before| &before.records().bodies)
            .map(|body| body.id.as_str())
            .collect();
        let after = self.after.records().bodies.iter();
        after
            .map(|body| body.id.as_str())
            .filter(|id| !held.contains(id))
            .map(str::to_owned)
            .collect()
    }

    fn records_before(&self) -> usize {
        self.before
            .as_ref()
            .map_or(0, |before| record_count(before.records()))
    }
}

impl<'a> StateIndex<'a> {
    /// What `feature` did to the solids.
    pub(in crate::design_history) fn mesh_change(
        &self,
        feature: &str,
    ) -> Result<MeshChange, String> {
        let sides = self.mesh_sides(feature, MOST_RECORDS)?;
        Ok(MeshChange {
            changes: !(sides.keeps_all() && sides.made().is_empty()),
            beside: sides
                .before
                .as_ref()
                .is_some_and(|before| !before.records().bodies.is_empty()),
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
    ) -> Result<Converted, String> {
        self.converted_within(feature, component, MOST_RECORDS)
    }

    /// [`Self::converted_solids`], reading at most `most` records of either kind of solid.
    pub(in crate::design_history) fn converted_within(
        &self,
        feature: &str,
        component: Option<&str>,
        most: usize,
    ) -> Result<Converted, String> {
        if self.doubts.step_carried(feature) {
            return Err("the file stores no state for it".into());
        }
        let sides = self.mesh_sides(feature, most)?;
        if !sides.keeps_all() {
            return Err("the stored states show it changing or removing another body".into());
        }
        let bodies = sides.made();
        if bodies.is_empty() {
            return Err("the stored states show no new body after it".into());
        }
        let after = &sides.after;
        if record_count(after.records()).saturating_sub(sides.records_before()) > most {
            return Err(format!(
                "the solid it makes is too large to check (the model has {} faces after it); make the mesh coarser in the source design before it is converted",
                after.records().faces.len()
            ));
        }
        for body in &bodies {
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
            if !bodies.iter().all(ours) {
                return Err(
                    "the stored states don't show for certain that its solid belongs to the component of this step"
                        .into(),
                );
            }
        }
        Ok(Converted {
            as_it_ends: holds(after.records(), &self.ir.geometry),
            bodies,
        })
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

    /// The states on both sides of `feature`, when they are the file's own and the one before it
    /// holds at most `most` records. A model that no earlier step can have put a body in counts
    /// as empty, though no state says so.
    fn mesh_sides(&self, feature: &str, most: usize) -> Result<Sides, String> {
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
        if self.evaluations.any_stale(place.scope) {
            return Err("a stored state of its component is not current".into());
        }
        let sides = Sides {
            after: self.step_state(place, true)?,
            before: if self.starts_empty(place) {
                None
            } else {
                Some(self.step_state(place, false)?)
            },
        };
        let assumed = |state: &Rc<ResolvedState>| {
            let mut bodies = state.records().bodies.iter();
            bodies.any(|body| self.doubts.body_assumed(body.id.as_str()))
        };
        if self.doubts.unread() || sides.before.iter().chain([&sides.after]).any(assumed) {
            return Err("a body in the stored states around it is only assumed there".into());
        }
        if sides.records_before() > most {
            return Err(
                "the bodies beside it are too large to compare, which is not supported yet".into(),
            );
        }
        Ok(sides)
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

/// Whether `new` holds every record of `old` as it is, and nothing more below one of its bodies.
/// The records are compared where they are: none is copied.
fn holds(old: &Topology, new: &Topology) -> bool {
    fn same<T: EntitySchema + PartialEq>(old: &[T], new: &[T]) -> bool {
        if old.is_empty() {
            return true;
        }
        let by_id: HashMap<&str, &T> = new.iter().map(|row| (row.identity(), row)).collect();
        old.iter()
            .all(|row| by_id.get(row.identity()) == Some(&row))
    }
    fn ids<T: EntitySchema>(rows: &[T]) -> HashSet<&str> {
        rows.iter().map(EntitySchema::identity).collect()
    }
    let unchanged = same(&old.bodies, &new.bodies)
        && same(&old.regions, &new.regions)
        && same(&old.shells, &new.shells)
        && same(&old.faces, &new.faces)
        && same(&old.loops, &new.loops)
        && same(&old.coedges, &new.coedges)
        && same(&old.edges, &new.edges)
        && same(&old.vertices, &new.vertices)
        && same(&old.points, &new.points)
        && same(&old.surfaces, &new.surfaces)
        && same(&old.curves, &new.curves)
        && same(&old.subds, &new.subds)
        && same(&old.pcurves, &new.pcurves)
        && same(&old.procedural_surfaces, &new.procedural_surfaces)
        && same(&old.procedural_curves, &new.procedural_curves);
    if !unchanged || old.bodies.is_empty() {
        return unchanged;
    }
    // A shell doesn't list its faces, so one more shows only in the face.
    let (bodies, regions) = (ids(&old.bodies), ids(&old.regions));
    let (shells, faces, loops) = (ids(&old.shells), ids(&old.faces), ids(&old.loops));
    let grown =
        new.regions
            .iter()
            .any(|row| bodies.contains(row.body.as_str()) && !regions.contains(row.id.as_str()))
            || new.shells.iter().any(|row| {
                regions.contains(row.region.as_str()) && !shells.contains(row.id.as_str())
            })
            || new
                .faces
                .iter()
                .any(|row| shells.contains(row.shell.as_str()) && !faces.contains(row.id.as_str()))
            || new
                .loops
                .iter()
                .any(|row| faces.contains(row.face.as_str()) && !loops.contains(row.id.as_str()));
    !grown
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
    // An inner shell without faces is a cavity that isn't stored.
    let faced: BTreeSet<&str> = records
        .faces
        .iter()
        .map(|face| face.shell.as_str())
        .collect();
    let stated = row.unstated.is_none()
        && !own.is_empty()
        && shells
            .iter()
            .all(|shell| shell.unstated.is_none() && faced.contains(shell.id.as_str()))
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
