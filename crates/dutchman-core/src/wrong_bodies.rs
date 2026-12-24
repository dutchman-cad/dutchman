//! Bodies of a finished assembly that are not the ones its source has.

use crate::Report;

impl Report {
    /// Records how many bodies of the finished assembly differ from the original ones at their
    /// place, replacing an earlier check. The result is then partial, whatever the histories'
    /// own checks say.
    pub fn record_wrong_bodies(&mut self, count: usize) {
        self.wrong_bodies = count;
        self.refresh_check();
    }

    /// How many bodies of the finished assembly differ from the original ones.
    pub fn wrong_bodies(&self) -> usize {
        self.wrong_bodies
    }

    /// That bodies are wrong and what to do, when there are any.
    pub fn wrong_body_message(&self) -> Option<String> {
        let bodies = match self.wrong_bodies {
            0 => return None,
            1 => "1 body of the finished assembly is not the original one at its place".to_owned(),
            n => format!(
                "{n} bodies of the finished assembly are not the original ones at their place"
            ),
        };
        Some(format!(
            "{bodies}. Compare the assembly with the original before you edit it."
        ))
    }
}

#[cfg(test)]
mod tests {
    use crate::{Check, Mode, Outcome, Report};

    #[test]
    fn a_wrong_body_makes_a_verified_result_partial() {
        let mut report = Report::default();
        report.set_outcome(Outcome {
            mode: Mode::History,
            check: Check::Verified,
            features: Vec::new(),
        });
        report.record_wrong_bodies(8);
        let said = report.incomplete_message().unwrap();
        assert!(
            said.starts_with("8 bodies of the finished assembly are not"),
            "{said}"
        );
        assert_eq!(report.outcome().unwrap().check, Check::Partial(said));
        // A later check that finds none withdraws it.
        report.record_wrong_bodies(0);
        assert_eq!(report.incomplete_message(), None);
        assert_eq!(report.outcome().unwrap().check, Check::Verified);
    }

    #[test]
    fn a_part_that_joins_a_report_brings_its_wrong_bodies() {
        let mut part = Report::default();
        part.record_wrong_bodies(1);
        let mut whole = Report::default();
        whole.append(part);
        assert_eq!(whole.wrong_bodies(), 1);
        let said = whole.wrong_body_message().unwrap();
        assert!(
            said.starts_with("1 body of the finished assembly is not"),
            "{said}"
        );
    }
}
