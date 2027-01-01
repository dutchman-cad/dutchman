//! Bodies that were moved into another component after some steps had built them.
//!
//! The step that moves a body states what it took and what it left in the other component. The
//! steps before it belong to the component the body came from, which has nothing left to build
//! with them. Where the source shows that the body was moved and not copied, which steps built
//! it, and that they built nothing else that is still there, those steps go with the body.
//!
//! Every other case keeps the body as the solid the source stores, with the reason.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::shared_bodies::Finals;
use super::visiting::has_coordinates;
use super::{consumed, poses, strings};
use crate::design_history::moved_body::{picked_body, source_picks, within_design, Moved};
use crate::design_history::states::StateIndex;
use crate::design_history::ScopeHistory;
use crate::placement::{rigid, IDENTITY};

const UNRESOLVED: &str = "the file doesn't show which body was moved";
const UNEVEN: &str = "the file doesn't show which moved body became which";
const REPEATED: &str = "the body was moved or copied more than once";
const UNSHOWN: &str = "the stored states don't show whether the body was moved or copied";
const UNFOLLOWED: &str = "the file doesn't show what became of the body after the move";
const SEVERAL_PARTS: &str = "the moved body is in several parts";
const UNPLACED: &str = "the file doesn't state where the move put the body";
const RESHAPED: &str = "the move scaled or mirrored the body";
const ELSEWHERE: &str = "the body was moved into a component that stands elsewhere, and a step before the move can't be carried there yet";
const LEFT_BEHIND: &str = "a step before the move also changes a body that was not moved";
const USED: &str = "a step that stays behind uses the body or a step that built it";
const WITH_OTHERS: &str =
    "a step after the move changes the body together with a body of another part";
const UNSHOWN_STEP: &str = "the stored states don't show what a step that uses the body does to it";
const OTHER_TIMELINE: &str = "steps of another timeline change the body too";
const UNPROVEN: &str =
    "the stored states don't show everything that a step before the move changes";
const NO_STEPS: &str = "the file doesn't show which steps built the body";

/// Why no part holds a step of a move that was followed.
const NOT_REBUILT: &str = "the steps before the move could not be rebuilt there";

/// A move whose steps go with the body.
#[derive(Clone, Debug)]
pub(super) struct Move {
    /// The step that moves the bodies.
    pub paste: String,
    /// The definition that holds them now.
    pub part: String,
    /// The component of the step that made the bodies: the one the move took them from.
    pub home: String,
    pub moved: Moved,
    /// Every identity of the moved bodies, and of the bodies used up in building them.
    pub bodies: BTreeSet<String>,
    /// The steps that built them, in timeline order.
    pub steps: Vec<String>,
}

/// What a document shows of its moved bodies.
#[derive(Clone, Debug, Default)]
pub(super) struct Moves {
    pub found: Vec<Move>,
    /// The moves that stay a solid, and why. A copy is not one of them.
    pub refused: BTreeMap<String, &'static str>,
    /// Why the body of a step before a move is in no part with its steps, by step.
    pub steps: BTreeMap<String, String>,
}

/// What the stored states say of the steps.
pub(super) struct Shown<'a, 'ir> {
    pub stored: &'a StateIndex<'ir>,
    /// The bodies that are one body in different states.
    pub shared: &'a Finals<'ir>,
    pub feature_bodies: &'a BTreeMap<String, BTreeSet<String>>,
    pub settled: &'a BTreeSet<String>,
    /// The bodies right after the first step of a timeline.
    pub opened: &'a BTreeMap<String, BTreeSet<String>>,
    /// The bodies whose geometry reaches a record.
    pub holders: &'a dyn Fn(&str) -> BTreeSet<String>,
}

impl Shown<'_, '_> {
    fn changed(&self, step: &str) -> BTreeSet<&str> {
        [self.feature_bodies.get(step), self.opened.get(step)]
            .into_iter()
            .flatten()
            .flatten()
            .map(String::as_str)
            .collect()
    }

    /// Every identity of `bodies`, themselves included.
    fn identities(&self, bodies: &BTreeSet<String>) -> BTreeSet<String> {
        bodies
            .iter()
            .flat_map(|body| self.shared.together(body))
            .chain(bodies.iter().cloned())
            .collect()
    }
}

/// A step that brings in bodies of another component.
struct Paste<'a> {
    id: &'a str,
    link: &'a Link,
    history: usize,
    at: usize,
    to: BTreeSet<String>,
    from: Result<BTreeSet<String>, &'static str>,
    /// Every identity of both.
    all: BTreeSet<String>,
}

/// The bodies the picks of `row` take, `count` of them.
fn sources(row: &Value, count: usize) -> Result<BTreeSet<String>, &'static str> {
    let picks = row
        .get("operation")
        .and_then(source_picks)
        .filter(|picks| !picks.is_empty())
        .ok_or(UNRESOLVED)?;
    let from: BTreeSet<String> = picks
        .iter()
        .map(|pick| picked_body(pick).map(str::to_owned))
        .collect::<Option<_>>()
        .ok_or(UNRESOLVED)?;
    if from.len() != picks.len() || from.len() != count {
        return Err(UNEVEN);
    }
    Ok(from)
}

/// The moves of the active steps of `ir`.
pub(super) fn find(ir: &CadIr, histories: &[ScopeHistory], shown: &Shown<'_, '_>) -> Moves {
    let mut out = Moves::default();
    let pastes = pastes(ir, histories, shown);
    if pastes.is_empty() {
        return out;
    }
    let rows: BTreeMap<&str, Option<Value>> = ir
        .design
        .features
        .iter()
        .map(|feature| {
            (
                feature.id.as_str(),
                serde_json::to_value(&feature.definition).ok(),
            )
        })
        .collect();
    for paste in &pastes {
        let found = follow(ir, histories, shown, &pastes, paste, &rows);
        let reason = match found {
            // The body it was copied from keeps its steps.
            Ok(None) => continue,
            Ok(Some(found)) => {
                for step in &found.steps {
                    out.steps.insert(step.clone(), stays(NOT_REBUILT));
                }
                out.found.push(found);
                continue;
            }
            Err(reason) => reason,
        };
        out.refused.insert(paste.id.to_owned(), reason);
        let Ok(from) = &paste.from else {
            continue;
        };
        let from = shown.identities(from);
        let before = histories
            .get(paste.history)
            .into_iter()
            .flat_map(|history| history.members.iter().take(paste.at));
        for step in before {
            if shown.changed(step).iter().any(|body| from.contains(*body)) {
                out.steps.insert(step.clone(), stays(reason));
            }
        }
    }
    out
}

fn stays(why: &str) -> String {
    format!("its body was moved into another component: {why}")
}

fn pastes<'a>(ir: &'a CadIr, histories: &[ScopeHistory], shown: &Shown<'_, '_>) -> Vec<Paste<'a>> {
    let mut out = Vec::new();
    for feature in &ir.design.features {
        let FeatureOperation::Stored {
            bodies: Some(bodies),
            origin: StoredOrigin::Linked(link),
            ..
        } = &feature.definition.operation
        else {
            continue;
        };
        let id = feature.id.as_str();
        if bodies.is_empty() || feature.suppressed == Some(Dimension::Literal(true)) {
            continue;
        }
        let place = histories.iter().enumerate().find_map(|(history, found)| {
            let at = found.members.iter().position(|member| member == id)?;
            (!found.rolled_back.contains(id)).then_some((history, at))
        });
        let (Some((history, at)), Ok(row)) = (place, serde_json::to_value(&feature.definition))
        else {
            continue;
        };
        if !row
            .get("operation")
            .is_some_and(|operation| within_design(ir, id, operation))
        {
            continue;
        }
        let to: BTreeSet<String> = bodies.iter().map(|body| body.as_str().to_owned()).collect();
        let from = sources(&row, to.len());
        let mut all = shown.identities(&to);
        if let Ok(from) = &from {
            all.extend(shown.identities(from));
        }
        out.push(Paste {
            id,
            link,
            history,
            at,
            to,
            from,
            all,
        });
    }
    out
}

/// The move `paste` is, with the steps that go with its bodies. `None` for a copy, and for
/// a body whose steps are in the same component.
fn follow(
    ir: &CadIr,
    histories: &[ScopeHistory],
    shown: &Shown<'_, '_>,
    pastes: &[Paste<'_>],
    paste: &Paste<'_>,
    rows: &BTreeMap<&str, Option<Value>>,
) -> Result<Option<Move>, &'static str> {
    let from = paste.from.clone()?;
    match shown.stored.replaced(paste.id, &from, &paste.to) {
        Some(true) => {}
        Some(false) => return Ok(None),
        None => return Err(UNSHOWN),
    }
    if pastes
        .iter()
        .any(|other| other.id != paste.id && !other.all.is_disjoint(&paste.all))
    {
        return Err(REPEATED);
    }
    let mut ends: BTreeSet<String> = BTreeSet::new();
    for body in &paste.to {
        let end = shown.shared.of(body);
        if end.is_empty() {
            return Err(UNFOLLOWED);
        }
        ends.extend(end);
    }
    let (part, part_bodies) = {
        let mut parts = ir
            .model
            .product_definitions
            .iter()
            .filter(|part| part.bodies.iter().any(|body| ends.contains(body.as_str())));
        let part = parts.next().ok_or(UNFOLLOWED)?;
        if parts.next().is_some() {
            return Err(SEVERAL_PARTS);
        }
        if !ends
            .iter()
            .all(|end| part.bodies.iter().any(|body| body.as_str() == end))
        {
            return Err(UNFOLLOWED);
        }
        let bodies: BTreeSet<&str> = part.bodies.iter().map(|body| body.as_str()).collect();
        (part.id.as_str().to_owned(), bodies)
    };
    let history = histories.get(paste.history).ok_or(NO_STEPS)?;
    let features: BTreeMap<&str, &Feature> = ir
        .design
        .features
        .iter()
        .map(|feature| (feature.id.as_str(), feature))
        .collect();
    let owner = |step: &str| {
        features
            .get(step)
            .and_then(|feature| feature.component.as_ref())
            .map_or(history.definition.as_str(), |id| id.as_str())
    };
    let in_part = |step: &str| {
        let owner = owner(step);
        part == owner || part.strip_suffix("/stored-frame") == Some(owner)
    };
    // The steps that worked on the body itself before the move.
    let built: Vec<&str> = history
        .members
        .iter()
        .take(paste.at)
        .map(String::as_str)
        .filter(|step| {
            shown
                .changed(step)
                .iter()
                .any(|body| paste.all.contains(*body))
        })
        .collect();
    // A body that its own component takes again is no move: its steps are there already.
    if !built.is_empty() && built.iter().all(|step| in_part(step)) {
        return Ok(None);
    }
    let transform = paste.link.transform.ok_or(UNPLACED)?;
    let scaled = paste
        .link
        .scale
        .is_some_and(|scale| (scale.get() - 1.0).abs() > f64::EPSILON);
    let by = match rigid(&transform.affine_rows()) {
        Ok((by, false)) if !scaled => by,
        _ => return Err(RESHAPED),
    };
    let by = if poses::close(&by, &IDENTITY) {
        IDENTITY
    } else {
        by
    };

    let finals: BTreeSet<&str> = ir.geometry.bodies.iter().map(|b| b.id.as_str()).collect();
    let before: Vec<&String> = history.members.iter().take(paste.at).collect();
    let mut bodies = paste.all.clone();
    let mut steps: BTreeSet<&str> = BTreeSet::new();
    // A body used up in building the moved one brings its own steps.
    loop {
        let known = (bodies.len(), steps.len());
        for step in &before {
            let changed = shown.changed(step);
            if changed.iter().any(|body| bodies.contains(*body)) {
                steps.insert(step.as_str());
                bodies.extend(changed.into_iter().map(str::to_owned));
            }
        }
        if (bodies.len(), steps.len()) == known {
            break;
        }
    }
    if bodies
        .iter()
        .any(|body| finals.contains(body.as_str()) && !ends.contains(body))
    {
        return Err(LEFT_BEHIND);
    }
    let home = built.first().map(|step| owner(step)).ok_or(NO_STEPS)?;
    if steps
        .iter()
        .any(|step| !shown.settled.contains(*step) && !shown.opened.contains_key(*step))
    {
        return Err(UNPROVEN);
    }
    // Elsewhere, a step goes along only when all it states of its place is a sketch, plane, axis,
    // or point of the component the map is stated for.
    if by != IDENTITY {
        for step in &steps {
            let feature = features.get(step).ok_or(ELSEWHERE)?;
            let carried = matches!(
                feature.definition.operation,
                FeatureOperation::Extrude(_)
                    | FeatureOperation::Fillet(_)
                    | FeatureOperation::Chamfer(_)
            );
            let row = rows.get(step).and_then(Option::as_ref).ok_or(ELSEWHERE)?;
            if !carried || owner(step) != home || has_coordinates(row) {
                return Err(ELSEWHERE);
            }
        }
    }
    // Everything else that works on the body, or on one it was built with.
    let later: BTreeSet<&str> = history
        .members
        .iter()
        .skip(paste.at)
        .map(String::as_str)
        .collect();
    let rolled_back = |id: &str| {
        histories
            .iter()
            .any(|history| history.rolled_back.contains(id))
    };
    // The sketches that such a step draws itself go with it.
    let sketches: BTreeSet<&str> = ir
        .design
        .sketches
        .iter()
        .filter(|sketch| steps.contains(sketch.owner.as_str()))
        .map(|sketch| sketch.id.as_str())
        .collect();
    for feature in &ir.design.features {
        let id = feature.id.as_str();
        if id == paste.id
            || steps.contains(id)
            || feature.suppressed == Some(Dimension::Literal(true))
            || rolled_back(id)
        {
            continue;
        }
        let after = later.contains(id);
        let changed = shown.changed(id);
        if changed.is_empty() {
            // After the move, a step of the new component is in the part with the body.
            if consumed::changes_none(feature) || (after && in_part(id)) {
                continue;
            }
        } else {
            // What works only on bodies of the part, after the move, is for the part to rebuild.
            let on_part = |body: &&str| part_bodies.contains(*body) || bodies.contains(*body);
            if after && changed.iter().all(on_part) {
                continue;
            }
            if changed.iter().any(|body| bodies.contains(*body)) {
                return Err(if after { WITH_OTHERS } else { OTHER_TIMELINE });
            }
        }
        let row = rows.get(id).and_then(Option::as_ref).ok_or(USED)?;
        let mut named = Vec::new();
        strings(row, &mut named);
        let uses = named.iter().any(|name| {
            steps.contains(*name)
                || sketches.contains(*name)
                || (shown.holders)(name)
                    .iter()
                    .any(|body| bodies.contains(body))
        });
        if uses {
            return Err(if changed.is_empty() {
                UNSHOWN_STEP
            } else {
                USED
            });
        }
    }
    Ok(Some(Move {
        paste: paste.id.to_owned(),
        home: home.to_owned(),
        part,
        moved: Moved {
            from,
            to: paste.to.clone(),
            all: bodies.clone(),
            by,
        },
        steps: before
            .into_iter()
            .filter(|step| steps.contains(step.as_str()))
            .cloned()
            .collect(),
        bodies,
    }))
}
