//! Whether the stored states prove that a step changed no body at all.
//!
//! A cut can miss every body after an earlier step was edited, and Fusion keeps a step that fails.
//! It can still store the state after such a step, and add the edges it saves for a sketch. Those are
//! left out of the comparison; everything else has to be equal, and both states have to be ones
//! the file stores.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::edit::state_view::ResolvedState;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::NameEntry;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::topology::Face;

use super::hole_change::{lacks_records, saved_wires};
use super::qualified::Bridge;
use super::{body_records, same_shape, too_large, BodyRecords, Place, StateIndex};

impl<'a> StateIndex<'a> {
    /// The records of the saved edges that `feature` added, when the stored states prove that it
    /// changed nothing else: the same bodies with the same records and names, each of the same
    /// owner, and the same placements. `None` is no proof: a state that is missing, stale,
    /// ambiguous or only inferred, one that leaves bodies out, or a difference. An inferred state
    /// counts where the next step stores it ([`Self::shown_by_next`]).
    pub(in crate::design_history) fn idle(&self, feature: &str) -> Option<BTreeSet<String>> {
        let place = self.outputs.places.get(feature)?;
        let scope = place.scope;
        let unstated = [&place.before, &place.after].into_iter().any(|at| {
            let mut stored = self.evaluations.states_at(scope, at);
            stored.any(|evaluation| evaluation.content.is_none())
        });
        let shown = self.shown_by_next(feature, place);
        // A step without a state of its own is given the one before it.
        if unstated
            || self.evaluations.any_stale(scope)
            || shown.is_none() && self.doubts.stores_no_state(feature)
            || self.may_miss_a_change(feature, place, shown)
        {
            return None;
        }
        let (before, _) = self.step_state_from(place, false).ok()?;
        let (after, at) = self.step_state_from(place, true).ok()?;
        // A state stored only after a later step is not this step's own.
        if at.is_some_and(|at| at != place.after) {
            return None;
        }
        let bodies = before
            .records()
            .bodies
            .iter()
            .chain(&after.records().bodies);
        if shown.is_some_and(|bridge| !bridge.covers(bodies.map(|body| body.id.as_str()))) {
            return None;
        }
        // Most steps change a face, which shows without reading every record.
        if too_large(before.records())
            || too_large(after.records())
            || lacks_records(before.records())
            || lacks_records(after.records())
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

    /// Whether the states around `feature`, the Remove of a component, prove that it changed no
    /// body. Only sketches may stand between it and the state before it. Such a step stores no
    /// state: the reader gives it the one before it, unless a stored state is left over for it.
    /// So both have to be equal in everything, and nothing else may be in doubt: the body of the
    /// component can be one that no state holds.
    pub(in crate::design_history) fn removes_nothing(&self, feature: &str) -> bool {
        let Some(place) = self.outputs.places.get(feature) else {
            return false;
        };
        let read_whole = || {
            self.evaluations
                .only(place.scope, &place.after)
                .and_then(|evaluation| self.resolve(evaluation))
                .is_some_and(|after| !lacks_records(after.state.records()))
        };
        !self.may_miss_a_change(feature, place, None)
            && self.equal_around(place, self.before_sketches(place))
            && read_whole()
            && !self.rests_on_assumed(feature)
    }

    /// What the reader says of `feature` when it only inferred the state after it, but says that
    /// the file stores both states around it: the step directly before it stores the one after
    /// itself, and the step directly after it the one before itself. Nothing else can then have
    /// made the change between the two. Any other member of the timeline in between could have,
    /// and a step that is suppressed or rolled back can store a state from before a later edit.
    fn shown_by_next(&self, feature: &str, place: &Place<'a>) -> Option<&Bridge> {
        let bridge = self.doubts.bridge(feature)?;
        let scope = place.scope;
        let base = self.outputs.places.get(&bridge.base)?;
        let next = self.outputs.places.get(&bridge.next)?;
        // Without a state of its own at the step before, the comparison would take an older one.
        if scope.definition.as_str() != bridge.scope
            || base.after != place.before
            || next.before != place.after
            || self.evaluations.at(scope, &place.before).is_none()
        {
            return None;
        }
        let histories = crate::design_history::histories(&self.ir.design)?;
        let history = histories
            .iter()
            .find(|history| history.definition == bridge.scope)?;
        let find = |step: &str| {
            let mut features = self.ir.design.features.iter();
            features.find(|feature| feature.id.as_str() == step)
        };
        let built = |step: &String| {
            !history.rolled_back.contains(step)
                && find(step).is_some_and(|found| {
                    let configuration = scope.active_configuration.as_ref();
                    matches!(self.ir.is_stateless(&found.id, configuration), Ok(false))
                })
        };
        let shapes =
            find(feature).is_some_and(|step| only_shapes_bodies(&step.definition.operation));
        (shapes && built(&bridge.base) && built(&bridge.next)).then_some(bridge)
    }

    /// Whether the states around `feature` can be equal although it changed a body, for what the
    /// reader says of them besides `shown`.
    fn may_miss_a_change(&self, feature: &str, place: &Place<'a>, shown: Option<&Bridge>) -> bool {
        !self.usable(feature)
            || self
                .doubts
                .may_hide_change(feature, place.scope.definition.as_str())
            || self.rests_on_unproven_but(feature, place, shown)
    }
}

/// Whether all that `operation` can do is shape bodies, also when it stores no state. A Move that
/// stores none moves a component instead, which equal states don't show: they can all hold the
/// current placements.
fn only_shapes_bodies(operation: &FeatureOperation) -> bool {
    match operation {
        FeatureOperation::Extrude(_)
        | FeatureOperation::Revolve(_)
        | FeatureOperation::Sweep(_)
        | FeatureOperation::HelicalSweep(_)
        | FeatureOperation::Rib(_)
        | FeatureOperation::Primitive(_)
        | FeatureOperation::Loft(_)
        | FeatureOperation::Fillet(_)
        | FeatureOperation::Chamfer(_)
        | FeatureOperation::Shell(_)
        | FeatureOperation::Draft(_)
        | FeatureOperation::Thicken(_)
        | FeatureOperation::Offset(_)
        | FeatureOperation::Hole(_)
        | FeatureOperation::Emboss(_)
        | FeatureOperation::Combine(_)
        | FeatureOperation::Split(_)
        | FeatureOperation::MoveFaces(_)
        | FeatureOperation::DeleteFaces(_)
        | FeatureOperation::ReplaceFaces(_)
        | FeatureOperation::Patch(_)
        | FeatureOperation::Knit(_)
        | FeatureOperation::Unsew(_)
        | FeatureOperation::Extend(_)
        | FeatureOperation::BoundaryFill(_)
        | FeatureOperation::SheetMetal(_) => true,
        FeatureOperation::Unresolved { family, .. } => matches!(
            family,
            OperationFamily::Extrude
                | OperationFamily::Revolve
                | OperationFamily::Sweep
                | OperationFamily::HelicalSweep
                | OperationFamily::Rib
                | OperationFamily::Primitive
                | OperationFamily::Loft
                | OperationFamily::Fillet
                | OperationFamily::Chamfer
                | OperationFamily::Shell
                | OperationFamily::Draft
                | OperationFamily::Thicken
                | OperationFamily::Offset
                | OperationFamily::Hole
                | OperationFamily::Emboss
                | OperationFamily::Combine
                | OperationFamily::Split
                | OperationFamily::MoveFaces
                | OperationFamily::DeleteFaces
                | OperationFamily::ReplaceFaces
                | OperationFamily::Patch
                | OperationFamily::Knit
                | OperationFamily::Unsew
                | OperationFamily::Extend
                | OperationFamily::BoundaryFill
                | OperationFamily::SheetMetal
        ),
        _ => false,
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
