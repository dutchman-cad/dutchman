//! A design written without any body although its source has something that makes one.

use crate::Report;

/// The most causes the sentence names.
const NAMED: usize = 3;

/// Something in the source that makes a body, in a design that was written without one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoSolidCause {
    /// A step that is switched off in the source.
    SwitchedOff(String),
    /// A step that was not converted, so it can make a body.
    NotConverted(String),
    /// Solids that the source stores and whose shape was not read.
    StoredSolids(usize),
    /// Something else that was not read, in the words of the report.
    Unread(String),
}

impl NoSolidCause {
    /// The cause in words, to follow "because" or a colon.
    pub fn words(&self) -> String {
        match self {
            Self::SwitchedOff(step) => format!("step \"{step}\" is switched off in the source"),
            Self::NotConverted(step) => format!("step \"{step}\" isn't converted"),
            Self::StoredSolids(1) => "the shape of 1 stored solid can't be read".to_owned(),
            Self::StoredSolids(n) => format!("the shapes of {n} stored solids can't be read"),
            Self::Unread(what) => format!("part of the source was not read ({what})"),
        }
    }
}

impl Report {
    /// Records why the written design has no body although the source has something that makes
    /// one. It is said with what the geometry lacks, and the result is then partial.
    pub fn record_no_solid(&mut self, causes: Vec<NoSolidCause>) {
        self.no_solid = causes;
        self.refresh_check();
    }

    /// Why the written design has no body, when its source has something that makes one.
    pub(crate) fn no_solid_message(&self) -> Option<String> {
        if self.no_solid.is_empty() {
            return None;
        }
        let mut said: Vec<String> = self
            .no_solid
            .iter()
            .take(NAMED)
            .map(NoSolidCause::words)
            .collect();
        match self.no_solid.len().saturating_sub(NAMED) {
            0 => {}
            n => said.push(format!("and {n} more")),
        }
        Some(format!(
            "The written design has no solid, only sketches: {}. Check the design in its source \
             program.",
            said.join("; ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::NoSolidCause;
    use crate::{Check, Mode, Outcome, Report};

    #[test]
    fn a_design_without_its_solid_is_never_verified() {
        let mut report = Report::default();
        report.record_no_solid(vec![
            NoSolidCause::SwitchedOff("Block".to_owned()),
            NoSolidCause::StoredSolids(2),
            NoSolidCause::Unread("a record is damaged".to_owned()),
        ]);
        report.set_outcome(Outcome {
            mode: Mode::History,
            check: Check::Verified,
            features: Vec::new(),
        });
        let said = report.missing_geometry_message().unwrap();
        assert!(said.contains("\"Block\" is switched off"), "{said}");
        assert!(said.contains("2 stored solids"), "{said}");
        assert!(said.contains("not read (a record is damaged)"), "{said}");
        assert_eq!(report.outcome().unwrap().check, Check::Partial(said));
        report.record_no_solid(Vec::new());
        assert_eq!(report.outcome().unwrap().check, Check::Verified);
    }
}
