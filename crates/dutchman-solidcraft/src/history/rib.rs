//! Ribs that grow in the plane of their sketch, as SolidCraft ribs.
//!
//! SolidCraft centers the thickness of a rib on its sketch plane. A rib on one side of the
//! source's sketch takes a copy of that sketch on a plane that stands off by half of the
//! thickness parameter, so a new thickness keeps the rib on its side.
//!
//! SolidCraft chooses the side of the curves that a rib fills: the side where more of the curve
//! faces the part. The rib is written only where that is the side the source states. The proof is
//! a stretch of the curve whose rays away from the stated side meet no face of the solid before the rib,
//! or of the final solid where the source stores no state before it and no later step removes
//! material.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::sketch::{cross, dot, number, unit, v3, V3};
use super::{name, Context};

/// Points closer than this (mm) are one point.
const SAME: f64 = 1e-6;
/// The least cosine between the stated direction and the normal of the curves' chord.
const TOWARD: f64 = 1e-3;
/// Rays tried from the curves, spread evenly along the whole chain.
const RAYS: u32 = 48;
/// The rays in a row that must meet nothing. SolidCraft spreads its own rays evenly along the
/// chain, at most a quarter of its length apart, so one of them lies between the first and the
/// last of these.
const CLEAR: usize = 13;
/// The most curves of one rib, and the most faces a ray is tested against.
const CURVES: usize = 1000;
const FACES: usize = 20_000;

pub(super) fn map(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    preceding: &[Value],
) -> Result<Value, String> {
    if !crate::VersionGate::Rib.supported(ctx.target_version) {
        return Err(format!(
            "ribs need SolidCraft 0.58 or newer (target {}); choose a newer target to keep this feature editable",
            ctx.target_version.minor()
        ));
    }
    let source = definition
        .get("sketch")
        .and_then(Value::as_str)
        .ok_or("the sketch of the rib is not resolved")?;
    let thickness = number(definition.get("thickness"))
        .filter(|value| *value > 0.0)
        .ok_or("the thickness of the rib is not resolved")?;
    let direction = v3(definition.get("direction"))
        .and_then(unit)
        .ok_or("which side of its curves the rib fills is not resolved")?;
    let frame = |key: &str| {
        v3(ctx
            .row("sketches", source)?
            .pointer("/placement/frame")?
            .get(key))
    };
    let (Some(origin), Some(normal), Some(x)) = (
        frame("origin"),
        frame("normal").and_then(unit),
        frame("u_axis").and_then(unit),
    ) else {
        return Err("the plane of its sketch is not resolved".into());
    };
    let y = cross(normal, x);
    let outward = match definition.get("side").and_then(Value::as_str) {
        Some("both") => None,
        Some("along") => Some(normal),
        Some("against") => Some(normal.map(|value| -value)),
        _ => {
            return Err("the side of the sketch plane that the rib lies on is not resolved".into())
        }
    };
    let expression = definition
        .get("thickness_parameter")
        .and_then(Value::as_str)
        .and_then(|id| ctx.params.get(id))
        .cloned();
    let chain = chain(source, ctx)?;
    let mapped = ctx
        .sketches
        .get(source)
        .ok_or("its sketch is not an earlier mapped sketch")?;
    let emitted = cross(mapped.x_dir, mapped.y_dir);
    let sketch = mapped.feature;
    let points: Vec<V3> = chain
        .points
        .iter()
        .map(|[u, v]| add(add(origin, x, *u), y, *v))
        .collect();
    let mut curves = Vec::new();
    for entity in &chain.entities {
        curves.extend(
            mapped
                .curve(entity)
                .ok_or("the rib uses a curve the sketch does not carry")?
                .ids(),
        );
    }
    let middle = outward.map_or([0.0; 3], |side| side.map(|value| value * thickness / 2.0));
    let before = feature
        .get("id")
        .and_then(Value::as_str)
        .and_then(|id| ctx.states()?.records_before(id))
        .and_then(|records| serde_json::to_value(&*records).ok());
    if before.is_none() && !only_grows_after(feature, ctx) {
        return Err("the source stores no state of the part before the rib, and a later step may have removed material beside it, so the side SolidCraft fills cannot be proven".into());
    }
    let solid = Solid::new(before.as_ref().unwrap_or(ctx.geometry));
    toward(&points, middle, normal, direction, &solid)?;

    let (sketch, thickness) = match outward {
        None => (
            sketch,
            expression.unwrap_or_else(|| format!("{thickness} mm")),
        ),
        Some(side) => {
            let parameter = expression.ok_or(
                "the rib lies on one side of its sketch, and SolidCraft keeps it there only with a thickness parameter, which the source does not state",
            )?;
            let sign = if dot(side, emitted) > 0.0 { "" } else { "-" };
            let copy = shifted(
                feature,
                sketch,
                &format!("{sign}({parameter}) / 2"),
                ctx,
                preceding,
            )?;
            (copy, parameter)
        }
    };
    let id = ctx.id();
    ctx.builds = true;
    Ok(json!({
        "id": id,
        "name": name(feature).map(str::to_owned).unwrap_or_else(|| format!("Rib{id}")),
        "type": "rib",
        "suppressed": false,
        "sketch": sketch,
        "curves": curves,
        "thickness": thickness,
        "extend": true,
        "whole_curves": true,
    }))
}

/// Whether no active step after `feature` can remove material, so that the final solid still holds
/// all of the solid before it.
fn only_grows_after(feature: &Value, ctx: &Context) -> bool {
    let ordinal = |row: &Value| row.get("ordinal").and_then(Value::as_u64);
    let Some(own) = ordinal(feature) else {
        return false;
    };
    ctx.arena("features")
        .iter()
        .filter(|row| ordinal(row).is_none_or(|at| at > own))
        .all(|row| match super::growth_of(row) {
            super::Growth::Inert => true,
            super::Growth::Builds => match super::operation_kind(row) {
                Some("rib") => true,
                Some("extrude" | "revolve") => matches!(
                    super::operation(row).get("op").and_then(Value::as_str),
                    Some("join" | "new_body")
                ),
                _ => false,
            },
            _ => false,
        })
}

/// Copies the SolidCraft sketch `sketch` to a plane that stands off by `distance`, and gives the
/// id of the copy.
fn shifted(
    feature: &Value,
    sketch: u64,
    distance: &str,
    ctx: &mut Context,
    preceding: &[Value],
) -> Result<u64, String> {
    const MISSING: &str = "its sketch is not an earlier mapped sketch";
    let mut copy = preceding
        .iter()
        .find(|row| row.get("id").and_then(Value::as_u64) == Some(sketch))
        .cloned()
        .ok_or(MISSING)?;
    let id = ctx.id();
    let fields = copy.as_object_mut().ok_or(MISSING)?;
    let base = fields.get("plane").cloned().ok_or(MISSING)?;
    fields.insert("id".to_owned(), json!(id));
    fields.insert(
        "name".to_owned(),
        json!(format!("{} middle", name(feature).unwrap_or("Rib"))),
    );
    fields.insert(
        "plane".to_owned(),
        json!({"type": "offset", "base": base, "distance": distance}),
    );
    ctx.extra.push(copy);
    Ok(id)
}

/// The lines of a rib's sketch as one open chain.
struct Chain {
    entities: Vec<String>,
    points: Vec<[f64; 2]>,
}

fn chain(sketch: &str, ctx: &Context) -> Result<Chain, String> {
    const OPEN: &str =
        "the lines of its sketch are not one open chain, so a rib along them is not supported yet";
    let mut lines = Vec::new();
    for entity in ctx.arena("sketch_entities") {
        if entity.get("sketch").and_then(Value::as_str) != Some(sketch)
            || entity.get("construction").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        let geometry = entity.get("geometry").unwrap_or(&Value::Null);
        match geometry.get("kind").and_then(Value::as_str) {
            Some("point") => continue,
            Some("line") => {}
            _ => return Err("a rib along a curve that is not a line is not supported yet".into()),
        }
        let end = |key: &str| {
            let at = geometry.get(key)?;
            Some([number(at.get("u"))?, number(at.get("v"))?])
        };
        let (Some(id), Some(start), Some(stop)) = (
            entity.get("id").and_then(Value::as_str),
            end("start"),
            end("end"),
        ) else {
            return Err("a line of its sketch is not resolved".into());
        };
        lines.push((id, start, stop));
        if lines.len() > CURVES {
            return Err("a rib along more than 1000 curves is not supported yet".into());
        }
    }
    let same = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) <= SAME;
    let meets = |at: [f64; 2]| {
        lines
            .iter()
            .flat_map(|(_, start, stop)| [*start, *stop])
            .filter(|other| same(at, *other))
            .count()
    };
    // Start at a free end; the first line's own start where that is one.
    let mut at = lines
        .iter()
        .flat_map(|(_, start, stop)| [*start, *stop])
        .find(|at| meets(*at) == 1)
        .ok_or(if lines.is_empty() {
            "its sketch has no lines"
        } else {
            OPEN
        })?;
    let mut chain = Chain {
        entities: Vec::new(),
        points: vec![at],
    };
    let mut rest = lines.clone();
    while let Some(index) = rest
        .iter()
        .position(|(_, start, stop)| same(*start, at) || same(*stop, at))
    {
        if meets(at) > 2 {
            return Err(OPEN.into());
        }
        let (id, start, stop) = rest.swap_remove(index);
        at = if same(start, at) { stop } else { start };
        chain.entities.push(id.to_owned());
        chain.points.push(at);
    }
    if !rest.is_empty() {
        return Err(OPEN.into());
    }
    Ok(chain)
}

/// Proves that SolidCraft fills the side `direction` of the chain `points`, moved by `middle` to
/// the middle of the wall. The wall faces the part along the whole chain there, so one of
/// SolidCraft's rays that meets nothing on the other side decides its choice.
fn toward(
    points: &[V3],
    middle: V3,
    normal: V3,
    direction: V3,
    solid: &Solid<'_>,
) -> Result<(), String> {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return Err("its sketch has no lines".into());
    };
    let chord = unit(sub(*last, *first)).ok_or("the lines of its sketch end where they start")?;
    let across = cross(normal, chord);
    let lean = dot(across, direction);
    if lean.abs() < TOWARD {
        return Err(
            "which side of its curves the rib fills is not clear from its direction".into(),
        );
    }
    let away = across.map(|value| if lean > 0.0 { -value } else { value });
    let faces = solid.arena("faces");
    let moved = solid
        .arena("bodies")
        .any(|body| body.get("transform").is_some_and(|value| !value.is_null()));
    let carriers: Vec<Carrier> = faces
        .take(FACES + 1)
        .map(|face| solid.carrier(face))
        .collect();
    if carriers.is_empty() || carriers.len() > FACES || moved {
        return Err("the file states no solid that proves which side SolidCraft fills".into());
    }
    let starts = spread(points)
        .ok_or("the lines of its sketch have no length")?
        .into_iter()
        .map(|at| add(at, middle, 1.0));
    let mut run = 0;
    let mut longest = 0;
    for from in starts {
        let free = carriers.iter().all(|carrier| !carrier.may_meet(from, away));
        run = if free { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    if longest >= CLEAR {
        Ok(())
    } else {
        Err("the part has material on both sides of the rib's curves, and SolidCraft chooses the side a rib fills itself, so the stated side cannot be proven".into())
    }
}

/// `RAYS` points spread evenly along the length of the chain `points`.
fn spread(points: &[V3]) -> Option<Vec<V3>> {
    let mut lines = Vec::new();
    let mut length = 0.0;
    for ends in points.windows(2) {
        let [start, stop] = ends else { return None };
        let run = sub(*stop, *start);
        let long = dot(run, run).sqrt();
        lines.push((*start, run, length, long));
        length += long;
    }
    (0..RAYS)
        .map(|ray| {
            let at = (f64::from(ray) + 0.5) / f64::from(RAYS) * length;
            let (start, run, before, long) = lines
                .iter()
                .find(|(_, _, before, long)| *long > 0.0 && at <= before + long)
                .or(lines.last())?;
            (*long > 0.0).then(|| add(*start, *run, ((at - before) / long).min(1.0)))
        })
        .collect()
}

/// What a ray can meet of one face. Where the trimmed face is not known, it is at least the face.
enum Carrier {
    /// A flat face inside an area that holds it, or its whole plane.
    Plane {
        origin: V3,
        normal: V3,
        outline: Option<Vec<V3>>,
    },
    /// An endless cylinder.
    Cylinder { origin: V3, axis: V3, radius: f64 },
    /// A ball.
    Ball { center: V3, radius: f64 },
    /// Anything.
    Unknown,
}

impl Carrier {
    fn may_meet(&self, from: V3, ray: V3) -> bool {
        match self {
            Self::Plane {
                origin,
                normal,
                outline,
            } => {
                let slope = dot(*normal, ray);
                let height = dot(*normal, sub(*origin, from));
                if slope.abs() <= f64::EPSILON {
                    return height.abs() <= SAME && outline.is_none();
                }
                let along = height / slope;
                if along <= SAME {
                    return false;
                }
                let at = add(from, ray, along);
                outline
                    .as_ref()
                    .is_none_or(|outline| within(outline, *normal, at))
            }
            Self::Cylinder {
                origin,
                axis,
                radius,
            } => {
                let flat = |v: V3| add(v, *axis, -dot(v, *axis));
                meets_ball(flat(sub(from, *origin)), flat(ray), *radius)
            }
            Self::Ball { center, radius } => meets_ball(sub(from, *center), ray, *radius),
            Self::Unknown => true,
        }
    }
}

/// Whether the ray from `from` along `ray` comes within `radius` of the origin.
fn meets_ball(from: V3, ray: V3, radius: f64) -> bool {
    let square = dot(ray, ray);
    let along = if square <= f64::EPSILON {
        0.0
    } else {
        (-dot(from, ray) / square).max(0.0)
    };
    let nearest = add(from, ray, along);
    dot(nearest, nearest).sqrt() <= radius + SAME
}

/// The solid the rays are tested against: the stored one before the rib, else the final one.
struct Solid<'a>(BTreeMap<&'a str, BTreeMap<&'a str, &'a Value>>);

impl<'a> Solid<'a> {
    fn new(geometry: &'a Value) -> Self {
        let arenas = geometry.as_object().into_iter().flatten();
        Self(
            arenas
                .map(|(arena, rows)| {
                    let rows = rows.as_array().into_iter().flatten();
                    let by_id = rows.filter_map(|row| Some((row.get("id")?.as_str()?, row)));
                    (arena.as_str(), by_id.collect())
                })
                .collect(),
        )
    }

    fn arena(&self, name: &str) -> impl Iterator<Item = &'a Value> + '_ {
        self.0
            .get(name)
            .into_iter()
            .flat_map(|rows| rows.values().copied())
    }

    fn row(&self, arena: &str, id: &str) -> Option<&'a Value> {
        self.0.get(arena)?.get(id).copied()
    }

    fn carrier(&self, face: &Value) -> Carrier {
        self.known_carrier(face).unwrap_or(Carrier::Unknown)
    }

    fn known_carrier(&self, face: &Value) -> Option<Carrier> {
        let surface = self.row("surfaces", face.get("surface")?.as_str()?)?;
        let geometry = surface.pointer("/geometry/value")?;
        let origin = v3(geometry.get("origin").or_else(|| geometry.get("center")))?;
        match geometry.get("kind")?.as_str()? {
            "plane" => {
                let normal = unit(v3(geometry.get("normal"))?)?;
                Some(Carrier::Plane {
                    origin,
                    normal,
                    outline: self.outline(face, normal),
                })
            }
            "cylinder" => Some(Carrier::Cylinder {
                origin,
                axis: unit(v3(geometry.get("axis"))?)?,
                radius: number(geometry.get("radius"))?,
            }),
            "sphere" => Some(Carrier::Ball {
                center: origin,
                radius: number(geometry.get("radius"))?,
            }),
            "torus" => Some(Carrier::Ball {
                center: origin,
                radius: number(geometry.get("major_radius"))?
                    + number(geometry.get("minor_radius"))?,
            }),
            _ => None,
        }
    }

    /// The corners of an area of a flat face's plane that holds the whole face: its outline where
    /// that is one loop of lines, else the rectangle around its lines and full circles.
    fn outline(&self, face: &Value, normal: V3) -> Option<Vec<V3>> {
        let loops = face.get("loops")?;
        let rings: Vec<&Value> = match loops.get("outer") {
            Some(outer) => vec![outer],
            None => loops.get("loops")?.as_array()?.iter().collect(),
        };
        let mut corners = Vec::new();
        let mut circles = Vec::new();
        for ring in &rings {
            for coedge in self
                .row("loops", ring.as_str()?)?
                .pointer("/boundary/coedges")?
                .as_array()?
            {
                let coedge = self.row("coedges", coedge.as_str()?)?;
                let edge = self.row("edges", coedge.get("edge")?.as_str()?)?;
                let curve = self
                    .row("curves", edge.pointer("/carrier/curve")?.as_str()?)?
                    .pointer("/geometry/value")?;
                match curve.get("kind")?.as_str()? {
                    "line" => {}
                    "circle" => {
                        circles.push((v3(curve.get("center"))?, number(curve.get("radius"))?));
                    }
                    _ => return None,
                }
                let end = if coedge.get("sense").and_then(Value::as_str) == Some("reversed") {
                    "end"
                } else {
                    "start"
                };
                let vertex = self.row("vertices", edge.get("ends")?.get(end)?.as_str()?)?;
                let point = self.row("points", vertex.get("point")?.as_str()?)?;
                corners.push(v3(point.get("position"))?);
            }
        }
        if rings.len() == 1 && circles.is_empty() {
            return (corners.len() > 2).then_some(corners);
        }
        let base = *corners.first()?;
        let [x, y] = axes(normal)?;
        let mut low = [0.0_f64; 2];
        let mut high = [0.0_f64; 2];
        let around = corners.into_iter().map(|at| (at, 0.0)).chain(circles);
        for (at, radius) in around {
            let from = sub(at, base);
            let flat = [dot(from, x), dot(from, y)];
            for ((low, high), at) in low.iter_mut().zip(&mut high).zip(flat) {
                *low = low.min(at - radius);
                *high = high.max(at + radius);
            }
        }
        let corner = |u: f64, v: f64| add(add(base, x, u), y, v);
        let ([u0, v0], [u1, v1]) = (low, high);
        Some(vec![
            corner(u0, v0),
            corner(u1, v0),
            corner(u1, v1),
            corner(u0, v1),
        ])
    }
}

/// Two directions square to `normal` and to each other.
fn axes(normal: V3) -> Option<[V3; 2]> {
    let x = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .into_iter()
        .map(|axis| cross(normal, axis))
        .max_by(|a, b| dot(*a, *a).total_cmp(&dot(*b, *b)))
        .and_then(unit)?;
    Some([x, cross(normal, x)])
}

/// Whether `at`, on the plane of `outline`, is inside it or on it.
fn within(outline: &[V3], normal: V3, at: V3) -> bool {
    let mut inside = false;
    let Some([x, y]) = axes(normal) else {
        return true;
    };
    let flat = |p: V3| [dot(sub(p, at), x), dot(sub(p, at), y)];
    let next = outline.iter().skip(1).chain(outline.first());
    for (a, b) in outline.iter().zip(next) {
        let (a, b) = (flat(*a), flat(*b));
        let run = [b[0] - a[0], b[1] - a[1]];
        let length = run[0].hypot(run[1]);
        let along = if length <= SAME {
            0.0
        } else {
            (-(a[0] * run[0] + a[1] * run[1]) / (length * length)).clamp(0.0, 1.0)
        };
        if (a[0] + run[0] * along).hypot(a[1] + run[1] * along) <= SAME {
            return true;
        }
        if (a[1] > 0.0) != (b[1] > 0.0) && a[0] - a[1] * run[0] / run[1] > 0.0 {
            inside = !inside;
        }
    }
    inside
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// `a` moved by `k` along `b`.
fn add(a: V3, b: V3, k: f64) -> V3 {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}

#[cfg(test)]
mod tests;
