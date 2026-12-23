//! Sketches made with FreeCAD's carbon copy. The documents are synthetic, made by
//! `fixtures/freecad-carbon-copy/carbon-copy.py`.
#![cfg(feature = "freecad")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::Path;

use dutchman_core::{design_history, read_bytes, Format, Model, Report, Severity};

const DOCUMENTS: [&str; 4] = ["parallel", "rotated", "construction", "closed"];

fn fixture(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/freecad-carbon-copy")
        .join(format!("{name}.FCStd"));
    std::fs::read(path).unwrap()
}

fn read(bytes: &[u8]) -> (Model, Report) {
    let mut report = Report::default();
    let model = read_bytes(
        Format::FreeCadDocument,
        Path::new("copy.FCStd"),
        bytes,
        &mut report,
    )
    .unwrap();
    (model, report)
}

/// The document with `from`, which `Document.xml` must hold, replaced by `to`.
fn edited(name: &str, from: &str, to: &str) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(Cursor::new(fixture(name))).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        let path = entry.name().unwrap().into_owned();
        if path == "Document.xml" {
            let text = String::from_utf8(data).unwrap();
            assert!(text.contains(from), "{from}");
            data = text.replace(from, to).into_bytes();
        }
        out.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap().into_inner()
}

/// The expression of each dimension of the sketch labeled `sketch`, by the dimension's name.
fn expressions(model: &Model, sketch: &str) -> BTreeMap<String, String> {
    design_history::parameters(&model.ir)
        .into_iter()
        .filter(|parameter| parameter.entry.feature.as_deref() == Some(sketch))
        .map(|parameter| (parameter.entry.name, parameter.entry.expression))
        .collect()
}

fn codes(report: &Report, subject: &str) -> Vec<String> {
    report
        .losses()
        .iter()
        .filter(|loss| loss.subject == subject)
        .filter_map(|loss| loss.code.clone())
        .filter(|code| code.starts_with("freecad/"))
        .collect()
}

#[test]
fn every_copied_dimension_follows_the_sketch_it_came_from() {
    for name in DOCUMENTS {
        let (model, mut report) = read(&fixture(name));
        // As an output that holds the parameters does.
        report.parameters_written();
        for (copy, source) in [("BossCopy", "Boss"), ("SlotCopy", "Slot")] {
            let copied: BTreeMap<_, _> = expressions(&model, copy)
                .into_iter()
                .filter(|(_, expression)| expression.starts_with(source))
                .collect();
            let expected: BTreeMap<_, _> = expressions(&model, source)
                .into_keys()
                .filter(|dimension| {
                    dimension == "Width"
                        || dimension == "Height"
                        || dimension.starts_with("Constraint")
                })
                .map(|dimension| (dimension.clone(), format!("{source}.{dimension}")))
                .collect();
            assert_eq!(expected.len(), 4, "{name}: {expected:?}");
            assert_eq!(copied, expected, "{name}");
            assert!(codes(&report, copy).is_empty(), "{name}: {report:?}");
        }
        // An empty list of external geometry or of expressions is no lost link.
        assert!(codes(&report, "Boss").is_empty(), "{name}: {report:?}");
        assert!(codes(&report, "XY_Plane").is_empty(), "{name}: {report:?}");
    }
}

#[test]
fn a_copy_follows_its_source_by_object_name_when_the_source_is_relabeled() {
    // The copy's expressions keep naming the object `Boss`, whatever its label is.
    let bytes = edited(
        "parallel",
        r#"<String value="Boss"/>"#,
        r#"<String value="Raised outline"/>"#,
    );
    let (model, mut report) = read(&bytes);
    // As an output that holds the parameters does.
    report.parameters_written();
    let rows = design_history::parameters(&model.ir);
    let copied = rows
        .iter()
        .find(|row| {
            row.entry.feature.as_deref() == Some("BossCopy") && row.entry.name == "Constraint11"
        })
        .unwrap();
    let [source] = copied.dependencies.as_slice() else {
        panic!("{copied:?}");
    };
    let source = rows.iter().find(|row| row.id == *source).unwrap();
    assert_eq!(source.entry.feature.as_deref(), Some("Raised outline"));
    assert_eq!(source.entry.name, "Constraint11");
    assert_eq!(copied.entry.expression, "Constraint11");
    assert!(codes(&report, "BossCopy").is_empty(), "{report:?}");
}

#[test]
fn a_dimension_that_cannot_follow_its_source_keeps_its_value_and_is_reported() {
    // No constraint is at position 99.
    let bytes = edited("parallel", "Boss.Constraints[10]", "Boss.Constraints[99]");
    let (model, report) = read(&bytes);
    let copied = expressions(&model, "BossCopy");
    assert_eq!(copied["Constraint11"], "Boss.Constraints[99]");
    assert_eq!(copied["Constraint12"], "Boss.Constraint12");
    let loss = report
        .losses()
        .iter()
        .find(|loss| loss.code.as_deref() == Some("freecad/sketch-copy"))
        .unwrap();
    assert_eq!(loss.severity, Severity::Degraded);
    assert_eq!(loss.subject, "BossCopy");
    assert!(
        loss.detail
            .contains("1 dimension copied from Boss keeps its saved value"),
        "{}",
        loss.detail
    );
}

#[test]
fn a_reference_whose_saved_value_differs_is_not_followed() {
    // `Boss.Constraints[11]` holds 6 mm, and the copy's own dimension was saved as 8 mm.
    let bytes = edited("parallel", "Boss.Constraints[10]", "Boss.Constraints[11]");
    let (model, report) = read(&bytes);
    assert_eq!(
        expressions(&model, "BossCopy")["Constraint11"],
        "Boss.Constraints[11]"
    );
    assert_eq!(
        codes(&report, "BossCopy"),
        ["freecad/expression-binding", "freecad/sketch-copy"]
    );
}

#[test]
fn a_copy_in_a_part_of_an_assembly_follows_its_source() {
    fn expressions(model: &Model, out: &mut Vec<String>) {
        if let Some(assembly) = &model.assembly {
            assembly
                .parts
                .iter()
                .for_each(|part| expressions(part, out));
            return;
        }
        out.extend(
            design_history::parameters(&model.ir)
                .into_iter()
                .map(|parameter| parameter.entry.expression),
        );
    }
    let (model, _) = read(&fixture("placed"));
    assert!(model.assembly.is_some());
    let mut found = Vec::new();
    expressions(&model, &mut found);
    // The unnamed dimensions of the copies are linked, so no list position is left.
    assert!(!found.is_empty());
    assert!(
        found.iter().all(|text| !text.contains("Constraints[")),
        "{found:?}"
    );
}

#[test]
fn a_part_with_no_copied_sketch_keeps_no_constraint_records() {
    fn kept(model: &Model) -> bool {
        if let Some(assembly) = &model.assembly {
            return assembly.parts.iter().any(kept);
        }
        model
            .ir
            .native
            .namespace("fcstdslice")
            .is_some_and(|native| native.arenas().get("objects").is_some())
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/freecad-external-geometry/placed.FCStd");
    let (model, _) = read(&std::fs::read(path).unwrap());
    assert!(model.assembly.is_some());
    assert!(!kept(&model));
    // The assembly of copies does keep them.
    let (model, _) = read(&fixture("placed"));
    assert!(kept(&model));
}

#[test]
fn the_json_view_links_copied_dimensions_too() {
    let (model, _) = read(&fixture("parallel"));
    let wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    let rows = wire["model"]["parameters"].as_array().unwrap();
    assert!(!rows.is_empty());
    assert!(
        rows.iter().all(|row| !row["expression"]
            .as_str()
            .unwrap_or_default()
            .contains("Constraints[")),
        "{rows:?}"
    );
}
