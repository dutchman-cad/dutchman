//! Where the sketch of an extrude or revolve lies in the coordinates of the body the step changed.
//!
//! A timeline can hold such a step without saying which component owns it, and the component its
//! body ended in can have moved since. The stored state after the step holds the body in its own
//! coordinates, with faces on the sketch's plane, or about the axis, and along the curves the
//! step took. A placement
//! of the sketch that puts it on those faces is the one the step was made at. Nothing else about
//! the step is taken as evidence.
//!
//! A hole drilled at points of a sketch shows their place by the walls it made.

use std::collections::BTreeSet;

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::sketch::{Planar, Sketch, SketchEntity};
use cadmpeg_ir::document::{Design, Topology};
use serde_json::Value;

use super::primitive_frame::{
    cross, dot, field, length, minus, parallel, surfaces, surfaces_of, unit, vector, Vector, NEAR,
};
use crate::placement::Placement3x4;

/// The most faces a body can have for its step to be placed by them.
const MAX_FACES: usize = 20_000;

/// The most curves a profile can have for its step to be placed by them.
const MAX_CURVES: usize = 2_000;

/// A face of the body that can lie along an extruded curve or on a sketch's plane.
#[derive(Clone, Copy)]
pub(super) enum Face {
    Plane {
        origin: Vector,
        normal: Vector,
    },
    Cylinder {
        origin: Vector,
        axis: Vector,
        radius: f64,
    },
}

/// Where a symmetric extrude ends, and to which side its two end faces look.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ends {
    /// How far it goes to each side of its sketch.
    half: f64,
    /// Whether it cut, so that its end faces look back at the sketch.
    cut: bool,
}

/// A curve the extrude took, in the coordinates its sketch states.
enum Curve {
    Line(Vector, Vector),
    Round(Vector, f64),
}

/// The sketch one step took its profile from, and the faces its body had right after it.
pub(super) struct Evidence {
    /// The sketch every pick of the profile names.
    pub sketch: String,
    origin: Vector,
    normal: Vector,
    /// The origin and direction of the axis a revolve turns about.
    axis: Option<(Vector, Vector)>,
    /// Whether a revolve goes all the way round, so that it starts at no plane of its own.
    full_turn: bool,
    /// Whether the step states points or directions besides its sketch. They stay as they are
    /// when the sketch is moved, so such a step has to be drawn where the body is.
    fixed: bool,
    /// The ends of a symmetric extrude.
    ends: Option<Ends>,
    /// Whether the step is a hole: `curves` are then its bores, about the points it is drilled at,
    /// and `faces` only those it made.
    drilled: bool,
    curves: Vec<Curve>,
    faces: Vec<Face>,
}

impl Evidence {
    /// A symmetric extrude that added the outline `corners`, drawn square to `normal`.
    #[cfg(test)]
    pub fn symmetric(normal: Vector, corners: &[Vector], half: f64, faces: Vec<Face>) -> Self {
        let next = corners.iter().cycle().skip(1);
        Self {
            sketch: "sketch".to_owned(),
            origin: corners.first().copied().unwrap_or_default(),
            normal,
            axis: None,
            full_turn: false,
            fixed: false,
            ends: Some(Ends { half, cut: false }),
            drilled: false,
            curves: corners
                .iter()
                .zip(next)
                .map(|(start, end)| Curve::Line(*start, *end))
                .collect(),
            faces,
        }
    }

    /// What `feature`, an extrude or a revolve, and `body`, as `records` hold it right after the step, say of
    /// where the sketch lies. `None` for another step, or a profile that names no curve.
    pub fn of(feature: &Feature, design: &Design, body: &str, records: &Topology) -> Option<Self> {
        let definition = serde_json::to_value(&feature.definition).ok()?;
        let row = definition.get("operation")?;
        let operation = row.get("value")?;
        let axis = match row.get("kind")?.as_str()? {
            "extrude" => None,
            "revolve" => {
                let axis = operation.pointer("/axis/resolved")?;
                Some((field(axis, "origin")?, unit(field(axis, "direction")?)?))
            }
            _ => return None,
        };
        let picks = operation.pointer("/profile/picks/value")?.as_array()?;
        let mut sketches = BTreeSet::new();
        let mut entities = BTreeSet::new();
        for pick in picks {
            let target = pick.get("target")?;
            let value = target.get("value")?;
            match target.get("kind")?.as_str()? {
                "sketch_region" => {
                    sketches.insert(value.get("sketch")?.as_str()?);
                    named(value.get("region")?, &mut entities);
                }
                "sketch" => {
                    let sketch = value.as_str()?;
                    sketches.insert(sketch);
                    entities.extend(
                        design
                            .sketch_entities
                            .iter()
                            .filter(|row| row.sketch.as_str() == sketch)
                            .map(|row| row.id.as_str().to_owned()),
                    );
                }
                _ => return None,
            }
        }
        if sketches.len() != 1 || entities.is_empty() || entities.len() > MAX_CURVES {
            return None;
        }
        let sketch = design
            .sketches
            .iter()
            .find(|row| sketches.contains(row.id.as_str()))?;
        let (origin, x, y) = drawn_frame(sketch)?;
        let curves = design
            .sketch_entities
            .iter()
            .filter(|row| entities.contains(row.id.as_str()))
            .filter_map(|row| curve(&serde_json::to_value(&row.definition).ok()?, origin, x, y))
            .collect();
        Some(Self {
            sketch: sketch.id.as_str().to_owned(),
            origin,
            normal: unit(cross(x, y))?,
            axis,
            full_turn: turns_fully(operation, design),
            fixed: states_a_vector(operation),
            ends: symmetric_ends(operation, design),
            drilled: false,
            curves,
            faces: faces(body, records)?,
        })
    }

    /// What `feature`, a hole at the points `at` of one sketch, and the faces of `body` that are not
    /// in `before`, those it had right before the step, say of where the sketch lies. `records` hold
    /// the body right after the step. `None` where a point or the size of the bore isn't known.
    pub fn of_hole(
        feature: &Feature,
        design: &Design,
        at: &[&SketchEntity<Planar>],
        body: &str,
        records: &Topology,
        before: &BTreeSet<String>,
    ) -> Option<Self> {
        let FeatureOperation::Hole(hole) = &feature.definition.operation else {
            return None;
        };
        let id = at.first()?.sketch.as_str();
        if at.len() > MAX_CURVES || at.iter().any(|entity| entity.sketch.as_str() != id) {
            return None;
        }
        let sketch = design.sketches.iter().find(|row| row.id.as_str() == id)?;
        let (origin, x, y) = drawn_frame(sketch)?;
        let hole = serde_json::to_value(hole).ok()?;
        let radius = amount(hole.pointer("/shape/diameter")?, design)? / 2.0;
        if !radius.is_finite() || radius <= NEAR {
            return None;
        }
        let bores = at
            .iter()
            .map(|entity| {
                let definition = serde_json::to_value(&entity.definition).ok()?;
                Some(Curve::Round(center(&definition, origin, x, y)?, radius))
            })
            .collect::<Option<Vec<_>>>()?;
        let made = surfaces_of(body, records, MAX_FACES, &|face| !before.contains(face))?;
        Some(Self {
            sketch: id.to_owned(),
            origin,
            normal: unit(cross(x, y))?,
            axis: None,
            full_turn: false,
            fixed: false,
            ends: None,
            drilled: true,
            curves: bores,
            faces: flat_and_round(&made),
        })
    }

    /// Whether the step shows the sketch where `by` puts it: it fits there, and a hole not also at
    /// `other`. A hole says nothing of how far along its axis the sketch lies.
    pub fn shows(&self, by: &Placement3x4, other: &Placement3x4) -> bool {
        self.fits(by) && !(self.drilled && !super::poses::close(by, other) && self.fits(other))
    }

    /// Whether a wall the hole made stands about each of its points, moved by `by`.
    fn bored(&self, by: &Placement3x4) -> bool {
        self.curves.iter().all(|curve| {
            matches!(curve, Curve::Round(center, size) if self.faces.iter().any(|face| {
                matches!(face, Face::Cylinder { origin, axis, radius }
                    if (radius - size).abs() <= NEAR
                        && length(cross(minus(moved(*center, by), *origin), *axis)) <= NEAR)
            }))
        })
    }

    /// Whether the sketch, moved by `by`, lies on the body: a face on its plane, or the two end
    /// faces of a symmetric extrude as far from it as the extrude goes, and faces square to it along
    /// two of the lines it took that aren't parallel, or, where it took no two such lines, along
    /// every circle and arc and every line. A revolve needs a cylinder and a flat face about its axis
    /// where its lines are. A hole needs a wall it made about each of its points.
    pub fn fits(&self, by: &Placement3x4) -> bool {
        if self.drilled {
            return self.bored(by);
        }
        if self.fixed && !super::poses::close(by, &crate::placement::IDENTITY) {
            return false;
        }
        if let Some((origin, direction)) = self.axis {
            return self.turned_about(origin, direction);
        }
        let origin = moved(self.origin, by);
        let Some(normal) = unit(turned(self.normal, by)) else {
            return false;
        };
        // Which way the faces at `height` above the sketch look: along its normal, against it.
        let looks = |height: f64| {
            let (mut along, mut against) = (false, false);
            for face in &self.faces {
                let Face::Plane {
                    origin: at,
                    normal: up,
                } = face
                else {
                    continue;
                };
                if parallel(*up, normal) && (dot(minus(*at, origin), normal) - height).abs() <= NEAR
                {
                    let same = dot(*up, normal) > 0.0;
                    along |= same;
                    against |= !same;
                }
            }
            (along, against)
        };
        // A symmetric extrude ends on both sides of its sketch and leaves no face on its plane.
        // Its ends look away from the sketch, or towards it where it cut. Two faces of two bosses
        // with a gap between them look the other way.
        let ended = |ends: Ends| {
            let (above, below) = (looks(ends.half), looks(-ends.half));
            if ends.cut {
                above.1 && below.0
            } else {
                above.0 && below.1
            }
        };
        if looks(0.0) == (false, false) && !self.ends.is_some_and(ended) {
            return false;
        }
        let mut directions: Vec<Vector> = Vec::new();
        let mut ways: Vec<Vector> = Vec::new();
        let (mut lines, mut rounds, mut round_sides) = (0_usize, 0_usize, 0_usize);
        for curve in &self.curves {
            match curve {
                Curve::Line(start, end) => {
                    lines += 1;
                    let (start, end) = (moved(*start, by), moved(*end, by));
                    let along = unit(minus(end, start));
                    ways.extend(along);
                    if let Some(along) = along.filter(|_| self.beside(start, end, normal)) {
                        directions.push(along);
                    }
                }
                Curve::Round(center, radius) => {
                    rounds += 1;
                    round_sides += usize::from(self.around(moved(*center, by), *radius, normal));
                }
            }
        }
        // A slot has lines of one direction only, and its round ends say where it is along them.
        if ways
            .iter()
            .all(|way| ways.first().is_none_or(|first| parallel(*way, *first)))
        {
            return rounds > 0 && round_sides == rounds && directions.len() == lines;
        }
        directions
            .iter()
            .any(|a| directions.iter().any(|b| !parallel(*a, *b)))
    }

    /// The faces the step swept or ended at, as far as the body in `held` still has them, with the
    /// sketch moved by `by`.
    pub fn made<'a>(&self, by: &Placement3x4, held: &'a [Face]) -> Vec<&'a Face> {
        let origin = moved(self.origin, by);
        let Some(normal) = unit(turned(self.normal, by)) else {
            return Vec::new();
        };
        let ends: Vec<f64> = match self.ends {
            Some(ends) => vec![ends.half, -ends.half],
            None => vec![0.0],
        };
        let swept = |face: &&Face| match **face {
            Face::Plane {
                origin: at,
                normal: up,
            } => {
                let height = dot(minus(at, origin), normal);
                (parallel(up, normal) && ends.iter().any(|end| (height - end).abs() <= NEAR))
                    || self.curves.iter().any(|curve| {
                        matches!(curve, Curve::Line(start, end)
                        if square(normal, up)
                            && [start, end].iter().all(|point| {
                                dot(minus(moved(**point, by), at), up).abs() <= NEAR
                            }))
                    })
            }
            Face::Cylinder {
                origin: at,
                axis,
                radius,
            } => self.curves.iter().any(|curve| {
                matches!(curve, Curve::Round(center, size)
                    if parallel(axis, normal)
                        && (radius - size).abs() <= NEAR
                        && length(cross(minus(moved(*center, by), at), axis)) <= NEAR)
            }),
        };
        held.iter().filter(swept).collect()
    }

    /// Whether the faces of the body lie about the axis as the lines of the profile do.
    fn turned_about(&self, origin: Vector, axis: Vector) -> bool {
        let distance = |point: Vector| length(cross(minus(point, origin), axis));
        let (mut round, mut flat) = (false, false);
        for curve in &self.curves {
            let Curve::Line(start, end) = curve else {
                continue;
            };
            let Some(along) = unit(minus(*end, *start)) else {
                continue;
            };
            round |= parallel(along, axis)
                && distance(*start) > NEAR
                && self.around(origin, distance(*start), axis);
            flat |= square(along, axis)
                && self.faces.iter().any(|face| {
                    matches!(face, Face::Plane { origin: at, normal }
                        if parallel(*normal, axis) && dot(minus(*start, *at), axis).abs() <= NEAR)
                });
        }
        // A part turn starts at a flat face on the sketch's plane.
        let started = self.faces.iter().any(|face| {
            matches!(face, Face::Plane { origin: at, normal }
                if parallel(*normal, self.normal)
                    && dot(minus(origin, *at), *normal).abs() <= NEAR)
        });
        round
            && flat
            && square(axis, self.normal)
            && dot(minus(origin, self.origin), self.normal).abs() <= NEAR
            && (self.full_turn || started)
    }

    /// Whether a plane face square to the sketch holds the line from `start` to `end`.
    fn beside(&self, start: Vector, end: Vector, sketch: Vector) -> bool {
        self.faces.iter().any(|face| {
            matches!(face, Face::Plane { origin, normal }
                if square(sketch, *normal)
                    && dot(minus(start, *origin), *normal).abs() <= NEAR
                    && dot(minus(end, *origin), *normal).abs() <= NEAR)
        })
    }

    /// Whether a cylinder square to the sketch stands about `center`.
    fn around(&self, center: Vector, size: f64, sketch: Vector) -> bool {
        self.faces.iter().any(|face| {
            matches!(face, Face::Cylinder { origin, axis, radius }
                if parallel(*axis, sketch)
                    && (radius - size).abs() <= NEAR
                    && length(cross(minus(center, *origin), *axis)) <= NEAR)
        })
    }
}

/// The sketch entities the hole `feature` is drilled at, by their ids. `None` for another step, and
/// where a position is anything else than one of a sketch.
pub(super) fn drilled_at(feature: &Feature) -> Option<Vec<String>> {
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        return None;
    };
    let positions = serde_json::to_value(&hole.positions).ok()?;
    if positions.get("kind")?.as_str()? != "points" {
        return None;
    }
    positions
        .pointer("/value/points/picks/value")?
        .as_array()?
        .iter()
        .map(|pick| {
            let target = pick.get("target")?;
            let named = target.get("kind")?.as_str()? == "sketch_entity";
            named.then(|| Some(target.get("value")?.as_str()?.to_owned()))?
        })
        .collect()
}

/// Whether two unit vectors are square to each other.
fn square(a: Vector, b: Vector) -> bool {
    dot(a, b).abs() <= super::primitive_frame::PARALLEL
}

/// Where a symmetric extrude ends. `None` for another extrude, and where the design doesn't state
/// that it starts on the plane of its sketch, the length, how it is measured, or whether the extrude
/// adds or cuts.
fn symmetric_ends(operation: &Value, design: &Design) -> Option<Ends> {
    // From an offset or a face the ends lie about that start, not about the sketch.
    if operation.pointer("/origin/kind").and_then(Value::as_str) != Some("profile_plane") {
        return None;
    }
    let span = operation.get("span")?;
    let text = |key: &str| span.get(key).and_then(Value::as_str);
    if text("kind") != Some("symmetric") || span.get("limit").is_some_and(|limit| !limit.is_null())
    {
        return None;
    }
    let amount = span.get("amount")?;
    let length = self::amount(amount, design)?.abs();
    let half = match text("measure")? {
        "total" => length / 2.0,
        "per_side" => length,
        _ => return None,
    };
    let boolean = operation.pointer("/output/boolean")?;
    let cut = match boolean.get("kind")?.as_str()? {
        "new_body" => false,
        "apply" => match boolean.pointer("/op/kind")?.as_str()? {
            "join" => false,
            "cut" => true,
            _ => return None,
        },
        _ => return None,
    };
    (half.is_finite() && half > NEAR).then_some(Ends { half, cut })
}

/// The value of a length that a step states itself or by a parameter.
fn amount(stated: &Value, design: &Design) -> Option<f64> {
    match stated.get("kind")?.as_str()? {
        "literal" => stated.get("value")?.as_f64(),
        "parameter" => {
            let id = stated.get("value")?.as_str()?;
            let row = design.parameters.iter().find(|row| row.id.as_str() == id)?;
            serde_json::to_value(&row.value)
                .ok()?
                .get("value")?
                .as_f64()
        }
        _ => None,
    }
}

/// The origin and the two axes of a sketch's plane, where it is the same in every configuration.
fn drawn_frame(sketch: &Sketch) -> Option<(Vector, Vector, Vector)> {
    let plane = serde_json::to_value(&sketch.plane).ok()?;
    if plane
        .get("resolved_in")
        .and_then(Value::as_object)
        .is_some_and(|configurations| !configurations.is_empty())
    {
        return None;
    }
    let frame = plane.get("resolved")?;
    Some((
        field(frame, "origin")?,
        unit(field(frame, "x_axis")?)?,
        unit(field(frame, "y_axis")?)?,
    ))
}

/// Whether a revolve turns by a full circle from its sketch.
fn turns_fully(operation: &Value, design: &Design) -> bool {
    let end = operation.pointer("/span/end");
    let amount = end
        .filter(|end| end.get("kind").and_then(Value::as_str) == Some("amount"))
        .and_then(|end| end.pointer("/value/value"))
        .and_then(Value::as_str);
    operation
        .pointer("/span/start/kind")
        .and_then(Value::as_str)
        == Some("at_origin")
        && amount
            .and_then(|id| design.parameters.iter().find(|row| row.id.as_str() == id))
            .and_then(|row| serde_json::to_value(&row.value).ok())
            .and_then(|value| value.get("value")?.as_f64())
            .is_some_and(|angle| (angle.abs() - std::f64::consts::TAU).abs() <= NEAR)
}

/// Whether anything in `value` is a point or a direction.
fn states_a_vector(value: &Value) -> bool {
    match value {
        Value::Object(fields) => {
            ["x", "y", "z"]
                .iter()
                .all(|axis| fields.contains_key(*axis))
                || fields.values().any(states_a_vector)
        }
        Value::Array(values) => values.iter().any(states_a_vector),
        _ => false,
    }
}

pub(super) fn moved(point: Vector, by: &Placement3x4) -> Vector {
    let [x, y, z] = point;
    by.map(|[a, b, c, t]| a * x + b * y + c * z + t)
}

pub(super) fn turned(direction: Vector, by: &Placement3x4) -> Vector {
    let [x, y, z] = direction;
    by.map(|[a, b, c, _]| a * x + b * y + c * z)
}

/// Every sketch curve a region names.
pub(super) fn named(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) => {
            out.extend(
                fields
                    .get("entity")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            );
            fields.values().for_each(|value| named(value, out));
        }
        Value::Array(values) => values.iter().for_each(|value| named(value, out)),
        _ => {}
    }
}

/// The drawn or solved geometry of a sketch entity.
fn geometry(definition: &Value) -> Option<&Value> {
    let stated = definition.get("value")?;
    match definition.get("kind")?.as_str()? {
        "free" => Some(stated),
        _ => stated.get("solved"),
    }
}

/// The point of a sketch with the coordinates `point`.
fn placed(point: &Value, origin: Vector, x: Vector, y: Vector) -> Option<Vector> {
    let (u, v) = (point.get("u")?.as_f64()?, point.get("v")?.as_f64()?);
    let [ox, oy, oz] = origin;
    let ([xx, xy, xz], [yx, yy, yz]) = (x, y);
    Some([
        ox + u * xx + v * yx,
        oy + u * xy + v * yy,
        oz + u * xz + v * yz,
    ])
}

/// Where a hole at a sketch entity is drilled: at a point, or the center of a circle or an arc.
fn center(definition: &Value, origin: Vector, x: Vector, y: Vector) -> Option<Vector> {
    let geometry = geometry(definition)?;
    let value = geometry.get("value")?;
    match geometry.get("kind")?.as_str()? {
        "point" => placed(value, origin, x, y),
        "circle" | "arc" => placed(value.get("center")?, origin, x, y),
        _ => None,
    }
}

/// The drawn or solved form of a sketch curve, when it is a line, a circle or an arc.
fn curve(definition: &Value, origin: Vector, x: Vector, y: Vector) -> Option<Curve> {
    let geometry = geometry(definition)?;
    let value = geometry.get("value")?;
    let at = |key: &str| placed(value.get(key)?, origin, x, y);
    match geometry.get("kind")?.as_str()? {
        "line" => Some(Curve::Line(at("start")?, at("end")?)),
        "circle" | "arc" => Some(Curve::Round(at("center")?, value.get("radius")?.as_f64()?)),
        _ => None,
    }
}

/// The plane and cylinder faces of `body`.
pub(super) fn faces(body: &str, records: &Topology) -> Option<Vec<Face>> {
    Some(flat_and_round(&surfaces(body, records, MAX_FACES)?))
}

/// The planes and cylinders among `found`.
fn flat_and_round(found: &[(String, Value)]) -> Vec<Face> {
    found
        .iter()
        .filter_map(|(kind, surface)| {
            let origin = vector(surface.get("origin")?)?;
            match kind.as_str() {
                "plane" => Some(Face::Plane {
                    origin,
                    normal: unit(field(surface, "normal")?)?,
                }),
                "cylinder" => Some(Face::Cylinder {
                    origin,
                    axis: unit(field(surface, "axis")?)?,
                    radius: surface.get("radius")?.as_f64()?,
                }),
                _ => None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::placement::IDENTITY;

    const UP: Vector = [0.0, 0.0, 1.0];

    fn plane(origin: Vector, normal: Vector) -> Face {
        Face::Plane { origin, normal }
    }

    /// A 4 by 2 block standing on the plane at height 1, with its sketch drawn there.
    fn block() -> Evidence {
        let corners = [
            [0.0, 0.0, 1.0],
            [4.0, 0.0, 1.0],
            [4.0, 2.0, 1.0],
            [0.0, 2.0, 1.0],
        ];
        let [a, b, c, d] = corners;
        Evidence {
            sketch: "sketch".to_owned(),
            origin: [0.0, 0.0, 1.0],
            normal: UP,
            axis: None,
            full_turn: false,
            fixed: false,
            ends: None,
            drilled: false,
            curves: vec![
                Curve::Line(a, b),
                Curve::Line(b, c),
                Curve::Line(c, d),
                Curve::Line(d, a),
            ],
            faces: vec![
                plane([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]),
                plane([0.0, 0.0, 6.0], UP),
                plane([0.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
                plane([4.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
                plane([0.0, 2.0, 0.0], [0.0, 1.0, 0.0]),
                plane([0.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
            ],
        }
    }

    fn shift(x: f64, y: f64, z: f64) -> Placement3x4 {
        [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]]
    }

    #[test]
    fn a_profile_fits_the_faces_it_made_and_no_other_place() {
        let block = block();
        assert!(block.fits(&IDENTITY));
        for by in [
            shift(0.5, 0.0, 0.0),
            shift(0.0, 0.5, 0.0),
            shift(0.0, 0.0, 0.5),
        ] {
            assert!(!block.fits(&by));
        }
        // A quarter turn that leaves every side where no face is. A turn that happens to lay two
        // sides into face planes still passes: the faces are taken as whole planes.
        assert!(!block.fits(&[
            [0.0, -1.0, 0.0, -0.5],
            [1.0, 0.0, 0.0, 0.5],
            [0.0, 0.0, 1.0, 0.0],
        ]));
    }

    /// Holes of 4 mm at (1, 1) and (3, 1), drilled down into the block.
    fn holes() -> Evidence {
        let wall = |x: f64, radius: f64| Face::Cylinder {
            origin: [x, 1.0, 4.0],
            axis: [0.0, 0.0, -1.0],
            radius,
        };
        Evidence {
            // A hole states its direction, which doesn't tie it to one place.
            fixed: true,
            drilled: true,
            curves: vec![
                Curve::Round([1.0, 1.0, 1.0], 2.0),
                Curve::Round([3.0, 1.0, 1.0], 2.0),
            ],
            faces: vec![wall(1.0, 2.0), wall(3.0, 2.0)],
            ..block()
        }
    }

    #[test]
    fn a_hole_fits_where_it_made_a_wall_about_each_of_its_points() {
        let both = holes();
        let aside = shift(2.0, 0.0, 0.0);
        let along = shift(0.0, 0.0, 7.0);
        assert!(both.fits(&IDENTITY) && both.shows(&IDENTITY, &IDENTITY));
        // Moved by the distance between them, only one of the points is on a wall's axis.
        assert!(!both.fits(&aside));
        // How far along its axis the sketch lay doesn't show.
        assert!(both.fits(&along) && !both.shows(&along, &IDENTITY));
        // One wall is missing, or as wide as another bore.
        let mut made = holes();
        made.faces.truncate(1);
        assert!(!made.fits(&IDENTITY));
        let mut made = holes();
        if let Some(Face::Cylinder { radius, .. }) = made.faces.last_mut() {
            *radius = 2.5;
        }
        assert!(!made.fits(&IDENTITY));
        // The same wall where only the moved sketch has its points.
        let mut moved_since = holes();
        for curve in &mut moved_since.curves {
            if let Curve::Round(center, _) = curve {
                *center = moved(*center, &shift(-30.0, 0.0, 0.0));
            }
        }
        let back = shift(30.0, 0.0, 0.0);
        assert!(!moved_since.fits(&IDENTITY) && moved_since.shows(&back, &IDENTITY));
    }

    #[test]
    fn only_the_faces_a_hole_made_count() {
        use crate::design_history::tests as design;
        let hole = serde_json::json!({"kind": "hole", "value": {
            "positions": {"kind": "points", "value": {"points": {"at": {"kind": "input"},
                "picks": {"kind": "named", "value": [{"target": {
                    "kind": "sketch_entity", "value": "test:design:sketch-entity#center"}}]}}}},
            "shape": {"kind": "bore", "diameter": {"kind": "literal", "value": 4.0}},
            "extent": {"kind": "through_all"},
            "series": [], "native_options": {}, "source_settings": {}}});
        let mut square = design::square_sketch(1, 1);
        square.1.push(serde_json::json!({
            "id": "test:design:sketch-entity#center", "sketch": design::sketch_id(1),
            "definition": {"kind": "free",
                "value": {"kind": "point", "value": {"u": 3.0, "v": 4.0}}},
            "roles": [], "native_options": {}, "source_settings": {}}));
        let ir = design::design_only(vec![design::feature(1, "Hole", hole)], vec![square], None);
        let mut wire = crate::ir_wire::to_value(&ir).unwrap();
        wire["geometry"]["surfaces"][0]["geometry"] = serde_json::json!({
            "kind": "solved", "value": {"kind": "cylinder", "origin": design::xyz([3.0, 4.0, 0.0]),
                "axis": design::xyz([0.0, 0.0, 1.0]),
                "ref_direction": design::xyz([1.0, 0.0, 0.0]), "radius": 2.0}});
        let round = wire["geometry"]["surfaces"][0]["id"].clone();
        let ir = crate::ir_wire::from_value(wire).unwrap();
        let feature = ir.design.features.first().unwrap();
        let ids = drilled_at(feature).unwrap();
        let points: Vec<_> = ir
            .design
            .sketch_entities
            .iter()
            .filter(|row| ids.iter().any(|id| id == row.id.as_str()))
            .collect();
        assert_eq!(points.len(), 1);
        let body = ir.geometry.bodies.first().unwrap().id.as_str();
        let wall = ir.geometry.faces.iter();
        let wall = wall
            .filter(|face| round == face.surface.as_str())
            .map(|face| face.id.as_str().to_owned());
        for (before, fits) in [(BTreeSet::new(), true), (wall.collect(), false)] {
            let made = Evidence::of_hole(feature, &ir.design, &points, body, &ir.geometry, &before);
            assert_eq!(made.unwrap().fits(&IDENTITY), fits);
        }
    }

    #[test]
    fn a_profile_drawn_before_its_component_moved_fits_where_it_was() {
        let mut block = block();
        let away = shift(-3.0, 5.0, 2.0);
        block.origin = moved(block.origin, &away);
        for curve in &mut block.curves {
            if let Curve::Line(start, end) = curve {
                *start = moved(*start, &away);
                *end = moved(*end, &away);
            }
        }
        assert!(!block.fits(&IDENTITY));
        assert!(block.fits(&shift(3.0, -5.0, -2.0)));
        // A direction the step states itself would stay behind.
        block.fixed = true;
        assert!(!block.fits(&shift(3.0, -5.0, -2.0)));
    }

    #[test]
    fn a_symmetric_extrude_fits_between_its_two_ends() {
        // Drawn in the middle of the block, which goes from height 1 to height 6.
        let mut block = block();
        let up = shift(0.0, 0.0, 2.5);
        block.origin = moved(block.origin, &up);
        for curve in &mut block.curves {
            if let Curve::Line(start, end) = curve {
                *start = moved(*start, &up);
                *end = moved(*end, &up);
            }
        }
        assert!(!block.fits(&IDENTITY));
        let ends = |half, cut| Some(Ends { half, cut });
        block.ends = ends(2.5, false);
        assert!(block.fits(&IDENTITY));
        for by in [shift(0.5, 0.0, 0.0), shift(0.0, 0.0, 0.5)] {
            assert!(!block.fits(&by));
        }
        // Another length, and one end alone, place nothing.
        block.ends = ends(2.0, false);
        assert!(!block.fits(&IDENTITY));
        // A cut of this length would have left two faces that look at each other.
        block.ends = ends(2.5, true);
        assert!(!block.fits(&IDENTITY));
        block.ends = ends(2.5, false);
        block.faces.remove(1);
        assert!(!block.fits(&IDENTITY));
    }

    #[test]
    fn two_equal_ribs_leave_a_symmetric_extrude_unplaced() {
        // Two ribs of one outline, 5 thick, with a gap of 5 between them: from height 1 to 6 and
        // from 11 to 16. The sketch lies in the middle of the first.
        let mut ribs = block();
        let up = shift(0.0, 0.0, 2.5);
        ribs.origin = moved(ribs.origin, &up);
        for curve in &mut ribs.curves {
            if let Curve::Line(start, end) = curve {
                *start = moved(*start, &up);
                *end = moved(*end, &up);
            }
        }
        ribs.faces.push(plane([0.0, 0.0, 11.0], [0.0, 0.0, -1.0]));
        ribs.faces.push(plane([0.0, 0.0, 16.0], UP));
        ribs.ends = Some(Ends {
            half: 2.5,
            cut: false,
        });
        // Either rib could be the one it made. The caller places a step only where one place fits.
        assert!(ribs.fits(&IDENTITY));
        assert!(ribs.fits(&shift(0.0, 0.0, 10.0)));
        // The gap between them has the same length and is no rib.
        assert!(!ribs.fits(&shift(0.0, 0.0, 5.0)));
        // A cut is the other way round: it made the gap and neither rib.
        ribs.ends = Some(Ends {
            half: 2.5,
            cut: true,
        });
        assert!(ribs.fits(&shift(0.0, 0.0, 5.0)));
        assert!(!ribs.fits(&IDENTITY));
        assert!(!ribs.fits(&shift(0.0, 0.0, 10.0)));
    }

    #[test]
    fn a_symmetric_length_is_read_as_the_design_measures_it() {
        let design = Design::default();
        let new_body = serde_json::json!({"kind": "new_body"});
        let ends = |span: Value, boolean: &Value| {
            let operation = serde_json::json!({"origin": {"kind": "profile_plane"}, "span": span,
                "output": {"boolean": boolean}});
            symmetric_ends(&operation, &design).map(|ends| (ends.half, ends.cut))
        };
        let span = |measure: Option<&str>| {
            let mut span = serde_json::json!({"kind": "symmetric",
                "amount": {"kind": "literal", "value": 5.0}});
            if let Some(measure) = measure {
                span["measure"] = measure.into();
            }
            span
        };
        assert_eq!(ends(span(Some("total")), &new_body), Some((2.5, false)));
        assert_eq!(ends(span(Some("per_side")), &new_body), Some((5.0, false)));
        assert_eq!(ends(span(None), &new_body), None);
        let apply = |op: &str| serde_json::json!({"kind": "apply", "op": {"kind": op}});
        let total = || span(Some("total"));
        assert_eq!(ends(total(), &apply("join")), Some((2.5, false)));
        assert_eq!(ends(total(), &apply("cut")), Some((2.5, true)));
        // An intersection keeps faces of its body, so its ends need not show.
        assert_eq!(ends(total(), &apply("intersect")), None);
        assert_eq!(ends(total(), &Value::Null), None);
        let one_side = serde_json::json!({"kind": "between", "start": {"kind": "at_origin"},
            "end": {"kind": "amount", "value": {"kind": "literal", "value": 5.0}}});
        assert_eq!(ends(one_side, &new_body), None);
    }

    #[test]
    fn a_symmetric_extrude_from_an_offset_is_not_placed_by_its_ends() {
        // The block goes from height 1 to height 6. Its sketch lies 3 below the middle, and the
        // extrude starts at an offset of 3. Moved up by that offset, the sketch would lie in the
        // middle of the block, which is the wrong place.
        let mut block = block();
        let up = shift(0.0, 0.0, -0.5);
        block.origin = moved(block.origin, &up);
        for curve in &mut block.curves {
            if let Curve::Line(start, end) = curve {
                *start = moved(*start, &up);
                *end = moved(*end, &up);
            }
        }
        let operation = |origin: Value| {
            serde_json::json!({"origin": origin,
                "span": {"kind": "symmetric", "measure": "total",
                    "amount": {"kind": "literal", "value": 5.0}},
                "output": {"boolean": {"kind": "new_body"}}})
        };
        let design = Design::default();
        for origin in [
            serde_json::json!({"kind": "offset", "value": {"kind": "literal", "value": 3.0}}),
            serde_json::json!({"kind": "faces", "value": {}}),
            // The start was not read.
            Value::Null,
        ] {
            block.ends = symmetric_ends(&operation(origin), &design);
            assert_eq!(block.ends, None);
            assert!(!block.fits(&shift(0.0, 0.0, 3.0)));
            assert!(!block.fits(&IDENTITY));
        }
        // The same extrude from the plane of its sketch belongs in the middle.
        block.ends = symmetric_ends(
            &operation(serde_json::json!({"kind": "profile_plane"})),
            &design,
        );
        assert!(block.fits(&shift(0.0, 0.0, 3.0)));
        assert!(!block.fits(&IDENTITY));
    }

    /// A disc of radius 3 from x = 1 to x = 5, turned about the x axis from the plane z = 0.
    fn disc() -> Evidence {
        const ALONG: Vector = [1.0, 0.0, 0.0];
        let corners = [
            [1.0, 0.0, 0.0],
            [1.0, 3.0, 0.0],
            [5.0, 3.0, 0.0],
            [5.0, 0.0, 0.0],
        ];
        let [a, b, c, d] = corners;
        Evidence {
            sketch: "sketch".to_owned(),
            origin: [0.0; 3],
            normal: UP,
            axis: Some(([0.0; 3], ALONG)),
            full_turn: true,
            fixed: true,
            ends: None,
            drilled: false,
            curves: vec![
                Curve::Line(a, b),
                Curve::Line(b, c),
                Curve::Line(c, d),
                Curve::Line(d, a),
            ],
            faces: vec![
                plane([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
                plane([5.0, 0.0, 0.0], ALONG),
                Face::Cylinder {
                    origin: [9.0, 0.0, 0.0],
                    axis: ALONG,
                    radius: 3.0,
                },
            ],
        }
    }

    #[test]
    fn a_revolve_fits_the_faces_about_its_axis() {
        assert!(disc().fits(&IDENTITY));
        let mut off_axis = disc();
        off_axis.axis = Some(([0.0, 1.0, 0.0], [1.0, 0.0, 0.0]));
        assert!(!off_axis.fits(&IDENTITY));
        let mut slid = disc();
        slid.faces.drain(..2);
        slid.faces.push(plane([2.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
        assert!(!slid.fits(&IDENTITY));
        // Only a flat face on the sketch's plane shows where a part turn started.
        let mut part_turn = disc();
        part_turn.full_turn = false;
        assert!(!part_turn.fits(&IDENTITY));
        part_turn.faces.push(plane([0.0; 3], [0.0, 1.0, 0.0]));
        assert!(!part_turn.fits(&IDENTITY));
        part_turn.faces.push(plane([0.0; 3], UP));
        assert!(part_turn.fits(&IDENTITY));
    }

    #[test]
    fn sides_in_one_direction_do_not_place_a_profile() {
        let mut block = block();
        block.faces.truncate(3);
        assert!(!block.fits(&IDENTITY));
    }

    #[test]
    fn a_round_profile_fits_about_its_axis() {
        let pin = Evidence {
            sketch: "sketch".to_owned(),
            origin: [0.0; 3],
            normal: UP,
            axis: None,
            full_turn: false,
            fixed: false,
            ends: None,
            drilled: false,
            curves: vec![Curve::Round([3.0, 4.0, 0.0], 1.5)],
            faces: vec![
                plane([0.0; 3], [0.0, 0.0, -1.0]),
                Face::Cylinder {
                    origin: [3.0, 4.0, 9.0],
                    axis: UP,
                    radius: 1.5,
                },
            ],
        };
        assert!(pin.fits(&IDENTITY));
        assert!(!pin.fits(&shift(0.1, 0.0, 0.0)));
        assert!(!pin.fits(&shift(0.0, 0.0, 0.1)));
    }

    #[test]
    fn a_slot_fits_by_its_sides_and_its_round_ends() {
        let round = |x: f64| Face::Cylinder {
            origin: [x, 0.0, 9.0],
            axis: UP,
            radius: 1.0,
        };
        let mut slot = Evidence {
            sketch: "sketch".to_owned(),
            origin: [0.0; 3],
            normal: UP,
            axis: None,
            full_turn: false,
            fixed: false,
            ends: None,
            drilled: false,
            curves: vec![
                Curve::Line([0.0, 1.0, 0.0], [5.0, 1.0, 0.0]),
                Curve::Round([5.0, 0.0, 0.0], 1.0),
                Curve::Line([5.0, -1.0, 0.0], [0.0, -1.0, 0.0]),
                Curve::Round([0.0; 3], 1.0),
            ],
            faces: vec![
                plane([0.0; 3], [0.0, 0.0, -1.0]),
                plane([0.0, 1.0, 0.0], [0.0, 1.0, 0.0]),
                plane([0.0, -1.0, 0.0], [0.0, -1.0, 0.0]),
                round(0.0),
                round(5.0),
            ],
        };
        assert!(slot.fits(&IDENTITY));
        // Along its sides only the ends show that it lies elsewhere.
        for by in [
            shift(0.5, 0.0, 0.0),
            shift(5.0, 0.0, 0.0),
            shift(0.0, 0.5, 0.0),
            shift(0.0, 0.0, 0.5),
        ] {
            assert!(!slot.fits(&by));
        }
        // With one end cut off, or without a round end, its sides place nothing.
        slot.faces.pop();
        assert!(!slot.fits(&IDENTITY));
        slot.curves.retain(|curve| matches!(curve, Curve::Line(..)));
        assert!(!slot.fits(&IDENTITY));
    }
}
