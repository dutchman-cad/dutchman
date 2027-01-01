//! Edges that lie off their faces, as SolidCraft measures them when it reads a STEP import.
//!
//! The design opens with every face, but a body whose edges leave its faces has surfaces that
//! may be wrong there. Only SolidCraft's measured distance counts; the fit tolerance a source
//! reader states is never used.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};
use std::time::Duration;

use dutchman_core::{time::Instant, EdgeGap, Report, Severity, Stage};
use serde_json::{json, Value};

use crate::tolerances::{EDGE_GAP_NOTE_MM, EDGE_GAP_PARTIAL_DIAGONAL, EDGE_GAP_PARTIAL_MM};
use crate::{SolidCraftEvaluator, GEOMETRY};

const COUNT: &str = " edges lie off their faces' surfaces";
/// The kind SolidCraft gives such a note in its list of what the imports noted.
const REPAIRED: &str = "repaired";
/// The note of a SolidCraft that states the gap itself.
const GAP: &str = " (up to ";
const COVERED: &str = "): their tolerances cover the gaps";
/// The note of SolidCraft up to 0.70, which states the largest tolerance it gave an edge.
const PAST: &str = " by more than ";
const TOLERANCE: &str = " mm: their tolerances are the gaps they have (up to ";
const END: &str = " mm)";

/// SolidCraft up to 0.70 gives an edge this many times its gap as its tolerance.
const TOLERANCE_PER_GAP: f64 = 3.0;
/// Past a gap of a third of a millimeter it can give only this many times the gap.
const TOLERANCE_PER_LARGE_GAP: f64 = 1.5;
/// The smallest tolerance in millimeters that such a large gap can have.
const LARGE_GAP_TOLERANCE_MM: f64 = 0.5;

/// The largest gap in millimeters that an edge with this `tolerance` can have.
fn gap_within(tolerance: f64) -> f64 {
    if tolerance < LARGE_GAP_TOLERANCE_MM {
        tolerance / TOLERANCE_PER_GAP
    } else {
        tolerance / TOLERANCE_PER_LARGE_GAP
    }
}

/// The label SolidCraft wrote. An entity number is not a body name or a kernel id.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Solid {
    Named(String),
    Entity(u64),
}

/// One body's line.
#[derive(Clone, Debug, PartialEq)]
struct Found {
    solid: Solid,
    edges: u64,
    largest_mm: f64,
}

/// A positive, finite number written as digits, with or without an exponent.
fn number(text: &str) -> Option<f64> {
    if !text.starts_with(|c: char| c.is_ascii_digit())
        || !text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | '-' | '+'))
    {
        return None;
    }
    text.parse()
        .ok()
        .filter(|v: &f64| v.is_finite() && *v > 0.0)
}

/// What follows the opening quote of the last solid that `head`, the start of a warning,
/// begins a note about. A note starts the warning or follows "; ".
pub(crate) fn solid_label(head: &str) -> Option<&str> {
    const LABEL: &str = "solid '";
    let start = head
        .match_indices(LABEL)
        .map(|(start, _)| start)
        .filter(|start| {
            head.get(..*start)
                .is_some_and(|before| before.is_empty() || before.ends_with("; "))
        })
        .last()?;
    head.get(start.checked_add(LABEL.len())?..)
}

/// The last solid a note starts with, consuming a quoted name before looking for another
/// note. A name may itself contain an apostrophe, a hash, or text resembling another label.
fn note_solid(mut head: &str) -> Option<Solid> {
    const LABEL: &str = "solid ";
    let mut solid = None;
    while let Some((at, _)) = head.match_indices(LABEL).find(|(at, _)| {
        head.get(..*at)
            .is_some_and(|before| before.is_empty() || before.ends_with("; "))
    }) {
        let label = head.get(at.checked_add(LABEL.len())?..)?;
        let parsed = if let Some(quoted) = label.strip_prefix('\'') {
            quoted
                .split_once("': ")
                .filter(|(name, _)| !name.contains("; solid '"))
                .map(|(name, rest)| (Solid::Named(name.to_owned()), rest))
        } else {
            (|| {
                let (id, rest) = label.strip_prefix('#')?.split_once(": ")?;
                if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
                    return None;
                }
                let id = id.parse().ok().filter(|id: &u64| *id > 0)?;
                Some((Solid::Entity(id), rest))
            })()
        };
        match parsed {
            Some((found, rest)) => {
                solid = Some(found);
                head = rest;
            }
            None => {
                solid = None;
                head = label;
            }
        }
    }
    solid
}

/// The largest gap in millimeters that a note states after its count of edges.
fn largest_gap(note: &str) -> Option<f64> {
    if let Some(rest) = note.strip_prefix(PAST) {
        let (past, rest) = rest.split_once(TOLERANCE)?;
        number(past)?;
        let (tolerance, _) = rest.split_once(END)?;
        return Some(gap_within(number(tolerance)?));
    }
    let (stated, _) = note.strip_prefix(GAP)?.split_once(COVERED)?;
    // Where the edge with that gap runs may follow it.
    let (gap, place) = stated.split_once(" mm")?;
    if !(place.is_empty() || place.starts_with(", the edge from ")) {
        return None;
    }
    number(gap)
}

/// The gaps `warning` states. It may name several solids, and other notes about a solid may
/// stand before or after its gap.
fn parse(warning: &str) -> Vec<Found> {
    warning
        .match_indices(COUNT)
        .filter_map(|(at, _)| {
            let before = warning.get(..at)?;
            let digits = before.trim_end_matches(|c: char| c.is_ascii_digit()).len();
            let (head, count) = before.split_at_checked(digits)?;
            if !(head.ends_with(": ") || head.ends_with("; ")) {
                return None;
            }
            let solid = note_solid(head)?;
            let largest_mm = largest_gap(warning.get(at.checked_add(COUNT.len())?..)?)?;
            Some(Found {
                solid,
                edges: count.parse().ok().filter(|edges: &u64| *edges > 0)?,
                largest_mm,
            })
        })
        .collect()
}

/// How many notes SolidCraft left out of `warning`: it ends "(+N more)".
fn left_out(warning: &str) -> Option<usize> {
    let (_, count) = warning.strip_suffix(" more)")?.rsplit_once(" (+")?;
    if !count.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    count.parse().ok()
}

/// The notes that the warnings of the steps `live` leave out, from the list SolidCraft gives of
/// what its imports noted about the bodies. `None` when it may lack an edge that lies off its
/// faces: an older SolidCraft and the full evaluation give no such list.
///
/// Such a note is about a body, and the list has it as long as that body is there: in a design
/// of imports and sketches alone. After other steps the list has every note if it holds as many
/// of this kind as the warnings leave out. Entries of other kinds don't count: a lost part is
/// always named in the warning. The warnings count a note twice that two bodies share, so a
/// lower number says nothing.
fn noted_elsewhere<'a>(result: &'a Value, live: &[&'a Value]) -> Option<BTreeSet<&'a str>> {
    let defects = result.get("defects")?.as_array()?;
    let warnings: Vec<&str> = live.iter().filter_map(|row| warning(row)).collect();
    let hidden = warnings
        .iter()
        .filter_map(|warning| left_out(warning))
        .try_fold(0_usize, usize::checked_add)?;
    let notes: BTreeSet<&str> = defects
        .iter()
        .filter(|defect| defect.get("kind").and_then(Value::as_str) == Some(REPAIRED))
        .filter_map(|defect| defect.get("detail")?.as_str())
        .filter(|note| !warnings.iter().any(|warning| warning.contains(note)))
        .collect();
    let untouched = live.iter().all(|row| {
        let kind = row.get("type").and_then(Value::as_str);
        matches!(kind, Some("BaseFeature" | "Sketch"))
    });
    let complete = || untouched && listed(defects, &warnings).is_some();
    (notes.len() == hidden || complete()).then_some(notes)
}

/// The gaps that the list `defects` names while every imported body is still there. `None` when
/// one that `shown` names is missing. SolidCraft notes a gap as it makes the part a body, so a
/// part that it doesn't import has none.
fn listed(defects: &[Value], shown: &[&str]) -> Option<Vec<Found>> {
    let gaps: Vec<Found> = defects
        .iter()
        .filter_map(|defect| defect.get("detail")?.as_str())
        .flat_map(parse)
        .collect();
    let mut shown = shown.iter().flat_map(|warning| parse(warning));
    shown.all(|gap| gaps.contains(&gap)).then_some(gaps)
}

/// The gaps of the imports `cut`, each from the list SolidCraft gives when the design is rolled
/// back to just after it: no later step has used its bodies up there. One opening of the design
/// answers for all of them. An import leaves `cut` when its list is known to be complete.
fn noted_after_each(
    design: &[u8],
    cli: &(impl SolidCraftEvaluator + ?Sized),
    timeout: Duration,
    live: &[&Value],
    cut: &mut BTreeSet<u64>,
) -> Vec<Found> {
    let mut found = Vec::new();
    if !cli.supports_measured_rollbacks() {
        return found;
    }
    let imports: Vec<(u64, &str)> = live
        .iter()
        .filter_map(|row| Some((row.get("id")?.as_u64()?, warning(row)?)))
        .filter(|(id, _)| cut.contains(id))
        .collect();
    let commands: Vec<Value> = imports
        .iter()
        .flat_map(|(id, _)| {
            [
                json!({"command": "timeline.roll_to", "params": {"feature": id}}),
                json!({"command": "document.inspect", "params": {"timeline": "summary"}}),
            ]
        })
        .collect();
    let answers = cli
        .run(design, &commands, timeout, "notes after each import")
        .unwrap_or_default();
    if answers.len() != commands.len() {
        return found;
    }
    for ((id, shown), answer) in imports.iter().zip(answers.iter().skip(1).step_by(2)) {
        let rows = answer.get("timeline").and_then(Value::as_array);
        let last = rows.into_iter().flatten().rfind(|row| is_live(row));
        if last.and_then(|row| row.get("id")?.as_u64()) != Some(*id) {
            continue;
        }
        let defects = answer.get("defects").and_then(Value::as_array);
        if let Some(gaps) = defects.and_then(|defects| listed(defects, &[shown])) {
            found.extend(gaps);
            cut.remove(id);
        }
    }
    found
}

/// Whether the step of the timeline `row` has a part in the design as it is shown.
fn is_live(row: &Value) -> bool {
    !["suppressed", "rolled_back"]
        .iter()
        .any(|key| row.get(key).and_then(Value::as_bool) == Some(true))
}

/// The import notes of a step, as far as SolidCraft shows them there.
fn warning(row: &Value) -> Option<&str> {
    row.get("warning")?.as_str()
}

/// Each body's box diagonal in millimeters, the largest where several share a name.
fn diagonals(result: &Value) -> BTreeMap<String, f64> {
    let mut found = BTreeMap::new();
    for body in result
        .get("bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let corner = |end: &str, axis: usize| {
            body.pointer(&format!("/bbox/{end}/{axis}"))
                .and_then(Value::as_f64)
        };
        let Some(squares) = (0..3)
            .map(|axis| Some((corner("max", axis)? - corner("min", axis)?).powi(2)))
            .sum::<Option<f64>>()
        else {
            continue;
        };
        let name = body.get("name").and_then(Value::as_str).unwrap_or("");
        let diagonal = found.entry(name.to_owned()).or_insert(0.0_f64);
        *diagonal = diagonal.max(squares.sqrt());
    }
    found
}

/// The body names explicitly bound to STEP entity numbers by the live imports of the written
/// design. Repeated numbers stay unknown, even when the imports give them the same name.
/// An unreadable import could share any number, so no binding is trusted in that case.
fn entity_names(design: &[u8], live: &[&Value]) -> Option<BTreeMap<u64, Option<String>>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(design)).ok()?;
    let doc: Value = serde_json::from_reader(
        archive
            .by_name("document.json")
            .ok()?
            .take(crate::step::MAX_STEP_BYTES as u64),
    )
    .ok()?;
    let ids: BTreeSet<u64> = live
        .iter()
        .filter_map(|row| row.get("id")?.as_u64())
        .collect();
    let mut names = BTreeMap::new();
    let mut used_names = BTreeSet::new();
    let mut repeated_names = BTreeSet::new();
    for feature in doc.get("features")?.as_array()?.iter().filter(|feature| {
        feature.get("type").and_then(Value::as_str) == Some("import")
            && feature
                .get("id")
                .and_then(Value::as_u64)
                .is_some_and(|id| ids.contains(&id))
    }) {
        let mut step = String::new();
        let file = archive.by_name(feature.get("step_blob")?.as_str()?).ok()?;
        if file.size() > crate::step::MAX_STEP_BYTES as u64 {
            return None;
        }
        file.take(crate::step::MAX_STEP_BYTES as u64)
            .read_to_string(&mut step)
            .ok()?;
        let items = crate::step::items(&step)?;
        let body_names = feature
            .get("body_names")
            .and_then(Value::as_array)
            .filter(|names| names.len() == items.len());
        for (index, item) in items.iter().enumerate() {
            let name = body_names
                .and_then(|names| names.get(index))
                .and_then(Value::as_str)
                .map(str::to_owned);
            if let Some(name) = &name {
                if !used_names.insert(name.clone()) {
                    repeated_names.insert(name.clone());
                }
            }
            names
                .entry(item.id)
                .and_modify(|known| *known = None)
                .or_insert(name);
        }
    }
    for name in names.values_mut() {
        if name
            .as_ref()
            .is_some_and(|name| repeated_names.contains(name))
        {
            *name = None;
        }
    }
    Some(names)
}

/// One entry per label with a gap worth saying, largest first. An unknown label is judged
/// against the largest body, just like an unmatched name. Numeric labels stay separate even
/// when several of their bodies have no name.
fn judge(
    found: Vec<Found>,
    diagonals: &BTreeMap<String, f64>,
    entities: &BTreeMap<u64, Option<String>>,
) -> Vec<EdgeGap> {
    let largest_body = diagonals.values().copied().reduce(f64::max);
    let mut by_solid: BTreeMap<Solid, Found> = BTreeMap::new();
    for line in found {
        match by_solid.get(&line.solid) {
            Some(known) if known.largest_mm >= line.largest_mm => {}
            _ => {
                by_solid.insert(line.solid.clone(), line);
            }
        }
    }
    let mut gaps: Vec<EdgeGap> = by_solid
        .into_values()
        .filter(|line| line.largest_mm >= EDGE_GAP_NOTE_MM)
        .map(|line| {
            let name = match &line.solid {
                Solid::Named(name) => name.clone(),
                Solid::Entity(id) => entities.get(id).cloned().flatten().unwrap_or_default(),
            };
            let diagonal = match &line.solid {
                Solid::Entity(id) if entities.get(id).is_none_or(Option::is_none) => largest_body,
                _ => diagonals.get(&name).copied().or(largest_body),
            };
            EdgeGap {
                needs_a_look: line.largest_mm > EDGE_GAP_PARTIAL_MM
                    && diagonal.is_some_and(|d| line.largest_mm > d * EDGE_GAP_PARTIAL_DIAGONAL),
                name,
                edges: line.edges,
                largest_mm: line.largest_mm,
            }
        })
        .collect();
    gaps.sort_by(|a, b| b.largest_mm.total_cmp(&a.largest_mm));
    gaps
}

/// The STEP payloads of the import features with these ids that can be read, and whether that
/// is all of them.
fn step_blobs(design: &[u8], features: &BTreeSet<u64>) -> Option<(Vec<Vec<u8>>, bool)> {
    let mut archive = zip::ZipArchive::new(Cursor::new(design)).ok()?;
    let doc: Value = serde_json::from_reader(archive.by_name("document.json").ok()?).ok()?;
    // An import that names no payload is one that can't be read.
    let names: BTreeSet<Option<&str>> = doc
        .get("features")?
        .as_array()?
        .iter()
        .filter(|feature| {
            feature
                .get("id")
                .and_then(Value::as_u64)
                .is_some_and(|id| features.contains(&id))
        })
        .filter(|feature| {
            feature.get("step_blob").is_some()
                || feature.get("type").and_then(Value::as_str) == Some("import")
        })
        .map(|feature| feature.get("step_blob")?.as_str())
        .collect();
    let wanted = names.len();
    let blobs: Vec<Vec<u8>> = names
        .into_iter()
        .filter_map(|name| {
            let mut bytes = Vec::new();
            archive
                .by_name(name?)
                .ok()?
                .take(crate::step::MAX_STEP_BYTES as u64)
                .read_to_end(&mut bytes)
                .ok()?;
            Some(bytes)
        })
        .collect();
    let all = blobs.len() == wanted;
    Some((blobs, all))
}

/// Records what `result`, SolidCraft's evaluation of the finished `design`, says of edges off
/// their faces. Where a feature kept only its first warnings and `result` doesn't hold the others
/// elsewhere, its STEP import is read again for the full list, within `budget`. That takes as
/// long as the first import: SolidCraft doesn't find a file by itself among its stored imports.
pub(crate) fn record(
    result: &Value,
    design: &[u8],
    cli: &(impl SolidCraftEvaluator + ?Sized),
    budget: Duration,
    report: &mut Report,
) {
    let mut found = Vec::new();
    let mut cut = BTreeSet::new();
    let live: Vec<&Value> = result
        .get("timeline")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| is_live(row))
        .collect();
    for row in &live {
        let Some(warning) = warning(row) else {
            continue;
        };
        found.extend(parse(warning));
        if left_out(warning).is_some() {
            cut.extend(row.get("id").and_then(Value::as_u64));
        }
    }
    let elsewhere = (!cut.is_empty())
        .then(|| noted_elsewhere(result, &live))
        .flatten();
    let started = Instant::now();
    if let Some(notes) = elsewhere {
        found.extend(notes.into_iter().flat_map(parse));
        cut.clear();
    } else if !cut.is_empty() {
        found.extend(noted_after_each(design, cli, budget, &live, &mut cut));
    }
    if !cut.is_empty() {
        let mut stopped = false;
        let (steps, all) = step_blobs(design, &cut).unwrap_or_default();
        let mut unanswered = !all;
        for step in steps {
            let remaining = budget.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                stopped = true;
                break;
            }
            let warnings = cli.import_warnings(&step, remaining, "edge-gaps");
            stopped |= warnings.is_none() && started.elapsed() >= budget;
            unanswered |= warnings.is_none();
            for warning in warnings.unwrap_or_default() {
                found.extend(parse(&warning));
            }
        }
        if stopped {
            report.push_coded_at(
                Stage::SolidCraft,
                Severity::Info,
                GEOMETRY,
                crate::evaluator::OUT_OF_TIME,
                format!(
                    "not every edge off its faces is listed: {}",
                    crate::evaluator::ran_out(started.elapsed())
                ),
            );
        } else if unanswered {
            report.push_coded_at(
                Stage::SolidCraft,
                Severity::Info,
                GEOMETRY,
                "geometry/edge-gaps-not-listed",
                "not every edge off its faces is listed: SolidCraft gave no full list, so check \
                 the edges of the imported bodies in SolidCraft",
            );
        }
    }
    let mut entities = if found
        .iter()
        .any(|line| matches!(line.solid, Solid::Entity(_)))
    {
        entity_names(design, &live).unwrap_or_default()
    } else {
        BTreeMap::new()
    };
    // Even an explicit import name must identify exactly one measured body. In particular,
    // two unnamed bodies must not borrow each other's box diagonal.
    let mut counts = BTreeMap::new();
    for body in result
        .get("bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = body.get("name").and_then(Value::as_str).unwrap_or("");
        counts
            .entry(name)
            .and_modify(|count| *count = 2)
            .or_insert(1);
    }
    for name in entities.values_mut() {
        if name.as_deref().and_then(|name| counts.get(name)) != Some(&1) {
            *name = None;
        }
    }
    let gaps = judge(found, &diagonals(result), &entities);
    for gap in gaps.iter().filter(|gap| !gap.needs_a_look) {
        report.push_coded_at(
            Stage::SolidCraft,
            Severity::Info,
            GEOMETRY,
            "geometry/edges-off-faces",
            gap.message(),
        );
    }
    report.record_edge_gaps(gaps);
}

#[cfg(test)]
#[path = "edge_gaps_tests.rs"]
mod tests;
