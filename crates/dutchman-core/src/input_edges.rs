//! Edge sampling over the geometry of stored intermediate results.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use serde_json::{json, Value};

pub(crate) fn sample(ir: &cadmpeg_ir::CadIr, id: &str, body: &str) -> Option<Value> {
    // Evaluation is third-party code on file-controlled geometry, with the decoder's guard
    // and resource policy. Unsupported carriers leave a missing sample, never a guessed one.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let transform = ir
            .geometry
            .bodies
            .iter()
            .find(|row| row.id.as_str() == body)?
            .transform
            .unwrap_or_else(cadmpeg_ir::transform::Transform::identity);
        if !rigid(transform) {
            return None;
        }
        let placed = |point: cadmpeg_ir::units::FinitePoint3| transform.apply_point(point.get());
        let edge = ir
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id.as_str() == id)?;
        let curve = ir
            .geometry
            .curves
            .iter()
            .find(|curve| Some(&curve.id) == edge.curve())?;
        let geometry = curve.geometry.solved()?;
        let circular = circular(geometry).unwrap_or(false);
        let [a, b] = edge.param_range()?.get();
        if circular && b - a > std::f64::consts::TAU {
            return None;
        }
        let mid = a * 0.5 + b * 0.5;
        let arena = DecodeArena::new();
        let policy = DecodePolicy::desktop();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).ok()?;
        let interior = cadmpeg_ir::eval::decode::curve_point(&ctx, &curve.geometry, mid).ok()?;
        let tangent = cadmpeg_ir::eval::decode::curve_tangent(&ctx, &curve.geometry, mid).ok()?;
        let tangent = cadmpeg_ir::units::UnitVector3::normalized(
            transform.apply_vector(tangent.get())?.get(),
        )?;
        let position = |id: &cadmpeg_ir::ids::VertexId| {
            let vertex = ir.geometry.vertices.iter().find(|v| v.id == *id)?;
            ir.geometry
                .points
                .iter()
                .find(|p| p.id == vertex.point)
                .map(|p| p.position())
        };
        let curve_carrier = carrier(geometry, transform)?;
        let sample = json!({"edge": id, "interior": placed(interior)?, "tangent": tangent,
            "curve_kind": curve_carrier.get("kind"), "carrier": {"curve": curve_carrier, "range": [a, b]}, "faces": [], "supports": [], "start": placed(position(edge.start()?)?)?, "end": placed(position(edge.end()?)?)?});
        ctx.finish_session().ok()?;
        Some(sample)
    }))
    .ok()
    .flatten()
}

/// Keep the exact stored carrier alongside its samples. A sampled closed curve alone
/// cannot prove a circle: an ellipse can share all three sampled positions.
fn carrier(
    mut geometry: &SolvedCurveGeometry,
    mut transform: cadmpeg_ir::transform::Transform,
) -> Option<Value> {
    for _ in 0..64 {
        match geometry {
            SolvedCurveGeometry::Transformed(placed) if rigid(*placed.transform()) => {
                transform = transform.compose(*placed.transform()).ok()?;
                geometry = placed.basis();
            }
            SolvedCurveGeometry::Circle(circle) => {
                let mut axis = transform
                    .apply_vector(*circle.frame().axis().as_raw())?
                    .get();
                // A reflection reverses the oriented plane normal: retain the
                // source parameter direction as well as its circle's locus.
                if !transform.is_proper_rigid() {
                    axis = cadmpeg_ir::math::Vector3::new(-axis.x, -axis.y, -axis.z);
                }
                return Some(json!({
                    "kind": "circle",
                    "center": transform.apply_point(circle.center().get())?,
                    "axis": axis,
                    "ref_direction": transform.apply_vector(*circle.frame().reference().as_raw())?,
                    "radius": circle.radius().get(),
                }));
            }
            _ => {
                // Other exact carriers still distinguish a non-circle from a missing
                // carrier. Preserve placement rather than fitting a new curve.
                let curve = serde_json::to_value(geometry).ok()?;
                return Some(
                    if transform == cadmpeg_ir::transform::Transform::identity() {
                        curve
                    } else {
                        json!({"kind": "transformed", "basis": curve, "transform": transform})
                    },
                );
            }
        }
    }
    None
}

fn circular(mut geometry: &SolvedCurveGeometry) -> Option<bool> {
    for _ in 0..64 {
        match geometry {
            SolvedCurveGeometry::Line(_) => return Some(false),
            SolvedCurveGeometry::Circle(_) => return Some(true),
            SolvedCurveGeometry::Transformed(placed) if rigid(*placed.transform()) => {
                geometry = placed.basis();
            }
            _ => return None,
        }
    }
    None
}

/// Reflections preserve lines and circles too; neither scale nor shear does in general.
fn rigid(transform: cadmpeg_ir::transform::Transform) -> bool {
    if transform.is_proper_rigid() {
        return true;
    }
    let mut rows = transform.affine_rows();
    for row in &mut rows {
        if let Some(x) = row.first_mut() {
            *x = -*x;
        }
    }
    cadmpeg_ir::transform::Transform::affine(rows).is_some_and(|t| t.is_proper_rigid())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_circle_carrier_keeps_its_placement_and_radius() {
        let curve = serde_json::from_value(json!({
            "kind": "circle", "center": {"x": 2.0, "y": 3.0, "z": 4.0},
            "axis": {"x": 0.0, "y": 0.0, "z": 1.0},
            "ref_direction": {"x": 1.0, "y": 0.0, "z": 0.0}, "radius": 5.0
        }))
        .unwrap();
        let placement = cadmpeg_ir::transform::Transform::affine([
            [-1.0, 0.0, 0.0, 10.0],
            [0.0, 1.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 30.0],
        ])
        .unwrap();
        let projected = carrier(&curve, placement).unwrap();
        assert_eq!(projected["kind"], "circle");
        assert_eq!(projected["center"], json!({"x":8.0,"y":23.0,"z":34.0}));
        assert_eq!(projected["radius"], 5.0);
        assert_eq!(projected["axis"], json!({"x":0.0,"y":0.0,"z":-1.0}));
        assert_eq!(
            projected["ref_direction"],
            json!({"x":-1.0,"y":0.0,"z":0.0})
        );
    }

    #[test]
    fn an_exact_ellipse_is_not_projected_as_a_circle() {
        let curve = serde_json::from_value(json!({
            "kind":"ellipse", "center":{"x":0.0,"y":0.0,"z":0.0},
            "axis":{"x":0.0,"y":0.0,"z":1.0},
            "major_direction":{"x":1.0,"y":0.0,"z":0.0},
            "major_radius":5.0,"minor_radius":3.0
        }))
        .unwrap();
        let projected = carrier(&curve, cadmpeg_ir::transform::Transform::identity()).unwrap();
        assert_eq!(projected["kind"], "ellipse");
    }
}
