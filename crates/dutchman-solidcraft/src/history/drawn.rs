//! Solids SolidCraft has no feature for, drawn as a sketch and one solid feature.
//!
//! A part-turn cylinder, a prism, and a box off the model axes are extrudes of their outline; a
//! part-turn cone, a sphere or torus cut by latitudes or longitude, and a round ellipsoid are
//! revolves of half their section; a wedge is a loft between its two ends. The reader marks such
//! a primitive `drawn` and states it by its own dimensions, in the frame of its placement. The
//! sketch goes before the solid, which keeps the source step's name.
//!
//! A slanted pad is its sketch swept along one straight line, and a ruled loft through several
//! sections is one ruled loft per pair of neighbors.

use std::f64::consts::{FRAC_PI_2, TAU};

use serde_json::{json, Value};

use super::extrude::{body_names, operation};
use super::sketch::{cross, dot, number, synthesized, unit, v3, V3};
use super::{name, Context};

/// Lengths (mm) and angles (radians) closer than this are the same.
const SAME: f64 = 1e-9;

/// Most sides of a prism drawn as lines.
const SIDES: usize = 1_000;

type P2 = [f64; 2];
type Frame = (V3, V3, V3);

/// The solid feature made from the sketches drawn for it.
enum Solid {
    /// Along the first sketch's normal, by this length.
    Extrude(f64),
    /// About the frame's z axis, from its x axis toward its y axis, by this angle.
    Revolve(f64),
    /// Between the two sketches.
    Loft,
}

/// Maps a primitive the reader marked `drawn`.
pub(super) fn primitive(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
) -> Result<Value, String> {
    if ctx.target_version < crate::SolidCraftVersion::V0_60_0 {
        return Err("this primitive needs SolidCraft 0.60 or newer; choose a newer target to keep this feature editable".to_owned());
    }
    let solid = definition.get("solid").ok_or("its solid is malformed")?;
    let (origin, x, y, z) = frame(definition)?;
    let flat = |entities| vec![((origin, x, y), entities)];
    // Half a section, drawn with the axis along u and the distance from it along v. The normal
    // is then the frame's y axis, so a positive angle turns from x toward y.
    let half = |entities| vec![((origin, z, x), entities)];
    let (sketches, made) = match solid.get("kind").and_then(Value::as_str) {
        Some("box") => {
            let [length, width, height] = lengths(solid.get("size"))?;
            (
                flat(outline(&[
                    [0.0, 0.0],
                    [length, 0.0],
                    [length, width],
                    [0.0, width],
                ])),
                Solid::Extrude(height),
            )
        }
        Some("prism") => {
            let radius = length(solid.get("radius"))?;
            let sides = number(solid.get("sides"))
                .filter(|sides| sides.fract() == 0.0 && *sides >= 3.0 && *sides <= SIDES as f64)
                .ok_or("its number of sides is not a whole number from 3 to 1000")?;
            let corners: Vec<P2> = (0..sides as usize)
                .map(|index| {
                    let angle = TAU * index as f64 / sides;
                    [radius * angle.cos(), radius * angle.sin()]
                })
                .collect();
            (
                flat(outline(&corners)),
                Solid::Extrude(length(solid.get("height"))?),
            )
        }
        Some("cylinder") => {
            let radius = length(solid.get("radius"))?;
            let angle = turn(solid.get("angle"))?;
            let round = Round::circle([0.0, 0.0], radius);
            (
                flat(round.closed(0.0, angle, &[[0.0, 0.0]])),
                Solid::Extrude(length(solid.get("height"))?),
            )
        }
        Some("cone") => {
            let [bottom, top] = numbers(solid.get("radii"))?;
            let height = length(solid.get("height"))?;
            if bottom < 0.0 || top < 0.0 || (bottom == 0.0 && top == 0.0) {
                return Err("its radii are malformed".to_owned());
            }
            (
                half(outline(&[
                    [0.0, 0.0],
                    [0.0, bottom],
                    [height, top],
                    [height, 0.0],
                ])),
                Solid::Revolve(turn(solid.get("angle"))?),
            )
        }
        Some(kind @ ("sphere" | "ellipsoid")) => {
            let (across, along) = if kind == "sphere" {
                let radius = length(solid.get("radius"))?;
                (radius, radius)
            } else {
                let [across, along] = lengths(solid.get("radii"))?;
                (across, along)
            };
            let [low, high] = numbers(solid.get("latitudes"))?;
            if low < -FRAC_PI_2 - SAME || high > FRAC_PI_2 + SAME || high - low <= SAME {
                return Err("its latitudes do not run from low to high within a half turn; this is not supported yet".to_owned());
            }
            let round = Round {
                center: [0.0, 0.0],
                along,
                across,
            };
            // The section goes round from the high latitude to the low one, then back along
            // the axis.
            let (start, end) = (FRAC_PI_2 - high, FRAC_PI_2 - low);
            let ([top, _], [bottom, _]) = (round.at(start), round.at(end));
            (
                half(round.closed(start, end, &[[bottom, 0.0], [top, 0.0]])),
                Solid::Revolve(turn(solid.get("longitude"))?),
            )
        }
        Some("torus") => {
            let [major, minor] = lengths(solid.get("radii"))?;
            if minor >= major {
                return Err(
                    "a torus whose tube reaches its own axis is not supported yet".to_owned(),
                );
            }
            let [low, high] = numbers(solid.get("latitudes"))?;
            let span = high - low;
            if span <= SAME || span > TAU + SAME {
                return Err("its tube angles do not run from low to high within one turn; this is not supported yet".to_owned());
            }
            let center = [0.0, major];
            let section = if span >= TAU - SAME {
                vec![json!({"id": "tube", "geometry": {"kind": "circle",
                    "center": point(center), "radius": minor}})]
            } else {
                Round::circle(center, minor).closed(FRAC_PI_2 - high, FRAC_PI_2 - low, &[center])
            };
            (half(section), Solid::Revolve(turn(solid.get("longitude"))?))
        }
        Some("wedge") => {
            let [near, far] = numbers(solid.get("y"))?;
            if far - near <= SAME {
                return Err("its two ends are not apart; this is not supported yet".to_owned());
            }
            let end = |key: &str, height: f64| -> Result<(Frame, Vec<Value>), String> {
                let [x0, x1, z0, z1] = numbers(solid.get(key))?;
                if x1 - x0 <= SAME || z1 - z0 <= SAME {
                    return Err(
                        "a wedge that narrows to an edge or a point is not supported yet"
                            .to_owned(),
                    );
                }
                let mut at = origin;
                for (cell, step) in at.iter_mut().zip(y) {
                    *cell += height * step;
                }
                Ok((
                    (at, z, x),
                    outline(&[[z0, x0], [z1, x0], [z1, x1], [z0, x1]]),
                ))
            };
            (vec![end("base", near)?, end("top", far)?], Solid::Loft)
        }
        Some(kind) => return Err(format!("{kind} primitives are not mapped yet")),
        None => return Err("its solid is malformed".to_owned()),
    };
    let label = name(feature).unwrap_or("Primitive").to_owned();
    let operation = match operation(definition.get("op"))? {
        "join" if !ctx.builds => "new_body",
        operation => operation,
    };
    let mut ids = Vec::new();
    for (frame, entities) in &sketches {
        let id = ctx.id();
        let (sketch, _) = synthesized(id, &format!("{label} sketch"), *frame, entities)?;
        ctx.extra.push(sketch);
        ids.push(id);
    }
    let first = *ids.first().ok_or("its solid is malformed")?;
    let fields = match made {
        Solid::Extrude(length) => json!({"type": "extrude", "sketch": first,
            "profiles": {"type": "all"},
            "extent": {"direction": "positive", "distance": mm(length)}}),
        Solid::Revolve(angle) => json!({"type": "revolve", "sketch": first,
            "profiles": {"type": "all"},
            "axis": {"type": "line", "origin": origin, "dir": z},
            "angle": format!("{} deg", super::helpers::clean(angle.to_degrees())),
            "convention": "sketch_normal"}),
        Solid::Loft => {
            let sections: Vec<Value> = ids
                .iter()
                .map(|id| json!({"sketch": id, "profiles": {"type": "all"}}))
                .collect();
            json!({"type": "loft", "sections": sections})
        }
    };
    Ok(solid_feature(feature, ctx, operation, &label, fields))
}

/// Maps a pad or pocket whose `travel` is not square to its sketch: the profile swept, without
/// turning, along one straight line.
pub(super) fn slanted(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
) -> Result<Value, String> {
    if ctx.target_version < crate::SolidCraftVersion::V0_60_0 {
        return Err("a slanted pad needs SolidCraft 0.60 or newer; choose a newer target to keep this feature editable".to_owned());
    }
    let travel = v3(definition.get("travel")).ok_or("its direction is malformed")?;
    let length = dot(travel, travel).sqrt();
    let along = unit(travel)
        .filter(|_| length > SAME)
        .ok_or("its direction is malformed")?;
    let (sketch, profiles) =
        super::profile::profile(definition.get("profile").map(super::profile::planar), ctx)?;
    let sketch = ctx
        .sketches
        .get(&sketch)
        .ok_or("its sketch is not an earlier mapped sketch")?;
    let (profile, start) = (sketch.feature, sketch.origin);
    // Any plane that holds the line will do.
    let away = if along.first().is_some_and(|x| x.abs() < 0.9) {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let side = unit(cross(along, away)).ok_or("its direction is malformed")?;
    let label = name(feature).unwrap_or("Pad").to_owned();
    let operation = match operation(definition.get("op"))? {
        "join" if !ctx.builds => "new_body",
        operation => operation,
    };
    let id = ctx.id();
    let line = json!({"id": "path", "geometry": {"kind": "line",
        "start": point([0.0, 0.0]), "end": point([length, 0.0])}});
    let (path, mapped) = synthesized(
        id,
        &format!("{label} direction"),
        (start, along, side),
        &[line],
    )?;
    let curves = mapped
        .curve("path")
        .map(|curve| curve.ids())
        .ok_or("its direction is malformed")?;
    ctx.extra.push(path);
    ctx.profile_unverified = true;
    Ok(solid_feature(
        feature,
        ctx,
        operation,
        &label,
        json!({"type": "sweep", "sketch": profile, "profiles": profiles,
            "path_sketch": id, "path": curves}),
    ))
}

/// Maps a ruled cut through more than two sketch sections, one ruled loft between each pair of
/// neighbors: SolidCraft rules a loft only between two.
pub(super) fn ruled_cut(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    preceding: &mut Vec<Value>,
) -> Result<Value, String> {
    let sections = definition
        .get("sections")
        .and_then(Value::as_array)
        .ok_or("its sections are malformed")?;
    let sketched = sections.iter().all(|section| {
        section
            .get("value")
            .map(super::profile::planar)
            .and_then(|section| section.get("kind"))
            .and_then(Value::as_str)
            .is_some_and(|kind| kind.starts_with("sketch"))
    });
    if !sketched {
        return Err(
            "ruled lofts through more than two sections that are not all sketches are not mapped yet"
                .to_owned(),
        );
    }
    let label = name(feature).unwrap_or("Loft").to_owned();
    let mut last = None;
    for (index, pair) in sections.windows(2).enumerate() {
        let mut part = definition.clone();
        if let Some(fields) = part.as_object_mut() {
            fields.insert("sections".to_owned(), json!(pair));
        }
        let mut span = super::loft::map(feature, &part, ctx, preceding)?;
        if index + 2 < sections.len() {
            if let Some(fields) = span.as_object_mut() {
                fields.insert(
                    "name".to_owned(),
                    json!(format!("{label} (span {})", index + 1)),
                );
            }
            ctx.extra.push(span);
        } else {
            last = Some(span);
        }
    }
    last.ok_or_else(|| "its sections are malformed".to_owned())
}

/// The feature that carries the source step, on the sketches already put before it.
fn solid_feature(
    feature: &Value,
    ctx: &mut Context,
    operation: &'static str,
    label: &str,
    fields: Value,
) -> Value {
    let names = body_names(feature, ctx, operation);
    let id = ctx.id();
    ctx.builds = true;
    let mut out = json!({"id": id, "name": label, "suppressed": false, "operation": operation});
    if let (Some(out), Value::Object(fields)) = (out.as_object_mut(), fields) {
        out.extend(fields);
        if let Some(names) = names {
            out.insert("body_names".to_owned(), json!(names));
        }
    }
    out
}

/// A circle or an ellipse with its axes along the sketch's, by the angle from the u axis.
struct Round {
    center: P2,
    /// Radius along u.
    along: f64,
    /// Radius along v.
    across: f64,
}

impl Round {
    fn circle(center: P2, radius: f64) -> Self {
        Self {
            center,
            along: radius,
            across: radius,
        }
    }

    fn at(&self, angle: f64) -> P2 {
        let [u, v] = self.center;
        [u + self.along * angle.cos(), v + self.across * angle.sin()]
    }

    /// The outline of the arc from `start` to `end`, closed through `corners`. Corners that
    /// fall on the arc's ends or on each other are left out.
    fn closed(&self, start: f64, end: f64, corners: &[P2]) -> Vec<Value> {
        let center = point(self.center);
        let arc = if (self.along - self.across).abs() <= SAME {
            json!({"kind": "arc", "center": center, "radius": self.along,
                "start_angle": start, "end_angle": end})
        } else if self.along > self.across {
            json!({"kind": "ellipse", "center": center, "major_angle": 0.0,
                "major_radius": self.along, "minor_radius": self.across, "bounds": [start, end]})
        } else {
            // The major axis is v, a quarter turn on.
            json!({"kind": "ellipse", "center": center, "major_angle": FRAC_PI_2,
                "major_radius": self.across, "minor_radius": self.along,
                "bounds": [start - FRAC_PI_2, end - FRAC_PI_2]})
        };
        let mut points = vec![self.at(end)];
        for corner in corners.iter().copied().chain([self.at(start)]) {
            if points.last().is_none_or(|last| apart(*last, corner)) {
                points.push(corner);
            }
        }
        let mut entities = vec![json!({"id": "arc", "geometry": arc})];
        entities.extend(
            points
                .windows(2)
                .enumerate()
                .filter_map(|(index, ends)| match ends {
                    [a, b] => Some(line(index, *a, *b)),
                    _ => None,
                }),
        );
        entities
    }
}

fn apart(a: P2, b: P2) -> bool {
    let ([au, av], [bu, bv]) = (a, b);
    (au - bu).hypot(av - bv) > SAME
}

/// The closed outline through `corners`, leaving out a corner that repeats the one before it.
fn outline(corners: &[P2]) -> Vec<Value> {
    let next = corners.iter().cycle().skip(1);
    corners
        .iter()
        .zip(next)
        .filter(|(a, b)| apart(**a, **b))
        .enumerate()
        .map(|(index, (a, b))| line(index, *a, *b))
        .collect()
}

fn line(index: usize, a: P2, b: P2) -> Value {
    json!({"id": format!("line{index}"),
        "geometry": {"kind": "line", "start": point(a), "end": point(b)}})
}

fn point([u, v]: P2) -> Value {
    json!({"u": u, "v": v})
}

/// The origin and unit axes of the primitive's placement.
fn frame(definition: &Value) -> Result<(V3, V3, V3, V3), String> {
    const BAD: &str = "its placement is malformed";
    let rows = definition
        .get("placement")
        .and_then(Value::as_array)
        .ok_or(BAD)?;
    let [a, b, c] = rows.as_slice() else {
        return Err(BAD.to_owned());
    };
    let (a, b, c): ([f64; 4], [f64; 4], [f64; 4]) =
        (numbers(Some(a))?, numbers(Some(b))?, numbers(Some(c))?);
    let ([ax, ay, az, ao], [bx, by, bz, bo], [cx, cy, cz, co]) = (a, b, c);
    let axis = |v: V3| {
        unit(v)
            .filter(|_| (dot(v, v) - 1.0).abs() <= 1e-6)
            .ok_or(BAD)
    };
    let (x, y, z) = (
        axis([ax, bx, cx])?,
        axis([ay, by, cy])?,
        axis([az, bz, cz])?,
    );
    // A mirrored or skewed frame would turn or extrude the other way.
    if dot(cross(x, y), z) < 1.0 - 1e-6 {
        return Err("a primitive in a mirrored or skewed frame is not supported yet".to_owned());
    }
    Ok(([ao, bo, co], x, y, z))
}

fn numbers<const N: usize>(value: Option<&Value>) -> Result<[f64; N], String> {
    let bad = || "its dimensions are not resolved".to_owned();
    let mut out = [0.0; N];
    let values = value
        .and_then(Value::as_array)
        .filter(|values| values.len() == N)
        .ok_or_else(bad)?;
    for (cell, value) in out.iter_mut().zip(values) {
        *cell = number(Some(value))
            .filter(|value| value.is_finite())
            .ok_or_else(bad)?;
    }
    Ok(out)
}

fn lengths<const N: usize>(value: Option<&Value>) -> Result<[f64; N], String> {
    let out = numbers::<N>(value)?;
    if out.iter().any(|length| *length <= SAME) {
        return Err("a primitive with a zero or negative size is not supported yet".to_owned());
    }
    Ok(out)
}

fn length(value: Option<&Value>) -> Result<f64, String> {
    number(value)
        .filter(|length| length.is_finite() && *length > SAME)
        .ok_or_else(|| "a primitive with a zero or negative size is not supported yet".to_owned())
}

/// An angle of more than zero, up to one turn.
fn turn(value: Option<&Value>) -> Result<f64, String> {
    number(value)
        .filter(|angle| *angle > SAME && *angle <= TAU + SAME)
        .map(|angle| angle.min(TAU))
        .ok_or_else(|| "its angle is not more than zero and at most one turn".to_owned())
}

fn mm(length: f64) -> String {
    format!("{} mm", super::helpers::clean(length))
}

#[cfg(test)]
mod tests;
