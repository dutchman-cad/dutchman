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
        let circular = circular(curve.geometry.solved()?)?;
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
        let mut sample = json!({"edge": id, "interior": placed(interior)?, "tangent": tangent,
            "curve_kind": if circular { "circle" } else { "line" }, "faces": [], "supports": [], "start": placed(position(edge.start()?)?)?, "end": placed(position(edge.end()?)?)?});
        let endpoint_tangent = |parameter| {
            let direction = cadmpeg_ir::eval::decode::curve_tangent(&ctx, &curve.geometry, parameter).ok()?;
            cadmpeg_ir::units::UnitVector3::normalized(transform.apply_vector(direction.get())?.get())
        };
        if let Some(fields) = sample.as_object_mut() {
            fields.insert("start_vertex".into(), json!(edge.start()?));
            fields.insert("end_vertex".into(), json!(edge.end()?));
            fields.insert("start_tangent".into(), json!(endpoint_tangent(a)?));
            fields.insert("end_tangent".into(), json!(endpoint_tangent(b)?));
            if !circular {
                fields.insert("carrier".into(), json!({"range":[a,b],"curve":{"kind":"line","source":curve.geometry}}));
            }
        }
        if circular {
            let carrier = circle_carrier(curve.geometry.solved()?, transform)?;
            sample.as_object_mut()?.insert("carrier".into(), json!({"range":[a,b],"curve":carrier}));
        }
        ctx.finish_session().ok()?;
        Some(sample)
    }))
    .ok()
    .flatten()
}

/// Preserve the stored analytic circle in the same frame as its samples.
/// Never reconstruct a carrier from sample points.
fn circle_carrier(
    mut geometry: &SolvedCurveGeometry,
    placement: cadmpeg_ir::transform::Transform,
) -> Option<Value> {
    let mut transforms = vec![placement];
    for _ in 0..64 {
        match geometry {
            SolvedCurveGeometry::Circle(circle) => {
                let mut center = circle.center().get();
                let mut axis = *circle.frame().axis().as_raw();
                for transform in transforms.iter().rev() {
                    center = transform.apply_point(center)?.get();
                    axis = transform.apply_vector(axis)?.get();
                }
                return Some(json!({"kind":"circle", "center":center,
                    "axis":axis,"radius":circle.radius().get()}));
            }
            SolvedCurveGeometry::Transformed(placed) if rigid(*placed.transform()) => {
                transforms.push(*placed.transform());
                geometry = placed.basis();
            }
            _ => return None,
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
    fn stored_circle_carriers_keep_their_analytic_geometry() {
        let geometry: SolvedCurveGeometry = serde_json::from_value(json!({
            "kind":"circle", "center":{"x":2.0,"y":3.0,"z":4.0},
            "axis":{"x":0.0,"y":0.0,"z":1.0},
            "ref_direction":{"x":1.0,"y":0.0,"z":0.0}, "radius":5.0
        }))
        .unwrap();
        let placed = cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, 10.0],
            [0.0, 1.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 30.0],
        ])
        .unwrap();
        let carrier = circle_carrier(&geometry, placed).unwrap();
        let center = carrier.get("center").unwrap();
        // The geometry vector wire form is shared with the input samples.
        assert_eq!(center, &json!({"x":12.0,"y":23.0,"z":34.0}));
        assert_eq!(carrier["radius"], 5.0);
        assert_eq!(carrier["kind"], "circle");
        let line: SolvedCurveGeometry = serde_json::from_value(json!({
            "kind":"line", "origin":{"x":0.0,"y":0.0,"z":0.0},
            "direction":{"x":1.0,"y":0.0,"z":0.0}
        }))
        .unwrap();
        assert!(circle_carrier(&line, placed).is_none());
    }
}
