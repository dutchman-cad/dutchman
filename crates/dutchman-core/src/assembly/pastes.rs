//! What a part keeps of Fusion's pastes. A slice states no owners and leaves out steps, so what
//! a paste did is decided on the whole design and carried over.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::{Feature, FeatureOperation as Operation};
use cadmpeg_ir::document::Design;
use serde_json::Value;

use super::{slicing, stored_states, strings};
use crate::design_history::states::measures::leaves_bodies;
use crate::design_history::{
    is_cut, kept_copy, paste_sources, place_is_open, KeptCopy, COPY_PLACE_OPEN, CUT_WITHIN,
    PASTE_CHANGES_BODIES,
};

/// Why a paste that made bodies of several parts is refused in each of them.
pub(super) const SHARED: &str =
    "it pastes bodies into this part and into another, which is not supported yet";
const UNPROVEN: &str = "the stored states of the whole design do not prove which body it copies, or into which component; this is not supported yet";

const UNPROVEN_CUT: &str = "the stored states of the whole design do not prove which body it moves, or into which component; this is not supported yet";
/// Why the part a body leaves stops at the step that takes it, when the stored states do not
/// show which of its bodies go.
const LEAVES: &str =
    "it moves a body of this part into another component, which is not supported yet";
const USES_PASTED: &str = "it uses a face, an edge or a body of a pasted component that lies elsewhere than this part, which is not supported yet";

const USES_DEPARTED: &str = "it uses a face, an edge or a body that an earlier step moved from this part into another component, which is not supported yet";
/// Why a body put back with the same coordinates is refused. Those are the coordinates of the
/// component it was in, and where that one lay at the cut is not stored.
const OPEN_PLACE: &str = "it cuts and pastes a body that earlier steps of this part work on, and that body is not proven to have been in this part's component before; this is not supported yet";
/// Why a part stops at a step that may take one of its bodies.
const MAY_LEAVE: &str = "it takes a body out of a component, and the file does not show whether that body is of this part; this is not supported yet";

/// The part whose steps [`Pastes::follow_cuts`] looks at, and its place in the design.
pub(super) struct Around<'b> {
    /// The rows the part has.
    pub keep: &'b BTreeMap<&'b str, ()>,
    /// The timeline of each step.
    pub scopes: &'b BTreeMap<String, &'b str>,
    /// The components that hold each final body.
    pub owners: &'b BTreeMap<&'b str, BTreeSet<&'b str>>,
    /// The component of a step.
    pub step_owner: &'b dyn Fn(&str) -> Option<String>,
    /// Whether a component is the part's own.
    pub own: &'b dyn Fn(&str) -> bool,
}

/// The pastes of a design, as one part of it sees them.
#[derive(Default)]
pub(super) struct Pastes<'a> {
    /// Those whose bodies come from another component, or from a source that is not proven, with
    /// the bodies they made.
    pub stored: BTreeMap<String, Vec<String>>,
    /// What the part has to know of some pastes that its own states can't show.
    pub notes: BTreeMap<String, String>,
    /// Those to refuse where the part has them, and why.
    pub refused: BTreeMap<String, &'static str>,
    /// Those that made a body of this part and one of another.
    pub shared: BTreeSet<&'a str>,
    /// Steps of other parts that take away a body this part's steps work on, or may, where the
    /// stored states do not show it, and why the part stops there.
    pub leaving: BTreeMap<&'a str, &'static str>,
    /// Such steps where the states show it, with the bodies that leave this part.
    pub removed: BTreeMap<&'a str, Vec<String>>,
    /// Steps of other parts that take out a body of another component, when a step of this part
    /// may have made it.
    pub open: BTreeSet<&'a str>,
    /// The bodies the steps in `removed` made in other parts.
    pub departed: BTreeSet<String>,
    /// The part's own steps that put a body it works on back where it was: that body, and the one
    /// it goes on as.
    pub put_back: BTreeMap<String, (String, String)>,
    /// Those that made only bodies of other parts.
    elsewhere: BTreeSet<&'a str>,
}

impl<'a> Pastes<'a> {
    /// `bodies` are the part's own, `owners` the components that hold each final body.
    pub fn read(
        design: &Design,
        rows: &'a BTreeMap<String, slicing::Entry<'_>>,
        index: &stored_states::Index,
        bodies: &[&str],
        owners: &BTreeMap<&str, BTreeSet<&str>>,
    ) -> Result<Self, String> {
        let mut found = Self::default();
        for feature in &design.features {
            let Some((id, entry)) = rows.get_key_value(feature.id.as_str()) else {
                continue;
            };
            let Some(operation) = paste_operation(feature)? else {
                continue;
            };
            let (made, stored) = match kept_copy(id, &operation, entry.row) {
                None => continue,
                Some(KeptCopy::Unproven) => {
                    let cut = is_cut(&operation);
                    let reason = if cut { UNPROVEN_CUT } else { UNPROVEN };
                    found.refused.insert(id.clone(), reason);
                    continue;
                }
                Some(KeptCopy::Stored(made)) => (made, true),
                Some(KeptCopy::Unsourced(made, why)) => {
                    found.notes.insert(id.clone(), why);
                    (made, true)
                }
                Some(KeptCopy::Copied(made)) => {
                    if !is_cut(&operation) && place_is_open(entry.row) {
                        found.notes.insert(id.clone(), COPY_PLACE_OPEN.to_owned());
                    }
                    (made, false)
                }
            };
            // A body a later step used up belongs to no part, and stays with its step.
            let ends: BTreeSet<String> = made
                .iter()
                .flat_map(|body| index.holders(body))
                .filter(|body| owners.contains_key(body.as_str()))
                .collect();
            let ours = |body: &String| bodies.contains(&body.as_str());
            if ends.iter().all(ours) {
                if stored {
                    found.stored.insert(id.clone(), made);
                }
            } else if ends.iter().any(ours) {
                found.shared.insert(id);
            } else {
                found.elsewhere.insert(id);
            }
        }
        Ok(found)
    }

    /// Whether the part does not take the step `id` over with its rows. They name bodies of other
    /// parts, which would come along.
    pub fn leaves_out(&self, id: &str) -> bool {
        self.shared.contains(id) || self.elsewhere.contains(id)
    }

    /// Refuses each pasted component of `keep` that made or took away a body this part ends with,
    /// or one that no part ends with and another of its steps works on. A step that only uses a
    /// face, an edge or a body of a pasted component is refused itself, unless `same_place` says
    /// that the component holding the body has the part's own coordinates: the states give the
    /// body in the coordinates of its component.
    pub fn refuse_components(
        &mut self,
        design: &Design,
        index: &stored_states::Index,
        bodies: &[&str],
        keep: &BTreeMap<&str, ()>,
        owners: &BTreeMap<&str, BTreeSet<&str>>,
        same_place: &dyn Fn(&str) -> bool,
    ) -> Result<(), String> {
        let mut foreign: BTreeSet<&str> = BTreeSet::new();
        for (id, changed) in &index.pasted {
            if !keep.contains_key(id.as_str()) {
                continue;
            }
            for body in changed {
                let ends: BTreeSet<String> = index
                    .holders(body)
                    .into_iter()
                    .filter(|body| owners.contains_key(body.as_str()))
                    .collect();
                let worked_on = || {
                    index.feature_bodies.iter().any(|(step, worked_on)| {
                        step != id && keep.contains_key(step.as_str()) && worked_on.contains(body)
                    })
                };
                if ends.iter().any(|body| bodies.contains(&body.as_str()))
                    || (ends.is_empty() && worked_on())
                {
                    self.refused.insert(id.clone(), PASTE_CHANGES_BODIES);
                } else if ends.is_empty() || !ends.iter().all(|body| same_place(body)) {
                    foreign.insert(body);
                }
            }
        }
        if foreign.is_empty() {
            return Ok(());
        }
        for feature in &design.features {
            let id = feature.id.as_str();
            if !keep.contains_key(id) || index.pasted.contains_key(id) {
                continue;
            }
            let row = serde_json::to_value(feature).map_err(|err| err.to_string())?;
            let mut names = Vec::new();
            strings(&row, &mut names);
            let uses = names
                .iter()
                .any(|name| foreign.iter().any(|body| index.is_of(name, body)));
            if uses {
                self.refused.entry(id.to_owned()).or_insert(USES_PASTED);
            }
        }
        Ok(())
    }

    /// Finds the active steps that take away a body of the part, unless a body of the part goes on
    /// from it. Without them the part would keep that body. The stored states show which bodies
    /// go, also where the step does not say so; one that says only that a body goes, and not
    /// which, stops no part.
    ///
    /// A step of another part becomes the removal of those bodies. One of the part itself is kept
    /// where the states prove that the body only went back to its place. Where it is not known of
    /// every body that goes whether the part holds it, the part stops at the step.
    pub fn follow_cuts(
        &mut self,
        design: &Design,
        rows: &'a BTreeMap<String, slicing::Entry<'_>>,
        index: &stored_states::Index,
        bodies: &[&str],
        part: &Around<'_>,
    ) -> Result<(), String> {
        let keep = part.keep;
        // The steps that take a body out, with those bodies and their owners.
        let mut cuts = Vec::new();
        for feature in &design.features {
            let Some((id, entry)) = rows.get_key_value(feature.id.as_str()) else {
                continue;
            };
            if idle(entry.row) {
                continue;
            }
            let mut taken = index.taken.get(id).cloned().unwrap_or_default();
            if let Some(operation) = paste_operation(feature)?.filter(is_cut) {
                for body in paste_sources(&operation).unwrap_or_default() {
                    taken.entry(body).or_insert(None);
                }
            }
            if !taken.is_empty() {
                cuts.push((id, taken));
            }
        }
        if cuts.is_empty() {
            return Ok(());
        }
        // The steps known to work on each body, and whether the part has them.
        let mut steps_of: BTreeMap<&str, Vec<(&str, bool)>> = BTreeMap::new();
        for (step, changed) in &index.feature_bodies {
            let kept = keep.contains_key(step.as_str());
            for body in changed {
                steps_of
                    .entry(body.as_str())
                    .or_default()
                    .push((step.as_str(), kept));
            }
        }
        // The components of the part's steps of which it is not known what they work on.
        let open: BTreeSet<String> = design
            .features
            .iter()
            .filter(|feature| {
                let id = feature.id.as_str();
                keep.contains_key(id)
                    && !leaves_bodies(&feature.definition.operation)
                    && !index.settled.contains(id)
                    && index.feature_bodies.get(id).is_none_or(BTreeSet::is_empty)
                    && rows.get(id).is_some_and(|entry| !idle(entry.row))
            })
            .filter_map(|feature| (part.step_owner)(feature.id.as_str()))
            .collect();
        for (id, taken) in cuts {
            let shown = index.taken.get(id);
            // The bodies that go of which a step of the part is known to work on.
            let mut gone: BTreeSet<String> = BTreeSet::new();
            let (mut missed, mut unsure, mut foreign) = (false, false, false);
            for (body, owner) in taken {
                // The part is rid of it since an earlier step.
                if self.departed.contains(&body) {
                    continue;
                }
                let mut lines = index.holders(&body);
                if lines.iter().any(|body| bodies.contains(&body.as_str())) {
                    continue;
                }
                lines.insert(body.clone());
                // One that the finished design still has in another component is not lost here.
                let mut elsewhere = lines
                    .iter()
                    .any(|body| part.owners.contains_key(body.as_str()));
                let mut worked_on = false;
                for (step, kept) in lines
                    .iter()
                    .filter_map(|line| steps_of.get(line.as_str()))
                    .flatten()
                    .filter(|(step, _)| *step != id.as_str())
                {
                    if *kept && part.scopes.get(*step) == part.scopes.get(id) {
                        worked_on = true;
                    } else {
                        elsewhere = true;
                    }
                }
                if worked_on {
                    gone.insert(body);
                } else if owner.as_deref().is_some_and(part.own) {
                    missed = true;
                } else if !elsewhere && owner.is_none_or(|owner| open.contains(&owner)) {
                    unsure = true;
                } else if !elsewhere {
                    foreign = true;
                }
            }
            // A body the part is known to hold goes, or one of its own.
            let certain = missed || !gone.is_empty();
            missed |= unsure && (certain || !open.is_empty());
            if foreign && !missed && !open.is_empty() && !keep.contains_key(id.as_str()) {
                self.open.insert(id);
            }
            if gone.is_empty() && !missed {
                continue;
            }
            let brought = index.brought.get(id);
            let ends_here = |body: &String| {
                let ends = index.holders(body);
                ends.iter().any(|body| bodies.contains(&body.as_str()))
            };
            let all_shown = gone
                .iter()
                .all(|body| shown.is_some_and(|shown| shown.contains_key(body)));
            // A step of the part itself, or of no stated component, can move its body too.
            let moves_away = all_shown
                && !missed
                && brought.is_some_and(|brought| {
                    !brought.is_empty()
                        && brought.iter().all(|(body, owner)| {
                            owner.as_deref().is_some_and(|owner| !(part.own)(owner))
                                && !ends_here(body)
                        })
                });
            if keep.contains_key(id.as_str()) && !moves_away {
                self.stored.remove(id);
                let back = index.put_back.get(id);
                let goes_on = back.filter(|back| {
                    let in_place = back
                        .owners
                        .as_ref()
                        .is_some_and(|(from, to)| (part.own)(from) && (part.own)(to));
                    let ends = index.holders(&back.made);
                    // A body that a later step uses up or takes out ends in no part.
                    let stays = ends.iter().all(|body| {
                        bodies.contains(&body.as_str()) || !part.owners.contains_key(body.as_str())
                    });
                    !missed && in_place && stays && gone.contains(&back.source)
                });
                if let Some(back) = goes_on {
                    self.refused.remove(id);
                    let pair = (back.source.clone(), back.made.clone());
                    self.put_back.insert(id.clone(), pair);
                } else {
                    let why = if back.is_some() {
                        OPEN_PLACE
                    } else if certain {
                        CUT_WITHIN
                    } else {
                        MAY_LEAVE
                    };
                    self.refused.entry(id.clone()).or_insert(why);
                }
                continue;
            }
            let lands_here = brought
                .into_iter()
                .flatten()
                .any(|(body, _)| ends_here(body));
            let stays = brought.into_iter().flatten().any(|(_, owner)| {
                let owner = owner.as_deref();
                owner.is_some_and(|owner| (part.own)(owner))
            });
            // What is known of this part's body says more than that the paste is not proven.
            self.refused.remove(id);
            self.stored.remove(id);
            if all_shown && !missed && !lands_here && !stays {
                self.departed
                    .extend(brought.into_iter().flatten().map(|(body, _)| body.clone()));
                self.removed.insert(id, gone.into_iter().collect());
            } else {
                let why = match (certain, stays) {
                    (true, true) => CUT_WITHIN,
                    (true, false) => LEAVES,
                    (false, _) => MAY_LEAVE,
                };
                self.leaving.insert(id, why);
            }
        }
        self.refuse_departed(design, index, keep)
    }

    /// Refuses the steps of `keep` that use a body which left the part. A step that brings one
    /// back holds it as a stored body, and one that takes it out becomes a removal: neither needs
    /// anything of it.
    fn refuse_departed(
        &mut self,
        design: &Design,
        index: &stored_states::Index,
        keep: &BTreeMap<&str, ()>,
    ) -> Result<(), String> {
        if self.departed.is_empty() {
            return Ok(());
        }
        for feature in &design.features {
            let id = feature.id.as_str();
            if !keep.contains_key(id)
                || self.stored.contains_key(id)
                || self.removed.contains_key(id)
            {
                continue;
            }
            let row = serde_json::to_value(feature).map_err(|err| err.to_string())?;
            let mut names = Vec::new();
            strings(&row, &mut names);
            let uses = names
                .iter()
                .any(|name| self.departed.iter().any(|body| index.is_of(name, body)));
            if uses {
                self.put_back.remove(id);
                self.refused.entry(id.to_owned()).or_insert(USES_DEPARTED);
            }
        }
        Ok(())
    }
}

/// Whether the finished design does without the step of `row`.
fn idle(row: &Value) -> bool {
    row.get("suppressed").and_then(Value::as_bool) == Some(true)
        || row.pointer("/source_properties/rolled_back").is_some()
}

/// The operation of a feature that can be a paste of bodies, as the design states it.
fn paste_operation(feature: &Feature) -> Result<Option<Value>, String> {
    if !matches!(
        feature.definition.operation,
        Operation::Extract(_) | Operation::Stored { .. } | Operation::Native { .. }
    ) {
        return Ok(None);
    }
    serde_json::to_value(&feature.definition.operation)
        .map(Some)
        .map_err(|err| err.to_string())
}
