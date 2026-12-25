//! What a mirror of components means for the bodies around it.
//!
//! A mirror image is no turned placement of its original, so a source keeps it as bodies of its
//! own, in a component of its own. The step that makes it is listed in the component that holds
//! the original and the copy. It changes no body there, but from then on the component of the
//! copy can hold a body that no step of that component accounts for.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::json::{kind, payload};

/// Whether an operation mirrors components.
pub(super) fn is(operation: &Value) -> bool {
    kind(operation) == Some("mirror_components")
}

/// Whether an operation mirrors components into components of their own. A copy that states an
/// orientation is the original's component, placed again.
pub(super) fn brings_bodies(operation: &Value) -> bool {
    is(operation)
        && payload(operation)
            .get("results")
            .and_then(Value::as_array)
            .is_none_or(|results| {
                results.is_empty()
                    || results
                        .iter()
                        .any(|result| result.get("orientation").is_none_or(Value::is_null))
            })
}

/// The part of `operation` that its row in the history needs. The plane of a component mirror
/// is only reported: each copy has a placement of its own.
pub(super) fn needed(operation: &Value) -> &Value {
    if is(operation) {
        payload(operation).get("seeds").unwrap_or(&Value::Null)
    } else {
        operation
    }
}

/// The components that hold the mirrored copies, by step. A step is left out when the document
/// doesn't say where one of its copies is, as in a component's part of a document.
pub(super) type Holders = BTreeMap<String, BTreeSet<String>>;

pub(super) fn holders(ir: &CadIr) -> Holders {
    let mirrors: Vec<_> = ir
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::MirrorComponents(mirror) => Some((feature, mirror)),
            _ => None,
        })
        .collect();
    if mirrors.is_empty() {
        return Holders::new();
    }
    let prototypes: BTreeMap<&str, &str> = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (occurrence.id.as_str(), occurrence.prototype.as_str()))
        .collect();
    mirrors
        .into_iter()
        .filter_map(|(feature, mirror)| {
            let held = mirror
                .results
                .iter()
                .filter(|result| result.orientation.is_none())
                .map(|result| {
                    prototypes
                        .get(result.occurrence.as_str())
                        .map(|id| component(id).to_owned())
                })
                .collect::<Option<BTreeSet<_>>>()?;
            (!held.is_empty()).then(|| (feature.id.as_str().to_owned(), held))
        })
        .collect()
}

/// A component's id without the mark of the frame its bodies are stored in.
fn component(id: &str) -> &str {
    id.strip_suffix("/stored-frame").unwrap_or(id)
}

/// The components that mirrored copies may have given a body so far, each with the name of the
/// first step that did.
#[derive(Default)]
pub(super) struct Reached {
    known: BTreeMap<String, String>,
    /// Steps whose copies are not located, by the component that lists them. A copy is a
    /// component of its own, so it can be any other one.
    unknown: BTreeMap<Option<String>, String>,
}

impl Reached {
    /// Adds the step `id` named `name`, which `owner` lists.
    pub fn add(&mut self, holders: &Holders, id: &str, name: &str, owner: Option<&str>) {
        if let Some(held) = holders.get(id) {
            for component in held {
                self.known
                    .entry(component.clone())
                    .or_insert_with(|| name.to_owned());
            }
        } else {
            self.unknown
                .entry(owner.map(str::to_owned))
                .or_insert_with(|| name.to_owned());
        }
    }

    /// The step whose copy may have given `owner` a body.
    pub fn step(&self, owner: Option<&str>) -> Option<&str> {
        owner
            .and_then(|owner| self.known.get(component(owner)))
            .or_else(|| {
                self.unknown
                    .iter()
                    .find(|(lists, _)| lists.as_deref() != owner)
                    .map(|(_, name)| name)
            })
            .map(String::as_str)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;
