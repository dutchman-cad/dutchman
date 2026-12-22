//! Faces of a blind extrude (one-sided or symmetric), found by the surface the source states for them.
//!
//! A source can name a face only by the extrude that made it, and store no model before the
//! step that selects it. The faces of that extrude follow from its sketch and its two ends:
//! two caps, and one side face for each curve of the profile. The stated surface has to be the
//! surface of exactly one of them; the point on that face comes from the sketch.

use serde_json::Value;

use super::cap::End;
use super::sketch::{dot, number, p2, unit, v3, P2, V3};
use super::Context;

/// How far (mm) a face may be from the stated surface.
const NEAR: f64 = crate::tolerances::CAP_PLANE_MM;
/// How far from square or parallel two unit directions may be.
const ALIGNED: f64 = 1e-6;
const MANY: &str = "its removed face's surface fits more than one face of its extrude";
const NONE: &str = "its removed face's surface fits no face of its extrude";

/// A mapped blind extrude that made a new body.
#[derive(Clone)]
pub(super) struct Swept {
    /// The sketch plane, and the far end of the sweep.
    pub(super) end: End,
    /// Distance from the sketch plane to the near end, along the sketch normal.
    pub(super) base: f64,
    /// The source sketch.
    pub(super) sketch: String,
    /// The profile loops it sweeps, by index; `None` for all of them.
    pub(super) loops: Option<Vec<usize>>,
}

/// One point on each face that `value` names (`{feature, surfaces}`).
pub(super) fn points(value: &Value, ctx: &Context) -> Result<Vec<V3>, String> {
    let swept = value
        .get("feature")
        .and_then(Value::as_str)
        .and_then(|id| ctx.swept.get(id))
        .ok_or("its removed face's extrude was not rebuilt as a blind extrude of a sketch")?;
    let sketch = ctx
        .row("sketches", &swept.sketch)
        .ok_or("its removed face's extrude has no source sketch")?;
    let entities = super::profile::sketch_entities(ctx, &swept.sketch);
    let surfaces = value
        .get("surfaces")
        .and_then(Value::as_array)
        .filter(|surfaces| !surfaces.is_empty())
        .ok_or("its removed faces are not given")?;
    let mut points: Vec<V3> = Vec::new();
    for surface in surfaces {
        let point = point(surface, sketch, &entities, swept)?;
        if points.contains(&point) {
            return Err("its removed faces name one face twice".to_owned());
        }
        points.push(point);
    }
    Ok(points)
}

/// A point on the one face of `swept` that lies on `surface`.
fn point(
    surface: &Value,
    sketch: &Value,
    entities: &[&Value],
    swept: &Swept,
) -> Result<V3, String> {
    const MALFORMED: &str = "its removed face's surface is malformed";
    let end = &swept.end;
    let origin = v3(surface.get("origin")).ok_or(MALFORMED)?;
    let from = minus(origin, end.origin);
    let at = |[u, v]: P2, height: f64| -> V3 {
        let mut world = end.origin;
        for (((world, x), y), normal) in world.iter_mut().zip(end.x).zip(end.y).zip(end.normal) {
            *world += u * x + v * y + height * normal;
        }
        world
    };
    let all = super::crossing::loops(sketch);
    let wanted: Vec<&[Value]> = match &swept.loops {
        None => all,
        Some(indices) => indices
            .iter()
            .map(|&index| all.get(index).copied())
            .collect::<Option<_>>()
            .ok_or("its extrude's profile is not in the sketch")?,
    };
    let middle = (swept.base + end.height) / 2.0;
    let curves = || {
        wanted
            .iter()
            .flat_map(|members| members.iter())
            .map(|member| {
                let id = member.get("entity").and_then(Value::as_str)?;
                entities
                    .iter()
                    .find(|entity| entity.get("id").and_then(Value::as_str) == Some(id))?
                    .get("geometry")
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| "its extrude's profile curves are not all known".to_owned())
    };
    let kind = |value: &Value| value.get("kind").and_then(Value::as_str).map(str::to_owned);
    let found: Vec<V3> = match kind(surface).as_deref() {
        Some("plane") => {
            let normal = v3(surface.get("normal")).and_then(unit).ok_or(MALFORMED)?;
            let facing = dot(normal, end.normal).abs();
            if facing > 1.0 - ALIGNED {
                let height = dot(from, end.normal);
                if (height - end.height).abs() > NEAR && (height - swept.base).abs() > NEAR {
                    return Err(NONE.to_owned());
                }
                let height = if (height - end.height).abs() <= NEAR {
                    end.height
                } else {
                    swept.base
                };
                return Ok(at(cap_point(&wanted, entities)?, height));
            }
            if facing > ALIGNED {
                return Err(NONE.to_owned());
            }
            let off = |p: P2| dot(minus(at(p, 0.0), origin), normal).abs();
            let mut found = Vec::new();
            for geometry in curves()? {
                match kind(geometry).as_deref() {
                    Some("line") => {
                        let (Some(a), Some(b)) =
                            (p2(geometry.get("start")), p2(geometry.get("end")))
                        else {
                            return Err("its extrude's profile curves are not all known".to_owned());
                        };
                        if off(a) <= NEAR && off(b) <= NEAR {
                            found.push(at([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0], middle));
                        }
                    }
                    Some("arc" | "circle") => {}
                    // Another curve could be straight and lie on the plane too.
                    _ => {
                        return Err("its extrude's profile has curves this can't compare".to_owned())
                    }
                }
            }
            found
        }
        Some("cylinder") => {
            let axis = v3(surface.get("axis")).and_then(unit).ok_or(MALFORMED)?;
            let radius = number(surface.get("radius")).ok_or(MALFORMED)?;
            if dot(axis, end.normal).abs() < 1.0 - ALIGNED {
                return Err(NONE.to_owned());
            }
            let center = [dot(from, end.x), dot(from, end.y)];
            let mut found = Vec::new();
            for geometry in curves()? {
                let angle = match kind(geometry).as_deref() {
                    // Clear of the angle where a whole circle starts.
                    Some("circle") => 1.0,
                    Some("arc") => {
                        match (
                            number(geometry.get("start_angle")),
                            number(geometry.get("end_angle")),
                        ) {
                            (Some(start), Some(stop)) => (start + stop) / 2.0,
                            _ => return Err(MALFORMED.to_owned()),
                        }
                    }
                    Some("line") => continue,
                    _ => {
                        return Err("its extrude's profile has curves this can't compare".to_owned())
                    }
                };
                let (Some(c), Some(r)) =
                    (p2(geometry.get("center")), number(geometry.get("radius")))
                else {
                    return Err("its extrude's profile curves are not all known".to_owned());
                };
                if super::sketch::distance(c, center) <= NEAR && (r - radius).abs() <= NEAR {
                    found.push(at([c[0] + r * angle.cos(), c[1] + r * angle.sin()], middle));
                }
            }
            found
        }
        _ => return Err("its removed face is neither a plane nor a cylinder".to_owned()),
    };
    match found.as_slice() {
        [point] => Ok(*point),
        [] => Err(NONE.to_owned()),
        _ => Err(MANY.to_owned()),
    }
}

fn minus(a: V3, b: V3) -> V3 {
    let mut out = a;
    for (out, b) in out.iter_mut().zip(b) {
        *out -= b;
    }
    out
}

/// A point inside the one region that `loops` bound: the largest loop, less the others as holes.
fn cap_point(loops: &[&[Value]], entities: &[&Value]) -> Result<P2, String> {
    const UNCLEAR: &str = "its extrude's end cap can't be told from its profile";
    let mut rings = loops
        .iter()
        .map(|members| super::crossing::loop_ring(members, entities))
        .collect::<Option<Vec<_>>>()
        .ok_or(UNCLEAR)?;
    rings.sort_by(|a, b| super::crossing::ring_area(b).total_cmp(&super::crossing::ring_area(a)));
    let (outer, holes) = rings.split_first().ok_or(UNCLEAR)?;
    for (index, hole) in holes.iter().enumerate() {
        let first = *hole.first().ok_or(UNCLEAR)?;
        let nested = holes
            .iter()
            .enumerate()
            .any(|(other, ring)| other != index && super::crossing::inside(first, ring));
        if nested || !super::crossing::inside(first, outer) {
            return Err(MANY.to_owned());
        }
    }
    let holes: Vec<&[P2]> = holes.iter().map(Vec::as_slice).collect();
    super::crossing::interior_point(outer, &holes, 0.0).ok_or_else(|| UNCLEAR.to_owned())
}

#[cfg(test)]
mod tests;
