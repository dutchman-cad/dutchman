//! What each part of an assembly may read of stored states that are too large to sample whole.
//!
//! Every part of a large design can see the same large states, and the parts can be projected at
//! the same time. So the limit on such reading is divided before any of them is projected, in the
//! order of the document, among the parts that need it ([`shares`]).

use std::collections::BTreeSet;

use super::{Assembly, MAX_DEPTH};
use crate::design_history::states::{shares, stored_records};
use crate::design_history::{needs_a_large_row, Need};
use crate::Model;

/// Gives every part of `assembly`, at any level, that needs such a row its share.
pub(crate) fn share(assembly: &mut Assembly) {
    let mut claims = Vec::new();
    claim(assembly, 0, &mut 0, &mut BTreeSet::new(), &mut claims);
    if claims.is_empty() {
        return;
    }
    // A writer can write equal parts once, from the first of them. The others come last, after the
    // parts that may do without a row.
    claims.sort_by_key(|claim| (claim.repeats, claim.need, claim.at));
    let stored: Vec<usize> = claims.iter().map(|claim| claim.stored).collect();
    let mut shares: Vec<_> = claims
        .iter()
        .map(|claim| claim.at)
        .zip(shares(&stored))
        .collect();
    shares.sort_by_key(|(at, _)| *at);
    let mut shares = shares.into_iter().peekable();
    each_part(assembly, 0, &mut 0, &mut |at, part| {
        if let Some((_, share)) = shares.next_if(|(next, _)| *next == at) {
            part.ir.allow(share);
        }
    });
}

/// A part that needs a row.
struct Claim {
    /// Its place among the parts, in the order of the document.
    at: usize,
    /// Whether an earlier claim is of an equal part.
    repeats: bool,
    need: Need,
    /// How many records it stores.
    stored: usize,
}

/// Collects the claims of the parts of `assembly`; `at` counts the parts passed.
fn claim(
    assembly: &Assembly,
    depth: usize,
    at: &mut usize,
    seen: &mut BTreeSet<String>,
    claims: &mut Vec<Claim>,
) {
    if depth > MAX_DEPTH {
        return;
    }
    for (index, part) in assembly.parts.iter().enumerate() {
        if let Some(inner) = &part.assembly {
            claim(inner, depth + 1, at, seen, claims);
            continue;
        }
        if let Some((need, stored)) = needs(part) {
            let identity = assembly.identities.get(index).cloned().flatten();
            claims.push(Claim {
                at: *at,
                repeats: identity.is_some_and(|identity| !seen.insert(identity)),
                need,
                stored,
            });
        }
        *at += 1;
    }
}

/// Calls `change` with every part of `assembly` in the order of [`claim`].
fn each_part(
    assembly: &mut Assembly,
    depth: usize,
    at: &mut usize,
    change: &mut dyn FnMut(usize, &mut Model),
) {
    if depth > MAX_DEPTH {
        return;
    }
    for part in assembly.parts.iter_mut() {
        if let Some(inner) = &mut part.assembly {
            each_part(inner, depth + 1, at, change);
            continue;
        }
        change(*at, part);
        *at += 1;
    }
}

/// How much `part` needs a row, by its own steps or with those of other components that change its
/// bodies, and the records it stores.
fn needs(part: &Model) -> Option<(Need, usize)> {
    let visited = part.configuration_geometry.get(crate::WITH_VISITING_STEPS);
    let doubts = part.ir.doubts();
    let own = needs_a_large_row(&part.ir, doubts);
    let need = if own == Some(Need::Sure) {
        own
    } else {
        let with_visits = visited.and_then(|ir| needs_a_large_row(ir, doubts));
        own.into_iter().chain(with_visits).min()
    }?;
    let visited = visited.map_or(0, |ir| stored_records(ir));
    Some((need, stored_records(&part.ir).max(visited)))
}
