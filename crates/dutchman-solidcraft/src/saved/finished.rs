//! The finished shape, built and measured by SolidCraft's own command-line tool in a scratch
//! folder, under the same time and size limits as the history checks.

use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use dutchman_core::time::Instant;
use serde_json::{json, Value};

use super::{Finished, StepMeasure};
use crate::evaluator::{CliEvaluator, SolidCraftEvaluator};
use crate::verify;

const MAX_STEP: u64 = 256 << 20;
/// The most steps measured one by one. Each answer lists the whole timeline, so the time and
/// the output grow with the square of this.
const MAX_MEASURED_STEPS: usize = 200;

/// Exports `design` as STEP and measures its bodies with the SolidCraft CLI at `cli`.
pub fn finished(cli: &Path, design: &[u8], timeout: Duration) -> Result<Finished, String> {
    if design.len() > super::container::MAX_FILE {
        return Err("designs over 256 MiB are not supported yet".to_owned());
    }
    let dir = verify::scratch_folder(cli).map_err(|err| format!("no scratch folder: {err}"))?;
    let input = dir
        .path()
        .join(format!("design.{}", verify::evaluator_extension(design)));
    let output = dir.path().join("part.step");
    std::fs::write(&input, design).map_err(|err| format!("cannot stage the design: {err}"))?;
    let mut child = verify::spawn(cli, "export the finished shape", |command| {
        command
            .arg("run")
            .arg("--in")
            .arg(&input)
            .arg("--out")
            .arg(&output)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
    })
    .map_err(|err| verify::launch_failure(cli, err))?;
    let status = verify::wait(&mut child, cli, Instant::now().checked_add(timeout))?;
    if !status.success() {
        return Err(format!("solidcraft-cli exited with {status}"));
    }
    let mut step = String::new();
    std::fs::File::open(&output)
        .map_err(|err| format!("solidcraft-cli wrote no STEP: {err}"))?
        .take(MAX_STEP + 1)
        .read_to_string(&mut step)
        .map_err(|err| format!("the STEP could not be read: {err}"))?;
    if step.len() as u64 > MAX_STEP {
        return Err("a finished shape over 256 MiB is not supported yet".to_owned());
    }
    let measured = verify::evaluate_json(cli, timeout, dir.path(), "measure", design)?;
    let mut shape = measure(step, &measured)?;
    shape.steps = steps(cli, design, timeout);
    Ok(shape)
}

/// The finished shape of one component alone, in its own coordinates.
pub fn finished_part(
    cli: &Path,
    design: &[u8],
    component: u64,
    timeout: Duration,
) -> Result<Finished, String> {
    let document = super::imports::complete(design).map_err(|err| err.to_string())?;
    let alone = serde_json::to_vec(&isolated(&document, component)?)
        .map_err(|err| format!("the component could not be staged: {err}"))?;
    finished(cli, &alone, timeout)
}

/// `document` with only the steps of `component` (and the sketches they use), as a design
/// without components. SolidCraft then builds it where the component's own coordinates say,
/// and fails a step that needs something of another component.
pub(super) fn isolated(document: &Value, component: u64) -> Result<Value, String> {
    let features = super::list(document, "features");
    let history: Vec<(usize, &Value)> = features
        .iter()
        .enumerate()
        .filter(|(_, row)| !super::places_components(row))
        .collect();
    let rows = super::group(&history)
        .map_err(|err| err.to_string())?
        .groups
        .remove(&component)
        .ok_or("the component has no steps")?;
    let marker = document
        .get("marker")
        .and_then(Value::as_u64)
        .map(|marker| usize::try_from(marker).unwrap_or(usize::MAX));
    let before = marker.map(|marker| rows.iter().filter(|(index, _)| *index < marker).count());
    let kept: Vec<Value> = rows
        .into_iter()
        .map(|(_, row)| {
            let mut row = row.clone();
            if let Some(fields) = row.as_object_mut() {
                for key in ["component", "started_component", "profile_frame"] {
                    fields.remove(key);
                }
            }
            row
        })
        .collect();
    let mut alone = document.clone();
    let fields = alone.as_object_mut().ok_or("the design is not an object")?;
    for key in [
        "components",
        "occurrences",
        "body_offsets",
        "body_components",
        "assembly",
        "cable_routes",
        "appearances",
        "configs",
        "drawings",
    ] {
        fields.remove(key);
    }
    fields.insert("features".into(), Value::Array(kept));
    if let Some(before) = before {
        fields.insert("marker".into(), json!(before));
    }
    Ok(alone)
}

/// Measures the design after each step in one run of the CLI. Never fails the finished shape.
fn steps(cli: &Path, design: &[u8], timeout: Duration) -> Vec<StepMeasure> {
    let cli = CliEvaluator::new(cli);
    if !cli.supports_measured_rollbacks() {
        return Vec::new();
    }
    let Ok(document) = super::container::document(design) else {
        return Vec::new();
    };
    let wanted = wanted(&document);
    if wanted.is_empty() {
        return Vec::new();
    }
    cli.run(design, &commands(&wanted), timeout, "steps")
        .map(|results| step_measures(&wanted, &results))
        .unwrap_or_default()
}

/// A step to measure: how many features are active after it, its id, and its name.
pub(super) type Step = (usize, u64, String);

pub(super) fn wanted(document: &Value) -> Vec<Step> {
    let marker = document
        .get("marker")
        .and_then(Value::as_u64)
        .map_or(usize::MAX, |m| usize::try_from(m).unwrap_or(usize::MAX));
    super::list(document, "features")
        .iter()
        .take(marker)
        .enumerate()
        .filter(|(_, row)| row.get("suppressed").and_then(Value::as_bool) != Some(true))
        .filter_map(|(index, row)| {
            let name = super::text(row, "name").unwrap_or_default();
            Some((index + 1, row.get("id")?.as_u64()?, name.to_owned()))
        })
        .take(MAX_MEASURED_STEPS)
        .collect()
}

pub(super) fn commands(wanted: &[Step]) -> Vec<Value> {
    wanted
        .iter()
        .flat_map(|(position, ..)| {
            [
                json!({"command": "timeline.roll_to", "params": {"position": position}}),
                json!({"command": "document.inspect",
                    "params": {"measure": true, "timeline": "summary"}}),
            ]
        })
        .collect()
}

/// The measures from the answers to [`commands`]. A step that failed, or has a solid without
/// measures, gets none.
pub(super) fn step_measures(wanted: &[Step], results: &[Value]) -> Vec<StepMeasure> {
    if results.len() != wanted.len() * 2 {
        return Vec::new();
    }
    wanted
        .iter()
        .zip(results.iter().skip(1).step_by(2))
        .filter_map(|((_, id, name), inspect)| {
            let timeline = inspect.get("timeline")?.as_array()?;
            let failed = timeline.iter().any(|row| {
                row.get("rolled_back").and_then(Value::as_bool) != Some(true)
                    && row.get("error").is_some_and(|error| !error.is_null())
            });
            if failed {
                return None;
            }
            let solids = solids(inspect.get("bodies")?.as_array()?).ok()?;
            Some(StepMeasure {
                id: *id,
                name: name.clone(),
                bodies: solids.bodies,
                volume_mm3: solids.volume,
                bbox_mm: solids.bbox,
                center_mm: solids.center,
            })
        })
        .collect()
}

pub(super) fn measure(step: String, measured: &Value) -> Result<Finished, String> {
    if let Some(why) = measured.get("evaluation_failed").and_then(Value::as_str) {
        return Err(why.to_owned());
    }
    let solids = measured
        .get("bodies")
        .and_then(Value::as_array)
        .ok_or_else(|| "SolidCraft measured no body".to_owned())
        .and_then(|bodies| solids(bodies))?;
    if solids.bodies == 0 {
        return Err("SolidCraft measured no solid body".to_owned());
    }
    Ok(Finished {
        step,
        volume_mm3: solids.volume,
        area_mm2: solids.area,
        bbox_mm: solids.bbox,
        center_mm: solids.center,
        bodies: solids.bodies,
        faces: solids.faces,
        steps: Vec::new(),
    })
}

struct Solids {
    bodies: usize,
    faces: usize,
    volume: f64,
    area: f64,
    center: [f64; 3],
    bbox: [[f64; 3]; 2],
}

/// The solid (closed) bodies of a measured result together.
fn solids(bodies: &[Value]) -> Result<Solids, String> {
    let unmeasured = || "SolidCraft could not measure every body".to_owned();
    let number = |value: Option<&Value>| {
        value
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite())
            .ok_or_else(unmeasured)
    };
    let mut all = Solids {
        bodies: 0,
        faces: 0,
        volume: 0.0,
        area: 0.0,
        center: [0.0; 3],
        bbox: [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]],
    };
    for body in bodies {
        if body.get("closed").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        let volume = number(body.get("volume_mm3"))?;
        all.bodies += 1;
        all.faces += body
            .get("faces")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(unmeasured)?;
        all.volume += volume;
        all.area += number(body.get("area_mm2"))?;
        for (axis, sum) in all.center.iter_mut().enumerate() {
            *sum += volume * number(body.pointer(&format!("/center_of_mass/{axis}")))?;
        }
        let [low, high] = &mut all.bbox;
        for (axis, (low, high)) in low.iter_mut().zip(high.iter_mut()).enumerate() {
            *low = low.min(number(body.pointer(&format!("/bbox/min/{axis}")))?);
            *high = high.max(number(body.pointer(&format!("/bbox/max/{axis}")))?);
        }
    }
    if all.bodies == 0 {
        all.bbox = [[0.0; 3]; 2];
    } else if all.volume > 0.0 {
        all.center = all.center.map(|sum| sum / all.volume);
    } else {
        return Err(unmeasured());
    }
    Ok(all)
}
