//! Faces on an ellipse turned about one of its own axes.
//!
//! Half of the ellipse makes the whole surface. Turned whole, it covers the surface twice, with
//! opposite sides, and a reader of the STEP text can take the inside for the outside: a dome is
//! then cut out of the solid instead of added to it. cadmpeg writes the half that the source
//! names. Where it can't tell which half that is, it writes the whole ellipse and says so.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{ProceduralSurface, SolvedCurveGeometry};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::CadIr;
use dutchman_core::Model;

/// cadmpeg's code for a turned closed profile written whole, though the source bounds it.
const WHOLE_PROFILE: &str = "step/geometry.revolution-profile-bounds-omitted";

/// How far the ellipse's center may be off the axis it turns about, in millimeters, and how far
/// the axis may lean from the ellipse's own, as a sine.
const SYMMETRY: f64 = 1e-6;

/// The most bodies planned one at a time to find which the writer's note is about.
const MAX_SOLO_PLANS: usize = 32;

/// The bodies of `model` that its STEP text gives a surface covered twice.
pub(super) fn covered_twice(model: &Model) -> HashSet<BodyId> {
    let bodies = turned_about_themselves(&model.ir);
    if bodies.is_empty() || !written_whole(model) {
        return HashSet::new();
    }
    if bodies.len() == 1 || bodies.len() > MAX_SOLO_PLANS {
        return bodies;
    }
    // The note counts surfaces without naming them. A body that can't be taken out on its own
    // stays in question.
    bodies
        .into_iter()
        .filter(|body| {
            dutchman_core::with_bodies(model, &[body.as_str()], model.name.clone())
                .map_or(true, |alone| written_whole(&alone))
        })
        .collect()
}

fn written_whole(model: &Model) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::geometry_plan_checked(model, false).is_ok_and(|plan| {
            plan.report()
                .losses
                .iter()
                .any(|loss| loss.code.to_string() == WHOLE_PROFILE)
        })
    }))
    .unwrap_or(false)
}

/// The bodies with a face on an ellipse that turns about one of its own axes.
fn turned_about_themselves(ir: &CadIr) -> HashSet<BodyId> {
    let geometry = &ir.geometry;
    let turned: HashSet<_> = geometry
        .procedural_surfaces
        .iter()
        .filter(|surface| turns_about_itself(ir, surface))
        .map(|surface| &surface.id)
        .collect();
    if turned.is_empty() {
        return HashSet::new();
    }
    let surfaces: HashSet<_> = geometry
        .surfaces
        .iter()
        .filter(|surface| {
            surface
                .geometry
                .procedural_construction()
                .is_some_and(|construction| turned.contains(construction))
        })
        .map(|surface| &surface.id)
        .collect();
    let bodies: HashMap<_, _> = geometry
        .regions
        .iter()
        .flat_map(|region| {
            region
                .stated_shells()
                .map(move |shell| (shell, &region.body))
        })
        .collect();
    geometry
        .faces
        .iter()
        .filter(|face| surfaces.contains(&face.surface))
        .filter_map(|face| bodies.get(&face.shell).map(|body| (*body).clone()))
        .collect()
}

fn turns_about_itself(ir: &CadIr, surface: &ProceduralSurface) -> bool {
    let ProceduralSurfaceDefinition::AxisRevolution(turned) = surface.definition() else {
        return false;
    };
    if surface.record_bounds().is_none() {
        return false;
    }
    let Some(SolvedCurveGeometry::Ellipse(ellipse)) = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *turned.directrix())
        .and_then(|curve| curve.geometry.solved())
    else {
        return false;
    };
    let axis = *turned.axis_direction().as_raw();
    let off = ellipse
        .center()
        .get()
        .vector_from(turned.axis_origin().get())
        .cross(axis)
        .norm();
    let major = *ellipse.frame().reference().as_raw();
    let across = axis.dot(*ellipse.frame().axis().as_raw()).abs();
    off <= SYMMETRY
        && across <= SYMMETRY
        && (axis.cross(major).norm() <= SYMMETRY || axis.dot(major).abs() <= SYMMETRY)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use std::f64::consts::PI;

    use cadmpeg_ir::geometry::analytic::EllipseCurve;
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, RecordBounds, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use dutchman_core::{Check, Mode, Outcome, Report, Severity};

    use super::*;

    const Y: Vector3 = Vector3 {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    const LEANING: Vector3 = Vector3 {
        x: 0.6,
        y: 0.8,
        z: 0.0,
    };
    /// Bounds that give all four positions, which name no part of the profile.
    const UNCLEAR: Option<[Option<f64>; 4]> = Some([Some(0.0), Some(0.0), Some(PI), Some(PI)]);

    /// A cube with one face on the ellipse around the origin with radii 5 along y and 4 along
    /// x, turned about the line through (`axis_x`, 0, 0) along `axis`.
    fn domed(axis_x: f64, axis: Vector3, bounds: Option<[Option<f64>; 4]>) -> Model {
        let mut model = Model {
            name: "Block".to_owned(),
            source_step: None,
            ..crate::testing::cube()
        };
        let geometry = &mut model.ir.geometry;
        geometry.bodies[0].name = Some("Housing".to_owned());
        let profile = CurveId::mint("test:model:curve#profile").unwrap();
        geometry.curves.push(Curve {
            parameter_range: None,
            id: profile.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
                EllipseCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Y,
                    5.0,
                    4.0,
                )
                .unwrap(),
            )),
            source_object: None,
        });
        let owner = geometry.faces[0].surface.clone();
        geometry
            .surfaces
            .iter_mut()
            .find(|surface| surface.id == owner)
            .unwrap()
            .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        let turned = AxisRevolutionSurfaceConstruction::try_new(
            profile,
            Point3::new(axis_x, 0.0, 0.0),
            axis,
        )
        .unwrap();
        geometry
            .add_procedural_surface(
                &owner,
                ProceduralSurface::new(
                    ProceduralSurfaceId::mint("test:model:procedural-surface#turned").unwrap(),
                    ProceduralSurfaceDefinition::AxisRevolution(turned),
                    bounds.map(|bounds| RecordBounds::try_new(bounds).unwrap()),
                ),
            )
            .unwrap();
        model
    }

    #[test]
    fn a_surface_written_about_its_whole_ellipse_makes_the_result_partial() {
        let mut report = Report::default();
        super::super::check_stored_solids(&domed(0.0, Y, UNCLEAR), true, &mut report);
        report.set_outcome(Outcome {
            mode: Mode::Import,
            check: Check::Verified,
            features: vec![],
        });
        let [loss] = report.losses() else {
            panic!("one note: {:?}", report.losses());
        };
        assert_eq!(loss.code.as_deref(), Some("body.surface-covered-twice"));
        assert_eq!(loss.severity, Severity::Degraded);
        assert_eq!(loss.subject, "body Housing in part Block");
        assert!(report
            .missing_geometry_message()
            .unwrap()
            .contains("compare it with the original"));
        assert!(matches!(report.outcome().unwrap().check, Check::Partial(_)));
    }

    #[test]
    fn other_turned_ellipses_get_no_note() {
        for (axis_x, axis, bounds) in [
            // A ring: the whole ellipse covers it once.
            (20.0, Y, UNCLEAR),
            // No axis of the ellipse, so its halves make two surfaces.
            (0.0, LEANING, UNCLEAR),
            // The source bounds nothing.
            (0.0, Y, None),
        ] {
            assert!(covered_twice(&domed(axis_x, axis, bounds)).is_empty());
        }
    }

    #[test]
    fn step_passed_through_unchanged_gets_no_note() {
        let mut report = Report::default();
        super::super::check_stored_solids(&domed(0.0, Y, UNCLEAR), false, &mut report);
        assert!(report.losses().is_empty());
    }
}
