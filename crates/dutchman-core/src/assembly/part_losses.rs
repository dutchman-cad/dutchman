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
    /// The file the design was read from, which its slices state too.
    file: Option<String>,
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
        let mut held = (BTreeSet::new(), BTreeSet::new());
        records(design, design, &mut held);
        let (features, sketches) = held;
        let mut steps: BTreeMap<Document<'_>, BTreeSet<&str>> = BTreeMap::new();
        // The steps built from each scope record. Its number is unique only within one stream of
        // a document.
        let mut built: BTreeMap<(Document<'_>, u64), Vec<&str>> = BTreeMap::new();
        for id in &features {
            let document = member_key(id);
            steps.entry(document).or_default().insert(id);
            if let Some(record) = built_from(id) {
                built.entry((document, record)).or_default().push(id);
            }
        }
        let ids: BTreeSet<&str> = features.union(&sketches).copied().collect();
        let mut inserted: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for definition in &design.ir.model.product_definitions {
            if let (Some(label), Some(key)) = (
                definition.label.as_deref(),
                member_definition_key(definition.id.as_str()),
            ) {
                inserted.entry(label).or_default().insert(key);
            }
        }
        let mut sorted = Self {
            file: design.source_file.clone(),
            ..Self::default()
        };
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
            let mut kept = loss.clone();
            if named.is_empty() {
                // A part of the design doesn't show what else a document holds.
                if !raised || design.ir.fragment {
                    continue;
                }
                let documents = documents_of(&loss.detail, &inserted);
                if let Some(record) = extrude_record(&loss.detail) {
                    let mut built = documents
                        .iter()
                        .filter_map(|document| built.get(&(*document, record)))
                        .flatten();
                    let (Some(id), None) = (built.next(), built.next()) else {
                        continue;
                    };
                    named.insert(*id);
                } else if loss
                    .code
                    .as_deref()
                    .is_some_and(|code| NO_TIMELINE.iter().any(|end| code.ends_with(*end)))
                {
                    // It is about a document without steps. Several of one name share the reason.
                    let bare: Vec<_> = documents
                        .iter()
                        .filter(|document| !steps.contains_key(*document))
                        .collect();
                    if bare.is_empty() {
                        continue;
                    }
                    if bare.len() < documents.len() {
                        kept.detail = format!(
                            "{}; several inserted designs have this name, and which one this is \
                             about can't be told",
                            loss.detail.trim().trim_end_matches('.')
                        );
                    }
                    for document in bare {
                        let unnamed = sorted.unnamed.entry(document.map(str::to_owned));
                        unnamed.or_default().timeline.push(at);
                    }
                } else if let [document] = documents.as_slice() {
                    let unnamed = sorted.unnamed.entry(document.map(str::to_owned));
                    unnamed.or_default().any.push(at);
                } else {
                    continue;
                }
            }
            for id in named {
                sorted.named.entry(id.to_owned()).or_default().push(at);
            }
            sorted.losses.push(kept);
        }
        sorted
    }

    /// The losses that are about `part`, a slice of the design. None for a part read from a file
    /// of its own, or cut from one: its ids can be those of other steps here.
    pub(crate) fn of(&self, part: &Model) -> Vec<Loss> {
        self.at(&self.about(part))
    }

    /// The losses that are about `part` or a part below it.
    pub(crate) fn of_all(&self, part: &Model) -> Vec<Loss> {
        let mut found = BTreeSet::new();
        let mut parts = vec![part];
        while let Some(part) = parts.pop() {
            found.extend(self.about(part));
            parts.extend(part.assembly.iter().flat_map(|held| &held.parts));
        }
        self.at(&found)
    }

    fn at(&self, places: &BTreeSet<usize>) -> Vec<Loss> {
        places
            .iter()
            .filter_map(|at| self.losses.get(*at))
            .cloned()
            .collect()
    }

    /// The places in the list of the losses [`Self::of`] gives.
    fn about(&self, part: &Model) -> BTreeSet<usize> {
        if !part.ir.fragment || part.source_file != self.file {
            return BTreeSet::new();
        }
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
        own
    }
}

/// Collects the steps and sketches of `model` and of the slices of `design` below it.
fn records<'a>(
    design: &Model,
    model: &'a Model,
    found: &mut (BTreeSet<&'a str>, BTreeSet<&'a str>),
) {
    let history = &model.ir.design;
    let (features, sketches) = found;
    features.extend(history.features.iter().map(|row| row.id.as_str()));
    sketches.extend(history.sketches.iter().map(|row| row.id.as_str()));
    for part in model.assembly.iter().flat_map(|held| &held.parts) {
        if part.ir.fragment && part.source_file == design.source_file {
            records(design, part, found);
        }
    }
}

/// The documents a loss without a step can be about: the opened one, or the inserted designs of
/// the name it gives.
fn documents_of<'a>(
    detail: &str,
    inserted: &BTreeMap<&'a str, BTreeSet<&'a str>>,
) -> Vec<Document<'a>> {
    let Some(rest) = detail.strip_prefix("xref ") else {
        return vec![None];
    };
    // A name can hold ": " itself, so the longest one the text starts with is meant.
    inserted
        .iter()
        .filter(|(label, _)| {
            rest.strip_prefix(**label)
                .is_some_and(|rest| rest.starts_with(": "))
        })
        .max_by_key(|(label, _)| label.len())
        .map(|(_, keys)| keys.iter().map(|key| Some(*key)).collect())
        .unwrap_or_default()
}

/// The number of the record a loss calls `Extrude scope record <number>`.
fn extrude_record(detail: &str) -> Option<u64> {
    let (_, rest) = detail.split_once("Extrude scope record ")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// The scope record the extrude `id` is built from: its id ends with `:Extrude<number>:<record>`.
fn built_from(id: &str) -> Option<u64> {
    let mut ends = id.rsplit(':');
    let record = ends.next()?.parse().ok()?;
    ends.next()?.starts_with("Extrude").then_some(record)
}

#[cfg(test)]
mod tests;
