//! The bodies the stored states of a design do not hold although they exist.
//!
//! The Fusion reader can keep the states of one history while another history of the same design
//! is stopped. Such a state holds no body of the stopped history, so its body count and a body's
//! absence from it prove nothing. A body or face the state holds is still evidence.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use serde_json::Value;

/// Where the document keeps them, so that every copy and slice of it does too.
const ATTRIBUTE: &str = "dutchman.omitted-state-bodies";
const CODE: &str = "f3d/history.state-body-omitted";
/// Where a part keeps the bodies the states of the whole design prove its steps made.
const BORN: &str = "dutchman.bodies-born-beside-omitted";

/// What one stopped history leaves out of the states of a scope.
#[derive(serde::Serialize, serde::Deserialize)]
struct Omission {
    /// The product definition of the scope; `None` when the loss names none the document has.
    scope: Option<String>,
    /// The bodies of the history; empty when the loss names none.
    bodies: BTreeSet<String>,
    /// The step whose stored state does not meet the later ones.
    #[serde(default)]
    step: Option<String>,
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
    let (bodies, reason) = if let Some(rest) = rest.strip_prefix("the bodies ") {
        let (bodies, rest) = rest.split_once(" of the head of ")?;
        let (_, reason) = rest.split_once(": ")?;
        (bodies.split(", ").map(str::to_owned).collect(), reason)
    } else {
        let (_, reason) = rest
            .strip_prefix("the states of ")?
            .split_once(", whose head names no body: ")?;
        (BTreeSet::new(), reason)
    };
    let (step, _) = reason
        .strip_prefix("feature ")?
        .split_once(" stores state ")?;
    Some(Omission {
        scope: Some(scope.to_owned()),
        bodies,
        step: Some(step.to_owned()),
    })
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
    store(ir, &found);
}

fn store(ir: &mut CadIr, omissions: &[Omission]) {
    let (Some(source), Some(key), Ok(value)) = (
        ir.source.as_mut(),
        NonBlankString::new(ATTRIBUTE),
        serde_json::to_string(omissions),
    ) else {
        return;
    };
    source.attributes.insert(key, value);
}

/// Takes from `slice`, one component of a design, the omissions that leave out nothing of it. Its
/// states hold no body of another component, so one left out there is not missing here.
/// `finals` gives the bodies of the finished design that a body became, `None` when it is gone
/// there or unknown. `shown` says whether the stored states show what a step changed: a step that
/// worked on a body they leave out shows nothing.
pub(crate) fn narrow(
    slice: &mut CadIr,
    finals: impl Fn(&str) -> Result<Option<BTreeSet<String>>, String>,
    shown: impl Fn(&str) -> Result<bool, String>,
) -> Result<(), String> {
    let found = OmittedBodies::of(slice).0;
    if found.is_empty() {
        return Ok(());
    }
    for step in &slice.design.features {
        if !shown(step.id.as_str())? {
            return Ok(());
        }
    }
    let steps = serde_json::to_string(&slice.design.features).map_err(|err| err.to_string())?;
    let count = found.len();
    let mut kept = Vec::new();
    for omission in found {
        if omission.concerns_slice(slice, &steps, &finals)? {
            kept.push(omission);
        }
    }
    if kept.len() < count {
        store(slice, &kept);
    }
    Ok(())
}

/// Keeps on `slice`, one component of a design, the body each of its steps made as the states of
/// the whole design prove it. The slice's own states can't: the state before its first step is
/// another component's, and a body that a step only refers to looks new after it.
pub(crate) fn record_born(slice: &mut CadIr, born: &BTreeMap<String, String>) {
    let own: BTreeMap<&str, &str> = slice
        .design
        .features
        .iter()
        .filter_map(|step| {
            let (step, body) = born.get_key_value(step.id.as_str())?;
            Some((step.as_str(), body.as_str()))
        })
        .collect();
    if own.is_empty() {
        return;
    }
    let (Ok(value), Some(key)) = (serde_json::to_string(&own), NonBlankString::new(BORN)) else {
        return;
    };
    if let Some(source) = slice.source.as_mut() {
        source.attributes.insert(key, value);
    }
}

/// The body the whole design proves each step of `ir`, one component of it, made.
pub(super) fn born(ir: &CadIr) -> BTreeMap<String, String> {
    ir.source
        .as_ref()
        .and_then(|source| source.attributes.get(&NonBlankString::new(BORN)?))
        .and_then(|value| serde_json::from_str(value).ok())
        .unwrap_or_default()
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
                step: None,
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

    /// The bodies of the one stopped history of `scope`, whether a state leaves them out or not.
    /// `None` when several are stopped, or the decode doesn't name its bodies.
    pub(super) fn of_one_history(&self, scope: &str) -> Option<&BTreeSet<String>> {
        let mut stopped = self
            .0
            .iter()
            .filter(|omission| omission.scope.as_deref().is_none_or(|named| named == scope));
        let one = stopped.next()?;
        (stopped.next().is_none() && !one.bodies.is_empty()).then_some(&one.bodies)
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
    /// Whether a step of `slice`, as `steps` states them, made or uses a body left out, or a body
    /// of it came from one. Also when the decode or the design doesn't say.
    fn concerns_slice(
        &self,
        slice: &CadIr,
        steps: &str,
        finals: &impl Fn(&str) -> Result<Option<BTreeSet<String>>, String>,
    ) -> Result<bool, String> {
        let Some(stop) = self.step.as_deref().filter(|_| !self.bodies.is_empty()) else {
            return Ok(true);
        };
        let design = &slice.design;
        if design.features.iter().any(|step| step.id.as_str() == stop) {
            return Ok(true);
        }
        for body in &self.bodies {
            let Some(became) = finals(body)? else {
                return Ok(true);
            };
            let held = &slice.geometry.bodies;
            if held.iter().any(|kept| became.contains(kept.id.as_str()))
                || steps.contains(&Value::from(body.as_str()).to_string())
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn hides(&self, scope: &str, records: &Topology) -> bool {
        self.scope.as_deref().is_none_or(|named| named == scope)
            && !records
                .bodies
                .iter()
                .any(|body| self.bodies.contains(body.id.as_str()))
    }
}
