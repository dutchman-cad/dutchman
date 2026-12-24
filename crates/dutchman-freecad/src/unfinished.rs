//! The history of a saved design as the macro writes it, step by step: the steps before one that
//! cannot be rebuilt stay as an editable history, and the finished shape is the part.
//!
//! [`crate::prefix`] does this for decoded models. Its macro is not used here: it takes one body,
//! leaves a failed step's objects in the history, does not name the step, and compares a history
//! that ran to its end, which a cut-short one must never be.
//!
//! Without a finished shape, the history is still written, because the steps are worth having. It
//! is hidden and labeled as not the part, so the document shows nothing that could be taken for
//! the part.

use dutchman_core::{Check, Error, FeatureOutcome, FeatureStatus, Mode};
use dutchman_solidcraft::saved::Finished;
use serde_json::{json, Value};

use crate::{
    blends, bodies, ends, generate, kinds, more, parameters, places, repeats, saved, shells,
    threads, wholes,
};

/// The first step that cannot be written, and why.
struct Stop {
    name: String,
    reason: String,
}

/// A history as far as the macro can write it.
pub(crate) struct History {
    /// The rows of the steps to rebuild, as the macro takes them.
    ready: Vec<Value>,
    /// Whether they make several bodies.
    pub(crate) multi: bool,
    /// The id and name of each of the design's own steps that is written. A step that makes no
    /// feature, such as a construction plane, has no row of its own among `ready`.
    design: Vec<(Option<u64>, String)>,
    /// Whether any of them is more than a sketch.
    pub(crate) has_feature: bool,
    stop: Option<Stop>,
}

fn kind_of(row: &Value) -> &str {
    row.get("type").and_then(Value::as_str).unwrap_or("unknown")
}

fn emit(ready: &[Value], multi: bool) -> Result<String, String> {
    if multi {
        generate::history_bodies(ready)
    } else {
        generate::history(ready)
    }
}

/// The history of `rows`, or of the longest run of them from the start that `prepare` and the
/// generator both take. The reason alone when not even the first can be written.
pub(crate) fn read(
    rows: &[Value],
    prepare: impl Fn(&[Value]) -> Result<Vec<Value>, String>,
) -> Result<History, String> {
    let shapes = |row: &Value| {
        !matches!(kind_of(row), "sketch" | "construction_plane") && !shells::cosmetic_thread(row)
    };
    if !rows.iter().any(shapes) {
        return Err("the part has no feature to rebuild".to_owned());
    }
    let build = |count: usize| -> Result<History, String> {
        let rows = rows.get(..count).unwrap_or(rows);
        let ready = prepare(rows)?;
        let multi = ready
            .iter()
            .filter(|row| row.get("operation").and_then(Value::as_str) == Some("new_body"))
            .count()
            > 1
            || ready.iter().any(wholes::needs_bodies)
            || ready.iter().any(more::needs_bodies)
            || ready.iter().any(kinds::needs_bodies)
            || repeats::makes_bodies(&ready);
        // Refuses here what the macro cannot write at all.
        emit(&ready, multi)?;
        Ok(History {
            design: rows
                .iter()
                .filter(|row| !shells::cosmetic_thread(row))
                .map(|row| {
                    let name = row.get("name").and_then(Value::as_str).unwrap_or("feature");
                    (row.get("id").and_then(Value::as_u64), name.to_owned())
                })
                .collect(),
            has_feature: rows.iter().any(shapes),
            stop: None,
            ready,
            multi,
        })
    };
    let reason = match build(rows.len()) {
        Ok(history) => return Ok(history),
        Err(reason) => reason,
    };
    // The first `fits` rows can be written and the first `fails` cannot. A row is refused for
    // what it and the rows before it say, so every longer run fails too.
    let (mut fits, mut fails) = (0, rows.len());
    while fails - fits > 1 {
        let middle = fits + (fails - fits) / 2;
        if build(middle).is_ok() {
            fits = middle;
        } else {
            fails = middle;
        }
    }
    if fits == 0 {
        return Err(reason);
    }
    let (Err(why), Some(row), Ok(mut history)) = (build(fails), rows.get(fits), build(fits)) else {
        return Err(reason);
    };
    let name = row
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_else(|| kind_of(row))
        .to_owned();
    let prefix = format!("feature {name:?}: ");
    history.stop = Some(Stop {
        reason: why.strip_prefix(&prefix).unwrap_or(&why).to_owned(),
        name,
    });
    Ok(history)
}

/// The design's steps that count: those neither left out nor in need of nothing.
fn total(features: &[FeatureOutcome]) -> usize {
    features
        .iter()
        .filter(|f| !matches!(f.status, FeatureStatus::LeftOut | FeatureStatus::NotNeeded))
        .count()
}

impl History {
    /// Whether a step was refused, so that the finished shape has to stand for the part.
    pub(crate) fn stopped(&self) -> bool {
        self.stop.is_some()
    }

    /// What the report says about the steps the macro builds as several features.
    pub(crate) fn split_notes(&self) -> Vec<(String, String)> {
        let mut notes = blends::split_steps(&self.ready);
        notes.extend(places::notes(&self.ready));
        notes
    }

    /// What the report says about the settings that do not follow their parameters.
    pub(crate) fn unfollowed(&self) -> Vec<(String, String)> {
        parameters::unfollowed(&self.ready)
    }

    /// The reason for refusing a design whose history stops and holds nothing worth keeping
    /// without a finished shape.
    pub(crate) fn nothing_to_keep(&self) -> Option<String> {
        self.stop
            .as_ref()
            .filter(|_| !self.has_feature)
            .map(|stop| format!("feature {:?}: {}", stop.name, stop.reason))
    }

    /// Marks the stopped step and every later one, and says how far the history goes. `None`
    /// when no step was refused.
    pub(crate) fn outcome(
        &self,
        features: &mut [FeatureOutcome],
        finished: bool,
    ) -> Option<(Mode, Check, String)> {
        let stop = self.stop.as_ref()?;
        let total = total(features);
        let kept = self.design.len();
        for (index, feature) in features
            .iter_mut()
            .filter(|f| f.status == FeatureStatus::Mapped)
            .enumerate()
            .skip(kept)
        {
            feature.status = FeatureStatus::Blocked;
            feature.reason = Some(if index == kept {
                stop.reason.clone()
            } else {
                "not tried: the history stops at an earlier step".to_owned()
            });
        }
        let note = format!("rebuilt {kept} of {total} steps; the part is not fully rebuilt");
        let at = format!(
            "history stopped at feature \"{}\": {}; {note}",
            stop.name, stop.reason
        );
        let (mode, check) = match (finished, self.has_feature) {
            (true, true) => (
                Mode::PartialHistory,
                Check::Partial(format!("{at}; {}", saved::RUN)),
            ),
            (true, false) => (
                Mode::Import,
                Check::Flattened(format!(
                    "{at}; sketches kept, part kept as embedded STEP geometry"
                )),
            ),
            (false, _) => (
                Mode::PartialHistory,
                Check::Partial(format!(
                    "{at}; there is no finished shape, so the macro holds only the unfinished \
                     history, hidden, which is not the part"
                )),
            ),
        };
        Some((mode, check, note))
    }

    /// Writes the history step by step, so that a step that fails keeps the ones before it. A
    /// history that was cut short is not compared and never becomes the result.
    pub(crate) fn write(
        &self,
        script: &mut String,
        name: &str,
        features: &[FeatureOutcome],
        finished: Option<&Finished>,
    ) -> Result<(), Error> {
        let header = emit(&[], self.multi).map_err(Error::Encode)?;
        let mut body = String::new();
        let mut ready = self.ready.iter();
        let ids = self.ready.iter().filter_map(|row| row.get("id")?.as_u64());
        let written: std::collections::HashSet<u64> = ids.collect();
        let add = |body: &mut String, row: &Value| -> Result<(), Error> {
            let row = more::without_text(row);
            let code = emit(std::slice::from_ref(&row), self.multi).map_err(Error::Encode)?;
            body.push_str(code.strip_prefix(&header).unwrap_or(&code));
            Ok(())
        };
        for (done, (id, _)) in self.design.iter().enumerate() {
            if id.is_some_and(|id| written.contains(&id)) {
                // The rows added for a step, such as a box's sketch, come just before it.
                for row in ready.by_ref() {
                    add(&mut body, row)?;
                    if row.get("id").and_then(Value::as_u64) == *id {
                        break;
                    }
                }
            }
            body.push_str(&format!(
                "dutchman_done = {}\ndutchman_mark = dutchman_marked({})\n",
                done + 1,
                self.states()
            ));
        }
        for row in ready {
            add(&mut body, row)?;
        }
        // The bodies' own ending is indented already, and only its success half is wanted.
        let mut success = "";
        if self.stop.is_none() {
            // SolidCraft's count of bodies says how many solids there are to be. Without it,
            // each body has to be one solid.
            let solids = match finished {
                Some(finished) => {
                    format!("dutchman_solids({}, {})\n", self.made(), finished.bodies)
                }
                None => format!("dutchman_solids({}, None)\n", self.made()),
            };
            body.push_str(&solids);
            if let Some(finished) = finished {
                body.push_str(&format!(
                    "dutchman_volume({}, {})\n",
                    self.made(),
                    finished.volume_mm3
                ));
            }
            if self.multi {
                success = bodies::FINISH
                    .split_once("except Exception")
                    .map_or("", |(success, _)| success);
            } else if finished.is_some() {
                body.push_str(COMPARE);
            } else {
                body.push_str(VALID);
            }
        }

        // Each set of functions wraps `rebuild` and `rebuild_bodies` of those before it, so
        // the order is fixed, and each is added once.
        if self.ready.iter().any(|row| row.get("ends").is_some()) {
            script.push_str(ends::PRELUDE);
        }
        if shells::needed(&self.ready) || threads::needed(&self.ready) {
            script.push_str(shells::PRELUDE);
        }
        script.push_str(&repeats::prelude(&self.ready, finished).map_err(Error::Encode)?);
        if threads::needed(&self.ready) {
            script.push_str(threads::PRELUDE);
        }
        script.push_str(PRELUDE);
        // The functions of `kinds` use those of `more`.
        let new_kinds = self.ready.iter().any(kinds::marked);
        let more = new_kinds || self.ready.iter().any(more::called);
        if self.multi {
            script.push_str(bodies::PRELUDE);
            if more || self.ready.iter().any(wholes::needs_bodies) {
                script.push_str(wholes::PRELUDE);
            }
            script.push_str("fallback_label = ");
            script.push_str(&generate::quoted(name)?);
            script.push('\n');
        } else {
            crate::open_body(script, name)?;
        }
        if blends::used_by(&self.ready) {
            script.push_str(blends::MACRO);
        }
        if places::used_by(&self.ready) {
            script.push_str(places::PRELUDE);
        }
        if more {
            script.push_str(more::PRELUDE);
            if self.multi {
                script.push_str(more::BODIES);
            }
        }
        if new_kinds {
            script.push_str(kinds::PRELUDE);
            if self.multi {
                script.push_str(kinds::BODIES);
            }
        }
        // Last, so that it sees the step as every set of functions before it made it.
        if parameters::used_by(&self.ready) {
            script.push_str(parameters::INSTALL);
        }
        script.push_str(&more::embedded(&self.ready)?);
        let steps: Vec<&str> = self.design.iter().map(|(_, name)| name.as_str()).collect();
        script.push_str("dutchman_steps = ");
        script.push_str(&generate::data(&json!(steps))?);
        script.push_str("\ndutchman_done = 0\ndutchman_failed = None\ntry:\n");
        let start = format!(
            "{header}dutchman_mark = dutchman_marked({})\n",
            self.states()
        );
        for line in start.lines().chain(body.lines()) {
            script.push_str("    ");
            script.push_str(line);
            script.push('\n');
        }
        script.push_str(success);
        script.push_str("except Exception as error:\n    dutchman_failed = str(error)\n");
        script.push_str("    if dutchman_done < len(dutchman_steps):\n");
        script.push_str(&format!(
            "        dutchman_undo(dutchman_mark, {})\n",
            self.states()
        ));
        let stop = match &self.stop {
            Some(stop) => generate::data(&json!([stop.name, stop.reason]))?,
            None => "None".to_owned(),
        };
        script.push_str(if self.stop.is_some() {
            "if True:\n    "
        } else {
            "if dutchman_failed is not None:\n    "
        });
        if finished.is_some() {
            script.push_str("visible(original, True)\n    selected = original\n    fallback = ");
        }
        script.push_str("dutchman_unfinished(");
        script.push_str(self.made());
        script.push_str(&format!(
            ", dutchman_steps, dutchman_done, {}, {stop}, dutchman_failed, {})\n",
            total(features),
            if finished.is_some() { "True" } else { "False" },
        ));
        Ok(())
    }

    /// The bodies the macro has made.
    fn made(&self) -> &'static str {
        if self.multi {
            "[s['body'] for s in states]"
        } else {
            "[body]"
        }
    }

    /// The list of bodies the macro keeps, when it keeps several.
    fn states(&self) -> &'static str {
        if self.multi {
            "states"
        } else {
            "[]"
        }
    }
}

const VALID: &str = r#"doc.recompute()
if body.Shape.isNull() or not body.Shape.isValid():
    raise RuntimeError('Rebuilt body has no valid shape')
"#;

const COMPARE: &str = r#"doc.recompute()
if body.Shape.isNull() or not body.Shape.isValid():
    raise RuntimeError('Rebuilt body has no valid shape')
compare_original(body.Shape, original.Shape)
visible(original, False)
selected = body
"#;

const PRELUDE: &str = r#"
def dutchman_solids(made, expected):
    # FreeCAD can leave separate lumps in one body where SolidCraft counts another number.
    doc.recompute()
    counts = [len(body.Shape.Solids) for body in made]
    if expected is None and any(count != 1 for count in counts):
        raise RuntimeError('A body of separate lumps cannot be checked without a finished shape')
    if expected is not None and sum(counts) != expected:
        raise RuntimeError('Rebuilt %d solids where SolidCraft has %d bodies' % (sum(counts), expected))

def dutchman_volume(made, expected):
    # A boolean that fails can find no difference between two shapes that differ, so the
    # volume SolidCraft measured is compared too.
    volume = sum(solid.Volume for body in made for solid in body.Shape.Solids)
    if abs(volume - expected) > max(abs(expected), 1.0) * 1e-6:
        raise RuntimeError('Rebuilt volume %.9g differs from the %.9g that SolidCraft measured' % (volume, expected))

def dutchman_marked(states):
    tips = [(obj, obj.Tip) for obj in doc.Objects if obj.TypeId == 'PartDesign::Body']
    return set(obj.Name for obj in doc.Objects), tips, [(state, dict(state)) for state in states]

def dutchman_undo(mark, states):
    # Takes away what a failed step left, so the history ends with the last step that worked.
    kept, tips, bodies = mark
    # A step on whole bodies may have dropped or replaced one before it failed.
    for state, saved in bodies:
        state.update(saved)
    states[:] = [state for state, _ in bodies]
    for name in reversed([obj.Name for obj in doc.Objects if obj.Name not in kept]):
        if doc.getObject(name) is not None:
            doc.removeObject(name)
    for body, tip in tips:
        body.Tip = tip
        if tip:
            visible(tip, True)
    for state in states:
        state['tip'] = state['body'].Tip
    doc.recompute()

def dutchman_unfinished(made, steps, done, total, stop, failed, finished):
    group = doc.addObject('App::DocumentObjectGroup', 'UnfinishedHistory')
    group.Label = 'Unfinished history (not the part)'
    attach(group)
    for body in made:
        body.Label = body.Label + ' (unfinished, not the part)'
        group.addObject(body)
        visible(body, False)
    visible(group, False)
    if failed is not None and done < len(steps):
        stop = (steps[done], failed)
    if stop is not None:
        message = 'Rebuild stopped at step "%s": %s.' % (stop[0], stop[1].rstrip('.'))
    else:
        message = 'Every step ran, but the result is not accepted: %s.' % failed.rstrip('.')
    message += ' Rebuilt %d of %d steps; the part is NOT fully rebuilt.' % (done, total)
    if finished:
        message += ' The visible part is the finished shape; the unfinished history is hidden.'
    else:
        message += ' There is no finished shape: the document holds only the unfinished history, hidden, which is not the part.'
    App.Console.PrintWarning(message + '\n')
    return message

"#;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use dutchman_core::{Mode, Report};
    use dutchman_solidcraft::saved::{self, Finished};
    use serde_json::{json, Value};

    use crate::FreeCadWriter;

    fn block() -> Value {
        json!({"id": 1, "name": "Block", "type": "box", "corner": [0, 0, 0], "length": "10",
            "width": "10", "height": "10", "operation": "new_body"})
    }

    fn unknown(id: u64, name: &str) -> Value {
        json!({"id": id, "name": name, "type": "unheard_of"})
    }

    fn finished() -> Finished {
        Finished {
            step: "ISO-10303-21;".to_owned(),
            volume_mm3: 1.0,
            area_mm2: 6.0,
            bbox_mm: [[0.0; 3], [1.0; 3]],
            center_mm: [0.0; 3],
            bodies: 1,
            faces: 6,
            steps: Vec::new(),
        }
    }

    fn written(features: Value, finished: Option<&Finished>) -> (Option<String>, Report) {
        let design = json!({"format": "solidcraft/98", "name": "Block", "units": "mm",
            "params": [], "features": features});
        let design = saved::read(&serde_json::to_vec(&design).unwrap()).unwrap();
        let part = &design.parts[0];
        let mut out = Vec::new();
        let mut report = Report::default();
        let result = FreeCadWriter::new().write_history(
            "Block",
            &part.mapping,
            &part.parameters,
            finished,
            &mut out,
            &mut report,
        );
        let script = result
            .ok()
            .map(|()| String::from_utf8_lossy(&out).into_owned());
        (script, report)
    }

    #[test]
    fn the_steps_before_a_refused_one_are_kept_and_counted() {
        let rows = json!([block(), unknown(2, "Round"), unknown(3, "Later")]);
        let (script, report) = written(rows, Some(&finished()));
        let script = script.unwrap();
        assert!(script.contains("dutchman_done = 1\n"), "{script}");
        assert!(!script.contains("dutchman_done = 2\n"));
        assert!(!script.contains("compare_original(body.Shape"));
        assert!(script.contains("fallback = dutchman_unfinished([body]"));
        let outcome = report.outcome().unwrap();
        assert_eq!(outcome.mode, Mode::PartialHistory);
        let check = format!("{:?}", outcome.check);
        assert!(check.contains("Round"), "{check}");
        assert!(check.contains("rebuilt 1 of 3 steps"), "{check}");
        let reasons: Vec<_> = outcome.features.iter().map(|f| f.reason.clone()).collect();
        assert!(reasons[0].is_none());
        assert!(reasons[1].as_ref().unwrap().contains("not supported yet"));
        assert!(reasons[2].as_ref().unwrap().starts_with("not tried"));
    }

    #[test]
    fn a_partial_history_without_a_finished_shape_says_it_is_not_the_part() {
        let (script, report) = written(json!([block(), unknown(2, "Round")]), None);
        let script = script.unwrap();
        assert!(script.contains("dutchman_failed, False)"), "{script}");
        assert!(!script.contains("selected = original"));
        let check = format!("{:?}", report.outcome().unwrap().check);
        assert!(check.contains("not the part"), "{check}");
        assert!(written(json!([unknown(2, "Round"), block()]), None)
            .0
            .is_none());
    }

    #[test]
    fn a_corner_chamfer_is_written_with_the_functions_it_calls() {
        let corner = json!({"id": 2, "name": "Corner", "type": "vertex_chamfer",
            "distance": "2", "vertices": [[10, 10, 10]]});
        let (script, report) = written(json!([block(), corner]), Some(&finished()));
        let script = script.unwrap();
        assert!(script.contains("def kinds_vertex_chamfer("), "{script}");
        // Those functions use the helpers of `more`, which go first.
        assert!(script.find("def more_held(") < script.find("def kinds_keep("));
        assert!(script.contains("dutchman_done = 2\n"));
        assert_eq!(report.outcome().unwrap().mode, Mode::History);
    }

    #[test]
    fn a_design_written_whole_keeps_its_steps_too_and_is_compared() {
        let (script, report) = written(json!([block()]), Some(&finished()));
        let script = script.unwrap();
        assert!(script.contains("dutchman_done = 1\n"));
        assert!(script.contains("compare_original(body.Shape, original.Shape)"));
        // A failed boolean can find no difference, so the measured volume is compared too.
        assert!(script.contains("dutchman_volume([body], 1)\n"), "{script}");
        assert_eq!(report.outcome().unwrap().mode, Mode::History);
    }
}
