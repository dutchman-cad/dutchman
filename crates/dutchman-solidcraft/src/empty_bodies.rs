//! A body SolidCraft states has no faces is written as its faces, each an open surface of its
//! own, and left out only when that is stated to show no faces either. A body that merely can't be
//! measured is never taken away: a solid stays as written and is named.
//!
//! SolidCraft lists both with no bounding box, and neither evaluation nor inspection says which
//! faces a body it can't measure has: `model.faces` does. Which STEP item a body came from is
//! found by opening each import alone, with every item named after its record.
//!
//! A box that is only a point or a line holds nothing either; a flat surface's box does. A STEP
//! item without any face needs no SolidCraft to be seen ([`drop_bare`]). When leaving bodies out
//! leaves a design without features, it is refused ([`nothing_left`]).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};
use std::time::Duration;

use dutchman_core::{Error, MissingGeometry, Report, Severity, Stage};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::{container::Container, step, SolidCraftEvaluator};

/// The most imports opened alone to find their empty bodies.
const MAX_IMPORTS: usize = 64;

/// A box side below this, in millimeters, has no size.
const NO_SIZE: f64 = 1e-9;

const LEFT_OUT: &str = "geometry/empty-body-left-out";

const EXPORT_STEP: &str = "export STEP from the source program and convert that";

/// Whether a box is more than a point or a line: at least two of its sides have a size.
pub(crate) fn has_extent(low: &[f64], high: &[f64]) -> bool {
    low.iter()
        .zip(high)
        .filter(|(low, high)| (**high - **low).abs() > NO_SIZE)
        .count()
        >= 2
}

/// Whether a body may be without any geometry: a box that is a point or a line, or no box and
/// either no faces or a body SolidCraft could not measure at all. `extent` is [`has_extent`] of
/// its box, when it has one. [`Seen`] tells them apart.
pub(crate) fn is_suspect(faces: Option<u64>, extent: Option<bool>, unmeasured: bool) -> bool {
    match extent {
        Some(extent) => !extent,
        None => faces == Some(0) || (faces.is_none() && unmeasured),
    }
}

/// What an evaluation says of one body, or of all the bodies made of one STEP item.
#[derive(Clone, Copy, Debug)]
struct Seen {
    /// The faces SolidCraft states; `None` when it doesn't say.
    faces: Option<u64>,
    /// [`has_extent`] of its box; `None` without one.
    extent: Option<bool>,
    unmeasured: bool,
}

/// The corner `end` of an evaluated body's box.
fn corner(body: &Value, end: &str) -> Option<Vec<f64>> {
    let corner = body.get("bbox")?.get(end)?.as_array()?;
    corner.iter().map(Value::as_f64).collect()
}

impl Seen {
    fn of(body: &Value) -> Self {
        Self {
            faces: body.get("faces").and_then(Value::as_u64),
            // A box whose corners can't be read is not claimed to have no size.
            extent: body.get("bbox").filter(|bbox| !bbox.is_null()).map(|_| {
                corner(body, "min")
                    .zip(corner(body, "max"))
                    .is_none_or(|(low, high)| has_extent(&low, &high))
            }),
            unmeasured: body
                .get("error")
                .and_then(Value::as_str)
                .is_some_and(|why| !why.is_empty()),
        }
    }

    fn suspect(self) -> bool {
        is_suspect(self.faces, self.extent, self.unmeasured)
    }

    fn has_box(self) -> bool {
        self.extent == Some(true)
    }

    /// SolidCraft states that there is nothing: a box without size, or no box and no faces.
    fn proven_empty(self) -> bool {
        match self.extent {
            Some(extent) => !extent,
            None => self.faces == Some(0),
        }
    }

    /// Without a box of any size, and either unmeasured or proven empty.
    fn unplaced(self) -> bool {
        !self.has_box() && (self.unmeasured || self.proven_empty())
    }

    /// Whether this shows everything `before` did, and something more: a box, or more faces.
    /// Faces can't be said to be more than an unknown count.
    fn improves_on(self, before: Self) -> bool {
        match before.faces {
            Some(was) => {
                let now = self.faces.unwrap_or(0);
                (now >= was && self.has_box()) || now > was
            }
            None => self.has_box(),
        }
    }

    fn and(self, other: Self) -> Self {
        Self {
            faces: self
                .faces
                .zip(other.faces)
                .map(|(one, two)| one.saturating_add(two)),
            extent: self.extent.max(other.extent),
            unmeasured: self.unmeasured || other.unmeasured,
        }
    }
}

fn rows<'a>(value: &'a Value, list: &str) -> impl Iterator<Item = &'a Value> {
    value
        .get(list)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// Whether an evaluation lists a body that may be without any geometry.
pub(crate) fn any_suspect(result: &Value) -> bool {
    rows(result, "bodies").any(|body| Seen::of(body).suspect())
}

/// A STEP item that was rewritten or left out.
struct Body {
    name: String,
    /// The faces its STEP item holds.
    faces: u64,
    /// The faces SolidCraft lists of its surfaces, when it says; unused for one left out.
    shown: Option<u64>,
    left_out: bool,
    solid: bool,
}

/// What became of a design that lists suspect bodies.
pub(crate) struct Filled {
    /// The rewritten design; `None` when it stays exactly as written.
    pub bytes: Option<Vec<u8>>,
    bodies: Vec<Body>,
    /// The bodies of the result that SolidCraft can't measure or place.
    unmeasured: Vec<String>,
}

impl Filled {
    /// The solids now written as surfaces.
    pub(crate) fn surfaced_solids(&self) -> usize {
        self.bodies
            .iter()
            .filter(|body| body.solid && !body.left_out)
            .count()
    }

    /// Says what became of each body, once: the same design is checked more than once.
    pub(crate) fn report(&self, report: &mut Report) {
        let said = report.losses().len();
        let mut say = |severity, name: &str, code: &str, detail: String| {
            let known = report
                .losses()
                .iter()
                .take(said)
                .any(|loss| loss.code.as_deref() == Some(code) && loss.subject == name);
            if !known {
                report.push_coded_at(Stage::SolidCraft, severity, name, code, detail);
            }
        };
        for body in &self.bodies {
            let Body { name, faces, .. } = body;
            if body.left_out {
                let why = if *faces == 0 {
                    "it has no faces".to_owned()
                } else {
                    format!("SolidCraft shows no geometry for its {faces} faces, as written or as surfaces; not supported yet")
                };
                say(
                    Severity::Dropped,
                    name,
                    LEFT_OUT,
                    format!("body \"{name}\" is left out: {why}. To get it, {EXPORT_STEP}"),
                );
            } else {
                let shown = body.shown.map_or_else(String::new, |shown| {
                    format!("; SolidCraft shows {shown} of its {faces} faces")
                });
                say(
                    Severity::Degraded,
                    name,
                    "geometry/empty-body-surfaces",
                    format!(
                        "SolidCraft showed no geometry for body \"{name}\", so its faces are written as separate open surfaces, not a solid{shown}. For the solid, {EXPORT_STEP}"
                    ),
                );
            }
        }
        for name in &self.unmeasured {
            say(
                Severity::Degraded,
                name,
                "geometry/body-not-measured",
                format!(
                    "SolidCraft can't measure body \"{name}\", so nothing confirms that it matches the source; it is kept as written. To get a body that can be checked, {EXPORT_STEP}"
                ),
            );
        }
    }

    /// Records each rewritten body as missing geometry, for a path on which nothing else
    /// measures the written design against its source.
    pub(crate) fn record_missing(&self, report: &mut Report) {
        for body in &self.bodies {
            let missing = if body.left_out {
                body.faces
            } else {
                body.shown
                    .map_or(0, |shown| body.faces.saturating_sub(shown))
            };
            report.record_missing_geometry(MissingGeometry {
                name: body.name.clone(),
                faces: body.faces,
                faces_missing: missing,
                solids: u64::from(body.solid),
                open_solids: u64::from(body.solid && !body.left_out),
                bodies: 1,
                bodies_missing: u64::from(body.left_out),
                ..MissingGeometry::default()
            });
        }
    }
}

fn measure(
    cli: &dyn SolidCraftEvaluator,
    timeout: Duration,
    design: &[u8],
    label: &str,
) -> Option<Value> {
    cli.measure(design, timeout, label)
        .ok()
        .filter(|result| result.get("evaluation_failed").is_none())
}

/// What `body` of `design` holds. Where the evaluation states no face count for one it can't
/// measure, its face list is asked for; `faces` stays `None` if that can't be had either.
fn seen(cli: &dyn SolidCraftEvaluator, timeout: Duration, design: &[u8], body: &Value) -> Seen {
    let mut seen = Seen::of(body);
    if seen.faces.is_none() && seen.suspect() {
        seen.faces = body.get("name").and_then(Value::as_str).and_then(|name| {
            let command = json!({"command": "model.faces", "params": {"body": name}});
            let results = cli
                .run(design, &[command], timeout, "empty-body-faces")
                .ok()?;
            let result = results.first()?;
            (result.get("body").and_then(Value::as_str) == Some(name)).then(|| {
                result
                    .get("faces")?
                    .as_array()
                    .map(|faces| faces.len() as u64)
            })?
        });
    }
    seen
}

/// An import opened alone.
struct Probe {
    /// What became of each item that made a body.
    items: BTreeMap<u64, Seen>,
    /// The import's warnings and errors.
    notes: Vec<String>,
}

impl Probe {
    /// Whether SolidCraft says that it made no body of item `id`.
    fn not_imported(&self, id: u64) -> bool {
        let (named, numbered) = (format!("'{}{id}'", step::MARK), format!("#{id}:"));
        !self.items.contains_key(&id)
            && self
                .notes
                .iter()
                .flat_map(|note| note.split("; "))
                .any(|note| {
                    note.contains("not imported:")
                        && (note.contains(&named) || note.contains(&numbered))
                })
    }
}

/// `text`, its items named after their records, imported alone.
fn probe(
    cli: &dyn SolidCraftEvaluator,
    timeout: Duration,
    doc: &Value,
    text: &str,
) -> Option<Probe> {
    let mut container = Container::empty();
    let blob = container.add_step(text.as_bytes()).ok()?;
    let design = container
        .finish(&json!({
            "format": doc.get("format"),
            "name": "Probe",
            "units": doc.get("units"),
            "next_id": 2,
            "params": [],
            "features": [{"id": 1, "type": "import", "name": "Probe", "file": "probe.step",
                "step": "", "step_blob": blob, "suppressed": false}],
        }))
        .ok()?;
    let result = measure(cli, timeout, &design, "empty-body")?;
    let mut items: BTreeMap<u64, Seen> = BTreeMap::new();
    for body in rows(&result, "bodies") {
        let id = body
            .get("name")
            .and_then(Value::as_str)
            .and_then(|name| name.strip_prefix(step::MARK))
            .and_then(|marked| marked.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|digits| digits.parse::<u64>().ok());
        if let Some(id) = id {
            let found = seen(cli, timeout, &design, body);
            items
                .entry(id)
                .and_modify(|known| *known = known.and(found))
                .or_insert(found);
        }
    }
    let notes = rows(&result, "timeline")
        .flat_map(|row| [row.get("warning"), row.get("error")])
        .filter_map(|note| note.and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    Some(Probe { items, notes })
}

/// The imports of `doc` that are not suppressed: where each is, its id, and its STEP.
fn imports(doc: &Value) -> Vec<(usize, u64, String)> {
    rows(doc, "features")
        .enumerate()
        .filter(|(_, feature)| {
            feature.get("type").and_then(Value::as_str) == Some("import")
                && feature.get("suppressed").and_then(Value::as_bool) != Some(true)
        })
        .filter_map(|(at, feature)| {
            Some((
                at,
                feature.get("id")?.as_u64()?,
                feature.get("step_blob")?.as_str()?.to_owned(),
            ))
        })
        .collect()
}

type Archive<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

/// The STEP text stored at `path`, within the import limit.
fn step_text(archive: &mut Archive<'_>, path: &str) -> Option<String> {
    let mut text = String::new();
    archive
        .by_name(path)
        .ok()?
        .take(step::MAX_STEP_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= step::MAX_STEP_BYTES).then_some(text)
}

/// The import's body names, when it names each of its items.
fn body_names<'a>(feature: &'a Map<String, Value>, items: &[step::Item]) -> Option<&'a Vec<Value>> {
    feature
        .get("body_names")
        .and_then(Value::as_array)
        .filter(|names| names.len() == items.len())
}

/// What the design calls the body of item `index`.
fn body_name(feature: &Map<String, Value>, items: &[step::Item], index: usize) -> String {
    let name = body_names(feature, items)
        .and_then(|names| names.get(index)?.as_str())
        .or_else(|| items.get(index).map(|item| item.name.as_str()))
        .unwrap_or_default();
    if name.trim().is_empty() {
        feature
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Import")
            .to_owned()
    } else {
        name.to_owned()
    }
}

/// Points the import at `written`, its STEP without the items of `remove`.
fn replace_step(
    feature: &mut Map<String, Value>,
    items: &[step::Item],
    remove: &BTreeSet<u64>,
    written: String,
    blobs: &mut BTreeMap<String, Vec<u8>>,
) {
    let kept = body_names(feature, items).map(|names| {
        names
            .iter()
            .zip(items)
            .filter(|(_, item)| !remove.contains(&item.id))
            .map(|(name, _)| name.clone())
            .collect()
    });
    if let Some(kept) = kept {
        feature.insert("body_names".to_owned(), Value::Array(kept));
    }
    let digest: String = Sha256::digest(written.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let path = format!("blobs/{digest}.step");
    feature.insert("step_blob".to_owned(), Value::String(path.clone()));
    blobs.insert(path, written.into_bytes());
}

/// Takes the features `removed` out of `doc` and its timeline groups.
fn drop_features(doc: &mut Value, removed: &BTreeSet<u64>) -> Option<()> {
    let gone = |id: Option<u64>| id.is_some_and(|id| removed.contains(&id));
    doc.get_mut("features")?
        .as_array_mut()?
        .retain(|feature| !gone(feature.get("id").and_then(Value::as_u64)));
    if let Some(groups) = doc.get_mut("timeline_groups").and_then(Value::as_array_mut) {
        for group in groups.iter_mut() {
            if let Some(features) = group.get_mut("features").and_then(Value::as_array_mut) {
                features.retain(|id| !gone(id.as_u64()));
            }
        }
        groups.retain(|group| rows(group, "features").next().is_some());
    }
    Some(())
}

/// `design` without the imported solids and surface models that hold no face at all, which the
/// STEP itself shows, so this needs no SolidCraft. `None` when there are none.
pub(crate) fn drop_bare(design: &[u8]) -> Option<Filled> {
    let mut archive = zip::ZipArchive::new(Cursor::new(design)).ok()?;
    let mut doc: Value = serde_json::from_reader(archive.by_name("document.json").ok()?).ok()?;
    let mut blobs = BTreeMap::new();
    let mut found = Vec::new();
    let mut removed_features = BTreeSet::new();
    for (at, id, path) in imports(&doc) {
        let Some(text) = step_text(&mut archive, &path) else {
            continue;
        };
        let bare = step::bare_items(&text);
        if bare.is_empty() {
            continue;
        }
        let Some((items, written)) =
            step::items(&text).zip(step::restate_items(&text, &BTreeSet::new(), &bare, false))
        else {
            continue;
        };
        let feature = doc
            .get_mut("features")?
            .as_array_mut()?
            .get_mut(at)?
            .as_object_mut()?;
        for (index, item) in items.iter().enumerate() {
            if bare.contains(&item.id) {
                found.push(Body {
                    name: body_name(feature, &items, index),
                    faces: 0,
                    shown: None,
                    left_out: true,
                    solid: item.solid,
                });
            }
        }
        if items.iter().all(|item| bare.contains(&item.id)) {
            removed_features.insert(id);
        } else {
            replace_step(feature, &items, &bare, written, &mut blobs);
        }
    }
    if found.is_empty() {
        return None;
    }
    drop_features(&mut doc, &removed_features)?;
    Some(Filled {
        bytes: Some(crate::opening::replace_document(archive, &doc, &blobs).ok()?),
        bodies: found,
        unmeasured: Vec::new(),
    })
}

/// Refuses a design that has no feature left once its bodies without geometry are left out.
pub(crate) fn nothing_left(design: &[u8], report: &Report) -> Result<(), Error> {
    let names: Vec<String> = report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some(LEFT_OUT))
        .map(|loss| format!("\"{}\"", loss.subject))
        .collect();
    if names.is_empty() {
        return Ok(());
    }
    let empty = zip::ZipArchive::new(Cursor::new(design))
        .ok()
        .and_then(|mut archive| {
            let doc: Value =
                serde_json::from_reader(archive.by_name("document.json").ok()?).ok()?;
            let empty = rows(&doc, "features").next().is_none();
            Some(empty)
        });
    if empty != Some(true) {
        return Ok(());
    }
    Err(Error::NoGeometry(format!(
        "nothing is left to write: no geometry can be written for {}; {EXPORT_STEP}",
        names.join(", ")
    )))
}

/// What to do with `design`'s bodies that may be empty; `None` when it lists none, with no run
/// beyond the evaluation the checks already make of it. `timeout` bounds each run and,
/// together, the search.
pub(crate) fn fill(
    cli: &dyn SolidCraftEvaluator,
    timeout: Duration,
    design: &[u8],
) -> Option<Filled> {
    let result = measure(cli, timeout, design, "opening")?;
    if !any_suspect(&result) {
        return None;
    }
    let started = dutchman_core::time::Instant::now();
    let mut archive = zip::ZipArchive::new(Cursor::new(design)).ok()?;
    let mut doc: Value = serde_json::from_reader(archive.by_name("document.json").ok()?).ok()?;
    let imports = imports(&doc);
    // SolidCraft says on an import what it could not make of it; without that, look at all.
    let warned: BTreeSet<u64> = rows(&result, "timeline")
        .filter(|row| {
            row.get("warning")
                .and_then(Value::as_str)
                .is_some_and(|warning| !warning.is_empty())
        })
        .filter_map(|row| row.get("id")?.as_u64())
        .collect();
    let any_warned = imports.iter().any(|(_, id, _)| warned.contains(id));

    let mut blobs = BTreeMap::new();
    let mut found = Vec::new();
    let mut removed_features = BTreeSet::new();
    for (at, id, path) in imports
        .into_iter()
        .filter(|(_, id, _)| !any_warned || warned.contains(id))
        .take(MAX_IMPORTS)
    {
        if started.elapsed() >= timeout {
            break;
        }
        let Some(text) = step_text(&mut archive, &path) else {
            continue;
        };
        let Some(items) = step::items(&text) else {
            continue;
        };
        let none = BTreeSet::new();
        let Some(first) = step::restate_items(&text, &none, &none, true)
            .and_then(|marked| probe(cli, timeout, &doc, &marked))
        else {
            continue;
        };
        // A solid is rewritten only when SolidCraft states it has no faces; a surface model
        // it can't measure may be tried as well.
        let looked: BTreeMap<u64, Seen> = items
            .iter()
            .filter_map(|item| {
                let before = *first.items.get(&item.id)?;
                (before.unplaced() && (before.proven_empty() || !item.solid))
                    .then_some((item.id, before))
            })
            .collect();
        let tried: BTreeSet<u64> = items
            .iter()
            .filter(|item| item.faces > 0 && looked.contains_key(&item.id))
            .map(|item| item.id)
            .collect();
        let second = if tried.is_empty() {
            None
        } else {
            let Some(second) = step::restate_items(&text, &tried, &none, true)
                .and_then(|marked| probe(cli, timeout, &doc, &marked))
            else {
                continue;
            };
            Some(second)
        };
        let mut surfaces = BTreeSet::new();
        let mut remove = BTreeSet::new();
        let mut shown = BTreeMap::new();
        for item in &items {
            let Some(before) = looked.get(&item.id).copied() else {
                continue;
            };
            let after = second
                .as_ref()
                .and_then(|second| second.items.get(&item.id).copied());
            if tried.contains(&item.id) && after.is_some_and(|after| after.improves_on(before)) {
                surfaces.insert(item.id);
                shown.insert(item.id, after.and_then(|after| after.faces));
            } else if before.proven_empty()
                && (item.faces == 0
                    || after.is_some_and(Seen::proven_empty)
                    || second
                        .as_ref()
                        .is_some_and(|second| second.not_imported(item.id)))
            {
                remove.insert(item.id);
            }
        }
        if surfaces.is_empty() && remove.is_empty() {
            continue;
        }
        let Some(written) = step::restate_items(&text, &surfaces, &remove, false) else {
            continue;
        };

        let feature = doc
            .get_mut("features")?
            .as_array_mut()?
            .get_mut(at)?
            .as_object_mut()?;
        for (index, item) in items.iter().enumerate() {
            if !surfaces.contains(&item.id) && !remove.contains(&item.id) {
                continue;
            }
            found.push(Body {
                name: body_name(feature, &items, index),
                faces: item.faces as u64,
                shown: shown.get(&item.id).copied().flatten(),
                left_out: remove.contains(&item.id),
                solid: item.solid,
            });
        }
        if items.iter().all(|item| remove.contains(&item.id)) {
            removed_features.insert(id);
            continue;
        }
        replace_step(feature, &items, &remove, written, &mut blobs);
    }
    let bytes = if found.is_empty() {
        None
    } else {
        drop_features(&mut doc, &removed_features)?;
        Some(crate::opening::replace_document(archive, &doc, &blobs).ok()?)
    };
    let last = match &bytes {
        Some(bytes) => measure(cli, timeout, bytes, "opening"),
        None => Some(result),
    };
    let unmeasured = last
        .iter()
        .flat_map(|result| rows(result, "bodies"))
        .filter(|body| Seen::of(body).suspect())
        .map(|body| {
            body.get("name")
                .and_then(Value::as_str)
                .unwrap_or("Body")
                .to_owned()
        })
        .collect();
    Some(Filled {
        bytes,
        bodies: found,
        unmeasured,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;
