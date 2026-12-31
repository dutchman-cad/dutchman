#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::f64::consts::PI;
use std::time::Duration;

use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
    SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
use dutchman_core::{Check, SourceSolid};

use super::*;
use crate::shape::tests::{assembly, meshed, named, write_boxed, write_with_area};

const RADIUS: f64 = 3.0;

/// How high the mesh of the ball face rises over its flat edge, and what that adds.
const RISE: f64 = 0.01;
const VOLUME: f64 = 1000.0 + 100.0 * RISE / 3.0;

/// The meshed cube with one face on a turned circle around the corner of the cube at the
/// origin. The face's edge passes through that center, so no axis shows its side.
fn balled() -> Model {
    let mut model = meshed();
    let geometry = &mut model.ir.geometry;
    let through_origin = |surface: &cadmpeg_ir::geometry::Surface| {
        let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry.solved() else {
            return false;
        };
        let origin = plane.origin().get().vector_from(Point3::new(0.0, 0.0, 0.0));
        origin.dot(*plane.frame().axis().as_raw()).abs() < 1e-9
    };
    let slot = geometry.surfaces.iter().position(through_origin).unwrap();
    let owner = geometry.surfaces[slot].id.clone();
    geometry.surfaces[slot].geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    let face = geometry
        .faces
        .iter()
        .find(|face| face.surface == owner)
        .unwrap()
        .id
        .clone();
    let along = Vector3::new(0.0, 1.0, 0.0);
    let profile = CurveId::mint("test:model:curve#profile").unwrap();
    geometry.curves.push(Curve {
        parameter_range: None,
        id: profile.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                along,
                RADIUS,
            )
            .unwrap(),
        )),
        source_object: None,
    });
    let turned =
        AxisRevolutionSurfaceConstruction::try_new(profile, Point3::new(0.0, 0.0, 0.0), along)
            .unwrap();
    geometry
        .add_procedural_surface(
            &owner,
            ProceduralSurface::new(
                ProceduralSurfaceId::mint("test:model:procedural-surface#turned").unwrap(),
                ProceduralSurfaceDefinition::AxisRevolution(turned),
                Some(RecordBounds::try_new([None, Some(0.0), None, Some(PI)]).unwrap()),
            ),
        )
        .unwrap();
    // The mesh of that face rises to a point in its middle: a face drawn flat would not tell
    // how far the mesh is off.
    let mesh = model
        .ir
        .model
        .tessellations
        .iter_mut()
        .find(|mesh| matches!(&mesh.of, Meshed::Body { faces, .. } if faces[..] == [face.clone()]))
        .unwrap();
    let mut vertices: Vec<Point3> = mesh.vertices().iter().map(|at| at.get()).collect();
    let middle = vertices
        .iter()
        .fold([0.0; 3], |sum, at| {
            [sum[0] + at.x, sum[1] + at.y, sum[2] + at.z]
        })
        .map(|sum| {
            let at = sum / 4.0;
            // Out of the cube on the axis the side is across.
            match at {
                0.0 => -RISE,
                10.0 => 10.0 + RISE,
                at => at,
            }
        });
    vertices.push(Point3::new(middle[0], middle[1], middle[2]));
    let of = mesh.of.clone();
    *mesh = Tessellation::new(
        mesh.id.clone(),
        TessellationMesh::List {
            vertices,
            triangles: vec![[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
        },
        Vec::new(),
    )
    .unwrap()
    .with_of(of);
    model
}

#[test]
fn a_mesh_that_agrees_confirms_a_ball_face() {
    let model = balled();
    assert_eq!(doubtful(&model).len(), 1);
    let (report, _) = write_with_area(&model, VOLUME, 10.0, 600.0, true);
    assert_eq!(report.incomplete_message(), None);
}

#[test]
fn a_mesh_that_differs_makes_a_ball_face_partial() {
    let model = balled();
    let ball = doubtful(&model)[0].volume();
    for (volume, area, why) in [
        (VOLUME - ball, 600.0, "another volume"),
        (VOLUME, 560.0, "another area"),
    ] {
        let (report, _) = write_with_area(&model, volume, 10.0, area, true);
        let said = report.incomplete_message().unwrap();
        for part in ["the ball face of \"Synthetic cube\"", "radius 3 mm", why] {
            assert!(said.contains(part), "{said}");
        }
        assert!(matches!(report.outcome().unwrap().check, Check::Partial(_)));
    }
}

#[test]
fn a_ball_face_without_a_mesh_is_partial() {
    let mut model = balled();
    model.ir.model.tessellations.clear();
    let (report, _) = write_with_area(&model, VOLUME, 10.0, 600.0, true);
    let said = report.incomplete_message().unwrap();
    assert!(said.contains("radius 3 mm around (0, 0, 0)"), "{said}");
    assert!(said.contains("keeps no display mesh"), "{said}");
    // Without a check nothing is claimed either.
    let (report, _) = write_with_area(&model, VOLUME, 10.0, 600.0, false);
    assert_eq!(report.incomplete_message(), None);
}

#[test]
fn a_part_with_a_ball_face_is_opened_by_itself_in_an_assembly() {
    let model = assembly(vec![named(balled(), "Knob")], &[(0, false)]);
    let minute = Duration::from_secs(60);
    let (report, opened) = write_boxed(&model, &[VOLUME], &[], &[VOLUME], minute);
    assert_eq!(opened, 1);
    assert_eq!(report.incomplete_message(), None);
    let mut without = balled();
    without.ir.model.tessellations.clear();
    let model = assembly(vec![named(without, "Knob")], &[(0, false)]);
    let (report, _) = write_boxed(&model, &[VOLUME], &[], &[VOLUME], minute);
    let said = report.incomplete_message().unwrap();
    assert!(said.contains("the ball face of \"Knob\""), "{said}");
}

fn ball(radius: f64) -> BallFace {
    BallFace {
        radius,
        center: [0.0; 3],
    }
}

#[test]
fn a_mesh_confirms_only_balls_larger_than_its_own_error() {
    let source = |error| SourceShape {
        source: ShapeSource::DisplayMesh,
        solids: vec![SourceSolid {
            name: None,
            volume: 1000.0,
            error,
            area: Some(600.0),
            area_error: 0.0,
            sides: Some(([10.0; 3], 0.0)),
        }],
    };
    let solids = [Solid {
        volume: 1000.0,
        slack: 0.0,
        area: Some(600.0),
        sides: Some([10.0; 3]),
    }];
    // A ball of radius 1 holds 4.19 mm³.
    let why = |error| unconfirmed(&[ball(1.0)], Ok(&source(error)), &solids);
    assert_eq!(why(1.9), None);
    assert!(why(2.1).unwrap().contains("too coarse"));
}

#[test]
fn ball_faces_that_can_cancel_out_are_not_told_apart() {
    assert!(told_apart(&[ball(1.0), ball(2.0)], 1.0));
    assert!(!told_apart(&[ball(1.0), ball(1.0)], 1.0));
    assert!(!told_apart(&vec![ball(1.0); MAX_BALLS + 1], 0.0));
}
