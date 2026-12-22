#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::{Cursor, Write};

use serde_json::{json, Value};

use super::*;

/// A named parameter: name, value, and the unit cadmpeg read from its expression.
type Named<'a> = (&'a str, &'a str, Option<&'a str>);

fn parameters(named: &[Named<'_>]) -> Vec<Parameter> {
    named
        .iter()
        .map(|&(name, value, unit)| Parameter {
            name: name.to_owned(),
            value: value.to_owned(),
            unit: unit.map(str::to_owned),
        })
        .collect()
}

fn source(start: u64) -> Source {
    Source {
        member: "Toolpath/Iron.Document/theIronDoc.irondoc".to_owned(),
        start,
    }
}

fn design_tool(id: &str, start: u64, kind: &str, named: &[Named<'_>]) -> Tool {
    Tool {
        id: id.to_owned(),
        number: Some("5".to_owned()),
        tool_type: Some(kind.to_owned()),
        vendor: None,
        product: None,
        parameters: parameters(named),
        holder: Vec::new(),
        source: source(start),
    }
}

fn operation(tool: &str, start: u64, rpm: &str, feed: &str) -> Operation {
    Operation {
        tool: Some(tool.to_owned()),
        name: Some("Face".to_owned()),
        parameters: parameters(&[
            ("tool_spindleSpeed", rpm, Some("rpm")),
            ("tool_feedCutting", feed, Some("mm/min")),
        ]),
        source: source(start),
    }
}

const METRIC: &[Named<'static>] = &[
    ("tool.unit", "millimeters", None),
    ("tool_description", "EM 6", None),
    ("tool_diameter", "6", Some("mm")),
    ("tool_fluteLength", "16", Some("mm")),
    ("tool_bodyLength", "22", Some("mm")),
    ("tool_shaftDiameter", "6", Some("mm")),
    ("tool_numberOfFlutes", "3", None),
    ("tool_spindleSpeed", "12000", Some("rpm")),
    ("tool_feedCutting", "1080", Some("mm/min")),
];

fn text(design: &Design) -> Value {
    serde_json::from_str(design.converted.text.as_deref().unwrap()).unwrap()
}

fn codes(design: &Design) -> Vec<&str> {
    design
        .converted
        .report
        .losses()
        .iter()
        .filter_map(|l| l.code.as_deref())
        .collect()
}

fn built(tools: Vec<Tool>, operations: Vec<Operation>) -> Design {
    build(tools, operations, 1, 1, &Report::default())
}

#[test]
fn a_design_tool_is_written_as_the_same_library_tool_would_be() {
    let design = built(vec![design_tool("a", 1, "flat end mill", METRIC)], vec![]);
    assert!(design.nothing.is_none());
    let library = super::super::convert(&Contents {
        tools: vec![(
            String::new(),
            json!({
                "type": "flat end mill", "unit": "millimeters", "description": "EM 6",
                "geometry": {"DC": 6, "LCF": 16, "LB": 22, "SFDM": 6, "NOF": 3},
                "post-process": {"number": 5},
                "start-values": {"presets": [{"name": "tool", "n": 12000, "v_f": 1080}]}
            }),
        )],
        holders: 0,
    });
    let library: Value = serde_json::from_str(&library.text.unwrap()).unwrap();
    assert_eq!(text(&design), library);
}

#[test]
fn an_inch_tool_keeps_its_sizes_from_the_millimeter_values() {
    let design = built(
        vec![design_tool(
            "a",
            1,
            "flat end mill",
            &[
                ("tool.unit", "inches", None),
                ("tool_diameter", "6.35", Some("mm")),
                ("tool_fluteLength", "19.05", Some("mm")),
                ("tool_spindleSpeed", "10000", Some("rpm")),
                ("tool_feedCutting", "1016", Some("mm/min")),
            ],
        )],
        vec![],
    );
    let tool = &text(&design)["tools"][0];
    assert_eq!(tool["name"], "flat end mill 1/4\" (design tool 1)");
    assert_eq!(tool["definition"]["diameter"], 6.35);
    assert_eq!(tool["definition"]["flute_len"], 19.05);
    assert_eq!(tool["definition"]["feed"], 1016.0);
    assert!(codes(&design).contains(&"camtools/design.not-read"));
    assert!(!codes(&design).contains(&"camtools/design.unit-assumed"));
}

#[test]
fn attribute_values_are_read_in_the_tools_unit() {
    let design = built(
        vec![design_tool(
            "a",
            1,
            "flat end mill",
            &[
                ("tool.unit", "inches", None),
                ("body.diameter", "0.5", None),
                ("body.flute-length", "1", None),
                ("body.overall-length", "3", None),
                ("body.number-of-flutes", "4", None),
            ],
        )],
        vec![],
    );
    let definition = &text(&design)["tools"][0]["definition"];
    assert_eq!(definition["diameter"], 12.7);
    assert_eq!(definition["flute_len"], 25.4);
    assert_eq!(definition["shank_len"], 50.8);
    assert_eq!(definition["flutes"], 4);
}

#[test]
fn the_same_tool_stored_twice_is_written_once() {
    let design = built(
        vec![
            design_tool("a", 1, "flat end mill", METRIC),
            design_tool("b", 2, "flat end mill", METRIC),
        ],
        vec![],
    );
    assert_eq!(design.converted.tools_read, 1);
    assert_eq!(design.converted.tools_written, 1);
    assert!(codes(&design).contains(&"camtools/design.duplicate-tools"));
}

#[test]
fn a_tool_without_cutting_data_takes_its_first_operations() {
    let without: Vec<_> = METRIC
        .iter()
        .copied()
        .filter(|(name, _, _)| !matches!(*name, "tool_spindleSpeed" | "tool_feedCutting"))
        .collect();
    let design = built(
        vec![design_tool("a", 1, "flat end mill", &without)],
        vec![
            operation("a", 20, "8000", "600"),
            operation("a", 10, "9000", "700"),
        ],
    );
    let definition = &text(&design)["tools"][0]["definition"];
    assert_eq!(definition["rpm"], 9000.0);
    assert_eq!(definition["feed"], 700.0);
    assert!(codes(&design).contains(&"camtools/design.cutting-data-from-operations"));
}

#[test]
fn each_way_of_having_no_tools_says_which_it_is() {
    let none = build(vec![], vec![], 0, 0, &Report::default());
    assert!(none.nothing.as_deref().unwrap().contains("no CAM data"));

    let unread = build(
        vec![],
        vec![operation("a", 1, "1", "1")],
        1,
        0,
        &Report::default(),
    );
    assert!(unread
        .nothing
        .unwrap()
        .contains("has CAM data (setups: 1; operations: 1)"));

    let mut decode = Report::default();
    decode.push_coded(
        Severity::Degraded,
        "f3d/cam.document-unreadable",
        "f3d/cam.document-unreadable",
        "CAM document could not be opened",
    );
    let damaged = build(vec![], vec![], 0, 0, &decode);
    assert!(codes(&damaged).contains(&"f3d/cam.document-unreadable"));
    assert!(damaged.nothing.as_deref().unwrap().contains("has CAM data"));

    let refused = built(vec![design_tool("a", 1, "reamer", METRIC)], vec![]);
    assert!(refused.converted.text.is_none());
    assert!(refused
        .nothing
        .as_deref()
        .unwrap()
        .contains("none of the 1 tools"));
    assert!(codes(&refused).contains(&"camtools/tool.not-represented"));
}

/// The generated unit cube with one CAM document added.
fn cube_with_cam(folder: &Path, xml: &str) -> std::path::PathBuf {
    let bytes = include_bytes!("../../../tests/fixtures/generated_unit_cube.f3d").to_vec();
    let mut archive = zip::ZipWriter::new_append(Cursor::new(bytes)).unwrap();
    archive
        .start_file(
            "Toolpath/Iron.Document/theIronDoc.irondoc",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
    archive.write_all(xml.as_bytes()).unwrap();
    let path = folder.join("cube.f3d");
    std::fs::write(&path, archive.finish().unwrap().into_inner()).unwrap();
    path
}

#[test]
fn the_tools_of_a_decoded_design_are_converted() {
    let folder = tempfile::tempdir().unwrap();
    let path = cube_with_cam(
        folder.path(),
        r#"<document><model><tool id="t1" type="flat end mill" unit="millimeters"><nc number="7"/><body diameter="8" number-of-flutes="4" flute-length="18" body-length="32"/></tool><object id="s" displayName="Setup1" strategy="setup"/><object id="o" parent="s" strategy="face" toolId="t1"><Parameters><Parameter name="tool_spindleSpeed" value="9000" expression="9000rpm"/><Parameter name="tool_feedCutting" value="800" expression="800mmpm"/></Parameters></object></model></document>"#,
    );
    let design = convert_design_path(&path).unwrap();
    assert!(design.nothing.is_none(), "{:?}", design.nothing);
    let definition = &text(&design)["tools"][0]["definition"];
    assert_eq!(definition["kind"], "end_mill");
    assert_eq!(definition["diameter"], 8.0);
    assert_eq!(definition["flute_len"], 18.0);
    assert_eq!(definition["shank_len"], 14.0);
    assert_eq!(definition["rpm"], 9000.0);
    assert_eq!(definition["feed"], 800.0);
    assert_eq!(definition["notes"], "Fusion tool number 7");
}

#[test]
fn a_decoded_design_without_cam_data_says_so() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("cube.f3d");
    std::fs::write(
        &path,
        include_bytes!("../../../tests/fixtures/generated_unit_cube.f3d"),
    )
    .unwrap();
    let design = convert_design_path(&path).unwrap();
    assert!(design.nothing.as_deref().unwrap().contains("no CAM data"));
}
