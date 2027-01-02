//! The bodies the stored states of a design do not hold although they exist.
//!
//! The Fusion reader can keep the states of one history while another history of the same design
//! is stopped. Such a state holds no body of the stopped history, so its body count and a body's
//! absence from it prove nothing. A body or face the state holds is still evidence.

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

/// Where the document keeps them, so that every copy and slice of it does too.
const ATTRIBUTE: &str = "dutchman.omitted-state-bodies";
const CODE: &str = "f3d/history.state-body-omitted";

/// What one stopped history leaves out of the states of a scope.
#[derive(serde::Serialize, serde::Deserialize)]
struct Omission {
    /// The product definition of the scope; `None` when the loss names none the document has.
    scope: Option<String>,
    /// The bodies of the history; empty when the loss names none.
    bodies: BTreeSet<String>,
}

/// The omissions of one document.
#[derive(Default)]
pub struct OmittedBodies(Vec<Omission>);

/// The omission a loss of a stopped history states. The same code also reports single bodies
/// that no state holds for other reasons; only a stopped history's reason starts with the
/// feature whose stored state does not meet the later ones.
fn omission(message: &str) -> Option<Omission> {
    let (_, rest) = message.split_once("scope ")?;
    let (scope, rest) = rest.split_once(": the states after its timeline items omit ")?;
    let bodies: BTreeSet<String> = if let Some(rest) = rest.strip_prefix("the bodies ") {
        let (bodies, rest) = rest.split_once(" of the head of ")?;
        let (_, reason) = rest.split_once(": ")?;
        // A shortened list names no set of bodies.
        let bodies = whole_list(bodies).unwrap_or_default();
        reason_of_stop(reason).then(|| bodies.into_iter().map(str::to_owned).collect())?
    } else {
        let (_, reason) = rest
            .strip_prefix("the states of ")?
            .split_once(", whose head names no body: ")?;
        reason_of_stop(reason).then(BTreeSet::new)?
    };
    Some(Omission {
        scope: Some(scope.to_owned()),
        bodies,
    })
}

/// The ids a loss lists, or `None` when it names only the first of them and counts the others, as
/// `a, b and 3 more`: what it says holds for ids it does not give then.
pub(super) fn whole_list(ids: &str) -> Option<Vec<&str>> {
    let shortened = ids
        .strip_suffix(" more")
        .and_then(|ids| ids.rsplit_once(" and "))
        .is_some_and(|(_, count)| count.parse::<usize>().is_ok());
    let ids: Vec<&str> = ids.split(", ").collect();
    (!shortened && ids.iter().all(|id| !id.is_empty())).then_some(ids)
}

fn reason_of_stop(reason: &str) -> bool {
    reason.starts_with("feature ") && reason.contains(" stores state ")
}

/// Keeps on the document what the decode's `losses` say its states omit.
pub(crate) fn record(ir: &mut CadIr, losses: &[LossNote]) {
    let mut found: Vec<Omission> = losses
        .iter()
        .filter(|note| note.code.to_string() == CODE)
        .filter_map(|note| omission(&note.message))
        .collect();
    if found.is_empty() {
        return;
    }
    for omission in &mut found {
        omission.scope = omission.scope.take().filter(|named| {
            ir.design
                .scopes
                .iter()
                .any(|scope| scope.definition.as_str() == named)
        });
    }
    let (Some(source), Some(key), Ok(value)) = (
        ir.source.as_mut(),
        NonBlankString::new(ATTRIBUTE),
        serde_json::to_string(&found),
    ) else {
        return;
    };
    source.attributes.insert(key, value);
}

impl OmittedBodies {
    /// What the states of `ir` omit; nothing for a document whose decode stated no omission.
    pub fn of(ir: &CadIr) -> Self {
        let Some(value) = ir
            .source
            .as_ref()
            .and_then(|source| source.attributes.get(&NonBlankString::new(ATTRIBUTE)?))
        else {
            return Self::default();
        };
        // An unreadable record omits an unknown set from every state.
        Self(serde_json::from_str(value).unwrap_or_else(|_| {
            vec![Omission {
                scope: None,
                bodies: BTreeSet::new(),
            }]
        }))
    }

    /// Whether the decode stated no omission, so that no state has to be read to ask.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether the decode stated an omission for `scope`, or one without a scope.
    pub fn concerns(&self, scope: &str) -> bool {
        self.0
            .iter()
            .any(|omission| omission.scope.as_deref().is_none_or(|named| named == scope))
    }

    /// Whether a state of `scope` holding `records` leaves bodies out: it holds none of the
    /// bodies of a history the scope stopped.
    pub fn hides(&self, scope: &str, records: &Topology) -> bool {
        self.0.iter().any(|omission| omission.hides(scope, records))
    }

    /// The bodies a state of `scope` holding `records` leaves out, `None` when the decode doesn't
    /// name them all.
    pub(super) fn left_out(&self, scope: &str, records: &Topology) -> Option<BTreeSet<&str>> {
        let mut found = BTreeSet::new();
        for omission in &self.0 {
            if !omission.hides(scope, records) {
                continue;
            }
            if omission.bodies.is_empty() {
                return None;
            }
            found.extend(omission.bodies.iter().map(String::as_str));
        }
        Some(found)
    }
}

impl Omission {
    fn hides(&self, scope: &str, records: &Topology) -> bool {
        self.scope.as_deref().is_none_or(|named| named == scope)
            && !records
                .bodies
                .iter()
                .any(|body| self.bodies.contains(body.id.as_str()))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn a_shortened_list_of_omitted_bodies_names_none() {
        let loss = |bodies: &str| {
            format!(
                "scope a: the states after its timeline items omit the bodies {bodies} of the \
                 head of Design/BREP.1: feature b stores state 4, which meets no later one."
            )
        };
        let whole = omission(&loss("body#1, body#2")).unwrap();
        assert_eq!(whole.bodies.len(), 2);
        let short = omission(&loss("body#1, body#2 and 3 more")).unwrap();
        assert_eq!(short.scope.as_deref(), Some("a"));
        // Any body may be missing then, so a state that holds the first ones proves nothing.
        assert!(short.bodies.is_empty());
        assert!(short.hides("a", &Topology::default()));
    }
}
