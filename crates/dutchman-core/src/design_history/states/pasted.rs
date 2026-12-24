//! What the stored states on the two sides of a paste of bodies show that it did.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::edit::state_view::ResolvedState;
use cadmpeg_ir::document::Topology;
use serde_json::Value;

use super::motion::{covers, positions, POINTS};
use super::{body_records, StateIndex};

/// What a paste did, as the stored states prove it.
pub(in crate::design_history) struct Pasted {
    /// The bodies it made.
    pub made: Vec<String>,
    /// Whether they belong to another component than the bodies they were pasted from.
    pub elsewhere: bool,
}

impl StateIndex<'_> {
    /// Checks that `feature` made one body for each of `sources`, which its input holds, and did
    /// nothing else to the bodies but take the sources away when it is a `cut`. A copy beside its
    /// source has to lie where the source does, in the same shape: the reader finds the source
    /// by the final design's names, and only the stored shapes show that it is the right one.
    pub(in crate::design_history) fn shows_paste(
        &self,
        feature: &str,
        sources: &[String],
        cut: bool,
    ) -> Result<Pasted, String> {
        const UNSTORED: &str = "the states around this paste are not stored";
        const OWNERS: &str = "the stored states do not show which component each pasted body and its source belong to, which is not supported yet";
        if self.rests_on_assumed(feature) {
            return Err("a body in the stored states around it is only assumed there".into());
        }
        let touched = self.touched_bodies(feature)?;
        let named: BTreeSet<&String> = sources.iter().collect();
        if named.is_empty() || named.len() != sources.len() {
            return Err("its source bodies are not one distinct body for each copy".into());
        }
        if !named.iter().all(|id| touched.held.contains(id)) {
            return Err("its source body is not in the state before it".into());
        }
        let gone: BTreeSet<&String> = touched.gone.iter().collect();
        let expected = if cut { named } else { BTreeSet::new() };
        if !touched.changed.is_empty() || gone != expected {
            return Err(
                "the stored states show it changing other bodies, which is not supported yet"
                    .into(),
            );
        }
        if touched.made.len() != sources.len() {
            return Err(format!(
                "the stored states show {} new bodies where it pastes {}",
                touched.made.len(),
                sources.len()
            ));
        }
        let place = self.outputs.places.get(feature).ok_or(UNSTORED)?;
        let before = self.step_state(place, false)?;
        let after = self.step_state(place, true)?;
        let elsewhere = match (
            sole_owner(&before, sources).ok_or(OWNERS)?,
            sole_owner(&after, &touched.made).ok_or(OWNERS)?,
        ) {
            (Some(from), Some(to)) => from != to,
            // A design of one part, and the part's slice of a design, state no owners.
            (None, None) => false,
            _ => return Err(OWNERS.into()),
        };
        if !elsewhere && !cut {
            if sources.len() > 1 {
                return Err("copying several bodies in one paste is not supported yet".into());
            }
            same_shape(before.records(), sources, after.records(), &touched.made)?;
        }
        Ok(Pasted {
            made: touched.made,
            elsewhere,
        })
    }
}

/// The one component that owns all of `bodies`: `Some(None)` when none of them has a stated
/// owner, `None` when they don't agree.
fn sole_owner(state: &ResolvedState, bodies: &[String]) -> Option<Option<String>> {
    let owners: BTreeMap<&str, &str> = state
        .owners()
        .iter()
        .map(|(body, owner)| (body.as_str(), owner.as_str()))
        .collect();
    let found: BTreeSet<Option<&str>> = bodies
        .iter()
        .map(|body| owners.get(body.as_str()).copied())
        .collect();
    let mut found = found.into_iter();
    found
        .next()
        .filter(|_| found.next().is_none())
        .map(|owner| owner.map(str::to_owned))
}

/// Checks that `made` is a copy of `source` at the same place: as many points, each near one of
/// the other, and as many edges and faces of each kind.
fn same_shape(
    before: &Topology,
    source: &[String],
    after: &Topology,
    made: &[String],
) -> Result<(), String> {
    const UNREAD: &str = "the shapes of this copy and its source are not stored";
    let (old, new) = positions(before, source.iter())
        .zip(positions(after, made.iter()))
        .ok_or(UNREAD)?;
    if old.len() > POINTS || new.len() > POINTS {
        return Err("this copy has too many points to compare with its source".into());
    }
    let (built_of, copied) = parts(before, source)
        .zip(parts(after, made))
        .ok_or(UNREAD)?;
    if old.len() == new.len() && covers(&old, &new) && covers(&new, &old) && built_of == copied {
        Ok(())
    } else {
        Err("the stored shape of this copy is not the shape of the source body it states".into())
    }
}

/// How many edges, and faces on each kind of surface, the one body of `bodies` has.
fn parts(records: &Topology, bodies: &[String]) -> Option<BTreeMap<String, usize>> {
    let [body] = bodies else {
        return None;
    };
    let own = body_records(records)?.remove(body)?;
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for face in &records.faces {
        if !own.contains_key(face.id.as_str()) {
            continue;
        }
        let surface = own
            .get(face.surface.as_str())
            .and_then(|row| row.pointer("/geometry/kind"))
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let faces = count.entry(surface.to_owned()).or_default();
        *faces = faces.saturating_add(1);
    }
    let edges = records
        .edges
        .iter()
        .filter(|edge| own.contains_key(edge.id.as_str()))
        .count();
    count.insert("edges".to_owned(), edges);
    Some(count)
}
