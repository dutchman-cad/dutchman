//! Whether the new faces of a body are the walls of a hole.

use serde_json::{Map, Value};

use super::super::json::{kind, payload, vector};
use super::super::sketch::Sketches;
use super::super::states::HoleChange;
use super::unit;

/// How far, in millimeters, a stored wall may lie from the hole's own axis or size.
const DISTANCE: f64 = 1e-4;
/// How far, in radians, a stored wall may turn from the hole's own axis or angle.
const ANGLE: f64 = 1e-6;

/// The walls a hole leaves: coaxial cylinders of its radii and cones of its angles.
struct Walls {
    /// A point on each axis, and its unit direction.
    axes: Vec<([f64; 3], [f64; 3])>,
    bore: f64,
    /// The angle of the bore's wall to its axis, positive where the bore narrows along the
    /// drilling direction. Zero for a cylinder.
    taper: f64,
    /// The radii of the cylindrical recesses at the entry and at the exit.
    recesses: Vec<f64>,
    half_angles: Vec<f64>,
}

/// Refuses unless every new face of the changed body belongs to the hole of `row`, every
/// position of the hole has its bore there, and no body that the states leave out has a wall
/// like it.
pub(super) fn prove(
    row: &Map<String, Value>,
    change: &HoleChange,
    sketches: &Sketches<'_>,
) -> Result<(), String> {
    let walls = Walls::of(row, sketches)?;
    let bored = |axis: &([f64; 3], [f64; 3])| {
        change
            .new_faces
            .iter()
            .any(|face| walls.is_bore(face, axis))
    };
    if !walls.axes.iter().all(bored)
        || !change
            .new_faces
            .iter()
            .all(|face| walls.has(face) || walls.floor(face))
    {
        return Err("the new faces of the one stored body that changed are not cylinders and cones of the hole's size on its axis".into());
    }
    if change.omitted_faces.iter().any(|face| walls.has(face)) {
        return Err(
            "a body that its stored states leave out has a wall of the hole's size on its axis too"
                .into(),
        );
    }
    Ok(())
}

impl Walls {
    fn of(row: &Map<String, Value>, sketches: &Sketches<'_>) -> Result<Self, String> {
        const UNKNOWN: &str =
            "the hole's size is not known, so its walls can't be compared with the stored states";
        let taper = match row.get("taper_angle") {
            None => 0.0,
            Some(angle) => angle
                .as_f64()
                .filter(|angle| angle.abs() < std::f64::consts::FRAC_PI_2 - ANGLE)
                .ok_or(UNKNOWN)?,
        };
        let shape = row.get("shape").ok_or(UNKNOWN)?;
        let bore = shape
            .get("diameter")
            .and_then(Value::as_f64)
            .filter(|diameter| diameter.is_finite() && *diameter > 0.0)
            .ok_or(UNKNOWN)?
            / 2.0;
        let form = shape
            .pointer("/construction/value/kind")
            .unwrap_or(&Value::Null);
        let number = |key: &str| form.get(key).and_then(Value::as_f64);
        let head = (kind(form) == Some("counterbore"))
            .then(|| number("diameter"))
            .flatten()
            .map(|diameter| diameter / 2.0);
        let entry = matches!(kind(form), Some("countersink" | "chamfer"))
            .then(|| number("angle"))
            .flatten();
        let tip = row
            .get("bottom")
            .and_then(|bottom| bottom.get("included_angle"))
            .and_then(Value::as_f64);
        let exit = shape.get("exit_kind").filter(|exit| !exit.is_null());
        let (exit_recess, exit_half) = match exit {
            Some(exit) => exit_wall(exit, bore, taper).ok_or(UNKNOWN)?,
            None => (None, None),
        };
        // An axis alone does not say where the bore has its diameter.
        let placed_on_axis = row
            .get("placements")
            .and_then(Value::as_array)
            .is_some_and(|places| places.iter().any(|place| kind(place) == Some("axis")));
        if taper.abs() > ANGLE && placed_on_axis {
            return Err("the tapered hole is placed on an axis, so the plane of its diameter is not known and its walls can't be compared with the stored states".into());
        }
        let axes = axes(row, sketches).ok_or(
            "the hole's axis is not known, so its walls can't be compared with the stored states",
        )?;
        Ok(Self {
            axes,
            bore,
            taper,
            recesses: head.into_iter().chain(exit_recess).collect(),
            half_angles: entry
                .into_iter()
                .chain(tip)
                .map(|a| a / 2.0)
                .chain(exit_half)
                .collect(),
        })
    }

    /// Whether `face` is one of the hole's cylinders or cones.
    fn has(&self, face: &Value) -> bool {
        self.axes.iter().any(|axis| {
            self.is_bore(face, axis)
                || cylinder(face, axis, &self.recesses)
                || self.cone(face, axis)
        })
    }

    /// Whether `face` is the bore on `axis`: a cylinder of its radius, or for a tapered bore
    /// the cone that has this radius at the hole's own position and leans the stated way.
    fn is_bore(&self, face: &Value, axis: &([f64; 3], [f64; 3])) -> bool {
        if self.taper.abs() <= ANGLE {
            return cylinder(face, axis, &[self.bore]);
        }
        let number = |key: &str| face.get(key).and_then(Value::as_f64);
        let wall = || -> Option<(f64, f64)> {
            let own = face.get("axis").and_then(vector).and_then(unit)?;
            let origin = face.get("origin").and_then(vector)?;
            let half_angle = number("half_angle")?;
            let (point, direction) = axis;
            let away: [f64; 3] = std::array::from_fn(|i| {
                point.get(i).copied().unwrap_or(0.0) - origin.get(i).copied().unwrap_or(0.0)
            });
            // The radius of a cone grows by the tangent of its half angle along its own axis.
            let radius = number("radius")? + dot(away, own) * half_angle.tan();
            let narrows = -half_angle * dot(own, *direction).signum();
            Some((radius, narrows))
        };
        kind(face) == Some("cone")
            && coaxial(face, axis)
            && number("ratio").is_none_or(|ratio| (ratio - 1.0).abs() <= ANGLE)
            && wall().is_some_and(|(radius, narrows)| {
                (radius - self.bore).abs() <= DISTANCE && (narrows - self.taper).abs() <= ANGLE
            })
    }

    fn cone(&self, face: &Value, axis: &([f64; 3], [f64; 3])) -> bool {
        let number = |key: &str| face.get(key).and_then(Value::as_f64);
        kind(face) == Some("cone")
            && coaxial(face, axis)
            && number("ratio").is_none_or(|ratio| (ratio - 1.0).abs() <= ANGLE)
            && number("half_angle").is_some_and(|found| {
                self.half_angles
                    .iter()
                    .any(|angle| (found.abs() - angle).abs() <= ANGLE)
            })
    }

    /// The flat bottom of the hole or of its counterbore, square to the axis.
    fn floor(&self, face: &Value) -> bool {
        let Some(normal) = face.get("normal").and_then(vector).and_then(unit) else {
            return false;
        };
        kind(face) == Some("plane")
            && self
                .axes
                .iter()
                .any(|(_, axis)| length(cross(normal, *axis)) <= ANGLE)
    }
}

/// The wall of a treated exit: the radius of its cylinder, or the angle of its cone to the axis.
/// A cone that states no angle follows from its depth and its widths only on a straight bore.
fn exit_wall(exit: &Value, bore: f64, taper: f64) -> Option<(Option<f64>, Option<f64>)> {
    let number = |key: &str| exit.get(key).and_then(Value::as_f64);
    let radius = number("diameter").map(|diameter| diameter / 2.0);
    match kind(exit)? {
        "counterbore" => Some((Some(radius?), None)),
        "chamfer" | "countersink" => {
            let half = match number("angle") {
                Some(angle) => angle / 2.0,
                None if taper.abs() <= ANGLE => ((radius? - bore) / number("depth")?).atan(),
                None => return None,
            };
            Some((None, Some(half)))
        }
        _ => None,
    }
}

fn cylinder(face: &Value, axis: &([f64; 3], [f64; 3]), radii: &[f64]) -> bool {
    kind(face) == Some("cylinder")
        && coaxial(face, axis)
        && face
            .get("radius")
            .and_then(Value::as_f64)
            .is_some_and(|found| {
                radii
                    .iter()
                    .any(|radius| (found - radius).abs() <= DISTANCE)
            })
}

fn coaxial(face: &Value, (point, direction): &([f64; 3], [f64; 3])) -> bool {
    let axis = face.get("axis").and_then(vector).and_then(unit);
    let origin = face.get("origin").and_then(vector);
    let (Some(axis), Some([x, y, z])) = (axis, origin) else {
        return false;
    };
    let [px, py, pz] = *point;
    length(cross(axis, *direction)) <= ANGLE
        && length(cross([x - px, y - py, z - pz], *direction)) <= DISTANCE
}

fn cross([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> [f64; 3] {
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

fn dot([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> f64 {
    ax * bx + ay * by + az * bz
}

fn length([x, y, z]: [f64; 3]) -> f64 {
    (x * x + y * y + z * z).sqrt()
}

/// The axis of each position. `None` when one of them is not a known point and direction.
fn axes(row: &Map<String, Value>, sketches: &Sketches<'_>) -> Option<Vec<([f64; 3], [f64; 3])>> {
    if let Some(placements) = row.get("placements").and_then(Value::as_array) {
        return placements
            .iter()
            .map(|placement| {
                let (point, direction) = match kind(placement)? {
                    "directed" => ("position", "direction"),
                    "axis" => ("origin", "axis"),
                    _ => return None,
                };
                Some((
                    vector(placement.get(point)?)?,
                    unit(vector(placement.get(direction)?)?)?,
                ))
            })
            .collect();
    }
    // A whole sketch also gives positions by a filter; only picked points are certain.
    let profile = row
        .get("profile")
        .filter(|profile| kind(profile) == Some("sketch_entities"))
        .map(payload)?;
    let direction = match row.get("direction") {
        Some(direction) => vector(direction)?,
        None => sketches.normal(profile.get("sketch")?.as_str()?)?,
    };
    let direction = unit(direction)?;
    profile
        .get("entities")?
        .as_array()?
        .iter()
        .map(|entity| Some((sketches.point_in_model(entity.as_str()?)?, direction)))
        .collect()
}
