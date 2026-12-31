//! An extrusion to a surface body that no offset made, where the profile lies over one flat face of
//! the body only. The sweep then ends at the plane of that face.
//!
//! Every face of the body has to be a flat face with straight edges, so that where it lies is
//! bounded by its corners. The profile is bounded by the convex hull of all curves of its sketch.

use serde_json::Value;

use super::super::json::{kind, literal, payload, vector};
use super::super::sketch::Sketches;
use super::super::Plan;
use super::{dot, minus, unit, EndFace, Flat, Surface, SAME};

/// Corners of the polygon around a circle.
const AROUND: u32 = 16;

/// The profile and the side of it that the body has to lie on.
#[derive(Debug)]
pub(super) struct Sweep {
    /// The sketch frame: its origin, two axes and normal.
    origin: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
    normal: [f64; 3],
    /// The convex hull of the profile, in the sketch.
    region: Vec<[f64; 2]>,
    /// The height of the other end of the span along the normal.
    from: f64,
    /// `1.0` when the body lies above the other end along the normal, `-1.0` when below.
    toward: f64,
}

/// The reason an end is refused, for the condition that no face was proven under.
fn refused(condition: &str) -> String {
    format!(
        "it ends at a surface body that no offset made, and {condition}; SolidCraft ends an extrude on one face"
    )
}

/// Twice the signed area of the triangle `a`, `b`, `p`.
fn turn(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> f64 {
    let ([ax, ay], [bx, by], [px, py]) = (a, b, p);
    (bx - ax) * (py - ay) - (by - ay) * (px - ax)
}

/// Each edge of the closed polygon that has a length, with that length.
fn edges(polygon: &[[f64; 2]]) -> impl Iterator<Item = ([f64; 2], [f64; 2], f64)> + '_ {
    polygon
        .iter()
        .zip(polygon.iter().cycle().skip(1))
        .map(|(&a, &b)| {
            let ([ax, ay], [bx, by]) = (a, b);
            (a, b, (bx - ax).hypot(by - ay))
        })
        .filter(|(.., length)| *length > SAME)
}

/// The convex hull of `points`: two points or fewer when they lie on one line.
fn hull(mut points: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    points.sort_by(|[ax, ay], [bx, by]| ax.total_cmp(bx).then(ay.total_cmp(by)));
    points.dedup_by(|[ax, ay], [bx, by]| (*ax - *bx).abs() <= SAME && (*ay - *by).abs() <= SAME);
    if points.len() < 3 {
        return points;
    }
    fn half(points: impl Iterator<Item = [f64; 2]>) -> Vec<[f64; 2]> {
        let mut out: Vec<[f64; 2]> = Vec::new();
        for p in points {
            while let [.., a, b] = out[..] {
                let ([ax, ay], [bx, by]) = (a, b);
                if turn(a, b, p) > SAME * (bx - ax).hypot(by - ay) {
                    break;
                }
                out.pop();
            }
            out.push(p);
        }
        out.pop();
        out
    }
    let mut around = half(points.iter().copied());
    around.extend(half(points.iter().rev().copied()));
    around
}

/// Whether a line parallel to an edge of either convex shape keeps the two apart. Shapes that
/// only touch are apart.
fn apart(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
    edges(a)
        .chain(edges(b))
        .any(|([px, py], [qx, qy], length)| {
            let axis = [(py - qy) / length, (qx - px) / length];
            let range = |shape: &[[f64; 2]]| {
                shape
                    .iter()
                    .map(|[x, y]| x * axis[0] + y * axis[1])
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), at| {
                        (low.min(at), high.max(at))
                    })
            };
            let ((a_low, a_high), (b_low, b_high)) = (range(a), range(b));
            a_high <= b_low + SAME || b_high <= a_low + SAME
        })
}

/// Whether `face` is convex and holds every point of `region`. Its corners are in order.
fn covers(face: &[[f64; 2]], region: &[[f64; 2]]) -> bool {
    edges(face).all(|(a, b, length)| {
        let side = |p: &[f64; 2]| turn(a, b, *p) / length;
        if face.iter().all(|p| side(p) >= -SAME) {
            region.iter().all(|p| side(p) >= -SAME)
        } else {
            face.iter().all(|p| side(p) <= SAME) && region.iter().all(|p| side(p) <= SAME)
        }
    })
}

/// The plane of the one face of `faces` that the sweep ends on.
pub(super) fn met(faces: &[EndFace], sweep: &Sweep) -> Result<Flat, String> {
    let on_sketch = |point: [f64; 3]| {
        let from = minus(point, sweep.origin);
        [dot(from, sweep.u), dot(from, sweep.v)]
    };
    let mut found = None;
    for face in faces {
        let (Some(carrier), Some(corners)) = (face.carrier.as_ref(), face.corners.as_ref()) else {
            return Err(refused(
                "a face of it is not bounded by one loop of straight edges, so the faces the profile meets cannot be proven",
            ));
        };
        let Surface::Plane(plane) = carrier.surface else {
            return Err(refused(
                "a face of it is not flat, so the faces the profile meets cannot be proven",
            ));
        };
        let outline: Vec<[f64; 2]> = corners.iter().copied().map(on_sketch).collect();
        if apart(&hull(outline.clone()), &sweep.region) {
            continue;
        }
        if found.replace((plane, outline)).is_some() {
            return Err(refused(
                "the profile reaches over more than one of its faces",
            ));
        }
    }
    let (plane, outline) =
        found.ok_or_else(|| refused("the profile reaches over none of its faces"))?;
    if !covers(&outline, &sweep.region) {
        return Err(refused(
            "the profile is not proven to lie wholly within the one face it reaches over",
        ));
    }
    let along = dot(plane.normal, sweep.normal);
    let ahead = along.abs() > SAME
        && sweep.region.iter().all(|&[x, y]| {
            let foot = minus(plane.origin, sweep.origin);
            let height = (dot(plane.normal, foot)
                - x * dot(plane.normal, sweep.u)
                - y * dot(plane.normal, sweep.v))
                / along;
            sweep.toward * (height - sweep.from) > SAME
        });
    if !ahead {
        return Err(refused(
            "the face the profile reaches over is not wholly ahead of the extrusion",
        ));
    }
    Ok(plane)
}

/// The points that bound the closed curves of a sketch, or `None` when a curve is of another kind
/// or an end of one touches no other.
fn bounds<'v>(curves: impl Iterator<Item = &'v Value>) -> Option<Vec<[f64; 2]>> {
    let at = |point: &Value| Some([point.get("u")?.as_f64()?, point.get("v")?.as_f64()?]);
    let mut points = Vec::new();
    let mut ends: Vec<[f64; 2]> = Vec::new();
    for curve in curves {
        let number = |key: &str| curve.get(key).and_then(Value::as_f64);
        match kind(curve)? {
            "line" => {
                let line = [at(curve.get("start")?)?, at(curve.get("end")?)?];
                points.extend(line);
                ends.extend(line);
            }
            form @ ("circle" | "arc") => {
                let [x, y] = at(curve.get("center")?)?;
                let radius = number("radius")?.abs();
                let outer = radius / (std::f64::consts::PI / f64::from(AROUND)).cos();
                points.extend((0..AROUND).map(|step| {
                    let angle = std::f64::consts::TAU * f64::from(step) / f64::from(AROUND);
                    [x + outer * angle.cos(), y + outer * angle.sin()]
                }));
                if form == "arc" {
                    for key in ["start_angle", "end_angle"] {
                        let angle = number(key)?;
                        ends.push([x + radius * angle.cos(), y + radius * angle.sin()]);
                    }
                }
            }
            _ => return None,
        }
    }
    let joined = ends.iter().enumerate().all(|(index, [x, y])| {
        ends.iter()
            .enumerate()
            .any(|(other, [a, b])| other != index && (x - a).hypot(y - b) <= SAME)
    });
    joined.then_some(points)
}

/// What the extrusion `operation`, whose end at `side` picks a body, sweeps toward that body.
pub(super) fn sweep<'a>(
    operation: &'a Value,
    side: &str,
    feature: &str,
    plan: &'a Plan,
    sketches: &Sketches<'_>,
) -> Result<Sweep, String> {
    let value = payload(operation);
    let outside = value
        .get("outside")
        .is_some_and(|outside| literal(outside).and_then(Value::as_bool) != Some(false));
    let thin = value.pointer("/output/body").and_then(kind) == Some("thin");
    if outside || thin || value.get("draft").is_some() {
        return Err(refused(
            "its draft, thin wall, or outside cut can reach past the profile sketch",
        ));
    }
    if value.get("origin").and_then(kind) != Some("profile_plane") {
        return Err(refused("it does not start on the sketch plane"));
    }
    let (sketch, _) = super::super::ops::profile(value.get("profile"), feature, plan, sketches)
        .map_err(|_| refused("its profile is not one sketch"))?;
    let [origin, u, normal] = sketches
        .frame(sketch)
        .ok_or_else(|| refused("its profile sketch has no resolved plane"))?;
    let (Some(u), Some(normal)) = (unit(u), unit(normal)) else {
        return Err(refused("its profile sketch has no resolved plane"));
    };
    let ([ux, uy, uz], [nx, ny, nz]) = (u, normal);
    let v = [ny * uz - nz * uy, nz * ux - nx * uz, nx * uy - ny * ux];
    let region = sketches
        .solid_curves(sketch)
        .and_then(|curves| bounds(curves.values()))
        .map(hull)
        .filter(|region| region.len() > 2)
        .ok_or_else(|| {
            refused("its profile sketch is not proven closed by lines, arcs, and circles")
        })?;
    let direction = value.get("direction");
    let travel = match direction.and_then(kind) {
        Some("profile_normal") => match direction.and_then(|d| d.get("reversed")) {
            None => Some(1.0),
            Some(reversed) => {
                literal(reversed)
                    .and_then(Value::as_bool)
                    .map(|reversed| if reversed { -1.0 } else { 1.0 })
            }
        },
        Some("along") => direction
            .and_then(|d| d.pointer("/direction/resolved"))
            .and_then(vector)
            .and_then(unit)
            .map(|travel| dot(travel, normal))
            .filter(|along| along.abs() >= 1.0 - 1e-12)
            .map(f64::signum),
        _ => None,
    }
    .ok_or_else(|| refused("its direction along the sketch normal is not stated"))?;
    let other = if side == "start" { "end" } else { "start" };
    let limit = value.pointer(&format!("/span/{other}"));
    let from = match limit.and_then(kind) {
        Some("at_origin") => Some(0.0),
        Some("to_plane") => limit.and_then(|limit| {
            let resolved = payload(limit).get("resolved")?;
            let point = resolved.get("origin").and_then(vector)?;
            let facing = resolved.get("normal").and_then(vector).and_then(unit)?;
            (dot(facing, normal).abs() >= 1.0 - 1e-9).then(|| dot(minus(point, origin), normal))
        }),
        _ => None,
    }
    .ok_or_else(|| refused("its other end is not a plane parallel to the sketch"))?;
    // A limit at the start of the span lies against the direction from the other one.
    let toward = if side == "start" { -travel } else { travel };
    Ok(Sweep {
        origin,
        u,
        v,
        normal,
        region,
        from,
        toward,
    })
}

#[cfg(test)]
mod tests;
