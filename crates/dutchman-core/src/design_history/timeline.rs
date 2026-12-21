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
    /// Every scope's members, scope after scope in the order the design states the scopes.
    pub members: Vec<String>,
    pub refusals: BTreeMap<String, String>,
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

// Sketch owners and explicit structural nodes build no body geometry. Their
// relative order beside the body timeline does not imply a modeling recipe.
pub(super) fn independent_group_feature(feature: &Value) -> bool {
    let Some(operation) = feature.pointer("/definition/operation") else {
        return false;
    };
    matches!(kind(operation), Some("sketch" | "spatial_sketch"))
        || (kind(operation) == Some("native")
            && text(payload(operation), "kind").and_then(|name| name.rsplit(':').next())
                == Some("tree_node"))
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
    let mut flat = Flat {
        sketches: rows(design, "features")
            .filter(|feature| independent_group_feature(feature))
            .filter_map(|feature| text(feature, "id").map(str::to_owned))
            .collect(),
        ..Flat::default()
    };
    let mut order = Order {
        members: Vec::new(),
        refusals: BTreeMap::new(),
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
            // One timeline beside root groups of sketch owners (Creo states its sections no
            // feature lists as a group beside the feature timeline). The timeline comes first;
            // a group of sketches builds nothing another sketch reads, so its place after the
            // timeline changes no result.
            [_, _, ..] => {
                let ids = roots
                    .iter()
                    .map(|root| root.as_str().ok_or("the scope's root is not an id"))
                    .collect::<Result<Vec<_>, _>>()?;
                let (groups, timelines): (Vec<&str>, Vec<&str>) = ids
                    .into_iter()
                    .partition(|id| is_group(containers.get(id).copied()));
                let features: BTreeMap<&str, &Value> = rows(design, "features")
                    .filter_map(|feature| Some((text(feature, "id")?, feature)))
                    .collect();
                let mut modelling = Vec::new();
                for id in &timelines {
                    if !side_root(&containers, &features, id, 0, &mut BTreeSet::new())? {
                        modelling.push(*id);
                    }
                }
                if modelling.len() > 1 {
                    if let Some(ordered) =
                        independent_body_roots(design, &containers, &features, &timelines)
                    {
                        for id in ordered {
                            let start = flat.members.len();
                            if let Some(rollback) = timeline(&containers, id, 0, &mut flat)? {
                                rolled_back
                                    .extend(flat.members.iter().skip(start + rollback).cloned());
                            }
                        }
                        for id in groups {
                            group(&containers, id, &mut flat)?;
                        }
                        order.rolled_back.extend(rolled_back.iter().cloned());
                        order.scopes.push(ScopeOrder {
                            definition,
                            members: flat.members.get(first..).unwrap_or_default().to_vec(),
                            rolled_back,
                        });
                        continue;
                    }
                }
                let only = match modelling.as_slice() {
                    [only] => *only,
                    [] => *timelines.first().ok_or_else(|| format!(
                        "the scope has {} root containers and only one timeline is projected",
                        roots.len()
                    ))?,
                    [_, extra, ..] => return Err(format!(
                        "the extra root {extra} carries body-producing or unsupported features; multiple modeling timelines are not supported yet"
                    )),
                };
                if let Some(start) = timeline(&containers, only, 0, &mut flat)? {
                    rolled_back.extend(flat.members.iter().skip(first + start).cloned());
                }
                for id in timelines.into_iter().filter(|id| *id != only) {
                    if timeline(&containers, id, 0, &mut flat)?.is_some() {
                        return Err(format!("the side root {id} is rolled back"));
                    }
                }
                for id in groups {
                    group(&containers, id, &mut flat)?;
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
    order.refusals = flat.refusals;
    Ok(order)
}

/// Separate roots may be combined when they only create new bodies. Every
/// cross-root reference orders its producer first; modifications still need one
/// source timeline, since arbitrary interleaving could change their result.
fn independent_body_roots<'a>(
    design: &Value,
    containers: &BTreeMap<&str, &Value>,
    features: &BTreeMap<&str, &Value>,
    roots: &[&'a str],
) -> Option<Vec<&'a str>> {
    if roots.len() > 1_000 || features.len() > 10_000 {
        return None;
    }
    let mut members = Vec::new();
    let mut owners = BTreeMap::new();
    for (index, root) in roots.iter().enumerate() {
        let mut flat = Flat {
            sketches: features
                .iter()
                .filter(|(_, feature)| independent_group_feature(feature))
                .map(|(id, _)| (*id).to_owned())
                .collect(),
            ..Flat::default()
        };
        timeline(containers, root, 0, &mut flat).ok()?;
        if !flat.refusals.is_empty() {
            return None;
        }
        for id in &flat.members {
            if owners.insert(id.clone(), index).is_some() {
                return None;
            }
            let operation = features
                .get(id.as_str())?
                .pointer("/definition/operation")?;
            let supported = match kind(operation)? {
                "sketch" | "datum" => true,
                "extrude" | "primitive" => {
                    operation.pointer("/value/output/boolean/kind")?.as_str()? == "new_body"
                }
                "stored" => {
                    let value = payload(operation);
                    // A linked construction plane carries no body or mesh.
                    value.pointer("/origin/kind")?.as_str()? == "linked"
                        && ["bodies", "tessellations"].iter().all(|key| {
                            value
                                .get(*key)
                                .is_none_or(|value| value.as_array().is_some_and(Vec::is_empty))
                        })
                }
                _ => independent_group_feature(features.get(id.as_str())?),
            };
            if !supported {
                return None;
            }
        }
        members.push(flat.members);
    }
    // Sketch references name their sketch/entity, rather than its owner feature.
    for arena in ["sketches", "sketch_entities"] {
        for row in rows(design, arena) {
            let id = text(row, "id")?;
            let owner = text(
                row,
                if arena == "sketches" {
                    "owner"
                } else {
                    "sketch"
                },
            )?;
            if let Some(index) = owners.get(owner).copied() {
                owners.insert(id.to_owned(), index);
            }
        }
    }
    let mut dependencies = vec![BTreeSet::new(); roots.len()];
    for (index, ids) in members.iter().enumerate() {
        for id in ids {
            let mut references = Vec::new();
            crate::assembly::strings(features.get(id.as_str())?, &mut references);
            for reference in references {
                if let Some(producer) = owners.get(reference).filter(|producer| **producer != index)
                {
                    dependencies.get_mut(index)?.insert(*producer);
                }
            }
        }
    }
    for arena in ["sketches", "sketch_entities"] {
        for row in rows(design, arena) {
            let Some(index) = text(row, "id").and_then(|id| owners.get(id)).copied() else {
                continue;
            };
            let mut references = Vec::new();
            crate::assembly::strings(row, &mut references);
            for reference in references {
                if let Some(producer) = owners.get(reference).filter(|producer| **producer != index)
                {
                    dependencies.get_mut(index)?.insert(*producer);
                }
            }
        }
    }
    let mut done = BTreeSet::new();
    let mut ordered = Vec::new();
    while done.len() < roots.len() {
        let next = dependencies
            .iter()
            .enumerate()
            .position(|(index, needed)| !done.contains(&index) && needed.is_subset(&done))?;
        done.insert(next);
        ordered.push(*roots.get(next)?);
    }
    Some(ordered)
}

/// Prove that a second ordered root cannot change the folded model. Unknown operations
/// remain modeling candidates; display names never establish that a root is harmless.
fn side_root(
    containers: &BTreeMap<&str, &Value>,
    features: &BTreeMap<&str, &Value>,
    id: &str,
    depth: usize,
    seen: &mut BTreeSet<String>,
) -> Result<bool, String> {
    if depth > MAX_DEPTH || !seen.insert(id.to_owned()) {
        return Err(format!(
            "the side root container {id} is repeated, cyclic, or nested too deeply"
        ));
    }
    let container = containers
        .get(id)
        .ok_or_else(|| format!("the container {id} is not stated"))?;
    let mut independent = true;
    for entry in rows(payload(container), "members") {
        let (what, target) =
            member(entry).ok_or_else(|| format!("a member of {id} is malformed"))?;
        independent &= match what {
            "container" => side_root(containers, features, target, depth + 1, seen)?,
            "feature" => features.get(target).is_some_and(|feature| {
                let operation = feature.pointer("/definition/operation");
                independent_group_feature(feature)
                    || operation.is_some_and(|operation| {
                        kind(operation) == Some("datum")
                            || (kind(operation) == Some("sheet_metal")
                                && kind(payload(operation).get("kind").unwrap_or(&Value::Null))
                                    == Some("flat_pattern"))
                    })
            }),
            _ => false,
        };
    }
    Ok(independent)
}

#[derive(Default)]
struct Flat {
    refusals: BTreeMap<String, String>,
    members: Vec<String>,
    /// Independent sketch owners and structural nodes a group may hold.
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
    // Refuse the whole unordered group at its boundary, not the ordered prefix.
    // Even independent members cannot be replayed ahead of an unknown group member.
    let unsupported = members.iter().any(|entry| {
        member(entry)
            .is_some_and(|(what, target)| what == "feature" && !flat.sketches.contains(target))
    });
    for entry in members {
        let (what, target) =
            member(entry).ok_or_else(|| format!("a member of {id} is malformed"))?;
        if what != "feature" {
            return Err(format!(
                "a member of the group {id} is a {what}, and only features in a group are projected"
            ));
        }
        if unsupported {
            flat.refusals.insert(target.to_owned(),
                "its unordered group contains dependent features; their modeling order is not supported yet".to_owned());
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

#[cfg(test)]
mod independent_roots_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn independent_body_roots_keep_dependencies_and_refuse_modifications() {
        let mut design = json!({
            "scopes":[{"definition":"part","roots":["later","earlier"]}],
            "containers":[
                {"kind":"ordered","value":{"id":"later","kind":"timeline","members":[{"kind":"feature","value":"consumer"}],"rollback":{"kind":"end"}}},
                {"kind":"ordered","value":{"id":"earlier","kind":"timeline","members":[{"kind":"feature","value":"producer"}],"rollback":{"kind":"end"}}}],
            "features":[
                {"id":"producer","definition":{"operation":{"kind":"primitive","value":{"output":{"boolean":{"kind":"new_body"}}}}}},
                {"id":"consumer","definition":{"operation":{"kind":"extrude","value":{"profile":{"picks":{"kind":"named","value":[{"target":{"kind":"feature_result","value":"producer"}}]}},"output":{"boolean":{"kind":"new_body"}}}}}}]
        });
        assert_eq!(order(&design).unwrap().members, ["producer", "consumer"]);
        design["features"][1]["definition"]["operation"]["value"]["output"]["boolean"]["kind"] =
            json!("apply");
        assert!(order(&design).is_err());
        design["features"][1]["definition"]["operation"]["value"]["output"]["boolean"]["kind"] =
            json!("new_body");
        design["features"][0]["definition"]["operation"]["value"]["placement"] =
            json!({"inputs":["consumer"]});
        assert!(order(&design).is_err());
    }
}
