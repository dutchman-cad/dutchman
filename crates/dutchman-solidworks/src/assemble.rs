//! Builds a macro from mapped history rows: the steps in turn, then the module around them.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use serde_json::Value;

use crate::extrusion::SHAPED_PRELUDE;
use crate::features::{self, Built};
use crate::generate::{
    origin_plane, string_variable, text, AxisPlan, AxisSpec, Procedure, Side, CUT_ENDS_PRELUDE,
    CUT_PRELUDE, ENTITIES_PER_SUB, EXTRUDE_ENDS_PRELUDE, MAX_ROWS, PLANES_PRELUDE, PRELUDE,
    REVOLVE_PRELUDE,
};
use crate::history::{self, Rescue};
use crate::lower::Lowering;
use crate::planes;
use crate::relations::{self, Equations};
use crate::revolution::TURN_PRELUDE;

/// The optional helper procedures a macro's features call.
#[derive(Default)]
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
    features: bool,
    fillet: bool,
    chamfer: bool,
    shell: bool,
    draft: bool,
    combine: bool,
    name_body: bool,
    axis: bool,
    linear: bool,
    circular: bool,
    mirror: bool,
    plane_pick: bool,
    origin_pick: bool,
    pub(crate) on_face: bool,
    pub(crate) entry: bool,
    pub(crate) side: bool,
}

/// A macro, and what it leaves out.
pub(crate) struct Written {
    pub(crate) text: String,
    pub(crate) notes: Vec<(String, String)>,
    /// How many features the macro rebuilds.
    pub(crate) rebuilt: usize,
    /// The first step a macro with a fallback cannot rebuild, and why.
    pub(crate) stopped: Option<(String, String)>,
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
    pub(crate) solid: bool,
    pub(crate) helpers: Helpers,
    /// Per `Axes` index placed in its sketch: which sides of it the profile lies on.
    pub(crate) placed: HashMap<usize, Side>,
    /// The `Made` slots of sketches on made planes.
    pub(crate) flips: BTreeSet<usize>,
    by_step: HashMap<String, Vec<usize>>,
    bodies: Vec<String>,
    /// Whether a later step combines bodies, so that a second body may start.
    pub(crate) combines: bool,
}

pub(crate) struct Settings<'a> {
    pub(crate) parameters: &'a BTreeMap<String, String>,
    pub(crate) equations: &'a Equations,
}

impl State {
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
        let slot = self.procedures.len();
        let kind = text(row, "type").unwrap_or("unknown");
        let built = Built {
            parameters: settings.parameters,
            by_step: &self.by_step,
            bodies: &self.bodies,
        };
        let body = match kind {
            "sketch" => self.sketch(row, name, slot, axes, settings)?,
            "extrude" => self.extrude(row, name, slot, settings)?,
            "revolve" => self.revolve(row, name, slot, axis, settings)?,
            "fillet" => {
                let body = features::fillet(row, name, slot, &built)?;
                (self.helpers.fillet, self.helpers.pick) = (true, true);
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
            "combine" => {
                let body = features::combine(row, name, slot, &built)?;
                self.helpers.combine = true;
                body
            }
            "pattern" => {
                let body = features::pattern(row, name, slot, &built)?;
                self.helpers.axis = true;
                match row.get("pattern").and_then(|pattern| text(pattern, "type")) {
                    Some("circular") => self.helpers.circular = true,
                    _ => self.helpers.linear = true,
                }
                body
            }
            "mirror" => {
                let body = features::mirror(row, name, slot, &built)?;
                self.helpers.mirror = true;
                if origin_plane(row.get("plane")).is_ok() {
                    (self.helpers.planes, self.helpers.origin_pick) = (true, true);
                } else {
                    (self.helpers.made_planes, self.helpers.plane_pick) = (true, true);
                }
                body
            }
            other => {
                return Err(format!(
                    "{other} features are not supported yet in SolidWorks output"
                ))
            }
        };
        self.helpers.features |= !matches!(kind, "sketch" | "extrude" | "revolve");
        if kind == "sketch" {
            let id = row.get("id").cloned().unwrap_or(Value::Null);
            self.made.insert(id.to_string(), slot);
        }
        self.procedures.push(body);
        Ok(())
    }

    /// Names the body a new-body step made, when a later step may combine it.
    pub(crate) fn name_body(&mut self, row: &Value, slot: usize, tail: &mut Vec<String>) {
        if !self.combines || text(row, "operation") != Some("new_body") {
            return;
        }
        let body = row
            .get("body_names")
            .and_then(Value::as_array)
            .and_then(|names| names.first())
            .and_then(Value::as_str)
            .map_or_else(|| format!("Body{}", self.bodies.len() + 1), str::to_owned);
        tail.push(string_variable("Title", &body));
        tail.push(format!("    NameBody Made({slot}), Title\n"));
        self.bodies.push(body);
        self.helpers.name_body = true;
    }
}

/// Builds the macro. With a `rescue`, the history ends at the first step that cannot be written,
/// and the macro measures its result.
pub(crate) fn build(
    rows: &[Value],
    parameters: &BTreeMap<String, String>,
    equations: &Equations,
    rescue: Option<&Rescue<'_>>,
) -> Result<Written, String> {
    if rows.len() > MAX_ROWS {
        return Err(format!(
            "{} history rows are more than the {MAX_ROWS} SolidWorks output supports yet",
            rows.len()
        ));
    }
    let mut lowering = Lowering::new(parameters, rows);
    let mut lowered = Vec::new();
    // Each history row's place among the lowered rows.
    let mut groups = Vec::new();
    let mut failed = None;
    for row in rows {
        let name = text(row, "name").unwrap_or("unnamed");
        match lowering.rows(row) {
            Ok(made) => {
                let start = lowered.len();
                lowered.extend(made);
                groups.push((row, start..lowered.len()));
            }
            Err(reason) => {
                failed = Some((name.to_owned(), reason));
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
        .filter(|row| !suppressed(row))
        .map(|row| history::Step {
            id: row.get("id").and_then(Value::as_u64),
            name: text(row, "name").unwrap_or("unnamed").to_owned(),
        })
        .collect();
    let plan = AxisPlan::new(&lowered);
    let mut state = State {
        combines: lowered
            .iter()
            .any(|row| text(row, "type") == Some("combine")),
        ..State::default()
    };
    let mut stopped = None;
    for (row, group) in groups {
        let name = text(row, "name").unwrap_or("unnamed");
        let (first, skipped) = (state.procedures.len(), state.skipped);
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
            if let Err(reason) = state.step(made, plan.by_row.get(&index).copied(), axes, &settings)
            {
                stopped = Some((name.to_owned(), reason));
                break;
            }
            if state.procedures.len() > before && text(made, "type") != Some("sketch") {
                slots.push(before);
            }
        }
        if stopped.is_some() {
            // A step is rebuilt whole or not at all.
            state.procedures.truncate(first);
            state.skipped = skipped;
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
        state.by_step.insert(name.to_owned(), slots);
    }
    let stopped = stopped.or(failed);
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
        &listed,
        plan.count,
        equations,
        stopped.as_ref(),
        rescue,
    )?;
    Ok(Written {
        rebuilt: state.procedures.len(),
        text,
        notes: state.notes,
        stopped,
    })
}

fn suppressed(row: &Value) -> bool {
    row.get("suppressed").and_then(Value::as_bool) == Some(true)
}

fn assemble(
    state: &State,
    listed: &[history::Step],
    axes: usize,
    equations: &Equations,
    stopped: Option<&(String, String)>,
    rescue: Option<&Rescue<'_>>,
) -> Result<String, String> {
    let helpers = &state.helpers;
    let procedures = &state.procedures;
    let count = procedures.len();
    let globals = !equations.statements.is_empty();
    let dropping = helpers.relations || helpers.links || globals;
    let mut out = String::new();
    out.push_str("' Dutchman SolidWorks rebuild macro. Run it from Tools > Macro > Run.\n");
    let _ = writeln!(
        out,
        "' It opens a new part and rebuilds {count} features from the converted design's history."
    );
    if let Some(rescue) = rescue {
        // The file name is made of safe characters only.
        let _ = writeln!(out, "' Finished shape: {}", rescue.step_file);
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
    if dropping || rescue.is_some() {
        out.push_str("Dim Dropped As Long\n");
    }
    if helpers.features {
        out.push_str("Dim LastName As String\n");
    }
    if helpers.combine {
        out.push_str("Dim Tools() As Object\n");
    }
    if helpers.axis {
        out.push_str("Dim AxisBackwards(0 To 2) As Boolean\n");
    }
    // Where the script's id goes, once the rest of the script is known.
    let mut id_at = None;
    if let Some(rescue) = rescue {
        out.push_str(&history::declarations(rescue, state.skipped)?);
        id_at = Some(out.len());
        out.push_str(&PRELUDE.replacen(history::FAIL_STOPS, history::FAIL_RAISES, 1));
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
        (helpers.relations, relations::PRELUDE),
        (dropping, relations::EQUATIONS_PRELUDE),
        (dropping, DROPPED_PRELUDE),
        (helpers.features, features::PRELUDE),
        (helpers.pick, features::PICK_PRELUDE),
        (helpers.on_face, features::ON_FACE_PRELUDE),
        (helpers.entry, features::ENTRY_PRELUDE),
        (helpers.side, features::SIDE_PRELUDE),
        (helpers.fillet, features::FILLET_PRELUDE),
        (helpers.chamfer, features::CHAMFER_PRELUDE),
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
        (rescue.is_some(), history::PRELUDE),
    ] {
        if used {
            out.push_str(prelude);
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
        None => {
            let mut run: Vec<String> = (1..=count)
                .map(|number| format!("    Feature{number}\n"))
                .collect();
            let split = parts(&mut run);
            out.push_str("\nSub main()\n    StartPart\n");
            if globals {
                out.push_str("    Globals\n");
            }
            for chunk in 1..=split.len() {
                let _ = writeln!(out, "    RunSteps{chunk}");
            }
            out.push_str(&run.concat());
            out.push_str("    FinishPart\n");
            if dropping {
                out.push_str("    ReportDropped\n");
            }
            out.push_str("End Sub\n");
            for (chunk, lines) in split.iter().enumerate() {
                let _ = write!(
                    out,
                    "\nPrivate Sub RunSteps{}()\n{lines}End Sub\n",
                    chunk + 1
                );
            }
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

/// Moves `lines` into procedure bodies when they are too many for one, else leaves them.
pub(crate) fn parts(lines: &mut Vec<String>) -> Vec<String> {
    if lines.len() <= ENTITIES_PER_SUB {
        return Vec::new();
    }
    std::mem::take(lines)
        .chunks(ENTITIES_PER_SUB)
        .map(<[String]>::concat)
        .collect()
}

/// Relations, dimensions, and equations SolidWorks refused.
const DROPPED_PRELUDE: &str = r#"
Private Sub ReportDropped()
    If Dropped > 0 Then MsgBox Dropped & " sketch relations, dimensions, or equations could not be added.", vbInformation
End Sub
"#;
