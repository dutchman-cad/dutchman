//! Section and detail views, made with `drawing.view.section` and `drawing.view.detail` from
//! the views already written.

use std::path::{Path, PathBuf};
use std::time::Instant;

use dutchman_core::drawing::{CutLine, DerivedKind, DerivedPlan};
use serde_json::{json, Value};

use super::failure;

/// What became of the section and detail views.
#[derive(Debug, Default)]
pub(super) struct Outcome {
    /// The design holding the views, when any step changed it.
    pub(super) design: Option<PathBuf>,
    /// Views left out, as (view name, sheet name, why).
    pub(super) refused: Vec<(String, String, String)>,
    /// Sections left at their parent's scale, as (view name, sheet name, why).
    pub(super) scale_dropped: Vec<(String, String, String)>,
    /// Sections left where SolidCraft puts them, as (view name, sheet name, why).
    pub(super) moved: Vec<(String, String, String)>,
    /// Views SolidCraft lettered otherwise than the source, as
    /// (view name, sheet name, SolidCraft's letter).
    pub(super) relettered: Vec<(String, String, String)>,
}

/// One view still to make.
struct Job<'a> {
    plan: &'a DerivedPlan,
    sheet: String,
    /// The id of the view it is made from.
    parent: String,
    /// The parent's extents on its plane, as `[min, max]` in model millimeters.
    extents: [[f64; 2]; 2],
    /// The id and scale factor SolidCraft gave the new view.
    made: Option<(String, f64)>,
}

impl Job<'_> {
    fn describe(&self, why: impl Into<String>) -> (String, String, String) {
        (self.plan.name.clone(), self.sheet.clone(), why.into())
    }
}

/// What runs a script on a design and saves the result.
pub(super) struct Runner<'a> {
    pub(super) cli: &'a Path,
    pub(super) deadline: Instant,
    pub(super) dir: &'a Path,
    /// The id of the drawing to open.
    pub(super) drawing: &'a str,
}

impl Runner<'_> {
    /// Opens the drawing in `input`, runs `steps` and saves the result as `output`. A failed
    /// step comes back as its index in `steps`, or `None` when no one step failed.
    fn run(
        &self,
        input: &Path,
        output: &Path,
        steps: Vec<Value>,
    ) -> Result<Vec<Value>, (Option<usize>, String)> {
        let count = steps.len();
        let script: Vec<Value> = std::iter::once(
            json!({"command": "drawing.open", "params": {"drawing": self.drawing}}),
        )
        .chain(steps)
        .collect();
        let result =
            crate::verify::run_and_save(self.cli, self.deadline, self.dir, input, output, &script)
                .map_err(|why| (None, why))?;
        if let Some((step, why)) = failure(&result) {
            return Err((
                step.and_then(|s| s.checked_sub(1)).filter(|s| *s < count),
                why,
            ));
        }
        Ok((1..=count)
            .map(|step| result.get(step).cloned().unwrap_or(Value::Null))
            .collect())
    }
}

/// The extents a view's inspection reports, when it draws something.
fn extents(reply: &Value) -> Option<[[f64; 2]; 2]> {
    let extents = reply.get("extents")?;
    if extents.get("status").and_then(Value::as_str) == Some("placeholder") {
        return None;
    }
    let point = |key: &str| -> Option<[f64; 2]> {
        let value = extents.get(key)?;
        Some([value.get(0)?.as_f64()?, value.get(1)?.as_f64()?])
    };
    Some([point("min")?, point("max")?])
}

/// The factor of `paper:model` scale text.
fn factor(scale: &str) -> Option<f64> {
    let (paper, model) = scale.split_once(':')?;
    let factor = paper.parse::<f64>().ok()? / model.parse::<f64>().ok()?;
    (factor.is_finite() && factor > 0.0).then_some(factor)
}

/// The command that makes a job's view, or why it shows nothing.
fn command(job: &Job) -> Result<Value, &'static str> {
    let [[x0, y0], [x1, y1]] = job.extents;
    match job.plan.kind {
        DerivedKind::Section {
            line, arrows_right, ..
        } => {
            // Past the part at both ends.
            let past = (x1 - x0).max(y1 - y0) * 0.05 + 1.0;
            let points = match line {
                CutLine::Up(x) if x > x0 && x < x1 => [[x, y0 - past], [x, y1 + past]],
                CutLine::Across(y) if y > y0 && y < y1 => [[x0 - past, y], [x1 + past, y]],
                _ => return Err("its cut does not pass through the model"),
            };
            let arrows = if arrows_right { "right" } else { "left" };
            Ok(json!({"command": "drawing.view.section", "params": {
                "parent": job.parent,
                "line": {"kind": "full", "points": points, "arrows": arrows},
            }}))
        }
        DerivedKind::Detail { center, radius } => {
            let x = (x0 + x1) / 2.0 + center[0];
            let y = (y0 + y1) / 2.0 + center[1];
            // SolidCraft takes a circle that misses the part and draws nothing in it. Only
            // the outline box is known here, so a circle in an empty corner of it passes.
            if (x - x.clamp(x0, x1)).hypot(y - y.clamp(y0, y1)) >= radius {
                return Err("its circle holds nothing of the model");
            }
            let mut params = json!({
                "parent": job.parent,
                "boundary": {"circle": {"centre": [x, y], "radius": radius}},
                "place": {"at": job.plan.position_mm},
            });
            if let (Some(scale), Some(map)) = (&job.plan.scale, params.as_object_mut()) {
                map.insert("scale".to_owned(), json!(scale));
            }
            Ok(json!({"command": "drawing.view.detail", "params": params}))
        }
    }
}

/// Where a section view goes: its source place is where the source's section origin falls,
/// and SolidCraft places a view by the center of what it draws.
fn section_place(job: &Job, drawn: [[f64; 2]; 2], factor: f64) -> Option<[f64; 2]> {
    let DerivedKind::Section { anchor, .. } = job.plan.kind else {
        return None;
    };
    let [min, max] = drawn;
    let [x, y] = job.plan.position_mm;
    Some([
        x + factor * ((min[0] + max[0]) / 2.0 - anchor[0]),
        y + factor * ((min[1] + max[1]) / 2.0 - anchor[1]),
    ])
}

/// Makes `wanted`, each a view's plan, sheet name and written parent id, in the design
/// `input`. Nothing here fails the drawing: a view that cannot be made is named.
pub(super) fn add(
    runner: &Runner,
    input: &Path,
    wanted: Vec<(&DerivedPlan, String, Option<String>)>,
) -> Outcome {
    let mut outcome = Outcome::default();
    let mut jobs = Vec::new();
    for (plan, sheet, parent) in wanted {
        match parent {
            Some(parent) => jobs.push(Job {
                plan,
                sheet,
                parent,
                extents: [[0.0; 2]; 2],
                made: None,
            }),
            None => outcome.refused.push((
                plan.name.clone(),
                sheet,
                "its parent view was not written".to_owned(),
            )),
        }
    }
    if jobs.is_empty() {
        return outcome;
    }
    let made = runner.dir.join("derived.sc");
    let placed = runner.dir.join("derived-placed.sc");
    let inspect = |view: &str| json!({"command": "drawing.view.inspect", "params": {"view": view}});

    // What each parent draws, to lay the cutting line or the circle on it.
    let asked = jobs.iter().map(|job| inspect(&job.parent)).collect();
    match runner.run(input, &made, asked) {
        Ok(replies) => {
            let mut replies = replies.iter();
            jobs.retain_mut(|job| match replies.next().and_then(extents) {
                Some(found) => {
                    job.extents = found;
                    true
                }
                None => {
                    outcome
                        .refused
                        .push(job.describe("its parent view draws nothing"));
                    false
                }
            });
        }
        Err((_, why)) => {
            outcome
                .refused
                .extend(jobs.iter().map(|job| job.describe(why.clone())));
            return outcome;
        }
    }
    jobs.retain(|job| match command(job) {
        Ok(_) => true,
        Err(why) => {
            outcome.refused.push(job.describe(why));
            false
        }
    });
    // Each pass keeps every job or drops at least one, so this ends.
    while !jobs.is_empty() {
        let steps = jobs.iter().filter_map(|job| command(job).ok()).collect();
        match runner.run(input, &made, steps) {
            Ok(replies) => {
                for (job, reply) in jobs.iter_mut().zip(&replies) {
                    let id = reply.get("view").and_then(Value::as_str);
                    let scale = reply.pointer("/scale/factor").and_then(Value::as_f64);
                    job.made = id.zip(scale).map(|(id, s)| (id.to_owned(), s));
                    let letter = reply.get("letter").and_then(Value::as_str);
                    if let (Some(mark), Some(letter)) = (&job.plan.mark, letter) {
                        if mark != letter {
                            outcome.relettered.push(job.describe(letter));
                        }
                    }
                }
                outcome.design = Some(made.clone());
                break;
            }
            Err((Some(index), why)) if index < jobs.len() => {
                let job = jobs.remove(index);
                outcome.refused.push(job.describe(why));
            }
            Err((_, why)) => {
                outcome
                    .refused
                    .extend(jobs.drain(..).map(|job| job.describe(why.clone())));
            }
        }
    }

    // A section goes where the source has it once SolidCraft says what it draws.
    jobs.retain(|job| matches!(job.plan.kind, DerivedKind::Section { .. }) && job.made.is_some());
    if jobs.is_empty() {
        return outcome;
    }
    let asked = jobs
        .iter()
        .filter_map(|job| job.made.as_ref().map(|(id, _)| inspect(id)))
        .collect();
    let drawn = match runner.run(&made, &placed, asked) {
        Ok(replies) => replies,
        Err((_, why)) => {
            outcome
                .moved
                .extend(jobs.iter().map(|job| job.describe(why.clone())));
            return outcome;
        }
    };
    // (job, what it draws, its own scale if still to be set)
    let mut edits: Vec<(&Job, [[f64; 2]; 2], Option<&String>)> = Vec::new();
    for (job, reply) in jobs.iter().zip(&drawn) {
        match extents(reply) {
            Some(found) => edits.push((job, found, job.plan.scale.as_ref())),
            None => outcome
                .moved
                .push(job.describe("SolidCraft could not say what it draws")),
        }
    }
    // Each pass keeps every edit, or drops a scale or an edit, so this ends.
    while !edits.is_empty() {
        let steps = edits
            .iter()
            .filter_map(|(job, found, scale)| {
                let (id, parents) = job.made.as_ref()?;
                let size = scale.and_then(|s| factor(s)).unwrap_or(*parents);
                let mut set = json!({"place": {"at": section_place(job, *found, size)?}});
                if let (Some(scale), Some(map)) = (scale, set.as_object_mut()) {
                    map.insert("scale".to_owned(), json!(scale));
                }
                Some(json!({"command": "drawing.view.edit", "params": {"view": id, "set": set}}))
            })
            .collect();
        match runner.run(&made, &placed, steps) {
            Ok(_) => {
                outcome.design = Some(placed.clone());
                break;
            }
            Err((Some(index), why)) if index < edits.len() => {
                if let Some((job, _, scale @ Some(_))) = edits.get_mut(index) {
                    outcome.scale_dropped.push(job.describe(why));
                    *scale = None;
                } else {
                    let (job, ..) = edits.remove(index);
                    outcome.moved.push(job.describe(why));
                }
            }
            Err((_, why)) => {
                outcome
                    .moved
                    .extend(edits.drain(..).map(|(job, ..)| job.describe(why.clone())));
            }
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(plan: &DerivedPlan) -> Job<'_> {
        Job {
            plan,
            sheet: "Page".to_owned(),
            parent: "v1".to_owned(),
            extents: [[0.0, 0.0], [40.0, 10.0]],
            made: None,
        }
    }

    fn plan(kind: DerivedKind) -> DerivedPlan {
        DerivedPlan {
            name: "Derived".to_owned(),
            parent: 0,
            position_mm: [80.0, 60.0],
            scale: Some("4:1".to_owned()),
            mark: None,
            kind,
        }
    }

    #[test]
    fn a_cutting_line_runs_past_the_part_and_a_cut_beside_it_is_refused() {
        let cut = |line| {
            plan(DerivedKind::Section {
                line,
                arrows_right: false,
                anchor: [20.0, 5.0],
            })
        };
        let up = cut(CutLine::Up(30.0));
        let made = command(&job(&up)).unwrap();
        assert_eq!(
            made["params"]["line"],
            json!({"kind": "full", "points": [[30.0, -3.0], [30.0, 13.0]], "arrows": "left"})
        );
        assert!(command(&job(&cut(CutLine::Across(12.0)))).is_err());
        assert!(command(&job(&cut(CutLine::Up(0.0)))).is_err());
    }

    #[test]
    fn a_detail_circle_is_measured_from_its_parents_center() {
        let near = plan(DerivedKind::Detail {
            center: [10.0, 0.0],
            radius: 8.0,
        });
        let made = command(&job(&near)).unwrap();
        assert_eq!(
            made["params"]["boundary"],
            json!({"circle": {"centre": [30.0, 5.0], "radius": 8.0}})
        );
        assert_eq!(made["params"]["place"], json!({"at": [80.0, 60.0]}));
        assert_eq!(made["params"]["scale"], json!("4:1"));
        let away = plan(DerivedKind::Detail {
            center: [40.0, 0.0],
            radius: 8.0,
        });
        assert!(command(&job(&away)).is_err());
    }

    #[test]
    fn a_section_is_placed_by_where_its_origin_falls() {
        let section = plan(DerivedKind::Section {
            line: CutLine::Up(30.0),
            arrows_right: true,
            anchor: [5.0, 7.0],
        });
        // It draws around (10, 5): 5 to the right of the origin and 2 below, at 2:1.
        let at = section_place(&job(&section), [[0.0, 0.0], [20.0, 10.0]], 2.0);
        assert_eq!(at, Some([90.0, 56.0]));
        assert_eq!(factor("1:2"), Some(0.5));
        assert_eq!(factor("1:0"), None);
    }
}
