//! A step of the source that changes bodies of several components: one extrude that cuts two
//! of them, a fillet over edges of both, a move of several bodies.
//!
//! Each part gets its own copy of the step, naming only its own bodies, when the stored states
//! show every body the step changed, the step works on each body by itself, and what it states
//! can be put into the part's coordinates. Otherwise the reason names what is missing.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::{foreign, poses, sketched, slicing, stored_states, strings};
use crate::design_history::ScopeHistory;
use crate::placement::{Placement3x4, IDENTITY};

macro_rules! why {
    ($tail:literal) => {
        concat!(
            "it changes this part's body and a body outside the part; ",
            $tail
        )
    };
}

const UNSPLIT: &str =
    why!("only a cut, an intersection, a fillet, a chamfer, or a move can be split between parts");
const MERGES: &str = why!("it joins them, which can't be split between parts");
const TOOL: &str =
    why!("it combines bodies, and a body of another part isn't available to this part as a copy");
const UNSTATED: &str = why!("the design doesn't state the step");
const OPEN: &str = why!("the stored states don't show every body it changes");
const UNOWNED: &str = why!("one of the bodies it changes is not in exactly one part");
const ORDER: &str = why!(
    "this part has no other step in the same timeline, so the step's place among them is not stated"
);
const TARGETS: &str = why!("the file doesn't list the bodies it works on");
const UNREAD: &str = why!("a body or edge it works on is not resolved in the file");
const MIXED: &str = why!("one of its picks reaches bodies of both parts");
const UNPICKED: &str = why!("its picks don't account for every body it changed");
const RULE: &str = why!("its selection is a rule that can't be divided between the parts");
const EXTENT: &str =
    why!("it stops at the next or last face, which depends on the bodies of the other part");
const FOREIGN: &str = why!("it reads geometry of another part");
const SKETCH: &str = why!("the place its sketch had in this part at that step is not proven");
const COORDINATES: &str = why!(
    "it states a point or direction that can't be put into this part's coordinates at that step"
);

/// The part a slice is for, and what the design says of its steps.
pub(super) struct Part<'a> {
    pub ir: &'a CadIr,
    /// The feature rows of the design.
    pub features: &'a [Value],
    pub rows: &'a BTreeMap<String, slicing::Entry<'a>>,
    pub bodies: BTreeSet<&'a str>,
    /// The component definition the part is.
    pub definition: &'a str,
    /// The component whose coordinates the part's bodies are in.
    pub frame: &'a str,
    /// Where that component is, when it has one place.
    pub here: Option<Placement3x4>,
    pub occurrences: &'a [Value],
    /// The components that own each body.
    pub body_owners: &'a BTreeMap<&'a str, BTreeSet<&'a str>>,
    /// The timeline of each feature.
    pub scopes: &'a BTreeMap<String, &'a str>,
    pub histories: &'a [ScopeHistory],
    pub states: &'a stored_states::Index,
    pub lookup: &'a foreign::Lookup,
    /// The component that owns a feature row.
    pub feature_owner: &'a dyn Fn(&Value) -> Option<String>,
    /// Where the one instance of a component is.
    pub world: &'a dyn Fn(&str) -> Option<Placement3x4>,
}

/// A step this part takes its share of.
pub(super) struct Shared {
    /// The design's feature, naming this part's bodies only.
    pub restated: Value,
    /// The sketch steps of other components that draw its sketches.
    pub borrowed: BTreeSet<String>,
    /// The other parts' bodies it changes.
    pub others: BTreeSet<String>,
}

/// Why a step is not divided, and whether it merges bodies, so that no part may keep it.
pub(super) struct Declined {
    pub why: &'static str,
    pub merges: bool,
}

/// The steps that change a body of this part and a body outside it.
pub(super) fn find(part: &Part<'_>) -> BTreeMap<String, Result<Shared, Declined>> {
    // The timelines of the steps that change this part's bodies alone.
    let own: BTreeSet<&str> = part
        .states
        .feature_bodies
        .iter()
        .filter(|(_, changed)| {
            !changed.is_empty() && changed.iter().all(|id| part.bodies.contains(id.as_str()))
        })
        .filter_map(|(id, _)| part.scopes.get(id).copied())
        .collect();
    let mut stated = None;
    let mut found = BTreeMap::new();
    for row in part.features {
        let Some(id) = row.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(changed) = part.states.feature_bodies.get(id) else {
            continue;
        };
        let ours = changed.iter().filter(|b| part.bodies.contains(b.as_str()));
        let ours = ours.count();
        let kind = row
            .pointer("/definition/value/kind")
            .and_then(Value::as_str);
        if ours == 0
            || ours == changed.len()
            || matches!(
                kind,
                Some("insert_component" | "component_transfer" | "assembly_joint")
            )
            || row.get("suppressed").and_then(Value::as_bool) == Some(true)
            || row.pointer("/source_properties/rolled_back").is_some()
            || part.histories.iter().any(|h| h.rolled_back.contains(id))
        {
            continue;
        }
        let stated = stated.get_or_insert_with(|| {
            part.ir
                .design
                .features
                .iter()
                .map(|feature| (feature.id.as_str(), feature))
                .collect::<BTreeMap<_, _>>()
        });
        let feature = stated
            .get(id)
            .and_then(|feature| serde_json::to_value(feature).ok());
        let share = match feature {
            Some(feature) => share(part, &own, id, row, feature, changed),
            None => Err(UNSTATED),
        };
        let share = share.map_err(|why| Declined {
            why,
            merges: why == MERGES
                && changed.iter().any(|body| {
                    !part.bodies.contains(body.as_str())
                        && part.body_owners.contains_key(body.as_str())
                }),
        });
        found.insert(id.to_owned(), share);
    }
    found
}

/// The step `id` as this part states it, or why it can't.
fn share(
    part: &Part<'_>,
    own: &BTreeSet<&str>,
    id: &str,
    row: &Value,
    mut feature: Value,
    changed: &BTreeSet<String>,
) -> Result<Shared, &'static str> {
    // What the step does is read first: it says most about why it can't be divided.
    let operation = splittable(&feature)?;
    if !part.states.settled.contains(id) {
        return Err(OPEN);
    }
    if changed
        .iter()
        .any(|body| part.body_owners.get(body.as_str()).map(BTreeSet::len) != Some(1))
    {
        return Err(UNOWNED);
    }
    let scope = part.scopes.get(id).copied();
    if scope.is_none_or(|scope| own.len() != 1 || !own.contains(scope)) {
        return Err(ORDER);
    }
    divide(&mut feature, operation, &part.bodies, changed, &|id| {
        part.states.holders(id)
    })?;

    let mut refs = Vec::new();
    strings(&feature, &mut refs);
    if refs.iter().any(|id| {
        let holders = part.states.holders(id);
        !holders.is_empty() && side(&part.bodies, &holders) != Some(true)
    }) {
        return Err(FOREIGN);
    }

    let owner = (part.feature_owner)(row);
    let movement = |owner: Option<&str>| {
        if owner == Some(part.frame) {
            return Some(IDENTITY);
        }
        let there = owner.map_or(Some(IDENTITY), |owner| (part.world)(owner));
        part.lookup
            .movement(
                part.histories,
                part.occurrences,
                (id, id),
                (Some(part.frame), part.here),
                (owner, there),
            )
            .ok()
    };
    if has_coordinates(&feature)
        && !movement(owner.as_deref()).is_some_and(|by| poses::close(&by, &IDENTITY))
    {
        return Err(COORDINATES);
    }

    let mut borrowed = BTreeSet::new();
    let sketches = refs
        .iter()
        .filter(|id| part.rows.get(**id).is_some_and(|e| e.arena == "sketches"));
    for sketch in sketches {
        let builders: Vec<&Value> = part
            .features
            .iter()
            .filter(|row| sketched(row) == Some(*sketch))
            .collect();
        let owners: BTreeSet<Option<String>> = builders
            .iter()
            .map(|row| (part.feature_owner)(row))
            .collect();
        let (Some(there), 1) = (owners.iter().next(), owners.len()) else {
            return Err(SKETCH);
        };
        if there.as_deref() == Some(part.frame) {
            continue;
        }
        let by = movement(there.as_deref()).ok_or(SKETCH)?;
        let resolved = part.rows.get(*sketch).is_some_and(|entry| {
            entry.row.pointer("/placement/kind").and_then(Value::as_str) == Some("resolved")
                && entry.row.pointer("/placement/frame").is_some()
        });
        if !resolved && !poses::close(&by, &IDENTITY) {
            return Err(SKETCH);
        }
        borrowed.extend(
            builders
                .iter()
                .filter_map(|row| row.get("id").and_then(Value::as_str))
                .map(str::to_owned),
        );
    }
    Ok(Shared {
        restated: feature,
        borrowed,
        others: changed
            .iter()
            .filter(|body| !part.bodies.contains(body.as_str()))
            .cloned()
            .collect(),
    })
}

/// How a step's work is divided between bodies.
#[derive(Clone, Copy)]
enum Operation {
    /// A cut or an intersection with the bodies it lists.
    Boolean,
    /// A fillet or chamfer of edges.
    Edges,
    Move,
}

fn splittable(feature: &Value) -> Result<Operation, &'static str> {
    let text = |path: &str| feature.pointer(path).and_then(Value::as_str);
    match text("/definition/operation/kind") {
        Some("fillet" | "chamfer") => Ok(Operation::Edges),
        Some("transform_bodies") => match text("/definition/operation/value/mode/kind") {
            Some("move") => Ok(Operation::Move),
            _ => Err(UNSPLIT),
        },
        Some("combine") => Err(match text("/definition/operation/value/op/kind") {
            Some("join") => MERGES,
            _ => TOOL,
        }),
        _ => {
            let boolean = "/definition/operation/value/output/boolean";
            match (
                text(&format!("{boolean}/kind")),
                text(&format!("{boolean}/op/kind")),
            ) {
                (Some("apply"), Some("cut" | "intersect")) => Ok(Operation::Boolean),
                (Some("apply"), Some("join")) => Err(MERGES),
                _ => Err(UNSPLIT),
            }
        }
    }
}

/// Which side the bodies `holders` are on: `Some(true)` all this part's, `Some(false)` none
/// of them, `None` some of each, or no body at all.
fn side(ours: &BTreeSet<&str>, holders: &BTreeSet<String>) -> Option<bool> {
    let mine = holders.iter().filter(|id| ours.contains(id.as_str()));
    match (mine.count(), holders.len()) {
        (_, 0) => None,
        (0, _) => Some(false),
        (mine, all) if mine == all => Some(true),
        _ => None,
    }
}

/// Drops the other parts' bodies and edges from the step's selections.
fn divide(
    feature: &mut Value,
    operation: Operation,
    ours: &BTreeSet<&str>,
    changed: &BTreeSet<String>,
    holders: &dyn Fn(&str) -> BTreeSet<String>,
) -> Result<(), &'static str> {
    let mut picked = Picked {
        ours,
        holders,
        mine: BTreeSet::new(),
        all: BTreeSet::new(),
    };
    let value = feature
        .pointer_mut("/definition/operation/value")
        .ok_or(UNSTATED)?;
    match operation {
        Operation::Boolean => {
            if has_kind(value, &["next", "last"]) {
                return Err(EXTENT);
            }
            let targets = value
                .pointer_mut("/output/boolean/targets")
                .ok_or(TARGETS)?;
            match targets.get("kind").and_then(Value::as_str) {
                // Every body, in the part as in the source, when it changed all of this part's.
                Some("all") if ours.iter().all(|body| changed.contains(*body)) => return Ok(()),
                Some("selected") => {
                    picked.selection(targets)?;
                }
                _ => return Err(TARGETS),
            }
        }
        Operation::Move => {
            picked.selection(value.get_mut("bodies").ok_or(TARGETS)?)?;
        }
        Operation::Edges => {
            let sets = value
                .get_mut("sets")
                .and_then(Value::as_array_mut)
                .ok_or(TARGETS)?;
            let mut kept = Vec::new();
            for mut set in std::mem::take(sets) {
                let left = picked.selection(set.get_mut("edges").ok_or(RULE)?)?;
                if left == 0 {
                    continue;
                }
                // The faces a chamfer's distances are measured from, of the edges kept.
                if let Some(reference) = set.get_mut("reference").filter(|v| !v.is_null()) {
                    let mut faces = Picked {
                        ours,
                        holders,
                        mine: BTreeSet::new(),
                        all: BTreeSet::new(),
                    };
                    faces.selection(reference)?;
                }
                kept.push(set);
            }
            *sets = kept;
        }
    }
    let accounted = changed.iter().all(|body| picked.all.contains(body));
    let mine = changed
        .iter()
        .filter(|body| ours.contains(body.as_str()))
        .all(|body| picked.mine.contains(body));
    if accounted && mine {
        Ok(())
    } else {
        Err(UNPICKED)
    }
}

/// The picks of a step's selections, sorted into this part's and the others'.
struct Picked<'a> {
    ours: &'a BTreeSet<&'a str>,
    holders: &'a dyn Fn(&str) -> BTreeSet<String>,
    /// The bodies the kept picks are on.
    mine: BTreeSet<String>,
    /// The bodies all picks are on.
    all: BTreeSet<String>,
}

impl Picked<'_> {
    /// Keeps this part's picks of `selection`, and says how many there are.
    fn selection(&mut self, selection: &mut Value) -> Result<usize, &'static str> {
        let picks = selection.get_mut("picks").ok_or(UNREAD)?;
        match picks.get("kind").and_then(Value::as_str) {
            Some("named") => self.list(picks.get_mut("value").ok_or(UNREAD)?),
            Some("rule") => {
                let value = picks.get_mut("value").ok_or(UNREAD)?;
                let mut left = 0usize;
                for key in ["terms", "excluded"] {
                    let Some(terms) = value.get_mut(key).and_then(Value::as_array_mut) else {
                        continue;
                    };
                    let mut kept = Vec::new();
                    for mut term in std::mem::take(terms) {
                        if term.pointer("/rule/kind").and_then(Value::as_str) != Some("explicit") {
                            return Err(RULE);
                        }
                        let count = self.list(term.get_mut("seeds").ok_or(RULE)?)?;
                        if count > 0 {
                            if key == "terms" {
                                left = left.saturating_add(count);
                            }
                            kept.push(term);
                        }
                    }
                    *terms = kept;
                }
                if let Some(resolved) = value.get_mut("resolved").filter(|v| v.is_array()) {
                    self.list(resolved)?;
                }
                Ok(left)
            }
            _ => Err(UNREAD),
        }
    }

    fn list(&mut self, list: &mut Value) -> Result<usize, &'static str> {
        let list = list.as_array_mut().ok_or(UNREAD)?;
        let mut kept = Vec::new();
        for pick in std::mem::take(list) {
            if pick.pointer("/resolution/kind").and_then(Value::as_str) == Some("unresolved") {
                return Err(UNREAD);
            }
            let resolved = pick
                .get("resolved")
                .and_then(Value::as_array)
                .filter(|found| !found.is_empty())
                .ok_or(UNREAD)?;
            let mut bodies = BTreeSet::new();
            for entity in resolved {
                let id = entity.get("value").and_then(Value::as_str).ok_or(UNREAD)?;
                let held = (self.holders)(id);
                if held.is_empty() {
                    return Err(UNREAD);
                }
                bodies.extend(held);
            }
            let mine = side(self.ours, &bodies).ok_or(MIXED)?;
            self.all.extend(bodies.iter().cloned());
            if mine {
                self.mine.extend(bodies);
                kept.push(pick);
            }
        }
        *list = kept;
        Ok(list.len())
    }
}

/// Whether an object of one of `kinds` stands anywhere in `value`, the profile aside.
fn has_kind(value: &Value, kinds: &[&str]) -> bool {
    match value {
        Value::Object(fields) => {
            fields
                .get("kind")
                .and_then(Value::as_str)
                .is_some_and(|kind| kinds.contains(&kind))
                || fields
                    .iter()
                    .any(|(key, value)| key != "profile" && has_kind(value, kinds))
        }
        Value::Array(values) => values.iter().any(|value| has_kind(value, kinds)),
        _ => false,
    }
}

/// Whether `value` states a point, direction, or frame of its own. A profile moves with its
/// sketch; a pick's names and cached geometry state nothing the step is built from.
fn has_coordinates(value: &Value) -> bool {
    match value {
        Value::Object(fields) => {
            ["x", "y", "z"]
                .iter()
                .all(|key| fields.get(*key).is_some_and(Value::is_number))
                || fields.iter().any(|(key, value)| {
                    !matches!(
                        key.as_str(),
                        "profile" | "native" | "witness" | "native_options" | "source_settings"
                    ) && has_coordinates(value)
                })
        }
        Value::Array(values) => {
            (values.len() >= 3 && values.iter().all(Value::is_number))
                || values.iter().any(has_coordinates)
        }
        _ => false,
    }
}
