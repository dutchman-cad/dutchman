//! A point inside a flat face of any number of edges, clear of its holes.
//!
//! [`super::uv`] looks at faces of up to 128 edges. A flat face can be followed in one pass however
//! many it has: a line across it enters and leaves the face each time it crosses an edge.

use cadmpeg_ir::eval::{self, admission::EvaluationAdmission as Admission};
use cadmpeg_ir::geometry::CurveGeometry;
use serde_json::Value;

use super::{dot, v3, Context, V3};

type Uv = [f64; 2];

/// Edges of one face that are looked at.
const MOST_EDGES: usize = 100_000;
/// Straight pieces that stand for a curved edge.
const PIECES: usize = 64;
/// Lines across the face at even steps, and as many between the corners that are furthest apart.
const LINES: usize = 32;
/// The least distance from the boundary, in millimeters.
const CLEAR: f64 = 1e-6;

/// The boundary of a face in its plane.
struct Boundary {
    pieces: Vec<(Uv, Uv)>,
    /// How far a curved edge can be from the pieces that stand for it.
    off: f64,
}

/// Whether `face` is flat and has more than one loop, so that a point inside its outer one can be
/// in a hole.
pub(super) fn has_holes(ctx: &Context, face: &Value) -> bool {
    let kind = || {
        let surface = ctx.row("surfaces", face.get("surface")?.as_str()?)?;
        surface.pointer("/geometry/value/kind")?.as_str()
    };
    kind() == Some("plane") && loops(face).is_some_and(|loops| loops.len() > 1)
}

/// A point inside `face`, or nothing when it is not flat, or an edge can't be followed.
pub(super) fn point(ctx: &Context, face: &Value, geometry: &Value) -> Option<V3> {
    let plane = geometry.get("value")?;
    if plane.get("kind")?.as_str()? != "plane" {
        return None;
    }
    let (origin, normal) = (v3(plane.get("origin"))?, v3(plane.get("normal"))?);
    let u = v3(plane.get("u_axis"))?;
    let v = super::super::sketch::cross(normal, u);
    let find = || {
        let boundary = boundary(ctx, face, |p| {
            let from = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
            [dot(from, u), dot(from, v)]
        })?;
        inside(&boundary)
    };
    // The evaluation of a curve from a damaged file must not end the conversion.
    let [a, b] = std::panic::catch_unwind(std::panic::AssertUnwindSafe(find)).ok()??;
    let at = [
        origin[0] + a * u[0] + b * v[0],
        origin[1] + a * u[1] + b * v[1],
        origin[2] + a * u[2] + b * v[2],
    ];
    at.iter().all(|c| c.is_finite()).then_some(at)
}

fn loops(face: &Value) -> Option<Vec<&str>> {
    let loops = face.get("loops")?;
    if loops.get("kind").and_then(Value::as_str) == Some("classified") {
        let inner = loops.get("inner")?.as_array()?;
        let all = std::iter::once(loops.get("outer")?).chain(inner);
        return all.map(Value::as_str).collect();
    }
    loops
        .get("loops")?
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect()
}

fn boundary(ctx: &Context, face: &Value, flat: impl Fn(V3) -> Uv) -> Option<Boundary> {
    let mut found = Boundary {
        pieces: Vec::new(),
        off: 0.0,
    };
    let mut edges = 0_usize;
    for id in loops(face)? {
        let coedges = ctx.row("loops", id)?.pointer("/boundary/coedges")?;
        for coedge in coedges.as_array()? {
            edges += 1;
            if edges > MOST_EDGES {
                return None;
            }
            let coedge = ctx.row("coedges", coedge.as_str()?)?;
            let edge = ctx.row("edges", coedge.get("edge")?.as_str()?)?;
            let carrier = edge.get("carrier")?;
            let curve = ctx.row("curves", carrier.get("curve")?.as_str()?)?;
            let geometry = curve.get("geometry")?;
            if geometry.pointer("/value/kind").and_then(Value::as_str) == Some("line") {
                let end = |key: &str| {
                    let vertex = ctx.row("vertices", edge.get("ends")?.get(key)?.as_str()?)?;
                    let point = ctx.row("points", vertex.get("point")?.as_str()?)?;
                    Some(flat(v3(point.get("position"))?))
                };
                found.pieces.push((end("start")?, end("end")?));
                continue;
            }
            let geometry: CurveGeometry = serde_json::from_value(geometry.clone()).ok()?;
            let range = carrier.get("param_range")?.as_array()?;
            let (from, to) = (range.first()?.as_f64()?, range.get(1)?.as_f64()?);
            let mut at = Vec::with_capacity(PIECES + 1);
            for step in 0..=PIECES {
                let share = step as f64 / PIECES as f64;
                let t = (from + (to - from) * share).clamp(from.min(to), from.max(to));
                let p = eval::decode::curve_point(Admission::Standard, &geometry, t);
                let p = p.ok()?.get();
                at.push(flat([p.x, p.y, p.z]));
            }
            for window in at.windows(3).step_by(2) {
                let &[a, middle, b] = window else { continue };
                // A quarter of this is what is left with twice as many pieces.
                found.off = found.off.max(distance(middle, (a, b)) / 2.0);
            }
            found
                .pieces
                .extend(at.iter().copied().zip(at.iter().copied().skip(1)));
        }
    }
    Some(found)
}

/// The point furthest from the boundary among those in the middle of the longest way through the
/// face, on lines across it.
fn inside(boundary: &Boundary) -> Option<Uv> {
    let mut heights: Vec<f64> = boundary.pieces.iter().map(|(a, _)| a[1]).collect();
    if !heights.iter().all(|height| height.is_finite()) {
        return None;
    }
    heights.sort_by(f64::total_cmp);
    let (low, high) = (*heights.first()?, *heights.last()?);
    let even = (1..=LINES).map(|n| low + (high - low) * n as f64 / (LINES + 1) as f64);
    // A line between two neighboring heights meets no corner, however narrow the face is there.
    let mut gaps: Vec<(f64, f64)> = heights
        .iter()
        .zip(heights.iter().skip(1))
        .map(|(a, b)| (b - a, f64::midpoint(*a, *b)))
        .collect();
    gaps.sort_by(|a, b| b.0.total_cmp(&a.0));
    let between = gaps.iter().take(LINES).map(|gap| gap.1);
    let mut best: Option<(f64, Uv)> = None;
    for height in even.chain(between) {
        let Some(at) = middle(boundary, height) else {
            continue;
        };
        let clear = boundary.pieces.iter().map(|piece| distance(at, *piece));
        let clear = clear.fold(f64::INFINITY, f64::min);
        if clear > best.map_or(boundary.off.max(CLEAR), |best| best.0) {
            best = Some((clear, at));
        }
    }
    best.map(|best| best.1)
}

/// The middle of the longest way through the face at `height`.
fn middle(boundary: &Boundary, height: f64) -> Option<Uv> {
    let crossing = |&(a, b): &(Uv, Uv)| {
        ((a[1] > height) != (b[1] > height))
            .then(|| a[0] + (b[0] - a[0]) * (height - a[1]) / (b[1] - a[1]))
    };
    let mut crossings: Vec<f64> = boundary.pieces.iter().filter_map(crossing).collect();
    if crossings.len() % 2 != 0 {
        return None;
    }
    crossings.sort_by(f64::total_cmp);
    let ways = crossings.chunks_exact(2).filter_map(|way| {
        let &[from, to] = way else { return None };
        Some((to - from, f64::midpoint(from, to)))
    });
    let longest = ways.max_by(|a, b| a.0.total_cmp(&b.0))?;
    Some([longest.1, height])
}

/// How far `p` is from a straight piece.
fn distance(p: Uv, (a, b): (Uv, Uv)) -> f64 {
    let along = [b[0] - a[0], b[1] - a[1]];
    let from = [p[0] - a[0], p[1] - a[1]];
    let length = along[0] * along[0] + along[1] * along[1];
    let share = if length > 0.0 {
        ((from[0] * along[0] + from[1] * along[1]) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (from[0] - share * along[0]).hypot(from[1] - share * along[1])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use serde_json::json;

    /// A face in the plane z = 5 from rings of corners, and circles as (center, radius).
    fn face(rings: &[Vec<Uv>], circles: &[(Uv, f64)]) -> (Value, Value) {
        let mut model = json!({"surfaces":[{"id":"s","geometry":{"kind":"solved","value":{"kind":"plane",
            "origin":{"x":1,"y":2,"z":5},"normal":{"x":0,"y":0,"z":1},"u_axis":{"x":0,"y":1,"z":0}}}}],
            "points":[],"vertices":[],"edges":[],"curves":[],"coedges":[],"loops":[]});
        let mut push = |arena: &str, row: Value| model[arena].as_array_mut().unwrap().push(row);
        let at = |p: Uv| json!({"x":p[0],"y":p[1],"z":5});
        for (r, ring) in rings.iter().enumerate() {
            for (n, a) in ring.iter().enumerate() {
                let (id, next) = (format!("{r}-{n}"), format!("{r}-{}", (n + 1) % ring.len()));
                push("points", json!({"id":format!("p{id}"),"position":at(*a)}));
                push(
                    "vertices",
                    json!({"id":format!("v{id}"),"point":format!("p{id}")}),
                );
                push(
                    "curves",
                    json!({"id":format!("g{id}"),"geometry":{"kind":"solved","value":{"kind":"line"}}}),
                );
                push(
                    "edges",
                    json!({"id":format!("e{id}"),"carrier":{"curve":format!("g{id}")},
                    "ends":{"start":format!("v{id}"),"end":format!("v{next}")}}),
                );
                push(
                    "coedges",
                    json!({"id":format!("c{id}"),"edge":format!("e{id}"),"sense":"forward"}),
                );
            }
            let coedges: Vec<_> = (0..ring.len()).map(|n| format!("c{r}-{n}")).collect();
            push(
                "loops",
                json!({"id":format!("l{r}"),"boundary":{"coedges":coedges}}),
            );
        }
        for (r, (center, radius)) in circles.iter().enumerate() {
            let id = format!("o{r}");
            push(
                "curves",
                json!({"id":format!("g{id}"),"geometry":{"kind":"solved","value":{"kind":"circle",
                "center":at(*center),"axis":{"x":0,"y":0,"z":1},"ref_direction":{"x":1,"y":0,"z":0},"radius":radius}}}),
            );
            push(
                "edges",
                json!({"id":format!("e{id}"),
                "carrier":{"curve":format!("g{id}"),"param_range":[0,std::f64::consts::TAU]}}),
            );
            push(
                "coedges",
                json!({"id":format!("c{id}"),"edge":format!("e{id}"),"sense":"forward"}),
            );
            push(
                "loops",
                json!({"id":format!("l{id}"),"boundary":{"coedges":[format!("c{id}")]}}),
            );
        }
        let loops = (0..rings.len()).map(|r| format!("l{r}"));
        let loops: Vec<_> = loops
            .chain((0..circles.len()).map(|r| format!("lo{r}")))
            .collect();
        (model, json!({"surface":"s","loops":{"loops":loops}}))
    }

    fn found(model: &Value, face: &Value) -> Option<V3> {
        let ctx = Context::testing(model);
        let found = point(&ctx, face, &model["surfaces"][0]["geometry"]);
        assert_eq!(super::super::appearance_point(&ctx, face), found);
        found
    }

    fn around(center: Uv, radius: f64, corners: usize) -> Vec<Uv> {
        let turn = |n: usize| (n as f64 * std::f64::consts::TAU / corners as f64).sin_cos();
        let corner = |(sin, cos): (f64, f64)| [center[0] + radius * cos, center[1] + radius * sin];
        (0..corners).map(|n| corner(turn(n))).collect()
    }

    fn square(low: f64, high: f64) -> Vec<Uv> {
        vec![[low, low], [high, low], [high, high], [low, high]]
    }

    #[test]
    fn a_face_with_hundreds_of_corners_keeps_its_point_out_of_the_hole() {
        // The first three corners of the outer square are around a point in the hole.
        let (model, face) = face(&[square(0.0, 100.0), around([50.0, 50.0], 45.0, 300)], &[]);
        let ctx = Context::testing(&model);
        let rough = super::super::point_on(&ctx, &face).unwrap();
        assert!((rough[0] - 50.0).hypot(rough[1] - 50.0) < 45.0);
        assert!(has_holes(&ctx, &face));
        let p = found(&model, &face).unwrap();
        assert!((p[0] - 50.0).hypot(p[1] - 50.0) > 45.0, "{p:?}");
        assert!(p[..2].iter().all(|c| *c > 0.0 && *c < 100.0));
        assert_eq!(p[2], 5.0);
    }

    #[test]
    fn a_round_plate_with_a_hole_of_many_corners_has_a_point() {
        let (model, face) = face(&[around([0.0; 2], 40.0, 200)], &[([0.0; 2], 50.0)]);
        let ctx = Context::testing(&model);
        assert!(has_holes(&ctx, &face));
        let p = found(&model, &face).unwrap();
        let away = p[0].hypot(p[1]);
        assert!(away > 40.0 && away < 50.0, "{p:?}");
    }

    #[test]
    fn holes_in_a_row_leave_the_narrow_way_between_them() {
        let holes = (0..60).map(|n| around([5.0 + 10.0 * f64::from(n), 5.0], 4.9, 8));
        let outer = vec![[0.0, 0.0], [600.0, 0.0], [600.0, 10.0], [0.0, 10.0]];
        let rings: Vec<_> = std::iter::once(outer).chain(holes).collect();
        let (model, face) = face(&rings, &[]);
        let p = found(&model, &face).unwrap();
        assert!(rings[1..]
            .iter()
            .all(|ring| !super::super::inside(ring, [p[0], p[1]])));
        assert!(super::super::inside(&rings[0], [p[0], p[1]]));
    }

    #[test]
    fn a_ring_too_narrow_for_its_curves_or_an_unknown_edge_gives_none() {
        let many = around([0.0; 2], 49.999, 200);
        let (mut model, face) = face(&[many], &[([0.0; 2], 50.0)]);
        assert_eq!(found(&model, &face), None);
        model["curves"][0]["id"] = json!("gone");
        assert_eq!(found(&model, &face), None);
    }
}
