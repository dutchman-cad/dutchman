//! A complete synthetic FCStd ZIP, with Part operands linked by object name.
#![cfg(feature = "freecad")]
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::io::{Cursor, Read, Write};
use std::path::Path;

use dutchman_core::{read_bytes, Format, Report};

/// Object identifiers order the reader's timeline; labels remain ordinary Part names.
fn object_name(name: &str) -> &str {
    match name {
        "Box" => "ABox",
        "Other" => "BOther",
        "Third" => "CThird",
        "Outside" => "DOutside",
        "Cut" => "ECut",
        "Fuse" => "FFuse",
        "MultiFuse" => "GMultiFuse",
        "Common" => "HCommon",
        "MultiCommon" => "IMultiCommon",
        _ => name,
    }
}

/// The saved final box is from the existing synthetic cadmpeg corpus fixture. All
/// Boolean results here are that same 30 x 20 x 10 box: the cut's tool is outside
/// it, and the other operands are coincident boxes. No native implementation runs.
fn document(placed: bool) -> Vec<u8> {
    let mut objects = String::new();
    let mut dependencies = String::new();
    let mut data = String::new();
    let mut add = |kind: &str, name: &str, properties: &str, shown: bool, deps: &[&str]| {
        let object = object_name(name);
        dependencies.push_str(&format!(
            r#"<ObjectDeps Name="{object}" Count="{}">"#,
            deps.len()
        ));
        for dep in deps {
            let dep = object_name(dep);
            dependencies.push_str(&format!(r#"<Dep Name="{dep}"/>"#));
        }
        dependencies.push_str("</ObjectDeps>");
        objects.push_str(&format!(r#"<Object type="{kind}" name="{object}"/>"#));
        let shape = if kind != "App::Part" {
            format!(
                r#"<Property name="Shape" type="Part::PropertyPartShape"><Part file="{name}.brp"/></Property>"#
            )
        } else {
            String::new()
        };
        let count = properties.matches("<Property ").count() + 2 + usize::from(!shape.is_empty());
        data.push_str(&format!(
            r#"<Object name="{object}"><Properties Count="{count}">
            <Property name="Label" type="App::PropertyString"><String value="{name}"/></Property>
            <Property name="Visibility" type="App::PropertyBool"><Bool value="{shown}"/></Property>
            {shape}{properties}</Properties></Object>"#
        ));
    };
    // Group the objects as one Part. The reader orders its timeline by object
    // identifier, so these identifiers also follow the explicit dependency order.
    let members = [
        "Box",
        "Other",
        "Third",
        "Outside",
        "Cut",
        "Fuse",
        "MultiFuse",
        "Common",
        "MultiCommon",
    ];
    let links: String = members
        .iter()
        .map(|name| format!(r#"<Link value="{}"/>"#, object_name(name)))
        .collect();
    add(
        "App::Part",
        "Product",
        &format!(
            r#"<Property name="Group" type="App::PropertyLinkList"><LinkList count="9">{links}</LinkList></Property>"#
        ),
        true,
        &members,
    );
    let placement = |x: i32, turned: bool| {
        let (q2, q3) = if turned {
            (
                std::f64::consts::FRAC_1_SQRT_2,
                std::f64::consts::FRAC_1_SQRT_2,
            )
        } else {
            (0.0, 1.0)
        };
        format!(
            r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement
            Px="{x}" Py="0" Pz="0" Q0="0" Q1="0" Q2="{q2}" Q3="{q3}"/></Property>"#
        )
    };
    for (name, x) in [("Box", 0), ("Other", 0), ("Third", 0), ("Outside", 100)] {
        add(
            "Part::Box",
            name,
            &format!(
                r#"<Property name="Length" type="App::PropertyLength"><Float value="30"/></Property>
                <Property name="Width" type="App::PropertyLength"><Float value="20"/></Property>
                <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>{}"#,
                placement(x, placed && name == "Outside")
            ),
            false,
            &[],
        );
    }
    let pair = |base: &str, tool: &str| {
        let (base, tool) = (object_name(base), object_name(tool));
        format!(
            r#"<Property name="Base" type="App::PropertyLink"><Link value="{base}"/></Property>
            <Property name="Tool" type="App::PropertyLink"><Link value="{tool}"/></Property>"#
        )
    };
    let many = |first: &str| {
        let first = object_name(first);
        format!(
            r#"<Property name="Shapes" type="App::PropertyLinkList"><LinkList count="3">
            <Link value="{first}"/><Link value="BOther"/><Link value="CThird"/>
            </LinkList></Property>"#
        )
    };
    add(
        "Part::Cut",
        "Cut",
        &pair("Box", "Outside"),
        false,
        &["Box", "Outside"],
    );
    add(
        "Part::Fuse",
        "Fuse",
        &pair("Cut", "Other"),
        false,
        &["Cut", "Other"],
    );
    add(
        "Part::MultiFuse",
        "MultiFuse",
        &many("Fuse"),
        false,
        &["Fuse", "Other", "Third"],
    );
    add(
        "Part::Common",
        "Common",
        &pair("MultiFuse", "Other"),
        false,
        &["MultiFuse", "Other"],
    );
    add(
        "Part::MultiCommon",
        "MultiCommon",
        &format!(
            "{}{}",
            many("Common"),
            if placed {
                placement(100, true)
            } else {
                String::new()
            }
        ),
        true,
        &["Common", "Other", "Third"],
    );
    let xml = format!(
        r#"<?xml version="1.0"?><Document SchemaVersion="4"><Properties Count="0"/>
        <Objects Count="10" Dependencies="1">{dependencies}{objects}</Objects><ObjectData Count="10">{data}</ObjectData></Document>"#
    );
    let fixture = include_bytes!("../fixtures/core_design_product.FCStd");
    let mut original = zip::ZipArchive::new(Cursor::new(fixture)).unwrap();
    let mut shape = Vec::new();
    original
        .by_name("Box.Shape.brp")
        .unwrap()
        .read_to_end(&mut shape)
        .unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("Document.xml", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(xml.as_bytes()).unwrap();
    for name in members {
        zip.start_file(
            format!("{name}.brp"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(&shape).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    check_native_document(&bytes);
    bytes
}

/// Keep the native reader's full diagnostic if the authored input is incomplete.
fn check_native_document(bytes: &[u8]) {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceLimits, View};
    use cadmpeg_registry::{forced_input, InputCatalog, ResolvedSource};

    let arena = DecodeArena::new();
    let policy = DecodePolicy {
        limits: ResourceLimits::desktop(),
    };
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let catalog = InputCatalog::with_builtins();
    let source = catalog
        .resolve_seekable_source(
            &ctx,
            View::over_retained(bytes),
            &mut Cursor::new(bytes),
            forced_input("fcstd").unwrap(),
        )
        .unwrap_or_else(|error| panic!("synthetic FCStd detection: {error}"));
    if let ResolvedSource::Native { codec, .. } = source {
        use cadmpeg_core::decode::{DecodeDemand, DecodeDepth};
        use cadmpeg_ir::codec::DecodeOptions;
        let options = DecodeOptions {
            demand: DecodeDemand::at(DecodeDepth::Design),
            policy: DecodePolicy {
                limits: ResourceLimits::desktop(),
            },
            strictness: Default::default(),
        };
        codec
            .decode(&mut Cursor::new(bytes), &options)
            .unwrap_or_else(|error| panic!("synthetic FCStd decode: {error}"));
    } else {
        panic!("synthetic document was not recognized as native FreeCAD");
    }
    ctx.finish_session().unwrap();
}

#[test]
fn freecad_part_boolean_document_maps_every_linked_boolean() {
    let mut report = Report::default();
    let model = read_bytes(
        Format::FreeCadDocument,
        Path::new("part-booleans.FCStd"),
        &document(false),
        &mut report,
    )
    .unwrap();
    // The file saves every intermediate shape, but only the final result is shown.
    assert_eq!(model.ir.geometry.bodies.len(), 1);
    let wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    let features = wire["model"]["features"].as_array().unwrap();
    for name in ["Cut", "Fuse", "MultiFuse", "Common", "MultiCommon"] {
        let row = features.iter().find(|row| row["name"] == name).unwrap();
        assert_eq!(
            row["definition"]["value"]["kind"], "combine",
            "{name}: {row:#?}; {report:?}; native features: {}",
            wire["design"]["features"]
        );
    }
    assert!(features
        .iter()
        .all(|row| row["definition"]["value"]["kind"] != "native"));
}

#[test]
fn freecad_boolean_placement_has_the_same_frame_as_a_primitive() {
    let model = read_bytes(
        Format::FreeCadDocument,
        Path::new("placed-part-boolean.FCStd"),
        &document(true),
        &mut Report::default(),
    )
    .unwrap();
    let wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    let features = wire["design"]["features"].as_array().unwrap();
    let primitive = features
        .iter()
        .find(|row| row["id"] == "fcstd:design:feature#DOutside")
        .unwrap();
    let boolean = features
        .iter()
        .find(|row| row["id"] == "fcstd:design:feature#IMultiCommon")
        .unwrap();
    let primitive_frame = &primitive["definition"]["operation"]["value"]["placement"]["resolved"];
    assert!(primitive_frame.is_object(), "{primitive}");
    assert_eq!(
        boolean["placement"]["resolved"], *primitive_frame,
        "{boolean}"
    );
    assert_eq!(
        primitive_frame["origin"],
        serde_json::json!({"x": 100.0, "y": 0.0, "z": 0.0})
    );
    assert!((primitive_frame["x_axis"]["y"].as_f64().unwrap() - 1.0).abs() < 1e-9);
    assert!((primitive_frame["y_axis"]["x"].as_f64().unwrap() + 1.0).abs() < 1e-9);
}
