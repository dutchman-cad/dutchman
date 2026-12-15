//! Edge sampling over the geometry of stored intermediate results.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use serde_json::{json, Value};

/// How far (mm) a stored curve's trimmed ends may lie from its own vertices. CAD kernels fit
/// intersection curves to about this, so an exact match would refuse ordinary edges.
const END_MM: f64 = 1e-3;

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
        let kind = curve_kind(curve.geometry.solved()?)?;
        let curved = matches!(kind, "ellipse" | "nurbs");
        let [a, b] = edge.param_range()?.get();
        if matches!(kind, "circle" | "ellipse") && b - a > std::f64::consts::TAU {
            return None;
        }
        let mid = a * 0.5 + b * 0.5;
        let arena = DecodeArena::new();
        let policy = DecodePolicy::desktop();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).ok()?;
        let interior = cadmpeg_ir::eval::decode::curve_point(&ctx, &curve.geometry, mid).ok()?;
        let tangent = cadmpeg_ir::eval::decode::curve_tangent(&ctx, &curve.geometry, mid).ok()?;
        let mut tangent = cadmpeg_ir::units::UnitVector3::normalized(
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
        let start = placed(position(edge.start()?)?)?;
        let end = placed(position(edge.end()?)?)?;
        if curved {
            if a >= b {
                return None;
            }
            let first =
                placed(cadmpeg_ir::eval::decode::curve_point(&ctx, &curve.geometry, a).ok()?)?;
            let last =
                placed(cadmpeg_ir::eval::decode::curve_point(&ctx, &curve.geometry, b).ok()?)?;
            let close = |a: cadmpeg_ir::math::Point3, b: cadmpeg_ir::math::Point3| {
                (a.x - b.x).abs() <= END_MM
                    && (a.y - b.y).abs() <= END_MM
                    && (a.z - b.z).abs() <= END_MM
            };
            if !(close(first, start) && close(last, end)) {
                if !(close(first, end) && close(last, start)) {
                    return None;
                }
                let v = tangent.get();
                tangent = cadmpeg_ir::units::UnitVector3::normalized(-v)?;
            }
        }
        let sample = json!({"edge": id, "interior": placed(interior)?, "tangent": tangent,
            "curve_kind": kind, "faces": [], "supports": [], "start": start, "end": end});
        ctx.finish_session().ok()?;
        Some(sample)
    }))
    .ok()
    .flatten()
}

fn curve_kind(mut geometry: &SolvedCurveGeometry) -> Option<&'static str> {
    for _ in 0..64 {
        match geometry {
            SolvedCurveGeometry::Line(_) => return Some("line"),
            SolvedCurveGeometry::Circle(_) => return Some("circle"),
            SolvedCurveGeometry::Ellipse(_) => return Some("ellipse"),
            SolvedCurveGeometry::Nurbs(_) => return Some("nurbs"),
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

    fn point(x: f64, y: f64) -> Value {
        json!({"x": x, "y": y, "z": 0.0})
    }

    fn ellipse() -> Value {
        json!({"kind":"ellipse","value":{"center":point(0.,0.),
            "axis":{"x":0.,"y":0.,"z":1.},"major_direction":point(1.,0.),
            "major_radius":4.,"minor_radius":2.}})
    }

    fn spline(rational: bool, closed: bool) -> Value {
        let points = if closed {
            vec![point(0., 0.), point(2., 4.), point(-2., 4.), point(0., 0.)]
        } else {
            vec![point(0., 0.), point(2., 4.), point(4., 0.)]
        };
        let poles = if rational {
            json!({"kind":"rational","points":points.iter().enumerate().map(|(i,p)|
                json!({"point":p,"weight":if i == 1 { 2. } else { 1. }})).collect::<Vec<_>>()})
        } else {
            json!({"kind":"polynomial","points":points})
        };
        json!({"kind":"nurbs","value":{"degree":if closed { 3 } else { 2 },"knots":if closed { vec![0.,0.,0.,0.,1.,1.,1.,1.] } else { vec![0.,0.,0.,1.,1.,1.] },
            "poles":poles,"periodic":false}})
    }

    fn model(curve: Value, range: Value, ends: [Value; 2]) -> cadmpeg_ir::CadIr {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut rows = serde_json::to_value(&ir.geometry).unwrap();
        let edge = rows["edges"][0].clone();
        let curve_id = edge["carrier"]["curve"].clone();
        for row in rows["curves"].as_array_mut().unwrap() {
            if row["id"] == curve_id {
                row["geometry"] = json!({"kind":"solved","value":curve});
            }
        }
        rows["edges"][0]["carrier"]["param_range"] = range;
        for (key, position) in ["start", "end"].into_iter().zip(ends) {
            let vertex = rows["vertices"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["id"] == edge["ends"][key])
                .unwrap();
            let id = vertex["point"].clone();
            for row in rows["points"].as_array_mut().unwrap() {
                if row["id"] == id {
                    row["position"] = position.clone();
                }
            }
        }
        ir.geometry = serde_json::from_value(rows).unwrap();
        ir.geometry.bodies[0].transform = Some(cadmpeg_ir::transform::Transform::identity());
        ir
    }

    fn sampled(ir: &cadmpeg_ir::CadIr) -> Option<Value> {
        sample(
            ir,
            ir.geometry.edges[0].id.as_str(),
            ir.geometry.bodies[0].id.as_str(),
        )
    }

    #[test]
    fn curved_edges_forward_reversed_and_closed() {
        let mut cases = vec![(
            ellipse(),
            json!([0., std::f64::consts::PI]),
            [point(4., 0.), point(-4., 0.)],
            point(0., 2.),
        )];
        cases.push((
            ellipse(),
            json!([0., std::f64::consts::TAU]),
            [point(4., 0.), point(4., 0.)],
            point(-4., 0.),
        ));
        for rational in [false, true] {
            // Open polynomial and rational quadratics have different interior points.
            cases.push((
                spline(rational, false),
                json!([0., 1.]),
                [point(0., 0.), point(4., 0.)],
                point(2., if rational { 8. / 3. } else { 2. }),
            ));
        }
        for (curve, range, ends, interior) in cases {
            for reversed in [false, true] {
                let ends = if reversed {
                    [ends[1].clone(), ends[0].clone()]
                } else {
                    ends.clone()
                };
                let ir = model(curve.clone(), range.clone(), ends);
                let sample = sampled(&ir).unwrap();
                for axis in ["x", "y", "z"] {
                    assert!(
                        (sample["interior"][axis].as_f64().unwrap()
                            - interior[axis].as_f64().unwrap())
                        .abs()
                            < 1e-8
                    );
                }
                let tangent = &sample["tangent"];
                let norm: f64 = ["x", "y", "z"]
                    .iter()
                    .map(|a| tangent[a].as_f64().unwrap().powi(2))
                    .sum();
                assert!((norm - 1.).abs() < 1e-8);
            }
        }
    }

    #[test]
    fn curved_edges_use_body_placement_and_refuse_scale() {
        for curve in [ellipse(), spline(false, false), spline(true, false)] {
            let is_ellipse = curve["kind"] == "ellipse";
            let mut ir = model(
                curve,
                if is_ellipse {
                    json!([0., std::f64::consts::PI])
                } else {
                    json!([0., 1.])
                },
                if is_ellipse {
                    [point(4., 0.), point(-4., 0.)]
                } else {
                    [point(0., 0.), point(4., 0.)]
                },
            );
            let original = sampled(&ir).unwrap();
            ir.geometry.bodies[0].transform = cadmpeg_ir::transform::Transform::affine([
                [0., -1., 0., 10.],
                [1., 0., 0., 20.],
                [0., 0., 1., 30.],
            ]);
            let placed = sampled(&ir).unwrap();
            assert!(
                (placed["interior"]["x"].as_f64().unwrap()
                    - (10. - original["interior"]["y"].as_f64().unwrap()))
                .abs()
                    < 1e-8
            );
            assert!(
                (placed["interior"]["y"].as_f64().unwrap()
                    - (20. + original["interior"]["x"].as_f64().unwrap()))
                .abs()
                    < 1e-8
            );
            ir.geometry.bodies[0].transform = cadmpeg_ir::transform::Transform::affine([
                [2., 0., 0., 0.],
                [0., 1., 0., 0.],
                [0., 0., 1., 0.],
            ]);
            assert!(sampled(&ir).is_none());
        }
    }

    #[test]
    fn curved_edges_refuse_unproven_facts() {
        for curve in [ellipse(), spline(false, false), spline(true, false)] {
            let ellipse = curve["kind"] == "ellipse";
            let range = if ellipse {
                json!([0., std::f64::consts::PI])
            } else {
                json!([0., 1.])
            };
            let ends = if ellipse {
                [point(4., 0.), point(-4., 0.)]
            } else {
                [point(0., 0.), point(4., 0.)]
            };
            let ir = model(curve, range, ends);
            assert!(sampled(&ir).is_some());
            // A body that states no placement is not moved.
            let mut unplaced = ir.clone();
            unplaced.geometry.bodies[0].transform = None;
            assert_eq!(sampled(&unplaced), sampled(&ir));
            let mut missing = ir.clone();
            missing.geometry.edges[0].set_param_range(None);
            assert!(sampled(&missing).is_none());
            missing = ir.clone();
            missing.geometry.edges[0].ends = None;
            assert!(sampled(&missing).is_none());
            let wrong = model(
                if ellipse {
                    self::ellipse()
                } else {
                    spline(false, false)
                },
                if ellipse {
                    json!([0., 1.])
                } else {
                    json!([0., 0.5])
                },
                [point(4., 0.), point(-4., 0.)],
            );
            assert!(sampled(&wrong).is_none());
        }
        for rational in [false, true] {
            let ir = model(
                spline(rational, true),
                json!([0., 1.]),
                [point(0., 0.), point(0., 0.)],
            );
            assert!(sampled(&ir).is_some());
        }
        for weight in [Value::Null, json!(0.)] {
            let mut curve = spline(true, false);
            curve["value"]["poles"]["points"][0]["weight"] = weight;
            assert!(serde_json::from_value::<SolvedCurveGeometry>(curve).is_err());
        }
        let mut curve = ellipse();
        curve["value"]["major_radius"] = Value::Null;
        assert!(serde_json::from_value::<SolvedCurveGeometry>(curve).is_err());
        for (field, value) in [
            ("knots", json!([0., 1.])),
            ("knots", json!([0., 0., 1., 0., 1., 1.])),
            (
                "poles",
                json!({"kind":"rational","points":[{"point":point(0.,0.)}]}),
            ),
        ] {
            let mut curve = spline(true, false);
            curve["value"][field] = value;
            assert!(serde_json::from_value::<SolvedCurveGeometry>(curve).is_err());
        }
    }
}
