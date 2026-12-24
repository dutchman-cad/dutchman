//! What a part keeps of Fusion's pastes. A slice states no owners and leaves out steps, so what
//! a paste did is decided on the whole design and carried over.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::document::Design;

use super::{slicing, stored_states, strings};
use crate::design_history::{kept_copy, KeptCopy, PASTE_CHANGES_BODIES};

/// Why a paste that made bodies of several parts is refused in each of them.
pub(super) const SHARED: &str =
    "it pastes bodies into this part and into another, which is not supported yet";
const UNPROVEN: &str = "the stored states of the whole design do not prove which body it copies, or into which component; this is not supported yet";

/// The pastes of a design, as one part of it sees them.
#[derive(Default)]
pub(super) struct Pastes<'a> {
    /// Those whose bodies come from another component, with the bodies they made.
    pub stored: BTreeMap<String, Vec<String>>,
    /// Those to refuse where the part has them, and why.
    pub refused: BTreeMap<String, &'static str>,
    /// Those that made a body of this part and one of another.
    pub shared: BTreeSet<&'a str>,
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
            if !matches!(feature.definition.operation, Operation::Extract(_)) {
                continue;
            }
            let Some((id, entry)) = rows.get_key_value(feature.id.as_str()) else {
                continue;
            };
            let operation = serde_json::to_value(&feature.definition.operation)
                .map_err(|err| err.to_string())?;
            let (made, stored) = match kept_copy(id, &operation, entry.row) {
                None => continue,
                Some(KeptCopy::Unproven) => {
                    found.refused.insert(id.clone(), UNPROVEN);
                    continue;
                }
                Some(KeptCopy::Stored(made)) => (made, true),
                Some(KeptCopy::Copied(made)) => (made, false),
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

    /// Refuses each pasted component of `keep` that made or took away a body this part ends with
    /// or another of its steps works on or names.
    pub fn refuse_components(
        &mut self,
        design: &Design,
        index: &stored_states::Index,
        bodies: &[&str],
        keep: &BTreeMap<&str, ()>,
    ) -> Result<(), String> {
        if index
            .pasted
            .keys()
            .all(|id| !keep.contains_key(id.as_str()))
        {
            return Ok(());
        }
        let mut steps = Vec::new();
        for feature in &design.features {
            let id = feature.id.as_str();
            if keep.contains_key(id) && !index.pasted.contains_key(id) {
                steps.push(serde_json::to_value(feature).map_err(|err| err.to_string())?);
            }
        }
        let mut names = Vec::new();
        for step in &steps {
            strings(step, &mut names);
        }
        for (id, changed) in &index.pasted {
            if !keep.contains_key(id.as_str()) {
                continue;
            }
            let concerns = |body: &String| {
                index
                    .holders(body)
                    .iter()
                    .chain(std::iter::once(body))
                    .any(|body| bodies.contains(&body.as_str()))
                    || names.iter().any(|name| index.is_of(name, body))
                    || index.feature_bodies.iter().any(|(step, worked_on)| {
                        step != id && keep.contains_key(step.as_str()) && worked_on.contains(body)
                    })
            };
            if changed.iter().any(concerns) {
                self.refused.insert(id.clone(), PASTE_CHANGES_BODIES);
            }
        }
        Ok(())
    }
}
