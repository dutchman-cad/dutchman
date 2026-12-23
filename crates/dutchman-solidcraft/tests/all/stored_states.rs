//! Whole conversions of a synthetic Fusion design that stops part way, against the bodies it
//! stores after each step. The design is built in code over cadmpeg's 10 mm example cube.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use dutchman_core::{FeatureStatus, Format, Model, Report, Severity, Writer};
use dutchman_solidcraft::{SolidCraftEvaluator, SolidCraftWriter, Verification};
use serde_json::{json, Value};
use zip::ZipArchive;

const SCOPE: &str = "test:design:product-definition#1";

fn feature_id(n: usize) -> String {
    format!("test:design:feature#{n}")
}

/// `geometry` with ids of its own, moved by `x` along X.
fn moved(geometry: &Value, space: &str, x: f64) -> Value {
    fn shift(value: &mut Value, x: f64) {
        match value {
            Value::Object(fields) => {
                for (key, child) in fields {
                    let point = matches!(key.as_str(), "position" | "origin" | "center");
                    if let Some(at) = child.get_mut("x").filter(|_| point) {
                        *at = json!(at.as_f64().unwrap() + x);
                    } else {
                        shift(child, x);
                    }
                }
            }
            Value::Array(rows) => rows.iter_mut().for_each(|row| shift(row, x)),
            _ => {}
        }
    }
    let text = geometry.to_string().replace("synthetic:cube:", space);
    let mut geometry: Value = serde_json::from_str(&text).unwrap();
    shift(&mut geometry, x);
    geometry
}

fn extrude(n: usize) -> Value {
    json!({"kind": "extrude", "value": {
        "profile": {"at": {"kind": "input"}, "picks": {"kind": "named", "value": [
            {"target": {"kind": "sketch", "value": format!("test:design:sketch#{n}")}}]}},
        "direction": {"kind": "profile_normal"}, "origin": {"kind": "profile_plane"},
        "span": {"kind": "between", "start": {"kind": "at_origin"},
            "end": {"kind": "amount", "value": {"kind": "literal", "value": 10.0}}},
        "output": {"body": {"kind": "solid"}, "boolean": {"kind": "new_body"}},
        "native_options": {}, "source_settings": {}}})
}

/// A cube at the origin, a second one whose sketch puts it at x = 50 mm, and a step Dutchman
/// doesn't map. The design stores the second cube at `stored`.
fn design(stored: f64, states: &[usize]) -> Model {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/generated_unit_cube.f3d");
    let mut model =
        dutchman_core::read(Format::FusionArchive, &path, &mut Report::default()).unwrap();
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut wire = dutchman_core::ir_wire::to_value(&cube).unwrap();
    let first = wire["geometry"].clone();
    let second = moved(&first, "synthetic:second:", stored);
    let mut both = first.clone();
    let mut nothing = first.clone();
    for (arena, rows) in both.as_object_mut().unwrap() {
        let more = second[arena].as_array().unwrap().iter().cloned();
        rows.as_array_mut().unwrap().extend(more);
        nothing[arena] = json!([]);
    }
    wire["geometry"] = both;
    let bodies = json!(["synthetic:cube:body#0", "synthetic:second:body#0"]);
    let definitions = wire["model"]["product_definitions"].as_array_mut().unwrap();
    for definition in definitions.iter_mut() {
        definition["bodies"] = json!([]);
    }
    definitions.push(
        json!({"id": SCOPE, "storage": {"kind": "embedded"}, "bom_properties": {},
        "bodies": bodies, "occurrences": [], "instance_bodies": []}),
    );
    let at =
        |n: usize| json!({"kind": "after", "value": {"kind": "feature", "value": feature_id(n)}});
    let state = |n: usize, records: &Value, base: Value| {
        json!({"id": format!("test:design:evaluation#{n}"), "scope": SCOPE, "status": "current",
            "of": {"kind": "state", "value": at(n)},
            "content": {"base": base, "delta": {"records": records, "removed": [], "names": [],
                "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}})
    };
    let feature = |n: usize, name: &str, operation: Value| json!({"id": feature_id(n), "name": name, "definition": {"operation": operation}});
    let members: Vec<Value> = (1..4)
        .map(|n| json!({"kind": "feature", "value": feature_id(n)}))
        .collect();
    let xyz = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    for (n, x) in [(1, 0.0), (2, 50.0)] {
        let id = format!("test:design:sketch#{n}");
        sketches.push(
            json!({"id": id, "owner": feature_id(n), "name": format!("Sketch {n}"),
            "plane": {"kind": "placed", "inputs": [], "after": [], "resolved_in": {},
                "resolved": {"origin": xyz(0.0, 0.0, 0.0), "x_axis": xyz(1.0, 0.0, 0.0),
                    "y_axis": xyz(0.0, 1.0, 0.0), "z_axis": xyz(0.0, 0.0, 1.0)}},
            "solve": {"status": "current"}, "loops": [], "native_options": {},
            "source_settings": {}}),
        );
        let corners = [[x, 0.0], [x + 10.0, 0.0], [x + 10.0, 10.0], [x, 10.0]];
        for k in 0..4 {
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            entities.push(
                json!({"id": format!("test:design:sketch-entity#{n}{k}"), "sketch": id,
                "definition": {"kind": "free", "value": {"kind": "line", "value": {
                    "start": {"u": a[0], "v": a[1]}, "end": {"u": b[0], "v": b[1]}}}},
                "roles": [], "native_options": {}, "source_settings": {}}),
            );
        }
    }
    let design = &mut wire["design"];
    design["scopes"] = json!([{"definition": SCOPE, "roots": ["test:design:timeline#1"],
        "active_arrangements": [], "occurrences": {}, "unproduced": [],
        "current": [{"at": at(3), "bodies": bodies, "poses": [], "status": "current"}]}]);
    design["containers"] = json!([{"kind": "ordered", "value": {"id": "test:design:timeline#1",
        "kind": "timeline", "members": members, "folders": [], "rollback": {"kind": "end"}}}]);
    design["features"] = json!([
        feature(1, "First", extrude(1)),
        feature(2, "Second", extrude(2)),
        feature(
            3,
            "Unmapped",
            json!({"kind": "native", "value": {"kind": "f3d:Align",
            "native_options": {}, "source_settings": {}}})
        ),
    ]);
    design["sketches"] = json!(sketches);
    design["sketch_entities"] = json!(entities);
    design["evaluations"] = [
        (1, state(1, &first, json!({"kind": "empty"}))),
        (
            2,
            state(2, &nothing, json!({"kind": "current", "value": at(3)})),
        ),
    ]
    .into_iter()
    .filter(|(n, _)| states.contains(n))
    .map(|(_, state)| state)
    .collect();
    let source = model.ir.source.clone();
    *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    model.ir.source = source;
    model
}

/// Answers as SolidCraft does for [`design`]: the extrudes build cubes where their sketches are,
/// and a design without a live extrude holds the source's own bodies.
#[derive(Debug)]
struct Cubes {
    stored: f64,
}

impl SolidCraftEvaluator for Cubes {
    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        let mut archive = ZipArchive::new(Cursor::new(design)).unwrap();
        let document: Value =
            serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
        let live = document["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|feature| feature["type"] == "extrude" && feature["suppressed"] != true)
            .count();
        let places = match live {
            0 => vec![0.0, self.stored],
            1 => vec![0.0],
            _ => vec![0.0, 50.0],
        };
        let bodies: Vec<Value> = places
            .iter()
            .map(|x| {
                json!({"name": format!("Cube at {x}"), "volume_mm3": 1000.0, "area_mm2": 600.0,
                    "faces": 6, "face_types": {"plane": 6}, "closed": true,
                    "center_of_mass": [x + 5.0, 5.0, 5.0],
                    "bbox": {"min": [x, 0.0, 0.0], "max": [x + 10.0, 10.0, 10.0]}})
            })
            .collect();
        Ok(json!({"bodies": bodies, "timeline": [], "total": {"faces": 6 * places.len()}}))
    }

    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("scripted host without commands".to_owned())
    }
}

/// The names of the kept features that build a body, and why the second one stopped, if it did.
fn converted(stored: f64, writer: &SolidCraftWriter) -> (Vec<String>, Option<String>) {
    let mut report = Report::default();
    writer
        .write(&design(stored, &[1, 2]), &mut Vec::new(), &mut report)
        .unwrap();
    let outcome = report.outcome().unwrap();
    let named = |name: &str| {
        let mut features = outcome.features.iter();
        features
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
    };
    let kept = ["First", "Second", "Unmapped"]
        .into_iter()
        .filter(|name| named(name).status == FeatureStatus::Mapped)
        .map(str::to_owned)
        .collect();
    let second = named("Second");
    let why = (second.status == FeatureStatus::Blocked).then(|| second.reason.clone().unwrap());
    (kept, why)
}

fn assert_displaced_step_stops(writer: impl Fn(f64) -> SolidCraftWriter) {
    // The source has the second cube where its sketch puts it: both steps stay.
    let (kept, why) = converted(50.0, &writer(50.0));
    assert_eq!((kept, why), (vec!["First".into(), "Second".into()], None));
    // The source has it 50 mm further on: the history stops before that step.
    let (kept, why) = converted(100.0, &writer(100.0));
    let why = why.unwrap();
    assert_eq!(kept, ["First"], "{why}");
    assert!(
        why.contains("Second: body differs from the source after this feature")
            && why.contains("box is 50.0 mm off"),
        "{why}"
    );
}

#[test]
fn only_a_step_that_was_compared_loses_its_unchecked_mark() {
    let _integration_test = crate::parallel_test();
    for (states, marked) in [
        (&[1, 2][..], &[][..]),
        (&[1], &["Second"]),
        (&[2], &["First"]),
        (&[], &["First", "Second"]),
    ] {
        let mut report = Report::default();
        SolidCraftWriter::new()
            .evaluator(Arc::new(Cubes { stored: 50.0 }))
            .write(&design(50.0, states), &mut Vec::new(), &mut report)
            .unwrap();
        let unchecked: Vec<&str> = report
            .outcome()
            .unwrap()
            .features
            .iter()
            .filter(|feature| feature.body_unchecked)
            .filter_map(|feature| feature.name.as_deref())
            .collect();
        assert_eq!(unchecked, marked, "states after {states:?}");
    }
}

#[test]
fn a_step_whose_body_is_displaced_stops_the_history() {
    let _integration_test = crate::parallel_test();
    assert_displaced_step_stops(|stored| {
        SolidCraftWriter::new().evaluator(Arc::new(Cubes { stored }))
    });
}

#[test]
fn solidcraft_finds_a_step_whose_body_is_displaced() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = std::env::var_os("SOLIDCRAFT_CLI") else {
        eprintln!("skipped: set SOLIDCRAFT_CLI to replay the design in SolidCraft");
        return;
    };
    assert_displaced_step_stops(|_| {
        SolidCraftWriter::new().verification(Verification::With(cli.clone().into()))
    });
}

/// [`design`] whose second cube is a slab 4 mm high, and whose second step names a sketch that
/// is no longer in the design.
fn design_without_the_second_sketch() -> Model {
    let mut model = design(50.0, &[1, 2]);
    let source = model.ir.source.clone();
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    let of_slab = |row: &Value| row["id"].as_str().unwrap().starts_with("synthetic:second:");
    let lower = |point: &mut Value| {
        if point["z"].as_f64().unwrap() > 5.0 {
            point["z"] = json!(4.0);
        }
    };
    let geometry = &mut wire["geometry"];
    for point in geometry["points"].as_array_mut().unwrap() {
        if of_slab(point) {
            lower(&mut point["position"]);
        }
    }
    let mut upright = Vec::new();
    for arena in ["curves", "surfaces"] {
        for row in geometry[arena].as_array_mut().unwrap() {
            if of_slab(row) {
                let shape = &mut row["geometry"]["value"];
                lower(&mut shape["origin"]);
                if arena == "curves" && shape["direction"]["z"].as_f64().unwrap().abs() > 0.5 {
                    upright.push(row["id"].clone());
                }
            }
        }
    }
    for edge in geometry["edges"].as_array_mut().unwrap() {
        if upright.contains(&edge["carrier"]["curve"]) {
            edge["carrier"]["param_range"] = json!([0.0, 4.0]);
        }
    }
    let design = &mut wire["design"];
    let step = &mut design["features"][1]["definition"]["operation"]["value"];
    step["span"]["end"]["value"]["value"] = json!(4.0);
    step["profile"]["picks"]["value"] = json!([{"target": {"kind": "native", "value": {}},
        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [7]}}}]);
    let gone = "test:design:sketch#2";
    for (arena, key) in [("sketches", "id"), ("sketch_entities", "sketch")] {
        design[arena]
            .as_array_mut()
            .unwrap()
            .retain(|row| row[key] != gone);
    }
    *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    model.ir.source = source;
    model
}

/// Answers as SolidCraft does for [`design_without_the_second_sketch`], with the slab built at
/// `built`.
#[derive(Debug)]
struct CubeAndSlab {
    built: f64,
}

impl SolidCraftEvaluator for CubeAndSlab {
    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        let live = document(design)["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|feature| feature["type"] == "extrude" && feature["suppressed"] != true)
            .count();
        let places = match live {
            0 => vec![(0.0, 10.0), (50.0, 4.0)],
            1 => vec![(0.0, 10.0)],
            _ => vec![(0.0, 10.0), (self.built, 4.0)],
        };
        let bodies: Vec<Value> = places
            .iter()
            .map(|(x, high)| {
                json!({"name": format!("Block at {x}"), "volume_mm3": 100.0 * high,
                    "area_mm2": 200.0 + 40.0 * high,
                    "faces": 6, "face_types": {"plane": 6}, "closed": true,
                    "center_of_mass": [x + 5.0, 5.0, high / 2.0],
                    "bbox": {"min": [x, 0.0, 0.0], "max": [x + 10.0, 10.0, high]}})
            })
            .collect();
        Ok(json!({"bodies": bodies, "timeline": [], "total": {"faces": 6 * places.len()}}))
    }

    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("scripted host without commands".to_owned())
    }
}

fn document(design: &[u8]) -> Value {
    let mut archive = ZipArchive::new(Cursor::new(design)).unwrap();
    serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap()
}

/// The written design and its report. `absent`: the reader says that the sketch is gone.
fn converted_without_the_second_sketch(writer: &SolidCraftWriter, absent: bool) -> (Value, Report) {
    let mut report = Report::default();
    if absent {
        report.push_coded(
            Severity::Degraded,
            "source",
            "f3d/feature.extrude-profile-sketch-absent",
            "feature \"Second\": Profile sketch absent",
        );
    }
    let mut bytes = Cursor::new(Vec::new());
    writer
        .write(&design_without_the_second_sketch(), &mut bytes, &mut report)
        .unwrap();
    (document(&bytes.into_inner()), report)
}

/// Whether the second step is an extrude of the written design.
fn extrudes_the_slab(document: &Value) -> bool {
    document["features"]
        .as_array()
        .unwrap()
        .iter()
        .any(|feature| feature["type"] == "extrude" && feature["name"] == "Second")
}

#[test]
fn a_deleted_sketch_is_replaced_only_where_the_stored_body_confirms_the_step() {
    let _integration_test = crate::parallel_test();
    let writer = |built| SolidCraftWriter::new().evaluator(Arc::new(CubeAndSlab { built }));
    let (document, report) = converted_without_the_second_sketch(&writer(50.0), true);
    assert!(extrudes_the_slab(&document), "{report:?}");
    let second = &report.outcome().unwrap().features[1];
    assert_eq!(second.status, FeatureStatus::Mapped, "{report:?}");
    assert!(!second.body_unchecked);
    assert!(document["features"]
        .to_string()
        .contains("Second outline (from the finished shape)"));
    assert!(report.losses().iter().any(|loss| {
        loss.code.as_deref() == Some("design-history/outline-from-shape")
            && loss.subject.contains("Second")
            && loss.detail.contains("it was deleted")
    }));
    // SolidCraft builds something else than the design stores after the step.
    let (document, report) = converted_without_the_second_sketch(&writer(57.0), true);
    assert!(!extrudes_the_slab(&document), "{report:?}");
}

#[test]
fn an_outline_from_the_finished_shape_is_not_used_without_a_check() {
    let _integration_test = crate::parallel_test();
    let off = SolidCraftWriter::new().verification(Verification::Off);
    for absent in [true, false] {
        let (document, report) = converted_without_the_second_sketch(&off, absent);
        assert!(!extrudes_the_slab(&document), "{report:?}");
    }
    // Nothing says that the sketch is gone, so the file may hold one that wasn't read.
    let writer = SolidCraftWriter::new().evaluator(Arc::new(CubeAndSlab { built: 50.0 }));
    let (document, report) = converted_without_the_second_sketch(&writer, false);
    assert!(!extrudes_the_slab(&document), "{report:?}");
    assert!(
        format!("{report:?}").contains("doesn't say that its sketch is gone"),
        "{report:?}"
    );
}

#[test]
fn a_text_without_letters_is_not_called_an_absent_sketch() {
    let _integration_test = crate::parallel_test();
    // No body is stored after the cut, so nothing gives the outline of its text either.
    let mut model = design(50.0, &[]);
    let source = model.ir.source.clone();
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    let design = &mut wire["design"];
    let text = "test:design:sketch-entity#100";
    design["sketch_entities"].as_array_mut().unwrap().push(
        json!({"id": text, "sketch": "test:design:sketch#2", "definition": {"kind": "defined",
            "value": {"form": {"kind": "native", "value": "f3d:text"}}},
            "roles": [], "native_options": {}, "source_settings": {}}),
    );
    let step = &mut design["features"][1]["definition"]["operation"]["value"];
    step["profile"]["picks"]["value"] =
        json!([{"target": {"kind": "sketch_entity", "value": text}}]);
    step["output"]["boolean"] = json!({"kind": "apply", "op": {"kind": "cut"}});
    *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    model.ir.source = source;
    let mut report = Report::default();
    SolidCraftWriter::new()
        .verification(Verification::Off)
        .write(&model, &mut Vec::new(), &mut report)
        .unwrap();
    let second = &report.outcome().unwrap().features[1];
    assert_eq!(second.status, FeatureStatus::Blocked, "{report:?}");
    let why = second.reason.as_deref().unwrap();
    assert!(!why.contains("absent from this design"), "{why}");
    assert!(why.contains("doesn't state the shape of a text"), "{why}");
}

#[test]
fn solidcraft_confirms_an_outline_from_the_finished_shape() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = std::env::var_os("SOLIDCRAFT_CLI") else {
        eprintln!("skipped: set SOLIDCRAFT_CLI to replay the design in SolidCraft");
        return;
    };
    let writer = SolidCraftWriter::new().verification(Verification::With(cli.into()));
    let (document, report) = converted_without_the_second_sketch(&writer, true);
    assert!(extrudes_the_slab(&document), "{report:?}");
}

/// `wire` with the ids its sketches would have from the Fusion reader.
fn with_fusion_sketch_ids(wire: &Value) -> Value {
    let text = wire
        .to_string()
        .replace("test:design:sketch#", "f3d:design:sketch#");
    serde_json::from_str(&text).unwrap()
}

/// Where the second cube's sketch is written, when it lies on a construction plane that has the
/// sketch's own origin as its anchor and the design states `starts_at` for the sketch.
fn origin_on_a_construction_plane(starts_at: Option<&str>) -> Value {
    let mut model = design(50.0, &[1, 2]);
    let source = model.ir.source.clone();
    let wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    // Only a sketch with an id of the Fusion reader can be moved to the projected origin.
    let mut wire = with_fusion_sketch_ids(&wire);
    let anchor = json!({"x": 55.0, "y": 5.0, "z": 0.0});
    let design = &mut wire["design"];
    let sketch = &mut design["sketches"][1];
    assert_eq!(sketch["id"], "f3d:design:sketch#2");
    sketch["plane"]["resolved"]["origin"] = anchor.clone();
    if let Some(stated) = starts_at {
        sketch["origin"] = json!(stated);
    }
    for entity in design["sketch_entities"].as_array_mut().unwrap() {
        if entity["sketch"] == "f3d:design:sketch#2" {
            for end in ["start", "end"] {
                let at = &mut entity["definition"]["value"]["value"][end];
                at["u"] = json!(at["u"].as_f64().unwrap() - 55.0);
                at["v"] = json!(at["v"].as_f64().unwrap() - 5.0);
            }
        }
    }
    let plane = json!({"inputs": [], "after": [], "resolved_in": {}, "resolved": {
        "origin": anchor, "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
        "x_axis": {"x": 1.0, "y": 0.0, "z": 0.0}}});
    design["features"].as_array_mut().unwrap().push(json!({
        "id": feature_id(4), "name": "Plane", "definition": {"operation": {"kind": "datum",
            "value": {"element": {"kind": "plane", "value": plane}, "native_options": {},
                "source_settings": {}}}}}));
    design["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .insert(0, json!({"kind": "feature", "value": feature_id(4)}));
    *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    model.ir.source = source;
    let mut bytes = Cursor::new(Vec::new());
    SolidCraftWriter::new()
        .verification(Verification::Off)
        .write(&model, &mut bytes, &mut Report::default())
        .unwrap();
    let mut package = ZipArchive::new(bytes).unwrap();
    let document: Value =
        serde_json::from_reader(package.by_name("document.json").unwrap()).unwrap();
    let sketches: Vec<Value> = document["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|feature| feature["type"] == "sketch")
        .map(|feature| feature["plane"]["plane"]["origin"].clone())
        .collect();
    assert_eq!(sketches.len(), 2, "{document}");
    sketches[1].clone()
}

#[test]
fn a_sketch_keeps_the_origin_its_design_states_on_a_plane_with_the_same_anchor() {
    let _integration_test = crate::parallel_test();
    for stated in ["stored", "design_origin_foot"] {
        assert_eq!(
            origin_on_a_construction_plane(Some(stated)),
            json!([55.0, 5.0, 0.0]),
            "{stated}"
        );
    }
    // Without that statement the older reading stays: the model origin projected onto the plane.
    assert_eq!(origin_on_a_construction_plane(None), json!([0.0, 0.0, 0.0]));
}

/// The design file of a cube and a loft from a circle of radius 6 mm on XY to one of radius 3 mm
/// on a construction plane 20 mm above it. The upper sketch starts at that plane's anchor,
/// (80, 12, 20), and its circle lies 2 mm along X and -2 mm along Y from there.
fn loft_to_a_construction_plane() -> Vec<u8> {
    let mut model = design(50.0, &[]);
    let source = model.ir.source.clone();
    let wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    let mut wire = with_fusion_sketch_ids(&wire);
    let design = &mut wire["design"];
    let anchor = json!({"x": 80.0, "y": 12.0, "z": 20.0});

    let sketches = design["sketches"].as_array_mut().unwrap();
    sketches[1]["origin"] = json!("stored");
    let mut upper = sketches[1].clone();
    upper["id"] = json!("f3d:design:sketch#3");
    upper["name"] = json!("Sketch 3");
    upper["plane"]["resolved"]["origin"] = anchor.clone();
    sketches.push(upper);

    let entities = design["sketch_entities"].as_array_mut().unwrap();
    entities.retain(|entity| entity["sketch"] == "f3d:design:sketch#1");
    for (n, at, radius) in [(2, [50.0, 5.0], 6.0), (3, [2.0, -2.0], 3.0)] {
        entities.push(json!({"id": format!("test:design:sketch-entity#{n}0"),
            "sketch": format!("f3d:design:sketch#{n}"),
            "definition": {"kind": "free", "value": {"kind": "circle", "value": {
                "center": {"u": at[0], "v": at[1]}, "radius": radius}}},
            "roles": [], "native_options": {}, "source_settings": {}}));
    }

    let section = |n: usize| {
        json!({"form": {"kind": "profile", "at": {"kind": "input"},
            "picks": {"kind": "named", "value": [{"target": {"kind": "sketch",
                "value": format!("f3d:design:sketch#{n}")}}]}}})
    };
    let features = design["features"].as_array_mut().unwrap();
    features[1]["definition"]["operation"] = json!({"kind": "loft", "value": {
        "sections": [section(2), section(3)], "cross": [], "guides": [],
        "shape": {"closed": {"kind": "literal", "value": false}},
        "output": {"body": {"kind": "solid"}, "boolean": {"kind": "new_body"}},
        "native_options": {}, "source_settings": {}}});
    features.push(
        json!({"id": feature_id(4), "name": "Plane", "definition": {"operation": {
        "kind": "datum", "value": {"element": {"kind": "plane", "value": {
            "inputs": [], "after": [], "resolved_in": {}, "resolved": {
                "origin": anchor, "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
                "x_axis": {"x": 1.0, "y": 0.0, "z": 0.0}}}},
            "native_options": {}, "source_settings": {}}}}}),
    );
    design["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .insert(0, json!({"kind": "feature", "value": feature_id(4)}));

    *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    model.ir.source = source;
    let mut bytes = Cursor::new(Vec::new());
    SolidCraftWriter::new()
        .verification(Verification::Off)
        .write(&model, &mut bytes, &mut Report::default())
        .unwrap();
    bytes.into_inner()
}

#[test]
fn a_loft_runs_to_the_section_where_its_sketch_starts_on_a_construction_plane() {
    let _integration_test = crate::parallel_test();
    let mut package = ZipArchive::new(Cursor::new(loft_to_a_construction_plane())).unwrap();
    let document: Value =
        serde_json::from_reader(package.by_name("document.json").unwrap()).unwrap();
    let features = document["features"].as_array().unwrap();
    let loft = features
        .iter()
        .find(|feature| feature["type"] == "loft")
        .unwrap();
    // The center of each section's circle in the model, in the order of the sections.
    let centers: Vec<[f64; 3]> = loft["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|section| {
            let sketch = features
                .iter()
                .find(|feature| feature["id"] == section["sketch"])
                .unwrap();
            let circle = &sketch["sketch"]["curves"][0];
            assert_eq!(circle["type"], "circle", "{sketch}");
            let id = format!("p{}", circle["c"]);
            let points = sketch["sketch"]["points"].as_array().unwrap();
            let center = &points.iter().find(|point| point["id"] == id).unwrap()["pos"];
            let plane = &sketch["plane"];
            let named = plane["type"] == "origin";
            assert!(!named || plane["name"] == "XY", "{plane}");
            std::array::from_fn(|k| {
                let across = |u: f64, v: f64| {
                    center[0].as_f64().unwrap() * u + center[1].as_f64().unwrap() * v
                };
                if named {
                    return across(f64::from(k == 0), f64::from(k == 1));
                }
                let part = |key: &str| plane["plane"][key][k].as_f64().unwrap();
                part("origin") + across(part("x_dir"), part("y_dir"))
            })
        })
        .collect();
    let expected = [[50.0, 5.0, 0.0], [82.0, 10.0, 20.0]];
    assert_eq!(centers.len(), expected.len());
    for (at, want) in centers.iter().flatten().zip(expected.iter().flatten()) {
        assert!((at - want).abs() < 1e-9, "{centers:?}");
    }
}
