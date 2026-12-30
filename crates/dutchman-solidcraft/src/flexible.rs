//! Rebuild the solid of a part that its assembly gives a shape of its own.
//!
//! No file holds that solid. It is made from the part's own steps, with the converted curves on
//! the edges and the extrudes up to the faces that they follow in this use, and counts only when
//! its volume, area, and box are those of the display mesh that the assembly keeps of this use.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use dutchman_core::design_history::states::measures::DesignStates;
use dutchman_core::{
    flexible_use, forget_flexible_use, moved_steps, Assembly, FlexibleUse, Format, Model, Moved,
    Report, Severity, SourceShape,
};
use serde_json::{json, Value};

use crate::assembly::{prepare_history, PreparedHistory};
use crate::document::Live;
use crate::history::History;
use crate::verify::Solid;
use crate::{shape, step, verify, SolidCraftWriter, HISTORY};

/// How far, in millimeters, a curve or an end in a written step may be from where its source has
/// it.
const SAME_MM: f64 = 1e-6;
/// The least difference between two areas that says something, as a part of the area.
const AREA_TOLERANCE: f64 = 1e-6;

/// The checked histories of the rebuilt parts, until their parts are written.
#[derive(Clone, Default)]
pub(crate) struct Rebuilt(Arc<Mutex<BTreeMap<String, PreparedHistory>>>);

impl std::fmt::Debug for Rebuilt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rebuilt").finish_non_exhaustive()
    }
}

impl Rebuilt {
    /// The history that `part` was rebuilt with, once.
    pub(crate) fn take(&self, part: &Model) -> Option<PreparedHistory> {
        let (using, _) = flexible_use(part)?;
        self.held().remove(&using.shape)
    }

    fn held(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, PreparedHistory>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// `model` with the solid of each flexible part that could be rebuilt, and `None` when it has no
/// flexible part to rebuild. The report stops naming the rebuilt ones as incomplete.
pub(crate) fn rebuild(
    writer: &SolidCraftWriter,
    model: &Model,
    report: &mut Report,
    progress: Option<&dutchman_core::Progress<'_>>,
) -> Option<Model> {
    let assembly = model.assembly.as_ref()?;
    if !holds_flexible(assembly) {
        return None;
    }
    let mut own = model.clone();
    let mut made = BTreeMap::new();
    let mut uses = BTreeMap::new();
    if let Some(assembly) = &mut own.assembly {
        settle(writer, assembly, &mut made, &mut uses, report, progress);
    }
    let mut solved: BTreeMap<&str, usize> = BTreeMap::new();
    let failed: BTreeSet<&str> = uses
        .iter()
        .filter(|(_, solved)| !**solved)
        .map(|(using, _): (&FlexibleUse, _)| using.name.as_str())
        .collect();
    for using in uses.keys() {
        if !failed.contains(using.name.as_str()) {
            *solved.entry(&using.name).or_default() += 1;
        }
    }
    for (name, count) in solved {
        report.withdraw_flexible_parts(name, count);
    }
    Some(own)
}

fn holds_flexible(assembly: &Assembly) -> bool {
    assembly.parts.iter().any(|part| {
        flexible_use(part).is_some() || part.assembly.as_ref().is_some_and(holds_flexible)
    })
}

fn settle(
    writer: &SolidCraftWriter,
    assembly: &mut Assembly,
    made: &mut BTreeMap<String, Option<Model>>,
    uses: &mut BTreeMap<FlexibleUse, bool>,
    report: &mut Report,
    progress: Option<&dutchman_core::Progress<'_>>,
) {
    for index in 0..assembly.parts.len() {
        let Some(part) = assembly.parts.get(index) else {
            continue;
        };
        if let Some((using, _)) = flexible_use(part) {
            let rebuilt = made
                .entry(using.shape.clone())
                .or_insert_with(|| match solid(writer, part, report, progress) {
                    Ok((part, history)) => {
                        writer.rebuilt.held().insert(using.shape.clone(), history);
                        report.push(
                            Severity::Info,
                            HISTORY,
                            format!(
                                "\"{}\" is a flexible part: its solid was rebuilt from its steps \
                                 with the edges and faces it follows here, and its volume, area, and box \
                                 match the display mesh that the assembly keeps of it",
                                using.name
                            ),
                        );
                        Some(part)
                    }
                    Err(why) => {
                        report.push(
                            Severity::Info,
                            HISTORY,
                            format!(
                                "\"{}\" is a flexible part, and its own solid was not rebuilt: \
                                 {why}",
                                using.name
                            ),
                        );
                        None
                    }
                })
                .clone();
            uses.insert(using, rebuilt.is_some());
            let part = rebuilt.unwrap_or_else(|| {
                let mut part = part.clone();
                forget_flexible_use(&mut part);
                part
            });
            assembly.parts.set(index, part);
        } else if part.assembly.as_ref().is_some_and(holds_flexible) {
            if let Some(inner) = assembly
                .parts
                .get_mut(index)
                .and_then(|part| part.assembly.as_mut())
            {
                settle(writer, inner, made, uses, report, progress);
            }
        }
    }
}

/// The part with the solid of its flexible use, and the history that makes it, or why not.
fn solid(
    writer: &SolidCraftWriter,
    part: &Model,
    report: &Report,
    progress: Option<&dutchman_core::Progress<'_>>,
) -> Result<(Model, PreparedHistory), &'static str> {
    const NOT_FOUND: &str =
        "a curve or an end that follows another edge or face was not found in the written steps";
    let (_, flexed) = flexible_use(part).ok_or(NOT_FOUND)?;
    if writer.import_only {
        return Err("the part's steps are left out by choice");
    }
    let _building = progress.map(|progress| {
        progress.step(
            dutchman_core::StepKind::Preparing,
            Some(&format!("{}, as the assembly bends it", part.name)),
            None,
            None,
        )
    });
    let mut base = part.clone();
    forget_flexible_use(&mut base);
    let moved = moved_steps(&base.ir, flexed).ok_or(NOT_FOUND)?;
    let text = step::restate_for_imports(&base, &mut Report::default())
        .map_err(|_| "the part's own solid could not be written")?;
    let losses = report.losses().to_vec();
    let states = DesignStates::new(&base, &losses, false);
    let writer = &SolidCraftWriter {
        twisted_sweeps: true,
        ..writer.clone()
    };
    let mut prepared = prepare_history(writer, &states, &base, &text, &losses, progress)
        .map_err(|_| "the part's steps could not be written")?;
    if !crate::assembly::verified_whole(&prepared) || prepared.visited.is_some() {
        return Err("the part's own steps do not all rebuild its own solid");
    }
    let history = prepared.mapping.result.as_mut().map_err(|_| NOT_FOUND)?;
    for step in &moved {
        match step {
            Moved::Circle { sketch, from, to } => move_circle(history, sketch, *from, *to),
            Moved::Line { sketch, from, to } => move_line(history, sketch, *from, *to),
            Moved::End { sketch, from, to } => move_end(history, sketch, *from, *to),
        }
        .ok_or(NOT_FOUND)?;
    }
    // What the part's file says of its states, and where its faces are, is of its own solid.
    history.stored_bodies.clear();
    history.stored_results.clear();
    history.stored_states.clear();
    if !history.face_looks.is_empty() {
        history.face_looks.clear();
        prepared.report.push(
            Severity::Degraded,
            "appearances",
            "the colors of single faces of a flexible part are left out",
        );
    }

    const NO_CLI: &str = "SolidCraft is not there to rebuild it";
    let evaluator = writer.final_evaluator().ok_or(NO_CLI)?;
    if writer.memory_refusal().is_some() {
        return Err("there is too little free memory to rebuild it");
    }
    let design = writer
        .history_design(&base, history, &text, Live::History, false)
        .map_err(|_| "its steps could not be written")?;
    const FAILED: &str = "a step fails with the edges and faces it follows here";
    let opened = verify::opened(evaluator.as_ref(), writer.timeout, &design).ok_or(FAILED)?;
    if opened.bodies != 1 || opened.solids.len() != 1 {
        return Err("its steps do not make one solid with the edges and faces it follows here");
    }
    let rebuilt = evaluator
        .rebuilt_step(&design, writer.timeout, "flexible part")
        .ok_or(FAILED)?;
    let mut read = Report::default();
    let own = dutchman_core::read_bytes(
        Format::Step,
        std::path::Path::new("flexible.step"),
        &rebuilt,
        &mut read,
    )
    .map_err(|_| "the rebuilt solid could not be read back")?;
    if own.ir.geometry.bodies.len() != 1 {
        return Err("the rebuilt solid could not be read back");
    }
    let mut ir: cadmpeg_ir::CadIr = (*own.ir).clone();
    ir.design = flexed.design.clone();
    ir.model.tessellations = flexed.model.tessellations.clone();
    if let (Some(body), Some(was)) = (
        ir.geometry.bodies.first_mut(),
        base.ir.geometry.bodies.first(),
    ) {
        body.name.clone_from(&was.name);
        body.visible = was.visible;
    }
    let mut part = part.clone();
    part.ir = ir.into();
    part.fidelity = None;
    part.source_step = None;
    part.preview = None;
    let source = SourceShape::of_rebuilt(&part)?;
    if !same_shape(&source, &opened.solids) {
        return Err("its volume, area, or box is not that of the display mesh the assembly keeps");
    }
    // The mesh was only needed to compare with. Written on, each face of it would be a loss.
    let mut ir: cadmpeg_ir::CadIr = (*part.ir).clone();
    ir.model.tessellations.clear();
    part.ir = ir.into();
    Ok((part, prepared))
}

/// Whether the volume, the area, and the box of each solid are those of the source's mesh, within
/// what the mesh can be off by.
fn same_shape(source: &SourceShape, solids: &[Solid]) -> bool {
    shape::pairs(source, solids).is_ok_and(|pairs| {
        pairs.into_iter().all(|(wanted, solid)| {
            let (Some(area), Some(written)) = (wanted.area, solid.area) else {
                return false;
            };
            (solid.volume - wanted.volume).abs()
                <= shape::allowed(wanted, solid.volume, solid.slack)
                && (written - area).abs() <= AREA_TOLERANCE * written.max(area) + wanted.area_error
        })
    })
}

/// The id of the one written sketch of the source sketch `sketch`.
fn written_sketch(history: &History, sketch: &str) -> Option<u64> {
    let mut written = history
        .sketch_sources
        .iter()
        .filter(|(_, source)| *source == sketch);
    let (id, _) = written.next()?;
    written.next().is_none().then_some(*id)
}

/// The written sketch of the source sketch `sketch`, and its frame.
fn opened_sketch<'h>(
    history: &'h mut History,
    sketch: &str,
) -> Option<(&'h mut Value, [[f64; 3]; 3])> {
    let id = written_sketch(history, sketch)?;
    let frame = *history.frames.get(&id)?;
    history.moved_sketches.insert(id);
    let sketch = history
        .features
        .iter_mut()
        .find(|feature| feature.get("id").and_then(Value::as_u64) == Some(id))?
        .get_mut("sketch")?;
    Some((sketch, frame))
}

/// Where each point of a written sketch is, by its number, and whether it is fixed.
fn sketch_points(sketch: &Value) -> Option<BTreeMap<u64, ([f64; 2], bool)>> {
    let points = sketch.get("points")?.as_array()?;
    let read = |point: &Value| {
        let at = point.get("pos")?.as_array()?;
        let [u, v] = at.as_slice() else { return None };
        // `p7` is point 7.
        let number = point.get("id")?.as_str()?.strip_prefix('p')?.parse().ok()?;
        let fixed = point.get("fixed").and_then(Value::as_bool) == Some(true);
        Some((number, ([u.as_f64()?, v.as_f64()?], fixed)))
    };
    Some(points.iter().filter_map(read).collect())
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= SAME_MM
}

fn same_place([a, b]: [f64; 2], [c, d]: [f64; 2]) -> bool {
    near(a, c) && near(b, d)
}

/// Moves the one written circle at `from`, by its center and radius.
fn move_circle(
    history: &mut History,
    sketch: &str,
    from: ([f64; 3], f64),
    to: ([f64; 3], f64),
) -> Option<()> {
    let (sketch, frame) = opened_sketch(history, sketch)?;
    let points = sketch_points(sketch)?;
    let (center, target) = (within(frame, from.0), within(frame, to.0));
    let curves = sketch.get_mut("curves")?.as_array_mut()?;
    let is_it = |curve: &Value| {
        curve.get("type").and_then(Value::as_str) == Some("circle")
            && curve
                .get("r")
                .and_then(Value::as_f64)
                .is_some_and(|radius| near(radius, from.1))
            && curve
                .get("c")
                .and_then(Value::as_u64)
                .and_then(|center| points.get(&center))
                .is_some_and(|(at, _)| same_place(*at, center))
    };
    if curves.iter().filter(|curve| is_it(curve)).count() != 1 {
        return None;
    }
    let circle = curves
        .iter_mut()
        .find(|curve| is_it(curve))?
        .as_object_mut()?;
    // A point of its own, so that nothing else that shared the center moves with it.
    let own = points.keys().max()?.checked_add(1)?;
    circle.insert("c".to_owned(), json!(own));
    circle.insert("r".to_owned(), json!(to.1));
    sketch.get_mut("points")?.as_array_mut()?.push(json!({
        "id": format!("p{own}"),
        "pos": target,
        "fixed": false,
    }));
    Some(())
}

/// Moves the one written line from `from` to `to`. Its two points move, and with them the ends
/// of the curves that meet it there: a closed outline stays closed.
fn move_line(
    history: &mut History,
    sketch: &str,
    from: [[f64; 3]; 2],
    to: [[f64; 3]; 2],
) -> Option<()> {
    let (sketch, frame) = opened_sketch(history, sketch)?;
    let points = sketch_points(sketch)?;
    let from = from.map(|end| within(frame, end));
    let [start, end] = to.map(|end| within(frame, end));
    let mut found = Vec::new();
    for curve in sketch.get("curves")?.as_array()? {
        if curve.get("type").and_then(Value::as_str) != Some("line") {
            continue;
        }
        let number = |key| curve.get(key).and_then(Value::as_u64);
        let (Some(a), Some(b)) = (number("a"), number("b")) else {
            continue;
        };
        let (Some((at_a, _)), Some((at_b, _))) = (points.get(&a), points.get(&b)) else {
            continue;
        };
        let [first, second] = from;
        if same_place(*at_a, first) && same_place(*at_b, second) {
            found.push([(a, start), (b, end)]);
        } else if same_place(*at_a, second) && same_place(*at_b, first) {
            found.push([(a, end), (b, start)]);
        }
    }
    let [ends] = found.as_slice() else {
        return None;
    };
    for (number, target) in ends {
        // A fixed point holds the sketch in place.
        if points.get(number).is_none_or(|(_, fixed)| *fixed) {
            return None;
        }
        let name = format!("p{number}");
        let point = sketch
            .get_mut("points")?
            .as_array_mut()?
            .iter_mut()
            .find(|point| point.get("id").and_then(Value::as_str) == Some(name.as_str()))?;
        point
            .as_object_mut()?
            .insert("pos".to_owned(), json!(target));
    }
    Some(())
}

/// Gives the one written extrude of the sketch, which is `from` long, the length `to`.
fn move_end(history: &mut History, sketch: &str, from: f64, to: f64) -> Option<()> {
    let id = written_sketch(history, sketch)?;
    let mut extrudes = history.features.iter_mut().filter(|feature| {
        feature.get("type").and_then(Value::as_str) == Some("extrude")
            && feature.get("sketch").and_then(Value::as_u64) == Some(id)
    });
    let extrude = extrudes.next()?;
    if extrudes.next().is_some() {
        return None;
    }
    let distance = extrude.get_mut("extent")?.get_mut("distance")?;
    let written: f64 = distance.as_str()?.strip_suffix(" mm")?.parse().ok()?;
    if !near(written, from) {
        return None;
    }
    *distance = json!(format!("{to} mm"));
    Some(())
}

/// A point of the part in the coordinates of a sketch with the frame `[origin, x, y]`.
fn within([origin, x, y]: [[f64; 3]; 3], at: [f64; 3]) -> [f64; 2] {
    let [[ax, ay, az], [ox, oy, oz]] = [at, origin];
    let from = [ax - ox, ay - oy, az - oz];
    let along = |axis: [f64; 3]| from.iter().zip(axis).map(|(a, b)| a * b).sum();
    [along(x), along(y)]
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    const SKETCH: &str = "synthetic:model:sketch#1";

    /// A sketch 5 mm above the origin with a closed triangle and a loose line, and an extrude.
    fn history() -> History {
        let point = |id: &str, u: f64, v: f64| json!({"id": id, "pos": [u, v], "fixed": false});
        let line = |id: &str, a: u64, b: u64| json!({"id": id, "type": "line", "a": a, "b": b});
        History {
            sketch_sources: BTreeMap::from([(3, SKETCH.to_owned())]),
            frames: BTreeMap::from([(3, [[0.0, 0.0, 5.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]])]),
            features: vec![
                json!({"id": 3, "type": "sketch", "sketch": {
                    "points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                        point("p1", 0.0, 0.0), point("p2", 4.0, 0.0), point("p3", 0.0, 3.0),
                        point("p4", 7.0, 1.0), point("p5", 9.0, 1.0)],
                    "curves": [line("l1", 1, 2), line("l2", 2, 3), line("l3", 3, 1),
                        line("l4", 4, 5)]}}),
                json!({"id": 4, "type": "extrude", "sketch": 3,
                    "extent": {"direction": "positive", "distance": "12.5 mm"}}),
            ],
            ..History::default()
        }
    }

    #[test]
    fn a_moved_line_takes_the_ends_of_the_curves_that_meet_it_along() {
        let mut history = history();
        // The line runs the other way in the source.
        let from = [[4.0, 0.0, 5.0], [0.0, 0.0, 5.0]];
        let to = [[6.0, -1.0, 5.0], [1.0, -1.0, 5.0]];
        move_line(&mut history, SKETCH, from, to).unwrap();
        let points = sketch_points(&history.features[0]["sketch"]).unwrap();
        assert_eq!(points[&1].0, [1.0, -1.0]);
        assert_eq!(points[&2].0, [6.0, -1.0]);
        assert_eq!(points[&3].0, [0.0, 3.0]);
        assert_eq!(points.len(), 5);
        // It is not there a second time, and no line is where none was.
        assert!(move_line(&mut history, SKETCH, from, to).is_none());
    }

    #[test]
    fn a_line_on_a_fixed_point_does_not_move() {
        let mut history = history();
        history.features[0]["sketch"]["points"][4]["fixed"] = json!(true);
        let from = [[7.0, 1.0, 5.0], [9.0, 1.0, 5.0]];
        assert!(move_line(&mut history, SKETCH, from, from).is_none());
    }

    #[test]
    fn a_moved_end_changes_the_length_of_the_one_extrude_of_the_sketch() {
        let mut history = history();
        assert!(move_end(&mut history, SKETCH, 12.0, 20.0).is_none());
        move_end(&mut history, SKETCH, 12.5, 20.25).unwrap();
        assert_eq!(history.features[1]["extent"]["distance"], "20.25 mm");
        let second = history.features[1].clone();
        history.features.push(second);
        assert!(move_end(&mut history, SKETCH, 20.25, 3.0).is_none());
    }
}
