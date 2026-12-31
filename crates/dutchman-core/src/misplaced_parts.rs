//! Parts of a finished assembly that do not stand where their source says they do.

use crate::Report;

/// The most parts the sentence names.
const NAMED: usize = 3;

impl Report {
    /// Records the names of the parts whose place in the written design is not the one the file
    /// states for them. The result is then partial: the shapes are right, the assembly is not.
    pub fn record_misplaced_parts(&mut self, names: Vec<String>) {
        self.misplaced_parts = names;
        self.refresh_check();
    }

    /// The parts that do not stand where the file says, by the names the design gives them.
    pub fn misplaced_parts(&self) -> &[String] {
        &self.misplaced_parts
    }

    /// That parts stand in the wrong place and what to do, when there are any.
    pub fn misplaced_part_message(&self) -> Option<String> {
        let (parts, action) = match self.misplaced_parts.len() {
            0 => return None,
            1 => (
                "1 part is not where the file says it is".to_owned(),
                "Move it to its place before you use the assembly.",
            ),
            n => (
                format!("{n} parts are not where the file says they are"),
                "Move them to their places before you use the assembly.",
            ),
        };
        let mut named: Vec<String> = self
            .misplaced_parts
            .iter()
            .take(NAMED)
            .map(|name| format!("\"{name}\""))
            .collect();
        let more = self.misplaced_parts.len().saturating_sub(NAMED);
        if more > 0 {
            named.push(format!("and {more} more"));
        }
        Some(format!("{parts} ({}). {action}", named.join(", ")))
    }
}

#[cfg(test)]
mod tests {
    use crate::{Check, Mode, Outcome, Report};

    #[test]
    fn a_misplaced_part_makes_a_verified_result_partial() {
        let mut report = Report::default();
        let names = ["Door / Hinge", "Door / Pin", "Lid", "Post"];
        report.record_misplaced_parts(names.map(str::to_owned).to_vec());
        // The places are settled before the writer sets the outcome.
        report.set_outcome(Outcome {
            mode: Mode::History,
            check: Check::Verified,
            features: Vec::new(),
        });
        let said = report.incomplete_message().unwrap();
        assert_eq!(
            said,
            "4 parts are not where the file says they are (\"Door / Hinge\", \"Door / Pin\", \"Lid\", and 1 more). Move them to their places before you use the assembly."
        );
        assert_eq!(report.outcome().unwrap().check, Check::Partial(said));
        report.record_misplaced_parts(Vec::new());
        assert_eq!(report.incomplete_message(), None);
        assert_eq!(report.outcome().unwrap().check, Check::Verified);
    }

    #[test]
    fn a_part_that_joins_a_report_brings_its_misplaced_parts() {
        let mut part = Report::default();
        part.record_misplaced_parts(vec!["Lid".to_owned()]);
        let mut whole = Report::default();
        whole.append(part);
        assert_eq!(whole.misplaced_parts(), ["Lid"]);
    }
}
