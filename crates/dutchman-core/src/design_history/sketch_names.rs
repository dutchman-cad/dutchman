//! Finds the sketch a feature names when it does not use the sketch's own id.
//!
//! A feature can name a sketch the design holds in three other ways: by the id with or without
//! its member-document qualifier, by the step that draws it, and by the id that step states for
//! a sketch it owns under another id. Each is taken only when it leads to exactly one sketch.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::json::{kind, payload, rows, text};
use super::parameters::unqualified;

/// The member document an id is qualified with: `part` in `f3d:part@design:sketch#1`.
pub(super) fn member(id: &str) -> Option<&str> {
    let (_, rest) = id.split_once(':')?;
    let (member, _) = rest.split_once('@')?;
    (!member.contains(':')).then_some(member)
}

/// Where a tagged value holds the id of a sketch, for the values that name one.
fn slot(value: &Value) -> Option<&'static str> {
    match kind(value)? {
        "sketch" => Some("/value"),
        "sketch_region" | "sketch_loop_region" => Some("/value/sketch"),
        _ => None,
    }
}

/// Every sketch id `value` names as a sketch.
pub(super) fn named<'a>(value: &'a Value, found: &mut BTreeSet<&'a str>) {
    if let Some(id) = slot(value)
        .and_then(|path| value.pointer(path))
        .and_then(Value::as_str)
    {
        found.insert(id);
    }
    match value {
        Value::Array(items) => items.iter().for_each(|item| named(item, found)),
        Value::Object(fields) => fields.values().for_each(|item| named(item, found)),
        _ => {}
    }
}

fn rename(value: &mut Value, aliases: &BTreeMap<String, String>) {
    if let Some(id) = slot(value).and_then(|path| value.pointer_mut(path)) {
        if let Some(own) = id.as_str().and_then(|id| aliases.get(id)) {
            *id = Value::String(own.clone());
        }
    }
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| rename(item, aliases)),
        Value::Object(fields) => fields.values_mut().for_each(|item| rename(item, aliases)),
        _ => {}
    }
}

/// The operation whose sketch references are read. A datum keeps what it was built from as
/// provenance only, so its references stay as the design states them.
fn operation(feature: &Value) -> Option<&Value> {
    feature
        .pointer("/definition/operation")
        .filter(|operation| kind(operation) != Some("datum"))
}

/// The one entry of a list that has exactly one.
fn only<'a>(list: Option<&Vec<&'a str>>) -> Option<&'a str> {
    match list?.as_slice() {
        [one] => Some(*one),
        _ => None,
    }
}

/// The design with every sketch named by its own id, or `None` when it already is.
pub(super) fn restate(design: &Value) -> Option<Value> {
    let planar: BTreeSet<&str> = rows(design, "sketches")
        .filter_map(|sketch| text(sketch, "id"))
        .collect();
    let spatial: BTreeSet<&str> = rows(design, "spatial_sketches")
        .filter_map(|sketch| text(sketch, "id"))
        .collect();
    let mut names = BTreeSet::new();
    for operation in rows(design, "features").filter_map(operation) {
        named(operation, &mut names);
    }
    names.retain(|id| !planar.contains(id) && !spatial.contains(id));
    let aliases = aliases(design, &names, &planar, &spatial);

    // A step can bind a 3D sketch as if it were a planar one.
    let drawn_in_space = |operation: &Value| {
        kind(operation) == Some("sketch")
            && payload(operation).as_str().is_some_and(|id| {
                let id = aliases.get(id).map_or(id, String::as_str);
                !planar.contains(id) && spatial.contains(id)
            })
    };
    let respelled = rows(design, "features")
        .filter_map(operation)
        .any(drawn_in_space);
    if aliases.is_empty() && !respelled {
        return None;
    }
    let mut design = design.clone();
    for feature in design.get_mut("features")?.as_array_mut()? {
        let Some(in_space) = operation(feature).map(drawn_in_space) else {
            continue;
        };
        let Some(operation) = feature.pointer_mut("/definition/operation") else {
            continue;
        };
        rename(operation, &aliases);
        if in_space {
            if let Some(fields) = operation.as_object_mut() {
                fields.insert("kind".to_owned(), Value::from("spatial_sketch"));
            }
        }
    }
    Some(design)
}

/// The sketch each of `names` leads to, for those that lead to exactly one.
fn aliases(
    design: &Value,
    names: &BTreeSet<&str>,
    planar: &BTreeSet<&str>,
    spatial: &BTreeSet<&str>,
) -> BTreeMap<String, String> {
    if names.is_empty() {
        return BTreeMap::new();
    }
    let mut local: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for id in planar.iter().chain(spatial).copied() {
        local
            .entry(unqualified(id).into_owned())
            .or_default()
            .push(id);
    }
    let mut owned: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for sketch in rows(design, "sketches") {
        if let (Some(id), Some(owner)) = (text(sketch, "id"), text(sketch, "owner")) {
            owned.entry(owner).or_default().push(id);
        }
    }
    // The sketch each sketch step states, and the steps that state each sketch.
    let mut stated: BTreeMap<&str, &str> = BTreeMap::new();
    let mut steps: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for feature in rows(design, "features") {
        if let (Some(id), Some(sketch)) = (text(feature, "id"), super::sketch_of(feature)) {
            stated.insert(id, sketch);
            steps.entry(sketch).or_default().push(id);
        }
    }
    let same_but_qualifier = |id: &str| {
        // Two different qualifiers name two different documents.
        only(local.get(&*unqualified(id)))
            .filter(|own| member(id).is_none() || member(own).is_none())
    };
    // The sketch a step owns, unless another step states it.
    let drawn_by =
        |step: &str| only(owned.get(step)).filter(|own| steps.get(own).is_none_or(Vec::is_empty));
    names
        .iter()
        .filter_map(|name| {
            let own = same_but_qualifier(name).or_else(|| match stated.get(name) {
                Some(sketch) if planar.contains(sketch) => Some(*sketch),
                Some(sketch) => same_but_qualifier(sketch).or_else(|| drawn_by(name)),
                None => only(steps.get(name)).and_then(drawn_by),
            })?;
            Some(((*name).to_owned(), own.to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests;
