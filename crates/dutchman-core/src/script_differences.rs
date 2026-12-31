//! What a design converted from a script leaves out of the script's shape, or builds another way.

use crate::Report;

/// The most statements the sentence names.
const NAMED: usize = 3;

impl Report {
    /// Records, in words, each statement of a script whose shape the design does not have. The
    /// result is then partial: SolidCraft can replay such a design, but it is not the script's.
    pub fn record_script_differences(&mut self, statements: Vec<String>) {
        self.script_differences = statements;
        self.refresh_check();
    }

    /// The statements of the script whose shape the design does not have.
    pub fn script_differences(&self) -> &[String] {
        &self.script_differences
    }

    /// That the design is not the script's shape and what to do, when that is so.
    pub fn script_difference_message(&self) -> Option<String> {
        let places = match self.script_differences.len() {
            0 => return None,
            1 => "1 place".to_owned(),
            n => format!("{n} places"),
        };
        let mut named: Vec<&str> = self
            .script_differences
            .iter()
            .take(NAMED)
            .map(|statement| statement.trim_end_matches('.'))
            .collect();
        let more = self.script_differences.len().saturating_sub(NAMED);
        let more = (more > 0).then(|| format!("{more} more under `losses`"));
        named.extend(more.as_deref());
        Some(format!(
            "The design differs from the script in {places}: {}. Compare it with the shape OpenSCAD builds before you use it.",
            named.join("; ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use crate::{Check, Mode, Outcome, Report};

    #[test]
    fn a_statement_built_another_way_makes_a_verified_result_partial() {
        let mut report = Report::default();
        report.set_outcome(Outcome {
            mode: Mode::History,
            check: Check::Verified,
            features: Vec::new(),
        });
        let statements = ["a is straight.", "b is left out", "c is round", "d is flat"];
        report.record_script_differences(statements.map(str::to_owned).to_vec());
        let said = report.incomplete_message().unwrap();
        assert_eq!(
            said,
            "The design differs from the script in 4 places: a is straight; b is left out; c is round; 1 more under `losses`. Compare it with the shape OpenSCAD builds before you use it."
        );
        assert_eq!(report.outcome().unwrap().check, Check::Partial(said));
        report.record_script_differences(Vec::new());
        assert_eq!(report.incomplete_message(), None);
        assert_eq!(report.outcome().unwrap().check, Check::Verified);
    }
}
