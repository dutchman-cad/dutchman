//! Name the parts that an assembly gives a shape of its own, which the part's file does not have.
use crate::report::MissingGeometry;
use crate::Report;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

/// cadmpeg's loss for one such component, or for a whole assembly when none can be named.
pub(crate) const NOT_TRANSFERRED: &str = "sldprt/assembly.flexible-part-shape-not-transferred";

/// Records each part that `losses` call flexible as incomplete: it comes over with the shape of
/// its own file.
pub(crate) fn record(ir: &CadIr, losses: &[LossNote], report: &mut Report) {
    for loss in losses {
        if loss.code.to_string() != NOT_TRANSFERRED {
            continue;
        }
        let id = loss.provenance.as_ref().and_then(|at| at.tag.as_deref());
        let occurrence = id.and_then(|id| {
            ir.model
                .occurrences
                .iter()
                .find(|occurrence| occurrence.id.as_str() == id)
        });
        let held_in = ir
            .model
            .product_definitions
            .iter()
            .filter(|definition| {
                occurrence.is_some_and(|occurrence| definition.occurrences.contains(&occurrence.id))
            })
            .map(|definition| definition.id.to_string())
            .collect();
        report.record_missing_geometry(MissingGeometry {
            name: occurrence
                .and_then(|occurrence| occurrence.name.as_ref())
                .map(ToString::to_string)
                .unwrap_or_default(),
            flexible_part: true,
            held_in,
            ..MissingGeometry::default()
        });
    }
}
