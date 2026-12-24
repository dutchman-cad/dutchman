//! Which part of a design with components each of the reader's losses is about.
//!
//! A design is read whole, so its losses are one list: those of the opened design, and those of
//! the designs stored in the same archive that it inserts, at any depth. The ids in a loss are
//! the ids of the read design, so a loss that names a step or sketch belongs to the parts that
//! hold it, whatever the parts are called. Only a loss that names none needs the document it is
//! from: cadmpeg starts a loss of an inserted design with `xref <its name>: `, once, however
//! deep it is inserted, and says nothing for the opened one.

use std::collections::{BTreeMap, BTreeSet};

use super::products::{member_definition_key, member_key};
use crate::{Loss, Model};

/// Losses that say why a document has no timeline at all.
const NO_TIMELINE: [&str; 3] = [
    "/design.intent-undecoded",
    "/feature.timeline-undecoded",
    "/design.primary-record-undecoded",
];

/// A document of the read file: the key of an inserted design, or `None` for the opened one.
type Document<'a> = Option<&'a str>;

/// The losses of one read design, by what they are about.
#[derive(Debug, Default)]
pub(crate) struct PartLosses {
    losses: Vec<Loss>,
    /// By the id of a step or sketch, the losses that name it.
    named: BTreeMap<String, Vec<usize>>,
    /// The losses that name no step, by their document.
    unnamed: BTreeMap<Option<String>, Unnamed>,
}

#[derive(Debug, Default)]
struct Unnamed {
    /// The steps of the document.
    steps: BTreeSet<String>,
    /// Losses about some step or other of the document.
    any: Vec<usize>,
    /// Losses that say why it has no timeline.
    timeline: Vec<usize>,
}

impl PartLosses {
    /// Sorts `losses`, what was reported while `design` was read.
    pub(crate) fn new(design: &Model, losses: &[Loss]) -> Self {
        let history = &design.ir.design;
        let mut steps: BTreeMap<Document<'_>, BTreeSet<&str>> = BTreeMap::new();
        for feature in &history.features {
            let id = feature.id.as_str();
            steps.entry(member_key(id)).or_default().insert(id);
        }
        let ids: BTreeSet<&str> = steps
            .values()
            .flatten()
            .copied()
            .chain(history.sketches.iter().map(|sketch| sketch.id.as_str()))
            .collect();
        let mut inserted: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for definition in &design.ir.model.product_definitions {
            if let (Some(label), Some(key)) = (
                definition.label.as_deref(),
                member_definition_key(definition.id.as_str()),
            ) {
                inserted.entry(label).or_default().insert(key);
            }
        }
        let mut sorted = Self::default();
        for (document, steps) in &steps {
            let own = sorted
                .unnamed
                .entry(document.map(str::to_owned))
                .or_default();
            own.steps = steps.iter().map(|id| (*id).to_owned()).collect();
        }
        for loss in losses {
            let at = sorted.losses.len();
            // What the reader reported has the code for its subject. Another subject is that of
            // a file read on its own, whose ids can be the same, or of a step Dutchman names.
            let raised = loss.code.as_deref() == Some(loss.subject.as_str());
            let mut named: BTreeSet<&str> = ids
                .get(loss.subject.as_str())
                .copied()
                .into_iter()
                .collect();
            if raised {
                named.extend(loss.detail.split_whitespace().filter_map(|word| {
                    ids.get(word.trim_end_matches(|c: char| c.is_ascii_punctuation()))
                        .copied()
                }));
            }
            if named.is_empty() {
                let Some(document) = raised
                    .then(|| document_of(&loss.detail, &inserted))
                    .flatten()
                else {
                    continue;
                };
                let held = steps.get(&document);
                if let Some(record) = extrude_record(&loss.detail) {
                    // The record number is unique only within a stream of the document.
                    let mut built = held
                        .into_iter()
                        .flatten()
                        .filter(|id| built_from(id, record));
                    let (Some(id), None) = (built.next(), built.next()) else {
                        continue;
                    };
                    named.insert(id);
                } else {
                    let unnamed = sorted
                        .unnamed
                        .entry(document.map(str::to_owned))
                        .or_default();
                    let timeline = loss
                        .code
                        .as_deref()
                        .is_some_and(|code| NO_TIMELINE.iter().any(|end| code.ends_with(*end)));
                    if timeline {
                        unnamed.timeline.push(at);
                    } else {
                        unnamed.any.push(at);
                    }
                }
            }
            for id in named {
                sorted.named.entry(id.to_owned()).or_default().push(at);
            }
            sorted.losses.push(loss.clone());
        }
        sorted
    }

    /// The losses that are about `part`, a slice of the design.
    pub(crate) fn of(&self, part: &Model) -> Vec<Loss> {
        let history = &part.ir.design;
        let steps: BTreeSet<&str> = history.features.iter().map(|row| row.id.as_str()).collect();
        let mut own: BTreeSet<usize> = steps
            .iter()
            .copied()
            .chain(history.sketches.iter().map(|sketch| sketch.id.as_str()))
            .filter_map(|id| self.named.get(id))
            .flatten()
            .copied()
            .collect();
        let documents: BTreeSet<Document<'_>> = steps
            .iter()
            .copied()
            .chain(part.ir.geometry.bodies.iter().map(|body| body.id.as_str()))
            .map(member_key)
            .collect();
        let mut documents = documents.into_iter();
        if let (Some(document), None) = (documents.next(), documents.next()) {
            if let Some(unnamed) = self.unnamed.get(&document.map(str::to_owned)) {
                if unnamed.steps.is_empty() {
                    own.extend(&unnamed.timeline);
                } else if unnamed.steps.iter().all(|id| steps.contains(id.as_str())) {
                    // The part holds every step it can be about.
                    own.extend(&unnamed.any);
                }
            }
        }
        own.iter()
            .filter_map(|at| self.losses.get(*at))
            .cloned()
            .collect()
    }
}

/// The document a loss without a step is about. `None` when two inserted designs have the name it
/// gives, or none has.
fn document_of<'a>(
    detail: &str,
    inserted: &BTreeMap<&'a str, BTreeSet<&'a str>>,
) -> Option<Document<'a>> {
    let Some(rest) = detail.strip_prefix("xref ") else {
        return Some(None);
    };
    // A name can hold ": " itself, so the longest one the text starts with is meant.
    let (_, keys) = inserted
        .iter()
        .filter(|(label, _)| {
            rest.strip_prefix(**label)
                .is_some_and(|rest| rest.starts_with(": "))
        })
        .max_by_key(|(label, _)| label.len())?;
    let mut keys = keys.iter();
    match (keys.next(), keys.next()) {
        (Some(key), None) => Some(Some(*key)),
        _ => None,
    }
}

/// The number of the record a loss calls `Extrude scope record <number>`.
fn extrude_record(detail: &str) -> Option<u64> {
    let (_, rest) = detail.split_once("Extrude scope record ")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Whether the step `id` is the extrude of scope record `record`: its id ends with
/// `:Extrude<number>:<record>`.
fn built_from(id: &str, record: u64) -> bool {
    let mut ends = id.rsplit(':');
    ends.next().and_then(|end| end.parse().ok()) == Some(record)
        && ends.next().is_some_and(|kind| kind.starts_with("Extrude"))
}

#[cfg(test)]
mod tests;
