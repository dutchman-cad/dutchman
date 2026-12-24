//! SolidCraft's one-step boxes and cylinders, as the sketch and extrude the macro builds.

use serde_json::{json, Value};

pub(crate) type Vector = [f64; 3];

/// How far a saved turn may be from a rotation.
const ROTATION: f64 = 1e-9;

pub(crate) fn add(a: Vector, b: Vector, by: f64) -> Vector {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    [a0 + b0 * by, a1 + b1 * by, a2 + b2 * by]
}

pub(crate) fn dot(a: Vector, b: Vector) -> f64 {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    a0 * b0 + a1 * b1 + a2 * b2
}

fn cross(a: Vector, b: Vector) -> Vector {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    [a1 * b2 - a2 * b1, a2 * b0 - a0 * b2, a0 * b1 - a1 * b0]
}

pub(crate) fn point(value: Option<&Value>) -> Option<Vector> {
    match value?.as_array()?.as_slice() {
        [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
        _ => None,
    }
}

/// An evaluated length of `row`, in millimeters, that is not zero.
fn length(row: &Value, key: &str) -> Result<f64, String> {
    row.get(key)
        .and_then(Value::as_str)
        .and_then(|text| text.strip_suffix(" mm")?.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value != 0.0)
        .ok_or_else(|| format!("its {key} is missing or zero"))
}

/// The axes a box is built along: the model's, or those of its saved turn.
pub(crate) fn axes(turn: Option<&Value>) -> Result<[Vector; 3], String> {
    let Some(turn) = turn.filter(|turn| !turn.is_null()) else {
        return Ok([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    };
    let refused = || "its turn is not a rotation".to_owned();
    // Each row is the image of one model axis, and the last is a translation.
    let row = |index: usize| {
        let row = turn.get(index)?;
        Some([
            row.get(0)?.as_f64()?,
            row.get(1)?.as_f64()?,
            row.get(2)?.as_f64()?,
        ])
    };
    let [x, y, z, moved] = [row(0), row(1), row(2), row(3)].map(|row| row.ok_or_else(refused));
    let (x, y, z, moved) = (x?, y?, z?, moved?);
    let unit = |a: Vector| (dot(a, a) - 1.0).abs() <= ROTATION;
    let square = |a: Vector, b: Vector| dot(a, b).abs() <= ROTATION;
    if moved.iter().any(|m| m.abs() > ROTATION)
        || !(unit(x) && unit(y) && unit(z))
        || !(square(x, y) && square(y, z) && square(z, x))
        || dot(cross(x, y), z) <= 0.0
    {
        return Err(refused());
    }
    Ok([x, y, z])
}

/// Where a box lies: its lowest corner, its axes, and its size along each.
fn placement(row: &Value) -> Result<(Vector, [Vector; 3], Vector), String> {
    let at = point(row.get("corner")).ok_or("it has no corner")?;
    let sizes = [
        length(row, "length")?,
        length(row, "width")?,
        length(row, "height")?,
    ];
    let centred = row.get("centred").and_then(Value::as_bool) == Some(true);
    let [x, y, z] = axes(row.get("turn"))?;
    // A turn is about the saved point, and a negative size grows the other way from it.
    let mut low = at;
    for (axis, size) in [x, y, z].into_iter().zip(sizes) {
        let start = if centred { -size / 2.0 } else { 0.0 };
        low = add(low, axis, start + size.min(0.0));
    }
    Ok((low, [x, y, z], sizes.map(f64::abs)))
}

/// The plane, sketch, and height of a box: its base rectangle, extruded along its own Z.
fn boxed(row: &Value) -> Result<(Value, Value, f64), String> {
    let (low, [x, y, _], [width, depth, height]) = placement(row)?;
    let line =
        |i: usize| json!({"id": format!("l{}", i + 1), "type": "line", "a": i, "b": (i + 1) % 4});
    let sketch = json!({
        "points": [{"pos": [0.0, 0.0]}, {"pos": [width, 0.0]}, {"pos": [width, depth]},
            {"pos": [0.0, depth]}],
        "curves": [line(0), line(1), line(2), line(3)],
        "constraints": [
            {"type": "horizontal", "l": 0}, {"type": "vertical", "l": 1},
            {"type": "horizontal", "l": 2}, {"type": "vertical", "l": 3},
            {"type": "length", "l": 0, "value": width},
            {"type": "length", "l": 1, "value": depth}]});
    Ok((custom(low, x, y), sketch, height))
}

/// Where a cylinder stands: its base, the unit direction it rises in, its radius and height.
fn standing(row: &Value) -> Result<(Vector, Vector, f64, f64), String> {
    let base = point(row.get("base")).ok_or("it has no base")?;
    let axis = match row.get("axis") {
        None => [0.0, 0.0, 1.0],
        axis => point(axis).ok_or("it has no axis")?,
    };
    let axis = unit(axis).ok_or("its axis has no direction")?;
    let radius = length(row, "radius")?;
    if radius < 0.0 {
        return Err("its radius is negative".to_owned());
    }
    let height = length(row, "height")?;
    // A negative height stands the cylinder the other way from its base.
    let up = axis.map(|a| a * height.signum());
    Ok((base, up, radius, height.abs()))
}

/// The plane, sketch, and height of a cylinder: its base circle, extruded along its axis.
fn round(row: &Value) -> Result<(Value, Value, f64), String> {
    let (base, up, radius, height) = standing(row)?;
    let sketch = json!({
        "points": [{"pos": [0.0, 0.0]}],
        "curves": [{"id": "c1", "type": "circle", "c": 0, "r": radius}],
        "constraints": [{"type": "diameter", "c": 0, "value": radius * 2.0}]});
    Ok((facing(base, up), sketch, height))
}

/// `value` at length one, when it has a direction.
pub(crate) fn unit(value: Vector) -> Option<Vector> {
    let size = dot(value, value).sqrt();
    (size.is_finite() && size > 1e-9).then(|| value.map(|a| a / size))
}

/// A custom plane at `origin` whose normal is the unit vector `normal`.
pub(crate) fn facing(origin: Vector, normal: Vector) -> Value {
    let [_, along_y, _] = normal;
    let aside = if along_y.abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let x = cross(aside, normal);
    let size = dot(x, x).sqrt();
    let x = x.map(|a| a / size);
    custom(origin, x, cross(normal, x))
}

/// The flat face of a box or cylinder row that faces `outward`, a unit vector.
pub(crate) struct Face {
    /// The face as SolidCraft names it after the feature.
    pub(crate) name: String,
    /// The point asked about, taken along `outward` into the face's plane.
    pub(crate) foot: Vector,
    /// Whether `foot` is on the face, and not beside it.
    pub(crate) holds: bool,
}

/// How far (mm) off a face a point may be and still count as on it.
const ON_FACE: f64 = 1e-6;

/// The face of `row` that faces `outward`, asked about `at`. `None` when it has none.
pub(crate) fn face(row: &Value, outward: Vector, at: Vector) -> Option<Face> {
    let same = |normal: Vector| dot(normal, outward) > 1.0 - ROTATION;
    let onto = |on_plane: Vector| add(at, outward, dot(add(on_plane, at, -1.0), outward));
    if row.get("type").and_then(Value::as_str) == Some("box") {
        let (low, axes, sizes) = placement(row).ok()?;
        for (index, (axis, size)) in axes.into_iter().zip(sizes).enumerate() {
            for (sign, offset, letter) in [(-1.0, 0.0, '-'), (1.0, size, '+')] {
                if !same(axis.map(|a| a * sign)) {
                    continue;
                }
                let foot = onto(add(low, axis, offset));
                let from_low = add(foot, low, -1.0);
                let holds = axes
                    .into_iter()
                    .zip(sizes)
                    .enumerate()
                    .filter(|(other, _)| *other != index)
                    .all(|(_, (axis, size))| {
                        let along = dot(from_low, axis);
                        along >= -ON_FACE && along <= size + ON_FACE
                    });
                let axis_name = ['x', 'y', 'z'].get(index)?;
                let name = format!("{letter}{axis_name}");
                return Some(Face { name, foot, holds });
            }
        }
        return None;
    }
    let (base, up, radius, height) = standing(row).ok()?;
    // Its top is the end its saved axis points to, whatever the sign of its height.
    let axis = point(row.get("axis"))
        .and_then(unit)
        .unwrap_or([0.0, 0.0, 1.0]);
    let (name, sign) = if same(axis) {
        ("top", 1.0)
    } else if same(axis.map(|a| -a)) {
        ("bottom", -1.0)
    } else {
        return None;
    };
    let far = add(base, up, height);
    let end = if dot(add(far, base, -1.0), axis) * sign > 0.0 {
        far
    } else {
        base
    };
    let foot = onto(end);
    let from_end = add(foot, end, -1.0);
    let holds = dot(from_end, from_end).sqrt() <= radius + ON_FACE;
    Some(Face {
        name: name.to_owned(),
        foot,
        holds,
    })
}

fn custom(origin: Vector, x: Vector, y: Vector) -> Value {
    json!({"type": "custom", "plane": {"origin": origin, "x_dir": x, "y_dir": y}})
}

/// An evaluated box or cylinder row as a sketch row, with `id` and `label`, and the extrude of
/// it, which keeps the row's own id and name so that later steps and the report still find it.
pub(crate) fn split(row: &Value, id: u64, label: &str) -> Result<[Value; 2], String> {
    let (plane, sketch, height) = match row.get("type").and_then(Value::as_str) {
        Some("box") => boxed(row)?,
        _ => round(row)?,
    };
    let mut extrude = row.clone();
    let fields = extrude.as_object_mut().ok_or("it is not a feature")?;
    for key in [
        "corner",
        "length",
        "width",
        "height",
        "centred",
        "turn",
        "base",
        "axis",
        "radius",
        "references",
    ] {
        fields.remove(key);
    }
    let operation = fields
        .get("operation")
        .cloned()
        .unwrap_or_else(|| Value::from("new_body"));
    fields.insert("type".into(), "extrude".into());
    fields.insert("operation".into(), operation);
    fields.insert("sketch".into(), id.into());
    fields.insert("profiles".into(), json!({"type": "all"}));
    fields.insert(
        "extent".into(),
        json!({"distance": format!("{height} mm"), "direction": "positive"}),
    );
    let sketch = json!({"id": id, "name": label, "type": "sketch", "plane": plane,
        "sketch": sketch});
    Ok([sketch, extrude])
}
