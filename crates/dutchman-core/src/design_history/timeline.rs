//! The order of the history: one scope, one root timeline, nested timelines flattened.
pub(crate) mod scoped;

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::json::{kind, member, payload, rows, text};

/// How deep timelines nest before the projection declines.
const MAX_DEPTH: usize = 16;

/// The features of the history in order.
pub(super) struct Order {
    /// Every scope's members, scope after scope in the order the design states the scopes.
    pub members: Vec<String>,
    /// The members the source rolled back: the one the rollback names and every later one.
    pub rolled_back: BTreeSet<String>,
    /// Each scope's own history, in the order the design states the scopes.
    pub scopes: Vec<ScopeOrder>,
}

/// The history of one scope.
pub(super) struct ScopeOrder {
    /// The product definition whose design the scope is.
    pub definition: String,
    pub members: Vec<String>,
    pub rolled_back: BTreeSet<String>,
}

/// The order of every scope's history. A design of several scopes, one per product
/// definition, states each component's own history; a scope with no root container has none.
pub(super) fn order(design: &Value) -> Result<Order, String> {
    let scopes: Vec<&Value> = rows(design, "scopes").collect();
    if scopes.is_empty() {
        return Err("the design states no scope".to_owned());
    }
    let configurations: Vec<&Value> = rows(design, "configurations").collect();
    let containers: BTreeMap<&str, &Value> = rows(design, "containers")
        .filter_map(|container| Some((text(payload(container), "id")?, container)))
        .collect();
    let several = scopes.len() > 1;
    let mut flat = Flat::default();
    let mut order = Order {
        members: Vec::new(),
        rolled_back: BTreeSet::new(),
        scopes: Vec::new(),
    };
    for scope in scopes {
        if let Some(reason) = super::configuration::overridden(&configurations, scope) {
            return Err(reason);
        }
        let definition = text(scope, "definition").unwrap_or_default().to_owned();
        let roots = scope
            .get("roots")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let first = flat.members.len();
        let mut rolled_back = BTreeSet::new();
        match roots {
            [] if several => {}
            [root] => {
                let root_id = root.as_str().ok_or("the scope's root is not an id")?;
                if let Some(start) = timeline(&containers, root_id, 0, &mut flat)? {
                    rolled_back.extend(flat.members.iter().skip(first + start).cloned());
                }
            }
            _ => {
                return Err(format!(
                    "the scope has {} root containers and only one timeline is projected",
                    roots.len()
                ));
            }
        }
        order.rolled_back.extend(rolled_back.iter().cloned());
        order.scopes.push(ScopeOrder {
            definition,
            members: flat.members.get(first..).unwrap_or_default().to_vec(),
            rolled_back,
        });
    }
    order.members = flat.members;
    Ok(order)
}

#[derive(Default)]
struct Flat {
    members: Vec<String>,
    seen: BTreeSet<String>,
    containers: BTreeSet<String>,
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
    // A source that states no order among its features (Fusion's sketch-only designs keep their
    // sketches in a group) is read in the order the group lists them. Only a root group is: a
    // group nested in a timeline would put its members at an order the source does not state.
    if depth == 0 && kind(container) == Some("unordered") && text(body, "kind") == Some("group") {
        for entry in body
            .get("members")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
        {
            match member(entry) {
                Some(("feature", target)) => {
                    if !flat.seen.insert(target.to_owned()) {
                        return Err(format!("the feature {target} appears twice in the history"));
                    }
                    flat.members.push(target.to_owned());
                }
                _ => return Err(format!("a member of the group {id} is not a feature")),
            }
        }
        return Ok(None);
    }
    // A body container (a FreeCAD PartDesign body) is an ordered history like a timeline whose
    // solid features all build one body.
    if kind(container) != Some("ordered")
        || !matches!(text(body, "kind"), Some("timeline" | "body"))
    {
        return Err(format!(
            "the container {id} is not a timeline or a body, and only those are projected"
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
