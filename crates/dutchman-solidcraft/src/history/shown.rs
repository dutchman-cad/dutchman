//! Steps that stay only when SolidCraft's replay up to them makes the bodies that the source
//! stores right after them.
//!
//! The finished check comes too late for such a step. It says nothing about a history that stops
//! later, and by then a stored body can no longer stand in for the step.

use std::time::Duration;

use dutchman_core::time::Instant;
use serde_json::Value;

use super::{infer, Context, History};

/// How many of these replays one history may take. Each holds every step up to the one it has to
/// show, so a history with many such steps would take much longer than its finished check.
const MAX_REPLAYS: usize = 4;

/// The time they may take together: a quarter of what one search over candidates gets.
const TIME: Duration = Duration::from_secs(infer::MEASURE_BUDGET.as_secs() / 4);

/// The replays made to show a step. A design is mapped several times, mostly with the same
/// steps, so each is kept with what it found. A kept one uses up the allowance as its first run
/// did: every mapping of the same steps ends the same.
#[derive(Default)]
pub(crate) struct Replays {
    known: Vec<Known>,
    asked: usize,
    spent: Duration,
}

struct Known {
    features: Vec<Value>,
    params: Vec<Value>,
    sheet_rules: Vec<Value>,
    found: Result<(), String>,
    took: Duration,
}

impl Replays {
    /// Gives the next mapping of a history the whole allowance.
    pub(crate) fn start(&mut self) {
        self.asked = 0;
        self.spent = Duration::ZERO;
    }

    /// What the replay `run` of `prefix` finds, unless it is known. `run` gets the time left.
    pub(crate) fn of(
        &mut self,
        prefix: &History,
        run: impl FnOnce(Duration) -> Result<(), String>,
    ) -> Result<(), String> {
        let left = TIME.saturating_sub(self.spent);
        if self.asked >= MAX_REPLAYS || left.is_zero() {
            return Err("the replays allowed for such steps of one history are used up".to_owned());
        }
        self.asked = self.asked.saturating_add(1);
        let known = self.known.iter().find(|known| {
            known.features == prefix.features
                && known.params == prefix.params
                && known.sheet_rules == prefix.sheet_rules
        });
        if let Some(known) = known {
            self.spent = self.spent.saturating_add(known.took);
            return known.found.clone();
        }
        let started = Instant::now();
        let found = run(left);
        let took = started.elapsed();
        self.spent = self.spent.saturating_add(took);
        self.known.push(Known {
            features: prefix.features.clone(),
            params: prefix.params.clone(),
            sheet_rules: prefix.sheet_rules.clone(),
            found: found.clone(),
            took,
        });
        found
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

/// Checks a split whose face pick the decoder assumed. The file has to store more bodies right
/// after it than right before it, or a split that cuts nothing would match them too.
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
    check.shows_step(&up_to(mapped, ctx, history, params), source)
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
    let shown = check.shows_step(&up_to(mapped, ctx, history, params), source);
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
                    _ => Ok(()),
                };
                let shown = replays.of(&step(n), |time| {
                    assert!(time <= TIME);
                    runs += 1;
                    found.clone()
                });
                assert_eq!(shown, found);
            }
            let past = replays.of(&step(99), |_| Ok(()));
            assert!(past.unwrap_err().contains("used up"));
        }
        assert_eq!(runs, MAX_REPLAYS);
        replays.start();
        replays.spent = TIME;
        assert!(replays.of(&step(98), |_| Ok(())).is_err());
    }

    #[test]
    fn a_kept_replay_uses_up_its_time_again() {
        let mut replays = Replays::default();
        assert_eq!(replays.of(&step(1), |_| Ok(())), Ok(()));
        replays.known[0].took = TIME;
        replays.start();
        assert_eq!(replays.of(&step(1), |_| Err("not run".to_owned())), Ok(()));
        assert!(replays.of(&step(2), |_| Ok(())).is_err());
    }
}
