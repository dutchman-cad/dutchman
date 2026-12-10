//! Edge reachability and sampling over the geometry of stored intermediate results.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use serde_json::{json, Value};

#[allow(dead_code)]
pub(crate) mod stored_bodies;
#[allow(dead_code)]
pub(crate) mod stored_state;

const LIMIT: usize = 10_000;

pub(crate) fn reachable<'a>(
    body: &'a Value,
    rows: &BTreeMap<&'a str, &'a Value>,
    children: &BTreeMap<&'a str, Vec<&'a Value>>,
    remaining: &mut usize,
) -> Option<BTreeSet<&'a str>> {
    let mut reached = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut queue = vec![(body, 0)];
    while let Some((row, level)) = queue.pop() {
        *remaining = remaining.checked_sub(1)?;
        if level == 5 {
            reached.insert(row.get("edge")?.as_str()?);
            continue;
        }
        let mut ids = Vec::new();
        if level == 0 || level == 2 {
            let id = row.get("id")?.as_str()?;
            for candidate in children.get(id).into_iter().flatten() {
                *remaining = remaining.checked_sub(1)?;
                ids.push(candidate.get("id")?.as_str()?);
            }
            if level == 2 {
                for member in row.get("members")?.as_array()? {
                    if member.get("kind").and_then(Value::as_str) == Some("wire_edge") {
                        reached.insert(member.get("id")?.as_str()?);
                    }
                }
            }
        } else {
            let path = match level {
                1 => "/shells",
                3 => "/loops/loops",
                4 => "/boundary/coedges",
                _ => return None,
            };
            for member in row.pointer(path)?.as_array()? {
                ids.push(member.as_str()?);
            }
        }
        if ids.len() > LIMIT || reached.len() > LIMIT {
            return None;
        }
        for id in ids {
            *remaining = remaining.checked_sub(1)?;
            if visited.insert(id) {
                if visited.len() > LIMIT {
                    return None;
                }
                queue.push((*rows.get(id)?, level + 1));
            }
        }
    }
    Some(reached)
}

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
        let sample = json!({"edge": id, "interior": placed(interior)?, "tangent": tangent,
            "faces": [], "supports": [], "start": placed(position(edge.start()?)?)?, "end": placed(position(edge.end()?)?)?});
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
