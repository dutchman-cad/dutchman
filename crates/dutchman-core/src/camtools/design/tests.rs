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
            native_xml: String::new(),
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
    with_parameters(
        tool,
        start,
        &[
            ("tool_spindleSpeed", rpm, Some("rpm")),
            ("tool_feedCutting", feed, Some("mm/min")),
        ],
    )
}

fn with_parameters(tool: &str, start: u64, named: &[Named<'_>]) -> Operation {
    Operation {
        tool: Some(tool.to_owned()),
        name: Some(format!("Face{start}")),
        parameters: parameters(named),
        source: source(start),
    }
}

/// [`METRIC`] without the names given.
fn without(names: &[&str]) -> Vec<Named<'static>> {
    METRIC
        .iter()
        .copied()
        .filter(|(name, _, _)| !names.contains(name))
        .collect()
}

fn detail<'a>(design: &'a Design, code: &str) -> &'a str {
    design
        .converted
        .report
        .losses()
        .iter()
        .find(|l| l.code.as_deref() == Some(code))
        .map(|l| l.detail.as_str())
        .unwrap()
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
    let bare = without(&["tool_spindleSpeed", "tool_feedCutting"]);
    let design = built(
        vec![design_tool("a", 1, "flat end mill", &bare)],
        vec![
            operation("a", 20, "8000", "600"),
            operation("a", 10, "9000", "700"),
        ],
    );
    let definition = &text(&design)["tools"][0]["definition"];
    assert_eq!(definition["rpm"], 9000.0);
    assert_eq!(definition["feed"], 700.0);
    assert!(codes(&design).contains(&"camtools/design.cutting-data-from-operations"));
    let differ = detail(&design, "camtools/design.operations-differ");
    assert!(differ.contains("9000 rpm, feed 700 mm/min"), "{differ}");
    assert!(differ.contains("Face10"), "{differ}");
}

#[test]
fn partial_cutting_data_neither_blocks_nor_becomes_a_cutting_feed() {
    let mut own = without(&["tool_feedCutting"]);
    own.push(("tool_feedPlunge", "200", Some("mm/min")));
    let tools = || vec![design_tool("a", 1, "flat end mill", &own)];

    let design = built(tools(), vec![operation("a", 10, "9000", "700")]);
    let definition = &text(&design)["tools"][0]["definition"];
    assert_eq!(definition["rpm"], 9000.0);
    assert_eq!(definition["feed"], 700.0);

    let design = built(tools(), vec![]);
    let definition = &text(&design)["tools"][0]["definition"];
    assert_eq!(definition["feed"], 100.0);
    assert!(codes(&design).contains(&"camtools/design.cutting-data-incomplete"));
}

#[test]
fn a_feed_without_a_unit_needs_a_tool_fed_per_minute() {
    let bare = without(&["tool_spindleSpeed", "tool_feedCutting"]);
    let unstated = [
        ("tool_spindleSpeed", "9000", None),
        ("tool_feedCutting", "700", None),
        ("tool_feedRamp", "300", None),
    ];
    let design = built(
        vec![design_tool("a", 1, "flat end mill", &bare)],
        vec![with_parameters("a", 10, &unstated)],
    );
    assert_eq!(text(&design)["tools"][0]["definition"]["feed"], 100.0);
    assert!(codes(&design).contains(&"camtools/design.cutting-data-incomplete"));

    let mut stated = bare;
    stated.push(("motion.feed-mode", "per-minute", None));
    let design = built(
        vec![design_tool("a", 1, "flat end mill", &stated)],
        vec![with_parameters("a", 10, &unstated)],
    );
    assert_eq!(text(&design)["tools"][0]["definition"]["feed"], 700.0);
    assert!(detail(&design, "camtools/tool.field-not-carried").contains("cutting.tool_feedRamp"));
}

#[test]
fn an_inch_tools_feed_is_converted_once() {
    let design = built(
        vec![design_tool(
            "a",
            1,
            "flat end mill",
            &[
                ("tool.unit", "inches", None),
                ("body.diameter", "0.25", None),
                ("body.flute-length", "0.75", None),
                ("motion.feed-mode", "per-minute", None),
            ],
        )],
        vec![with_parameters(
            "a",
            10,
            &[
                ("tool_spindleSpeed", "10000", None),
                ("tool_feedCutting", "1016", None),
            ],
        )],
    );
    let definition = &text(&design)["tools"][0]["definition"];
    assert_eq!(definition["diameter"], 6.35);
    assert_eq!(definition["feed"], 1016.0);
}

#[test]
fn a_tool_that_needs_an_unconfirmed_size_is_not_written() {
    for (kind, word) in [
        ("chamfer mill", "taper angle"),
        ("drill", "point angle"),
        ("thread mill", "thread profile angle"),
        ("turning grooving", "blade width"),
        ("tap right hand", "thread pitch"),
    ] {
        let mut named = METRIC.to_vec();
        named.push(("tool_taperAngle", "45", None));
        named.push(("tool_tipAngle", "118", None));
        named.push(("tool_grooveWidth", "2", Some("mm")));
        named.push(("body.thread-pitch", "1", None));
        let design = built(vec![design_tool("a", 1, kind, &named)], vec![]);
        assert!(design.converted.text.is_none(), "{kind}");
        assert_eq!(design.converted.tools_read, 1);
        let why = detail(&design, "camtools/design.tool-not-written");
        assert!(why.contains(word), "{why}");
    }
}

#[test]
fn a_tap_with_a_stated_pitch_feeds_by_it() {
    let mut named = without(&["tool_feedCutting"]);
    named.push(("tool_threadPitch", "1", Some("mm")));
    let design = built(vec![design_tool("a", 1, "tap right hand", &named)], vec![]);
    assert_eq!(text(&design)["tools"][0]["definition"]["feed"], 12000.0);
}

#[test]
fn a_holders_value_does_not_replace_the_cutters() {
    let mut tool = design_tool("a", 1, "flat end mill", METRIC);
    tool.parameters
        .extend(parameters(&[("tool_shaftDiameter", "40", Some("mm"))]));
    tool.holder = parameters(&[("tool_shaftDiameter", "40", Some("mm"))]);
    let design = built(vec![tool], vec![]);
    assert_eq!(text(&design)["tools"][0]["definition"]["shank_d"], 6.0);
}

#[test]
fn operations_of_a_second_copy_count() {
    let bare = without(&["tool_spindleSpeed", "tool_feedCutting"]);
    let design = built(
        vec![
            design_tool("a", 1, "flat end mill", &bare),
            design_tool("b", 2, "flat end mill", &bare),
        ],
        vec![operation("b", 10, "9000", "700")],
    );
    assert_eq!(text(&design)["tools"][0]["definition"]["feed"], 700.0);
    assert!(codes(&design).contains(&"camtools/design.cutting-data-from-operations"));
    assert!(codes(&design).contains(&"camtools/design.duplicate-tools"));
}

#[test]
fn a_repeated_tool_id_leaves_its_operations_unused() {
    let mut named = without(&["tool_spindleSpeed", "tool_feedCutting"]);
    named.push(("tool.id", "t", None));
    let mut other = without(&["tool_spindleSpeed", "tool_feedCutting", "tool_description"]);
    other.push(("tool.id", "t", None));
    other.push(("tool_description", "Another", None));
    let design = built(
        vec![
            design_tool("a", 1, "flat end mill", &named),
            design_tool("b", 2, "flat end mill", &other),
        ],
        vec![operation("b", 10, "9000", "700")],
    );
    assert_eq!(text(&design)["tools"][1]["definition"]["feed"], 100.0);
    assert!(codes(&design).contains(&"camtools/design.ambiguous-operations"));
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
        r#"<document><model><tool id="t1" type="flat end mill" unit="millimeters"><nc number="7"/><body diameter="8" number-of-flutes="4" flute-length="18" body-length="32"/><motion feed-mode="per-minute"/></tool><object id="s" displayName="Setup1" strategy="setup"/><object id="o" parent="s" strategy="face" toolId="t1"><Parameters><Parameter name="tool_spindleSpeed" value="9000" expression="9000rpm"/><Parameter name="tool_feedCutting" value="800" expression="800mmpm"/></Parameters></object></model></document>"#,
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

/// The unit cube placing `leaf`, as cadmpeg's public F3Z test recipe writes an archive (also
/// used by `tests/all/archive_parallel.rs`).
fn placing(folder: &Path, leaf: &[u8]) -> std::path::PathBuf {
    let cube = include_bytes!("../../../tests/fixtures/generated_unit_cube.f3d");
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut root = zip::ZipWriter::new_append(Cursor::new(cube.to_vec())).unwrap();
    root.start_file("RedirectionsStream.dat", stored).unwrap();
    root.write_all(br#"{"name":"RedirectionsStream","schema-version":0,"designs":[{"file-version":1,"targetFileName":"Root.f3d","displayName":"root","lineageUrn":"urn:x:lineage:Root","versionUrn":"urn:x:file:Root?version=1"},{"file-version":1,"targetFileName":"Leaf.f3d","displayName":"c0","lineageUrn":"urn:x:lineage:K0","versionUrn":"urn:x:file:K0?version=1"}],"references":[{"from":"Root.f3d","relativePath":"Leaf.f3d","type":"XREF","properties":[{"neutronRole":{"value":"aaaabbbb-cccc-dddd-eeee-000000000000","dataType":"STRING"}},{"neutronData":{"value":"aaaabbbb-cccc-dddd-eeee-000000000000","dataType":"STRING"}}]}]}"#)
        .unwrap();
    let root = root.finish().unwrap().into_inner();
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("Root.f3d", root.as_slice()),
        ("Leaf.f3d", leaf),
        ("Manifest.json", br#"{"root":"Root.f3d"}"#.as_slice()),
        ("DesignDescription.json", b"{}".as_slice()),
    ] {
        archive.start_file(name, stored).unwrap();
        archive.write_all(bytes).unwrap();
    }
    let path = folder.join("placed.f3z");
    std::fs::write(&path, archive.finish().unwrap().into_inner()).unwrap();
    path
}

#[test]
fn the_tools_of_a_placed_design_in_an_f3z_are_converted() {
    let folder = tempfile::tempdir().unwrap();
    let leaf = cube_with_cam(
        folder.path(),
        r#"<document><model><tool id="t1" type="flat end mill" unit="millimeters"><nc number="7"/><body diameter="8" flute-length="18"/></tool></model></document>"#,
    );
    let archive = placing(folder.path(), &std::fs::read(leaf).unwrap());
    let design = convert_design_path(&archive).unwrap();
    assert!(design.nothing.is_none(), "{:?}", design.nothing);
    assert_eq!(text(&design)["tools"][0]["definition"]["diameter"], 8.0);
}
