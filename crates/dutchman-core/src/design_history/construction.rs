//! Steps that make construction geometry only: an offset or copied surface that a program lists
//! in the same timeline as the solid features.
//!
//! Such a step adds a body of its own and changes no body that was there before it. The history
//! can go on without it unless a later step uses what it made. The step is recognized by what
//! the design states about it, never by its name or by the program that wrote it. A step whose
//! effect the design does not state is not one of these.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::json::{kind, literal, payload, rows, text};
use super::{mirrored, sketch_of, suppressed, unsupported_envelope, wire_path, Plan};

/// The option, after its codec prefix, by which a reader states that a step it keeps in its
/// native form makes one construction body and changes no other body.
const MAKES_CONSTRUCTION: &str = "makes-construction-body";

/// The construction steps of a design, and the later steps that need one of them.
#[derive(Default)]
pub(super) struct Constructions {
    /// The steps that make construction geometry only.
    pub steps: BTreeSet<String>,
    /// Why each later step that uses one of them stops the history.
    pub refusals: BTreeMap<String, String>,
}

/// Whether the operation makes a new construction body and changes no other body.
fn makes_construction_only(operation: &Value) -> bool {
    let value = payload(operation);
    match kind(operation) {
        // A copied offset is a new body, and without a combination it touches no other body.
        // One that is a solid only where its faces close must state that it is a body of its
        // own. If it is a solid of the finished part, the rebuilt part lacks that body, and the
        // comparison with the original finds it.
        Some("offset") => value.get("result").is_some_and(|result| {
            let boolean = result.get("boolean").filter(|boolean| !boolean.is_null());
            let new_body = boolean.is_some_and(|boolean| kind(boolean) == Some("new_body"));
            let solid = result.get("solid").filter(|solid| !solid.is_null());
            kind(result) == Some("copy")
                && (boolean.is_none() || new_body)
                && match solid.map(Value::as_str) {
                    None | Some(Some("sheet")) => true,
                    Some(Some("if_closed")) => new_body,
                    Some(_) => false,
                }
        }),
        Some("native") => value
            .get("native_options")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .any(|(key, option)| {
                key.split_once(':').map(|(_, name)| name) == Some(MAKES_CONSTRUCTION)
                    && kind(option) == Some("bool")
                    && literal(payload(option)).and_then(Value::as_bool) == Some(true)
            }),
        // The curve where two sets of faces meet is a wire: it changes no body.
        Some("curve") => value.get("definition").and_then(kind) == Some("intersection"),
        _ => false,
    }
}

/// Whether the operation extrudes a surface into a body of its own. It is construction
/// geometry only when a construction step reads it and no other step does: a surface that
/// nothing reads can be a surface the part keeps.
fn makes_a_sheet_of_its_own(operation: &Value) -> bool {
    let output = payload(operation).get("output");
    kind(operation) == Some("extrude")
        && output.and_then(|o| o.get("body")).and_then(kind) == Some("sheet")
        && output.and_then(|o| o.get("boolean")).and_then(kind) == Some("new_body")
}

/// The definition of a sweep without the path that its own witnesses state, so the path does
/// not count as a use of the construction curve it names.
fn without_wire_path(definition: &Value, curves: &BTreeSet<&str>) -> Value {
    let mut definition = definition.clone();
    let stated = definition
        .pointer("/operation/value/path")
        .filter(|_| {
            definition
                .pointer("/operation/kind")
                .and_then(Value::as_str)
                == Some("sweep")
        })
        .and_then(wire_path::owner)
        .is_some_and(|owner| curves.contains(owner));
    if stated {
        if let Some(path) = definition.pointer_mut("/operation/value/path") {
            *path = Value::Null;
        }
    }
    definition
}

/// Whether the design states nothing beside the operation that could give the step another
/// effect. A suppressed step has its own handling.
fn stands_alone(feature: &Value) -> bool {
    matches!(suppressed(feature), Ok(None | Some(false)))
        && unsupported_envelope(feature).is_none()
        && feature.pointer("/definition/assembly").is_none()
}

/// What names a construction step: its identity, the identities of what it made, and the number
/// of its record in the source.
#[derive(Default)]
struct Names<'a> {
    ids: BTreeMap<String, &'a str>,
    records: BTreeMap<(&'a str, u64), &'a str>,
}

impl<'a> Names<'a> {
    fn add(&mut self, step: &'a str, made: Option<&BTreeSet<String>>) {
        self.ids.insert(step.to_owned(), step);
        for id in made.into_iter().flatten() {
            self.ids.insert(id.clone(), step);
        }
        if let (Some((codec, _)), Some((_, key))) = (step.split_once(':'), step.rsplit_once('#')) {
            if let Ok(number) = key.parse() {
                self.records.insert((codec, number), step);
            }
        }
    }

    /// The step a text names: by identity, or as `codec:feature:number`, the form in which a
    /// reader keeps a native reference. More may follow after a slash.
    fn in_text(&self, value: &str) -> Option<&'a str> {
        if let Some(step) = self.ids.get(value).copied() {
            return Some(step);
        }
        let (codec, rest) = value.split_once(':')?;
        let record = rest.strip_prefix("feature:")?.split('/').next()?;
        let number = match record.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16).ok()?,
            None => record.parse().ok()?,
        };
        self.records.get(&(codec, number)).copied()
    }

    /// The step a native option names by the number of its record: `codec:...-object`.
    fn in_option(&self, key: &str, option: &Value) -> Option<&'a str> {
        let (codec, name) = key.split_once(':')?;
        if !name.ends_with("-object") || kind(option) != Some("integer") {
            return None;
        }
        let number = literal(payload(option))?.as_u64()?;
        self.records.get(&(codec, number)).copied()
    }

    /// Every construction step `value` names.
    fn collect(&self, value: &Value, found: &mut BTreeSet<&'a str>) {
        match value {
            Value::String(value) => found.extend(self.in_text(value)),
            Value::Array(values) => {
                for value in values {
                    self.collect(value, found);
                }
            }
            Value::Object(fields) => {
                for (key, value) in fields {
                    found.extend(self.in_option(key, value));
                    self.collect(value, found);
                }
            }
            _ => {}
        }
    }
}

/// The feature that carries each sketch, planar or spatial.
fn sketch_carriers<'p>(plan: &'p Plan) -> BTreeMap<&'p str, &'p str> {
    let mut carriers = BTreeMap::new();
    for arena in ["sketches", "spatial_sketches"] {
        for sketch in rows(plan.design, arena) {
            if let (Some(id), Some(owner)) = (text(sketch, "id"), text(sketch, "owner")) {
                carriers.insert(id, owner);
            }
        }
    }
    for (id, feature) in &plan.features {
        let spatial = feature
            .pointer("/definition/operation")
            .filter(|operation| kind(operation) == Some("spatial_sketch"))
            .and_then(|operation| payload(operation).as_str());
        if let Some(sketch) = sketch_of(feature).or(spatial) {
            carriers.insert(sketch, id);
        }
    }
    carriers
}

/// Whether the operation repeats construction steps and nothing else.
fn repeats_only(operation: &Value, steps: &BTreeSet<&str>) -> bool {
    kind(operation) == Some("pattern")
        && super::body_targets::seeds(operation)
            .is_some_and(|seeds| seeds.iter().all(|seed| steps.contains(seed.as_str())))
}

/// The steps that make construction geometry only, and the steps that make a sheet of their own,
/// which count as construction only when nothing else reads the sheet. A pattern or mirror of
/// construction steps only is a construction step too.
pub(super) fn candidates<'p>(plan: &'p Plan) -> (BTreeSet<&'p str>, BTreeSet<&'p str>) {
    let mut steps: BTreeSet<&str> = BTreeSet::new();
    let mut sheets: BTreeSet<&str> = BTreeSet::new();
    for id in &plan.order.members {
        let Some(feature) = plan.features.get(id) else {
            continue;
        };
        let Some(operation) = feature.pointer("/definition/operation") else {
            continue;
        };
        if plan.order.refusals.contains_key(id) || !stands_alone(feature) {
            continue;
        }
        if makes_construction_only(operation) || repeats_only(operation, &steps) {
            steps.insert(id);
        } else if makes_a_sheet_of_its_own(operation) {
            sheets.insert(id);
        }
    }
    (steps, sheets)
}

/// Finds the construction steps of the timeline and the later active steps that use one. A
/// pattern or mirror of construction steps only is a construction step too. A
/// construction step made from another one is left out as well, so it does not count as a use.
///
/// `made` holds what each of the [`candidates`] made, as [`super::states::StateIndex::entities_made_by`] says.
pub(super) fn find(plan: &Plan, made: &BTreeMap<String, BTreeSet<String>>) -> Constructions {
    let (mut steps, sheets) = candidates(plan);
    if steps.is_empty() {
        return Constructions::default();
    }
    let curves: BTreeSet<&str> = steps
        .iter()
        .copied()
        .filter(|step| {
            plan.features
                .get(*step)
                .and_then(|feature| feature.pointer("/definition/operation"))
                .is_some_and(|operation| kind(operation) == Some("curve"))
        })
        .collect();
    let mut names = Names::default();
    for &step in steps.iter().chain(&sheets) {
        names.add(step, made.get(step));
    }
    // The sketch rows a step carries name what they were drawn on or projected from.
    let carriers = sketch_carriers(plan);
    let mut used: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (arena, sketch) in [
        ("sketches", "id"),
        ("sketch_entities", "sketch"),
        ("spatial_sketches", "id"),
        ("spatial_sketch_entities", "sketch"),
    ] {
        for row in rows(plan.design, arena) {
            let Some(carrier) = text(row, sketch).and_then(|id| carriers.get(id).copied()) else {
                continue;
            };
            let mut found = BTreeSet::new();
            for (_, value) in
                row.as_object().into_iter().flatten().filter(|(key, _)| {
                    !matches!(key.as_str(), "id" | "name" | "owner" | "native_ref")
                })
            {
                names.collect(value, &mut found);
            }
            if !found.is_empty() {
                used.entry(carrier).or_default().extend(found);
            }
        }
    }
    // What each step that is not suppressed names among the steps and the sheets.
    let mut reads: Vec<(&str, BTreeSet<&str>)> = Vec::new();
    for id in &plan.order.members {
        let Some(feature) = plan.features.get(id) else {
            continue;
        };
        if matches!(suppressed(feature), Ok(Some(true))) {
            continue;
        }
        let mut found = used.remove(id.as_str()).unwrap_or_default();
        for key in ["definition", "placement", "driven_by"] {
            match feature.get(key) {
                // What a component mirror names is only reported; its copies are placed.
                Some(value)
                    if key == "definition" && value.get("operation").is_some_and(mirrored::is) => {}
                Some(value) if key == "definition" => {
                    names.collect(&without_wire_path(value, &curves), &mut found);
                }
                Some(value) => names.collect(value, &mut found),
                None => {}
            }
        }
        found.remove(id.as_str());
        reads.push((id.as_str(), found));
    }
    // In reverse, so a sheet that only another such sheet's curve reads is settled first.
    for &sheet in sheets.iter().rev() {
        let mut readers = reads
            .iter()
            .filter(|(_, found)| found.contains(sheet))
            .map(|(reader, _)| *reader)
            .peekable();
        if readers.peek().is_some() && readers.all(|reader| steps.contains(reader)) {
            steps.insert(sheet);
        }
    }
    let mut refusals = BTreeMap::new();
    for (id, found) in reads {
        if steps.contains(id) {
            continue;
        }
        let first = found
            .into_iter()
            .filter(|step| steps.contains(step))
            .filter(|step| plan.positions.get(*step) < plan.positions.get(id))
            .min_by_key(|step| plan.positions.get(*step));
        if let Some(step) = first {
            let name = plan
                .features
                .get(step)
                .and_then(|feature| text(feature, "name"))
                .unwrap_or(step);
            refusals.insert(
                id.to_owned(),
                format!("it uses the construction step \"{name}\", which is not rebuilt yet"),
            );
        }
    }
    Constructions {
        steps: steps.into_iter().map(str::to_owned).collect(),
        refusals,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;
