//! Steps of the finished design that the last check didn't reach.

use crate::Report;

/// What stopped the check of the finished design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckLimit {
    /// The time allowed for the check ran out.
    Time,
    /// The computer had too little memory to go on.
    Memory,
    /// Anything else, which the report's `verification/incomplete` loss names.
    Other,
}

impl CheckLimit {
    /// Its name in a JSON report.
    pub fn id(self) -> &'static str {
        match self {
            Self::Time => "time",
            Self::Memory => "memory",
            Self::Other => "other",
        }
    }

    fn words(self) -> &'static str {
        match self {
            Self::Time => "time limit",
            Self::Memory => "memory limit",
            Self::Other => "the check stopped early",
        }
    }
}

/// How much of the finished design was written without a check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UncheckedSteps {
    /// The steps that weren't checked.
    pub count: usize,
    /// All steps the design was written with.
    pub total: usize,
    pub limit: CheckLimit,
}

impl Report {
    /// Records that the check of the finished design stopped before its end, or withdraws it.
    pub fn record_unchecked_steps(&mut self, steps: Option<UncheckedSteps>) {
        self.unchecked_steps = steps;
    }

    /// What the check of the finished design didn't reach, when it stopped early.
    pub fn unchecked_steps(&self) -> Option<UncheckedSteps> {
        self.unchecked_steps
    }

    /// The same in words. It is no fault of the design, so the result isn't partial for it.
    pub fn unchecked_step_message(&self) -> Option<String> {
        let UncheckedSteps {
            count,
            total,
            limit,
        } = self.unchecked_steps?;
        let limit = limit.words();
        Some(if total == 0 {
            format!("The finished design was not checked: {limit}.")
        } else {
            let steps = if total == 1 { "step" } else { "steps" };
            format!("{count} of {total} {steps} not checked: {limit}.")
        })
    }

    /// Adds what another report's check didn't reach.
    pub(crate) fn add_unchecked_steps(&mut self, other: &Self) {
        let Some(more) = other.unchecked_steps else {
            return;
        };
        self.unchecked_steps = Some(match self.unchecked_steps {
            None => more,
            Some(known) => UncheckedSteps {
                count: known.count.saturating_add(more.count),
                total: known.total.saturating_add(more.total),
                ..known
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{CheckLimit, UncheckedSteps};
    use crate::Report;

    #[test]
    fn a_check_that_stopped_early_is_said_plainly_and_is_not_a_partial_result() {
        let mut report = Report::default();
        assert_eq!(report.unchecked_step_message(), None);
        for (count, total, limit, said) in [
            (
                37,
                120,
                CheckLimit::Time,
                "37 of 120 steps not checked: time limit.",
            ),
            (
                1,
                1,
                CheckLimit::Memory,
                "1 of 1 step not checked: memory limit.",
            ),
            (
                0,
                0,
                CheckLimit::Time,
                "The finished design was not checked: time limit.",
            ),
        ] {
            report.record_unchecked_steps(Some(UncheckedSteps {
                count,
                total,
                limit,
            }));
            assert_eq!(report.unchecked_step_message().as_deref(), Some(said));
            assert_eq!(report.incomplete_message(), None);
        }
    }
}
