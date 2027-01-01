//! Steps that stay only when SolidCraft's replay up to them makes the bodies that the source
//! stores right after them.
//!
//! The finished check comes too late for such a step. It says nothing about a history that stops
//! later, and by then a stored body can no longer stand in for the step.

use serde_json::Value;

use super::{infer, Context, History};
use crate::verify::states::Fewer;

/// How many of these replays one mapping of a history may take. Each holds every step up to the
/// one it has to show, so a history with many such steps would take much longer than its finished
/// check. They have no time limit: what is kept may not depend on how fast a computer is.
const MAX_REPLAYS: usize = 4;

/// The replays made to show a step. A design is mapped several times, mostly with the same
/// steps, so each is kept with what it found. A kept one uses up the allowance as its first run
/// did: every mapping of the same steps ends the same.
#[derive(Default)]
pub(crate) struct Replays {
    known: Vec<Known>,
    asked: usize,
}

struct Known {
    step: String,
    features: Vec<Value>,
    params: Vec<Value>,
    sheet_rules: Vec<Value>,
    found: Result<Fewer, String>,
}

impl Replays {
    /// Gives the next mapping of a history the whole allowance.
    pub(crate) fn start(&mut self) {
        self.asked = 0;
    }

    /// What the replay `run` of `prefix` finds about its last step, the source feature `step`,
    /// unless it is known.
    pub(crate) fn of(
        &mut self,
        prefix: &History,
        step: &str,
        run: impl FnOnce() -> Result<Fewer, String>,
    ) -> Result<Fewer, String> {
        if self.asked >= MAX_REPLAYS {
            return Err("the replays allowed for such steps of one history are used up".to_owned());
        }
        self.asked = self.asked.saturating_add(1);
        let known = self.known.iter().find(|known| {
            known.step == step
                && known.features == prefix.features
                && known.params == prefix.params
                && known.sheet_rules == prefix.sheet_rules
        });
        if let Some(known) = known {
            return known.found.clone();
        }
        let found = run();
        self.known.push(Known {
            step: step.to_owned(),
            features: prefix.features.clone(),
            params: prefix.params.clone(),
            sheet_rules: prefix.sheet_rules.clone(),
            found: found.clone(),
        });
        found
    }

    /// Shows the step `step` at the end of `prefix`, which repeats steps of `before`, the history
    /// right before it. `run` replays one of the two and compares it with the shape stored there;
    /// it is told whether that is `before`.
    ///
    /// SolidCraft can hold the free-form faces of an earlier step in fewer pieces than the source
    /// does. But a repeated step that does more than the source's copy can also take such a face
    /// away. So fewer are right only where just as many were missing before the step.
    pub(crate) fn copies(
        &mut self,
        prefix: &History,
        before: &History,
        step: &str,
        run: impl Fn(&History, bool) -> Result<Fewer, String>,
    ) -> Result<(), String> {
        let fewer = self.of(prefix, step, || run(prefix, false))?;
        if fewer.is_empty() {
            return Ok(());
        }
        let why = match self.of(before, step, || run(before, true)) {
            Ok(earlier) if earlier == fewer => return Ok(()),
            Ok(_) => "the difference is another one right before the step".to_owned(),
            Err(why) => format!("the shape right before the step does not explain that: {why}"),
        };
        Err(format!(
            "the replay has fewer free-form faces than the design stores, and {why}"
        ))
    }
}

/// The history up to the step `mapped`, with the features written along with it.
fn up_to(mapped: &Value, ctx: &Context, history: &History, params: &[Value]) -> History {
    let mut written = history.clone();
    for row in ctx.extra.iter().chain([mapped]) {
        let mut row = row.clone();
        let name = ctx.unique_name(&row, written.features.iter());
        if let Some(fields) = row.as_object_mut() {
            fields.insert("name".to_owned(), Value::String(name));
        }
        written.features.push(row);
    }
    infer::replayable(written, ctx, params)
}

/// Whether the file stores more bodies right after a split than right before it. A split that
/// cuts nothing would match a state that lacks it, and one that keeps a single piece leaves no
/// count to tell the two apart.
pub(super) fn cuts(feature: &Value, ctx: &Context) -> Result<(), String> {
    let source = feature.get("id").and_then(Value::as_str);
    let source = source.ok_or("it has no id")?;
    let states = ctx
        .states()
        .ok_or("the file stores no shapes around the step")?;
    if states.rests_on_assumed(source) {
        return Err(
            "a shape stored beside the step is only assumed to be the one there".to_owned(),
        );
    }
    // The counts need a state right before the step. The shapes also take an earlier one that
    // only sketches follow, but not of a model too large to read whole.
    let (before, after) = match states.body_counts(source) {
        Some(counts) => counts,
        None => {
            let (before, after) = states.shapes_around(source)?;
            let count = |shape: &Value| {
                let bodies = shape.get("bodies").and_then(Value::as_array);
                bodies.map_or(0, Vec::len)
            };
            (count(&before), count(&after))
        }
    };
    if after <= before {
        return Err("the shapes stored around the step do not show that it cuts a body".to_owned());
    }
    Ok(())
}

/// Checks a split whose face pick the decoder assumed, once [`cuts`] has found nothing against
/// it.
pub(super) fn split(
    feature: &Value,
    mapped: &Value,
    ctx: &Context,
    history: &History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) -> Result<(), String> {
    let source = feature.get("id").and_then(Value::as_str);
    let source = source.ok_or("it has no id")?;
    check.shows_step(&up_to(mapped, ctx, history, params), source, None)
}

/// Checks a pattern of faces whose copies were taken for copies of the steps that made them.
/// Nothing to do for any other step.
pub(super) fn pattern(
    feature: &Value,
    mapped: &Value,
    ctx: &Context,
    history: &History,
    params: &[Value],
    check: &mut infer::Check<'_>,
) -> Result<(), String> {
    let needed = super::operation(feature).pointer("/pattern/needs_replay");
    if needed != Some(&Value::Bool(true)) {
        return Ok(());
    }
    let source = feature.get("id").and_then(Value::as_str);
    let source = source.ok_or("it has no id")?;
    if check.assumes_match() {
        check.assumed_step(source);
        return Ok(());
    }
    let before = infer::replayable(history.clone(), ctx, params);
    let shown = check.shows_step(&up_to(mapped, ctx, history, params), source, Some(&before));
    shown.map_err(|why| {
        format!(
            "patterns of faces are supported only where SolidCraft's replay shows the same bodies \
             as the design stores after them, and {why}"
        )
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use serde_json::json;

    fn step(n: usize) -> History {
        History {
            features: vec![json!({"id": n})],
            ..History::default()
        }
    }

    #[test]
    fn each_mapping_takes_the_same_replays_and_none_past_the_allowance() {
        let mut replays = Replays::default();
        let mut runs = 0;
        for _ in 0..2 {
            replays.start();
            for n in 0..MAX_REPLAYS {
                let found = match n {
                    0 => Err("another body".to_owned()),
                    _ => Ok(Fewer::new()),
                };
                let shown = replays.of(&step(n), "step", || {
                    runs += 1;
                    found.clone()
                });
                assert_eq!(shown, found);
            }
            let past = replays.of(&step(99), "step", || Ok(Fewer::new()));
            assert!(past.unwrap_err().contains("used up"));
        }
        assert_eq!(runs, MAX_REPLAYS);
    }

    #[test]
    fn a_replay_answers_only_for_the_step_it_was_made_for() {
        let mut replays = Replays::default();
        let same = || Ok(Fewer::new());
        assert_eq!(replays.of(&step(1), "one", same), same());
        assert_eq!(
            replays.of(&step(1), "one", || Err("run".to_owned())),
            same()
        );
        assert!(replays
            .of(&step(1), "two", || Err("run".to_owned()))
            .is_err());
    }

    #[test]
    fn fewer_free_form_faces_need_a_replay_of_the_steps_before() {
        let fewer = |count: u64| Fewer::from([("body".to_owned(), count)]);
        // What the replay of the step and the one before it find, and how many are run.
        let run = |replays: &mut Replays, after: Fewer, before: Result<Fewer, String>| {
            let runs = std::cell::Cell::new(0);
            let shown = replays.copies(&step(2), &step(1), "step", |history, earlier| {
                runs.set(runs.get() + 1);
                assert_eq!(history.features, step(if earlier { 1 } else { 2 }).features);
                if earlier {
                    before.clone()
                } else {
                    Ok(after.clone())
                }
            });
            (shown, runs.get())
        };
        let fresh = |after, before| run(&mut Replays::default(), after, before);
        // As many faces on both sides need no second replay.
        let unasked = || Err("not asked".to_owned());
        assert_eq!(fresh(Fewer::new(), unasked()), (Ok(()), 1));
        assert_eq!(fresh(fewer(2), Ok(fewer(2))), (Ok(()), 2));
        let other = Fewer::from([("other".to_owned(), 2)]);
        for before in [Ok(Fewer::new()), Ok(fewer(1)), Ok(other), unasked()] {
            let (shown, runs) = fresh(fewer(2), before);
            assert!(shown.unwrap_err().contains("fewer free-form faces"));
            assert_eq!(runs, 2);
        }
        // Both count against the allowance.
        let mut replays = Replays::default();
        for n in 1..MAX_REPLAYS {
            assert!(replays
                .of(&step(10 + n), "step", || Ok(Fewer::new()))
                .is_ok());
        }
        let (shown, runs) = run(&mut replays, fewer(2), Ok(fewer(2)));
        assert!(shown.unwrap_err().contains("used up"));
        assert_eq!(runs, 1);
    }
}
