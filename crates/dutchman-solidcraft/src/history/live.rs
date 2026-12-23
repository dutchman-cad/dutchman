//! Feature values the design binds to a parameter, written as that parameter's name, so editing
//! the parameter changes the feature.
//!
//! The binding is the stored operation's own dimension. A value the design states as a number
//! stays a number, whatever parameter happens to hold the same one.
//!
//! Mapping always writes the number and only offers the name beside it, so every replay that
//! builds or checks the history runs on numbers. [`settle`] then writes the names.
//!
//! A name that is new needs a comparison: it is written only where SolidCraft rebuilds the
//! same bodies with it. Some extrude distances, partial revolve angles, and flange sizes were
//! written as names before names were compared. Those stay names when no comparison is
//! possible: there is no SolidCraft, verification is off, the evaluator gives no answer, or
//! the check reaches its limit. When a comparison ran and differs for such a name, its number
//! stays. So do the numbers of a whole group of names that differed where the check stopped
//! before it found which one is wrong.

use std::collections::VecDeque;
use std::f64::consts::TAU;
use std::ops::Range;
use std::time::Duration;

use serde_json::{json, Map, Value};

use super::{Context, History};
use crate::verify::Placed;
use dutchman_core::design_history::{parameter_row, unqualified_id};

/// The mapped feature's private field holding the names offered for its numbers, by field
/// (`radius`, or `extent/distance` inside the extent). No written design carries it.
pub(crate) const NAMES: &str = "_parameter_names";

/// The mapped feature's private field holding, for each offered name that is written unless a
/// comparison differs, the number its field held when the name was offered. No written design
/// carries it.
pub(crate) const UNCHECKED: &str = "_unchecked_parameter_names";

/// Rebuilds with names one history may take, after the one with its numbers.
///
/// All names go in together first, so a design where they agree costs two rebuilds however
/// many values it has. After a difference the group is halved, and one bad name among `n`
/// takes about `log2(n)` rebuilds more.
pub(crate) const REBUILDS: usize = 24;

/// The rebuilds with names may together take this many times what the rebuild with the numbers
/// took, and never more than one rebuild's own time limit.
const REPLAY_MULTIPLE: u32 = 24;

/// Rebuilds with names that may end without an answer (a time limit, an evaluator that
/// stopped) before the check ends. Each can take the whole time limit.
const UNANSWERED: usize = 2;

/// Where a written feature may hold a parameter's name.
pub(super) const NAMED: [&str; 12] = [
    "/extent/distance",
    "/extent/distance2",
    "/extent/start_offset",
    "/angle",
    "/radius",
    "/distance",
    "/thickness",
    "/height",
    "/pitch",
    "/turns",
    "/start_setback",
    "/end_setback",
];

/// Offers `name` for the field `key` of a mapped feature, which holds its number.
pub(super) fn offer(fields: &mut Map<String, Value>, key: &str, name: String) {
    if let Some(names) = fields
        .entry(NAMES)
        .or_insert_with(|| json!({}))
        .as_object_mut()
    {
        names.insert(key.to_owned(), Value::String(name));
    }
}

/// Offers `name` for the field `key`, a name that was written before names were compared: it
/// is written unless a comparison differs.
pub(super) fn offer_unchecked(fields: &mut Map<String, Value>, key: &str, name: String) {
    offer(fields, key, name);
    mark(fields, key);
}

/// Takes the number the field `key` now holds as the one its unchecked name stands for, after
/// the field and the name were restated together.
pub(super) fn renumber(fields: &mut Map<String, Value>, key: &str) {
    if fields
        .get(UNCHECKED)
        .is_some_and(|marks| marks.get(key).is_some())
    {
        mark(fields, key);
    }
}

fn mark(fields: &mut Map<String, Value>, key: &str) {
    let number = match key.split_once('/') {
        Some((outer, inner)) => fields.get(outer).and_then(|outer| outer.get(inner)),
        None => fields.get(key),
    };
    let Some(number) = number.cloned() else {
        return;
    };
    if let Some(marks) = fields
        .entry(UNCHECKED)
        .or_insert_with(|| json!({}))
        .as_object_mut()
    {
        marks.insert(key.to_owned(), number);
    }
}

/// Whether the source is one whose revolve angles were only ever named after a comparison.
pub(super) fn always_compared(ctx: &Context) -> bool {
    ctx.source
        .and_then(|model| model.ir.source.as_ref())
        .is_some_and(|source| source.format() == "creo")
}

/// Writes each unchecked name that no comparison refuted, where its field still holds the
/// number it was offered for, and removes the marks.
fn write_unchecked(features: &mut [Value]) {
    for feature in features {
        let Some(Value::Object(marks)) = feature
            .as_object_mut()
            .and_then(|fields| fields.remove(UNCHECKED))
        else {
            continue;
        };
        for (key, number) in marks {
            let name = feature
                .get(NAMES)
                .and_then(|names| names.get(&key))
                .cloned();
            if let (Some(name), Some(slot)) = (name, feature.pointer_mut(&format!("/{key}"))) {
                if *slot == number {
                    *slot = name;
                }
            }
        }
    }
}

/// Removes the offers from features that are written or handed out without a comparison. The
/// unchecked names are written first.
pub(crate) fn drop_names(features: &mut [Value]) {
    write_unchecked(features);
    for fields in features.iter_mut().filter_map(Value::as_object_mut) {
        fields.remove(NAMES);
    }
}

/// An offered name: the feature, its field, the name, and the number the field holds.
struct Offer {
    at: usize,
    key: String,
    name: Value,
    number: Value,
}

impl Offer {
    fn write(&self, history: &mut History, value: &Value) {
        if let Some(slot) = history
            .features
            .get_mut(self.at)
            .and_then(|feature| feature.pointer_mut(&format!("/{}", self.key)))
        {
            *slot = value.clone();
        }
    }
}

fn offers(history: &History) -> Vec<Offer> {
    // A suppressed feature, or one past the rollback bar, is not rebuilt, so nothing there
    // can be compared.
    let built = history.marker.unwrap_or(history.features.len());
    let mut offers = Vec::new();
    for (at, feature) in history.features.iter().enumerate().take(built) {
        if feature.get("suppressed").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        for (key, name) in feature
            .get(NAMES)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if let Some(number) = feature.pointer(&format!("/{key}")) {
                offers.push(Offer {
                    at,
                    key: key.clone(),
                    name: name.clone(),
                    number: number.clone(),
                });
            }
        }
    }
    offers
}

/// Equal numbers replay to equal measures, so only rounding is allowed for. A wider margin
/// would pass a parameter that holds a slightly different value on a large part.
fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(1.0)
}

/// Whether two replays give the same bodies: center, box, volume and face count of each.
/// Nothing compares where a measure is missing or there is no body.
fn same_bodies(number: &[Placed], named: &[Placed]) -> bool {
    let point = |a: Option<[f64; 3]>, b: Option<[f64; 3]>| match (a, b) {
        (Some(a), Some(b)) => a.into_iter().zip(b).all(|(a, b)| close(a, b)),
        _ => false,
    };
    !number.is_empty()
        && number.len() == named.len()
        && number.iter().zip(named).all(|(a, b)| {
            point(a.center, b.center)
                && point(a.lengths, b.lengths)
                && matches!((a.volume, b.volume), (Some(a), Some(b)) if close(a, b))
                && a.faces == b.faces
        })
}

/// What SolidCraft's replay of a history gave.
#[derive(Debug)]
pub(crate) enum Rebuilt {
    Bodies(Vec<Placed>),
    /// It refused a feature.
    Refused,
    /// There is no evaluator, or it gave no answer.
    Unanswered,
}

/// What [`settle`] left as numbers.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Settled {
    /// The offered values that keep their number.
    pub(crate) kept: usize,
    /// Whether some of them keep it because the check used all its rebuilds.
    pub(crate) limited: bool,
}

/// How a rebuild with a group of names compares with the one with numbers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Same,
    Differs,
    /// The evaluator gave no answer.
    Unknown,
}

/// The rebuilds with names, compared with the one with numbers.
struct Trials<'a, F> {
    number: &'a [Placed],
    rebuild: F,
    left: usize,
    time: Duration,
    unanswered: usize,
}

impl<F: FnMut(&History, Duration) -> (Rebuilt, Duration)> Trials<'_, F> {
    /// Writes the names of `group`, and takes them back unless the rebuild is the same. `None`
    /// when no rebuild is left.
    fn write(&mut self, history: &mut History, group: &[Offer]) -> Option<Verdict> {
        if self.unanswered == 0 || self.time.is_zero() {
            return None;
        }
        self.left = self.left.checked_sub(1)?;
        for offer in group {
            offer.write(history, &offer.name);
        }
        let (rebuilt, took) = (self.rebuild)(history, self.time);
        // Where the clock does not run (the wasm plugin), only the count limits the check.
        self.time = self.time.saturating_sub(took);
        let verdict = match rebuilt {
            Rebuilt::Bodies(named) if same_bodies(self.number, &named) => Verdict::Same,
            Rebuilt::Bodies(_) | Rebuilt::Refused => Verdict::Differs,
            Rebuilt::Unanswered => {
                self.unanswered = self.unanswered.saturating_sub(1);
                Verdict::Unknown
            }
        };
        if verdict != Verdict::Same {
            for offer in group {
                offer.write(history, &offer.number);
            }
        }
        Some(verdict)
    }

    fn at_limit(&self) -> bool {
        self.left == 0 || self.time.is_zero()
    }
}

/// The groups of offers, as ranges, still to be halved and those a comparison showed to differ.
#[derive(Default)]
struct Search {
    /// Each with whether its names are known to differ.
    queue: VecDeque<(Range<usize>, bool)>,
    differing: Vec<Range<usize>>,
}

impl Search {
    fn narrow(&mut self, group: Range<usize>, differs: bool) {
        if differs {
            self.differing.push(group.clone());
        }
        if group.len() > 1 {
            self.queue.push_back((group, differs));
        }
    }

    /// Halves the queued groups, the largest first. Returns whether the limit stopped it.
    fn halve<F: FnMut(&History, Duration) -> (Rebuilt, Duration)>(
        &mut self,
        history: &mut History,
        offers: &[Offer],
        trials: &mut Trials<'_, F>,
    ) -> bool {
        while let Some((group, differs)) = self.queue.pop_front() {
            let middle = group.start.saturating_add(group.len() / 2);
            let (first, second) = (group.start..middle, middle..group.end);
            let Some(one) = trials.write(history, offers.get(first.clone()).unwrap_or_default())
            else {
                return trials.at_limit();
            };
            if one == Verdict::Same {
                // With the first half written, the second half's names are the group's again.
                self.narrow(second, differs);
                continue;
            }
            let Some(other) = trials.write(history, offers.get(second.clone()).unwrap_or_default())
            else {
                self.narrow(first, one == Verdict::Differs);
                return trials.at_limit();
            };
            // Where the second half is written and the group differed, the first half differs.
            let first_differs = one == Verdict::Differs || (differs && other == Verdict::Same);
            self.narrow(first, first_differs);
            if other != Verdict::Same {
                self.narrow(second, other == Verdict::Differs);
            }
        }
        false
    }

    /// Unmarks the names of every differing group that no smaller differing group accounts
    /// for: a single name that differs, or a group the check could not narrow down, any of
    /// whose names may be the one. So none of them is written without being compared.
    fn unmark(&self, history: &mut History, offers: &[Offer]) {
        let within = |inner: &Range<usize>, outer: &Range<usize>| {
            inner != outer && outer.start <= inner.start && inner.end <= outer.end
        };
        for group in &self.differing {
            if self.differing.iter().any(|other| within(other, group)) {
                continue;
            }
            for offer in offers.get(group.clone()).unwrap_or_default() {
                if let Some(marks) = history
                    .features
                    .get_mut(offer.at)
                    .and_then(|feature| feature.get_mut(UNCHECKED))
                    .and_then(Value::as_object_mut)
                {
                    marks.remove(&offer.key);
                }
            }
        }
    }
}

/// Writes the offered names that compare the same, and unmarks those a comparison spoke
/// against. Returns whether the check stopped at its limit.
fn compare(
    history: &mut History,
    offers: &[Offer],
    ceiling: Duration,
    mut rebuild: impl FnMut(&History, Duration) -> (Rebuilt, Duration),
) -> bool {
    let (Rebuilt::Bodies(number), took) = rebuild(history, ceiling) else {
        return false;
    };
    // Bodies without a measure compare with nothing, not even themselves.
    if !same_bodies(&number, &number) {
        return false;
    }
    let time = if took.is_zero() {
        ceiling
    } else {
        took.saturating_mul(REPLAY_MULTIPLE).min(ceiling)
    };
    let mut trials = Trials {
        number: &number,
        rebuild,
        left: REBUILDS,
        time,
        unanswered: UNANSWERED,
    };
    let Some(all) = trials.write(history, offers) else {
        return trials.at_limit();
    };
    if all == Verdict::Same {
        return false;
    }
    let mut search = Search::default();
    search.narrow(0..offers.len(), all == Verdict::Differs);
    let limited = search.halve(history, offers, &mut trials);
    search.unmark(history, offers);
    limited
}

/// Writes the offered names, in at most [`REBUILDS`] rebuilds with names and in limited time
/// (see [`REPLAY_MULTIPLE`]). `rebuild` replays a history within a timeout and says how long
/// that took.
///
/// A new name is written only where it rebuilds as its number does. A name written before
/// names were compared (see [`offer_unchecked`]) is written too where no comparison is
/// possible or answered, and keeps its number where a comparison spoke against it: it differs,
/// or it is in a differing group the check could not narrow down.
pub(crate) fn settle(
    history: &mut History,
    ceiling: Duration,
    rebuild: impl FnMut(&History, Duration) -> (Rebuilt, Duration),
) -> Settled {
    let offers = offers(history);
    let limited = !offers.is_empty() && compare(history, &offers, ceiling, rebuild);
    write_unchecked(&mut history.features);
    let kept = offers
        .iter()
        .filter(|offer| {
            history
                .features
                .get(offer.at)
                .and_then(|feature| feature.pointer(&format!("/{}", offer.key)))
                != Some(&offer.name)
        })
        .count();
    Settled {
        kept,
        limited: limited && kept > 0,
    }
}

/// A feature value that can follow a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Slot {
    FilletRadius,
    ChamferDistance,
    ShellThickness,
    RevolveAngle,
    /// The one distance of an extrude that runs to one side.
    ExtrudeSide,
    /// The distance along the stated direction of an extrude with two sides.
    ExtrudeEnd,
    /// The distance against the stated direction.
    ExtrudeStart,
    /// The distance of a symmetric extrude, where the design states the total.
    ExtrudeTotal,
    FlangeHeight,
    FlangeAngle,
    FlangeRadius,
}

fn tag(value: &Value) -> Option<&str> {
    value.get("kind").and_then(Value::as_str)
}

/// The stored dimensions of `slot` in `operation`. A feature can state several: one per edge
/// group, or one per side. Each side of an extrude has its own slot, since both can hold the
/// same number.
fn dimensions(operation: &Value, slot: Slot) -> Vec<&Value> {
    let Some(value) = operation.get("value") else {
        return Vec::new();
    };
    let expected = match slot {
        Slot::FilletRadius => "fillet",
        Slot::ChamferDistance => "chamfer",
        Slot::ShellThickness => "shell",
        Slot::RevolveAngle => "revolve",
        Slot::ExtrudeSide | Slot::ExtrudeEnd | Slot::ExtrudeStart | Slot::ExtrudeTotal => "extrude",
        Slot::FlangeHeight | Slot::FlangeAngle | Slot::FlangeRadius => {
            let path = match slot {
                Slot::FlangeHeight => "/kind/value/height/value",
                Slot::FlangeAngle => "/kind/value/angle",
                _ => "/kind/value/bend/radius",
            };
            return value
                .get("kind")
                .filter(|kind| tag(kind) == Some("flange"))
                .and_then(|_| value.pointer(path))
                .into_iter()
                .collect();
        }
    };
    if tag(operation) != Some(expected) {
        return Vec::new();
    }
    let limits = |sides: &[&str]| -> Vec<&Value> {
        value
            .get("span")
            .filter(|span| tag(span) == Some("between"))
            .into_iter()
            .flat_map(|span| sides.iter().filter_map(move |side| span.get(*side)))
            .filter(|limit| tag(limit) == Some("amount"))
            .filter_map(|limit| limit.get("value"))
            .collect()
    };
    let sets = || {
        value
            .get("sets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    match slot {
        Slot::FilletRadius => sets()
            .filter_map(|set| set.pointer("/section/size"))
            .filter(|size| tag(size) == Some("radius"))
            .filter_map(|size| size.get("value"))
            .collect(),
        Slot::ChamferDistance => sets()
            .filter_map(|set| set.get("size"))
            .filter(|size| tag(size) == Some("distance"))
            .filter_map(|size| size.get("value"))
            .collect(),
        Slot::ShellThickness => value
            .get("thickness")
            .and_then(|thickness| match tag(thickness) {
                Some("one_side") => thickness.pointer("/value/value"),
                Some("symmetric") => thickness.get("value"),
                _ => None,
            })
            .into_iter()
            .collect(),
        Slot::RevolveAngle => {
            let Some(span) = value.get("span") else {
                return Vec::new();
            };
            match tag(span) {
                Some("symmetric") => span.get("amount").into_iter().collect(),
                _ => limits(&["start", "end"]),
            }
        }
        Slot::ExtrudeSide => limits(&["start", "end"]),
        Slot::ExtrudeEnd => limits(&["end"]),
        Slot::ExtrudeStart => limits(&["start"]),
        // No parameter holds the total of an amount measured per side.
        Slot::ExtrudeTotal => value
            .get("span")
            .filter(|span| tag(span) == Some("symmetric"))
            .filter(|span| {
                matches!(
                    span.get("measure").and_then(Value::as_str),
                    Some("total" | "whole")
                )
            })
            .and_then(|span| span.get("amount"))
            .into_iter()
            .collect(),
        Slot::FlangeHeight | Slot::FlangeAngle | Slot::FlangeRadius => Vec::new(),
    }
}

/// A stored dimension: its value in design units (mm, radians), and the parameter it binds.
struct Stated<'a> {
    value: f64,
    bound: Option<(&'a Value, &'a str, bool)>,
}

fn stated<'a>(design: &'a Value, dimension: &'a Value) -> Option<Stated<'a>> {
    let payload = dimension.get("value")?;
    let negated = match dimension.get("kind")?.as_str()? {
        "literal" => {
            return Some(Stated {
                value: payload.as_f64()?,
                bound: None,
            })
        }
        "parameter" => false,
        "negated" => true,
        _ => return None,
    };
    let row = parameter_row(design, payload.as_str()?)?;
    let id = row.get("id")?.as_str()?;
    let value = row.pointer("/value/value")?.as_f64()?;
    Some(Stated {
        value: if negated { -value } else { value },
        bound: Some((row, id, negated)),
    })
}

/// Whether the parameter `row` declares the quantity `slot` takes.
fn takes(row: &Value, slot: Slot) -> bool {
    let power = |name: &str| {
        row.pointer("/kind/value")
            .and_then(|quantity| quantity.get(name))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    let (length, angle) = match slot {
        Slot::RevolveAngle | Slot::FlangeAngle => (0, 1),
        _ => (1, 0),
    };
    row.pointer("/kind/kind").and_then(Value::as_str) == Some("quantity")
        && (
            power("length"),
            power("angle"),
            power("mass"),
            power("time"),
        ) == (length, angle, 0, 0)
}

/// Whether the parameter `row` is a dimension of a feature other than `feature`. A user
/// parameter and a spreadsheet cell are no feature's dimension.
fn of_another_feature(design: &Value, row: &Value, feature: &str) -> bool {
    let Some(owner) = row
        .get("owner")
        .filter(|owner| tag(owner) == Some("feature"))
        .and_then(|owner| owner.get("value"))
        .and_then(Value::as_str)
    else {
        return false;
    };
    unqualified_id(owner) != unqualified_id(feature)
        && !design
            .get("spreadsheets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|sheet| sheet.get("cells")?.as_array())
            .flatten()
            .any(|cell| cell.get("parameter") == row.get("id"))
}

/// The expression for `feature`'s `slot`, whose number is `magnitude` (mm or radians), where
/// the design binds that number to a parameter the history writes: the parameter's written
/// name, inside `abs()` when the parameter is signed, since the feature states its direction
/// separately. `None` keeps the number: a full turn (a later edit of it would take a side
/// nothing has proven), no binding, another feature's dimension, a parameter left out or
/// holding another value, or a second dimension of the feature with this number and another
/// source.
pub(super) fn expression(
    ctx: &Context,
    feature: &Value,
    slot: Slot,
    magnitude: f64,
) -> Option<String> {
    let full_turn = slot == Slot::RevolveAngle && TAU - magnitude <= super::revolve::FULL_TURN;
    if full_turn {
        return None;
    }
    let id = feature.get("id")?.as_str()?;
    let mut records = ctx
        .design
        .get("features")?
        .as_array()?
        .iter()
        .filter(|record| record.get("id").and_then(Value::as_str) == Some(id));
    let (record, None) = (records.next()?, records.next()) else {
        return None;
    };
    let operation = record.pointer("/definition/operation")?;
    let mut found = None;
    for dimension in dimensions(operation, slot) {
        // A dimension that cannot be read could be the one this number came from.
        let stated = stated(ctx.design, dimension)?;
        if (stated.value.abs() - magnitude).abs() > 1e-9 * magnitude.max(1.0) {
            continue;
        }
        let (row, parameter, negated) = stated.bound?;
        if !takes(row, slot) || of_another_feature(ctx.design, row, id) {
            return None;
        }
        // The parameter's own sign, whichever way the dimension reads it.
        let signed = stated.value.is_sign_negative() != negated;
        if found.is_some_and(|other| other != (parameter, negated, signed)) {
            return None;
        }
        found = Some((parameter, negated, signed));
    }
    let (parameter, _, signed) = found?;
    let name = ctx.params.get(parameter)?;
    Some(if signed {
        format!("abs({name})")
    } else {
        name.clone()
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use std::collections::BTreeMap;
    use std::f64::consts::TAU;
    use std::io::Cursor;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use dutchman_core::Report;
    use serde_json::{json, Value};

    use super::{expression, settle, Rebuilt, Settled, Slot, NAMES, REBUILDS};
    use crate::history::{Context, History};
    use crate::verify::Placed;
    use crate::SolidCraftWriter;

    const SLOTS: [Slot; 11] = [
        Slot::FilletRadius,
        Slot::ChamferDistance,
        Slot::ShellThickness,
        Slot::RevolveAngle,
        Slot::ExtrudeSide,
        Slot::ExtrudeEnd,
        Slot::ExtrudeStart,
        Slot::ExtrudeTotal,
        Slot::FlangeHeight,
        Slot::FlangeAngle,
        Slot::FlangeRadius,
    ];

    fn bound(id: &str) -> Value {
        json!({"kind": "parameter", "value": id})
    }

    fn literal(value: f64) -> Value {
        json!({"kind": "literal", "value": value})
    }

    fn flange(value: Value) -> Value {
        json!({"kind": "sheet_metal", "value": {"kind": {"kind": "flange", "value": value}}})
    }

    fn operation(slot: Slot, dimension: &Value) -> Value {
        match slot {
            Slot::FilletRadius => json!({"kind": "fillet", "value": {"sets": [
                {"kind": "edges", "section": {"size": {"kind": "radius", "value": dimension}}}]}}),
            Slot::ChamferDistance => json!({"kind": "chamfer", "value": {"sets": [
                {"size": {"kind": "distance", "value": dimension}}]}}),
            Slot::ShellThickness => json!({"kind": "shell", "value": {"thickness":
                {"kind": "one_side", "value": {"value": dimension}}}}),
            Slot::RevolveAngle => json!({"kind": "revolve", "value": {"span": {"kind": "between",
                "start": {"kind": "at_origin"},
                "end": {"kind": "amount", "value": dimension}}}}),
            Slot::ExtrudeSide | Slot::ExtrudeEnd => json!({"kind": "extrude", "value": {"span":
                {"kind": "between", "start": {"kind": "at_origin"},
                    "end": {"kind": "amount", "value": dimension}}}}),
            Slot::ExtrudeStart => json!({"kind": "extrude", "value": {"span":
                {"kind": "between", "start": {"kind": "amount", "value": dimension},
                    "end": {"kind": "at_origin"}}}}),
            Slot::ExtrudeTotal => json!({"kind": "extrude", "value": {"span":
                {"kind": "symmetric", "amount": dimension, "measure": "total"}}}),
            Slot::FlangeHeight => flange(json!({"height":
                {"kind": "distance", "value": dimension}})),
            Slot::FlangeAngle => flange(json!({"angle": dimension})),
            Slot::FlangeRadius => flange(json!({"bend": {"radius": dimension}})),
        }
    }

    fn parameter(id: &str, slot: Slot, value: f64) -> Value {
        let (length, angle) = match slot {
            Slot::RevolveAngle | Slot::FlangeAngle => (0, 1),
            _ => (1, 0),
        };
        json!({"id": id, "kind": {"kind": "quantity",
                "value": {"length": length, "mass": 0, "angle": angle, "time": 0}},
            "value": {"kind": "number", "value": value}})
    }

    /// The expression of `slot` for a feature whose operation is `operation`, in a history
    /// that wrote the parameters `written` under the names given.
    fn written(
        slot: Slot,
        operation: &Value,
        parameters: Vec<Value>,
        written: &[(&str, &str)],
        magnitude: f64,
    ) -> Option<String> {
        let design = json!({"features": [{"id": "f", "definition": {"operation": operation}}],
            "parameters": parameters});
        let wire = json!({});
        let mut ctx = Context::new(&wire);
        ctx.design = &design;
        ctx.params = written
            .iter()
            .map(|(id, name)| ((*id).to_owned(), (*name).to_owned()))
            .collect::<BTreeMap<_, _>>();
        expression(&ctx, &json!({"id": "f"}), slot, magnitude)
    }

    #[test]
    fn each_feature_value_is_written_as_its_parameter() {
        for slot in SLOTS {
            let found = written(
                slot,
                &operation(slot, &bound("p")),
                vec![parameter("p", slot, 2.0)],
                &[("p", "d5")],
                2.0,
            );
            assert_eq!(found.as_deref(), Some("d5"), "{slot:?}");
        }
    }

    #[test]
    fn a_renamed_parameter_is_written_by_its_new_name() {
        let slot = Slot::FilletRadius;
        let found = written(
            slot,
            &operation(slot, &bound("p")),
            vec![parameter("p", slot, 2.0)],
            &[("p", "p_mm")],
            2.0,
        );
        assert_eq!(found.as_deref(), Some("p_mm"));
    }

    #[test]
    fn a_signed_parameter_gives_its_magnitude() {
        let slot = Slot::RevolveAngle;
        let found = written(
            slot,
            &operation(slot, &bound("p")),
            vec![parameter("p", slot, -1.0)],
            &[("p", "turn")],
            1.0,
        );
        assert_eq!(found.as_deref(), Some("abs(turn)"));
    }

    #[test]
    fn a_number_stays_a_number() {
        for slot in SLOTS {
            let held = vec![parameter("p", slot, 2.0)];
            let names = [("p", "d5")];
            let stated = operation(slot, &literal(2.0));
            assert_eq!(written(slot, &stated, held.clone(), &names, 2.0), None);
            let follows = operation(slot, &bound("p"));
            // The parameter was left out of the history.
            assert_eq!(written(slot, &follows, held.clone(), &[], 2.0), None);
            // The feature's number is not the parameter's.
            assert_eq!(written(slot, &follows, held, &names, 3.0), None);
        }
    }

    #[test]
    fn a_second_dimension_with_the_same_number_keeps_the_number() {
        let slot = Slot::FilletRadius;
        let mut stated = operation(slot, &bound("p"));
        let other = json!({"kind": "edges",
            "section": {"size": {"kind": "radius", "value": literal(2.0)}}});
        stated["value"]["sets"].as_array_mut().unwrap().push(other);
        let held = vec![parameter("p", slot, 2.0)];
        assert_eq!(written(slot, &stated, held, &[("p", "d5")], 2.0), None);
    }

    #[test]
    fn a_parameter_of_another_quantity_keeps_the_number() {
        let slot = Slot::ShellThickness;
        let held = vec![parameter("p", Slot::RevolveAngle, 2.0)];
        let stated = operation(slot, &bound("p"));
        assert_eq!(written(slot, &stated, held, &[("p", "d5")], 2.0), None);
    }

    #[test]
    fn a_full_turn_keeps_the_number() {
        let slot = Slot::RevolveAngle;
        let held = vec![parameter("p", slot, TAU)];
        let stated = operation(slot, &bound("p"));
        assert_eq!(written(slot, &stated, held, &[("p", "turn")], TAU), None);
    }

    const CEILING: Duration = Duration::from_secs(120);
    const TOOK: Duration = Duration::from_secs(1);

    /// Two fillets whose radii are offered the names `a` and `b`.
    fn offered() -> History {
        History {
            features: [(1, "a"), (2, "b")]
                .map(|(id, name)| json!({"id": id, "radius": "2 mm", NAMES: {"radius": name}}))
                .to_vec(),
            ..History::default()
        }
    }

    /// A replay whose volume is the radii's sum, where `a` is `value` mm and `b` is 2 mm,
    /// and which refuses the history when `a` has no value.
    fn replay(history: &History, value: Option<f64>) -> Rebuilt {
        let mut volume = 0.0;
        for feature in &history.features {
            volume += match (feature["radius"].as_str(), value) {
                (Some("a"), None) => return Rebuilt::Refused,
                (Some("a"), Some(value)) => value,
                _ => 2.0,
            };
        }
        body(Some(volume))
    }

    fn body(volume: Option<f64>) -> Rebuilt {
        Rebuilt::Bodies(vec![Placed {
            lengths: Some([1.0; 3]),
            center: Some([0.0; 3]),
            size: None,
            volume,
            faces: Some(6),
        }])
    }

    fn kept(kept: usize) -> Settled {
        Settled {
            kept,
            limited: false,
        }
    }

    /// `count` fillets, each offered the name `p<index>`, and the rebuilds a check of them
    /// takes where the names in `bad` give another radius.
    fn many(count: usize, bad: &[usize]) -> (History, Settled, usize) {
        let mut history = History {
            features: (0..count)
                .map(|at| json!({"id": at, "radius": "2 mm", NAMES: {"radius": format!("p{at}")}}))
                .collect(),
            ..History::default()
        };
        let mut rebuilds = 0;
        let settled = settle(&mut history, CEILING, |trial, _| {
            rebuilds += 1;
            let wrong = bad
                .iter()
                .filter(|at| trial.features[**at]["radius"] != "2 mm")
                .count();
            (body(Some(1000.0 + wrong as f64)), Duration::ZERO)
        });
        (history, settled, rebuilds)
    }

    fn radii(history: &History) -> Vec<&str> {
        history
            .features
            .iter()
            .filter_map(|feature| feature["radius"].as_str())
            .collect()
    }

    #[test]
    fn a_name_is_written_where_it_rebuilds_as_its_number_does() {
        let mut history = offered();
        assert_eq!(
            settle(&mut history, CEILING, |h, _| (replay(h, Some(2.0)), TOOK)),
            kept(0)
        );
        assert_eq!(radii(&history), ["a", "b"]);
    }

    #[test]
    fn a_refused_or_differing_name_keeps_its_number_alone() {
        for value in [None, Some(3.0)] {
            let mut history = offered();
            assert_eq!(
                settle(&mut history, CEILING, |h, _| (replay(h, value), TOOK)),
                kept(1)
            );
            assert_eq!(radii(&history), ["2 mm", "b"]);
        }
    }

    #[test]
    fn a_slightly_different_value_on_a_large_part_keeps_its_number() {
        // A fillet 0.01 mm off changes about 0.2 mm3 of a part of a million.
        let large = |history: &History, value: f64| {
            let mut rebuilt = replay(history, Some(value));
            if let Rebuilt::Bodies(bodies) = &mut rebuilt {
                for body in bodies {
                    body.volume = body.volume.map(|radii| 1e6 + 20.0 * (radii - 4.0));
                }
            }
            rebuilt
        };
        let mut history = offered();
        assert_eq!(
            settle(&mut history, CEILING, |h, _| (large(h, 2.01), TOOK)),
            kept(1)
        );
        assert_eq!(radii(&history), ["2 mm", "b"]);
    }

    /// Stands in for SolidCraft: each fillet adds to the volume by its radius, where `d5` is
    /// 2 mm and `d6` is 3 mm. It refuses a design that still carries the offered names. The
    /// first replay sleeps `first`, later ones `later`.
    #[derive(Debug, Default)]
    struct Host {
        first: Duration,
        later: Duration,
        calls: AtomicUsize,
    }

    impl crate::SolidCraftEvaluator for Host {
        fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(if call == 0 { self.first } else { self.later });
            let mut archive =
                zip::ZipArchive::new(Cursor::new(design)).map_err(|e| e.to_string())?;
            let doc: Value = serde_json::from_reader(
                archive
                    .by_name("document.json")
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            let mut volume = 0.0;
            for fillet in doc["features"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|row| row["type"] == "fillet")
            {
                if fillet.get(NAMES).is_some() {
                    return Err("the design carries the offered names".to_owned());
                }
                volume += match fillet["radius"].as_str() {
                    Some("2 mm" | "d5") => 10.0,
                    _ => 11.0,
                };
            }
            Ok(json!({"bodies": [{"volume_mm3": volume, "faces": 7,
                "bbox": {"min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 1.0]}}], "timeline": []}))
        }

        fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
            Err("no commands expected".to_owned())
        }
    }

    /// Settles one 2 mm fillet for each of `names` through the writer on `host`: the radii
    /// written and the number of notes.
    fn written_on(host: &Arc<Host>, timeout: Duration, names: &[&str]) -> (Vec<String>, usize) {
        let model = crate::testing::from_format("creo");
        let step = crate::step::restate_for_imports(&model, &mut Report::default()).unwrap();
        let writer = SolidCraftWriter::default()
            .evaluator(host.clone())
            .timeout(timeout);
        let mut history = History {
            features: (1_u64..)
                .zip(names)
                .map(|(id, name)| {
                    json!({"id": id, "name": format!("Round{id}"), "type": "fillet",
                        "suppressed": false, "radius": "2 mm", NAMES: {"radius": name}})
                })
                .collect(),
            next_id: 100,
            ..History::default()
        };
        let mut report = Report::default();
        writer.settle_names(&model, &mut history, &step, None, &mut report);
        let written = radii(&history).into_iter().map(str::to_owned).collect();
        (written, report.losses().len())
    }

    #[test]
    fn the_writer_keeps_a_name_only_where_its_replay_matches() {
        for (name, written, notes) in [("d5", "d5", 0), ("d6", "2 mm", 1)] {
            let found = written_on(&Arc::default(), CEILING, &[name]);
            assert_eq!(found, (vec![written.to_owned()], notes), "{name}");
        }
    }

    /// A host whose first replay is slow enough that the later ones fit their allowance.
    fn steady() -> Arc<Host> {
        Arc::new(Host {
            first: Duration::from_millis(100),
            ..Host::default()
        })
    }

    #[test]
    fn names_that_all_match_take_one_replay() {
        let host = steady();
        let (written, notes) = written_on(&host, CEILING, &["d5"; 16]);
        assert_eq!((written, notes), (vec!["d5".to_owned(); 16], 0));
        assert_eq!(host.calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn one_failing_name_among_many_is_found_by_halves() {
        let host = steady();
        let mut names = ["d5"; 16];
        names[5] = "d6";
        let mut expected = vec!["d5".to_owned(); 16];
        expected[5] = "2 mm".to_owned();
        assert_eq!(written_on(&host, CEILING, &names), (expected, 1));
        // The numbers, all names, then six groups.
        assert_eq!(host.calls.load(Ordering::SeqCst), 8);
    }

    #[test]
    fn names_not_proven_within_the_allowance_stay_numbers() {
        // The replay of all names outlasts one replay's timeout, so no half is tried.
        let host = Arc::new(Host {
            later: Duration::from_millis(150),
            ..Host::default()
        });
        let found = written_on(&host, Duration::from_millis(100), &["d5", "d6", "d5"]);
        assert_eq!(found, (vec!["2 mm".to_owned(); 3], 1));
        assert_eq!(host.calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn the_allowance_is_a_multiple_of_the_first_replay_up_to_one_timeout() {
        for (took, allowed) in [(1, 24), (60, 120)] {
            let mut timeouts = Vec::new();
            settle(&mut offered(), CEILING, |h, timeout| {
                timeouts.push(timeout);
                (replay(h, Some(2.0)), Duration::from_secs(took))
            });
            assert_eq!(timeouts, [CEILING, Duration::from_secs(allowed)]);
        }
        // With no clock the replays are counted instead.
        let mut history = History {
            features: (0..64)
                .map(|id| json!({"id": id, "radius": "2 mm", NAMES: {"radius": "a"}}))
                .collect(),
            ..History::default()
        };
        let mut calls = 0;
        let settled = settle(&mut history, CEILING, |h, _| {
            calls += 1;
            (replay(h, Some(3.0)), Duration::ZERO)
        });
        assert_eq!((settled.kept, calls), (64, REBUILDS + 1));
        assert!(settled.limited);
    }

    #[test]
    fn nothing_that_is_not_compared_takes_a_name() {
        let mut history = offered();
        assert_eq!(
            settle(&mut history, CEILING, |_, _| (Rebuilt::Unanswered, TOOK)),
            kept(2)
        );
        assert_eq!(radii(&history), ["2 mm", "2 mm"]);

        history.marker = Some(1);
        assert_eq!(
            settle(&mut history, CEILING, |h, _| (replay(h, Some(2.0)), TOOK)),
            kept(0)
        );
        assert_eq!(radii(&history), ["a", "2 mm"]);
    }
    /// The offered history, where `a` was written before names were compared.
    fn offered_before() -> History {
        let mut history = offered();
        if let Some(fields) = history.features[0].as_object_mut() {
            super::offer_unchecked(fields, "radius", "a".to_owned());
        }
        history
    }

    #[test]
    fn a_name_written_before_stays_where_nothing_is_compared() {
        let mut history = offered_before();
        let settled = settle(&mut history, CEILING, |_, _| (Rebuilt::Unanswered, TOOK));
        assert_eq!(settled, kept(1));
        assert_eq!(radii(&history), ["a", "2 mm"]);
        assert!(history.features[0].get(super::UNCHECKED).is_none());

        // An evaluator that stops answering after the numbers.
        let mut history = offered_before();
        let settled = settle(&mut history, CEILING, |trial, _| {
            let rebuilt = if radii(trial) == ["2 mm", "2 mm"] {
                body(Some(4.0))
            } else {
                Rebuilt::Unanswered
            };
            (rebuilt, TOOK)
        });
        assert_eq!(settled, kept(1));
        assert_eq!(radii(&history), ["a", "2 mm"]);
    }

    #[test]
    fn the_limit_inside_a_differing_group_keeps_every_number_of_it() {
        // The check's time runs out on the first rebuild with names, before it is known which
        // of the two names differs.
        let mut history = offered_before();
        let settled = settle(&mut history, CEILING, |h, _| {
            (replay(h, Some(3.0)), CEILING)
        });
        assert_eq!((settled.kept, settled.limited), (2, true));
        assert_eq!(radii(&history), ["2 mm", "2 mm"]);
    }

    #[test]
    fn an_evaluator_silent_after_a_difference_keeps_every_number_of_the_group() {
        let mut history = offered_before();
        let mut rebuilds = 0;
        let settled = settle(&mut history, CEILING, |_, _| {
            rebuilds += 1;
            let rebuilt = match rebuilds {
                1 => body(Some(4.0)),
                2 => body(Some(5.0)),
                _ => Rebuilt::Unanswered,
            };
            (rebuilt, Duration::ZERO)
        });
        assert_eq!((settled, rebuilds), (kept(2), 4));
        assert_eq!(radii(&history), ["2 mm", "2 mm"]);
    }

    #[test]
    fn a_name_written_before_keeps_its_number_where_the_rebuild_differs() {
        for value in [None, Some(3.0)] {
            let mut history = offered_before();
            let settled = settle(&mut history, CEILING, |h, _| (replay(h, value), TOOK));
            assert_eq!(settled, kept(1));
            assert_eq!(radii(&history), ["2 mm", "b"]);
        }
    }

    #[test]
    fn the_writer_with_verification_off_writes_only_names_written_before() {
        let model = crate::testing::from_format("f3d");
        let step = crate::step::restate_for_imports(&model, &mut Report::default()).unwrap();
        let writer = SolidCraftWriter::default().verification(crate::Verification::Off);
        let mut history = offered_before();
        for (id, feature) in (1_u64..).zip(&mut history.features) {
            feature["name"] = json!(format!("Round{id}"));
            feature["type"] = json!("fillet");
            feature["suppressed"] = json!(false);
        }
        history.next_id = 100;
        let mut report = Report::default();
        writer.settle_names(&model, &mut history, &step, None, &mut report);
        assert_eq!(radii(&history), ["a", "2 mm"]);
        assert_eq!(report.losses().len(), 1);
    }

    #[test]
    fn hundreds_of_agreeing_names_cost_two_rebuilds() {
        let (history, settled, rebuilds) = many(300, &[]);
        assert_eq!((settled, rebuilds), (kept(0), 2));
        assert_eq!(history.features[299]["radius"], "p299");
    }

    #[test]
    fn one_differing_name_among_hundreds_keeps_its_number_alone() {
        for bad in [0, 149, 299] {
            let (history, settled, rebuilds) = many(300, &[bad]);
            assert_eq!(settled, kept(1), "{bad}");
            assert!(rebuilds <= 2 + 2 * 9, "{bad}: {rebuilds}");
            for (at, feature) in history.features.iter().enumerate() {
                let named = feature["radius"] != "2 mm";
                assert_eq!(named, at != bad, "{bad}: {feature}");
            }
        }
    }

    #[test]
    fn the_check_stops_at_its_limit_with_numbers_for_the_rest() {
        let bad: Vec<usize> = (0..300).step_by(3).collect();
        let (history, settled, rebuilds) = many(300, &bad);
        assert_eq!(rebuilds, REBUILDS + 1);
        assert!(settled.limited);
        assert!(bad
            .iter()
            .all(|at| history.features[*at]["radius"] == "2 mm"));
        let numbers = history
            .features
            .iter()
            .filter(|feature| feature["radius"] == "2 mm")
            .count();
        assert_eq!(settled.kept, numbers);
    }

    #[test]
    fn a_silent_evaluator_ends_the_check_early() {
        let mut history = offered();
        let mut rebuilds = 0;
        let settled = settle(&mut history, CEILING, |trial, _| {
            rebuilds += 1;
            let rebuilt = if radii(trial) == ["2 mm", "2 mm"] {
                body(Some(4.0))
            } else {
                Rebuilt::Unanswered
            };
            (rebuilt, Duration::ZERO)
        });
        assert_eq!((settled, rebuilds), (kept(2), 3));
        assert_eq!(radii(&history), ["2 mm", "2 mm"]);
    }

    #[test]
    fn bodies_without_a_measure_confirm_no_name() {
        let mut history = offered();
        let mut rebuilds = 0;
        let settled = settle(&mut history, CEILING, |_, _| {
            rebuilds += 1;
            (body(None), TOOK)
        });
        assert_eq!((settled, rebuilds), (kept(2), 1));
        assert_eq!(radii(&history), ["2 mm", "2 mm"]);
    }

    #[test]
    fn another_features_dimension_keeps_the_number() {
        let slot = Slot::ExtrudeSide;
        let stated = operation(slot, &bound("p"));
        let names = [("p", "d5")];
        for (owner, expected) in [
            (json!({"kind": "feature", "value": "f"}), Some("d5")),
            (json!({"kind": "feature", "value": "g"}), None),
            // A property of a container is no feature's dimension.
            (json!({"kind": "container", "value": "g"}), Some("d5")),
        ] {
            let mut row = parameter("p", slot, 2.0);
            row["owner"] = owner.clone();
            let found = written(slot, &stated, vec![row], &names, 2.0);
            assert_eq!(found.as_deref(), expected, "{owner}");
        }
    }

    #[test]
    fn a_side_takes_only_its_own_dimension() {
        let mut stated = operation(Slot::ExtrudeEnd, &bound("p"));
        stated["value"]["span"]["start"] = json!({"kind": "amount", "value": bound("q")});
        // Both sides hold the same number.
        let held = || {
            ["p", "q"]
                .map(|id| parameter(id, Slot::ExtrudeEnd, 2.0))
                .to_vec()
        };
        let names = [("p", "along"), ("q", "against")];
        for (slot, name) in [(Slot::ExtrudeEnd, "along"), (Slot::ExtrudeStart, "against")] {
            let found = written(slot, &stated, held(), &names, 2.0);
            assert_eq!(found.as_deref(), Some(name));
        }
    }

    #[test]
    fn an_amount_measured_per_side_names_no_total() {
        let slot = Slot::ExtrudeTotal;
        let mut stated = operation(slot, &bound("p"));
        stated["value"]["span"]["measure"] = json!("per_side");
        let held = vec![parameter("p", slot, 2.0)];
        assert_eq!(written(slot, &stated, held, &[("p", "d5")], 2.0), None);
    }
}
