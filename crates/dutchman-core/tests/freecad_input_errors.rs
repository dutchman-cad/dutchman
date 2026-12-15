//! Synthetic containers and document XML; the shape comes from the documented CC0 fixture.
#![cfg(feature = "freecad")]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::{Cursor, Read, Write};
use std::path::Path;

use dutchman_core::{read, Format, Report};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn refusal(bytes: &[u8]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example.FCStd");
    std::fs::write(&path, bytes).unwrap();
    read(Format::FreeCadDocument, &path, &mut Report::default())
        .unwrap_err()
        .to_string()
}

#[test]
fn freecad_input_without_a_zip_names_the_missing_container() {
    let message = refusal(b"This is a synthetic plain text file.");
    assert!(message.contains("ZIP"), "{message}");
    assert!(message.contains("FreeCAD"), "{message}");
    assert!(message.contains("save"), "{message}");
    assert!(!message.contains("malformed"), "{message}");
}

#[test]
fn freecad_input_without_document_xml_names_the_missing_member() {
    let message = refusal(&archive(&[(
        "notes.txt",
        b"Synthetic ZIP without a document",
    )]));
    assert!(message.contains("Document.xml"), "{message}");
    assert!(message.contains("missing"), "{message}");
    assert!(message.contains("save"), "{message}");
    assert!(!message.contains("malformed"), "{message}");
}

#[test]
fn freecad_input_with_a_missing_shape_keeps_the_present_shape() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/core_design_product.FCStd");
    let mut source = ZipArchive::new(std::fs::File::open(fixture).unwrap()).unwrap();
    let mut shape = Vec::new();
    source
        .by_name("Box.Shape.brp")
        .unwrap()
        .read_to_end(&mut shape)
        .unwrap();
    let document = br#"<?xml version="1.0"?>
<Document SchemaVersion="4" ProgramVersion="1.1" FileVersion="1">
<Objects Count="2">
<Object type="Part::Feature" name="Present"/>
<Object type="Part::Feature" name="Missing"/>
</Objects>
<ObjectData Count="2">
<Object name="Present"><Properties Count="1">
<Property name="Shape" type="Part::PropertyPartShape"><Part file="Present.brp"/></Property>
</Properties></Object>
<Object name="Missing"><Properties Count="1">
<Property name="Shape" type="Part::PropertyPartShape"><Part file="Missing.brp"/></Property>
</Properties></Object>
</ObjectData></Document>"#;
    let bytes = archive(&[("Document.xml", document), ("Present.brp", &shape)]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example.FCStd");
    std::fs::write(&path, bytes).unwrap();
    let mut report = Report::default();
    let model = read(Format::FreeCadDocument, &path, &mut report).unwrap();
    assert_eq!(model.ir.geometry.bodies.len(), 1);
    assert_eq!(model.ir.geometry.faces.len(), 6);
    assert!(
        report.losses().iter().any(|loss| {
            loss.detail.contains("Missing.brp") && loss.detail.to_lowercase().contains("missing")
        }),
        "{report:?}"
    );
}
