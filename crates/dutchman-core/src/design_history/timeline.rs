//! The order of the history: one root timeline per scope, nested timelines flattened.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::json::{kind, member, payload, rows, text};

/// How deep timelines nest before the projection declines.
const MAX_DEPTH: usize = 16;

/// The features of the history in order.
pub(super) struct Order {
    pub members: Vec<String>,
    pub owners: BTreeMap<String, String>,
    /// The members the source rolled back: the one the rollback names and every later one.
    pub rolled_back: BTreeSet<String>,
}

pub(super) fn order(design: &Value) -> Result<Order, String> {
    let mut combined = Order {
        members: Vec::new(),
        rolled_back: BTreeSet::new(),
        owners: BTreeMap::new(),
    };
    for scope in rows(design, "scopes") {
        let definition = text(scope, "definition").ok_or("a scope has no definition")?;
        let ordered =
            scope_order(design, scope).map_err(|reason| format!("scope {definition}: {reason}"))?;
        for id in ordered.members {
            if combined
                .owners
                .insert(id.clone(), definition.to_owned())
                .is_some()
            {
                return Err(format!(
                    "scope {definition}: feature {id} belongs to more than one timeline"
                ));
            }
            combined.members.push(id);
        }
        combined.rolled_back.extend(ordered.rolled_back);
    }
    Ok(combined)
}

fn scope_order(design: &Value, scope: &Value) -> Result<Order, String> {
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
    if roots.is_empty() {
        return Err(format!(
            "the scope has {} root containers and no history is stated",
            roots.len()
        ));
    }
    let containers: BTreeMap<&str, &Value> = rows(design, "containers")
        .filter_map(|container| Some((text(payload(container), "id")?, container)))
        .collect();
    let mut flat = Flat::default();
    let mut rolled_back = BTreeSet::new();
    let mut ordered = false;
    for root in roots {
        let root_id = root.as_str().ok_or("the scope's root is not an id")?;
        let container = containers
            .get(root_id)
            .ok_or("a root container is not stated")?;
        if kind(container) == Some("unordered") && text(payload(container), "kind") == Some("group")
        {
            // Independent sketches have no regeneration order. Only sketch operations
            // can be emitted here: never invent a build order for solid features.
            for entry in rows(payload(container), "members") {
                let (what, id) = member(entry).ok_or("a group member is malformed")?;
                let feature = rows(design, "features").find(|row| text(row, "id") == Some(id));
                if what != "feature" || feature.and_then(super::sketch_of).is_none() {
                    return Err(
                        "an unordered group holds a member other than an independent planar sketch"
                            .to_owned(),
                    );
                }
                if flat.members.iter().any(|seen| seen == id) {
                    return Err(format!("the feature {id} appears twice in the history"));
                }
                flat.members.push(id.to_owned());
            }
        } else {
            if ordered {
                return Err("the scope has more than one ordered root timeline".to_owned());
            }
            ordered = true;
            let rollback = timeline(&containers, root_id, 0, &mut flat)?;
            if let Some(start) = rollback {
                rolled_back.extend(flat.members.iter().skip(start).cloned());
            }
        }
    }
    Ok(Order {
        owners: BTreeMap::new(),
        members: flat.members,
        rolled_back,
    })
}

#[derive(Default)]
struct Flat {
    members: Vec<String>,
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
                if flat.members.iter().any(|seen| seen == target) {
                    return Err(format!("the feature {target} appears twice in the history"));
                }
                flat.members.push(target.to_owned());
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
