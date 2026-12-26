#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::{SolidCraftWriter, Verification};
use dutchman_core::{Model, Report, Writer};
use serde_json::json;
use std::collections::BTreeMap;
use std::io::{Cursor, Read};

/// Disjoint square patches built from cadmpeg's synthetic cube topology, in one sheet.
fn patches(count: usize) -> Model {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut wire = dutchman_core::ir_wire::to_value(&ir).unwrap();
    let original = wire["geometry"].clone();
    let shell = original["faces"][0]["shell"].clone();
    let tables = [
        "faces", "surfaces", "loops", "coedges", "edges", "curves", "vertices", "points",
    ];
    let ids: std::collections::BTreeSet<String> = tables
        .iter()
        .flat_map(|table| original[table].as_array().unwrap())
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    fn relocate(value: &mut Value, ids: &std::collections::BTreeSet<String>, index: usize) {
        match value {
            Value::String(id) if ids.contains(id) => *id = format!("{id}-{index}"),
            Value::Array(values) => values.iter_mut().for_each(|v| relocate(v, ids, index)),
            Value::Object(fields) => {
                for (key, value) in fields {
                    if matches!(key.as_str(), "position" | "origin") && value.get("x").is_some() {
                        value["x"] = json!(value["x"].as_f64().unwrap() + index as f64 * 20.0);
                    }
                    relocate(value, ids, index);
                }
            }
            _ => {}
        }
    }
    for table in tables {
        let mut rows = Vec::new();
        for index in 0..count {
            for (k, row) in original[table].as_array().unwrap().iter().enumerate() {
                if table == "faces" && k != 0 {
                    continue;
                }
                let mut row = row.clone();
                relocate(&mut row, &ids, index);
                if table == "faces" {
                    row["color"] = json!({"r": (index % 256) as f64 / 255.0,
                        "g": (index / 256) as f64 / 255.0, "b": 0.25, "a": 1.0});
                }
                rows.push(row);
            }
        }
        wire["geometry"][table] = json!(rows);
    }
    wire["geometry"]["bodies"][0]["kind"] = json!("sheet");
    wire["geometry"]["bodies"][0]
        .as_object_mut()
        .unwrap()
        .remove("color");
    wire["geometry"]["regions"][0]["shells"] = json!([shell]);
    wire["model"]["appearances"] = json!(wire["geometry"]["faces"].as_array().unwrap().iter().enumerate().map(|(index, face)|
        json!({"id":format!("test:model:appearance#{index}"), "base_color":face["color"], "properties":{}, "textures":[]})).collect::<Vec<_>>());
    wire["model"]["appearance_bindings"] = json!(wire["geometry"]["faces"].as_array().unwrap().iter().enumerate().map(|(index, face)|
        json!({"id":format!("test:model:binding#{index}"), "appearance":format!("test:model:appearance#{index}"),
            "target":{"entity":{"kind":"face","value":face["id"]}}, "channels":{}})).collect::<Vec<_>>());
    Model {
        ir: patched_ir(&mut wire),
        fidelity: None,
        name: "Colored sheet".into(),
        source_file: None,
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        merge_bodies: false,
        openscad: None,
    }
}

fn patched_ir(wire: &mut Value) -> cadmpeg_ir::CadIr {
    let colors: BTreeMap<String, Value> = wire["geometry"]["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|face| Some((face["id"].as_str()?.to_owned(), face.get("color")?.clone())))
        .collect();
    let bindings: BTreeMap<String, String> = wire["model"]["appearance_bindings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|binding| {
            Some((
                binding["appearance"].as_str()?.to_owned(),
                binding
                    .pointer("/target/entity/value")?
                    .as_str()?
                    .to_owned(),
            ))
        })
        .collect();
    for appearance in wire["model"]["appearances"].as_array_mut().unwrap() {
        if let Some(color) = bindings
            .get(appearance["id"].as_str().unwrap())
            .and_then(|id| colors.get(id))
        {
            appearance["base_color"] = color.clone();
        }
    }
    dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap()
}

fn step(model: &Model) -> String {
    crate::step::restate(model, &mut Report::default()).unwrap()
}

fn counts(model: &Model, step: &str) -> (usize, Vec<Value>) {
    let wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    let mut ctx = Context::new(&wire["model"]).with_geometry(&wire["geometry"]);
    ctx.set_source(model);
    let ids = model
        .ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect::<Vec<_>>();
    let names = super::super::faces::import_names(&mut ctx, &ids, Some(step));
    let before = super::super::faces::looks(&mut ctx, &mut Report::default()).len();
    ctx.looks.clear();
    record(&mut ctx, step, &names);
    let after = super::super::faces::looks(&mut ctx, &mut Report::default());
    (before, after)
}

#[test]
fn a_thousand_colored_faces_need_no_repeated_looks_in_the_design() {
    let start = std::time::Instant::now();
    let model = patches(1000);
    let (before, after) = counts(&model, &step(&model));
    assert_eq!(before, 1000);
    assert!(after.is_empty());
    println!(
        "FACE_LOOK_COUNTS synthetic thousand faces: {before} -> {} in {:?}",
        after.len(),
        start.elapsed()
    );
    let mut bytes = Vec::new();
    SolidCraftWriter::new()
        .verification(Verification::Off)
        .write(&model, &mut bytes, &mut Report::default())
        .unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let doc: Value = serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
    assert!(doc
        .pointer("/appearances/faces")
        .is_none_or(|faces| faces.as_array().is_some_and(Vec::is_empty)));
    let mut text = String::new();
    let blob = doc["features"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|f| f["step_blob"].as_str())
        .unwrap();
    archive
        .by_name(blob)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    let styles = crate::step::face_styles(&text).unwrap();
    assert_eq!(
        styles
            .iter()
            .flatten()
            .map(|s| s.colors.len())
            .sum::<usize>(),
        1000
    );
    let colors: std::collections::BTreeSet<_> = styles
        .iter()
        .flatten()
        .flat_map(|body| &body.colors)
        .map(|color| super::super::extrude::look(color).unwrap()["color"].to_string())
        .collect();
    assert_eq!(colors.len(), 1000);
}

#[test]
fn different_opacity_keeps_all_body_entries() {
    let mut model = patches(3);
    let text = step(&model);
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    wire["geometry"]["faces"][0]["color"]["a"] = json!(0.4);
    model.ir = patched_ir(&mut wire);
    let (before, after) = counts(&model, &text);
    assert_eq!(before, 3);
    assert_eq!(after.len(), 3);
    assert_eq!(after[0]["look"]["opacity"], json!(0.4));
    assert!(after[0].get("name").is_none());
    let matching_step = step(&model);
    assert!(counts(&model, &matching_step).1.is_empty());
}

#[test]
fn a_body_look_keeps_its_face_overrides() {
    let mut model = patches(3);
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    wire["geometry"]["bodies"][0]["color"] = json!({"r":1.0,"g":0.0,"b":0.0,"a":1.0});
    model.ir = patched_ir(&mut wire);
    let (before, after) = counts(&model, &step(&model));
    assert_eq!(before, 3);
    assert_eq!(after.len(), 3);
}

#[test]
fn rebuilt_or_unknown_history_keeps_face_looks() {
    let model = patches(3);
    let wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    for kind in ["extrude", "split", "unknown"] {
        let mut ctx = Context::new(&wire["model"]).with_geometry(&wire["geometry"]);
        let ids = model
            .ir
            .geometry
            .bodies
            .iter()
            .map(|b| b.id.as_str())
            .collect::<Vec<_>>();
        let names = super::super::faces::import_names(&mut ctx, &ids, Some(&step(&model)));
        let features =
            json!([{"type":"import","_step":step(&model),"body_names":names},{"type":kind}]);
        record_history(&mut ctx, features.as_array().unwrap());
        assert_eq!(
            super::super::faces::looks(&mut ctx, &mut Report::default()).len(),
            3
        );
    }
}

#[test]
fn a_later_face_color_keeps_all_body_entries() {
    let model = patches(3);
    let original_step = step(&model);
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    // The imported payload precedes the current face's recoloring.
    wire["geometry"]["faces"][1]["color"] = json!({"r":1.0,"g":0.0,"b":0.0,"a":1.0});
    let changed = Model {
        ir: patched_ir(&mut wire),
        ..model
    };
    let (before, after) = counts(&changed, &original_step);
    assert_eq!(before, 3);
    assert_eq!(after.len(), 3);
    assert!(after
        .iter()
        .any(|entry| entry["look"]["color"] == json!([255, 0, 0])));
    assert!(after[0].get("name").is_none());
}

#[test]
fn missing_styles_and_missing_faces_keep_all_body_entries() {
    let model = patches(3);
    let original = step(&model);
    for text in [
        original.replace("STYLED_ITEM(", "UNKNOWN_STYLE("),
        original.replace("SURFACE_STYLE_FILL_AREA(", "UNKNOWN_FILL("),
    ] {
        let (before, after) = counts(&model, &text);
        assert_eq!(before, 3);
        assert_eq!(after.len(), 3);
    }
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    let faces = wire["geometry"]["faces"].as_array_mut().unwrap();
    faces.push(faces[0].clone());
    faces[3]["id"] = json!("test:geometry:face#duplicate");
    let duplicate = Model {
        ir: patched_ir(&mut wire),
        ..model
    };
    let (_, after) = counts(&duplicate, &original);
    assert_eq!(after.len(), 4, "the complete face counts must agree");
}

#[test]
fn rgb_rounding_matches_but_opacity_is_not_rounded_away() {
    let model = patches(3);
    let text = step(&model);
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    wire["geometry"]["faces"][0]["color"]["r"] = json!(0.0001);
    let mut changed = Model {
        ir: patched_ir(&mut wire),
        ..model
    };
    assert!(counts(&changed, &text).1.is_empty());
    wire["geometry"]["faces"][0]["color"]["a"] = json!(0.999999);
    changed.ir = patched_ir(&mut wire);
    assert_eq!(counts(&changed, &text).1.len(), 3);
}

#[test]
fn unknown_step_styles_keep_all_body_entries() {
    let model = patches(3);
    let text = step(&model);
    let definition = text
        .lines()
        .find(|line| line.contains("STYLED_ITEM("))
        .unwrap()
        .split_once('=')
        .unwrap()
        .1;
    let (head, end) = text.rsplit_once("ENDSEC;").unwrap();
    let conflict = format!("{head}\n#999999 = {definition}\nENDSEC;{end}");
    assert!(
        counts(&model, &conflict).1.is_empty(),
        "identical fills agree"
    );
    let (_, target) = definition.rsplit_once(',').unwrap();
    let unknown = format!("{head}\n#999999 = STYLED_ITEM('',(#999998),{target}\nENDSEC;{end}");
    assert_eq!(counts(&model, &unknown).1.len(), 3);
}

#[test]
fn the_step_writer_body_color_and_opacity_report() {
    let mut model = patches(3);
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    for face in wire["geometry"]["faces"].as_array_mut().unwrap() {
        face.as_object_mut().unwrap().remove("color");
    }
    wire["model"]["appearances"] = json!([]);
    wire["model"]["appearance_bindings"] = json!([]);
    wire["geometry"]["bodies"][0]["color"] = json!({"r":0.6,"g":0.2,"b":0.1,"a":0.4});
    model.ir = patched_ir(&mut wire);
    let text = step(&model);
    let styles = crate::step::face_styles(&text).unwrap();
    assert_eq!(
        styles
            .iter()
            .flatten()
            .map(|s| s.colors.len())
            .sum::<usize>(),
        3
    );
    assert!(styles
        .iter()
        .flatten()
        .flat_map(|s| &s.colors)
        .all(|color| (color["a"].as_f64().unwrap() - 0.4).abs() < 1e-15));
    assert!(text.contains("SURFACE_STYLE_TRANSPARENT"));
    println!("STEP_BODY_COLOR: 3 face fills, alpha 0.4");
    assert_eq!(
        counts(&model, &text).0,
        0,
        "a body color alone needs no face override"
    );
}

fn two_bodies() -> Model {
    let mut model = patches(6);
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    let mut body = wire["geometry"]["bodies"][0].clone();
    body["id"] = json!("test:geometry:body#other");
    body["name"] = json!("Other");
    wire["geometry"]["bodies"]
        .as_array_mut()
        .unwrap()
        .push(body.clone());
    let mut shell = wire["geometry"]["shells"][0].clone();
    shell["id"] = json!("test:geometry:shell#other");
    wire["geometry"]["shells"]
        .as_array_mut()
        .unwrap()
        .push(shell.clone());
    let mut region = wire["geometry"]["regions"][0].clone();
    region["id"] = json!("test:geometry:region#other");
    region["body"] = body["id"].clone();
    region["shells"] = json!([shell["id"]]);
    wire["geometry"]["regions"]
        .as_array_mut()
        .unwrap()
        .push(region);
    for face in wire["geometry"]["faces"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .skip(3)
    {
        face["shell"] = shell["id"].clone();
    }
    model.ir = patched_ir(&mut wire);
    model
}

#[test]
fn a_changed_body_keeps_all_its_entries_beside_an_untouched_body() {
    let mut model = two_bodies();
    let text = step(&model);
    assert!(counts(&model, &text).1.is_empty());
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    wire["geometry"]["faces"][0]["color"]["r"] = json!(1.0);
    model.ir = patched_ir(&mut wire);
    let (before, after) = counts(&model, &text);
    assert_eq!(before, 6);
    assert_eq!(after.len(), 3);
    assert!(after.iter().all(|entry| entry["body"] != "Other"));
}

#[test]
fn a_later_move_protects_only_the_bodies_it_can_touch() {
    let model = two_bodies();
    let text = step(&model);
    let wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    for later in [
        json!({"type":"move","bodies":["Other"]}),
        json!({"type":"move"}),
        json!({"type":"extrude","body":"Other"}),
    ] {
        let mut ctx = Context::new(&wire["model"]).with_geometry(&wire["geometry"]);
        ctx.set_source(&model);
        let ids = model
            .ir
            .geometry
            .bodies
            .iter()
            .map(|b| b.id.as_str())
            .collect::<Vec<_>>();
        let names = super::super::faces::import_names(&mut ctx, &ids, Some(&text));
        let features = json!([{"type":"import","_step":text,"body_names":names},later]);
        record_history(&mut ctx, features.as_array().unwrap());
        let after = super::super::faces::looks(&mut ctx, &mut Report::default());
        if later["bodies"].is_array() {
            assert_eq!(after.len(), 3);
            assert!(after.iter().all(|entry| entry["body"] == "Other"));
        } else {
            assert_eq!(
                after.len(),
                6,
                "implicit or unknown scope keeps both bodies"
            );
        }
    }
}

#[test]
fn extra_look_properties_keep_the_whole_body() {
    let mut model = patches(3);
    let text = step(&model);
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    wire["model"]["appearances"][0]["properties"] =
        json!({"metallic":0.5,"roughness":0.2,"dielectric_ior":1.5});
    model.ir = patched_ir(&mut wire);
    let (before, after) = counts(&model, &text);
    assert_eq!(before, 3);
    assert_eq!(after.len(), 3);
    assert!(after.iter().any(|entry| entry["look"].get("pbr").is_some()));
}

#[test]
fn cylinders_round_holes_and_fillets_need_no_geometry_matching() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../dutchman-core/tests/fixtures");
    for file in [
        "onshape-hole.onshape-bundle",
        "onshape-plate-fillet.onshape-bundle",
    ] {
        let path = root.join(file);
        let mut model = dutchman_core::read(
            dutchman_core::Format::from_path(&path).unwrap(),
            &path,
            &mut Report::default(),
        )
        .unwrap();
        let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
        let surfaces = wire["geometry"]["surfaces"].to_string();
        assert!(
            surfaces.contains("cylinder"),
            "{file} must include curved faces"
        );
        if file.contains("hole.") {
            assert!(surfaces.contains("plane"));
            assert!(wire["geometry"]["curves"].to_string().contains("circle"));
        }
        // Give every face a different color, with no inherited body look.
        for body in wire["geometry"]["bodies"].as_array_mut().unwrap() {
            body.as_object_mut().unwrap().remove("color");
        }
        wire["model"]["appearance_bindings"] = json!([]);
        wire["model"]["appearances"] = json!([]);
        for (i, face) in wire["geometry"]["faces"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            face["color"] = json!({"r":(i % 255) as f64 / 255.0,"g":0.5,"b":0.25,"a":1.0});
        }
        model.ir = patched_ir(&mut wire);
        let text = step(&model);
        let styles = crate::step::face_styles(&text).unwrap();
        let face_count: usize = styles.iter().flatten().map(|s| s.faces).sum();
        assert_eq!(face_count, model.ir.geometry.faces.len());
        assert_eq!(
            styles
                .iter()
                .flatten()
                .map(|s| s.colors.len())
                .sum::<usize>(),
            face_count
        );
        let (before, after) = counts(&model, &text);
        assert_eq!(
            before, face_count,
            "{file}: every face needs an entry without STEP evidence"
        );
        assert!(after.is_empty(), "{file}: {} entries remain", after.len());
        println!("FACE_LOOK_COUNTS {file}: {before} -> {}", after.len());
    }
}

#[test]
fn source_step_text_never_uses_restatement_evidence() {
    let mut model = patches(3);
    let text = step(&model);
    model.source_step = Some(text.clone());
    let history = super::super::imported(&model, &text, &mut Report::default(), true).unwrap();
    assert!(
        history.features.is_empty(),
        "the source's STEP styles remain authoritative"
    );
}
