//! A design with several components, written as one SolidWorks macro.

use dutchman_core::{Error, Report, Severity};
use dutchman_solidcraft::saved::{Finished, SavedDesign, SavedPart};
use dutchman_solidworks::SolidWorksWriter;

use super::{measured_parts, only_sketches, whole, without_finished, DesignFile, Written};
use crate::ConvertOptions;

/// Whether a design needs an assembly: several components with solid steps, or one that
/// stands more than once. Any other design is one part's macro.
pub(super) fn needed(design: &SavedDesign) -> bool {
    match built(design).as_slice() {
        [] => false,
        [only] => only.placements.len() > 1,
        _ => true,
    }
}

/// The components a macro builds: those with solid steps that stand somewhere.
fn built(design: &SavedDesign) -> Vec<&SavedPart> {
    design
        .parts
        .iter()
        .filter(|part| !only_sketches(part) && !part.placements.is_empty())
        .collect()
}

/// Each component built as a part file of its own and placed in an assembly. Where that is not
/// possible, the design comes in as one finished shape.
pub(super) fn every_part(
    design: &SavedDesign,
    file: &DesignFile<'_>,
    options: &ConvertOptions,
    report: &mut Report,
) -> Result<Written, Error> {
    let parts = built(design);
    let (finished, shapes, unmeasured) = match measured_parts(&parts, file, options) {
        Ok((finished, shapes)) => (Some(finished), shapes, None),
        Err(why) => (None, vec![None; parts.len()], Some(why)),
    };
    // Without any finished shape to be had, the components are still built. With SolidCraft at
    // hand, parts that cannot be measured or do not add up are not trusted.
    let has_cli = dutchman_solidcraft::usable_cli(&options.verification()).is_ok();
    if let Some(why) = unmeasured.as_ref().filter(|_| has_cli) {
        report.push(
            Severity::Degraded,
            "components",
            format!("{why}, so the design comes in as one finished shape"),
        );
        return whole(design, file, options, None, report);
    }
    let pairs: Vec<(&SavedPart, Option<&Finished>)> = parts
        .iter()
        .zip(&shapes)
        .map(|(part, shape)| (*part, shape.as_ref()))
        .collect();
    let writer = SolidWorksWriter::new();
    let (mut script, mut own) = (Vec::new(), Report::default());
    if let Err(error) = writer.write_parts(
        &design.name,
        &pairs,
        finished.as_ref(),
        &mut script,
        &mut own,
    ) {
        report.push(Severity::Degraded, "components", error.to_string());
        return whole(design, file, options, None, report);
    }
    for part in &design.parts {
        let left = if only_sketches(part) {
            "a component that holds only sketches is not carried over; convert it with --part"
        } else if part.placements.is_empty() {
            "a component that is not placed in the design is not carried over"
        } else {
            continue;
        };
        report.push(Severity::Degraded, &part.name, left);
    }
    if let Some(why) = unmeasured {
        without_finished(report, &why);
    }
    if let Some(outcome) = own.outcome().cloned() {
        report.append(own);
        report.set_outcome(outcome);
    }
    let companions = dutchman_core::Writer::companion_files(&writer, &script)?;
    Ok(Written { script, companions })
}
