//! A design with several components, written as one Fusion script.

use dutchman_core::{Error, Report, Severity};
use dutchman_fusion::FusionWriter;
use dutchman_solidcraft::saved::{self, Finished, SavedDesign, SavedPart};

use super::{measured_parts, only_sketches, whole, without_finished, DesignFile};
use crate::ConvertOptions;

/// Each component built by itself and placed where the design has it. When that cannot be
/// shown to make what the design holds, the whole finished shape comes in instead.
pub(super) fn every_part(
    design: &SavedDesign,
    file: &DesignFile<'_>,
    options: &ConvertOptions,
    report: &mut Report,
) -> Result<Vec<u8>, Error> {
    let (parts, left): (Vec<&SavedPart>, Vec<&SavedPart>) = design.parts.iter().partition(|part| {
        // A part whose placements cannot be read stays, so that the tree refuses it.
        !only_sketches(part) && (!part.placements.is_empty() || part.mapping.features.is_err())
    });
    for part in left {
        report.push(
            Severity::Degraded,
            &part.name,
            if only_sketches(part) {
                "a component that holds only sketches is not carried over; convert it with --part"
            } else {
                "a component that is not placed in the design is not carried over"
            },
        );
    }
    if parts.is_empty() {
        return whole(design, file, options, None, report).map(|written| written.script);
    }
    let measured = measured_parts(&parts, file, options);
    let (finished, shapes, unmeasured) = match measured {
        Ok((finished, shapes)) => (Some(finished), shapes, None),
        Err(why) => (None, vec![None; parts.len()], Some(why)),
    };
    // Without any finished shape to be had, the components are still built. With SolidCraft at
    // hand, parts that cannot be measured or do not add up are not trusted.
    let has_cli = dutchman_solidcraft::usable_cli(&options.verification()).is_ok();
    if unmeasured.is_none() || !has_cli {
        let numbers: Vec<u64> = parts.iter().map(|part| part.component).collect();
        let pairs: Vec<(&SavedPart, Option<&Finished>)> = parts
            .iter()
            .zip(&shapes)
            .map(|(part, shape)| (*part, shape.as_ref()))
            .collect();
        let mut script = Vec::new();
        let mut own = Report::default();
        let written = saved::tree(file.bytes, &numbers).and_then(|tree| {
            FusionWriter::new().write_parts(
                &design.name,
                &pairs,
                &tree,
                finished.as_ref(),
                &mut script,
                &mut own,
            )
        });
        match written {
            Ok(()) => {
                if let Some(why) = unmeasured {
                    without_finished(report, &why);
                }
                if let Some(outcome) = own.outcome().cloned() {
                    report.append(own);
                    report.set_outcome(outcome);
                }
                return Ok(script);
            }
            Err(error) => {
                report.push(Severity::Degraded, "components", error.to_string());
            }
        }
    } else if let Some(why) = unmeasured {
        report.push(
            Severity::Degraded,
            "components",
            format!("{why}, so the design comes in as one finished shape"),
        );
    }
    whole(design, file, options, None, report).map(|written| written.script)
}
