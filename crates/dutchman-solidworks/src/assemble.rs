//! Builds a macro from mapped history rows: the steps in turn, then the module around them.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use serde_json::Value;

use crate::assembly;
use crate::bodies;
use crate::curves;
use crate::datum;
use crate::dome;
use crate::edges;
use crate::extrusion::{FLAT_PRELUDE, SHAPED_PRELUDE};
use crate::faces;
use crate::features::{self, Built};
use crate::generate::{
    origin_plane, string_variable, text, AxisPlan, AxisSpec, Procedure, Side, CUT_ENDS_PRELUDE,
    CUT_PRELUDE, ENTITIES_PER_SUB, EXTRUDE_ENDS_PRELUDE, MAX_ROWS, PLANES_PRELUDE, PRELUDE,
    REVOLVE_PRELUDE,
};
use crate::history::{self, Rescue};
use crate::lower::Lowering;
use crate::multi;
use crate::paths;
use crate::planes;
use crate::relations::{self, Equations};
use crate::revolution::TURN_PRELUDE;
use crate::splines;

/// The optional helper procedures a macro's features call.
#[derive(Clone, Copy, Default)]
pub(crate) struct Helpers {
    pub(crate) cut: bool,
    pub(crate) extrude_ends: bool,
    pub(crate) cut_ends: bool,
    pub(crate) planes: bool,
    pub(crate) made_planes: bool,
    pub(crate) relations: bool,
    pub(crate) links: bool,
    pub(crate) shaped: bool,
    pub(crate) turn: bool,
    pub(crate) pick: bool,
    pub(crate) distance: bool,
    pub(crate) flat: bool,
    pub(crate) replace: bool,
    pub(crate) twist: bool,
    pub(crate) tip: bool,
    pub(crate) dot: bool,
    pub(crate) dot_at: bool,
    features: bool,
    fillet: bool,
    chamfer: bool,
    shell: bool,
    draft: bool,
    pub(crate) combine: bool,
    pub(crate) name_body: bool,
    axis: bool,
    linear: bool,
    circular: bool,
    mirror: bool,
    plane_pick: bool,
    origin_pick: bool,
    pub(crate) on_face: bool,
    pub(crate) entry: bool,
    pub(crate) side: bool,
    pub(crate) ellipse: bool,
    pub(crate) ellipse_at: bool,
    pub(crate) spline: bool,
    pub(crate) spline_at: bool,
    pub(crate) plane_step: bool,
    pub(crate) start_face: bool,
    uneven_chamfer: bool,
    pub(crate) import: bool,
    pub(crate) scale: bool,
    pub(crate) remove: bool,
    pub(crate) sweep: bool,
    pub(crate) loft: bool,
    pub(crate) bodies: bool,
    pub(crate) common: bool,
    pub(crate) split_face: bool,
    pub(crate) face_sketch: bool,
    pub(crate) coil: bool,
    pub(crate) scoped: bool,
    pub(crate) pick_in: bool,
    pub(crate) keep_names: bool,
    pub(crate) common_with: bool,
    pub(crate) dome: bool,
}

/// What the last message of a macro without a fallback compares the part with: the original
/// geometry, as a STEP file beside the macro, measured in SolidWorks.
pub(crate) struct Original<'a> {
    pub(crate) step_file: &'a str,
}

/// A macro, and what it leaves out.
pub(crate) struct Written {
    pub(crate) text: String,
    pub(crate) notes: Vec<(String, String)>,
    /// How many features the macro rebuilds.
    pub(crate) rebuilt: usize,
    /// The first step a macro with a fallback cannot rebuild, and why.
    pub(crate) stopped: Option<(String, String)>,
    /// The id of that step, which tells it from another step of its name.
    pub(crate) stopped_id: Option<String>,
    /// STEP files of imported bodies, by file name.
    pub(crate) files: Vec<(String, Vec<u8>)>,
}

/// What the steps written so far leave behind for later ones.
#[derive(Default)]
pub(crate) struct State {
    names: BTreeSet<String>,
    pub(crate) made: HashMap<String, usize>,
    procedures: Vec<Procedure>,
    /// Whole procedures a step calls ahead of its sketch.
    pub(crate) checks: Vec<String>,
    /// For each history step written, the number of procedures up to its end.
    ends: Vec<usize>,
    /// Sketch constraints left out.
    pub(crate) skipped: usize,
    pub(crate) notes: Vec<(String, String)>,
    /// STEP files of imported bodies, by file name.
    pub(crate) files: Vec<(String, Vec<u8>)>,
    pub(crate) solid: bool,
    pub(crate) helpers: Helpers,
    /// Per `Axes` index placed in its sketch: which sides of it the profile lies on.
    pub(crate) placed: HashMap<usize, Side>,
    /// The `Made` slots of sketches on made planes.
    pub(crate) flips: BTreeSet<usize>,
    pub(crate) by_step: HashMap<String, Vec<usize>>,
    /// The `Made` slots of steps limited to some bodies.
    pub(crate) limited: BTreeSet<usize>,
    pub(crate) bodies: Vec<String>,
    /// Whether a later step refers to bodies by name, so that a second body may start.
    pub(crate) names_bodies: bool,
    /// Whether the part gets more than one body, so that each new one takes its saved name.
    pub(crate) several_bodies: bool,
    /// Whether a step after the one being written refers to bodies.
    names_later: bool,
}

pub(crate) struct Settings<'a> {
    pub(crate) parameters: &'a BTreeMap<String, String>,
    pub(crate) equations: &'a Equations,
}

impl State {
    /// Forgets what only the component just written has: its names, steps, and bodies. The
    /// procedures and helpers stay, and the next component's follow them.
    pub(crate) fn next_component(&mut self) {
        self.names.clear();
        self.made.clear();
        self.by_step.clear();
        self.placed.clear();
        self.bodies.clear();
        self.solid = false;
        self.names_later = false;
    }

    pub(crate) fn procedure_count(&self) -> usize {
        self.procedures.len()
    }

    pub(crate) fn ends(&self) -> &[usize] {
        &self.ends
    }

    /// Takes back the procedures and steps written past these counts.
    pub(crate) fn rewind(&mut self, procedures: usize, ends: usize) {
        self.procedures.truncate(procedures);
        self.ends.truncate(ends);
    }

    fn step(
        &mut self,
        row: &Value,
        axis: Option<(usize, bool)>,
        axes: &[(usize, AxisSpec)],
        settings: &Settings<'_>,
    ) -> Result<(), String> {
        let name = text(row, "name").unwrap_or("unnamed");
        if row.get("suppressed").and_then(Value::as_bool) == Some(true) {
            self.notes.push((
                name.to_owned(),
                "left out of the SolidWorks macro because it is suppressed".to_owned(),
            ));
            return Ok(());
        }
        if !self.names.insert(name.to_owned()) {
            return Err(
                "duplicate feature names are not supported yet in SolidWorks output".into(),
            );
        }
        if let Some(note) = text(row, "_note") {
            self.notes.push((name.to_owned(), note.to_owned()));
        }
        let slot = self.procedures.len();
        let (limited, limits) = self.limits(row)?;
        let row = &limited;
        let kind = text(row, "type").unwrap_or("unknown");
        let built = Built {
            parameters: settings.parameters,
            by_step: &self.by_step,
            bodies: &self.bodies,
        };
        let mut body = match kind {
            "sketch" => self.sketch(row, name, slot, axes, settings)?,
            "sweep" => self.sweep(row, name, slot)?,
            "loft" => self.loft(row, name, slot)?,
            "move" => self.move_body(row, name, slot, settings.parameters)?,
            "split_face" => self.split_face(row, name, slot, settings.parameters)?,
            "offset_face" => self.offset_face(row, name, slot, settings.parameters)?,
            "replace_face" => self.replace_face(row, name, slot, settings.parameters)?,
            "coil" => self.coil(row, name, slot)?,
            "thread" => self.thread(row, name)?,
            "construction_plane" => self.construction_plane(row, name, slot, settings)?,
            "import" => self.import(row, name, slot)?,
            "scale" => self.scale(row, name, slot, settings.parameters)?,
            "extrude" => self.extrude(row, name, slot, settings)?,
            "revolve" => self.revolve(row, name, slot, axis, settings)?,
            "fillet" if edges::varies(row) => return Err(edges::VARIABLE_REFUSAL.to_owned()),
            "fillet" => {
                let body = features::fillet(row, name, slot, &built)?;
                (self.helpers.fillet, self.helpers.pick) = (true, true);
                body
            }
            "chamfer" if edges::uneven(row) => {
                let body = edges::chamfer(row, name, slot, &built)?;
                (self.helpers.uneven_chamfer, self.helpers.pick) = (true, true);
                body
            }
            "chamfer" => {
                let body = features::chamfer(row, name, slot, &built)?;
                (self.helpers.chamfer, self.helpers.pick) = (true, true);
                body
            }
            "shell" => {
                let body = features::shell(row, name, slot, &built)?;
                (self.helpers.shell, self.helpers.pick) = (true, true);
                body
            }
            "draft" => {
                let body = features::draft(row, name, slot, &built)?;
                (self.helpers.draft, self.helpers.pick) = (true, true);
                (self.helpers.made_planes, self.helpers.plane_pick) = (true, true);
                body
            }
            "dome" => {
                let body = dome::dome(row, name, slot, settings.parameters)?;
                (self.helpers.dome, self.helpers.pick) = (true, true);
                self.helpers.made_planes = true;
                body
            }
            "rib" => return Err(RIB_REFUSAL.to_owned()),
            "combine" => {
                let mut body = features::combine(row, name, slot, &built)?;
                // The result keeps the target's name, for the steps that name it later.
                if self.names_bodies && self.names_later && row.get("_keep_name").is_none() {
                    if let Some(target) = text(row, "target") {
                        body.tail.push(string_variable("Title", target));
                        body.tail
                            .push(format!("    NameBody Made({slot}), Title\n"));
                        self.helpers.name_body = true;
                    }
                }
                self.helpers.combine = true;
                self.helpers.name_body |= row.get("_keep_name").is_some();
                self.helpers.bodies |= row.get("keep_tools").and_then(Value::as_bool) == Some(true);
                body
            }
            "pattern" => {
                let body = features::pattern(row, name, slot, &built)?;
                self.helpers.axis = true;
                if bodies::refers_to_bodies(row) {
                    (self.helpers.bodies, self.helpers.combine) = (true, true);
                }
                match row.get("pattern").and_then(|pattern| text(pattern, "type")) {
                    Some("circular") => self.helpers.circular = true,
                    _ => self.helpers.linear = true,
                }
                body
            }
            "mirror" => {
                let body = features::mirror(row, name, slot, &built)?;
                if bodies::refers_to_bodies(row) {
                    (self.helpers.bodies, self.helpers.combine) = (true, true);
                } else {
                    self.helpers.mirror = true;
                }
                if origin_plane(row.get("plane")).is_ok() {
                    (self.helpers.planes, self.helpers.origin_pick) = (true, true);
                } else {
                    (self.helpers.made_planes, self.helpers.plane_pick) = (true, true);
                }
                body
            }
            "remove" => self.remove_bodies(row, name, slot)?,
            other => {
                return Err(format!(
                    "{other} features are not supported yet in SolidWorks output"
                ))
            }
        };
        self.helpers.features |= !matches!(
            kind,
            "sketch"
                | "extrude"
                | "revolve"
                | "sweep"
                | "loft"
                | "coil"
                | "thread"
                | "construction_plane"
                | "import"
        );
        self.limit(row, slot, limits, &mut body);
        if matches!(kind, "sketch" | "construction_plane") {
            let id = row.get("id").cloned().unwrap_or(Value::Null);
            self.made.insert(id.to_string(), slot);
        }
        self.procedures.push(body);
        Ok(())
    }

    /// Names the body a new-body step made, when a later step refers to bodies or the part
    /// gets several.
    pub(crate) fn name_body(&mut self, row: &Value, slot: usize, tail: &mut Vec<String>) {
        if text(row, "operation") != Some("new_body") {
            return;
        }
        let saved = row.get("body_names").and_then(Value::as_array);
        // Which of several pieces takes which saved name cannot be told, so none is named.
        if saved.is_some_and(|names| names.len() > 1) {
            return;
        }
        let saved = saved
            .and_then(|names| names.first())
            .and_then(Value::as_str);
        if !(self.names_bodies || self.several_bodies && saved.is_some()) {
            return;
        }
        let body = saved.map_or_else(|| format!("Body{}", self.bodies.len() + 1), str::to_owned);
        tail.push(string_variable("Title", &body));
        tail.push(format!("    NameBody Made({slot}), Title\n"));
        self.bodies.push(body);
        self.helpers.name_body = true;
    }
}

/// `rows` with a name of its own for every step, as SolidWorks needs, and the saved names.
/// A later step of a name already taken gets its id added to it.
fn distinct_names(rows: &[Value]) -> (Vec<Value>, Vec<String>) {
    let saved: Vec<String> = rows
        .iter()
        .map(|row| text(row, "name").unwrap_or("unnamed").to_owned())
        .collect();
    // SolidWorks compares names without case.
    let mut taken: BTreeSet<String> = saved.iter().map(|name| name.to_lowercase()).collect();
    let mut seen = BTreeSet::new();
    let mut out = rows.to_vec();
    for (row, name) in out.iter_mut().zip(&saved) {
        if suppressed(row) || seen.insert(name.to_lowercase()) {
            continue;
        }
        let id = row
            .get("id")
            .map_or_else(|| "again".to_owned(), crate::regions::id_text);
        let mut wanted = format!("{name} ({id})");
        let mut number = 1_usize;
        while !taken.insert(wanted.to_lowercase()) {
            number += 1;
            wanted = format!("{name} ({id}, {number})");
        }
        if let Some(row) = row.as_object_mut() {
            row.insert("name".to_owned(), Value::String(wanted));
        }
    }
    (out, saved)
}

const RIB_REFUSAL: &str = "ribs are not supported yet in SolidWorks output: where a wall ends depends on the faces it meets";

/// The steps of one history, written into a `State`.
pub(crate) struct LaidOut {
    pub(crate) listed: Vec<history::Step>,
    /// The first step that cannot be written, and why.
    pub(crate) stopped: Option<(String, String)>,
    pub(crate) stopped_id: Option<String>,
    /// How many revolve axes the history draws.
    pub(crate) axes: usize,
}

impl LaidOut {
    /// Ends a history that cannot be read at its first step.
    pub(crate) fn ends_at_start(&mut self, why: &str) {
        let first = self.listed.first();
        let name = first.map_or("the design history", |step| step.name.as_str());
        self.stopped = Some((name.to_owned(), why.to_owned()));
        self.stopped_id = first.and_then(|step| step.id).map(|id| id.to_string());
    }
}

/// Writes the steps of `rows` into `state`, up to the first that cannot be written or that
/// `refusal` gives a reason against.
pub(crate) fn lay_out(
    state: &mut State,
    rows: &[Value],
    parameters: &BTreeMap<String, String>,
    equations: &Equations,
    refusal: &dyn Fn(&Value) -> Option<String>,
) -> LaidOut {
    let (rows, saved) = distinct_names(rows);
    let rows = rows.as_slice();
    let mut lowering = Lowering::new(parameters, rows);
    let mut lowered = Vec::new();
    // Each history row's place among the lowered rows.
    let mut groups = Vec::new();
    let mut failed = None;
    for (row, saved) in rows.iter().zip(&saved) {
        let made = match refusal(row) {
            Some(reason) if !suppressed(row) => Err(reason),
            _ => lowering.rows(row),
        };
        match made {
            Ok(made) => {
                let start = lowered.len();
                lowered.extend(made);
                groups.push((row, saved, start..lowered.len()));
            }
            Err(reason) => {
                failed = Some((saved.clone(), reason, step_id(row)));
                break;
            }
        }
    }
    let settings = Settings {
        parameters,
        equations,
    };
    // The design's steps, as the result file lists them.
    let listed: Vec<history::Step> = rows
        .iter()
        .zip(&saved)
        .filter(|(row, _)| !suppressed(row))
        .map(|(row, saved)| history::Step {
            id: row.get("id").and_then(Value::as_u64),
            name: saved.clone(),
        })
        .collect();
    let plan = AxisPlan::new(&lowered);
    state.names_bodies = lowered
        .iter()
        .any(|row| bodies::refers_to_bodies(row) || multi::scope(row).is_some());
    state.several_bodies = lowered.iter().filter(|row| multi::makes_body(row)).count() > 1;
    for (row, saved) in rows.iter().zip(&saved) {
        let name = text(row, "name").unwrap_or("unnamed");
        if name != saved {
            state.notes.push((
                saved.clone(),
                format!("two steps have this name; SolidWorks gets the later one as {name:?}"),
            ));
        }
    }
    let shared = |wanted: &str| {
        saved
            .iter()
            .filter(|saved| saved.eq_ignore_ascii_case(wanted))
            .count()
            > 1
    };
    let mut stopped = None;
    for (row, saved_name, group) in groups {
        let name = text(row, "name").unwrap_or("unnamed");
        let (first, skipped) = (state.procedures.len(), state.skipped);
        let (checks, helpers) = (state.checks.len(), state.helpers);
        let mut slots = Vec::new();
        for index in group {
            let Some(made) = lowered.get(index) else {
                continue;
            };
            let id = made.get("id").map(Value::to_string).unwrap_or_default();
            let axes = plan
                .by_sketch
                .get(&id)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let before = state.procedures.len();
            state.names_later = lowered
                .iter()
                .skip(index + 1)
                .any(|later| bodies::refers_to_bodies(later) || multi::scope(later).is_some());
            if let Err(reason) = state.step(made, plan.by_row.get(&index).copied(), axes, &settings)
            {
                stopped = Some((saved_name.clone(), reason, step_id(row)));
                break;
            }
            let shapes = !matches!(
                text(made, "type"),
                // An imported body is no feature a pattern or mirror could repeat.
                Some("sketch" | "construction_plane" | "thread" | "import")
            );
            if state.procedures.len() > before && shapes {
                slots.push(before);
            }
        }
        if stopped.is_some() {
            // A step is rebuilt whole or not at all.
            state.procedures.truncate(first);
            state.skipped = skipped;
            // Nor may what it asked for stay: a helper can call one only a whole step adds.
            state.checks.truncate(checks);
            state.helpers = helpers;
            break;
        }
        if !suppressed(row) {
            state.ends.push(state.procedures.len());
        }
        if let Some(id) = row.get("id") {
            state
                .by_step
                .insert(crate::regions::id_text(id), slots.clone());
        }
        // A name that several steps share says which of them is meant by none.
        if !shared(saved_name) {
            state.by_step.insert(name.to_owned(), slots);
        }
    }
    let stopped = stopped.or(failed);
    let stopped_id = stopped.as_ref().and_then(|(_, _, id)| id.clone());
    let stopped = stopped.map(|(name, reason, _)| (name, reason));
    LaidOut {
        listed,
        stopped,
        stopped_id,
        axes: plan.count,
    }
}

/// Builds the macro. With a `rescue`, the history ends at the first step that cannot be written,
/// and the macro measures its result.
pub(crate) fn build(
    rows: &[Value],
    parameters: &BTreeMap<String, String>,
    equations: &Equations,
    rescue: Option<&Rescue<'_>>,
    original: Option<&Original<'_>>,
) -> Result<Written, String> {
    if rows.len() > MAX_ROWS {
        return Err(format!(
            "{} history rows are more than the {MAX_ROWS} SolidWorks output supports yet",
            rows.len()
        ));
    }
    let mut state = State::default();
    let made = lay_out(&mut state, rows, parameters, equations, &|_| None);
    let (stopped, stopped_id) = (made.stopped, made.stopped_id);
    if rescue.is_none() {
        if let Some((name, reason)) = &stopped {
            return Err(format!("feature {name:?}: {reason}"));
        }
        if state.procedures.is_empty() {
            return Err("the part has no history to rebuild in SolidWorks".to_owned());
        }
    }
    let text = assemble(
        &state,
        &made.listed,
        made.axes,
        equations,
        stopped.as_ref(),
        rescue,
        original,
        None,
    )?;
    Ok(Written {
        rebuilt: state.procedures.len(),
        text,
        notes: state.notes,
        stopped,
        stopped_id,
        files: state.files,
    })
}

fn step_id(row: &Value) -> Option<String> {
    row.get("id").map(crate::regions::id_text)
}

fn suppressed(row: &Value) -> bool {
    row.get("suppressed").and_then(Value::as_bool) == Some(true)
}

#[allow(clippy::too_many_arguments)]
fn assemble(
    state: &State,
    listed: &[history::Step],
    axes: usize,
    equations: &Equations,
    stopped: Option<&(String, String)>,
    rescue: Option<&Rescue<'_>>,
    original: Option<&Original<'_>>,
    components: Option<&assembly::Main<'_>>,
) -> Result<String, String> {
    let helpers = &state.helpers;
    let procedures = &state.procedures;
    let count = procedures.len();
    let globals = !equations.statements.is_empty();
    let dropping = helpers.relations || helpers.links || globals;
    let original = original.filter(|_| rescue.is_none());
    let mut out = String::new();
    out.push_str("' Dutchman SolidWorks rebuild macro. Run it from Tools > Macro > Run.\n");
    if components.is_some() {
        out.push_str("' It builds each component as a part file beside itself, then an assembly of them.\n' Save it in a folder of its own first.\n");
    } else {
        let _ = writeln!(
            out,
            "' It opens a new part and rebuilds {count} features from the converted design's history."
        );
    }
    if let Some(rescue) = rescue {
        // The file name is made of safe characters only.
        let _ = writeln!(out, "' Finished shape: {}", rescue.step_file);
    }
    if let Some(original) = original {
        let _ = writeln!(out, "' Original shape: {}", original.step_file);
    }
    // VBA takes module declarations only before the first procedure.
    out.push_str("Option Explicit\n\nDim swApp As Object\nDim Part As Object\n");
    let _ = writeln!(out, "Dim Made(0 To {}) As Object", count.saturating_sub(1));
    let revolves = axes > 0;
    if revolves {
        let _ = writeln!(out, "Dim Axes(0 To {}) As Object", axes - 1);
    }
    if helpers.side {
        out.push_str("Dim DrillSide As Long\n");
    }
    if helpers.made_planes {
        out.push_str("Dim Turned As Boolean\n");
        let _ = writeln!(
            out,
            "Dim Flips(0 To {}) As Boolean",
            count.saturating_sub(1)
        );
    }
    if helpers.relations {
        out.push_str("Dim Segs() As Object\nDim Pts() As Object\nDim InputDims As Boolean\nDim WantX() As Double\nDim WantY() As Double\n");
    }
    if dropping {
        out.push_str("Dim Rhs As String\n");
    }
    out.push_str("Dim Dropped As Long\n");
    // The measuring helpers come with an imported body too, and read the tolerances. A history
    // macro with a fallback declares them with its other constants.
    if original.is_some() || rescue.is_none() && components.is_none() && helpers.import {
        out.push_str(history::TOLERANCES);
    }
    if helpers.features {
        out.push_str("Dim LastName As String\n");
    }
    if helpers.combine {
        out.push_str("Dim Tools() As Object\n");
    }
    if helpers.scoped {
        out.push_str("Dim Scope() As Object\nDim ScopeCount As Long\n");
    }
    if helpers.pick_in {
        out.push_str("Dim PickIn As String\n");
    }
    if helpers.keep_names {
        out.push_str("Dim Held As String\nDim HeldCount As Long\nDim Order As String\n");
    }
    if helpers.spline {
        out.push_str(
            "Dim PoleX() As Double\nDim PoleY() As Double\nDim PoleW() As Double\nDim LastBezier As Object\n",
        );
    }
    if helpers.flat {
        out.push_str("Dim FlatFace As Object\nDim FaceSide As Long\n");
    }
    if helpers.axis {
        out.push_str("Dim AxisBackwards(0 To 2) As Boolean\n");
    }
    // Where the script's id goes, once the rest of the script is known.
    let mut id_at = None;
    if let Some(rescue) = rescue {
        out.push_str(&history::declarations(rescue, state.skipped)?);
        id_at = Some(out.len());
        out.push_str(
            &PRELUDE
                .replacen(history::FAIL_STOPS, history::FAIL_RAISES, 1)
                .replacen(history::NO_PART_RAISES, history::NO_PART_STOPS, 1),
        );
    } else if let Some(components) = components {
        // Errors reach the handler of the component's procedure.
        components.declarations(&mut out);
        id_at = Some(out.len());
        out.push_str(
            &PRELUDE
                .replacen(history::FAIL_STOPS, history::FAIL_RAISES, 1)
                .replacen(history::NO_PART_RAISES, history::NO_PART_STOPS, 1),
        );
    } else {
        out.push_str(PRELUDE);
    }
    for (used, prelude) in [
        (helpers.cut, CUT_PRELUDE),
        (helpers.extrude_ends, EXTRUDE_ENDS_PRELUDE),
        (helpers.cut_ends, CUT_ENDS_PRELUDE),
        (helpers.planes, PLANES_PRELUDE),
        (revolves, REVOLVE_PRELUDE),
        (helpers.shaped, SHAPED_PRELUDE),
        (helpers.turn, TURN_PRELUDE),
        (helpers.made_planes, planes::PRELUDE),
        (helpers.plane_step, datum::PLANE_STEP_PRELUDE),
        (helpers.start_face, datum::START_FACE_PRELUDE),
        (helpers.ellipse, curves::ELLIPSE_PRELUDE),
        (helpers.ellipse_at, curves::ELLIPSE_AT_PRELUDE),
        (helpers.spline, splines::BEZIER_PRELUDE),
        (helpers.spline_at, splines::BEZIER_AT_PRELUDE),
        (helpers.relations, relations::PRELUDE),
        (dropping, relations::EQUATIONS_PRELUDE),
        (helpers.features, features::PRELUDE),
        (helpers.pick, features::PICK_PRELUDE),
        (helpers.distance, features::DISTANCE_PRELUDE),
        (helpers.flat, FLAT_PRELUDE),
        (helpers.replace, faces::REPLACE_PRELUDE),
        (helpers.on_face, features::ON_FACE_PRELUDE),
        (helpers.entry, features::ENTRY_PRELUDE),
        (helpers.side, features::SIDE_PRELUDE),
        (helpers.fillet, features::FILLET_PRELUDE),
        (helpers.chamfer, features::CHAMFER_PRELUDE),
        (helpers.uneven_chamfer, edges::CHAMFER_PRELUDE),
        (helpers.sweep, paths::SWEEP_PRELUDE),
        (helpers.loft, paths::LOFT_PRELUDE),
        (helpers.twist, paths::TWIST_PRELUDE),
        (helpers.tip, paths::TIP_PRELUDE),
        (helpers.dot, paths::DOT_PRELUDE),
        (helpers.dot_at, paths::DOT_AT_PRELUDE),
        (helpers.coil, paths::COIL_PRELUDE),
        (helpers.bodies, bodies::PRELUDE),
        (helpers.common, faces::COMMON_PRELUDE),
        (helpers.split_face, faces::SPLIT_FACE_PRELUDE),
        (helpers.face_sketch, faces::FACE_OUTLINE_PRELUDE),
        (helpers.shell, features::SHELL_PRELUDE),
        (helpers.draft, features::DRAFT_PRELUDE),
        (helpers.combine, features::COMBINE_PRELUDE),
        (helpers.name_body, features::NAME_BODY_PRELUDE),
        (helpers.axis, features::AXIS_PRELUDE),
        (helpers.linear, features::LINEAR_PRELUDE),
        (helpers.circular, features::CIRCULAR_PRELUDE),
        (helpers.mirror, features::MIRROR_PRELUDE),
        (helpers.plane_pick, features::PLANE_PICK_PRELUDE),
        (helpers.origin_pick, features::ORIGIN_PICK_PRELUDE),
        (
            rescue.is_some() || original.is_some() || components.is_some() || helpers.import,
            history::MEASURE_PRELUDE,
        ),
        (helpers.import, history::IMPORT_PRELUDE),
        (helpers.scale, bodies::SCALE_PRELUDE),
        (helpers.remove, bodies::REMOVE_PRELUDE),
        (rescue.is_some(), history::PRELUDE),
        (components.is_some(), history::step_prelude()),
        (components.is_some(), history::rows_prelude()),
        (helpers.scoped, multi::SCOPE_PRELUDE),
        (helpers.keep_names, multi::KEEP_NAMES_PRELUDE),
        (helpers.common_with, multi::COMMON_WITH_PRELUDE),
        (helpers.dome, dome::PRELUDE),
    ] {
        if !used {
            continue;
        }
        let mut prelude = prelude.to_owned();
        if helpers.scoped {
            prelude = multi::scoped(&prelude);
        }
        if helpers.pick_in && prelude.contains("Private Sub PickAt(") {
            prelude = multi::picking_in(&prelude);
        }
        out.push_str(&prelude);
    }
    if helpers.uneven_chamfer {
        match rescue {
            Some(rescue) => out.push_str(&edges::finished_probe(rescue.step_file)),
            None => out.push_str(edges::NO_PROBE_PRELUDE),
        }
    }
    if globals {
        let mut lines = equations.statements.clone();
        let split = parts(&mut lines);
        out.push_str("\nPrivate Sub Globals()\n");
        for chunk in 1..=split.len() {
            let _ = writeln!(out, "    GlobalsPart{chunk}");
        }
        out.push_str(&lines.concat());
        out.push_str("End Sub\n");
        for (chunk, lines) in split.iter().enumerate() {
            let _ = write!(out, "\nPrivate Sub GlobalsPart{}()\n", chunk + 1);
            out.push_str(lines);
            out.push_str("End Sub\n");
        }
    }
    match rescue {
        Some(rescue) => {
            // A history that cannot be read names its steps and reason elsewhere.
            let unread = rescue.unread.as_ref().map(|(steps, reason)| {
                let name = steps
                    .first()
                    .map_or("the design history", |step| step.name.as_str());
                (steps.as_slice(), (name.to_owned(), reason.clone()))
            });
            let plan = history::Plan {
                steps: unread.as_ref().map_or(listed, |&(steps, _)| steps),
                ends: &state.ends,
                globals,
                stopped: unread.as_ref().map(|(_, stopped)| stopped).or(stopped),
            };
            out.push_str(&history::main_sub(&plan, rescue));
        }
        None if components.is_some() => {
            if let Some(components) = components {
                out.push_str(&components.procedures(globals)?);
            }
        }
        None => {
            let mut run: Vec<String> = (1..=count)
                .map(|number| format!("    Feature{number}\n"))
                .collect();
            let split = parts(&mut run);
            out.push_str("\nSub main()\n    StartPart\n    On Error GoTo Stopped\n");
            if globals {
                out.push_str("    Globals\n");
            }
            for chunk in 1..=split.len() {
                let _ = writeln!(out, "    RunSteps{chunk}");
            }
            out.push_str(&run.concat());
            out.push_str(
                "    FinishPart\n    TellResult\n    Exit Sub\nStopped:\n    Fail Err.Description\nEnd Sub\n",
            );
            for (chunk, lines) in split.iter().enumerate() {
                let _ = write!(
                    out,
                    "\nPrivate Sub RunSteps{}()\n{lines}End Sub\n",
                    chunk + 1
                );
            }
            out.push_str(&history::closing(original, state.skipped));
        }
    }
    for (index, body) in procedures.iter().enumerate() {
        let number = index + 1;
        let _ = write!(
            out,
            "\nPrivate Sub Feature{number}()\n    Dim Title As String\n"
        );
        for line in &body.head {
            out.push_str(line);
        }
        for chunk in 1..=body.helpers.len() {
            let _ = writeln!(out, "    Feature{number}Part{chunk}");
        }
        for line in &body.tail {
            out.push_str(line);
        }
        out.push_str("End Sub\n");
        for (chunk, lines) in body.helpers.iter().enumerate() {
            let _ = write!(out, "\nPrivate Sub Feature{number}Part{}()\n", chunk + 1);
            // A long selection names its bodies through a variable of its own.
            if lines.contains("    Title = ") {
                out.push_str("    Dim Title As String\n");
            }
            out.push_str(lines);
            out.push_str("End Sub\n");
        }
    }
    out.push_str(&state.checks.concat());
    if let Some(at) = id_at {
        history::identify(&mut out, at);
    }
    Ok(out)
}

/// The module of a macro that builds several components and their assembly.
pub(crate) fn assembly(
    state: &State,
    axes: usize,
    equations: &Equations,
    components: &assembly::Main<'_>,
) -> Result<String, String> {
    assemble(
        state,
        &[],
        axes,
        equations,
        None,
        None,
        None,
        Some(components),
    )
}

/// Text written per VBA procedure; VBA refuses a procedure over 64 kB.
const BYTES_PER_SUB: usize = 40_000;

/// Moves `lines` into procedure bodies when they are too many or too long for one, else
/// leaves them.
pub(crate) fn parts(lines: &mut Vec<String>) -> Vec<String> {
    let bytes: usize = lines.iter().map(String::len).sum();
    if lines.len() <= ENTITIES_PER_SUB && bytes <= BYTES_PER_SUB {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut part = String::new();
    let mut count = 0;
    for line in std::mem::take(lines) {
        if count == ENTITIES_PER_SUB || (count > 0 && part.len() + line.len() > BYTES_PER_SUB) {
            out.push(std::mem::take(&mut part));
            count = 0;
        }
        part.push_str(&line);
        count += 1;
    }
    out.push(part);
    out
}
