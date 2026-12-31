//! Ball faces that a source keeps as a circle turned about its own diameter.
//!
//! STEP states such a face as a sphere and leaves it to the direction of a loop which side of
//! the loop the face covers. Where no loop goes round the sphere's axis, a reader can take the
//! other side: a small cap for the rest of the ball. Every face is there either way.

use std::collections::HashMap;
use std::f64::consts::PI;

use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{ProceduralSurface, SolvedCurveGeometry};
use cadmpeg_ir::CadIr;

use crate::Model;

/// How far, in millimeters, the circle's center may be off the axis it turns about.
const CENTER_MM: f64 = 1e-6;

/// The most ball faces a message names one by one.
const NAMED: usize = 3;

/// A face on a sphere that its source keeps as a turned circle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BallFace {
    /// The radius of the sphere, in millimeters.
    pub radius: f64,
    /// The center of the sphere, in millimeters.
    pub center: [f64; 3],
}

/// All numbers are finite: they come from checked geometry.
impl Eq for BallFace {}

impl BallFace {
    /// By how much a solid's volume is off, in cubic millimeters, when this face covers the
    /// wrong side of its loops: the two sides together bound the whole ball.
    pub fn volume(&self) -> f64 {
        4.0 / 3.0 * PI * self.radius.powi(3)
    }

    /// Where it is, in words. A ball face has no name of its own.
    fn words(&self) -> String {
        let [x, y, z] = self.center.map(rounded);
        format!("radius {} mm around ({x}, {y}, {z})", rounded(self.radius))
    }
}

/// `value` to a thousandth, without a negative zero.
fn rounded(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0 + 0.0
}

/// Ball faces of a part that may cover the wrong side of their loops, and why nothing in the
/// source confirms the right one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnconfirmedBalls {
    pub faces: Vec<BallFace>,
    pub why: String,
}

impl UnconfirmedBalls {
    /// The sentence for a part called `part`, in quotes where it has a name.
    pub(crate) fn words(&self, part: &str) -> String {
        let mut named: Vec<String> = self.faces.iter().take(NAMED).map(BallFace::words).collect();
        let more = self.faces.len().saturating_sub(NAMED);
        if more > 0 {
            named.push(format!("{more} more"));
        }
        let faces = if self.faces.len() == 1 {
            "the ball face"
        } else {
            "a ball face"
        };
        format!(
            "{faces} of {part} may cover the wrong side of its edge ({}), and the source can't \
             confirm it: {}. Compare it with your source before using it",
            named.join("; "),
            self.why
        )
    }
}

impl Model {
    /// The faces of this part on a sphere that its source keeps as a circle turned about its
    /// own diameter, in the order of the faces.
    pub fn turned_ball_faces(&self) -> Vec<BallFace> {
        let geometry = &self.ir.geometry;
        let balls: HashMap<_, _> = geometry
            .procedural_surfaces
            .iter()
            .filter_map(|surface| Some((&surface.id, ball(&self.ir, surface)?)))
            .collect();
        if balls.is_empty() {
            return Vec::new();
        }
        let surfaces: HashMap<_, _> = geometry
            .surfaces
            .iter()
            .filter_map(|surface| {
                let ball = balls.get(surface.geometry.procedural_construction()?)?;
                Some((&surface.id, *ball))
            })
            .collect();
        geometry
            .faces
            .iter()
            .filter_map(|face| surfaces.get(&face.surface).copied())
            .collect()
    }
}

/// The sphere that `surface` makes by turning a circle about an axis through its center.
fn ball(ir: &CadIr, surface: &ProceduralSurface) -> Option<BallFace> {
    let ProceduralSurfaceDefinition::AxisRevolution(turned) = surface.definition() else {
        return None;
    };
    let profile = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *turned.directrix())?;
    let SolvedCurveGeometry::Circle(circle) = profile.geometry.solved()? else {
        return None;
    };
    let center = circle.center().get();
    let off = center
        .vector_from(turned.axis_origin().get())
        .cross(*turned.axis_direction().as_raw())
        .norm();
    (off <= CENTER_MM).then(|| BallFace {
        radius: circle.radius().get(),
        center: [center.x, center.y, center.z],
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry};
    use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};

    use super::*;
    use crate::{MissingGeometry, Report};

    fn y() -> Vector3 {
        Vector3::new(0.0, 1.0, 0.0)
    }

    fn z() -> Vector3 {
        Vector3::new(0.0, 0.0, 1.0)
    }

    /// A cube whose first face lies on a circle of radius 2 around (1, 5, 3) turned about the
    /// line through (`axis_x`, 0, 3) along y.
    fn turned(axis_x: f64) -> Model {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let profile = CurveId::mint("test:model:curve#profile").unwrap();
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: profile.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                CircleCurve::try_new(Point3::new(1.0, 5.0, 3.0), z(), y(), 2.0).unwrap(),
            )),
            source_object: None,
        });
        let turned =
            AxisRevolutionSurfaceConstruction::try_new(profile, Point3::new(axis_x, 0.0, 3.0), y())
                .unwrap();
        let owner = ir.geometry.faces[0].surface.clone();
        ir.geometry
            .add_procedural_surface(
                &owner,
                ProceduralSurface::new(
                    ProceduralSurfaceId::mint("test:model:procedural-surface#turned").unwrap(),
                    ProceduralSurfaceDefinition::AxisRevolution(turned),
                    None,
                ),
            )
            .unwrap();
        Model {
            ir: ir.into(),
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

    #[test]
    fn a_circle_turned_about_its_diameter_is_a_ball_face() {
        let [ball] = turned(1.0).turned_ball_faces()[..] else {
            panic!("one ball face");
        };
        assert_eq!((ball.radius, ball.center), (2.0, [1.0, 5.0, 3.0]));
        assert!((ball.volume() - 33.510_321_638_291_124).abs() < 1e-9);
        // Beside its center the circle makes a ring, which is no ball.
        assert!(turned(4.0).turned_ball_faces().is_empty());
    }

    #[test]
    fn an_unconfirmed_ball_face_is_named_and_makes_the_part_incomplete() {
        let ball = |x| BallFace {
            radius: 1.25,
            center: [x, -0.000_01, 3.0],
        };
        let part = |faces: Vec<BallFace>| MissingGeometry {
            name: "Knob".to_owned(),
            balls: Some(UnconfirmedBalls {
                faces,
                why: "there is no mesh".to_owned(),
            }),
            ..MissingGeometry::default()
        };
        let mut report = Report::default();
        report.record_missing_geometry(part(vec![ball(0.5)]));
        let said = report.incomplete_message().unwrap();
        assert_eq!(
            said,
            "the ball face of \"Knob\" may cover the wrong side of its edge (radius 1.25 mm \
             around (0.5, 0, 3)), and the source can't confirm it: there is no mesh. Compare it \
             with your source before using it."
        );
        let several = part((0..5).map(|x| ball(f64::from(x))).collect()).message();
        assert!(several.starts_with("a ball face of \"Knob\""), "{several}");
        assert!(several.contains("; 2 more)"), "{several}");
    }
}
