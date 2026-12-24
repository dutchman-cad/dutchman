//! SolidCraft's holes placed by position, as the hole at a sketch point the macro builds.

use serde_json::{json, Value};

use crate::ends;
use crate::primitives::{self, add, dot, point, Vector};

/// How near (mm) a start must be to the far side of the finished box to have nothing over it.
const ON_BOUNDS: f64 = 1e-3;

/// What the steps before a hole leave to place it by.
pub(crate) struct Before<'a> {
    /// The boxes and cylinders that added material.
    pub(crate) solids: &'a [Value],
    /// Whether a step other than a hole has taken material away, maybe a face with it.
    pub(crate) cut: bool,
    /// Whether a shell, draft, or offset face has moved faces. The macro then checks where the
    /// hole starts, so a face below the top of the finished box will do.
    pub(crate) hollowed: bool,
    /// The finished shape's box, when there is a finished shape.
    pub(crate) bounds: Option<[Vector; 2]>,
}

/// Where the hole of `row` starts, going in the unit direction `into`.
fn start(row: &Value, into: Vector, before: &Before<'_>) -> Result<Vector, String> {
    let at = point(row.get("at"))
        .or_else(|| point(row.get("position")))
        .ok_or("it has no position")?;
    let seated = ends::seated(row);
    // Taken as given: no run-on above it, and depths counted from it.
    if row.get("from_position").and_then(Value::as_bool) == Some(true) {
        if seated {
            return Err(
                "counterbored or countersunk holes taken from their position are not supported yet"
                    .to_owned(),
            );
        }
        return Ok(at);
    }
    let [low, high] = before.bounds.ok_or(
        "holes placed on a face without a finished shape to check them are not supported yet",
    )?;
    let outward = into.map(|d| -d);
    // How far the box reaches toward where the hole comes from.
    let top: f64 = outward
        .into_iter()
        .zip(low)
        .zip(high)
        .map(|((d, l), h)| (d * l).max(d * h))
        .sum();
    let level = dot(at, outward);
    let named = row
        .pointer("/face_names/0")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty());
    // SolidCraft keeps a picked hole on its face by the face's name, wherever it has gone, and
    // moves a free start in the air on to the first face.
    let at = match named {
        None if level > top => add(at, into, level - top),
        _ => at,
    };
    let found = before.solids.iter().find_map(|solid| {
        let face = primitives::face(solid, outward, at)?;
        let id = solid.get("id").and_then(Value::as_u64)?;
        let meant = match named {
            Some(name) => name == format!("F{id}:{}", face.name),
            None => dot(add(face.foot, at, -1.0), outward).abs() <= ON_BOUNDS,
        };
        (meant && face.holds).then_some(face.foot)
    });
    let shown = found
        .filter(|foot| !before.cut && (before.hollowed || dot(*foot, outward) >= top - ON_BOUNDS));
    // A depth, an end object, and a seat are all measured from the face the hole enters.
    let blind = seated
        || ["depth", "to", "to_ref"]
            .iter()
            .any(|key| row.get(*key).is_some_and(|value| !value.is_null()));
    match shown {
        Some(foot) => Ok(foot),
        // A through hole cuts the same from anywhere in the air before its face, and the
        // comparison in the macro catches one that starts inside the part.
        None if !blind => Ok(found.unwrap_or(at)),
        None => Err(
            "blind holes whose start is not shown to be on a face are not supported yet".to_owned(),
        ),
    }
}

/// An evaluated hole row placed by position as a sketch row, with `id` and `label`, holding one
/// point where the hole starts, and the hole at that point, which keeps the row's own id and name.
pub(crate) fn split(
    row: &Value,
    id: u64,
    label: &str,
    before: &Before<'_>,
) -> Result<[Value; 2], String> {
    match row.pointer("/hole/type").and_then(Value::as_str) {
        Some("simple" | "drilled" | "counterbore" | "countersink") => {}
        Some(other) => return Err(format!("{other} holes are not supported yet")),
        None => return Err("it has no hole type".to_owned()),
    }
    let into = point(row.get("direction"))
        .and_then(primitives::unit)
        .ok_or("it has no direction")?;
    let origin = start(row, into, before)?;
    let mut hole = row.clone();
    let fields = hole.as_object_mut().ok_or("it is not a feature")?;
    // Of a placed hole's face names, only the one of the face it ends at is still needed.
    let to_face = row.pointer("/face_names/1").cloned();
    for key in [
        "position",
        "at",
        "from_position",
        "position_in_component",
        "face_names",
        "clearance",
        "references",
    ] {
        fields.remove(key);
    }
    if let (true, Some(name)) = (row.get("to").is_some(), to_face) {
        fields.insert("face_names".into(), json!([name]));
    }
    fields.insert("direction".into(), json!(into));
    fields.insert("points".into(), json!({"sketch": id, "ids": ["p1"]}));
    // The sketch faces back along the hole, which drills against its normal.
    let sketch = json!({"id": id, "name": label, "type": "sketch",
        "plane": primitives::facing(origin, into.map(|d| -d)),
        "sketch": {"points": [{"id": "p1", "pos": [0.0, 0.0]}], "curves": [],
            "constraints": []}});
    Ok([sketch, hole])
}
