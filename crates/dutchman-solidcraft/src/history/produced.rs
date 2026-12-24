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
const TRIMMED: &str = "a fillet or chamfer may have trimmed its removed face past the point \
                       Dutchman picks on it";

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

/// What fillets and chamfers since the extrude can have trimmed from its faces.
#[derive(Clone, Copy, Default)]
struct Trim {
    /// How far (mm) they reach from an edge between faces at a right angle.
    reach: f64,
    /// Whether that holds only where the profile's corners are right angles.
    square_only: bool,
}

/// One point on each face that `value` names (`{feature, surfaces, reach, square_only}`).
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
    let trim = Trim {
        reach: number(value.get("reach")).ok_or(TRIMMED)?,
        square_only: value.get("square_only").and_then(Value::as_bool) != Some(false),
    };
    let mut points: Vec<V3> = Vec::new();
    for surface in surfaces {
        let point = point(surface, sketch, &entities, swept, trim)?;
        if points.contains(&point) {
            return Err("its removed faces name one face twice".to_owned());
        }
        points.push(point);
    }
    Ok(points)
}

/// The loops of its sketch that `swept` sweeps.
fn swept_loops<'s>(sketch: &'s Value, swept: &Swept) -> Result<Vec<&'s [Value]>, String> {
    let all = super::crossing::loops(sketch);
    match &swept.loops {
        None => Ok(all),
        Some(indices) => indices
            .iter()
            .map(|&index| all.get(index).copied())
            .collect::<Option<_>>()
            .ok_or_else(|| "its extrude's profile is not in the sketch".to_owned()),
    }
}

/// Whether the extrude that `value` names sweeps one region, and so makes one body.
pub(super) fn one_region(value: &Value, ctx: &Context) -> bool {
    let region = || {
        let swept = ctx.swept.get(value.get("feature")?.as_str()?)?;
        let sketch = ctx.row("sketches", &swept.sketch)?;
        let entities = super::profile::sketch_entities(ctx, &swept.sketch);
        cap_point(&swept_loops(sketch, swept).ok()?, &entities).ok()
    };
    region().is_some()
}

/// A point on the one face of `swept` that lies on `surface`, clear of everything `trim` can
/// have taken from that face.
fn point(
    surface: &Value,
    sketch: &Value,
    entities: &[&Value],
    swept: &Swept,
    trim: Trim,
) -> Result<V3, String> {
    const MALFORMED: &str = "its removed face's surface is malformed";
    let end = &swept.end;
    let wanted = swept_loops(sketch, swept)?;
    let origin = v3(surface.get("origin")).ok_or(MALFORMED)?;
    let from = minus(origin, end.origin);
    let at = |[u, v]: P2, height: f64| -> V3 {
        let mut world = end.origin;
        for (((world, x), y), normal) in world.iter_mut().zip(end.x).zip(end.y).zip(end.normal) {
            *world += u * x + v * y + height * normal;
        }
        world
    };
    let middle = (swept.base + end.height) / 2.0;
    // From the middle of a side face to either of its caps.
    let half_span = (end.height - swept.base).abs() / 2.0;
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
    let found: Vec<(V3, f64)> = match kind(surface).as_deref() {
        Some("plane") => {
            let normal = v3(surface.get("normal")).and_then(unit).ok_or(MALFORMED)?;
            let facing = dot(normal, end.normal).abs();
            if facing > 1.0 - ALIGNED {
                let height = dot(from, end.normal);
                let at_end = (height - end.height).abs() <= NEAR;
                let at_start = (height - swept.base).abs() <= NEAR;
                let height = match (at_end, at_start) {
                    (true, false) => end.height,
                    (false, true) => swept.base,
                    (false, false) => return Err(NONE.to_owned()),
                    // The caps are too close together for the plane to say which one is meant.
                    (true, true) => return Err(MANY.to_owned()),
                };
                let inside = cap_point(&wanted, entities)?;
                if trim.reach > 0.0 {
                    let profile = curves()?;
                    let clearance = cap_clearance(inside, &profile).ok_or(TRIMMED)?;
                    clear_of_blends(clearance, trim, &profile)?;
                }
                return Ok(at(inside, height));
            }
            if facing > ALIGNED {
                return Err(NONE.to_owned());
            }
            let off = |p: P2| dot(minus(at(p, 0.0), origin), normal).abs();
            let mut found: Vec<(V3, f64)> = Vec::new();
            for geometry in curves()? {
                match kind(geometry).as_deref() {
                    Some("line") => {
                        let (Some(a), Some(b)) =
                            (p2(geometry.get("start")), p2(geometry.get("end")))
                        else {
                            return Err("its extrude's profile curves are not all known".to_owned());
                        };
                        if off(a) <= NEAR && off(b) <= NEAR {
                            let middle_point = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                            let clearance = (super::sketch::distance(a, b) / 2.0).min(half_span);
                            found.push((at(middle_point, middle), clearance));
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
            let mut found: Vec<(V3, f64)> = Vec::new();
            for geometry in curves()? {
                // The angle of the point, and how much of the circle the face turns through
                // on each side of it; a whole circle has no edge along the sweep.
                let (angle, half_turn) = match kind(geometry).as_deref() {
                    // Clear of the angle where a whole circle starts.
                    Some("circle") => (1.0, f64::INFINITY),
                    Some("arc") => {
                        match (
                            number(geometry.get("start_angle")),
                            number(geometry.get("end_angle")),
                        ) {
                            (Some(start), Some(stop)) => {
                                ((start + stop) / 2.0, (stop - start).abs() / 2.0)
                            }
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
                    let on = [c[0] + r * angle.cos(), c[1] + r * angle.sin()];
                    found.push((at(on, middle), (r * half_turn).min(half_span)));
                }
            }
            found
        }
        _ => return Err("its removed face is neither a plane nor a cylinder".to_owned()),
    };
    match found.as_slice() {
        [(point, clearance)] => {
            if trim.reach > 0.0 {
                clear_of_blends(*clearance, trim, &curves()?)?;
            }
            Ok(*point)
        }
        [] => Err(NONE.to_owned()),
        _ => Err(MANY.to_owned()),
    }
}

/// Refuses a point that the blends may have trimmed away: its clearance to every edge of the
/// untrimmed face must exceed all they reach, made longer by the sharpest corner of `profile`.
fn clear_of_blends(clearance: f64, trim: Trim, profile: &[&Value]) -> Result<(), String> {
    let factor = corner_factor(profile, trim.square_only).ok_or(TRIMMED)?;
    if clearance > trim.reach * factor + NEAR {
        Ok(())
    } else {
        Err(TRIMMED.to_owned())
    }
}

/// The angles an arc starts at and turns through, the turn signed.
fn arc_turn(geometry: &Value) -> Option<(f64, f64)> {
    let start = number(geometry.get("start_angle"))?;
    let stop = number(geometry.get("end_angle"))?;
    Some((start, stop - start))
}

/// How far `p` is from the nearest curve of the profile. `None` for a curve not measured here.
fn cap_clearance(p: P2, profile: &[&Value]) -> Option<f64> {
    profile.iter().try_fold(f64::INFINITY, |nearest, geometry| {
        let away = match geometry.get("kind").and_then(Value::as_str)? {
            "line" => super::crossing::distance_to_edge(
                p,
                p2(geometry.get("start"))?,
                p2(geometry.get("end"))?,
            ),
            kind @ ("arc" | "circle") => {
                let c = p2(geometry.get("center"))?;
                let r = number(geometry.get("radius"))?;
                let to_circle = (super::sketch::distance(p, c) - r).abs();
                if kind == "circle" {
                    to_circle
                } else {
                    let (start, turn) = arc_turn(geometry)?;
                    let angle = (p[1] - c[1]).atan2(p[0] - c[0]);
                    let along = ((angle - start) * turn.signum()).rem_euclid(std::f64::consts::TAU);
                    if along <= turn.abs() {
                        to_circle
                    } else {
                        [start, start + turn]
                            .into_iter()
                            .map(|a| {
                                let end = [c[0] + r * a.cos(), c[1] + r * a.sin()];
                                super::sketch::distance(p, end)
                            })
                            .fold(f64::INFINITY, f64::min)
                    }
                }
            }
            _ => return None,
        };
        Some(nearest.min(away))
    })
}

/// How much farther than at a right angle a blend can reach along a face, at the sharpest
/// corner of `profile`. `None` when the profile's corners can't all be told, when a curved side
/// meets the next at an angle, or when `square_only` and a corner is not a right angle.
fn corner_factor(profile: &[&Value], square_only: bool) -> Option<f64> {
    use std::f64::consts::{FRAC_PI_2, PI};
    /// How far (radians) a corner may be from smooth or square.
    const TURN: f64 = 1e-3;
    // Each end of each open curve: where it is, the way the curve leaves it, and whether it
    // is straight.
    let mut ends: Vec<(P2, P2, bool)> = Vec::new();
    for geometry in profile {
        match geometry.get("kind").and_then(Value::as_str)? {
            "line" => {
                let (a, b) = (p2(geometry.get("start"))?, p2(geometry.get("end"))?);
                let length = super::sketch::distance(a, b);
                if length <= NEAR {
                    return None;
                }
                let way = [(b[0] - a[0]) / length, (b[1] - a[1]) / length];
                ends.push((a, way, true));
                ends.push((b, [-way[0], -way[1]], true));
            }
            "arc" => {
                let c = p2(geometry.get("center"))?;
                let r = number(geometry.get("radius"))?;
                let (start, turn) = arc_turn(geometry)?;
                for (angle, sign) in [(start, turn.signum()), (start + turn, -turn.signum())] {
                    let end = [c[0] + r * angle.cos(), c[1] + r * angle.sin()];
                    let way = [-sign * angle.sin(), sign * angle.cos()];
                    ends.push((end, way, false));
                }
            }
            "circle" => {}
            _ => return None,
        }
    }
    let mut factor = 1.0_f64;
    for (index, &(at, way, straight)) in ends.iter().enumerate() {
        let mut met = ends
            .iter()
            .enumerate()
            .filter(|(other, end)| *other != index && super::sketch::distance(end.0, at) <= NEAR);
        let (Some((_, &(_, next, next_straight))), None) = (met.next(), met.next()) else {
            return None;
        };
        let corner = (way[0] * next[0] + way[1] * next[1])
            .clamp(-1.0, 1.0)
            .acos();
        if corner > PI - TURN {
            continue;
        }
        if !straight || !next_straight || (square_only && (corner - FRAC_PI_2).abs() > TURN) {
            return None;
        }
        factor = factor.max(1.0 / (corner / 2.0).tan());
    }
    factor.is_finite().then_some(factor)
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
