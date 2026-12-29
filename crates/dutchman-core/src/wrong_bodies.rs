//! Bodies of a finished assembly that are not the ones its source has.

use crate::Report;

/// The most bodies the sentence names.
const NAMED: usize = 3;

/// `names` in quotation marks, each once: the first few, and how many more there are.
pub fn quoted_names(names: &[String]) -> String {
    let mut once: Vec<&str> = Vec::new();
    for name in names {
        if !once.contains(&name.as_str()) {
            once.push(name);
        }
    }
    let more = once.len().saturating_sub(NAMED);
    let mut named: Vec<String> = once
        .iter()
        .take(NAMED)
        .map(|name| format!("\"{name}\""))
        .collect();
    if more > 0 {
        named.push(format!("and {more} more"));
    }
    named.join(", ")
}

impl Report {
    /// Records the names of the bodies of the finished assembly that differ from the original
    /// ones at their place, replacing an earlier check. The result is then partial, whatever the
    /// histories' own checks say.
    pub fn record_wrong_bodies(&mut self, names: Vec<String>) {
        self.wrong_bodies = names;
        self.refresh_check();
    }

    /// The bodies of the finished assembly that differ from the original ones, by name.
    pub fn wrong_bodies(&self) -> &[String] {
        &self.wrong_bodies
    }

    /// That bodies are wrong and what to do, when there are any.
    pub fn wrong_body_message(&self) -> Option<String> {
        let bodies = match self.wrong_bodies.len() {
            0 => return None,
            1 => "1 body of the finished assembly is not the original one at its place".to_owned(),
            n => format!(
                "{n} bodies of the finished assembly are not the original ones at their place"
            ),
        };
        Some(format!(
            "{bodies} ({}). Compare the assembly with the original before you edit it.",
            quoted_names(&self.wrong_bodies)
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
        let names = ["Wall", "Wall", "Lid", "Base", "Foot"];
        report.record_wrong_bodies(names.map(str::to_owned).to_vec());
        let said = report.incomplete_message().unwrap();
        assert!(
            said.starts_with("5 bodies of the finished assembly are not"),
            "{said}"
        );
        assert!(
            said.contains("(\"Wall\", \"Lid\", \"Base\", and 1 more)"),
            "{said}"
        );
        assert_eq!(report.outcome().unwrap().check, Check::Partial(said));
        // A later check that finds none withdraws it.
        report.record_wrong_bodies(Vec::new());
        assert_eq!(report.incomplete_message(), None);
        assert_eq!(report.outcome().unwrap().check, Check::Verified);
    }

    #[test]
    fn a_part_that_joins_a_report_brings_its_wrong_bodies() {
        let mut part = Report::default();
        part.record_wrong_bodies(vec!["Lid".to_owned()]);
        let mut whole = Report::default();
        whole.append(part);
        assert_eq!(whole.wrong_bodies(), ["Lid"]);
        let said = whole.wrong_body_message().unwrap();
        assert!(
            said.starts_with("1 body of the finished assembly is not"),
            "{said}"
        );
    }
}
