#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
use dutchman_core::Writer;
use serde_json::{json, Value};

use super::*;
use crate::{SolidCraftEvaluator, SolidCraftVersion, SolidCraftWriter, Verification};

/// A SolidCraft that opens every design as one closed solid of this volume and size.
#[derive(Debug)]
struct Host {
    volume: f64,
    size: f64,
    area: f64,
    calls: Mutex<usize>,
}

impl SolidCraftEvaluator for Host {
    fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        *self.calls.lock().unwrap() += 1;
        Ok(json!({"bodies": [{
            "name": "Body", "volume_mm3": self.volume, "area_mm2": self.area, "closed": true,
            "faces": 6, "bbox": {"min": [0.0, 0.0, 0.0], "max": [self.size; 3]},
        }], "timeline": []}))
    }

    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("No commands expected".to_owned())
    }
}

fn cube() -> Model {
    Model {
        ir: cadmpeg_ir::examples::unit_cube().unwrap().into(),
        fidelity: None,
        name: "Synthetic cube".to_owned(),
        source_file: None,
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        merge_bodies: false,
        openscad: None,
        preview: None,
        linked_copies: Default::default(),
    }
}

/// The cube with a closed display mesh of its six faces.
fn meshed() -> Model {
    let mut model = cube();
    let body = model.ir.geometry.bodies[0].id.clone();
    for index in 0..6 {
        let (axis, end) = (index / 2, [0.0, 10.0][index % 2]);
        let vertices = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]
            .into_iter()
            .map(|(u, v)| {
                let mut at = [0.0; 3];
                at[axis] = end;
                at[(axis + 1) % 3] = u;
                at[(axis + 2) % 3] = v;
                Point3::new(at[0], at[1], at[2])
            })
            .collect();
        let mesh = TessellationMesh::List {
            vertices,
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let id = format!("synthetic:display:tessellation#{index}");
        let face = model.ir.geometry.faces[index].id.clone();
        model.ir.model.tessellations.push(
            Tessellation::new(id.try_into().unwrap(), mesh, Vec::new())
                .unwrap()
                .with_of(Meshed::Body {
                    body: body.clone(),
                    faces: vec![face],
                }),
        );
    }
    model
}

/// Writes `model` for a SolidCraft that opens it so, and counts its evaluations.
fn write(model: &Model, volume: f64, size: f64, verify: bool) -> (Report, usize) {
    write_with_area(model, volume, size, 600.0, verify)
}

fn write_with_area(
    model: &Model,
    volume: f64,
    size: f64,
    area: f64,
    verify: bool,
) -> (Report, usize) {
    let host = Arc::new(Host {
        volume,
        size,
        area,
        calls: Mutex::new(0),
    });
    let mut writer = SolidCraftWriter::new()
        .import_only(true)
        .target_version(Some(SolidCraftVersion::default()))
        .evaluator(host.clone());
    if !verify {
        writer = writer.verification(Verification::Off);
    }
    let mut report = Report::default();
    let mut bytes = Vec::new();
    writer.write(model, &mut bytes, &mut report).unwrap();
    assert!(!bytes.is_empty());
    let calls = *host.calls.lock().unwrap();
    (report, calls)
}

fn codes(report: &Report) -> Vec<&str> {
    report
        .losses()
        .iter()
        .filter_map(|loss| loss.code.as_deref())
        .filter(|code| [DIFFERS, NOT_COMPARED, OTHER_SIZE].contains(code))
        .collect()
}

#[test]
fn a_wrongly_trimmed_solid_is_reported_with_both_volumes() {
    let (report, _) = write(&meshed(), 895.0, 10.0, true);
    assert_eq!(codes(&report), [DIFFERS]);
    let message = report.incomplete_message().unwrap();
    for part in ["\"Synthetic cube\"", "895.000 mm³", "1000.000 mm³"] {
        assert!(message.contains(part), "{message}");
    }
}

#[test]
fn a_right_solid_is_silent() {
    let (report, _) = write(&meshed(), 1000.0, 10.0, true);
    assert!(codes(&report).is_empty());
    assert_eq!(report.incomplete_message(), None);
}

#[test]
fn a_file_without_a_reference_says_that_nothing_was_compared() {
    let (report, _) = write(&cube(), 895.0, 10.0, true);
    assert_eq!(codes(&report), [NOT_COMPARED]);
    assert_eq!(report.incomplete_message(), None);
}

#[test]
fn a_mesh_of_another_size_raises_no_alarm() {
    let (report, _) = write(&meshed(), 895.0, 10.5, true);
    assert_eq!(codes(&report), [OTHER_SIZE]);
    assert_eq!(report.incomplete_message(), None);
}

#[test]
fn the_comparison_measures_nothing_again_and_respects_no_verify() {
    let (_, with) = write(&meshed(), 895.0, 10.0, true);
    let (_, without) = write(&cube(), 895.0, 10.0, true);
    assert!(with > 0);
    assert_eq!(with, without);
    let (report, calls) = write(&meshed(), 895.0, 10.0, false);
    assert_eq!(calls, 0);
    assert!(codes(&report).is_empty());
    assert_eq!(report.incomplete_message(), None);
}

#[test]
fn a_part_smaller_than_its_display_mesh_is_said_once() {
    let mut model = meshed();
    model.preview = Some(dutchman_core::Preview {
        size: [10.0; 3],
        area: 600.0,
        corners: [10.0; 3],
        apart: 0.0,
    });
    let (report, _) = write_with_area(&model, 895.0, 10.0, 500.0, true);
    assert!(codes(&report).is_empty());
    let message = report.incomplete_message().unwrap();
    assert!(message.contains("preview in the file"), "{message}");
    assert!(!message.contains("mm³"), "{message}");
}

/// A SolidCraft that opens nothing.
#[derive(Debug)]
struct Closed;

impl SolidCraftEvaluator for Closed {
    fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        Err("synthetic failure".to_owned())
    }

    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("No commands expected".to_owned())
    }
}

#[test]
fn a_result_that_is_not_opened_says_that_nothing_was_compared() {
    let writer = SolidCraftWriter::new()
        .import_only(true)
        .target_version(Some(SolidCraftVersion::default()))
        .evaluator(Arc::new(Closed));
    for (model, expected) in [(meshed(), vec![NOT_COMPARED]), (cube(), Vec::new())] {
        let mut report = Report::default();
        writer.write(&model, &mut Vec::new(), &mut report).unwrap();
        assert_eq!(codes(&report), expected);
    }
}

fn solid(volume: f64, sides: [f64; 3]) -> Solid {
    Solid {
        volume,
        slack: 0.0,
        sides: Some(sides),
    }
}

fn wanted(name: &str, volume: f64, error: f64, sides: [f64; 3]) -> SourceSolid {
    SourceSolid {
        name: Some(name.to_owned()),
        volume,
        error,
        sides: Some((sides, 0.0)),
    }
}

#[test]
fn several_solids_are_paired_by_size_and_the_wrong_one_is_named() {
    let source = SourceShape {
        source: ShapeSource::DisplayMesh,
        solids: vec![
            wanted("Base", 1000.0, 0.0, [10.0; 3]),
            wanted("Lid", 200.0, 0.0, [2.0, 10.0, 10.0]),
        ],
    };
    let base = solid(1000.0, [10.0; 3]);
    assert_eq!(
        judge(&source, &[solid(200.0, [2.0, 10.0, 10.0]), base]),
        Found::Same
    );
    let Found::Differs(volumes) = judge(&source, &[solid(150.0, [2.0, 10.0, 10.0]), base]) else {
        panic!("the lid's volume differs");
    };
    assert_eq!(volumes.len(), 1);
    assert_eq!(volumes[0].body.as_deref(), Some("Lid"));
    assert_eq!((volumes[0].written, volumes[0].source), (150.0, 200.0));
    assert!(matches!(judge(&source, &[base]), Found::NotCompared(_)));
}

#[test]
fn a_difference_within_the_error_of_a_coarse_mesh_is_silent() {
    let source = |error| SourceShape {
        source: ShapeSource::DisplayMesh,
        solids: vec![wanted("Pin", 950.0, error, [10.0; 3])],
    };
    let written = [solid(1000.0, [10.0; 3])];
    assert_eq!(judge(&source(60.0), &written), Found::Same);
    assert!(matches!(judge(&source(10.0), &written), Found::Differs(_)));
}

#[test]
fn a_stated_volume_covers_all_solids_together() {
    let source = SourceShape {
        source: ShapeSource::StatedVolume,
        solids: vec![SourceSolid {
            name: None,
            volume: 1200.0,
            error: 0.0,
            sides: None,
        }],
    };
    let base = solid(1000.0, [10.0; 3]);
    let lid = |volume| solid(volume, [2.0, 10.0, 10.0]);
    assert_eq!(judge(&source, &[base, lid(200.0)]), Found::Same);
    assert!(matches!(
        judge(&source, &[base, lid(150.0)]),
        Found::Differs(_)
    ));
}
