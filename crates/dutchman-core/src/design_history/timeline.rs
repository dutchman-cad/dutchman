//! The order of the history: one scope, one root timeline, nested timelines and groups flattened.
#[allow(dead_code)]
pub(crate) mod scoped;

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::json::{kind, member, payload, rows, text};

/// How deep timelines nest before the projection declines.
const MAX_DEPTH: usize = 16;

/// The features of the history in order.
pub(super) struct Order {
    pub members: Vec<String>,
    /// The members the source rolled back: the one the rollback names and every later one.
    pub rolled_back: BTreeSet<String>,
}

pub(super) fn order(design: &Value) -> Result<Order, String> {
    let scopes: Vec<&Value> = rows(design, "scopes").collect();
    let [scope] = scopes.as_slice() else {
        return Err(format!(
            "the design states {} scopes and only one is projected",
            scopes.len()
        ));
    };
    if scope.get("active_configuration").is_some() {
        return Err(
            "the scope has an active configuration, whose overrides are not projected yet"
                .to_owned(),
        );
    }
    let roots = scope
        .get("roots")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let [root] = roots else {
        return Err(format!(
            "the scope has {} root containers and only one timeline is projected",
            roots.len()
        ));
    };
    let containers: BTreeMap<&str, &Value> = rows(design, "containers")
        .filter_map(|container| Some((text(payload(container), "id")?, container)))
        .collect();
    let root_id = root.as_str().ok_or("the scope's root is not an id")?;
    let mut flat = Flat {
        sketches: rows(design, "features")
            .filter(|feature| {
                let operation = feature.get("definition").and_then(|d| d.get("operation"));
                matches!(operation.and_then(kind), Some("sketch" | "spatial_sketch"))
            })
            .filter_map(|feature| text(feature, "id").map(str::to_owned))
            .collect(),
        ..Flat::default()
    };
    let rollback = timeline(&containers, root_id, 0, &mut flat)?;
    let mut rolled_back = BTreeSet::new();
    if let Some(start) = rollback {
        rolled_back.extend(flat.members.iter().skip(start).cloned());
    }
    Ok(Order {
        members: flat.members,
        rolled_back,
    })
}

#[derive(Default)]
struct Flat {
    members: Vec<String>,
    /// The features that only own a sketch, which is all a group may hold.
    sketches: BTreeSet<String>,
    seen: BTreeSet<String>,
    containers: BTreeSet<String>,
}

/// Whether a container is a group: an unordered container of independent members, each with
/// its own result. The Fusion decoder holds the owners of sketches that no timeline item
/// places in one, as the first member of the timeline.
fn is_group(container: Option<&Value>) -> bool {
    container.is_some_and(|container| {
        kind(container) == Some("unordered") && text(payload(container), "kind") == Some("group")
    })
}

/// Flattens a group inside a timeline: its features take its place in the history, in the
/// order the wire form lists them (id order, as a group states no order). Only a group of
/// sketch owners is projected: a sketch builds nothing another sketch reads, so their order
/// changes no result. A group of other features could depend on an order it does not state.
fn group(containers: &BTreeMap<&str, &Value>, id: &str, flat: &mut Flat) -> Result<(), String> {
    if !flat.containers.insert(id.to_owned()) {
        return Err(format!("the group {id} is repeated"));
    }
    let members = containers
        .get(id)
        .map(|container| payload(container))
        .and_then(|body| body.get("members"))
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for entry in members {
        let (what, target) =
            member(entry).ok_or_else(|| format!("a member of {id} is malformed"))?;
        if what != "feature" {
            return Err(format!(
                "a member of the group {id} is a {what}, and only features in a group are projected"
            ));
        }
        if !flat.sketches.contains(target) {
            return Err(format!(
                "the group {id} holds {target}, which is not a sketch, and only a group of sketches is projected"
            ));
        }
        if !flat.seen.insert(target.to_owned()) {
            return Err(format!("the feature {target} appears twice in the history"));
        }
        flat.members.push(target.to_owned());
    }
    Ok(())
}

/// Flattens a timeline. The result is the position the root's rollback names, when it names
/// one.
fn timeline(
    containers: &BTreeMap<&str, &Value>,
    id: &str,
    depth: usize,
    flat: &mut Flat,
) -> Result<Option<usize>, String> {
    if depth > MAX_DEPTH {
        return Err("the timelines nest too deeply".to_owned());
    }
    if !flat.containers.insert(id.to_owned()) {
        return Err(format!("the timeline {id} is repeated or cyclic"));
    }
    let container = containers
        .get(id)
        .ok_or_else(|| format!("the container {id} is not stated"))?;
    let body = payload(container);
    if kind(container) != Some("ordered") || text(body, "kind") != Some("timeline") {
        return Err(format!(
            "the container {id} is not a timeline, and only timelines are projected"
        ));
    }
    let members = body
        .get("members")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let mut local = BTreeMap::new();
    for entry in members {
        let (what, target) =
            member(entry).ok_or_else(|| format!("a member of {id} is malformed"))?;
        let position = flat.members.len();
        local.insert((what.to_owned(), target.to_owned()), position);
        match what {
            "feature" => {
                if !flat.seen.insert(target.to_owned()) {
                    return Err(format!("the feature {target} appears twice in the history"));
                }
                flat.members.push(target.to_owned());
            }
            "container" if is_group(containers.get(target).copied()) => {
                group(containers, target, flat)?;
            }
            "container" => {
                if timeline(containers, target, depth + 1, flat)?.is_some() {
                    return Err(format!("the nested timeline {target} is rolled back"));
                }
            }
            other => return Err(format!("a member of {id} is a {other}")),
        }
    }
    let Some(rollback) = body.get("rollback") else {
        return Ok(None);
    };
    match kind(rollback) {
        Some("end") => Ok(None),
        Some("before") => {
            let (what, target) = member(payload(rollback)).ok_or("the rollback names no member")?;
            let at = local
                .get(&(what.to_owned(), target.to_owned()))
                .copied()
                .ok_or("the rollback names a member that is not in the timeline")?;
            if depth > 0 {
                Err("a nested timeline is rolled back".to_owned())
            } else {
                Ok(Some(at))
            }
        }
        _ => Err(format!("the rollback of {id} is malformed")),
    }
}
