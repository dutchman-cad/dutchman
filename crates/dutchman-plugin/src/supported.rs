//! Formats admitted by the importer, independent of features unified by native tests.
use dutchman_core::Format;

pub fn supports(format: Format) -> bool {
    matches!(
        format,
        Format::FusionArchive
            | Format::FusionMultiDocument
            | Format::InventorPart
            | Format::InventorAssembly
            | Format::SolidWorksPart
            | Format::SolidWorksAssembly
            | Format::SolidEdgePart
            | Format::SolidEdgeSheetMetal
            | Format::SolidEdgeAssembly
            | Format::FreeCadDocument
            | Format::OnshapeBundle
    )
}
