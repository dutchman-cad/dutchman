//! Whether the stored states prove that a step changed no body at all.
//!
//! A cut can miss every body after an earlier step was edited, and Fusion keeps a step that fails.
//! It can still store the state after such a step, and add the edges it saves for a sketch. Those are
//! left out of the comparison; everything else has to be equal, and both states have to be ones
//! the file stores.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::edit::state_view::ResolvedState;
use cadmpeg_ir::design::names::NameEntry;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::topology::Face;

use super::hole_change::saved_wires;
use super::{body_records, same_shape, too_large, BodyRecords, StateIndex};

impl StateIndex<'_> {
    /// The records of the saved edges that `feature` added, when the stored states prove that it
    /// changed nothing else: the same bodies with the same records and names, each of the same
    /// owner, and the same placements. `None` is no proof: a state that is missing, stale,
    /// ambiguous or only inferred, one that leaves bodies out, or a difference.
    pub(in crate::design_history) fn idle(&self, feature: &str) -> Option<BTreeSet<String>> {
        let place = self.outputs.places.get(feature)?;
        let scope = place.scope;
        let unstated = [&place.before, &place.after].into_iter().any(|at| {
            let mut stored = self.evaluations.states_at(scope, at);
            stored.any(|evaluation| evaluation.content.is_none())
        });
        if unstated
            || self.evaluations.any_stale(scope)
            || !self.usable(feature)
            || self
                .doubts
                .may_hide_change(feature, scope.definition.as_str())
            || self.rests_on_unproven(feature, place)
        {
            return None;
        }
        let (before, _) = self.step_state_from(place, false).ok()?;
        let (after, at) = self.step_state_from(place, true).ok()?;
        // A state stored only after a later step is not this step's own.
        if at.is_some_and(|at| at != place.after) {
            return None;
        }
        // Most steps change a face, which shows without reading every record.
        if too_large(before.records())
            || too_large(after.records())
            || faces(before.records()) != faces(after.records())
            || before.members() != after.members()
            || before.poses() != after.poses()
            || self.rests_on_assumed(feature)
        {
            return None;
        }
        let old = body_records(before.records())?;
        let new = body_records(after.records())?;
        let wires_before = saved_wires(before.records());
        let wires_after = saved_wires(after.records());
        let gone = only_wires_differ(&old, &new, &wires_before)?;
        let added = only_wires_differ(&new, &old, &wires_after)?;
        // A name can give a body to the step that made it, so a new one is no sign of an idle step.
        if names(&before, &gone) != names(&after, &added)
            || owners(&before, &wires_before) != owners(&after, &wires_after)
            || placed(&before, &wires_before) != placed(&after, &wires_after)
        {
            return None;
        }
        Some(added.into_iter().map(str::to_owned).collect())
    }
}

/// The records that only the `wires` among the bodies of `one` hold that are not in `other` the
/// same way. `None` when another body is not.
fn only_wires_differ<'r>(
    one: &'r BodyRecords,
    other: &BodyRecords,
    wires: &BTreeSet<&str>,
) -> Option<BTreeSet<&'r str>> {
    let mut shared = BTreeSet::new();
    let mut differing = BTreeSet::new();
    for (id, shape) in one {
        let records = shape.keys().map(String::as_str);
        if other.get(id).is_some_and(|other| same_shape(shape, other)) {
            shared.extend(records);
        } else if wires.contains(id.as_str()) {
            differing.extend(records);
        } else {
            return None;
        }
    }
    Some(differing.difference(&shared).copied().collect())
}

/// The faces of a state by their ids.
fn faces(records: &Topology) -> BTreeMap<&str, &Face> {
    let faces = records.faces.iter();
    faces.map(|face| (face.id.as_str(), face)).collect()
}

/// The name of each record of `state` that is none of `left_out`.
fn names<'s>(
    state: &'s ResolvedState,
    left_out: &BTreeSet<&str>,
) -> BTreeMap<&'s EntityRef, &'s NameEntry> {
    let names = state.names().iter();
    names
        .filter(|(entity, _)| !left_out.contains(entity.id()))
        .collect()
}

/// The component of each body of `state` that is none of `wires`.
fn owners<'s>(state: &'s ResolvedState, wires: &BTreeSet<&str>) -> BTreeMap<&'s str, &'s str> {
    let owners = state.owners().iter();
    owners
        .map(|(body, owner)| (body.as_str(), owner.as_str()))
        .filter(|(body, _)| !wires.contains(body))
        .collect()
}

/// The bodies of each occurrence of `state` that are none of `wires`, as `(occurrence, body)`.
fn placed<'s>(
    state: &'s ResolvedState,
    wires: &BTreeSet<&str>,
) -> BTreeSet<(&'s OccurrencePath, &'s str)> {
    let instances = state.instance_bodies().iter();
    instances
        .flat_map(|(path, bodies)| bodies.iter().map(move |body| (path, body.as_str())))
        .filter(|(_, body)| !wires.contains(body))
        .collect()
}
