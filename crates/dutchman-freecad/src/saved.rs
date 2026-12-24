//! The macro for a history read from a saved design, where there is no decoded model.

use std::collections::{BTreeMap, HashMap, HashSet};

use dutchman_core::{Check, Error, FeatureOutcome, FeatureStatus, Mode, Outcome, Report, Severity};
use dutchman_solidcraft::saved::{evaluated_rows, Finished, SavedParameter};
use dutchman_solidcraft::MappedHistory;
use serde_json::{json, Value};

use crate::{
    blends, ends, generate, holes, kinds, loops, more, parameters, places, primitives, repeats,
    revolve, run, shells, threads, unfinished, wholes, FreeCadWriter, SHOW,
};

pub(crate) const RUN: &str =
    "run the macro in FreeCAD; original STEP is retained for comparison and recovery";
const RUN_ALONE: &str = concat!(
    "nothing was compared, because there is no finished shape; ",
    "run the macro in FreeCAD and check the model yourself"
);

impl FreeCadWriter {
    /// Writes the macro for `mapping`. With `finished`, its STEP is embedded, the rebuild is
    /// compared with it, and it stands in when the history cannot be rebuilt. A history that
    /// stops keeps the steps before the stop (see [`crate::unfinished`]); without `finished`,
    /// they are hidden, and at least one of them has to be more than a sketch.
    pub fn write_history(
        &self,
        name: &str,
        mapping: &MappedHistory,
        parameters: &[SavedParameter],
        finished: Option<&Finished>,
        out: &mut dyn std::io::Write,
        report: &mut Report,
    ) -> Result<(), Error> {
        if self.import_only {
            report.mark_history_not_asked();
        }
        if let Some(finished) = finished {
            crate::readable(&finished.step)?;
        }
        let generated = if self.import_only {
            Err("geometry only was requested".to_owned())
        } else {
            mapping
                .features
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|rows| {
                    let bounds = finished.map(|finished| finished.bbox_mm);
                    unfinished::read(rows, |rows| {
                        let rows = places::resolve(rows, parameters, &self.resolved)?;
                        let rows = distinct(rows);
                        prepared(&rows, parameters, bounds, &mapping.outcomes)
                    })
                })
        };
        if finished.is_none() {
            let reason = match &generated {
                Err(reason) => Some(reason.clone()),
                Ok(history) => history.nothing_to_keep(),
            };
            if let Some(reason) = reason {
                return Err(Error::Encode(format!(
                    "{reason}, and there is no finished shape to bring in instead"
                )));
            }
            // A history that stops is hidden and compared with nothing, so it needs no shape.
            if generated
                .as_ref()
                .is_ok_and(|history| history.multi && !history.stopped())
            {
                return Err(Error::Encode(
                    "several bodies without a finished shape are not supported yet".to_owned(),
                ));
            }
        }

        let mut script = generate::PRELUDE.to_owned();
        script.push_str(SKETCHES);
        script.push_str(run::INIT);
        script.push_str("parameter_values = ");
        script.push_str(&generate::data(&json!(mapping.parameter_values))?);
        script.push('\n');
        if !parameters.is_empty() {
            let (table, notes) = parameters::sheet(parameters);
            script.push_str(parameters::PRELUDE);
            script.push_str("param_sheet(");
            script.push_str(&generate::data(&table)?);
            script.push_str(")\n");
            for note in notes {
                report.push(Severity::Info, name, note);
            }
        }
        if let Some(finished) = finished {
            crate::embed_original(&mut script, name, &finished.step)?;
        }
        match &generated {
            Ok(history) => {
                history.write(&mut script, name, &mapping.outcomes, finished)?;
            }
            Err(reason) => {
                script.push_str("# Part kept as original STEP.\n");
                report.push(
                    Severity::Info,
                    name,
                    format!("FreeCAD body imported as STEP: {reason}"),
                );
            }
        }
        if finished.is_some() {
            script.push_str(&run::record(name)?);
        }
        script.push_str(SHOW);
        if finished.is_none() {
            script.push_str("App.Console.PrintWarning(");
            script.push_str(&generate::quoted(
                "Nothing was compared: there is no finished shape. Check the model yourself.\n",
            )?);
            script.push_str(")\n");
        }

        let mut features = mapping.outcomes.clone();
        if let Some(rows) = mapping.features.as_ref().ok().filter(|_| !self.import_only) {
            note_threads(rows, &mut features);
        }
        let stopped = generated
            .as_ref()
            .ok()
            .and_then(|history| history.outcome(&mut features, finished.is_some()));
        if let Some((_, _, note)) = &stopped {
            report.push(Severity::Degraded, name, note);
        }
        if let Err(reason) = &generated {
            for feature in &mut features {
                if feature.status == FeatureStatus::Mapped {
                    feature.status = FeatureStatus::Blocked;
                    feature.reason = Some(format!("part imported as STEP: {reason}"));
                }
            }
        }
        for feature in &features {
            if let Some(reason) = &feature.reason {
                report.push(
                    Severity::Info,
                    feature.name.as_deref().unwrap_or(&feature.kind),
                    reason,
                );
            }
        }
        // A note only: the step is rebuilt as saved, so its status stays.
        if let Ok(history) = &generated {
            for (step, note) in history.split_notes() {
                report.push(Severity::Info, step, note);
            }
            for (step, note) in history.unfollowed() {
                report.push(Severity::Info, step, note);
            }
        }
        let (mode, check) = match generated {
            Ok(_) if finished.is_some() => (Mode::History, Check::Unverified(RUN.to_owned())),
            Ok(_) => (Mode::History, Check::Unverified(RUN_ALONE.to_owned())),
            Err(_) if self.import_only => (
                Mode::Import,
                Check::NotApplicable("parts kept as embedded STEP geometry".to_owned()),
            ),
            Err(reason) => (
                Mode::Import,
                Check::Flattened(format!("{reason}; parts kept as embedded STEP geometry")),
            ),
        };
        let (mode, check) = stopped.map_or((mode, check), |(mode, check, _)| (mode, check));
        report.set_outcome(Outcome {
            mode,
            check,
            features,
        });
        out.write_all(script.as_bytes())
            .map_err(|error| Error::Encode(format!("cannot write the FreeCAD macro: {error}")))
    }
}

/// A thread that is only drawn needs no step of its own: the report names it in a note.
fn note_threads(rows: &[Value], features: &mut [FeatureOutcome]) {
    for row in rows
        .iter()
        .filter(|row| shells::cosmetic_thread(row) || threads::tapped(row))
    {
        let drawn = row.get("modeled").and_then(Value::as_bool) != Some(true);
        if !drawn {
            continue;
        }
        let Some(id) = row.get("id").and_then(Value::as_u64) else {
            continue;
        };
        let id = id.to_string();
        for feature in features.iter_mut() {
            if feature.status == FeatureStatus::Mapped
                && feature.source_id.as_deref() == Some(id.as_str())
            {
                if threads::tapped(row) {
                    // The hole itself is rebuilt.
                    feature.reason = Some(threads::TAPPED_NOTE.to_owned());
                } else {
                    feature.status = FeatureStatus::NotNeeded;
                    feature.reason = Some(shells::THREAD_NOTE.to_owned());
                }
            }
        }
    }
}

/// The rows as the generator takes them: boxes and cylinders as sketches and extrudes,
/// expressions as values, symmetric distances as totals,
/// patterned features by name, axes as lines, and offset planes as custom ones. Refuses what
/// the generator would silently get wrong. `bounds` is the finished shape's box, when there is
/// a finished shape to compare the rebuild with. `outcomes` names every step of the design, so
/// that a new sketch takes an id none of them has.
fn prepared(
    rows: &[Value],
    parameters: &[SavedParameter],
    bounds: Option<Bounds>,
    outcomes: &[FeatureOutcome],
) -> Result<Vec<Value>, String> {
    let names: HashMap<u64, String> = rows
        .iter()
        .filter(|row| !shells::cosmetic_thread(row))
        .filter_map(|row| {
            Some((
                row.get("id")?.as_u64()?,
                row.get("name")?.as_str()?.to_owned(),
            ))
        })
        .collect();
    let mut taken: HashSet<String> = names.values().cloned().collect();
    // A step left out, or one already deleted, may still be named by a later one.
    let mut last = outcomes
        .iter()
        .filter_map(|outcome| outcome.source_id.as_deref()?.parse::<u64>().ok())
        .chain(rows.iter().map(|row| named_ids(row, false)))
        .max()
        .unwrap_or(0);
    let mut sketches: HashMap<u64, Value> = HashMap::new();
    let mut ready = Vec::new();
    // What a hole placed by position is placed by.
    let mut solids = Vec::new();
    let mut cut = false;
    let evaluated = ends::planes(wholes::scoped(evaluated_rows(rows, parameters)?))?;
    let shared = ends::shared(&evaluated);
    // The shells, drafts, and offset faces so far, by id and by name.
    let mut face_steps: HashSet<String> = HashSet::new();
    // Whether faces or bodies have moved, so that a saved point on a face may be stale.
    let mut moved = false;
    // The modeled threads so far, by id and by name.
    let mut thread_steps: HashSet<String> = HashSet::new();
    // Where a thread looks up the step that made its face.
    let sources = if evaluated.iter().any(threads::modeled) {
        evaluated.clone()
    } else {
        Vec::new()
    };
    for row in evaluated {
        let name = row
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("feature")
            .to_owned();
        let named = |why: String| format!("feature {name:?}: {why}");
        if shells::cosmetic_thread(&row) {
            continue;
        }
        // A tapped hole is its drilled hole, and a modeled thread after it, which keeps the
        // step's own id and name.
        let mut row = row;
        let mut tap = None;
        let mut drilled = None;
        if threads::tapped(&row) {
            let (mut drill, thread) = threads::split_tapped(&row).map_err(named)?;
            if thread.is_some() {
                last = last
                    .checked_add(1)
                    .ok_or_else(|| named("the design has no id left".to_owned()))?;
                let mut label = format!("{name} drill");
                while !taken.insert(label.clone()) {
                    label.push('_');
                }
                drilled = Some(last);
                if let Some(fields) = drill.as_object_mut() {
                    fields.insert("id".to_owned(), last.into());
                    fields.insert("name".to_owned(), label.into());
                }
            }
            row = drill;
            tap = thread;
        }
        let kind = kind_of(&row).to_owned();
        if kind == "pattern" && shells::repeats(&row, &thread_steps) {
            return Err(named(
                "patterns of modeled threads are not supported yet".to_owned(),
            ));
        }
        if threads::modeled(&row) {
            threads::prepare(&mut row, &sources, moved).map_err(named)?;
            thread_steps.insert(name.clone());
            thread_steps.extend(row.get("id").map(Value::to_string));
            // A thread changes faces, as the steps on picked faces do.
            face_steps.extend(thread_steps.iter().cloned());
            moved = true;
            ready.push(row);
            continue;
        }
        if kind == "pattern" && shells::repeats(&row, &face_steps) {
            return Err(named(
                "patterns of shells, drafts, and offset faces are not supported yet".to_owned(),
            ));
        }
        let hollowed = !face_steps.is_empty();
        if shells::is_face_step(&kind) {
            face_steps.insert(name.clone());
            face_steps.extend(row.get("id").map(Value::to_string));
        }
        let takes = matches!(
            row.get("operation").and_then(Value::as_str),
            Some("cut" | "intersect")
        );
        let placed = kind == "hole" && row.get("points").is_none();
        // A body moved, split, or removed is no longer where its boxes say.
        if wholes::is_step(&kind) || kind == "scale" {
            cut = true;
            solids.clear();
        }
        // Each new step, and whether it still has to be adapted.
        let steps = if matches!(kind.as_str(), "box" | "cylinder") || placed {
            let keys = if placed {
                PLACED_HOLE
            } else {
                used(&kind).unwrap_or_default()
            };
            only(&row, keys, NEUTRAL).map_err(named)?;
            last = last
                .checked_add(1)
                .ok_or_else(|| named("the design has no id left".to_owned()))?;
            let mut label = format!("{name} sketch");
            while !taken.insert(label.clone()) {
                label.push('_');
            }
            if placed {
                if let Some(hole) = row.get("hole") {
                    only(hole, &HOLE_FORM, &[]).map_err(named)?;
                }
                let before = holes::Before {
                    solids: &solids,
                    cut,
                    hollowed,
                    bounds,
                };
                let [sketch, mut hole] =
                    holes::split(&row, last, &label, &before).map_err(named)?;
                let taken_as_given =
                    row.get("from_position").and_then(Value::as_bool) == Some(true);
                if let Some(fields) = hole.as_object_mut().filter(|_| hollowed && !taken_as_given) {
                    fields.insert(shells::OPEN_START.to_owned(), Value::Bool(true));
                }
                vec![(sketch, true), (hole, false)]
            } else {
                let [sketch, extrude] = primitives::split(&row, last, &label).map_err(named)?;
                if !takes {
                    solids.push(row);
                }
                vec![(sketch, true), (extrude, true)]
            }
        } else {
            // A saved sketch only: the ones split from boxes and placed holes start at the
            // origin as made.
            let mut row = row;
            if kind == "sketch" {
                if let Some(sketch) = row.get_mut("sketch") {
                    origin_first(sketch).map_err(named)?;
                }
            }
            vec![(row, true)]
        };
        cut |= takes;
        for (mut row, adapted) in steps {
            if adapted {
                blends::prepare(&mut row).map_err(named)?;
                adapt(&mut row, &names, &sketches, bounds).map_err(named)?;
            }
            let context = ends::Context {
                solids: &solids,
                sketches: &sketches,
                bounds,
                shared: &shared,
                moved,
            };
            ends::finish(&mut row, &context).map_err(named)?;
            if kind_of(&row) == "sketch" {
                if let Some(id) = row.get("id").and_then(Value::as_u64) {
                    sketches.insert(id, row.clone());
                }
            }
            ready.push(row);
        }
        if ready.last().is_some_and(kinds::changes_faces) {
            face_steps.insert(name.clone());
            face_steps.extend(
                ready
                    .last()
                    .and_then(|row| row.get("id"))
                    .map(Value::to_string),
            );
            moved = true;
        }
        moved |= shells::is_face_step(&kind) || wholes::is_step(&kind) || kind == "scale";
        if let Some(mut thread) = tap {
            threads::prepare(&mut thread, &sources, moved).map_err(named)?;
            thread_steps.insert(name.clone());
            thread_steps.extend(thread.get("id").map(Value::to_string));
            face_steps.extend(thread_steps.iter().cloned());
            // The parameters of the saved hole reach both of its rows through this.
            if let (Some(drill), Some(fields)) = (drilled, thread.as_object_mut()) {
                fields.insert(threads::DRILL.to_owned(), drill.into());
            }
            ready.push(thread);
        }
    }
    more::capped(&ready, more::MAX_IMPORTS)?;
    wholes::prepare(&mut ready)?;
    blends::unrepeated(&ready)?;
    parameters::bind(&mut ready, rows, parameters);
    Ok(ready)
}

/// Gives a step whose name an earlier one has the id as well, since the macro finds the steps
/// that a pattern or a mirror repeats by name.
fn distinct(mut rows: Vec<Value>) -> Vec<Value> {
    let mut taken = std::collections::HashSet::new();
    for row in &mut rows {
        let Some(name) = row.get("name").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        if taken.insert(name.clone()) {
            continue;
        }
        let id = row.get("id").and_then(Value::as_u64).unwrap_or(0);
        let mut label = format!("{name} ({id})");
        while !taken.insert(label.clone()) {
            label.push('_');
        }
        if let Some(fields) = row.as_object_mut() {
            fields.insert("name".to_owned(), label.into());
        }
    }
    rows
}

/// The macro takes a sketch's first point for its origin. SolidCraft saves the origin there,
/// under the id `origin`; one found later in the list changes places with the first point, and
/// the curves and constraints follow. A sketch without it, or with it away from (0, 0), is
/// refused: the macro would pin whatever is first.
fn origin_first(sketch: &mut Value) -> Result<(), String> {
    let points = sketch.get_mut("points").and_then(Value::as_array_mut);
    let found = points.and_then(|points| {
        let at = points
            .iter()
            .position(|point| point.get("id").and_then(Value::as_str) == Some("origin"))?;
        Some((points, at))
    });
    let Some((points, at)) = found else {
        return Err("its sketch has no origin point".to_owned());
    };
    let zero = |axis: usize| {
        points
            .get(at)
            .and_then(|point| point.get("pos")?.get(axis)?.as_f64())
            == Some(0.0)
    };
    if !(zero(0) && zero(1)) {
        return Err("its sketch's origin point is not at (0, 0)".to_owned());
    }
    if at == 0 {
        return Ok(());
    }
    points.swap(0, at);
    // Curves and constraints name points by their place in the list.
    let renumber = |index: &mut Value| match index.as_u64().map(usize::try_from) {
        Some(Ok(0)) => *index = Value::from(at),
        Some(Ok(from)) if from == at => *index = Value::from(0),
        _ => {}
    };
    for (list, keys) in [
        (
            "curves",
            &["a", "b", "c", "m", "apex", "pts", "handles"][..],
        ),
        // In a constraint, `a`, `b`, `c`, and `l` name curves.
        ("constraints", &["p", "q", "center"][..]),
    ] {
        let rows = sketch.get_mut(list).and_then(Value::as_array_mut);
        for row in rows.into_iter().flatten() {
            for key in keys {
                match row.get_mut(*key) {
                    Some(Value::Array(indices)) => indices.iter_mut().for_each(renumber),
                    Some(index) => renumber(index),
                    None => {}
                }
            }
        }
    }
    Ok(())
}

/// Builds the sketches of a saved design: fit splines, conics, and the relations that would
/// change a saved shape.
pub(crate) const SKETCHES: &str = include_str!("sketches.py");

/// The settings of a hole placed by position that the sketch point it becomes stands for, or
/// that only record how it was sized.
const PLACED_HOLE: &[&str] = &[
    "position",
    "at",
    "from_position",
    "position_in_component",
    "diameter",
    "depth",
    "direction",
    "hole",
    "operation",
    "clearance",
    "to",
    "to_ref",
    // Where the hole was dimensioned from: the saved position already follows from it.
    "references",
];

/// What the form of a placed hole may say, counterbores and countersinks included, so that they
/// are refused by their own names.
const HOLE_FORM: [&str; 8] = [
    "type",
    "tip_angle",
    "cb_diameter",
    "cb_depth",
    "cs_diameter",
    "cs_angle",
    "bridge",
    "head_clearance",
];

/// The largest step id `value` has or refers to. `naming` says it stands where a step is named.
fn named_ids(value: &Value, naming: bool) -> u64 {
    match value {
        Value::Number(id) if naming => id.as_u64().unwrap_or(0),
        Value::Array(items) => items
            .iter()
            .map(|item| named_ids(item, naming))
            .max()
            .unwrap_or(0),
        Value::Object(fields) => fields
            .iter()
            .map(|(key, value)| {
                let names = matches!(key.as_str(), "id" | "sketch" | "path_sketch" | "features");
                named_ids(value, names)
            })
            .max()
            .unwrap_or(0),
        _ => 0,
    }
}

fn kind_of(row: &Value) -> &str {
    row.get("type").and_then(Value::as_str).unwrap_or("unknown")
}

/// Keys that cannot change the shape, or that the reader has already dealt with.
pub(crate) const NEUTRAL: &[&str] = &[
    "id",
    "name",
    "type",
    "suppressed",
    "component",
    "started_component",
    "param_names",
    "body_names",
    "requested_body_names",
    "edge_names",
    "face_names",
    "plain_face_names",
    "edge_refs",
    "name_kept_by",
    "profile_frame",
    // Marked by `wholes::scoped`, and read by the macro.
    "only_bodies",
    // Set by `more::prepare`, and read by the generator.
    more::PREPARED,
    // Set by `kinds::prepare`, and read by the generator.
    kinds::MARK,
    // Set by `places::resolve`, and read by the macro and the report.
    "follow",
    "follow_axis",
    "fixed_plane",
];

/// The keys the generator uses for each kind of feature it writes.
fn used(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "sketch" => &["plane", "sketch"],
        "box" => &[
            "corner",
            "length",
            "width",
            "height",
            "operation",
            "centred",
            "turn",
        ],
        "cylinder" => &["base", "axis", "radius", "height", "operation"],
        "extrude" => &["sketch", "profiles", "extent", "operation", "thin"],
        "revolve" => &[
            "sketch",
            "profiles",
            "axis",
            "angle",
            "symmetric",
            "operation",
            "convention",
            "join_profile_arcs",
            "join_profile_curves",
        ],
        "loft" => &["sections", "operation"],
        "sweep" => &[
            "sketch",
            "profiles",
            "path_sketch",
            "path",
            "operation",
            "whole_curves",
        ],
        "hole" => &[
            "points",
            "position",
            "diameter",
            "depth",
            "direction",
            "hole",
            "operation",
            "to",
            "to_ref",
        ],
        "pattern" => &["features", "pattern", "blend_copies_together"],
        "sphere" => &["center", "radius", "operation"],
        "torus" => &["center", "major", "minor", "operation"],
        "coil" => &[
            "base",
            "axis",
            "diameter",
            "pitch",
            "turns",
            "section",
            "section_size",
            "position",
            "clockwise",
            "start_angle",
            "operation",
        ],
        _ => return None,
    })
}

/// Refuses, by name, a setting of `value` that is not among `keys` and is not its default.
pub(crate) fn only(value: &Value, keys: &[&str], neutral: &[&str]) -> Result<(), String> {
    let Some(fields) = value.as_object() else {
        return Ok(());
    };
    let unset = |v: &Value| match v {
        Value::Null | Value::Bool(false) => true,
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        Value::String(s) => s.is_empty(),
        _ => false,
    };
    let refused = fields.iter().find(|(key, v)| {
        // What format 5 gave old features: every body, which is what they did.
        let every_body = *key == "participants" && **v == json!(["*"]);
        !keys.contains(&key.as_str())
            && !neutral.contains(&key.as_str())
            && !unset(v)
            && !every_body
    });
    match refused {
        Some((key, _)) => Err(format!("its {key} setting is not supported yet")),
        None => Ok(()),
    }
}

fn adapt(
    row: &mut Value,
    names: &HashMap<u64, String>,
    sketches: &HashMap<u64, Value>,
    bounds: Option<Bounds>,
) -> Result<(), String> {
    if repeats::prepare(row, names, sketches)? || kinds::prepare(row, sketches)? {
        return Ok(());
    }
    let kind = kind_of(row).to_owned();
    if let Some(why) = shells::refusal(&kind) {
        return Err(why.to_owned());
    }
    // The generator names any other kind it does not write.
    let Some(keys) = used(&kind)
        .or_else(|| shells::used(&kind))
        .or_else(|| more::used(&kind))
    else {
        // A cut with a clearance is checked with the other steps on whole bodies.
        return more::prepare(row, sketches);
    };
    if kind == "import" && row.get("step_blob").is_some() {
        // The reader leaves the name when it cannot read the file, which says why.
        return more::prepare(row, sketches);
    }
    only(row, keys, NEUTRAL)?;
    more::prepare(row, sketches)?;
    match kind.as_str() {
        "sketch" => {
            let plane = row.get_mut("plane").ok_or("it has no plane")?;
            let frame = Frame::of(plane)?;
            if plane.get("type").and_then(Value::as_str) == Some("offset") {
                *plane = json!({"type": "custom", "plane":
                    {"origin": frame.origin, "x_dir": frame.x, "y_dir": frame.y}});
            }
            if let Some(sketch) = row.get_mut("sketch") {
                loops::join_ends(sketch);
                loops::drop_joined_tangents(sketch);
            }
        }
        "extrude" => {
            // A thin wall follows its curves, not an area.
            if row.get("thin").is_none_or(Value::is_null) {
                profiles(row, sketches)?;
            }
            let cut = row.get("operation").and_then(Value::as_str) == Some("cut");
            let extent = row.get_mut("extent").ok_or("it has no extent")?;
            // How far a through-all join reaches, which says nothing about a cut.
            if let Some(fields) = extent.as_object_mut().filter(|_| cut) {
                fields.remove("through_all_to_corner");
            }
            extrude(extent)?;
        }
        "revolve" => {
            profiles(row, sketches)?;
            // The rows hold values already, so the axis needs none to be looked up.
            if !revolve::aim(row, sketches, &BTreeMap::new())? {
                return Err("its profile does not lie on one side of the axis".to_owned());
            }
        }
        "sweep" => profiles(row, sketches)?,
        "shell" | "draft" | "offset_face" => shells::prepare(row)?,
        "hole" => {
            if let Some(hole) = row.get("hole") {
                only(hole, &["type", "tip_angle"], &ends::SEATS)?;
            }
            drill(row, sketches, bounds)?;
        }
        _ => {}
    }
    Ok(())
}

fn extrude(extent: &mut Value) -> Result<(), String> {
    let mut keys = vec![
        "distance",
        "distance2",
        "direction",
        "start_offset",
        "through_all",
    ];
    keys.extend(ends::EXTENT);
    keys.push("to_next");
    only(
        extent,
        &keys,
        &[
            "convention",
            "through_all_by_direction",
            "one_sided_direction",
            "second_follows_first",
            // Which bodies a join reaches, which the count and comparison of solids checks.
            "to_body_apart",
        ],
    )?;
    let negative = extent
        .get("distance")
        .and_then(Value::as_str)
        .is_some_and(|d| d.starts_with('-'));
    if extent.get("through_all").and_then(Value::as_bool) == Some(true)
        && negative
        && extent
            .get("through_all_by_direction")
            .and_then(Value::as_bool)
            != Some(true)
    {
        return Err(
            "through all with a negative distance that chooses its side is not supported yet"
                .to_owned(),
        );
    }
    let per_side = extent.get("direction").and_then(Value::as_str) == Some("symmetric")
        && extent.get("convention").and_then(Value::as_str) != Some("total_distance");
    if per_side {
        if let Some(distance) = extent.get_mut("distance") {
            let each = millimeters(distance).ok_or("its symmetric distance is missing")?;
            *distance = Value::from(format!("{} mm", each * 2.0));
        }
    }
    Ok(())
}

pub(crate) fn millimeters(value: &Value) -> Option<f64> {
    value.as_str()?.strip_suffix(" mm")?.parse().ok()
}

/// Writes the profile choice the way the macro takes it. SolidCraft's "every profile" fills a
/// loop inside another, and its drawn material keeps it as a hole, which is what FreeCAD makes
/// of a whole sketch. Neither is taken where the loops cannot be told apart.
pub(crate) fn profiles(row: &mut Value, sketches: &HashMap<u64, Value>) -> Result<(), String> {
    let chosen = row.pointer("/profiles/type").and_then(Value::as_str);
    let drawn = match chosen {
        Some("drawn_material") => true,
        Some("all") | None => false,
        _ => return Ok(()),
    };
    let filled = row
        .get("sketch")
        .and_then(Value::as_u64)
        .and_then(|id| sketches.get(&id)?.get("sketch"))
        .map(|sketch| loops::outermost(sketch, drawn))
        .transpose()?
        .flatten();
    let choice = match filled {
        Some(loops) => json!({"type": "curves", "loops": loops}),
        None if drawn => json!({"type": "all"}),
        None => return Ok(()),
    };
    if let Some(fields) = row.as_object_mut() {
        fields.insert("profiles".into(), choice);
    }
    Ok(())
}

/// How near (mm) a sketch plane must be to a side of the finished box to count as on it.
const ON_BOUNDS: f64 = 1e-3;

/// Sets the way a hole at sketch points drills, which SolidCraft takes from the material and not
/// from the saved direction, unless it is a single hole snapped to its point. Without solids here,
/// the finished box says which side of the sketch plane can hold material, and the comparison
/// in the macro checks the result.
fn drill(
    row: &mut Value,
    sketches: &HashMap<u64, Value>,
    bounds: Option<Bounds>,
) -> Result<(), String> {
    let [low, high] = bounds.ok_or(
        "holes at sketch points without a finished shape to check them are not supported yet",
    )?;
    let points = row.get("points").ok_or("it has no points")?;
    let set = |key: &str| points.get(key).and_then(Value::as_bool) == Some(true);
    let plane = points
        .get("sketch")
        .and_then(Value::as_u64)
        .and_then(|id| sketches.get(&id)?.get("plane"))
        .ok_or("its sketch is missing")?;
    let frame = Frame::of(plane)?;
    let normal = frame.normal();
    let length = dot(normal, normal).sqrt();
    if length < 1e-9 {
        return Err("sketches on this kind of plane are not supported yet".to_owned());
    }
    let normal = normal.map(|n| n / length);
    // The least and the most of the box along `axis`.
    let reach = |axis: Vector| {
        let mut ends = (0.0, 0.0);
        for ((a, l), h) in axis.into_iter().zip(low).zip(high) {
            ends.0 += (a * l).min(a * h);
            ends.1 += (a * l).max(a * h);
        }
        ends
    };
    let direction = if set("single") {
        vector(row.get("direction")).ok_or("it has no direction")?
    } else {
        // Into the material below the plane first, as SolidCraft looks, unless there is none.
        let under = dot(frame.origin, normal) > reach(normal).0 + ON_BOUNDS;
        let toward = if under != set("flip") { -1.0 } else { 1.0 };
        normal.map(|n| n * toward)
    };
    // SolidCraft moves a start in the air on to the first face and counts the depth from there.
    let back = direction.map(|d| -d);
    // A counterbore or countersink is measured from the face, as a depth is.
    let blind = row.get("depth").is_some_and(|depth| !depth.is_null()) || ends::seated(row);
    if blind && dot(frame.origin, back) > reach(back).1 + ON_BOUNDS {
        return Err("blind holes that start off the part are not supported yet".to_owned());
    }
    if let Some(fields) = row.as_object_mut() {
        fields.insert("direction".into(), json!(direction));
    }
    Ok(())
}

/// The least and the greatest corner of a box in model space, in millimeters.
type Bounds = [Vector; 2];

type Vector = [f64; 3];

fn along(a: Vector, x: Vector, u: f64, y: Vector, v: f64) -> Vector {
    let [a0, a1, a2] = a;
    let [x0, x1, x2] = x;
    let [y0, y1, y2] = y;
    [
        a0 + x0 * u + y0 * v,
        a1 + x1 * u + y1 * v,
        a2 + x2 * u + y2 * v,
    ]
}

fn cross(a: Vector, b: Vector) -> Vector {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    [a1 * b2 - a2 * b1, a2 * b0 - a0 * b2, a0 * b1 - a1 * b0]
}

fn dot(a: Vector, b: Vector) -> f64 {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    a0 * b0 + a1 * b1 + a2 * b2
}

fn vector(value: Option<&Value>) -> Option<Vector> {
    match value?.as_array()?.as_slice() {
        [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
        _ => None,
    }
}

/// A sketch plane in model space.
pub(crate) struct Frame {
    pub(crate) origin: Vector,
    pub(crate) x: Vector,
    pub(crate) y: Vector,
}

impl Frame {
    pub(crate) fn of(plane: &Value) -> Result<Frame, String> {
        let unsupported = || "sketches on this kind of plane are not supported yet".to_owned();
        match plane.get("type").and_then(Value::as_str) {
            Some("origin") => {
                let (x, y) = match plane.get("name").and_then(Value::as_str) {
                    Some("XY") => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                    Some("XZ") => ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
                    Some("YZ") => ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
                    _ => return Err(unsupported()),
                };
                Ok(Frame {
                    origin: [0.0; 3],
                    x,
                    y,
                })
            }
            Some("custom") => {
                let frame = plane.get("plane").ok_or_else(unsupported)?;
                Ok(Frame {
                    origin: vector(frame.get("origin")).ok_or_else(unsupported)?,
                    x: vector(frame.get("x_dir")).ok_or_else(unsupported)?,
                    y: vector(frame.get("y_dir")).ok_or_else(unsupported)?,
                })
            }
            // Bounded by the nesting the reader accepts.
            Some("offset") => {
                let base = Frame::of(plane.get("base").ok_or_else(unsupported)?)?;
                let distance = plane
                    .get("distance")
                    .and_then(millimeters)
                    .ok_or_else(unsupported)?;
                let origin = along(base.origin, base.normal(), distance, [0.0; 3], 0.0);
                Ok(Frame { origin, ..base })
            }
            _ => Err(unsupported()),
        }
    }

    pub(crate) fn normal(&self) -> Vector {
        cross(self.x, self.y)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dutchman_solidcraft::saved;

    use super::*;

    fn read(features: Value) -> saved::SavedDesign {
        let design = json!({"format": "solidcraft/98", "name": "Block", "units": "mm",
            "params": [], "features": features});
        saved::read(&serde_json::to_vec(&design).unwrap()).unwrap()
    }

    fn written(features: Value, finished: Option<&Finished>) -> (Result<String, Error>, Report) {
        let design = read(features);
        let part = &design.parts[0];
        let mut out = Vec::new();
        let mut report = Report::default();
        let result = FreeCadWriter::new()
            .write_history(
                "Block",
                &part.mapping,
                &part.parameters,
                finished,
                &mut out,
                &mut report,
            )
            .map(|()| String::from_utf8_lossy(&out).into_owned());
        (result, report)
    }

    #[test]
    fn a_step_it_cannot_rebuild_needs_the_finished_shape() {
        let rows = json!([{"id": 1, "name": "Round", "type": "fillet", "radius": "1 mm"}]);
        assert!(written(rows.clone(), None).0.is_err());
        let finished = Finished {
            step: "ISO-10303-21;".to_owned(),
            volume_mm3: 1.0,
            area_mm2: 6.0,
            bbox_mm: [[0.0; 3], [1.0; 3]],
            center_mm: [0.0; 3],
            bodies: 1,
            faces: 6,
            steps: Vec::new(),
        };
        let (script, report) = written(rows, Some(&finished));
        let script = script.unwrap();
        assert!(script.contains("original = original_step("));
        assert!(script.contains(SKETCHES));
        assert_eq!(report.outcome().unwrap().mode, Mode::Import);
    }

    #[test]
    fn symmetric_distances_become_totals_and_seeds_become_names() {
        let rows = [
            json!({"id": 1, "name": "Pad", "type": "extrude",
                "extent": {"distance": "2 mm", "direction": "symmetric"}}),
            json!({"id": 2, "name": "Row", "type": "pattern", "features": [1], "pattern":
                {"type": "rectangular", "dir1": [1, 0, 0], "count1": "2", "spacing1": "5 mm"}}),
        ];
        let rows = prepared(&rows, &[], None, &[]).unwrap();
        assert_eq!(rows[0]["extent"]["distance"], "4 mm");
        assert_eq!(rows[1]["features"], json!(["Pad"]));
    }

    /// A profile 5 to 10 mm along the sketch's x, on the XZ plane (normal +Y).
    fn turned(axis: Value, angle: &str) -> [Value; 2] {
        [
            json!({"id": 1, "name": "S", "type": "sketch",
                "plane": {"type": "origin", "name": "XZ"},
                "sketch": {"points": [{"id": "origin", "pos": [0, 0]}, {"pos": [5, 0]},
                        {"pos": [10, -4]}],
                    "curves": [{"id": "l1", "type": "line", "a": 1, "b": 2}]}}),
            json!({"id": 2, "name": "R", "type": "revolve", "sketch": 1, "axis": axis,
                "angle": angle}),
        ]
    }

    #[test]
    fn a_positive_angle_turns_toward_the_sketch_normal() {
        // Z cross X is +Y, the normal: right-handed already.
        let world = json!({"type": "world", "axis": "Z"});
        let rows = prepared(&turned(world.clone(), "90 deg"), &[], None, &[]).unwrap();
        assert_eq!(rows[1]["axis"]["dir"], json!([0.0, 0.0, 1.0]));
        assert_eq!(rows[1]["axis"]["type"], "line");
        let down = json!({"type": "line", "origin": [0, 0, 0], "dir": [0, 0, -1]});
        let rows = prepared(&turned(down, "90 deg"), &[], None, &[]).unwrap();
        assert_eq!(rows[1]["axis"]["dir"], json!([0.0, 0.0, 1.0]));
        let rows = prepared(&turned(world, "-90 deg"), &[], None, &[]).unwrap();
        assert_eq!(rows[1]["axis"]["dir"], json!([0.0, 0.0, 1.0]));
        assert_eq!(rows[1]["angle"], "-90 deg");
    }

    #[test]
    fn an_axis_line_may_belong_to_another_sketch() {
        let [profile, mut turn] = turned(
            json!({"type": "sketch_line", "sketch": 3, "curve": "l1"}),
            "90 deg",
        );
        // On the YZ plane, pointing down the model's Z.
        let other = json!({"id": 3, "name": "A", "type": "sketch",
            "plane": {"type": "origin", "name": "YZ"},
            "sketch": {"points": [{"id": "origin", "pos": [0, 0]}, {"pos": [0, 1]},
                    {"pos": [0, 0]}],
                "curves": [{"id": "l1", "type": "line", "a": 1, "b": 2}]}});
        turn["id"] = json!(4);
        let rows = prepared(&[profile, other, turn], &[], None, &[]).unwrap();
        assert_eq!(rows[2]["axis"]["origin"], json!([0.0, 0.0, 1.0]));
        assert_eq!(rows[2]["axis"]["dir"], json!([0.0, 0.0, 1.0]));
    }

    #[test]
    fn a_profile_on_both_sides_of_the_axis_is_refused() {
        let mut rows = turned(json!({"type": "world", "axis": "Z"}), "90 deg");
        rows[0]["sketch"]["points"][1]["pos"] = json!([-5, 0]);
        let why = prepared(&rows, &[], None, &[]).unwrap_err();
        assert!(why.contains("one side of the axis"), "{why}");
    }

    const BOX: Option<Bounds> = Some([[-20.0, -15.0, 0.0], [20.0, 15.0, 10.0]]);

    /// Two holes at points of a sketch on XY, `up` millimeters along its normal.
    fn drilled(up: &str, hole: &Value) -> [Value; 2] {
        let mut row = json!({"id": 2, "name": "Bore", "type": "hole", "diameter": "5",
            "direction": [0, 0, 1], "hole": {"type": "simple"},
            "points": {"sketch": 1, "ids": ["p1"]}});
        for (key, value) in hole.as_object().unwrap() {
            row[key.as_str()] = value.clone();
        }
        [
            json!({"id": 1, "name": "Spots", "type": "sketch", "plane": {"type": "offset",
                "base": {"type": "origin", "name": "XY"}, "distance": up},
                "sketch": {"points": [{"id": "origin", "pos": [0, 0]},
                    {"id": "p1", "pos": [1, 2]}], "curves": []}}),
            row,
        ]
    }

    #[test]
    fn a_hole_at_sketch_points_drills_toward_the_material() {
        let way = |up: &str, hole: Value| {
            prepared(&drilled(up, &hole), &[], BOX, &[]).unwrap()[1]["direction"].clone()
        };
        let down = json!([0.0, 0.0, -1.0]);
        let up = json!([0.0, 0.0, 1.0]);
        // The saved direction points up, out of the part, and is not what SolidCraft uses.
        assert_eq!(way("10", json!({})), down);
        // A through hole stays one.
        let rows = prepared(&drilled("10", &json!({})), &[], BOX, &[]).unwrap();
        assert!(rows[1].get("depth").is_none());
        assert_eq!(way("5", json!({"depth": "4"})), down);
        assert_eq!(way("0", json!({"direction": [0, 0, -1]})), up);
        let flip = json!({"points": {"sketch": 1, "ids": ["p1"], "flip": true}});
        assert_eq!(way("5", flip), up);
        let single = json!({"points": {"sketch": 1, "ids": ["p1"], "single": true}});
        assert_eq!(way("0", single), up);
    }

    #[test]
    fn holes_that_cannot_be_placed_are_refused() {
        let why = |up: &str, hole: Value, bounds: Option<Bounds>| {
            prepared(&drilled(up, &hole), &[], bounds, &[]).unwrap_err()
        };
        assert!(why("10", json!({}), None).contains("without a finished shape"));
        for off in ["14", "-3"] {
            assert!(why(off, json!({"depth": "4"}), BOX).contains("start off the part"));
            assert!(prepared(&drilled(off, &json!({})), &[], BOX, &[]).is_ok());
        }
        for (key, value) in [
            ("mirror_outward", json!(true)),
            ("old_surface_start", json!(true)),
            ("measure_from", json!("position")),
            ("targets", json!(["Body1"])),
        ] {
            let mut hole = json!({});
            hole[key] = value;
            assert!(why("10", hole, BOX).contains(key), "{key}");
        }
        assert!(prepared(
            &drilled("10", &json!({"participants": ["*"]})),
            &[],
            BOX,
            &[]
        )
        .is_ok());
        // A hole limited to chosen bodies drills only those.
        let chosen = json!({"participants": ["Body1"]});
        let rows = prepared(&drilled("10", &chosen), &[], BOX, &[]).unwrap();
        assert_eq!(rows[1]["only_bodies"], json!(["Body1"]));
    }

    #[test]
    fn every_profile_fills_nested_loops_and_drawn_material_keeps_them() {
        let finished = Finished {
            step: "ISO-10303-21;".to_owned(),
            volume_mm3: 1.0,
            area_mm2: 6.0,
            bbox_mm: [[0.0; 3], [1.0; 3]],
            center_mm: [0.0; 3],
            bodies: 1,
            faces: 6,
            steps: Vec::new(),
        };
        let rows = |profiles: &str| {
            json!([
                {"id": 1, "name": "S", "type": "sketch",
                    "plane": {"type": "origin", "name": "XY"},
                    "sketch": {"points": [{"id": "origin", "pos": [0, 0]}], "constraints": [], "curves": [
                        {"id": "c1", "type": "circle", "c": 0, "r": 10},
                        {"id": "c2", "type": "circle", "c": 0, "r": 4}]}},
                {"id": 2, "name": "E", "type": "extrude", "sketch": 1,
                    "profiles": {"type": profiles}, "operation": "new_body",
                    "extent": {"distance": "5", "direction": "positive"}}])
        };
        let script = |profiles: &str| written(rows(profiles), Some(&finished)).0.unwrap();
        assert!(script("all").contains(r#"\"loops\":[[\"c1\"]]"#));
        assert!(!script("drawn_material").contains("drawn_material"));
    }

    #[test]
    fn the_later_step_kinds_are_written_through_their_own_functions() {
        let finished = Finished {
            step: "ISO-10303-21;".to_owned(),
            volume_mm3: 1.0,
            area_mm2: 6.0,
            bbox_mm: [[0.0; 3], [1.0; 3]],
            center_mm: [0.0; 3],
            bodies: 1,
            faces: 6,
            steps: Vec::new(),
        };
        let rows = json!([
            {"id": 1, "name": "Base", "type": "cone", "operation": "new_body",
                "base": [0, 0, 0], "radius": "8", "top_radius": "4", "height": "12"},
            {"id": 2, "name": "Base", "type": "dome", "face": [0, 0, 12], "height": "3"},
            {"id": 3, "name": "Grow", "type": "scale", "bodies": ["Body1"], "factor": "2",
                "origin": [0, 0, 0]}]);
        let (script, report) = written(rows, Some(&finished));
        let script = script.unwrap();
        assert_eq!(report.outcome().unwrap().mode, Mode::History);
        for part in ["def more_dome", "def step_scale", "Base (2)"] {
            assert!(script.contains(part), "{part}");
        }
    }

    #[test]
    fn a_repeated_name_takes_the_step_id() {
        let rows = distinct(vec![
            json!({"id": 1, "name": "Pad"}),
            json!({"id": 2, "name": "Pad"}),
        ]);
        assert_eq!(rows[0]["name"], "Pad");
        assert_eq!(rows[1]["name"], "Pad (2)");
    }

    #[test]
    fn a_sketch_without_its_origin_point_is_refused_by_name() {
        let sketch = |points: Value| {
            json!({"id": 1, "name": "S", "type": "sketch",
                "plane": {"type": "origin", "name": "XY"},
                "sketch": {"points": points, "curves": [], "constraints": []}})
        };
        let why = prepared(
            &[sketch(json!([{"id": "p1", "pos": [5, 0]}]))],
            &[],
            None,
            &[],
        )
        .unwrap_err();
        assert_eq!(why, "feature \"S\": its sketch has no origin point");
        let moved = sketch(json!([{"id": "origin", "pos": [5, 0]}]));
        let why = prepared(&[moved], &[], None, &[]).unwrap_err();
        assert!(why.contains("not at (0, 0)"), "{why}");
    }

    #[test]
    fn an_origin_point_listed_later_becomes_the_first_point() {
        let row = json!({"id": 1, "name": "S", "type": "sketch",
            "plane": {"type": "origin", "name": "XY"},
            "sketch": {
                "points": [{"id": "p1", "pos": [5, 0]}, {"id": "p2", "pos": [9, 0]},
                    {"id": "origin", "pos": [0, 0]}],
                "curves": [{"id": "l1", "type": "line", "a": 0, "b": 1},
                    {"id": "l2", "type": "line", "a": 2, "b": 0}],
                "constraints": [
                    {"type": "distance", "p": 2, "q": 0, "value": 5},
                    {"type": "horizontal", "l": 0}]}});
        let rows = prepared(&[row], &[], None, &[]).unwrap();
        let sketch = &rows[0]["sketch"];
        assert_eq!(sketch["points"][0]["id"], "origin");
        assert_eq!(sketch["points"][2]["id"], "p1");
        assert_eq!(sketch["curves"][0]["a"], 2);
        assert_eq!(sketch["curves"][0]["b"], 1);
        assert_eq!(sketch["curves"][1]["a"], 0);
        assert_eq!(sketch["curves"][1]["b"], 2);
        assert_eq!(sketch["constraints"][0]["p"], 0);
        assert_eq!(sketch["constraints"][0]["q"], 2);
        // A curve, not a point.
        assert_eq!(sketch["constraints"][1]["l"], 0);
    }

    #[test]
    fn what_only_records_how_a_step_was_made_is_not_refused() {
        let apart = json!({"id": 1, "name": "E", "type": "extrude",
            "extent": {"distance": "5 mm", "to_body_apart": true}});
        assert!(prepared(&[apart], &[], None, &[]).is_ok());
        let mut hole = json!({"id": 9, "name": "Placed", "type": "hole",
            "position": [0, 0, 10], "direction": [0, 0, -1], "diameter": "5 mm",
            "hole": {"type": "simple"}, "face_names": ["F1:+z"],
            "references": [{"distance": "8 mm", "edge": [-20, 0, 10]}]});
        let why = prepared(&[hole.take()], &[], None, &[])
            .err()
            .unwrap_or_default();
        assert!(!why.contains("references"), "{why}");
    }

    #[test]
    fn offset_planes_become_custom_planes() {
        let rows = [
            json!({"id": 1, "name": "S", "type": "sketch", "plane": {"type": "offset",
                "base": {"type": "origin", "name": "XZ"}, "distance": "8"}}),
            json!({"id": 2, "name": "Ball", "type": "sphere", "radius": "1 mm"}),
        ];
        let rows = prepared(&rows, &[], None, &[]).unwrap();
        assert_eq!(rows[0]["plane"]["type"], "custom");
        assert_eq!(rows[0]["plane"]["plane"]["origin"], json!([0.0, 8.0, 0.0]));
    }

    #[test]
    fn settings_the_generator_ignores_are_refused_by_name() {
        let refused = |row: Value| prepared(&[row], &[], None, &[]).unwrap_err();
        let pattern = |key: &str, value: Value| {
            let mut layout = json!({"type": "rectangular", "dir1": [1, 0, 0], "count1": "2",
                "spacing1": "5 mm"});
            layout[key] = value;
            json!({"id": 1, "name": "P", "type": "pattern", "features": [1], "pattern": layout})
        };
        for (key, value) in [
            ("skip_members", json!([[1]])),
            ("reference1", json!({"offset": "1"})),
            ("copy_at_end1", json!(true)),
            ("from_the_future", json!(1)),
        ] {
            assert!(refused(pattern(key, value)).contains(key), "{key}");
        }
        let extrude = |extent: Value| json!({"name": "E", "type": "extrude", "extent": extent});
        for key in ["to2", "through_all2", "symmetric_offset"] {
            let mut extent = json!({"distance": "1 mm", "direction": "positive"});
            extent[key] = json!(true);
            assert!(refused(extrude(extent)).contains(key), "{key}");
        }
        let through = json!({"distance": "-1 mm", "direction": "positive", "through_all": true});
        assert!(refused(extrude(through)).contains("negative distance"));
        for key in ["to", "to_ref"] {
            let mut row = json!({"name": "R", "type": "revolve"});
            row[key] = json!("45 deg");
            assert!(refused(row).contains(key), "{key}");
        }
    }

    fn solid(row: Value) -> (Value, Value) {
        let mut rows = prepared(&[row], &[], None, &[]).unwrap();
        let extrude = rows.pop().unwrap();
        (rows.pop().unwrap(), extrude)
    }

    fn block(extra: &Value) -> Value {
        let mut row = json!({"id": 1, "name": "Stock", "type": "box", "corner": [1, 2, 3],
            "length": "10", "width": "20", "height": "5", "operation": "new_body",
            "body_names": ["Base"]});
        for (key, value) in extra.as_object().unwrap() {
            row[key.as_str()] = value.clone();
        }
        row
    }

    #[test]
    fn a_box_becomes_its_base_rectangle_and_an_extrude_with_its_name() {
        let origin = |extra: Value| solid(block(&extra)).0["plane"]["plane"]["origin"].clone();
        assert_eq!(origin(json!({})), json!([1.0, 2.0, 3.0]));
        assert_eq!(origin(json!({"centred": true})), json!([-4.0, -8.0, 0.5]));
        assert_eq!(
            origin(json!({"length": "-10", "height": "-5"})),
            json!([-9.0, 2.0, -2.0])
        );
        let (sketch, extrude) = solid(block(&json!({})));
        assert_eq!(sketch["name"], "Stock sketch");
        assert_eq!(sketch["sketch"]["points"][2]["pos"], json!([10.0, 20.0]));
        assert_eq!(extrude["name"], "Stock");
        assert_eq!(extrude["id"], 1);
        assert_eq!(extrude["sketch"], sketch["id"]);
        assert_eq!(extrude["extent"]["distance"], "5 mm");
        assert_eq!(extrude["body_names"], json!(["Base"]));
        // A quarter turn about Z: the box's X is the model's Y.
        let turn = json!({"turn": [[0, 1, 0, 0], [-1, 0, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]});
        let (sketch, _) = solid(block(&turn));
        assert_eq!(sketch["plane"]["plane"]["x_dir"], json!([0.0, 1.0, 0.0]));
        assert_eq!(sketch["plane"]["plane"]["y_dir"], json!([-1.0, 0.0, 0.0]));
    }

    #[test]
    fn a_cylinder_becomes_its_base_circle_and_a_negative_height_turns_it_over() {
        let row = |height: &str| {
            json!({"id": 1, "name": "Pin", "type": "cylinder", "base": [1, 2, 3],
                "radius": "3", "height": height, "operation": "cut"})
        };
        let (sketch, extrude) = solid(row("5"));
        assert_eq!(sketch["plane"]["plane"]["x_dir"], json!([1.0, 0.0, 0.0]));
        assert_eq!(sketch["plane"]["plane"]["y_dir"], json!([0.0, 1.0, 0.0]));
        assert_eq!(sketch["sketch"]["curves"][0]["r"], 3.0);
        assert_eq!(extrude["operation"], "cut");
        let (sketch, extrude) = solid(row("-5"));
        assert_eq!(sketch["plane"]["plane"]["x_dir"], json!([-1.0, 0.0, 0.0]));
        assert_eq!(extrude["extent"]["distance"], "5 mm");
    }

    #[test]
    fn a_box_that_cannot_be_placed_is_refused_by_name() {
        let why = |extra: Value| prepared(&[block(&extra)], &[], None, &[]).unwrap_err();
        assert!(why(json!({"height": "0"})).contains("height"));
        assert!(
            why(json!({"turn": [[2, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]}))
                .contains("rotation")
        );
        assert!(why(json!({"keep_removed": true})).contains("keep_removed"));
    }

    #[test]
    fn a_pattern_finds_a_box_and_the_report_shows_one_step() {
        let rows = json!([
            {"id": 1, "name": "Stock", "type": "box", "corner": [0, 0, 0], "length": "10",
                "width": "10", "height": "5", "operation": "new_body"},
            {"id": 2, "name": "Row", "type": "pattern", "features": [1], "pattern":
                {"type": "rectangular", "dir1": [1, 0, 0], "count1": "2", "spacing1": "10"}}]);
        let (script, report) = written(rows, None);
        let script = script.unwrap();
        assert!(script.contains(r#"\"features\":[\"Stock\"]"#));
        let steps = &report.outcome().unwrap().features;
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].kind, "box");
    }

    #[test]
    fn a_through_all_cut_is_taken_whatever_its_join_reach() {
        let row = |operation: &str| {
            json!({"id": 1, "name": "E", "type": "extrude", "operation": operation,
                "extent": {"distance": "1 mm", "direction": "positive", "through_all": true,
                    "through_all_to_corner": true}})
        };
        assert!(prepared(&[row("cut")], &[], None, &[]).is_ok());
        let why = prepared(&[row("join")], &[], None, &[]).unwrap_err();
        assert!(why.contains("through_all_to_corner"), "{why}");
    }

    /// A box from z = 0 to 10, then a 6 mm hole placed by position.
    fn bored(hole: &Value) -> Vec<Value> {
        let mut row = json!({"id": 2, "name": "Bore", "type": "hole", "diameter": "6",
            "direction": [0, 0, -1], "position": [9, 6, 10], "face_names": ["F1:+z"],
            "hole": {"type": "simple"}});
        for (key, value) in hole.as_object().unwrap() {
            row[key.as_str()] = value.clone();
        }
        vec![
            json!({"id": 1, "name": "Block", "type": "box", "corner": [-20, -15, 0],
                "length": "40", "width": "30", "height": "10", "operation": "new_body"}),
            row,
        ]
    }

    fn start_of(rows: &[Value]) -> Result<Value, String> {
        let rows = prepared(rows, &[], BOX, &[])?;
        let sketch = rows.iter().rev().nth(1).unwrap();
        Ok(sketch["plane"]["plane"]["origin"].clone())
    }

    #[test]
    fn a_placed_hole_becomes_a_sketch_point_and_a_hole_with_its_name() {
        let rows = prepared(&bored(&json!({"depth": "4"})), &[], BOX, &[]).unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[2]["name"], "Bore sketch");
        assert_eq!(rows[3]["name"], "Bore");
        assert_eq!(rows[3]["id"], 2);
        assert_eq!(rows[3]["points"]["sketch"], rows[2]["id"]);
        assert_eq!(rows[3]["depth"], "4 mm");
        assert!(rows[3].get("position").is_none());
    }

    #[test]
    fn a_placed_hole_starts_where_solidcraft_starts_it() {
        let start = |hole: Value| start_of(&bored(&hole)).unwrap();
        let top = json!([9.0, 6.0, 10.0]);
        assert_eq!(start(json!({"depth": "4"})), top);
        // A picked face has moved since the hole was saved, and the hole goes with it.
        assert_eq!(start(json!({"depth": "4", "position": [9, 6, 7]})), top);
        // A free start in the air moves to the first face.
        let air = json!({"depth": "4", "position": [9, 6, 25], "face_names": []});
        assert_eq!(start(air), top);
        // Taken from the position, it stays in the air.
        let kept = json!({"depth": "20", "position": [9, 6, 25], "face_names": [],
            "from_position": true});
        assert_eq!(start(kept), json!([9.0, 6.0, 25.0]));
        let under = json!({"depth": "4", "position": [9, 6, 0], "direction": [0, 0, 1],
            "face_names": ["F1:-z"]});
        assert_eq!(start(under), json!([9.0, 6.0, 0.0]));
    }

    #[test]
    fn a_placed_hole_that_cannot_be_shown_on_a_face_is_refused() {
        let why = |hole: Value| start_of(&bored(&hole)).unwrap_err();
        for hole in [
            // Inside the part, beside the face, and on a face the rows do not know.
            json!({"depth": "4", "position": [9, 6, 5], "face_names": []}),
            json!({"depth": "4", "position": [50, 6, 10]}),
            json!({"depth": "4", "face_names": ["F9:+z"]}),
        ] {
            assert!(why(hole).contains("not shown to be on a face"));
        }
        assert!(why(json!({"hole": {"type": "tapped"}})).contains("tapped holes"));
        // After a cut the face may be gone.
        let mut rows = bored(&json!({"depth": "4"}));
        rows.insert(
            1,
            json!({"id": 3, "name": "Slot", "type": "box", "corner": [0, 0, 5],
                "length": "30", "width": "20", "height": "5", "operation": "cut"}),
        );
        assert!(start_of(&rows).is_err());
    }

    fn measured(bbox_mm: Bounds) -> Finished {
        Finished {
            step: "ISO-10303-21;".to_owned(),
            volume_mm3: 1.0,
            area_mm2: 6.0,
            bbox_mm,
            center_mm: [0.0; 3],
            bodies: 1,
            faces: 6,
            steps: Vec::new(),
        }
    }

    #[test]
    fn every_profile_of_a_revolve_and_a_sweep_fills_nested_loops() {
        let section = json!({"id": 1, "name": "S", "type": "sketch",
            "plane": {"type": "origin", "name": "XY"},
            "sketch": {"points": [{"id": "origin", "pos": [0, 0]}, {"pos": [10, 0]}],
                "constraints": [], "curves": [
                {"id": "c1", "type": "circle", "c": 1, "r": 2},
                {"id": "c2", "type": "circle", "c": 1, "r": 1}]}});
        for row in [
            json!({"id": 2, "name": "R", "type": "revolve", "sketch": 1, "angle": "90",
                "axis": {"type": "world", "axis": "Y"}}),
            json!({"id": 2, "name": "W", "type": "sweep", "sketch": 1, "path_sketch": 3,
                "path": ["l1"]}),
        ] {
            let taken = |profiles: &str| {
                let mut row = row.clone();
                row["profiles"] = json!({"type": profiles});
                prepared(&[section.clone(), row], &[], None, &[]).unwrap()[1]["profiles"].clone()
            };
            assert_eq!(taken("all"), json!({"type": "curves", "loops": [["c1"]]}));
            assert_eq!(taken("drawn_material"), json!({"type": "all"}));
        }
    }

    #[test]
    fn a_hole_on_an_end_of_a_cylinder_starts_on_it_whatever_the_sign_of_its_height() {
        for (height, low, high) in [("10", 0.0, 10.0), ("-10", -10.0, 0.0)] {
            // The top is the end the saved axis points to, and the bottom the other.
            for (face, at, down) in [("top", high, -1), ("bottom", low, 1)] {
                let rows = [
                    json!({"id": 1, "name": "Puck", "type": "cylinder", "base": [0, 0, 0],
                        "radius": "5", "height": height, "operation": "new_body"}),
                    json!({"id": 2, "name": "Bore", "type": "hole", "diameter": "2",
                        "depth": "4", "direction": [0, 0, down], "position": [1, 0, 3],
                        "face_names": [format!("F1:{face}")], "hole": {"type": "simple"}}),
                ];
                let bounds = Some([[-5.0, -5.0, low], [5.0, 5.0, high]]);
                let rows = prepared(&rows, &[], bounds, &[]).unwrap();
                assert_eq!(
                    rows[2]["plane"]["plane"]["origin"],
                    json!([1.0, 0.0, at]),
                    "{height} {face}"
                );
            }
        }
    }

    #[test]
    fn a_hole_taken_from_its_position_needs_no_finished_shape_and_says_so() {
        let rows = json!(bored(&json!({"depth": "4", "from_position": true,
            "position": [9, 6, 25], "face_names": []})));
        let start = prepared(rows.as_array().unwrap(), &[], None, &[]).unwrap();
        assert_eq!(
            start[2]["plane"]["plane"]["origin"],
            json!([9.0, 6.0, 25.0])
        );
        let (script, report) = written(rows.clone(), None);
        assert!(script.unwrap().contains("Nothing was compared"));
        assert!(matches!(&report.outcome().unwrap().check,
            Check::Unverified(why) if why.contains(crate::NOT_COMPARED)));
        let (script, report) = written(rows, Some(&measured(BOX.unwrap())));
        assert!(!script.unwrap().contains("Nothing was compared"));
        assert!(matches!(&report.outcome().unwrap().check,
            Check::Unverified(why) if !why.contains(crate::NOT_COMPARED)));
    }

    #[test]
    fn a_box_and_a_cylinder_open_a_body_each() {
        let rows = json!([
            {"id": 1, "name": "Stock", "type": "box", "corner": [0, 0, 0], "length": "10",
                "width": "10", "height": "5", "operation": "new_body"},
            {"id": 2, "name": "Pin", "type": "cylinder", "base": [30, 0, 0], "radius": "2",
                "height": "5", "operation": "new_body"}]);
        let finished = measured([[0.0, -2.0, 0.0], [32.0, 10.0, 5.0]]);
        let (script, report) = written(rows.clone(), Some(&finished));
        let script = script.unwrap();
        assert_eq!(script.matches("rebuild_bodies(json.loads").count(), 4);
        assert_eq!(report.outcome().unwrap().features.len(), 2);
        let why = written(rows, None).0.unwrap_err().to_string();
        assert!(why.contains("several bodies"), "{why}");
    }

    #[test]
    fn a_new_sketch_takes_a_name_and_an_id_no_step_has() {
        let design = read(json!([
            {"id": 9, "name": "Off", "type": "sketch", "suppressed": true,
                "plane": {"type": "origin", "name": "XY"},
                "sketch": {"points": [], "curves": [], "constraints": []}},
            {"id": 1, "name": "Stock", "type": "box", "corner": [0, 0, 0], "length": "10",
                "width": "10", "height": "5", "operation": "new_body"},
            {"id": 2, "name": "Stock sketch", "type": "extrude", "sketch": 9,
                "profiles": {"type": "all"}, "operation": "join",
                "extent": {"distance": "1", "direction": "positive"}}]));
        let mapping = &design.parts[0].mapping;
        let live = mapping.features.as_ref().unwrap();
        let rows = prepared(live, &[], None, &mapping.outcomes).unwrap();
        assert_eq!(rows[0]["name"], "Stock sketch_");
        assert_eq!(rows[0]["id"], 10);
        // A step no longer in the design at all is still not taken over.
        let rows = prepared(live, &[], None, &[]).unwrap();
        assert_eq!(rows[0]["id"], 10);
    }
}
