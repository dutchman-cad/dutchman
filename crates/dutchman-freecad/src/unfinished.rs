//! A saved design with a step the macro cannot rebuild: the steps before it stay as an editable
//! history, and the finished shape is the part.
//!
//! [`crate::prefix`] does this for decoded models. Its macro is not used here: it takes one body,
//! leaves a failed step's objects in the history, does not name the step, and compares a history
//! that ran to its end, which a cut-short one must never be.
//!
//! Without a finished shape, the history is still written, because the steps are worth having. It
//! is hidden and labeled as not the part, so the document shows nothing that could be taken for
//! the part.

use dutchman_core::{Check, Error, FeatureOutcome, FeatureStatus, Mode};
use serde_json::{json, Value};

use crate::{bodies, generate, saved};

/// The step kinds whose designs keep the plain macro when every step can be written. A design
/// with any other kind may stop while the macro runs, such as at a face that is not found, so it
/// gets the macro that keeps the steps before that stop.
const PLAIN: &[&str] = &[
    "sketch", "box", "cylinder", "extrude", "revolve", "loft", "sweep", "hole", "pattern",
    "sphere", "torus", "coil",
];

/// The first step that cannot be written, and why.
struct Stop {
    name: String,
    reason: String,
}

/// A history as far as the macro can write it.
pub(crate) struct History {
    /// The rows of the steps to rebuild, as the macro takes them.
    ready: Vec<Value>,
    /// The macro's code for those rows.
    pub(crate) code: String,
    /// Whether they make several bodies.
    pub(crate) multi: bool,
    /// The ids of the design's own steps among `ready`, which the rows added for them lack.
    own: Vec<u64>,
    /// How many of the design's steps are written.
    kept: usize,
    /// Whether any of them is more than a sketch.
    pub(crate) has_feature: bool,
    stop: Option<Stop>,
    stepwise: bool,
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
    if rows.iter().all(|row| kind_of(row) == "sketch") {
        return Err("the part has no feature to rebuild".to_owned());
    }
    let build = |count: usize| -> Result<History, String> {
        let rows = rows.get(..count).unwrap_or(rows);
        let ready = prepare(rows)?;
        let multi = ready
            .iter()
            .filter(|row| row.get("operation").and_then(Value::as_str) == Some("new_body"))
            .count()
            > 1;
        let code = emit(&ready, multi)?;
        Ok(History {
            own: rows
                .iter()
                .filter_map(|row| row.get("id").and_then(Value::as_u64))
                .collect(),
            has_feature: rows.iter().any(|row| kind_of(row) != "sketch"),
            stepwise: rows.iter().any(|row| !PLAIN.contains(&kind_of(row))),
            kept: rows.len(),
            stop: None,
            ready,
            code,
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
    history.stepwise = true;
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

    /// Whether the macro keeps the steps before a stop, and so is written by [`Self::write`].
    pub(crate) fn stepwise(&self) -> bool {
        self.stepwise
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
        let kept = self.kept;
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
        finished: bool,
    ) -> Result<(), Error> {
        let header = emit(&[], self.multi).map_err(Error::Encode)?;
        let mut steps = Vec::new();
        let mut body = String::new();
        for row in &self.ready {
            let code = emit(std::slice::from_ref(row), self.multi).map_err(Error::Encode)?;
            body.push_str(code.strip_prefix(&header).unwrap_or(&code));
            let id = row.get("id").and_then(Value::as_u64);
            if id.is_some_and(|id| self.own.contains(&id)) {
                steps.push(row.get("name").and_then(Value::as_str).unwrap_or("feature"));
                body.push_str(&format!(
                    "dutchman_done = {}\ndutchman_mark = dutchman_marked()\n",
                    steps.len()
                ));
            }
        }
        // The bodies' own ending is indented already, and only its success half is wanted.
        let mut success = "";
        if self.stop.is_none() {
            if self.multi {
                success = bodies::FINISH
                    .split_once("except Exception")
                    .map_or("", |(success, _)| success);
            } else if finished {
                body.push_str(COMPARE);
            } else {
                body.push_str(VALID);
            }
        }

        script.push_str(PRELUDE);
        if self.multi {
            script.push_str(bodies::PRELUDE);
            script.push_str("fallback_label = ");
            script.push_str(&generate::quoted(name)?);
            script.push('\n');
        } else {
            crate::open_body(script, name)?;
        }
        script.push_str("dutchman_steps = ");
        script.push_str(&generate::data(&json!(steps))?);
        script.push_str("\ndutchman_done = 0\ndutchman_failed = None\ntry:\n");
        let start = format!("{header}dutchman_mark = dutchman_marked()\n");
        for line in start.lines().chain(body.lines()) {
            script.push_str("    ");
            script.push_str(line);
            script.push('\n');
        }
        script.push_str(success);
        script.push_str("except Exception as error:\n    dutchman_failed = str(error)\n");
        script.push_str("    if dutchman_done < len(dutchman_steps):\n");
        script.push_str(if self.multi {
            "        dutchman_undo(dutchman_mark, states)\n"
        } else {
            "        dutchman_undo(dutchman_mark, [])\n"
        });
        let stop = match &self.stop {
            Some(stop) => generate::data(&json!([stop.name, stop.reason]))?,
            None => "None".to_owned(),
        };
        script.push_str(if self.stop.is_some() {
            "if True:\n    "
        } else {
            "if dutchman_failed is not None:\n    "
        });
        if finished {
            script.push_str("visible(original, True)\n    selected = original\n    fallback = ");
        }
        script.push_str("dutchman_unfinished(");
        script.push_str(if self.multi {
            "[s['body'] for s in states]"
        } else {
            "[body]"
        });
        script.push_str(&format!(
            ", dutchman_steps, dutchman_done, {}, {stop}, dutchman_failed, {})\n",
            total(features),
            if finished { "True" } else { "False" },
        ));
        Ok(())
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
def dutchman_marked():
    tips = [(obj, obj.Tip) for obj in doc.Objects if obj.TypeId == 'PartDesign::Body']
    return set(obj.Name for obj in doc.Objects), tips

def dutchman_undo(mark, states):
    # Takes away what a failed step left, so the history ends with the last step that worked.
    kept, tips = mark
    states[:] = [state for state in states if state['body'].Name in kept]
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
        assert!(written(json!([unknown(1, "Round"), block()]), None)
            .0
            .is_none());
    }

    #[test]
    fn a_design_that_can_be_written_whole_keeps_the_plain_macro() {
        let (script, report) = written(json!([block()]), Some(&finished()));
        let script = script.unwrap();
        assert!(!script.contains("dutchman_marked"));
        assert!(script.contains("compare_original(body.Shape, original.Shape)"));
        assert_eq!(report.outcome().unwrap().mode, Mode::History);
    }
}
