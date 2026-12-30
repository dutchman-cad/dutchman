//! What a part keeps of Fusion's pastes. A slice states no owners and leaves out steps, so what
//! a paste did is decided on the whole design and carried over.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::{Feature, FeatureOperation as Operation};
use cadmpeg_ir::document::Design;
use serde_json::Value;

use super::{slicing, stored_states, strings};
use crate::design_history::{
    is_cut, kept_copy, paste_sources, place_is_open, KeptCopy, COPY_PLACE_OPEN, CUT_WITHIN,
    PASTE_CHANGES_BODIES,
};

/// Why a paste that made bodies of several parts is refused in each of them.
pub(super) const SHARED: &str =
    "it pastes bodies into this part and into another, which is not supported yet";
const UNPROVEN: &str = "the stored states of the whole design do not prove which body it copies, or into which component; this is not supported yet";

const UNPROVEN_CUT: &str = "the stored states of the whole design do not prove which body it moves, or into which component; this is not supported yet";
/// Why the part a body leaves stops at the step that takes it.
pub(super) const LEAVES: &str =
    "it moves a body of this part into another component, which is not supported yet";
const USES_PASTED: &str = "it uses a face, an edge or a body of a pasted component that lies elsewhere than this part, which is not supported yet";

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
    /// Steps of other parts that take away a body this part's steps work on.
    pub leaving: BTreeSet<&'a str>,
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

    /// Finds the active steps that take away a body a step in `keep` works on, unless a body of
    /// the part goes on from it. Without them the part would keep that body. The stored states
    /// show which bodies go, also where the step does not say so; one that says only that a body
    /// goes, and not which, stops no part.
    pub fn follow_cuts(
        &mut self,
        design: &Design,
        rows: &'a BTreeMap<String, slicing::Entry<'_>>,
        index: &stored_states::Index,
        bodies: &[&str],
        keep: &BTreeMap<&str, ()>,
        scopes: &BTreeMap<String, &str>,
    ) -> Result<(), String> {
        for feature in &design.features {
            let Some((id, entry)) = rows.get_key_value(feature.id.as_str()) else {
                continue;
            };
            if entry.row.get("suppressed").and_then(Value::as_bool) == Some(true)
                || entry
                    .row
                    .pointer("/source_properties/rolled_back")
                    .is_some()
            {
                continue;
            }
            let mut taken = index.taken.get(id).cloned().unwrap_or_default();
            if let Some(operation) = paste_operation(feature)?.filter(is_cut) {
                taken.extend(paste_sources(&operation).unwrap_or_default());
            }
            let gone: BTreeSet<String> = taken
                .into_iter()
                .filter_map(|body| {
                    let mut lines = index.holders(&body);
                    if lines.iter().any(|body| bodies.contains(&body.as_str())) {
                        return None;
                    }
                    lines.insert(body);
                    Some(lines)
                })
                .flatten()
                .collect();
            let works_on = |step: &&str| {
                *step != id.as_str()
                    && scopes.get(*step) == scopes.get(id)
                    && index
                        .feature_bodies
                        .get(*step)
                        .is_some_and(|changed| !changed.is_disjoint(&gone))
            };
            if gone.is_empty() || !keep.keys().any(works_on) {
                continue;
            }
            if keep.contains_key(id.as_str()) {
                self.refused.entry(id.clone()).or_insert(CUT_WITHIN);
                self.stored.remove(id);
            } else {
                self.leaving.insert(id);
            }
        }
        Ok(())
    }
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
