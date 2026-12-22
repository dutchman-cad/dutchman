//! Names and geometry are synthetic; the design is a synthetic one-sketch fixture.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::{Cursor, Read};
use std::path::Path;

use dutchman_core::{Format, Report, Writer};
use dutchman_solidcraft::{SolidCraftWriter, Verification};
use serde_json::{json, Value};

fn contains_string(value: &Value, wanted: &str) -> bool {
    match value {
        Value::String(text) => text == wanted,
        Value::Array(items) => items.iter().any(|item| contains_string(item, wanted)),
        Value::Object(fields) => fields.values().any(|item| contains_string(item, wanted)),
        _ => false,
    }
}

#[test]
fn unicode_names_survive_conversion_and_reports() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/design_sketch_constraints.f3d");
    for script in ["部品", "деталь", "قطعة", "🛠️👩‍🔧", "e\u{301}"] {
        let part = format!("Part {script}");
        let body = format!("Body {script}");
        let feature = format!("Feature {script}");
        let mut model =
            dutchman_core::read(Format::FusionArchive, &path, &mut Report::default()).unwrap();
        model.name = part.clone();
        let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
        wire["geometry"]["bodies"][0]["name"] = json!(body);
        wire["design"]["features"][0]["name"] = json!(feature);
        model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
        let writer = SolidCraftWriter::new().verification(Verification::Off);
        let mut report = Report::default();
        let mut bytes = Vec::new();
        writer.write(&model, &mut bytes, &mut report).unwrap();
        // Inspect the actual .sc container, including decoded JSON strings rather than
        // relying on an escaped serialization substring.
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut text = String::new();
        archive
            .by_name("document.json")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        let document: Value = serde_json::from_str(&text).unwrap();
        // The design keeps its sketch history, so it holds the feature and no imported body.
        for name in [&part, &feature] {
            assert!(
                contains_string(&document, name),
                "missing {name}: {document}"
            );
        }
        let mut parts = writer.verdicts(&model);
        for verdict in &mut parts {
            verdict.part = Some(part.clone());
        }
        let contents = dutchman::json::contents(
            &path,
            &report,
            &parts,
            &writer.resolved_version().to_string(),
            None,
        );
        let serialized = serde_json::to_string(&contents).unwrap();
        let restored: Value = serde_json::from_str(&serialized).unwrap();
        let lines = dutchman::json::contents_lines(&restored).join("\n");
        for name in [&part, &body, &feature] {
            assert!(contains_string(&restored, name), "missing {name}");
            assert!(lines.contains(name), "missing {name}: {lines}");
        }
    }
}
