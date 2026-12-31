//! How the stored states build on each other.
//!
//! A state is stored as a change of another one, and a source may state them in either direction:
//! a Fusion design stores its last state whole and every earlier one as a change of the next.
//! Reading such a history in timeline order composes the long rest of the chain again each time
//! the kept states run out, so readers follow the chains instead.

use std::collections::BTreeMap;

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::design::evaluation::{Evaluation, StateBase};

/// The evaluations whose ancestry is complete, each with its place in an order that puts every
/// state after the one it is a change of. Its size is one entry for each stored state.
pub(super) struct Chains<'a> {
    visits: BTreeMap<&'a str, usize>,
}

impl<'a> Chains<'a> {
    /// `ids` holds the first record of each id, and `rank` tells where in the timeline an
    /// evaluation stands. Evaluations with a cycle, a missing state or too long a chain in their
    /// ancestry are left out.
    pub(super) fn new(
        ids: &BTreeMap<&'a str, &'a Evaluation>,
        rank: impl Fn(&Evaluation) -> Option<usize>,
    ) -> Self {
        let limit = ResourceLimits::default().max_state_chain_depth;
        let mut roots = Vec::new();
        let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (id, evaluation) in ids {
            match evaluation.content.as_ref().map(|content| &content.base) {
                None => {}
                Some(StateBase::Evaluation(base)) => {
                    children.entry(base.as_str()).or_default().push(*id);
                }
                Some(_) => roots.push(*id),
            }
        }
        // Every evaluation a root reaches, bases first. A cycle has no root.
        let mut reached: Vec<(&str, Option<&str>, u64)> =
            roots.iter().map(|id| (*id, None, 0)).collect();
        let mut next = 0_usize;
        while let Some((id, _, depth)) = reached.get(next).copied() {
            next = next.saturating_add(1);
            let depth = depth.saturating_add(1);
            if depth > limit {
                continue;
            }
            for child in children.get(id).into_iter().flatten() {
                reached.push((*child, Some(id), depth));
            }
        }
        let mut sizes: BTreeMap<&str, usize> = BTreeMap::new();
        for (id, base, _) in reached.iter().rev() {
            let own = sizes.entry(*id).or_default();
            *own = own.saturating_add(1);
            let own = *own;
            if let Some(base) = base {
                let size = sizes.entry(*base).or_default();
                *size = size.saturating_add(own);
            }
        }
        // The longest branch of a state comes last, so that the state is still kept for the
        // short ones (the results of single tools). Pushed in reverse: the last is taken first.
        let key = |id: &&str| {
            let rank = ids.get(id).and_then(|evaluation| rank(evaluation));
            (
                sizes.get(id).copied().unwrap_or_default(),
                rank.unwrap_or(usize::MAX),
            )
        };
        roots.sort_by_cached_key(|id| std::cmp::Reverse(key(id).1));
        let mut pending = roots;
        let mut visits = BTreeMap::new();
        while let Some(id) = pending.pop() {
            visits.insert(id, visits.len());
            let mut branches: Vec<&str> = children
                .get(id)
                .into_iter()
                .flatten()
                .copied()
                .filter(|child| sizes.contains_key(child))
                .collect();
            branches.sort_by_cached_key(|id| std::cmp::Reverse(key(id)));
            pending.extend(branches);
        }
        Self { visits }
    }

    /// The place of the evaluation `id` in the order, when its ancestry is complete.
    pub(super) fn visit(&self, id: &str) -> Option<usize> {
        self.visits.get(id).copied()
    }
}
