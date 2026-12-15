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
        if edge.param_range().is_none() && !circular {
            let position = |id: &cadmpeg_ir::ids::VertexId| {
                let vertex = ir.geometry.vertices.iter().find(|v| v.id == *id)?;
                ir.geometry.points.iter().find(|p| p.id == vertex.point).map(|p| p.position())
            };
            let start = placed(position(edge.start()?)?)?;
            let end = placed(position(edge.end()?)?)?;
            // A line's two vertices bound it even without a parameter interval.
            // Prove they lie on the stored carrier before deriving a midpoint.
            let carrier = serde_json::to_value(curve.geometry.solved()?).ok()?;
            let carrier = line_carrier(&carrier)?;
            let [x,y,z] = carrier.0;
            let carrier_origin = transform.apply_point(cadmpeg_ir::math::Point3::new(x,y,z))?.get();
            let [x,y,z] = carrier.1;
            let carrier_direction = transform.apply_vector(cadmpeg_ir::math::Vector3::new(x,y,z))?.get();
            let start = start.get();
            let end = end.get();
            return line_sample(id, [start.x,start.y,start.z], [end.x,end.y,end.z],
                [carrier_origin.x,carrier_origin.y,carrier_origin.z],
                [carrier_direction.x,carrier_direction.y,carrier_direction.z]);
        }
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
        let sample = json!({"edge": id, "interior": placed(interior)?, "tangent": tangent,
            "curve_kind": if circular { "circle" } else { "line" }, "faces": [], "supports": [], "start": placed(position(edge.start()?)?)?, "end": placed(position(edge.end()?)?)?});
        ctx.finish_session().ok()?;
        Some(sample)
    }))
    .ok()
    .flatten()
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

/// Only a directly stated analytic line may replace an absent parameter range.
fn line_carrier(value: &Value) -> Option<([f64; 3], [f64; 3])> {
    if value.get("kind")?.as_str()? != "line" {
        return None;
    }
    let xyz = |key| {
        let v = value.get(key)?;
        Some([
            v.get("x")?.as_f64()?,
            v.get("y")?.as_f64()?,
            v.get("z")?.as_f64()?,
        ])
    };
    Some((xyz("origin")?, xyz("direction")?))
}

fn line_sample(
    id: &str,
    start: [f64; 3],
    end: [f64; 3],
    origin: [f64; 3],
    direction: [f64; 3],
) -> Option<Value> {
    if start
        .iter()
        .chain(&end)
        .chain(&origin)
        .chain(&direction)
        .any(|v| !v.is_finite())
    {
        return None;
    }
    let length = |v: [f64; 3]| v.iter().map(|x| x * x).sum::<f64>().sqrt();
    let delta = std::array::from_fn(|i| {
        end.get(i).copied().unwrap_or(0.0) - start.get(i).copied().unwrap_or(0.0)
    });
    let chord = length(delta);
    let scale = length(direction);
    if !chord.is_finite() || chord <= 1e-9 || !scale.is_finite() || scale <= 1e-12 {
        return None;
    }
    let unit = direction.map(|x| x / scale);
    for point in [start, end] {
        let offset: [f64; 3] = std::array::from_fn(|i| {
            point.get(i).copied().unwrap_or(0.0) - origin.get(i).copied().unwrap_or(0.0)
        });
        let parameter = offset.iter().zip(unit).map(|(a, b)| a * b).sum::<f64>();
        let residual: [f64; 3] = std::array::from_fn(|i| {
            offset.get(i).copied().unwrap_or(0.0) - parameter * unit.get(i).copied().unwrap_or(0.0)
        });
        if !parameter.is_finite() || length(residual) > 1e-7 {
            return None;
        }
    }
    let midpoint: [f64; 3] = std::array::from_fn(|i| {
        start.get(i).copied().unwrap_or(0.0) * 0.5 + end.get(i).copied().unwrap_or(0.0) * 0.5
    });
    let xyz = |p: [f64; 3]| json!({"x":p.first(),"y":p.get(1),"z":p.get(2)});
    Some(
        json!({"edge":id,"start":xyz(start),"end":xyz(end),"interior":xyz(midpoint),
        "tangent":xyz(delta.map(|v|v/chord)),"curve_kind":"line","faces":[],"supports":[]}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unranged_lines_require_two_distinct_endpoints_on_the_carrier() {
        let carrier = json!({"kind":"line","origin":{"x":1.,"y":2.,"z":3.},"direction":{"x":0.,"y":0.,"z":1.}});
        let (origin, direction) = line_carrier(&carrier).unwrap();
        let start = [1., 2., 4.];
        let end = [1., 2., 8.];
        let sample = line_sample("edge", start, end, origin, direction).unwrap();
        assert_eq!(sample["interior"], json!({"x":1.,"y":2.,"z":6.}));
        assert_eq!(sample["tangent"], json!({"x":0.,"y":0.,"z":1.}));
        assert!(line_sample("edge", start, start, origin, direction).is_none());
        assert!(line_sample("edge", start, [2., 2., 8.], origin, direction).is_none());
        assert!(line_sample("edge", start, end, origin, [0.; 3]).is_none());
        assert!(line_carrier(&json!({"kind":"circle"})).is_none());
    }
}
