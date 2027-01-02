//! Where the sketch of an extrude or revolve lies in the coordinates of the body the step changed.
//!
//! A timeline can hold such a step without saying which component owns it, and the component its
//! body ended in can have moved since. The stored state after the step holds the body in its own
//! coordinates, with faces on the sketch's plane, or about the axis, and along the curves the
//! step took. A placement
//! of the sketch that puts it on those faces is the one the step was made at. Nothing else about
//! the step is taken as evidence.
//!
//! The faces the step made also say which of two places its sketch lay at when the step was made:
//! its own coordinates, or those coordinates moved ([`Evidence::drawn`]).

use std::collections::BTreeSet;

use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::document::Design;
use serde_json::Value;

pub(crate) use super::primitive_frame::Shape;
use super::primitive_frame::{
    cross, dot, field, length, minus, parallel, unit, vector, Vector, NEAR,
};
use crate::placement::{Placement3x4, IDENTITY};

/// The most faces a body can have for its step to be placed by them.
const MAX_FACES: usize = 20_000;

/// The most curves a profile can have for its step to be placed by them.
const MAX_CURVES: usize = 2_000;

/// A face of the body that can lie along an extruded curve or on a sketch's plane.
#[derive(Clone)]
enum Face {
    Plane {
        origin: Vector,
        normal: Vector,
        /// The ends of the edges around the face. `None` where only its plane is asked about.
        corners: Option<Vec<Vector>>,
    },
    Cylinder {
        origin: Vector,
        axis: Vector,
        radius: f64,
    },
}

/// A curve the extrude took, in the coordinates its sketch states.
enum Curve {
    Line(Vector, Vector),
    Round(Vector, f64),
}

/// The sketch one step took its profile from, and the faces its body had right after it.
pub(crate) struct Evidence {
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
    /// Whether the step starts on its sketch's plane, so that a face can show the plane.
    on_plane: bool,
    /// Whether the step is a straight extrude along the normal of its sketch that starts at a
    /// face, so that the height of the sketch changes nothing and no face shows it.
    from_face: bool,
    curves: Vec<Curve>,
    faces: Vec<Face>,
    /// Those of `faces` that the step made, with their corners.
    made: Vec<Face>,
    /// The same faces, each beside its corners, a cylinder's too.
    cornered: Vec<(Face, Vec<Vector>)>,
    /// The angle a revolve turns by from its sketch, by the right-hand rule about its axis.
    turn: Option<f64>,
    /// [`Self::fixed`] without the axis of a revolve, for a sketch and an axis moved together.
    fixed_beside_axis: bool,
}

/// Which of two places a sketch lay at when a step took its profile from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Drawn {
    /// Where the movement asked about puts it: the step made faces along it there, and none at its
    /// own coordinates.
    Moved,
    /// Perhaps there: its sides fit, but a start face is missing, the faces along it are not all
    /// ones the step made, or they fit at its own coordinates too.
    PerhapsMoved,
    /// At its own coordinates.
    Unmoved,
    /// The faces show neither for certain.
    Unknown,
}

/// The one sketch the profile of an extrude or revolve names.
pub(crate) fn profile_sketch(feature: &Feature) -> Option<String> {
    let definition = serde_json::to_value(&feature.definition).ok()?;
    let picks = definition
        .pointer("/operation/value/profile/picks/value")?
        .as_array()?;
    let mut sketches = BTreeSet::new();
    for pick in picks {
        let value = pick.pointer("/target/value")?;
        sketches.insert(value.get("sketch").unwrap_or(value).as_str()?);
    }
    let sketch = sketches.pop_first()?;
    sketches.is_empty().then(|| sketch.to_owned())
}

impl Evidence {
    /// What `feature`, an extrude or a revolve, and `body`, as `shape` holds it right after the step, say of
    /// where the sketch lies. `None` for another step, or a profile that names no curve. `before`
    /// are the faces the model held right before the step, when [`Self::drawn`]
    /// or [`Self::fits_apart`] is asked.
    pub fn of(
        feature: &Feature,
        design: &Design,
        body: &str,
        shape: &Shape<'_>,
        before: Option<&BTreeSet<String>>,
    ) -> Option<Self> {
        // A frame stated for the sketch's component is no point of the step's own.
        let mut definition = serde_json::to_value(&feature.definition).ok()?;
        super::picked_place::forget(&mut definition);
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
        let plane = serde_json::to_value(&sketch.plane).ok()?;
        if plane
            .get("resolved_in")
            .and_then(Value::as_object)
            .is_some_and(|configurations| !configurations.is_empty())
        {
            return None;
        }
        let frame = plane.get("resolved")?;
        let origin = field(frame, "origin")?;
        let x = unit(field(frame, "x_axis")?)?;
        let y = unit(field(frame, "y_axis")?)?;
        let curves = design
            .sketch_entities
            .iter()
            .filter(|row| entities.contains(row.id.as_str()))
            .filter_map(|row| curve(&serde_json::to_value(&row.definition).ok()?, origin, x, y))
            .collect();
        let mut faces = Vec::new();
        let mut made = Vec::new();
        let mut cornered = Vec::new();
        for (id, kind, surface) in shape.surfaces(body, MAX_FACES)? {
            let Some(face) = read(&kind, &surface) else {
                continue;
            };
            if before.is_some_and(|before| !before.contains(id)) {
                let around = shape.corners(id);
                cornered.push((face.clone(), around.clone()));
                let mut face = face.clone();
                if let Face::Plane { corners, .. } = &mut face {
                    *corners = Some(around);
                }
                made.push(face);
            }
            faces.push(face);
        }
        let from_face = axis.is_none() && starts_at_face(operation);
        Some(Self {
            sketch: sketch.id.as_str().to_owned(),
            origin,
            normal: unit(cross(x, y))?,
            axis,
            full_turn: turns_fully(operation, design),
            turn: turn(operation, design),
            fixed: states_a_vector(operation),
            fixed_beside_axis: operation.as_object().is_some_and(|fields| {
                fields
                    .iter()
                    .any(|(key, value)| key != "axis" && states_a_vector(value))
            }),
            on_plane: starts_on_plane(operation),
            from_face,
            curves,
            faces,
            made,
            cornered,
        })
    }

    /// Whether the sketch, moved by `by`, lies on the body, with its sides along faces the step
    /// made and where those faces are, not only in their planes. Faces that were there before say
    /// nothing about the sides, but a pocket starts on one. For a step that starts at a face, the
    /// sides alone count.
    fn made_at(&self, by: &Placement3x4) -> bool {
        if self.from_face {
            return self.sided(by, &self.made);
        }
        self.on_plane
            && match self.axis {
                Some(axis) => axes(axis, by).any(|(origin, direction)| {
                    self.about(origin, direction, by, &self.made)
                        && self.begins(origin, by, &self.made)
                }),
                None => self.sided(by, &self.made) && self.based(by, &self.faces),
            }
    }

    /// Whether the sketch lay where `by` puts it or at its own coordinates when the step was
    /// made. A step need not leave a face on its sketch's plane, so a place that has the sides
    /// and only lacks that face is not ruled out: the sketch can have moved along its normal.
    /// A step that starts at a face shows only where the sketch lay across its normal, not at what
    /// height: the sides of one place alone show that place, and those of both show neither.
    pub fn drawn(&self, by: &Placement3x4) -> Drawn {
        let unmoved = self.made_at(&IDENTITY);
        if self.from_face {
            return match (self.sided(by, &self.faces), unmoved) {
                (true, false) if self.made_at(by) => Drawn::Moved,
                (true, false) => Drawn::PerhapsMoved,
                (false, true) => Drawn::Unmoved,
                _ => Drawn::Unknown,
            };
        }
        if !self.on_plane {
            return Drawn::Unknown;
        }
        let sides = match self.axis {
            Some(axis) => axes(axis, by)
                .any(|(origin, direction)| self.about(origin, direction, by, &self.faces)),
            None => self.sided(by, &self.faces),
        };
        match (sides, unmoved) {
            (true, false) if self.made_at(by) => Drawn::Moved,
            (true, _) => Drawn::PerhapsMoved,
            (false, true) => Drawn::Unmoved,
            (false, false) => Drawn::Unknown,
        }
    }

    /// Whether the sketch, moved by `by`, lies on the body: a face on its plane, and faces square
    /// to it along two of the lines it took that aren't parallel, or, where it took no line,
    /// along every circle and arc. A revolve needs a cylinder and a flat face about its axis
    /// where its lines are.
    pub fn fits(&self, by: &Placement3x4) -> bool {
        if self.fixed && !super::poses::close(by, &IDENTITY) {
            return false;
        }
        if let Some((origin, direction)) = self.axis {
            return self.about(origin, direction, &IDENTITY, &self.faces)
                && self.begins(origin, &IDENTITY, &self.faces);
        }
        self.based(by, &self.faces) && self.sided(by, &self.faces)
    }

    /// [`Self::fits`] for a step whose sketch another component owns: `by` moves what the step
    /// itself states, and `drawn` the sketch, and the axis of a revolve with it. Planes have no
    /// bounds here, so the sides of another place can lie on them by chance: the step must have
    /// made a face along every curve.
    pub fn fits_apart(&self, by: &Placement3x4, drawn: &Placement3x4) -> bool {
        if !self.on_plane || (self.fixed_beside_axis && !super::poses::close(by, &IDENTITY)) {
            return false;
        }
        match self.axis {
            Some((origin, direction)) => unit(turned(direction, drawn))
                .is_some_and(|along| self.made_about(moved(origin, drawn), along, drawn)),
            None => {
                self.based(drawn, &self.faces)
                    && self.sided(drawn, &self.faces)
                    && self.made_along(drawn)
            }
        }
    }

    /// Whether the step made a face about the axis for every line of the sketch, moved by `by`,
    /// and, for a part turn, the faces it starts and ends with. A line along the axis turns into a
    /// cylinder and one square to it into a flat face; one on the axis makes no face. No other
    /// curve is proven. The face has to reach some of the line, between the face's own corners.
    fn made_about(&self, origin: Vector, axis: Vector, by: &Placement3x4) -> bool {
        let made: Vec<Face> = self.cornered.iter().map(|(face, _)| face.clone()).collect();
        let from_axis = |point: Vector| length(cross(minus(point, origin), axis));
        self.about(origin, axis, by, &made)
            && self.curves.iter().all(|curve| {
                let Curve::Line(start, end) = curve else {
                    return false;
                };
                let (start, end) = (moved(*start, by), moved(*end, by));
                let Some(along) = unit(minus(end, start)) else {
                    return false;
                };
                let (near, far) = range([start, end].into_iter().map(from_axis));
                if far <= NEAR {
                    return true;
                }
                self.cornered.iter().any(|(face, corners)| match face {
                    Face::Cylinder { .. } => {
                        if !parallel(along, axis)
                            || !around(std::slice::from_ref(face), origin, far, axis)
                        {
                            return false;
                        }
                        let (low, high) = range(
                            corners
                                .iter()
                                .map(|corner| dot(minus(*corner, start), along)),
                        );
                        high.min(length(minus(end, start))) - low.max(0.0) > NEAR
                    }
                    Face::Plane {
                        origin: at, normal, ..
                    } => {
                        if !square(along, axis)
                            || !parallel(*normal, axis)
                            || dot(minus(start, *at), axis).abs() > NEAR
                        {
                            return false;
                        }
                        // A full disc has corners on its rim only.
                        let (low, high) = range(corners.iter().map(|corner| from_axis(*corner)));
                        high > near + NEAR && (low < far - NEAR || high <= far + NEAR)
                    }
                })
            })
            && (self.full_turn || self.turned_from(origin, axis, by))
    }

    /// Whether a part turn made a face on the sketch's plane with a corner at every end of the
    /// profile's lines, moved by `by`, and a flat face through the axis with one where the turn
    /// takes each end. The second tells the axis from its reverse.
    fn turned_from(&self, origin: Vector, axis: Vector, by: &Placement3x4) -> bool {
        let (Some(normal), Some(turn)) = (unit(turned(self.normal, by)), self.turn) else {
            return false;
        };
        let turn = |vector: Vector| about_axis(vector, axis, turn);
        let ends: Vec<Vector> = self
            .curves
            .iter()
            .filter_map(|curve| match curve {
                Curve::Line(start, end) => Some([moved(*start, by), moved(*end, by)]),
                Curve::Round(..) => None,
            })
            .flatten()
            .collect();
        let far_ends: Vec<Vector> = ends
            .iter()
            .map(|end| {
                let [x, y, z] = turn(minus(*end, origin));
                let [ox, oy, oz] = origin;
                [ox + x, oy + y, oz + z]
            })
            .collect();
        let holds = |normal: Vector, ends: &[Vector]| {
            self.cornered.iter().any(|(face, corners)| {
                matches!(face, Face::Plane { origin: at, normal: up, .. }
                    if parallel(*up, normal) && dot(minus(origin, *at), *up).abs() <= NEAR)
                    && ends.iter().all(|end| {
                        corners
                            .iter()
                            .any(|corner| length(minus(*corner, *end)) <= NEAR)
                    })
            })
        };
        holds(normal, &ends) && holds(turn(normal), &far_ends)
    }

    /// Whether the step made a face along every line, circle and arc of the sketch, moved by
    /// `by`. A flat face has to reach some of its line, between the face's own corners.
    fn made_along(&self, by: &Placement3x4) -> bool {
        let Some(normal) = unit(turned(self.normal, by)) else {
            return false;
        };
        self.curves.iter().all(|curve| match curve {
            Curve::Line(start, end) => {
                let (start, end) = (moved(*start, by), moved(*end, by));
                let Some(along) = unit(minus(end, start)) else {
                    return false;
                };
                self.cornered.iter().any(|(face, corners)| {
                    // First, so that only faces on the line have their corners read.
                    if !beside(std::slice::from_ref(face), start, end, normal) {
                        return false;
                    }
                    let (low, high) = range(
                        corners
                            .iter()
                            .map(|corner| dot(minus(*corner, start), along)),
                    );
                    high.min(length(minus(end, start))) - low.max(0.0) > NEAR
                })
            }
            Curve::Round(center, radius) => self.cornered.iter().any(|(face, _)| {
                around(
                    std::slice::from_ref(face),
                    moved(*center, by),
                    *radius,
                    normal,
                )
            }),
        })
    }

    /// Whether one of `faces` lies on the plane of the sketch, moved by `by`.
    fn based(&self, by: &Placement3x4, faces: &[Face]) -> bool {
        let origin = moved(self.origin, by);
        let Some(normal) = unit(turned(self.normal, by)) else {
            return false;
        };
        faces.iter().any(|face| {
            matches!(face, Face::Plane { origin: at, normal: up, .. }
                if parallel(*up, normal) && dot(minus(*at, origin), normal).abs() <= NEAR)
        })
    }

    /// Whether enough of `faces` stand along the curves of the sketch, moved by `by`, to say
    /// where in its plane it lies.
    fn sided(&self, by: &Placement3x4, faces: &[Face]) -> bool {
        let Some(normal) = unit(turned(self.normal, by)) else {
            return false;
        };
        let mut directions: Vec<Vector> = Vec::new();
        let (mut lines, mut rounds, mut round_sides) = (0_usize, 0_usize, 0_usize);
        for curve in &self.curves {
            match curve {
                Curve::Line(start, end) => {
                    lines += 1;
                    let (start, end) = (moved(*start, by), moved(*end, by));
                    let along = unit(minus(end, start));
                    if let Some(along) = along.filter(|_| beside(faces, start, end, normal)) {
                        directions.push(along);
                    }
                }
                Curve::Round(center, radius) => {
                    rounds += 1;
                    round_sides += usize::from(around(faces, moved(*center, by), *radius, normal));
                }
            }
        }
        if lines == 0 {
            return rounds > 0 && round_sides == rounds;
        }
        directions
            .iter()
            .any(|a| directions.iter().any(|b| !parallel(*a, *b)))
    }

    /// Whether `faces` lie about the axis as the lines of the profile, moved by `by`, do.
    fn about(&self, origin: Vector, axis: Vector, by: &Placement3x4, faces: &[Face]) -> bool {
        let Some(normal) = unit(turned(self.normal, by)) else {
            return false;
        };
        let distance = |point: Vector| length(cross(minus(point, origin), axis));
        let (mut round, mut flat) = (false, false);
        for curve in &self.curves {
            let Curve::Line(start, end) = curve else {
                continue;
            };
            let (start, end) = (moved(*start, by), moved(*end, by));
            let Some(along) = unit(minus(end, start)) else {
                continue;
            };
            round |= parallel(along, axis)
                && distance(start) > NEAR
                && around(faces, origin, distance(start), axis);
            flat |= square(along, axis)
                && faces.iter().any(|face| {
                    matches!(face, Face::Plane { origin: at, normal, .. }
                        if parallel(*normal, axis) && dot(minus(start, *at), axis).abs() <= NEAR)
                });
        }
        round
            && flat
            && square(axis, normal)
            && dot(minus(origin, moved(self.origin, by)), normal).abs() <= NEAR
    }

    /// Whether a revolve about an axis through `origin` can start on the plane of the sketch,
    /// moved by `by`: a part turn starts at a flat face there.
    fn begins(&self, origin: Vector, by: &Placement3x4, faces: &[Face]) -> bool {
        let Some(normal) = unit(turned(self.normal, by)) else {
            return false;
        };
        self.full_turn
            || faces.iter().any(|face| {
                matches!(face, Face::Plane { origin: at, normal: up, .. }
                    if parallel(*up, normal) && dot(minus(origin, *at), *up).abs() <= NEAR)
            })
    }
}

/// The axis of a revolve whose sketch is moved by `by`. It can be stated in the coordinates of the
/// sketch or of the step.
fn axes(
    (origin, direction): (Vector, Vector),
    by: &Placement3x4,
) -> impl Iterator<Item = (Vector, Vector)> {
    let carried = unit(turned(direction, by)).map(|along| (moved(origin, by), along));
    std::iter::once((origin, direction)).chain(carried)
}

/// Whether a plane face square to the sketch holds the line from `start` to `end`. Where the
/// corners of the face are known, it has to stand along a part of the line.
fn beside(faces: &[Face], start: Vector, end: Vector, sketch: Vector) -> bool {
    faces.iter().any(|face| {
        matches!(face, Face::Plane { origin, normal, corners }
            if square(sketch, *normal)
                && dot(minus(start, *origin), *normal).abs() <= NEAR
                && dot(minus(end, *origin), *normal).abs() <= NEAR
                && corners.as_ref().is_none_or(|corners| overlaps(corners, start, end)))
    })
}

/// Whether the part of the line from `start` to `end` that lies between `corners`, along the line,
/// has a length.
fn overlaps(corners: &[Vector], start: Vector, end: Vector) -> bool {
    let whole = length(minus(end, start));
    let Some(along) = unit(minus(end, start)) else {
        return false;
    };
    let (from, to) = corners
        .iter()
        .map(|corner| dot(minus(*corner, start), along))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(from, to), at| {
            (from.min(at), to.max(at))
        });
    to.min(whole) - from.max(0.0) > NEAR
}

/// Whether a cylinder square to the sketch stands about `center`.
fn around(faces: &[Face], center: Vector, size: f64, sketch: Vector) -> bool {
    faces.iter().any(|face| {
        matches!(face, Face::Cylinder { origin, axis, radius }
            if parallel(*axis, sketch)
                && (radius - size).abs() <= NEAR
                && length(cross(minus(center, *origin), *axis)) <= NEAR)
    })
}

/// Whether an extrude or revolve starts on the plane of its sketch.
fn starts_on_plane(operation: &Value) -> bool {
    let kind = |path: &str| operation.pointer(path).and_then(Value::as_str);
    matches!(kind("/origin/kind"), None | Some("profile_plane"))
        && kind("/span/start/kind") == Some("at_origin")
}

/// Whether an extrude runs along the normal of its sketch from a face, with sides along the
/// curves of the sketch. A taper or an offset of the profile puts the sides elsewhere, so they
/// would not show where the sketch lay.
fn starts_at_face(operation: &Value) -> bool {
    let kind = |path: &str| operation.pointer(path).and_then(Value::as_str);
    kind("/origin/kind") == Some("faces")
        && kind("/direction/kind") == Some("profile_normal")
        && kind("/span/start/kind") == Some("at_origin")
        && ["draft", "fit"]
            .iter()
            .all(|key| operation.get(*key).is_none_or(Value::is_null))
}

/// Whether two unit vectors are square to each other.
fn square(a: Vector, b: Vector) -> bool {
    dot(a, b).abs() <= super::primitive_frame::PARALLEL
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

/// The least and the greatest of `values`.
fn range(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), at| {
        (low.min(at), high.max(at))
    })
}

/// The angle a revolve states for a turn to one side, from its sketch.
fn turn(operation: &Value, design: &Design) -> Option<f64> {
    let end = operation.pointer("/span/end")?;
    if end.get("kind")?.as_str()? != "amount" {
        return None;
    }
    let amount = end.get("value")?;
    let stated = amount.get("value")?;
    match amount.get("kind")?.as_str()? {
        "literal" => stated.as_f64(),
        "parameter" => {
            let id = stated.as_str()?;
            let row = design.parameters.iter().find(|row| row.id.as_str() == id)?;
            let value = serde_json::to_value(&row.value).ok()?;
            value.get("value")?.as_f64()
        }
        _ => None,
    }
}

/// `vector` turned by `angle` about the unit vector `axis`, by the right-hand rule.
fn about_axis(vector: Vector, axis: Vector, angle: f64) -> Vector {
    let (sin, cos) = angle.sin_cos();
    let along = dot(vector, axis) * (1.0 - cos);
    let ([x, y, z], [cx, cy, cz], [ax, ay, az]) = (vector, cross(axis, vector), axis);
    [
        x * cos + cx * sin + ax * along,
        y * cos + cy * sin + ay * along,
        z * cos + cz * sin + az * along,
    ]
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
fn named(value: &Value, out: &mut BTreeSet<String>) {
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

/// The drawn or solved form of a sketch curve, when it is a line, a circle or an arc.
fn curve(definition: &Value, origin: Vector, x: Vector, y: Vector) -> Option<Curve> {
    let stated = definition.get("value")?;
    let geometry = match definition.get("kind")?.as_str()? {
        "free" => stated,
        _ => stated.get("solved")?,
    };
    let value = geometry.get("value")?;
    let at = |key: &str| {
        let point = value.get(key)?;
        let (u, v) = (point.get("u")?.as_f64()?, point.get("v")?.as_f64()?);
        let [ox, oy, oz] = origin;
        let ([xx, xy, xz], [yx, yy, yz]) = (x, y);
        Some([
            ox + u * xx + v * yx,
            oy + u * xy + v * yy,
            oz + u * xz + v * yz,
        ])
    };
    match geometry.get("kind")?.as_str()? {
        "line" => Some(Curve::Line(at("start")?, at("end")?)),
        "circle" | "arc" => Some(Curve::Round(at("center")?, value.get("radius")?.as_f64()?)),
        _ => None,
    }
}

/// A plane or cylinder face, from the `kind` and `surface` that [`Shape::surfaces`] gives.
fn read(kind: &str, surface: &Value) -> Option<Face> {
    let origin = vector(surface.get("origin")?)?;
    match kind {
        "plane" => Some(Face::Plane {
            origin,
            normal: unit(field(surface, "normal")?)?,
            corners: None,
        }),
        "cylinder" => Some(Face::Cylinder {
            origin,
            axis: unit(field(surface, "axis")?)?,
            radius: surface.get("radius")?.as_f64()?,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: Vector = [0.0, 0.0, 1.0];

    fn plane(origin: Vector, normal: Vector) -> Face {
        Face::Plane {
            origin,
            normal,
            corners: None,
        }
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
            on_plane: true,
            from_face: false,
            made: Vec::new(),
            cornered: Vec::new(),
            turn: None,
            fixed_beside_axis: false,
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
            on_plane: true,
            from_face: false,
            made: Vec::new(),
            cornered: Vec::new(),
            turn: None,
            fixed_beside_axis: false,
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

    /// [`block`] by a step that made its faces, the ones `made` takes by their place.
    fn made_block(made: impl Fn(usize) -> bool) -> Evidence {
        let mut block = block();
        let ends = [([0.0, 4.0], 0), ([0.0, 2.0], 1), ([1.0, 6.0], 2)];
        let mut all = vec![[0.0; 3]];
        for (values, axis) in ends {
            all = all
                .into_iter()
                .flat_map(|corner| {
                    values.map(|value| {
                        let mut corner = corner;
                        corner[axis] = value;
                        corner
                    })
                })
                .collect();
        }
        for (at, face) in block.faces.iter().enumerate() {
            let Face::Plane { origin, normal, .. } = face else {
                continue;
            };
            let on = |corner: &Vector| dot(minus(*corner, *origin), *normal).abs() <= NEAR;
            if made(at) {
                let corners = all.iter().copied().filter(on).collect();
                block.cornered.push((face.clone(), corners));
            }
        }
        block
    }

    #[test]
    fn a_stated_place_needs_a_new_face_along_every_curve() {
        let block = made_block(|_| true);
        assert!(block.fits_apart(&IDENTITY, &IDENTITY));
        // One side of the profile and the planes of two others: enough for `fits`.
        let beside = shift(4.0, 0.0, 0.0);
        assert!(block.fits(&beside));
        assert!(!block.fits_apart(&IDENTITY, &beside));
        // The body held one of the sides before the step.
        assert!(!made_block(|at| at != 3).fits_apart(&IDENTITY, &IDENTITY));
        // A new face on the plane of a side that ends before the side begins.
        let mut short = made_block(|_| true);
        for (_, corners) in &mut short.cornered {
            for corner in corners {
                corner[0] -= 4.0;
            }
        }
        assert!(!short.fits_apart(&IDENTITY, &IDENTITY));
    }

    /// [`disc`] by a step that made its faces, the ones `made` takes by their place, with its
    /// sketch and its axis drawn where `back` puts them.
    fn made_disc(back: &Placement3x4, made: impl Fn(usize) -> bool) -> Evidence {
        let mut disc = disc();
        let (left, right) = ([1.0, 3.0, 0.0], [5.0, 3.0, 0.0]);
        let corners = [vec![left], vec![right], vec![left, right]];
        for (at, (face, corners)) in disc.faces.iter().zip(corners).enumerate() {
            if made(at) {
                disc.cornered.push((face.clone(), corners));
            }
        }
        disc.origin = moved(disc.origin, back);
        disc.normal = turned(disc.normal, back);
        disc.axis = disc
            .axis
            .map(|(origin, along)| (moved(origin, back), turned(along, back)));
        for curve in &mut disc.curves {
            if let Curve::Line(start, end) = curve {
                *start = moved(*start, back);
                *end = moved(*end, back);
            }
        }
        disc
    }

    #[test]
    fn a_stated_place_of_a_revolve_carries_its_axis() {
        // Drawn a quarter turn away and beside.
        let drawn = [
            [0.0, -1.0, 0.0, 7.0],
            [1.0, 0.0, 0.0, 2.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let back = crate::placement::inverse(&drawn);
        let disc = made_disc(&back, |_| true);
        assert!(disc.fits_apart(&IDENTITY, &drawn));
        // The step's own component can have moved as well: it states no other point.
        assert!(disc.fits_apart(&shift(1.0, 0.0, 0.0), &drawn));
        assert!(!disc.fits_apart(&IDENTITY, &IDENTITY));
        // With the axis left where the faces are, it would have to be moved off them.
        let mut left_behind = made_disc(&back, |_| true);
        left_behind.axis = Some(([0.0; 3], [1.0, 0.0, 0.0]));
        assert!(!left_behind.fits_apart(&IDENTITY, &drawn));
    }

    #[test]
    fn a_stated_place_of_a_revolve_needs_a_new_face_for_every_line() {
        for missing in 0..3 {
            let disc = made_disc(&IDENTITY, |at| at != missing);
            assert!(!disc.fits_apart(&IDENTITY, &IDENTITY), "{missing}");
        }
        let whole = || made_disc(&IDENTITY, |_| true);
        assert!(whole().fits_apart(&IDENTITY, &IDENTITY));
        // Slid along its axis, one end leaves its face.
        assert!(!whole().fits_apart(&IDENTITY, &shift(1.0, 0.0, 0.0)));
        // A slanted line makes a cone, which nothing here proves.
        let mut slanted = whole();
        slanted
            .curves
            .push(Curve::Line([1.0, 1.0, 0.0], [2.0, 2.0, 0.0]));
        assert!(!slanted.fits_apart(&IDENTITY, &IDENTITY));
    }

    #[test]
    fn a_stated_place_of_a_part_turn_needs_its_first_and_last_face() {
        // A quarter turn of the disc: from y toward z about x.
        let quarter = |turn: f64, side: f64| {
            let mut disc = made_disc(&IDENTITY, |_| true);
            disc.full_turn = false;
            disc.turn = Some(turn);
            let first = [1.0, 5.0].map(|x| [[x, 0.0, 0.0], [x, 3.0 * side, 0.0]]);
            let last = [1.0, 5.0].map(|x| [[x, 0.0, 0.0], [x, 0.0, 3.0]]);
            disc.cornered.push((plane([0.0; 3], UP), first.concat()));
            disc.cornered
                .push((plane([0.0; 3], [0.0, 1.0, 0.0]), last.concat()));
            disc
        };
        let angle = std::f64::consts::FRAC_PI_2;
        assert!(quarter(angle, 1.0).fits_apart(&IDENTITY, &IDENTITY));
        // The other way round, as about the reversed axis.
        assert!(!quarter(-angle, 1.0).fits_apart(&IDENTITY, &IDENTITY));
        // A face on the plane, but on the other side of the axis.
        assert!(!quarter(angle, -1.0).fits_apart(&IDENTITY, &IDENTITY));
        // Turned over about a line square to the axis, the profile covers itself.
        let over = [
            [-1.0, 0.0, 0.0, 6.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
        ];
        assert!(!quarter(angle, 1.0).fits_apart(&IDENTITY, &over));
        for missing in [3, 4] {
            let mut disc = quarter(angle, 1.0);
            disc.cornered.remove(missing);
            assert!(!disc.fits_apart(&IDENTITY, &IDENTITY), "{missing}");
        }
        let mut unread = quarter(angle, 1.0);
        unread.turn = None;
        assert!(!unread.fits_apart(&IDENTITY, &IDENTITY));
    }

    #[test]
    fn a_stated_place_gives_way_to_another_that_fits_today() {
        use super::super::picked_place::proven;
        let block = made_block(|_| true);
        // The profile covers the block turned by half a turn about its middle, too.
        let half = [
            [-1.0, 0.0, 0.0, 4.0],
            [0.0, -1.0, 0.0, 2.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        assert_eq!(proven(&block, &half, None, &[]), Some((IDENTITY, half)));
        assert_eq!(proven(&block, &half, None, &[IDENTITY]), None);
        let away = shift(6.3, 0.0, 0.0);
        assert_eq!(
            proven(&block, &half, None, &[half, away]),
            Some((IDENTITY, half))
        );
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
            on_plane: true,
            from_face: false,
            made: Vec::new(),
            cornered: Vec::new(),
            turn: None,
            fixed_beside_axis: false,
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

    /// `evidence` for a step that made the faces of its body `made` takes, by their place.
    fn making(mut evidence: Evidence, made: impl Fn(usize) -> bool) -> Evidence {
        evidence.made = evidence
            .faces
            .iter()
            .enumerate()
            .filter(|(at, _)| made(*at))
            .map(|(_, face)| face.clone())
            .collect();
        evidence
    }

    fn all_made(evidence: Evidence) -> Evidence {
        making(evidence, |_| true)
    }

    /// `evidence` with the faces of its body moved by `by`.
    fn body_moved(mut evidence: Evidence, by: &Placement3x4) -> Evidence {
        for face in &mut evidence.faces {
            let (Face::Plane { origin, .. } | Face::Cylinder { origin, .. }) = face;
            *origin = moved(*origin, by);
        }
        evidence
    }

    #[test]
    fn a_sketch_lies_where_the_faces_its_step_made_show() {
        let away = shift(6.3, 0.0, 0.0);
        assert_eq!(all_made(block()).drawn(&away), Drawn::Unmoved);
        // The faces lie where the movement puts the curves.
        let current = all_made(body_moved(block(), &away));
        assert_eq!(current.drawn(&away), Drawn::Moved);
        assert_eq!(current.drawn(&shift(1.0, 0.0, 0.0)), Drawn::Unknown);
        // The top of the block is 5 above the sketch: both places fit.
        assert_eq!(
            all_made(block()).drawn(&shift(0.0, 0.0, 5.0)),
            Drawn::PerhapsMoved
        );
        // Faces that were there before don't show for certain that the sketch moved.
        let old = making(body_moved(block(), &away), |_| false);
        assert_eq!(old.drawn(&away), Drawn::PerhapsMoved);
    }

    #[test]
    fn a_face_in_line_with_a_side_shows_nothing_beside_it() {
        // `block` with the two sides through its corner at the origin of the plane standing from
        // `from` to `to` along their lines.
        let sides = |from: f64, to: f64| {
            let mut evidence = all_made(block());
            evidence.made.truncate(3);
            evidence.made.remove(1);
            evidence.made.push(plane([0.0; 3], [-1.0, 0.0, 0.0]));
            for (at, along) in [(1, [1.0, 0.0, 0.0]), (2, [0.0, 1.0, 0.0])] {
                let ends = [from, to].map(|at| along.map(|part: f64| part * at));
                if let Face::Plane { corners, .. } = &mut evidence.made[at] {
                    *corners = Some(ends.to_vec());
                }
            }
            evidence
        };
        let away = shift(6.3, 0.0, 0.0);
        assert_eq!(sides(0.0, 2.0).drawn(&away), Drawn::Unmoved);
        // A part of the line is enough, and the face can be longer.
        assert_eq!(sides(1.0, 1.5).drawn(&away), Drawn::Unmoved);
        assert_eq!(sides(-3.0, 9.0).drawn(&away), Drawn::Unmoved);
        // In the same planes, but past the lines or only touching their ends.
        assert_eq!(sides(5.0, 7.0).drawn(&away), Drawn::Unknown);
        assert_eq!(sides(-2.0, 0.0).drawn(&away), Drawn::Unknown);
    }

    #[test]
    fn a_missing_start_face_does_not_rule_out_the_moved_place() {
        // A plate from z = -2 to z = 3 with a pocket cut 5 down from a sketch the movement
        // puts at z = 5: the floor of the pocket is at z = 0, and no face at z = 5.
        let mut pocket = block();
        let down = shift(0.0, 0.0, -1.0);
        pocket.origin = moved(pocket.origin, &down);
        for curve in &mut pocket.curves {
            if let Curve::Line(start, end) = curve {
                *start = moved(*start, &down);
                *end = moved(*end, &down);
            }
        }
        pocket.faces = vec![
            plane([0.0, 0.0, 0.0], UP),
            plane([0.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            plane([4.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
            plane([0.0, 2.0, 0.0], [0.0, -1.0, 0.0]),
            plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            plane([0.0, 0.0, -2.0], [0.0, 0.0, -1.0]),
            plane([0.0, 0.0, 3.0], UP),
        ];
        let pocket = making(pocket, |at| at < 5);
        assert!(pocket.made_at(&IDENTITY));
        assert_eq!(pocket.drawn(&shift(0.0, 0.0, 5.0)), Drawn::PerhapsMoved);
        // Moved off the sides as well, the moved place is ruled out.
        assert_eq!(pocket.drawn(&shift(6.3, 0.0, 5.0)), Drawn::Unmoved);
    }

    #[test]
    fn a_sketch_is_not_placed_by_faces_its_step_did_not_make() {
        let away = shift(6.3, 0.0, 0.0);
        assert_eq!(making(block(), |_| false).drawn(&away), Drawn::Unknown);
        // Only one direction of the sides is new.
        assert_eq!(
            making(block(), |at| matches!(at, 0 | 2 | 4)).drawn(&away),
            Drawn::Unknown
        );
        // A pocket starts on a face that was there before.
        assert_eq!(making(block(), |at| at > 0).drawn(&away), Drawn::Unmoved);
        // A step that starts away from its sketch leaves no face on its plane.
        let mut offset = block();
        offset.on_plane = false;
        assert_eq!(all_made(offset).drawn(&away), Drawn::Unknown);
    }

    #[test]
    fn an_extrude_from_a_face_is_placed_by_its_sides_alone() {
        // The block is a pocket cut from a face at height 6 down to height 1, and its sketch lies
        // at height -20, where the body has no face.
        let pocket = || {
            let mut pocket = block();
            let down = shift(0.0, 0.0, -21.0);
            pocket.origin = moved(pocket.origin, &down);
            for curve in &mut pocket.curves {
                if let Curve::Line(start, end) = curve {
                    *start = moved(*start, &down);
                    *end = moved(*end, &down);
                }
            }
            pocket.on_plane = false;
            pocket.from_face = true;
            pocket
        };
        let away = shift(6.3, 0.0, 5.0);
        // The face it starts at was there before.
        assert_eq!(making(pocket(), |at| at != 1).drawn(&away), Drawn::Unmoved);
        // Moved along its normal, the sketch gives the same pocket.
        let sunk = shift(0.0, 0.0, 5.0);
        assert_eq!(all_made(pocket()).drawn(&sunk), Drawn::Unknown);
        // Sides that were there before, or new ones in one direction, show nothing.
        assert_eq!(making(pocket(), |_| false).drawn(&away), Drawn::Unknown);
        assert_eq!(
            making(pocket(), |at| matches!(at, 0 | 2 | 4)).drawn(&away),
            Drawn::Unknown
        );
        // Sides at the moved place only show that place, and sides at neither show nothing.
        let current = all_made(body_moved(pocket(), &away));
        assert_eq!(current.drawn(&away), Drawn::Moved);
        assert_eq!(current.drawn(&shift(1.0, 0.0, 0.0)), Drawn::Unknown);
        // The sides of an earlier step still stand at the sketch's own coordinates.
        let mut later = body_moved(pocket(), &away);
        let made = later.faces.len();
        later.faces.extend(pocket().faces);
        let later = making(later, |at| at < made);
        assert_eq!(later.drawn(&away), Drawn::Moved);
        // The movement turns the sketch over as well.
        let turned_over = [
            [1.0, 0.0, 0.0, 0.5],
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
        ];
        assert_eq!(all_made(pocket()).drawn(&turned_over), Drawn::Unmoved);
        let mut current = pocket();
        for face in &mut current.faces {
            if let Face::Plane { origin, normal, .. } = face {
                *origin = moved(*origin, &turned_over);
                *normal = turned(*normal, &turned_over);
            }
        }
        assert_eq!(all_made(current).drawn(&turned_over), Drawn::Moved);
        // Without a start at a face, nothing says that the height does not matter.
        let mut elsewhere = pocket();
        elsewhere.from_face = false;
        assert_eq!(all_made(elsewhere).drawn(&away), Drawn::Unknown);
    }

    #[test]
    fn only_an_extrude_along_its_normal_from_a_face_leaves_its_height_open() {
        let extrude = |origin: &str, direction: &str, start: &str| {
            serde_json::json!({"origin": {"kind": origin}, "direction": {"kind": direction},
                "span": {"kind": "between", "start": {"kind": start}}})
        };
        assert!(starts_at_face(&extrude(
            "faces",
            "profile_normal",
            "at_origin"
        )));
        for (origin, direction, start) in [
            ("profile_plane", "profile_normal", "at_origin"),
            ("offset", "profile_normal", "at_origin"),
            ("plane", "profile_normal", "at_origin"),
            ("faces", "along", "at_origin"),
            ("faces", "profile_normal", "amount"),
        ] {
            assert!(!starts_at_face(&extrude(origin, direction, start)));
        }
        // The sides of a tapered extrude, or of an offset profile, are not along the sketch.
        for key in ["draft", "fit"] {
            let mut inclined = extrude("faces", "profile_normal", "at_origin");
            inclined[key] = Value::Null;
            assert!(starts_at_face(&inclined));
            inclined[key] = serde_json::json!({});
            assert!(!starts_at_face(&inclined));
        }
        // A direction that is not stated can be any.
        let mut unstated = extrude("faces", "profile_normal", "at_origin");
        unstated.as_object_mut().unwrap().remove("direction");
        assert!(!starts_at_face(&unstated));
    }

    #[test]
    fn a_revolve_lies_about_its_axis_where_it_was_drawn() {
        let away = shift(6.3, 0.0, 0.0);
        assert_eq!(all_made(disc()).drawn(&away), Drawn::Unmoved);
        assert_eq!(disc().drawn(&away), Drawn::Unknown);
        // Turned about its own axis, the profile gives the same disc.
        let quarter = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
        ];
        assert_eq!(all_made(disc()).drawn(&quarter), Drawn::PerhapsMoved);
        // A part turn that lacks only its start face there is not ruled out.
        let mut part_turn = disc();
        part_turn.full_turn = false;
        part_turn.faces.push(plane([0.0; 3], UP));
        let part_turn = all_made(part_turn);
        assert!(part_turn.made_at(&IDENTITY));
        assert_eq!(part_turn.drawn(&quarter), Drawn::PerhapsMoved);
        assert_eq!(part_turn.drawn(&away), Drawn::Unmoved);
    }
}
