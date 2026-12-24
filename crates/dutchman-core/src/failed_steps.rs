//! Steps of the finished design that SolidCraft can't rebuild.

use crate::Report;

/// The most steps the sentence names.
const NAMED: usize = 3;

/// A step in the written design that SolidCraft fails to rebuild when it opens the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedStep {
    /// The step's name in the written design.
    pub name: String,
    /// What SolidCraft says about it.
    pub reason: String,
}

impl FailedStep {
    /// The step and SolidCraft's reason, in words.
    pub fn message(&self) -> String {
        format!("\"{}\": {}", self.name, self.reason)
    }
}

impl Report {
    /// Records the steps SolidCraft can't rebuild in the finished design, replacing an earlier
    /// check. The result is then partial, whatever the history's own check says.
    pub fn record_failed_steps(&mut self, steps: Vec<FailedStep>) {
        self.failed_steps = steps;
        self.refresh_check();
    }

    /// The steps SolidCraft can't rebuild in the finished design.
    pub fn failed_steps(&self) -> &[FailedStep] {
        &self.failed_steps
    }

    /// Records whether SolidCraft shows no body at all in the finished design, though the source
    /// has some. It is said with what the geometry lacks, and the result is then partial.
    pub fn record_opens_empty(&mut self, empty: bool) {
        self.opens_empty = empty;
        self.refresh_check();
    }

    /// That the finished design opens empty, and why it may look right here, when it does.
    pub(crate) fn opens_empty_message(&self) -> Option<String> {
        self.opens_empty.then(|| {
            "The written design opens without any body in SolidCraft. A computer that opened it \
             before can still show the bodies, but another one doesn't: use a STEP file for \
             this design instead."
                .to_owned()
        })
    }

    /// What is wrong with those steps and what to do, when there are any.
    pub fn failed_step_message(&self) -> Option<String> {
        let count = self.failed_steps.len();
        let steps = match count {
            0 => return None,
            1 => "1 step in the written design doesn't rebuild".to_owned(),
            n => format!("{n} steps in the written design don't rebuild"),
        };
        let mut named: Vec<String> = self
            .failed_steps
            .iter()
            .take(NAMED)
            .map(FailedStep::message)
            .collect();
        match count.saturating_sub(NAMED) {
            0 => {}
            n => named.push(format!("and {n} more")),
        }
        Some(format!(
            "{steps} in SolidCraft, so the shape can be missing or wrong there ({}). Repair or \
             suppress {} in SolidCraft.",
            named.join("; "),
            if count == 1 { "the step" } else { "the steps" }
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::FailedStep;
    use crate::{Check, Mode, Outcome, Report};

    fn step(name: &str) -> FailedStep {
        FailedStep {
            name: name.to_owned(),
            reason: "no face there".to_owned(),
        }
    }

    #[test]
    fn a_failed_step_makes_a_verified_result_partial() {
        let mut report = Report::default();
        report.set_outcome(Outcome {
            mode: Mode::History,
            check: Check::Verified,
            features: Vec::new(),
        });
        assert_eq!(report.failed_step_message(), None);
        report.record_failed_steps(vec![step("Offset1")]);
        let said = report.incomplete_message().unwrap();
        assert!(
            said.starts_with("1 step in the written design doesn't rebuild"),
            "{said}"
        );
        assert!(said.contains("\"Offset1\": no face there"), "{said}");
        // The time to check has no part in how the design is built.
        assert!(
            said.ends_with("Repair or suppress the step in SolidCraft."),
            "{said}"
        );
        assert_eq!(report.outcome().unwrap().check, Check::Partial(said));
        // A later check that finds none withdraws it.
        report.record_failed_steps(Vec::new());
        assert_eq!(report.incomplete_message(), None);
        assert_eq!(report.outcome().unwrap().check, Check::Verified);
    }

    #[test]
    fn a_design_that_opens_empty_says_so_first() {
        let mut report = Report::default();
        report.set_outcome(Outcome {
            mode: Mode::Import,
            check: Check::Verified,
            features: Vec::new(),
        });
        report.record_failed_steps(vec![step("Base1")]);
        report.record_opens_empty(true);
        let said = report.incomplete_message().unwrap();
        assert!(
            said.starts_with("The written design opens without any body"),
            "{said}"
        );
        assert!(said.contains("\"Base1\": no face there"), "{said}");
        // Also when no step failed.
        report.record_failed_steps(Vec::new());
        assert!(matches!(report.outcome().unwrap().check, Check::Partial(_)));
        // A report that takes this one in still says so.
        let mut whole = Report::default();
        whole.append(report.clone());
        let said = whole.incomplete_message().unwrap();
        assert!(said.contains("opens without any body"), "{said}");
        report.record_opens_empty(false);
        assert_eq!(report.incomplete_message(), None);
    }

    #[test]
    fn a_check_revised_after_writing_outlasts_what_is_recorded_later() {
        let mut report = Report::default();
        report.set_outcome(Outcome {
            mode: Mode::History,
            check: Check::Verified,
            features: Vec::new(),
        });
        let revised = Check::Partial("a step was removed".to_owned());
        report.revise_check(|_| revised.clone());
        assert_eq!(report.outcome().unwrap().check, revised);
        report.record_failed_steps(vec![step("Offset1")]);
        report.record_failed_steps(Vec::new());
        assert_eq!(report.outcome().unwrap().check, revised);
    }

    #[test]
    fn many_failed_steps_are_counted_and_the_first_are_named() {
        let mut report = Report::default();
        report.record_failed_steps((1..=5).map(|n| step(&format!("Step {n}"))).collect());
        let said = report.failed_step_message().unwrap();
        assert!(
            said.starts_with("5 steps in the written design don't rebuild"),
            "{said}"
        );
        assert!(
            said.contains("\"Step 3\"") && !said.contains("\"Step 4\""),
            "{said}"
        );
        assert!(said.contains("and 2 more"), "{said}");
    }
}
