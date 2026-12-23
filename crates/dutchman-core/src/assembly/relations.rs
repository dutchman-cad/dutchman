//! Joints that hold their parts where the file places them: the relations a joint can hold
//! beside a hinge or a rail, and couplings between the motion of two parts.
//!
//! FreeCAD states a joint by the connectors on its two parts and what it holds between them,
//! and stores the solved position of every part. Its joints are written at those positions, so
//! they never move a part; one whose parts are elsewhere is left out with the reason.
use serde_json::Value;

use super::{facing, Motion};
use crate::placement::{column, compose, inverse, Placement3x4, IDENTITY};

/// How far, in millimeters, connectors may be from where their joint holds them.
const APART: f64 = 1e-3;
/// How far, in radians, their axes may be from it.
const ASTRAY: f64 = 1e-6;

const NOT_HELD: &str = "its parts are not where it holds them in the file, so it is left out; \
     solve the assembly in FreeCAD, save it, and convert it again";

/// What a joint holds between its two frames, for the joints with more than one free direction.
/// Every free direction is at zero where the parts are now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Relation {
    /// The origins together.
    Ball,
    /// The second origin on the first frame's xy plane, and the z axes parallel.
    Planar,
    /// The z axes parallel.
    Parallel,
    /// The z axes at a right angle.
    Perpendicular,
    /// The z axes this far apart, in radians.
    Angle(f64),
    /// The second origin on the first frame's xy plane.
    PointOnPlane,
    /// The second origin on the first frame's z axis.
    PointOnLine,
    /// The second frame's z axis on the first frame's xy plane.
    LineOnPlane,
}

impl Relation {
    /// The placement of the second frame in the first with every free direction at zero.
    pub(super) fn transform(self) -> Placement3x4 {
        let about_x = |angle: f64| {
            let (s, c) = angle.sin_cos();
            [[1.0, 0.0, 0.0, 0.0], [0.0, c, -s, 0.0], [0.0, s, c, 0.0]]
        };
        match self {
            Relation::Perpendicular => [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
            ],
            Relation::Angle(angle) => about_x(angle),
            Relation::LineOnPlane => [
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [-1.0, 0.0, 0.0, 0.0],
            ],
            Relation::Ball
            | Relation::Planar
            | Relation::Parallel
            | Relation::PointOnPlane
            | Relation::PointOnLine => IDENTITY,
        }
    }
}

/// A joint that holds no part: it ties the motion two parts have in other joints together, about
/// or along the z axes of its frames.
#[derive(Clone, Debug, PartialEq)]
pub struct Coupled {
    /// The name the source gives it.
    pub name: Option<String>,
    pub coupling: Coupling,
}

/// How a [`Coupled`] joint ties two motions together. Lengths are in millimeters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Coupling {
    /// The parts turn opposite ways, each by the other's radius.
    Gears { radii: [f64; 2] },
    /// The parts turn the same way, each by the other's radius.
    Belt { radii: [f64; 2] },
    /// One part slides by this radius for each radian the other turns.
    Rack { radius: f64 },
    /// One part slides back by this pitch for each turn of the other.
    Screw { pitch: f64 },
}

/// A joint written where its parts are.
pub(super) struct Placed {
    pub(super) motion: Motion,
    pub(super) flip: bool,
    /// Its frames, each in its own part.
    pub(super) frame_a: Placement3x4,
    pub(super) frame_b: Placement3x4,
    pub(super) note: Option<String>,
}

/// Whether a joint row is one to write where its parts are.
pub(super) fn is_as_placed(row: &Value) -> bool {
    row.get("as_placed").and_then(Value::as_bool) == Some(true)
}

/// The part one side of an as-placed joint moves: the outermost its connector names. FreeCAD
/// moves a part, or a sub-assembly, with everything in it.
pub(super) fn moved_part(row: &Value, side: usize) -> Option<&str> {
    row.pointer(&format!(
        "/operands/value/connectors/{side}/operand/container/occurrence"
    ))
    .and_then(Value::as_str)
}

/// The joint an as-placed row states, from its parts (`a`, `b`) and its connectors (`wa`, `wb`),
/// all in the world.
pub(super) fn place(
    row: &Value,
    [a, b]: [&Placement3x4; 2],
    [wa, wb]: [&Placement3x4; 2],
) -> Result<Placed, String> {
    let kind = row.pointer("/operands/value/kind").unwrap_or(&Value::Null);
    let suppressed = row.get("suppressed").and_then(Value::as_bool) == Some(true);
    let number = |key: &str| {
        kind.get(key)
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite())
    };
    let stated = |key: &str| number(key).ok_or("its size is not stated");
    let (za, zb) = (column(wa, 2), column(wb, 2));
    let same_way = dot(za, zb) >= 0.0;
    let mut notes = Vec::new();
    let mut limits = |key: &str, of: &str| {
        let range = kind.get(key)?;
        let bound = |name: &str| range.get(name).and_then(Value::as_f64);
        match (bound("minimum"), bound("maximum")) {
            (Some(min), Some(max)) if min <= max => Some((min, max)),
            (None, None) => None,
            (Some(_), Some(_)) => {
                notes.push(format!(
                    "its {of} limits are left out: the smallest is over the largest"
                ));
                None
            }
            _ => {
                notes.push(format!(
                    "its {of} limit on one side only is left out, so it can move further than in the original"
                ));
                None
            }
        }
    };
    let family = kind.get("kind").and_then(Value::as_str).unwrap_or("");
    let (motion, flip) = match family {
        "fixed" => (Motion::Rigid, same_way),
        "revolute" => (
            Motion::Revolute {
                angle: 0.0,
                limits: limits("angular_limits", "angle"),
            },
            same_way,
        ),
        "slider" => (
            Motion::Slider {
                distance: 0.0,
                limits: limits("linear_limits", "travel"),
            },
            same_way,
        ),
        "cylindrical" => (
            Motion::Cylindrical {
                angle: 0.0,
                distance: 0.0,
                angle_limits: limits("angular_limits", "angle"),
                distance_limits: limits("linear_limits", "travel"),
            },
            same_way,
        ),
        "axis_coincidence" => (
            Motion::Cylindrical {
                angle: 0.0,
                distance: 0.0,
                angle_limits: None,
                distance_limits: None,
            },
            true,
        ),
        "gears" | "belt" | "rack_pinion" | "screw" => (
            Motion::Coupled(Coupled {
                name: row.get("name").and_then(Value::as_str).map(str::to_owned),
                coupling: coupling(family, kind)?,
            }),
            true,
        ),
        "ball" => (Motion::Relation(Relation::Ball), true),
        "planar" => (Motion::Relation(Relation::Planar), true),
        "parallel" => (Motion::Relation(Relation::Parallel), true),
        "perpendicular" => (Motion::Relation(Relation::Perpendicular), true),
        "angle" => (Motion::Relation(Relation::Angle(stated("angle")?)), true),
        "point_on_plane" => (Motion::Relation(Relation::PointOnPlane), true),
        "point_on_axis" => (Motion::Relation(Relation::PointOnLine), true),
        "line_on_plane" => (Motion::Relation(Relation::LineOnPlane), true),
        _ => return Err("this kind of joint is not supported yet".to_owned()),
    };
    // Where the connectors are when the joint holds them, now. A switched-off joint holds
    // nothing: where its parts are elsewhere, it keeps the frames the file states.
    let raised = compose(wa, &along_z(number("distance").unwrap_or(0.0)));
    let met = match &motion {
        // What a fixed joint holds is its parts, where they are.
        Motion::Rigid if !suppressed => Some((*wa, compose(wa, &facing(flip)))),
        Motion::Relation(relation) => meet(*relation, &raised, wb),
        Motion::Cylindrical { .. } if family == "axis_coincidence" => {
            meet_on_axis(wa, wb).map(|frame| (frame, frame))
        }
        _ => Some((*wa, *wb)),
    };
    let (wa, wb) = match met {
        Some(met) => met,
        None if suppressed => (raised, *wb),
        None => return Err(NOT_HELD.to_owned()),
    };
    Ok(Placed {
        motion,
        flip,
        frame_a: compose(&inverse(a), &wa),
        frame_b: compose(&inverse(b), &wb),
        note: (!notes.is_empty()).then(|| notes.join("; ")),
    })
}

fn coupling(family: &str, kind: &Value) -> Result<Coupling, String> {
    let size = |value: Option<&Value>| {
        value
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite() && value.abs() > 1e-9)
            .ok_or_else(|| "its radius or pitch is zero or not stated".to_owned())
    };
    let radii = || -> Result<[f64; 2], String> {
        Ok([
            size(kind.pointer("/radii/0"))?,
            size(kind.pointer("/radii/1"))?,
        ])
    };
    Ok(match family {
        "gears" => Coupling::Gears { radii: radii()? },
        "belt" => Coupling::Belt { radii: radii()? },
        "rack_pinion" => Coupling::Rack {
            radius: size(kind.get("pitch_radius"))?,
        },
        _ => Coupling::Screw {
            pitch: size(kind.get("pitch"))?,
        },
    })
}

/// The two frames of a relation, in the world, where both connectors are now, with every free
/// direction at zero; `None` where the relation does not hold there. A connector's frame can
/// turn or slide in the directions the relation leaves free without changing what it holds.
fn meet(
    relation: Relation,
    a: &Placement3x4,
    b: &Placement3x4,
) -> Option<(Placement3x4, Placement3x4)> {
    let (za, zb) = (column(a, 2), column(b, 2));
    let (from, to) = (column(a, 3), column(b, 3));
    let gap = minus(to, from);
    let parallel = length(cross(za, zb)) <= ASTRAY;
    let on_plane = dot(za, gap).abs() <= APART;
    let turned = |x: [f64; 3], origin: [f64; 3]| frame(origin, za, x);
    let first = match relation {
        Relation::Ball if length(gap) <= APART => at(a, to),
        Relation::Planar if parallel && on_plane => at(a, to),
        Relation::Parallel if parallel => *a,
        Relation::Perpendicular if dot(za, zb).abs() <= ASTRAY => turned(cross(za, zb), from)?,
        Relation::Angle(angle) => {
            let across = cross(za, zb);
            let between = length(across).atan2(dot(za, zb));
            if (between - angle).abs() > ASTRAY {
                return None;
            }
            // Opposed axes meet in every plane.
            if length(across) <= ASTRAY {
                *a
            } else {
                turned(across, from)?
            }
        }
        Relation::PointOnPlane if on_plane => at(a, to),
        Relation::PointOnLine if length(cross(za, gap)) <= APART => at(a, to),
        Relation::LineOnPlane if on_plane && dot(za, zb).abs() <= ASTRAY => turned(zb, to)?,
        _ => return None,
    };
    Some((first, compose(&first, &relation.transform())))
}

/// A frame on the axis both connectors share; `None` where their axes are apart.
fn meet_on_axis(a: &Placement3x4, b: &Placement3x4) -> Option<Placement3x4> {
    let (za, zb) = (column(a, 2), column(b, 2));
    let gap = minus(column(b, 3), column(a, 3));
    on_one_axis(za, zb, gap).then_some(*a)
}

/// Whether two axes, their origins `gap` apart, are the same line.
pub(super) fn on_one_axis(za: [f64; 3], zb: [f64; 3], gap: [f64; 3]) -> bool {
    length(cross(za, zb)) <= ASTRAY && length(cross(za, gap)) <= APART
}

/// How notes name each joint row: an as-placed one by the name its source gives it, with its
/// number where another has the same name, and the others by number.
pub(super) fn labels(rows: &[&Value]) -> Vec<String> {
    let name = |row: &Value| -> Option<String> {
        if !is_as_placed(row) {
            return None;
        }
        let name = row.get("name")?.as_str()?.trim();
        let mut shown: String = name
            .chars()
            .take(120)
            .map(|c| match c {
                '"' => '\'',
                c if c.is_control() => ' ',
                c => c,
            })
            .collect();
        if name.chars().nth(120).is_some() {
            shown.push('…');
        }
        (!shown.trim().is_empty()).then_some(shown)
    };
    let names: Vec<Option<String>> = rows.iter().map(|row| name(row)).collect();
    let mut uses: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for name in names.iter().flatten() {
        *uses.entry(name).or_default() += 1;
    }
    (1usize..)
        .zip(&names)
        .map(|(number, name)| match name {
            Some(name) if uses.get(name.as_str()) == Some(&1) => format!("joint \"{name}\""),
            Some(name) => format!("joint \"{name}\" (number {number})"),
            None => format!("joint {number}"),
        })
        .collect()
}

fn along_z(distance: f64) -> Placement3x4 {
    let [x, y, [zx, zy, zz, _]] = IDENTITY;
    [x, y, [zx, zy, zz, distance]]
}

/// `frame` with its origin at `origin`.
fn at(frame: &Placement3x4, origin: [f64; 3]) -> Placement3x4 {
    let [[a, b, c, _], [d, e, f, _], [g, h, i, _]] = *frame;
    let [x, y, z] = origin;
    [[a, b, c, x], [d, e, f, y], [g, h, i, z]]
}

/// The frame at `origin` with this z axis, and the x axis nearest to `x` at a right angle to it.
fn frame(origin: [f64; 3], z: [f64; 3], x: [f64; 3]) -> Option<Placement3x4> {
    let z = unit(z)?;
    let along = dot(x, z);
    let [x0, x1, x2] = x;
    let [z0, z1, z2] = z;
    let x = unit([x0 - along * z0, x1 - along * z1, x2 - along * z2])?;
    let y = cross(z, x);
    let ([x0, x1, x2], [y0, y1, y2], [o0, o1, o2]) = (x, y, origin);
    Some([[x0, y0, z0, o0], [x1, y1, z1, o1], [x2, y2, z2, o2]])
}

fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let size = length(v);
    (size.is_finite() && size > 1e-9).then(|| v.map(|c| c / size))
}

pub(super) fn dot([a, b, c]: [f64; 3], [x, y, z]: [f64; 3]) -> f64 {
    a * x + b * y + c * z
}

fn cross([a, b, c]: [f64; 3], [x, y, z]: [f64; 3]) -> [f64; 3] {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}

pub(super) fn minus([a, b, c]: [f64; 3], [x, y, z]: [f64; 3]) -> [f64; 3] {
    [a - x, b - y, c - z]
}

fn length(v: [f64; 3]) -> f64 {
    dot(v, v).sqrt()
}

#[cfg(test)]
mod tests;
