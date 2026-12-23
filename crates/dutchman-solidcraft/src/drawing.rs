//! Writes the sheets and views of a drawing into a SolidCraft design, through SolidCraft's own
//! `drawing.*` engine commands run by its command line. SolidCraft recomputes every view from
//! the model, so only the sheet, direction, scale and place are carried.

#![cfg(not(target_family = "wasm"))]

use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

use dutchman_core::drawing::{
    DimensionPlan, Measure, NotePlan, Plan, Projected, SheetPlan, Side, ViewPlan,
};
use serde_json::{json, Value};

mod derived;

/// The oldest SolidCraft release Dutchman writes section and detail views for.
pub const FIRST_DERIVED_VIEW_MINOR: u64 = 60;

/// The first SolidCraft release with drawings (drawing format 5).
pub const FIRST_DRAWING_MINOR: u64 = 47;

/// The oldest SolidCraft release Dutchman writes drawing dimensions for.
pub const FIRST_DIMENSION_MINOR: u64 = 59;

/// How far SolidCraft's reading of a dimension may lie from the source's, in millimeters.
const VALUE_TOLERANCE_MM: f64 = 1e-4;

/// The drawing format name SolidCraft saves.
pub const DRAWING_FORMAT_PREFIX: &str = "solidcraft-drawing/";

/// What was written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Written {
    /// The drawing format SolidCraft saved, such as `solidcraft-drawing/7`.
    pub format: String,
    /// Sheets in the saved drawing.
    pub sheets: usize,
    /// Views in the saved drawing.
    pub views: usize,
    /// Views SolidCraft refused, as (view name, sheet name, why).
    pub refused: Vec<(String, String, String)>,
    /// Views of a projection group written as base views of their own because SolidCraft would
    /// not project them, as (view name, sheet name, why).
    pub fell_back: Vec<(String, String, String)>,
    /// Projected views left at their parent view's scale because SolidCraft refused their own,
    /// as (view name, sheet name, why).
    pub scale_dropped: Vec<(String, String, String)>,
    /// Section and detail views left out, as (view name, sheet name, why).
    pub derived_refused: Vec<(String, String, String)>,
    /// Section views left where SolidCraft puts them, as (view name, sheet name, why).
    pub sections_moved: Vec<(String, String, String)>,
    /// Section and detail views SolidCraft lettered otherwise than the source, as
    /// (view name, sheet name, SolidCraft's letter).
    pub relettered: Vec<(String, String, String)>,
    /// Notes in the saved drawing.
    pub notes: usize,
    /// Notes SolidCraft refused, as (note name, sheet name, why).
    pub notes_refused: Vec<(String, String, String)>,
    /// Dimensions in the saved drawing.
    pub dimensions: usize,
    /// Dimensions SolidCraft refused, as (dimension name, sheet name, why).
    pub dimensions_refused: Vec<(String, String, String)>,
    /// Dimensions left out because SolidCraft did not read the source's value, as
    /// (dimension name, sheet name, what it read).
    pub dimensions_mismatched: Vec<(String, String, String)>,
    /// Dimensions placed where SolidCraft puts them because it refused the source's place,
    /// as (dimension name, sheet name).
    pub dimensions_moved: Vec<(String, String)>,
}

const STANDARD: [(&str, f64, f64); 6] = [
    ("a0", 841.0, 1189.0),
    ("a1", 594.0, 841.0),
    ("a2", 420.0, 594.0),
    ("a3", 297.0, 420.0),
    ("a4", 210.0, 297.0),
    ("a5", 148.0, 210.0),
];

/// The `size` and `orientation` parameters for paper of `size_mm` (A4 landscape when unknown).
fn paper(size_mm: Option<[f64; 2]>) -> (Value, &'static str) {
    let Some([w, h]) =
        size_mm.filter(|[w, h]| *w > 0.0 && *h > 0.0 && *w <= 5000.0 && *h <= 5000.0)
    else {
        return (json!({"standard": "a4"}), "landscape");
    };
    let (short, long) = if w <= h { (w, h) } else { (h, w) };
    let orientation = if w >= h { "landscape" } else { "portrait" };
    for (name, s, l) in STANDARD {
        if (short - s).abs() <= 1.0 && (long - l).abs() <= 1.0 {
            return (json!({"standard": name}), orientation);
        }
    }
    (json!({"custom": {"sides_mm": [short, long]}}), orientation)
}

/// Sheet names SolidCraft takes and can address: 1 to 256 bytes, each its own.
fn sheet_names(sheets: &[SheetPlan]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (index, sheet) in sheets.iter().enumerate() {
        let mut base: String = sheet.name.chars().take(80).collect();
        if base.trim().is_empty() {
            base = format!("Sheet {}", index + 1);
        }
        let mut name = base.clone();
        let mut n = 2;
        while names.contains(&name) {
            name = format!("{base} {n}");
            n += 1;
        }
        names.push(name);
    }
    names
}

fn view_command(sheet: &str, view: &ViewPlan) -> Value {
    let mut params = json!({
        "sheet": sheet,
        "view": {"direction": view.direction, "up": view.up},
        "position_mm": view.position_mm,
    });
    if let (Some(scale), Some(map)) = (&view.scale, params.as_object_mut()) {
        map.insert("scale".to_owned(), json!(scale));
    }
    json!({"command": "drawing.view.base", "params": params})
}

/// How one view of the plan is written.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    /// A base view of its own.
    Base,
    /// Projected from another view of its sheet.
    Projected(Projected),
    /// Refused by SolidCraft and left out.
    Dropped,
}

/// One view of the plan and how it is written.
#[derive(Clone, Debug, PartialEq)]
struct Job {
    sheet: usize,
    view: usize,
    mode: Mode,
    /// A projected view with a scale of its own, set after it is projected.
    edit: bool,
}

/// How far two positions may differ and still be lined up with each other, in millimeters.
const ALIGNED_MM: f64 = 0.01;

fn plan_view(plan: &Plan, sheet: usize, view: usize) -> Option<&ViewPlan> {
    plan.sheets.get(sheet).and_then(|s| s.views.get(view))
}

/// Every view of the plan, projected where the plan says and its parent is a base view.
fn jobs(plan: &Plan) -> Vec<Job> {
    let mut jobs = Vec::new();
    for (s, sheet) in plan.sheets.iter().enumerate() {
        for (v, view) in sheet.views.iter().enumerate() {
            let parent = view.projected.and_then(|p| {
                sheet
                    .views
                    .get(p.parent)
                    .filter(|parent| p.parent != v && parent.projected.is_none())
                    .map(|parent| (p, parent))
            });
            let (mode, edit) = match parent {
                Some((p, parent)) if plan.projection.is_some() => (
                    Mode::Projected(p),
                    view.scale.is_some() && view.scale != parent.scale,
                ),
                _ => (Mode::Base, false),
            };
            jobs.push(Job {
                sheet: s,
                view: v,
                mode,
                edit,
            });
        }
    }
    jobs
}

fn job_index(jobs: &[Job], sheet: usize, view: usize) -> Option<usize> {
    jobs.iter().position(|j| j.sheet == sheet && j.view == view)
}

/// Where a projected view goes: lined up with its parent when the source has it so, which keeps
/// it free of a view label, and otherwise at its own place.
fn place(view: &ViewPlan, parent: &ViewPlan, side: Side) -> Value {
    let [x, y] = view.position_mm;
    let [px, py] = parent.position_mm;
    match side {
        Side::Left | Side::Right if (y - py).abs() < ALIGNED_MM => json!({"aligned": x}),
        Side::Above | Side::Below if (x - px).abs() < ALIGNED_MM => json!({"aligned": y}),
        _ => json!({"at": view.position_mm}),
    }
}

/// The script that creates the drawing, its sheets and its base views, and the job each view
/// step writes, by the step's index in the script.
fn base_script(
    plan: &Plan,
    names: &[String],
    name: &str,
    jobs: &[Job],
) -> (Vec<Value>, Vec<(usize, usize)>) {
    let mut script = Vec::new();
    for (index, sheet) in plan.sheets.iter().enumerate() {
        let (size, orientation) = paper(sheet.size_mm);
        let sheet_name = names.get(index).cloned().unwrap_or_default();
        if index == 0 {
            let mut params = json!({
                "name": name.chars().take(80).collect::<String>(),
                "first_sheet_name": sheet_name,
                "first_sheet_paper": {"size": size, "orientation": orientation},
            });
            if let (Some(angle), Some(map)) = (plan.projection, params.as_object_mut()) {
                map.insert("projection".to_owned(), json!(angle.as_str()));
            }
            script.push(json!({"command": "drawing.create", "params": params}));
        } else {
            script.push(json!({"command": "drawing.sheet.add", "params": {
                "name": sheet_name, "size": size, "orientation": orientation,
            }}));
        }
    }
    let mut steps = Vec::new();
    for (index, job) in jobs.iter().enumerate() {
        if job.mode != Mode::Base {
            continue;
        }
        if let (Some(sheet), Some(view)) =
            (names.get(job.sheet), plan_view(plan, job.sheet, job.view))
        {
            steps.push((script.len(), index));
            script.push(view_command(sheet, view));
        }
    }
    (script, steps)
}

/// The script that projects views from the base views in `ids`, and the job each step writes.
fn projected_script(
    plan: &Plan,
    drawing: &str,
    jobs: &[Job],
    ids: &[Option<String>],
) -> (Vec<Value>, Vec<(usize, usize)>) {
    let mut script = vec![json!({"command": "drawing.open", "params": {"drawing": drawing}})];
    let mut steps = Vec::new();
    for (index, job) in jobs.iter().enumerate() {
        let Mode::Projected(projected) = job.mode else {
            continue;
        };
        let parent_id = job_index(jobs, job.sheet, projected.parent)
            .and_then(|p| ids.get(p))
            .and_then(Option::as_ref);
        if let (Some(parent_id), Some(view), Some(parent)) = (
            parent_id,
            plan_view(plan, job.sheet, job.view),
            plan_view(plan, job.sheet, projected.parent),
        ) {
            steps.push((script.len(), index));
            script.push(json!({"command": "drawing.view.projected", "params": {
                "parent": parent_id,
                "side": projected.side.as_str(),
                "place": place(view, parent, projected.side),
            }}));
        }
    }
    (script, steps)
}

/// The script that sets the scales of projected views that have their own.
fn edit_script(
    plan: &Plan,
    drawing: &str,
    jobs: &[Job],
    ids: &[Option<String>],
) -> (Vec<Value>, Vec<(usize, usize)>) {
    let mut script = vec![json!({"command": "drawing.open", "params": {"drawing": drawing}})];
    let mut steps = Vec::new();
    for (index, job) in jobs.iter().enumerate() {
        if !job.edit || !matches!(job.mode, Mode::Projected(_)) {
            continue;
        }
        let scale = plan_view(plan, job.sheet, job.view).and_then(|v| v.scale.as_ref());
        if let (Some(Some(id)), Some(scale)) = (ids.get(index), scale) {
            steps.push((script.len(), index));
            script.push(json!({"command": "drawing.view.edit", "params": {
                "view": id, "set": {"scale": scale},
            }}));
        }
    }
    (script, steps)
}

fn note_command(sheet: &str, note: &NotePlan) -> Value {
    let mut params = json!({
        "anchor": {"sheet": sheet},
        "at": note.position_mm,
        "content": note.text,
        "align": "centre",
    });
    if let (Some(cap), Some(map)) = (note.cap_mm, params.as_object_mut()) {
        map.insert("cap_mm".to_owned(), json!(cap));
    }
    json!({"command": "drawing.note.add", "params": params})
}

/// A note's place in the plan: (sheet index, note index).
type NoteAt = (usize, usize);

/// The script that adds the plan's notes but those in `skip`, and the note each step writes,
/// as (step index, note).
fn note_script(
    plan: &Plan,
    names: &[String],
    drawing: &str,
    skip: &[NoteAt],
) -> (Vec<Value>, Vec<(usize, NoteAt)>) {
    let mut script = vec![json!({"command": "drawing.open", "params": {"drawing": drawing}})];
    let mut steps = Vec::new();
    for (s, sheet) in plan.sheets.iter().enumerate() {
        let Some(sheet_name) = names.get(s) else {
            continue;
        };
        for (n, note) in sheet.notes.iter().enumerate() {
            if skip.contains(&(s, n)) {
                continue;
            }
            steps.push((script.len(), (s, n)));
            script.push(note_command(sheet_name, note));
        }
    }
    (script, steps)
}

/// One dimension still to write.
#[derive(Clone, Debug, PartialEq)]
struct DimensionJob<'a> {
    sheet: usize,
    plan: &'a DimensionPlan,
    /// The written view it measures.
    view: String,
    /// Which of a circle's picks is tried.
    pick: usize,
    /// Whether its text goes where the source put it.
    placed: bool,
}

fn dimension_command(job: &DimensionJob) -> Value {
    let dimension = job.plan;
    let kind = match &dimension.measure {
        Measure::Linear { a, b, along } => {
            json!({"linear": {"a": a, "b": b, "direction": along.as_str()}})
        }
        Measure::Radial { picks, diameter } => {
            json!({"radial": {"edge": picks.get(job.pick), "diameter": diameter}})
        }
    };
    let mut params = json!({"view": job.view, "kind": kind});
    if let Some(map) = params.as_object_mut() {
        if let (true, Some(at)) = (job.placed, dimension.text_mm) {
            map.insert("text_to_mm".to_owned(), json!(at));
        }
        if let Some(height) = dimension.text_height_mm {
            map.insert("text_height".to_owned(), json!(height));
        }
        if let Some(decimals) = dimension.decimals {
            map.insert("decimals".to_owned(), json!(decimals));
        }
        if let Some(text) = &dimension.override_text {
            map.insert("override_text".to_owned(), json!(text));
        }
        if let Some((upper, lower)) = dimension.tolerance {
            // SolidCraft takes how far above and below the value, both as positive numbers
            // for limits on either side; `0.0 - lower` keeps a zero from reading "-0".
            map.insert(
                "tolerance".to_owned(),
                json!({"plus": upper, "minus": 0.0 - lower}),
            );
        }
        if dimension.exact {
            map.insert("role".to_owned(), json!("exact"));
        }
    }
    json!({"command": "drawing.dimension.add", "params": params})
}

/// The script that adds `jobs`, each job's step being its index after the drawing is opened.
fn dimension_script(drawing: &str, jobs: &[DimensionJob]) -> Vec<Value> {
    std::iter::once(json!({"command": "drawing.open", "params": {"drawing": drawing}}))
        .chain(jobs.iter().map(dimension_command))
        .collect()
}

/// What SolidCraft read for an added dimension, when it is not the source's value.
fn misread(reply: Option<&Value>, expected: f64) -> Option<String> {
    let status = reply.and_then(|r| r.get("status")).and_then(Value::as_str);
    let value = reply.and_then(|r| r.get("value")).and_then(Value::as_f64);
    match (status, value) {
        (Some("ok" | "overridden"), Some(value))
            if (value - expected).abs() <= VALUE_TOLERANCE_MM =>
        {
            None
        }
        (_, Some(value)) => Some(format!("{value} where the file states {expected}")),
        (status, None) => Some(format!(
            "no value ({})",
            status.unwrap_or("no status given")
        )),
    }
}

/// Changes a refused job to try next, or says there is nothing else to try: another pick
/// when `why` says this one is not inside one circle, or SolidCraft's own place when it
/// says the source's is out of reach. No other refusal is cured by trying again.
fn retry(job: &mut DimensionJob, why: &str) -> bool {
    let picks = match &job.plan.measure {
        Measure::Radial { picks, .. } => picks.len(),
        Measure::Linear { .. } => 1,
    };
    let missed =
        why.contains("give a point inside one edge") || why.contains("isn't a circle or an arc");
    if missed && job.pick + 1 < picks {
        job.pick += 1;
    } else if why.contains("its text's place") && job.placed && job.plan.text_mm.is_some() {
        job.placed = false;
    } else {
        return false;
    }
    true
}

/// The failed step's index in the script and SolidCraft's reason, or `None` when every step ran.
fn failure(result: &Value) -> Option<(Option<usize>, String)> {
    let error = result.get("error").filter(|e| !e.is_null())?;
    // Steps are numbered from 1, counting the model's own commands: here the script alone.
    let step = error
        .get("step")
        .and_then(Value::as_u64)
        .and_then(|step| usize::try_from(step).ok())
        .and_then(|step| step.checked_sub(1));
    let why = error
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("refused")
        .to_owned();
    Some((step, why))
}

/// The job the failed step wrote, if it was one of `steps`.
fn failed_job(steps: &[(usize, usize)], step: Option<usize>) -> Option<usize> {
    let step = step?;
    steps.iter().find(|(s, _)| *s == step).map(|(_, job)| *job)
}

/// Records, in `ids`, the view id SolidCraft gave each job's step.
fn record_ids(result: &Value, steps: &[(usize, usize)], ids: &mut [Option<String>]) {
    for (step, job) in steps {
        let id = result
            .get(*step)
            .and_then(|r| r.get("view"))
            .and_then(Value::as_str);
        if let (Some(slot), Some(id)) = (ids.get_mut(*job), id) {
            *slot = Some(id.to_owned());
        }
    }
}

/// Adds a drawing named `name` holding `plan`'s sheets and views to the design at `design`,
/// replacing it. Views of a projection group are projected from their parent view, with their
/// own scale set when it differs from the parent's; a view SolidCraft will not project is
/// written as a base view, and one it refuses altogether is left out. Both are named in the
/// result. Section and detail views are made from those views. Free text notes come next and
/// dimensions last; one SolidCraft refuses is left
/// out and named.
pub fn add(
    cli: &Path,
    design: &Path,
    name: &str,
    plan: &Plan,
    timeout: Duration,
) -> Result<Written, String> {
    if plan.sheets.is_empty() {
        return Err("the drawing has no sheet to write".to_owned());
    }
    let deadline = Instant::now() + timeout;
    let dir = tempfile::tempdir().map_err(|err| format!("no scratch folder: {err}"))?;
    let names = sheet_names(&plan.sheets);
    let mut jobs = jobs(plan);
    let mut refused = Vec::new();
    let mut fell_back = Vec::new();
    let mut scale_dropped = Vec::new();
    let describe = |job: &Job| {
        (
            plan_view(plan, job.sheet, job.view)
                .map(|view| view.name.clone())
                .unwrap_or_default(),
            names.get(job.sheet).cloned().unwrap_or_default(),
        )
    };
    let bases = dir.path().join("bases.sc");
    let projected = dir.path().join("projected.sc");
    let scaled = dir.path().join("scaled.sc");
    let dimensioned = dir.path().join("dimensions.sc");
    let noted = dir.path().join("notes.sc");
    'attempt: for _ in 0..=40 {
        // A view whose parent is no longer a base view of its own is written as one itself.
        for index in 0..jobs.len() {
            let Some(job) = jobs.get(index) else { continue };
            let Mode::Projected(p) = job.mode else {
                continue;
            };
            let parent_kept = job_index(&jobs, job.sheet, p.parent)
                .and_then(|parent| jobs.get(parent))
                .is_some_and(|parent| parent.mode == Mode::Base);
            if !parent_kept {
                let (view, sheet) = describe(job);
                fell_back.push((view, sheet, "its parent view was not written".to_owned()));
                if let Some(job) = jobs.get_mut(index) {
                    job.mode = Mode::Base;
                    job.edit = false;
                }
            }
        }
        let mut ids: Vec<Option<String>> = vec![None; jobs.len()];
        // The design may have no drawing name of its own; give the drawing the file's.
        let (script, steps) = base_script(plan, &names, name, &jobs);
        let result =
            crate::verify::run_and_save(cli, deadline, dir.path(), design, &bases, &script)?;
        if let Some((step, why)) = failure(&result) {
            let Some(job) = failed_job(&steps, step).and_then(|index| jobs.get_mut(index)) else {
                return Err(why);
            };
            job.mode = Mode::Dropped;
            let job = job.clone();
            let (view, sheet) = describe(&job);
            refused.push((view, sheet, why));
            continue;
        }
        record_ids(&result, &steps, &mut ids);
        let mut last = bases.as_path();
        let drawing = result
            .get(0)
            .and_then(|r| r.get("id"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if jobs.iter().any(|j| matches!(j.mode, Mode::Projected(_))) {
            let (script, steps) = projected_script(plan, &drawing, &jobs, &ids);
            let result =
                crate::verify::run_and_save(cli, deadline, dir.path(), last, &projected, &script)?;
            if let Some((step, why)) = failure(&result) {
                // A refused view is written as a base view; when no view step failed, this
                // SolidCraft cannot project at all, so every one of them is.
                let failed = failed_job(&steps, step);
                for index in 0..jobs.len() {
                    let Some(job) = jobs.get(index) else { continue };
                    let hit = failed.map_or(matches!(job.mode, Mode::Projected(_)), |f| f == index);
                    if hit {
                        let (view, sheet) = describe(job);
                        fell_back.push((view, sheet, why.clone()));
                        if let Some(job) = jobs.get_mut(index) {
                            job.mode = Mode::Base;
                            job.edit = false;
                        }
                    }
                }
                continue 'attempt;
            }
            record_ids(&result, &steps, &mut ids);
            last = projected.as_path();
            // Projected views with a scale of their own; a refused scale is left at the parent's.
            while jobs.iter().any(|j| j.edit) {
                let (script, steps) = edit_script(plan, &drawing, &jobs, &ids);
                if steps.is_empty() {
                    break;
                }
                let result =
                    crate::verify::run_and_save(cli, deadline, dir.path(), last, &scaled, &script)?;
                let Some((step, why)) = failure(&result) else {
                    last = scaled.as_path();
                    break;
                };
                let failed = failed_job(&steps, step);
                for (index, job) in jobs.iter_mut().enumerate() {
                    if job.edit && failed.is_none_or(|f| f == index) {
                        job.edit = false;
                        let view = plan_view(plan, job.sheet, job.view)
                            .map(|view| view.name.clone())
                            .unwrap_or_default();
                        let sheet = names.get(job.sheet).cloned().unwrap_or_default();
                        scale_dropped.push((view, sheet, why.clone()));
                    }
                }
            }
        }
        let wanted: Vec<_> = plan
            .sheets
            .iter()
            .enumerate()
            .flat_map(|(s, sheet)| sheet.derived.iter().map(move |view| (s, view)))
            .map(|(s, view)| {
                let parent = job_index(&jobs, s, view.parent)
                    .and_then(|index| ids.get(index))
                    .cloned()
                    .flatten();
                (view, names.get(s).cloned().unwrap_or_default(), parent)
            })
            .collect();
        let runner = derived::Runner {
            cli,
            deadline,
            dir: dir.path(),
            drawing: &drawing,
        };
        let cuts = derived::add(&runner, last, wanted);
        if let Some(made) = &cuts.design {
            last = made.as_path();
        }
        scale_dropped.extend(cuts.scale_dropped.iter().cloned());
        // A note SolidCraft refuses is left out and the rest are written.
        let describe_note = |(s, n): (usize, usize)| {
            (
                plan.sheets
                    .get(s)
                    .and_then(|sheet| sheet.notes.get(n))
                    .map(|note| note.name.clone())
                    .unwrap_or_default(),
                names.get(s).cloned().unwrap_or_default(),
            )
        };
        let mut skip: Vec<(usize, usize)> = Vec::new();
        let mut notes_refused = Vec::new();
        for _ in 0..=40 {
            let (script, steps) = note_script(plan, &names, &drawing, &skip);
            if steps.is_empty() {
                break;
            }
            let outcome =
                crate::verify::run_and_save(cli, deadline, dir.path(), last, &noted, &script)
                    .map(|result| failure(&result));
            let (step, why) = match outcome {
                Ok(None) => {
                    last = noted.as_path();
                    break;
                }
                Ok(Some((step, why))) => (step, why),
                Err(why) => (None, why),
            };
            let failed = step.and_then(|step| steps.iter().find(|(s, _)| *s == step));
            // When no note step failed, none of them can be written.
            for (_, note) in steps.iter().filter(|s| failed.is_none_or(|f| f == *s)) {
                skip.push(*note);
                let (note, sheet) = describe_note(*note);
                notes_refused.push((note, sheet, why.clone()));
            }
        }
        let total: usize = plan.sheets.iter().map(|s| s.notes.len()).sum();
        if last != noted.as_path() && skip.len() < total {
            for (s, sheet) in plan.sheets.iter().enumerate() {
                for n in 0..sheet.notes.len() {
                    if !skip.contains(&(s, n)) {
                        let (note, sheet) = describe_note((s, n));
                        notes_refused.push((
                            note,
                            sheet,
                            "SolidCraft refused too many notes of the drawing".to_owned(),
                        ));
                    }
                }
            }
        }
        // Dimensions are added to the written views last, so that running out of time on them
        // loses nothing else, and each is kept only when SolidCraft reads the source's value.
        let mut dimensions = Vec::new();
        let mut dimensions_refused = Vec::new();
        let mut dimensions_mismatched = Vec::new();
        for (s, sheet) in plan.sheets.iter().enumerate() {
            for dimension in &sheet.dimensions {
                let view = job_index(&jobs, s, dimension.view)
                    .and_then(|index| ids.get(index))
                    .and_then(Option::as_ref);
                match view {
                    Some(view) => dimensions.push(DimensionJob {
                        sheet: s,
                        plan: dimension,
                        view: view.clone(),
                        pick: 0,
                        placed: true,
                    }),
                    None => dimensions_refused.push((
                        dimension.name.clone(),
                        names.get(s).cloned().unwrap_or_default(),
                        "its view was not written".to_owned(),
                    )),
                }
            }
        }
        let describe_dimension = |job: &DimensionJob, why: String| {
            (
                job.plan.name.clone(),
                names.get(job.sheet).cloned().unwrap_or_default(),
                why,
            )
        };
        // Each pass keeps them all, or changes or drops one that failed, so this ends.
        while !dimensions.is_empty() {
            let script = dimension_script(&drawing, &dimensions);
            let result = match crate::verify::run_and_save(
                cli,
                deadline,
                dir.path(),
                last,
                &dimensioned,
                &script,
            ) {
                Ok(result) => result,
                Err(why) => {
                    dimensions_refused.extend(
                        dimensions
                            .drain(..)
                            .map(|job| describe_dimension(&job, why.clone())),
                    );
                    break;
                }
            };
            if let Some((step, why)) = failure(&result) {
                // Step 0 opens the drawing; when it fails none can be written.
                let failed = step
                    .and_then(|step| step.checked_sub(1))
                    .filter(|index| *index < dimensions.len());
                match failed {
                    Some(index) => {
                        if !dimensions
                            .get_mut(index)
                            .is_some_and(|job| retry(job, &why))
                        {
                            let job = dimensions.remove(index);
                            dimensions_refused.push(describe_dimension(&job, why));
                        }
                    }
                    None => dimensions_refused.extend(
                        dimensions
                            .drain(..)
                            .map(|job| describe_dimension(&job, why.clone())),
                    ),
                }
                continue;
            }
            let count = dimensions.len();
            let mut step = 0;
            dimensions.retain(|job| {
                step += 1;
                match misread(result.get(step), job.plan.value) {
                    Some(read) => {
                        dimensions_mismatched.push(describe_dimension(job, read));
                        false
                    }
                    None => true,
                }
            });
            if dimensions.len() == count {
                last = dimensioned.as_path();
                break;
            }
        }
        let dimensions_moved: Vec<_> = dimensions
            .iter()
            .filter(|job| !job.placed && job.plan.text_mm.is_some())
            .map(|job| {
                let (name, sheet, _) = describe_dimension(job, String::new());
                (name, sheet)
            })
            .collect();
        let (format, sheets, views) = inspect(last)?;
        let notes = drawing_value(last)?
            .get("notes")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        // `design` is the file this run just wrote; replace it atomically so a crash part-way
        // never leaves a half-written design.
        std::fs::read(last)
            .and_then(|bytes| dutchman_core::safe_output::write_own(design, &bytes))
            .map_err(|err| format!("cannot replace the design: {err}"))?;
        return Ok(Written {
            format,
            sheets,
            views,
            refused,
            fell_back,
            scale_dropped,
            derived_refused: cuts.refused,
            sections_moved: cuts.moved,
            relettered: cuts.relettered,
            notes,
            notes_refused,
            dimensions: dimensions.len(),
            dimensions_refused,
            dimensions_mismatched,
            dimensions_moved,
        });
    }
    Err("SolidCraft refused too many views of the drawing".to_owned())
}

/// The drawing format, sheet count and view count of the first drawing in the design `.sc`.
pub fn inspect(design: &Path) -> Result<(String, usize, usize), String> {
    let value = drawing_value(design)?;
    let count = |key: &str| value.get(key).and_then(Value::as_array).map_or(0, Vec::len);
    let format = value
        .get("format")
        .and_then(Value::as_str)
        .unwrap_or(DRAWING_FORMAT_PREFIX)
        .to_owned();
    Ok((format, count("sheets"), count("views")))
}

/// The first drawing in the design `.sc`, as saved.
fn drawing_value(design: &Path) -> Result<Value, String> {
    let file =
        std::fs::File::open(design).map_err(|err| format!("cannot read the design: {err}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|err| format!("not a SolidCraft design: {err}"))?;
    let names: Vec<String> = (0..archive.len())
        .filter_map(|index| {
            let member = archive.by_index(index).ok()?;
            member.name().ok().map(|name| name.into_owned())
        })
        .collect();
    let entry = names
        .iter()
        .find(|n| n.starts_with("drawings/") && n.ends_with(".json"))
        .ok_or_else(|| "the saved design holds no drawing".to_owned())?;
    let mut text = String::new();
    archive
        .by_name(entry)
        .map_err(|err| format!("cannot read the drawing: {err}"))?
        .take(256 << 20)
        .read_to_string(&mut text)
        .map_err(|err| format!("cannot read the drawing: {err}"))?;
    serde_json::from_str(&text).map_err(|err| format!("the drawing is not readable: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dutchman_core::drawing::Angle;

    #[test]
    fn paper_matches_standard_sizes_either_way_round() {
        assert_eq!(
            paper(Some([297.0, 210.0])),
            (json!({"standard": "a4"}), "landscape")
        );
        assert_eq!(
            paper(Some([420.0, 594.0])),
            (json!({"standard": "a2"}), "portrait")
        );
        assert_eq!(paper(None).1, "landscape");
        let (size, _) = paper(Some([300.0, 123.0]));
        assert_eq!(size["custom"]["sides_mm"], json!([123.0, 300.0]));
    }

    #[test]
    fn sheet_names_are_unique_and_never_blank() {
        let sheet = |name: &str| SheetPlan {
            name: name.to_owned(),
            size_mm: None,
            views: vec![],
            notes: vec![],
            dimensions: vec![],
            derived: vec![],
        };
        let names = sheet_names(&[sheet("Page"), sheet("Page"), sheet("  ")]);
        assert_eq!(names, ["Page", "Page 2", "Sheet 3"]);
    }

    fn plan_view(name: &str, at: [f64; 2], scale: Option<&str>) -> ViewPlan {
        ViewPlan {
            name: name.to_owned(),
            position_mm: at,
            scale: scale.map(str::to_owned),
            direction: [0.0, 1.0, 0.0],
            up: [0.0, 0.0, 1.0],
            projected: None,
        }
    }

    fn projected(mut view: ViewPlan, parent: usize, side: Side) -> ViewPlan {
        view.projected = Some(Projected { parent, side });
        view
    }

    /// A front view at (150, 100) at 1:2, with a right view lined up with it and inheriting its
    /// scale, a top view off to the side at 1:1, and a rotated left view, which the planner
    /// projects too and whose rotation it notes.
    fn group_plan() -> Plan {
        Plan {
            sheets: vec![SheetPlan {
                name: "Page".to_owned(),
                size_mm: Some([420.0, 297.0]),
                views: vec![
                    plan_view("Front", [150.0, 100.0], Some("1:2")),
                    projected(
                        plan_view("Right", [230.0, 100.0], Some("1:2")),
                        0,
                        Side::Right,
                    ),
                    projected(
                        plan_view("Top", [160.0, 190.0], Some("1:1")),
                        0,
                        Side::Above,
                    ),
                    projected(plan_view("Left", [70.0, 100.0], None), 0, Side::Left),
                ],
                notes: vec![],
                dimensions: vec![],
                derived: vec![],
            }],
            projection: Some(Angle::Third),
            ..Plan::default()
        }
    }

    #[test]
    fn group_members_are_projected_and_only_a_scale_of_their_own_is_set() {
        let plan = group_plan();
        let jobs = jobs(&plan);
        let modes: Vec<_> = jobs.iter().map(|j| (j.mode, j.edit)).collect();
        assert_eq!(
            modes,
            [
                (Mode::Base, false),
                (
                    Mode::Projected(Projected {
                        parent: 0,
                        side: Side::Right
                    }),
                    false
                ),
                (
                    Mode::Projected(Projected {
                        parent: 0,
                        side: Side::Above
                    }),
                    true
                ),
                (
                    Mode::Projected(Projected {
                        parent: 0,
                        side: Side::Left
                    }),
                    false
                ),
            ]
        );

        let names = sheet_names(&plan.sheets);
        let (script, steps) = base_script(&plan, &names, "Part", &jobs);
        assert_eq!(script[0]["params"]["projection"], "third");
        assert_eq!(script.len(), 2);
        assert_eq!(script[1]["command"], "drawing.view.base");
        assert_eq!(script[1]["params"]["scale"], "1:2");
        assert_eq!(steps, [(1, 0)]);

        let mut ids = vec![None; jobs.len()];
        record_ids(&json!([{"id": "d"}, {"view": "front"}]), &steps, &mut ids);
        let (script, steps) = projected_script(&plan, "d", &jobs, &ids);
        assert_eq!(
            script[0],
            json!({"command": "drawing.open", "params": {"drawing": "d"}})
        );
        assert_eq!(steps, [(1, 1), (2, 2), (3, 3)]);
        assert_eq!(
            script[1]["params"],
            json!({"parent": "front", "side": "right", "place": {"aligned": 230.0}})
        );
        // Not lined up with the front view, so it keeps its own place.
        assert_eq!(
            script[2]["params"],
            json!({"parent": "front", "side": "above", "place": {"at": [160.0, 190.0]}})
        );
        assert_eq!(script[3]["params"]["side"], "left");

        record_ids(
            &json!([{}, {"view": "right"}, {"view": "top"}, {"view": "left"}]),
            &steps,
            &mut ids,
        );
        let (script, steps) = edit_script(&plan, "d", &jobs, &ids);
        assert_eq!(steps, [(1, 2)]);
        assert_eq!(
            script[1],
            json!({"command": "drawing.view.edit", "params": {"view": "top", "set": {"scale": "1:1"}}})
        );
    }

    #[test]
    fn a_projected_scale_differs_from_an_unscaled_parent() {
        let mut plan = group_plan();
        if let Some(front) = plan.sheets[0].views.get_mut(0) {
            front.scale = None;
        }
        let edits: Vec<bool> = jobs(&plan).iter().map(|j| j.edit).collect();
        assert_eq!(edits, [false, true, true, false]);
    }

    #[test]
    fn without_a_projection_angle_every_view_is_a_base_view() {
        let mut plan = group_plan();
        plan.projection = None;
        let jobs = jobs(&plan);
        assert!(jobs.iter().all(|j| j.mode == Mode::Base && !j.edit));
        let names = sheet_names(&plan.sheets);
        let (script, steps) = base_script(&plan, &names, "Part", &jobs);
        assert!(script[0]["params"].get("projection").is_none());
        assert_eq!(steps.len(), 4);
    }

    #[test]
    fn vertical_neighbors_line_up_on_their_x() {
        let parent = plan_view("Front", [100.0, 100.0], None);
        let below = plan_view("Bottom", [100.0, 20.0], None);
        assert_eq!(
            place(&below, &parent, Side::Below),
            json!({"aligned": 20.0})
        );
        assert_eq!(
            place(&below, &parent, Side::Right),
            json!({"at": [100.0, 20.0]})
        );
    }

    #[test]
    fn notes_are_added_centered_on_their_sheet() {
        let mut plan = group_plan();
        let note = |name: &str, cap_mm| NotePlan {
            name: name.to_owned(),
            position_mm: [120.0, 100.0],
            text: "Line one\nLine two".to_owned(),
            cap_mm,
        };
        plan.sheets[0].notes = vec![note("Note", Some(3.5)), note("Plain", None)];
        let names = sheet_names(&plan.sheets);
        let (script, steps) = note_script(&plan, &names, "d", &[]);
        assert_eq!(steps, [(1, (0, 0)), (2, (0, 1))]);
        assert_eq!(
            script[1],
            json!({"command": "drawing.note.add", "params": {
                "anchor": {"sheet": "Page"}, "at": [120.0, 100.0],
                "content": "Line one\nLine two", "align": "centre", "cap_mm": 3.5,
            }})
        );
        assert!(script[2]["params"].get("cap_mm").is_none());
        let (_, steps) = note_script(&plan, &names, "d", &[(0, 0)]);
        assert_eq!(steps, [(1, (0, 1))]);
    }

    #[test]
    fn dimensions_carry_their_text_and_retry_only_what_another_try_can_cure() {
        let plan = DimensionPlan {
            name: "Hole".to_owned(),
            view: 0,
            measure: Measure::Radial {
                picks: vec![[4.0, 0.0, 0.0], [0.0, 4.0, 0.0]],
                diameter: true,
            },
            value: 8.0,
            text_mm: Some([90.0, 40.0]),
            text_height_mm: None,
            decimals: Some(0),
            override_text: Some("2x {value}".to_owned()),
            tolerance: Some((0.1, -0.2)),
            exact: false,
        };
        let mut job = DimensionJob {
            sheet: 0,
            plan: &plan,
            view: "v".to_owned(),
            pick: 0,
            placed: true,
        };
        assert_eq!(
            dimension_command(&job)["params"],
            json!({
                "view": "v",
                "kind": {"radial": {"edge": [4.0, 0.0, 0.0], "diameter": true}},
                "text_to_mm": [90.0, 40.0], "decimals": 0, "override_text": "2x {value}",
                "tolerance": {"plus": 0.1, "minus": 0.2},
            })
        );
        let missed = "[4, 0, 0] is on 3 edges: give a point inside one edge, or its body and index";
        assert!(!retry(&mut job, "no corner at [4, 0, 0]"));
        assert!(retry(&mut job, missed));
        assert_eq!((job.pick, job.placed), (1, true));
        assert!(!retry(&mut job, missed));
        let far = "its offset and its text's place are at most 5000 mm on paper";
        assert!(retry(&mut job, far));
        assert_eq!((job.pick, job.placed), (1, false));
        assert!(dimension_command(&job)["params"]
            .get("text_to_mm")
            .is_none());
        assert!(!retry(&mut job, far));
    }

    #[test]
    fn a_dimension_is_kept_only_when_it_reads_the_source_value() {
        let reply = |status: &str, value: f64| json!({"status": status, "value": value});
        assert_eq!(misread(Some(&reply("ok", 30.0)), 30.0), None);
        assert_eq!(misread(Some(&reply("overridden", 30.00001)), 30.0), None);
        assert!(misread(Some(&reply("ok", 29.0)), 30.0).is_some());
        assert!(misread(Some(&json!({"status": "lost"})), 30.0).is_some());
        assert!(misread(None, 30.0).is_some());
    }

    #[test]
    fn failures_name_the_step_that_failed() {
        let steps = [(1, 0), (2, 3)];
        let result = json!({"results": [], "error": {"step": 3, "error": "no room"}});
        let (step, why) = failure(&result).unwrap();
        assert_eq!((step, why.as_str()), (Some(2), "no room"));
        assert_eq!(failed_job(&steps, step), Some(3));
        let opened = json!({"results": [], "error": {"step": 1, "error": "unknown"}});
        assert_eq!(failed_job(&steps, failure(&opened).unwrap().0), None);
        assert!(failure(&json!([{"id": "d"}])).is_none());
    }
}
