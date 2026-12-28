//! The placements read from the synthetic SolidWorks assembly `placed_cubes.sldasm`.

#![allow(clippy::unwrap_used)]

use std::path::Path;

use dutchman_core::{read, Format, Report, Severity};

/// The file holds four references to the cube part: two placed, one suppressed and one mirrored.
/// cadmpeg states the suppressed instance (with its placement), and omits the mirrored one. A
/// suppressed SolidWorks component has no geometry in the assembly, so only the two placed ones
/// are placed: a hidden third would add its volume and faces to the written design.
#[cfg(feature = "solidworks")]
#[test]
fn placed_cubes_places_the_two_unsuppressed_cubes_only() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/placed_cubes.sldasm");
    let mut report = Report::default();
    let model = read(Format::SolidWorksAssembly, &path, &mut report).unwrap();
    let assembly = model.assembly.unwrap();
    assert_eq!(assembly.completeness().placed, 2);
    let placed: Vec<_> = assembly
        .placements
        .iter()
        .map(|placement| (placement.name.as_deref().unwrap_or(""), placement.hidden))
        .collect();
    assert_eq!(placed, [("First-1", false), ("Second-1", false)]);
    assert!(report.losses().iter().any(|loss| {
        loss.severity == Severity::Dropped
            && loss.subject == "occurrence \"Suppressed-1\""
            && loss.detail.contains("suppressed")
    }));
    assert!(!report
        .losses()
        .iter()
        .any(|loss| loss.subject == "suppressed components"));
}

/// A flexible part comes over with the shape of its own file, so it is named as incomplete. The
/// other cube is the same part, and nothing is said of it.
#[cfg(feature = "solidworks")]
#[test]
fn a_flexible_part_is_named_and_the_design_is_incomplete() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let read = |name: &str| {
        let mut report = Report::default();
        let model = read(
            Format::SolidWorksAssembly,
            &fixtures.join(name),
            &mut report,
        )
        .unwrap();
        assert_eq!(model.assembly.unwrap().completeness().placed, 2);
        report
    };

    let report = read("flexible_cubes.sldasm");
    let missing: Vec<_> = report.missing_geometry().collect();
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(missing[0].flexible_part);
    assert_eq!(missing[0].name, "Second-1");
    let message = report.incomplete_message().unwrap();
    assert!(
        message.contains("\"Second-1\" is a flexible part"),
        "{message}"
    );

    let report = read("placed_cubes.sldasm");
    assert_eq!(report.missing_geometry().count(), 0);
}
