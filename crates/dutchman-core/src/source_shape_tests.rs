#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::declared_measures::DeclaredMeasure;
use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides};
use cadmpeg_ir::design::evaluation::CurrentState;
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId};
use cadmpeg_ir::design::refs::{Evaluated, Position, StateRef};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::ids::DeclaredMeasureId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh};

use super::*;
use crate::{Severity, Stage};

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

/// The points and the triangles of a mesh.
type Mesh = (Vec<[f64; 3]>, Vec<[u32; 3]>);

/// One mesh of two triangles for each side of a cube with this edge length. The winding is
/// mixed on purpose: a source does not have to keep one.
fn sides(size: f64) -> Vec<Mesh> {
    let mut sides = Vec::new();
    for axis in 0..3 {
        for end in [0.0, size] {
            let corner = |u: f64, v: f64| {
                let mut at = [0.0; 3];
                at[axis] = end;
                at[(axis + 1) % 3] = u;
                at[(axis + 2) % 3] = v;
                at
            };
            sides.push((
                vec![
                    corner(0.0, 0.0),
                    corner(size, 0.0),
                    corner(size, size),
                    corner(0.0, size),
                ],
                vec![[0, 1, 2], [0, 3, 2]],
            ));
        }
    }
    sides
}

fn meshed(size: f64) -> Model {
    let mut model = cube();
    let body = model.ir.geometry.bodies[0].id.clone();
    for (index, (vertices, triangles)) in sides(size).into_iter().enumerate() {
        let mesh = TessellationMesh::List {
            vertices: vertices
                .into_iter()
                .map(|[x, y, z]| Point3::new(x, y, z))
                .collect(),
            triangles,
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

fn refused(model: &Model) -> String {
    SourceShape::of(model, &Report::default()).unwrap_err()
}

fn configuration(model: &Model, ordinal: u32) -> DesignConfiguration {
    DesignConfiguration {
        id: configuration_id(ordinal),
        scope: model.ir.model.product_definitions[0].id.clone(),
        name: None,
        position: Some(ordinal),
        parent: None,
        comment: None,
        overrides: Overrides::default(),
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        unstated: None,
        native_ref: None,
    }
}

fn configuration_id(ordinal: u32) -> ConfigurationId {
    ConfigurationId::try_from(format!("test:design:configuration#{ordinal}")).unwrap()
}

fn start() -> Position {
    Position::Start(ContainerId::try_from("test:design:container#1").unwrap())
}

fn scope(model: &Model) -> DesignScope {
    DesignScope {
        definition: model.ir.model.product_definitions[0].id.clone(),
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    }
}

fn state_volume(model: &mut Model, target: DeclaredTarget, basis: Option<MeasureBasis>) {
    let mut measure = DeclaredMeasure::new(
        DeclaredMeasureId::try_from("synthetic:model:declared-measure#volume").unwrap(),
        target,
        DeclaredQuantity::Volume {
            value: FiniteReal::new(1000.0).unwrap(),
        },
    );
    measure.basis = basis;
    model.ir.model.declared_measures = vec![measure];
}

fn whole(model: &Model) -> DeclaredTarget {
    DeclaredTarget::Bodies {
        bodies: vec![model.ir.geometry.bodies[0].id.clone()],
    }
}

#[test]
fn a_closed_mesh_gives_the_volume_and_the_box() {
    let shape = SourceShape::of(&meshed(10.0), &Report::default()).unwrap();
    assert_eq!(shape.source, ShapeSource::DisplayMesh);
    let [solid] = shape.solids.as_slice() else {
        panic!("{shape:?}");
    };
    assert!((solid.volume - 1000.0).abs() < 1e-9, "{solid:?}");
    assert!((solid.area.unwrap() - 600.0).abs() < 1e-9, "{solid:?}");
    // Flat faces: only the rounding of single precision is left.
    assert!(solid.error < 0.01, "{solid:?}");
    let (sides, error) = solid.sides.unwrap();
    assert_eq!(sides, [10.0; 3]);
    assert!(error < 1e-4);
}

#[test]
fn a_stale_mesh_is_no_reference() {
    assert_eq!(refused(&meshed(11.0)), OLD_MESH);
    // The source flags its own state as older than an edit.
    let mut model = meshed(10.0);
    let mut scope = scope(&model);
    scope.current = vec![CurrentState {
        at: start(),
        bodies: Vec::new(),
        poses: BTreeMap::new(),
        status: EvaluationStatus::Stale,
        native_ref: None,
    }];
    model.ir.design.scopes = vec![scope];
    assert_eq!(refused(&model), OLD_MESH);
    model.ir.design.scopes[0].current[0].status = EvaluationStatus::Current;
    assert!(SourceShape::of(&model, &Report::default()).is_ok());
}

#[test]
fn an_open_mesh_is_no_reference() {
    let mut model = meshed(10.0);
    let mesh = &model.ir.model.tessellations[0];
    let of = mesh.of.clone();
    let open = TessellationMesh::List {
        vertices: mesh.vertices().iter().map(|at| at.get()).collect(),
        triangles: mesh.triangles()[..1].to_vec(),
    };
    model.ir.model.tessellations[0] = Tessellation::new(mesh.id.clone(), open, Vec::new())
        .unwrap()
        .with_of(of);
    assert_eq!(refused(&model), OPEN_MESH);
    // A face without a mesh.
    let mut model = meshed(10.0);
    model.ir.model.tessellations.pop();
    assert_eq!(refused(&model), OTHER_FACES);
}

#[test]
fn several_configurations_need_a_known_active_one() {
    let mut model = meshed(10.0);
    model.ir.design.configurations = vec![configuration(&model, 0), configuration(&model, 1)];
    assert!(refused(&model).contains("another configuration"));
    let mut scope = scope(&model);
    scope.active_configuration = Some(configuration_id(0));
    model.ir.design.scopes = vec![scope];
    assert!(SourceShape::of(&model, &Report::default()).is_ok());
    // The reader could not tell which configuration the bodies belong to.
    let mut report = Report::default();
    report.push_coded_at(
        Stage::Decode,
        Severity::Degraded,
        "configuration",
        OTHER_SHAPE[1],
        "synthetic",
    );
    assert!(SourceShape::of(&model, &report)
        .unwrap_err()
        .contains("another configuration"));
}

#[test]
fn a_mesh_of_another_state_is_no_reference() {
    let mut model = meshed(10.0);
    for mesh in &mut model.ir.model.tessellations {
        mesh.state = Some(StateRef {
            configuration: Some(configuration_id(1)),
            of: Evaluated::State(start()),
        });
    }
    assert_eq!(refused(&model), NO_REFERENCE);
}

#[test]
fn surface_and_hidden_bodies_are_no_reference() {
    let mut model = meshed(10.0);
    model.ir.geometry.bodies[0].kind = BodyKind::Sheet;
    assert!(refused(&model).contains("surface or wire bodies"));
    let mut model = meshed(10.0);
    model.ir.geometry.bodies[0].visible = Some(false);
    assert!(refused(&model).contains("hidden bodies"));
}

#[test]
fn only_a_volume_written_for_checking_these_solids_counts() {
    let mut model = cube();
    let target = whole(&model);
    state_volume(&mut model, target, Some(MeasureBasis::Validation));
    let shape = SourceShape::of(&model, &Report::default()).unwrap();
    assert_eq!(shape.source, ShapeSource::StatedVolume);
    assert_eq!(shape.solids[0].volume, 1000.0);

    // A saved mass property can be older than the last edit.
    for basis in [Some(MeasureBasis::Cache), None] {
        let target = whole(&model);
        state_volume(&mut model, target, basis);
        assert_eq!(refused(&model), NO_REFERENCE);
    }
    // Values of another configuration.
    let target = DeclaredTarget::State(StateRef {
        configuration: Some(configuration_id(1)),
        of: Evaluated::State(start()),
    });
    state_volume(&mut model, target, Some(MeasureBasis::Validation));
    assert_eq!(refused(&model), NO_REFERENCE);
}

#[test]
fn releasing_the_mesh_keeps_its_measures() {
    let mut model = meshed(10.0);
    let before = SourceShape::of(&model, &Report::default()).unwrap();
    let mut report = Report::default();
    // Reading an assembly can release a part more than once.
    crate::assembly::release_solidworks_display(&mut model, &mut report);
    crate::assembly::release_solidworks_display(&mut model, &mut report);
    assert!(model.ir.model.tessellations.is_empty());
    assert_eq!(SourceShape::of(&model, &report), Ok(before));
    // Two parts with the same body ids leave it open whose measures they are.
    crate::assembly::release_solidworks_display(&mut meshed(10.0), &mut report);
    assert_eq!(SourceShape::of(&model, &report), Err(NO_REFERENCE.into()));
}

#[test]
fn a_report_taken_over_under_a_file_name_keeps_the_measures() {
    let mut model = meshed(10.0);
    let before = SourceShape::of(&model, &Report::default()).unwrap();
    let mut member = Report::default();
    crate::assembly::release_solidworks_display(&mut model, &mut member);
    let mut report = Report::default();
    report.append_prefixed(member, "synthetic member");
    assert_eq!(SourceShape::of(&model, &report), Ok(before));
}

/// A cylinder of radius 10 and height 20 drawn with `count` facets around, one mesh each for
/// its side, bottom, and top.
fn cylinder(count: u32) -> Drawn {
    let ring: Vec<[f64; 3]> = [0.0, 20.0]
        .into_iter()
        .flat_map(|z| {
            (0..count).map(move |step| {
                let turn = std::f64::consts::TAU * f64::from(step) / f64::from(count);
                [10.0 * turn.cos(), 10.0 * turn.sin(), z]
            })
        })
        .collect();
    let side: Vec<[u32; 3]> = (0..count)
        .flat_map(|step| {
            let next = (step + 1) % count;
            [
                [step, next, count + next],
                [step, count + next, count + step],
            ]
        })
        .collect();
    let cap = |from: u32| {
        (1..count - 1)
            .map(|step| [from, from + step, from + step + 1])
            .collect::<Vec<_>>()
    };
    let mut drawn = Drawn::default();
    for triangles in [side, cap(0), cap(count)] {
        drawn
            .add(None, ring.clone(), &triangles, Vec::new(), None)
            .unwrap();
    }
    drawn
}

#[test]
fn coarse_facets_on_a_curved_face_widen_the_error() {
    let exact = std::f64::consts::PI * 100.0 * 20.0;
    for count in [4, 6, 12, 24, 96] {
        let solid = cylinder(count).measure(2).unwrap();
        assert!(solid.volume < exact);
        assert!(exact - solid.volume <= solid.error, "{count}: {solid:?}");
    }
    // A fine mesh stays a useful reference.
    let fine = cylinder(96).measure(2).unwrap();
    assert!(fine.error < 0.005 * exact, "{fine:?}");
}

#[test]
fn a_curved_face_drawn_flat_is_no_reference() {
    // Three planes at most, so one of the flat meshes would have to be a curved face.
    let mut drawn = Drawn::default();
    for (vertices, triangles) in sides(10.0) {
        drawn
            .add(None, vertices, &triangles, Vec::new(), None)
            .unwrap();
    }
    assert!(drawn.measure(6).is_ok());
    assert_eq!(drawn.measure(5), Err(COARSE_MESH));
}
