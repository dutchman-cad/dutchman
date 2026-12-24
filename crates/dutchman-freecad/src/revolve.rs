//! Which way a revolve turns. SolidCraft turns a positive angle toward the sketch normal,
//! whatever the sign of the axis; FreeCAD follows the right-hand rule about the axis. So the
//! axis of a one-sided partial revolve is pointed to make the two agree.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{json, Value};

/// How close to the axis (mm) a point counts as on it.
const ON_AXIS: f64 = 1e-6;

/// Turns the axis of a revolve into a line, and points a one-sided partial revolve's axis so
/// that its right-hand rotation turns as SolidCraft does. The angle keeps its sign. `false`
/// when the selected profile does not show on which side of the axis it lies, which leaves the
/// direction as it was.
pub(crate) fn aim(
    row: &mut Value,
    sketches: &HashMap<u64, Value>,
    values: &BTreeMap<String, String>,
) -> Result<bool, String> {
    let unsupported = || "revolves about this kind of axis are not supported yet".to_owned();
    let sketch = |id: Option<&Value>| {
        id.and_then(Value::as_u64)
            .and_then(|id| sketches.get(&id))
            .ok_or_else(|| "its sketch is missing".to_owned())
    };
    let axis = row.get("axis").ok_or_else(unsupported)?;
    let kind = axis.get("type").and_then(Value::as_str);
    // An edge or face of the model, which the macro finds and points (`places.py`).
    if kind == Some("model") {
        return Ok(true);
    }
    let partial = row.get("symmetric").and_then(Value::as_bool) != Some(true)
        && !full_turn(row.get("angle"), values);
    // A line about a full or symmetric turn needs nothing.
    if kind == Some("line") && !partial {
        return Ok(true);
    }
    let profile = sketch(row.get("sketch"))?;
    let frame = Frame::of(profile.get("plane").ok_or_else(unsupported)?)?;
    let named = |key: &str| {
        axis.get(key)
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase)
    };
    let (origin, dir) = match kind {
        Some("line") => (
            vector(axis.get("origin")).ok_or_else(unsupported)?,
            vector(axis.get("dir")).ok_or_else(unsupported)?,
        ),
        Some("world") => (
            [0.0; 3],
            match named("axis").as_deref() {
                Some("x") => [1.0, 0.0, 0.0],
                Some("y") => [0.0, 1.0, 0.0],
                Some("z") => [0.0, 0.0, 1.0],
                _ => return Err(unsupported()),
            },
        ),
        Some("sketch_axis") => (
            frame.origin,
            match named("axis").as_deref() {
                Some("x") => frame.x,
                Some("y") => frame.y,
                _ => return Err(unsupported()),
            },
        ),
        Some("sketch_line") => {
            let owner = match axis.get("sketch") {
                Some(id) if !id.is_null() => sketch(Some(id))?,
                _ => profile,
            };
            sketch_line(owner, axis.get("curve"))
                .ok_or("its axis line is not a straight line of a sketch")?
        }
        _ => return Err(unsupported()),
    };
    let length = dot(dir, dir).sqrt();
    if length < 1e-9 {
        return Err("its axis has no direction".to_owned());
    }
    let side = if partial {
        let data = profile.get("sketch").ok_or("its sketch is empty")?;
        let normal = cross(frame.x, frame.y);
        let (mut low, mut high) = (0.0_f64, 0.0_f64);
        for (u, v) in selected(data, row.get("profiles")) {
            // Positive where the right-hand rotation starts toward the normal.
            let side = dot(cross(dir, minus(frame.world(u, v), origin)), normal) / length;
            low = low.min(side);
            high = high.max(side);
        }
        match (low < -ON_AXIS, high > ON_AXIS) {
            (false, true) => Some(false),
            (true, false) => Some(true),
            _ => None,
        }
    } else {
        Some(false)
    };
    let flip = side == Some(true);
    if flip || kind != Some("line") {
        let dir = if flip { minus([0.0; 3], dir) } else { dir };
        if let Some(fields) = row.as_object_mut() {
            fields.insert(
                "axis".to_owned(),
                json!({"type": "line", "origin": origin, "dir": dir}),
            );
        }
    }
    Ok(side.is_some())
}

/// Whether the angle is a whole turn: `360 deg`, or a parameter that is, maybe negated.
fn full_turn(angle: Option<&Value>, values: &BTreeMap<String, String>) -> bool {
    let Some(mut text) = angle.and_then(Value::as_str) else {
        return false;
    };
    // A parameter may name another; the bound ends a cycle.
    for _ in 0..8 {
        let bare = text
            .trim()
            .trim_start_matches(['-', '('])
            .trim_end_matches(')');
        match values.get(bare) {
            Some(value) => text = value,
            None => {
                return bare
                    .strip_suffix(" deg")
                    .and_then(|degrees| degrees.parse::<f64>().ok())
                    .is_some_and(|degrees| (degrees.abs() - 360.0).abs() < 1e-6)
            }
        }
    }
    false
}

/// A line of a sketch as an origin and a direction in model space.
fn sketch_line(sketch: &Value, id: Option<&Value>) -> Option<(Vector, Vector)> {
    let frame = Frame::of(sketch.get("plane")?).ok()?;
    let data = sketch.get("sketch")?;
    let line = data
        .get("curves")?
        .as_array()?
        .iter()
        .find(|curve| curve.get("id") == id)
        .filter(|curve| curve.get("type").and_then(Value::as_str) == Some("line"))?;
    let end = |key: &str| {
        let index = usize::try_from(line.get(key)?.as_u64()?).ok()?;
        let (u, v) = pair(data.get("points")?.get(index)?.get("pos")?)?;
        Some(frame.world(u, v))
    };
    let start = end("a")?;
    Some((start, minus(end("b")?, start)))
}

fn pair(value: &Value) -> Option<(f64, f64)> {
    Some((value.get(0)?.as_f64()?, value.get(1)?.as_f64()?))
}

fn list(value: Option<&Value>) -> &[Value] {
    value
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// Points on the chosen curves (every curve that is not construction, when none are named),
/// in sketch coordinates.
fn selected(data: &Value, profiles: Option<&Value>) -> Vec<(f64, f64)> {
    let kind = profiles.and_then(|p| p.get("type")).and_then(Value::as_str);
    let points: Vec<Option<(f64, f64)>> = list(data.get("points"))
        .iter()
        .map(|p| pair(p.get("pos")?))
        .collect();
    let point = |curve: &Value, key: &str| {
        let index = usize::try_from(curve.get(key)?.as_u64()?).ok()?;
        points.get(index).copied().flatten()
    };
    let mut ids = HashSet::new();
    match kind {
        Some("curves") => {
            for chosen in list(profiles.and_then(|p| p.get("loops"))) {
                ids.extend(
                    list(Some(chosen))
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned),
                );
            }
        }
        Some("whole_boundaries") => {
            for region in list(profiles.and_then(|p| p.get("profiles"))) {
                ids.extend(
                    list(region.get("outer"))
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned),
                );
            }
        }
        _ => {}
    }
    let mut out = Vec::new();
    for curve in list(data.get("curves")) {
        let chosen = if ids.is_empty() {
            curve.get("construction").and_then(Value::as_bool) != Some(true)
        } else {
            curve
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| ids.contains(id))
        };
        if !chosen {
            continue;
        }
        out.extend(["a", "b"].into_iter().filter_map(|key| point(curve, key)));
        let center = point(curve, "c");
        let kind = curve.get("type").and_then(Value::as_str);
        if matches!(kind, Some("circle" | "ellipse")) {
            out.extend(center);
        }
        // The middle of an arc, which may reach away from an axis its ends lie on.
        if let (Some("arc"), Some((cx, cy)), Some((ax, ay)), Some((bx, by))) =
            (kind, center, point(curve, "a"), point(curve, "b"))
        {
            let start = (ay - cy).atan2(ax - cx);
            let mut end = (by - cy).atan2(bx - cx);
            while end <= start {
                end += std::f64::consts::TAU;
            }
            let (sin, cos) = ((start + end) / 2.0).sin_cos();
            let radius = (ax - cx).hypot(ay - cy);
            out.push((cx + radius * cos, cy + radius * sin));
        }
        out.extend(list(curve.get("pts")).iter().filter_map(|i| {
            let index = usize::try_from(i.as_u64()?).ok()?;
            points.get(index).copied().flatten()
        }));
    }
    out
}

type Vector = [f64; 3];

fn minus(a: Vector, b: Vector) -> Vector {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    [a0 - b0, a1 - b1, a2 - b2]
}

fn cross(a: Vector, b: Vector) -> Vector {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    [a1 * b2 - a2 * b1, a2 * b0 - a0 * b2, a0 * b1 - a1 * b0]
}

fn dot(a: Vector, b: Vector) -> f64 {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    a0 * b0 + a1 * b1 + a2 * b2
}

fn vector(value: Option<&Value>) -> Option<Vector> {
    match value?.as_array()?.as_slice() {
        [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
        _ => None,
    }
}

/// A sketch plane in model space.
struct Frame {
    origin: Vector,
    x: Vector,
    y: Vector,
}

impl Frame {
    fn of(plane: &Value) -> Result<Frame, String> {
        let unsupported = || "sketches on this kind of plane are not supported yet".to_owned();
        match plane.get("type").and_then(Value::as_str) {
            Some("origin") => {
                let (x, y) = match plane.get("name").and_then(Value::as_str) {
                    Some("XY") => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                    Some("XZ") => ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
                    Some("YZ") => ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
                    _ => return Err(unsupported()),
                };
                Ok(Frame {
                    origin: [0.0; 3],
                    x,
                    y,
                })
            }
            Some("custom") => {
                let frame = plane.get("plane").ok_or_else(unsupported)?;
                Ok(Frame {
                    origin: vector(frame.get("origin")).ok_or_else(unsupported)?,
                    x: vector(frame.get("x_dir")).ok_or_else(unsupported)?,
                    y: vector(frame.get("y_dir")).ok_or_else(unsupported)?,
                })
            }
            _ => Err(unsupported()),
        }
    }

    fn world(&self, u: f64, v: f64) -> Vector {
        let [o0, o1, o2] = self.origin;
        let [x0, x1, x2] = self.x;
        let [y0, y1, y2] = self.y;
        [
            o0 + x0 * u + y0 * v,
            o1 + x1 * u + y1 * v,
            o2 + x2 * u + y2 * v,
        ]
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::rows::prepared;

    /// A square 2 to 6 mm along the sketch's x (or its mirror image), and a revolve of it
    /// about the sketch's y axis as a model line.
    fn turned(plane: &str, mirrored: bool, along: f64, angle: &str) -> Vec<Value> {
        let (a, b) = if mirrored { (-6, -2) } else { (2, 6) };
        let frame = Frame::of(&json!({"type": "origin", "name": plane})).unwrap();
        let dir = frame.y.map(|c| c * along);
        vec![
            json!({"id": 1, "name": "S", "type": "sketch",
                "plane": {"type": "origin", "name": plane},
                "sketch": {"points": [{"pos": [a, 0]}, {"pos": [b, 0]}, {"pos": [b, 4]}],
                    "curves": [{"id": "l1", "type": "line", "a": 0, "b": 1},
                        {"id": "l2", "type": "line", "a": 1, "b": 2}]}}),
            json!({"id": 2, "name": "R", "type": "revolve", "sketch": 1,
                "convention": "sketch_normal", "profiles": {"type": "all"},
                "axis": {"type": "line", "origin": [0.0, 0.0, 0.0], "dir": dir},
                "angle": angle}),
        ]
    }

    fn direction(rows: &[Value]) -> Vector {
        let out = prepared(rows, &BTreeMap::new()).unwrap();
        vector(out[1]["axis"].get("dir")).unwrap()
    }

    #[test]
    fn a_one_sided_turn_starts_toward_the_sketch_normal() {
        for plane in ["XY", "XZ", "YZ"] {
            let frame = Frame::of(&json!({"type": "origin", "name": plane})).unwrap();
            let normal = cross(frame.x, frame.y);
            for mirrored in [false, true] {
                for along in [1.0, -1.0] {
                    for angle in ["90 deg", "-90 deg"] {
                        let rows = turned(plane, mirrored, along, angle);
                        let dir = direction(&rows);
                        let x = if mirrored { -4.0 } else { 4.0 };
                        let start = dot(cross(dir, frame.world(x, 2.0)), normal);
                        assert!(start > 0.0, "{plane} {mirrored} {along} {angle}");
                        let out = prepared(&rows, &BTreeMap::new()).unwrap();
                        assert_eq!(out[1]["angle"], angle);
                    }
                }
            }
        }
    }

    #[test]
    fn full_and_symmetric_turns_and_other_rows_are_unchanged() {
        // This axis would be flipped for a partial turn.
        let mut rows = turned("XY", false, 1.0, "360 deg");
        assert_eq!(prepared(&rows, &BTreeMap::new()).unwrap(), rows);
        let values = BTreeMap::from([("Turn".to_owned(), "360 deg".to_owned())]);
        rows[1]["angle"] = json!("-Turn");
        assert_eq!(prepared(&rows, &values).unwrap(), rows);
        rows[1]["angle"] = json!("90 deg");
        rows[1]["symmetric"] = json!(true);
        assert_eq!(prepared(&rows, &BTreeMap::new()).unwrap(), rows);
        rows[1]["symmetric"] = json!(false);
        rows[1]["convention"] = Value::Null;
        assert_eq!(prepared(&rows, &BTreeMap::new()).unwrap(), rows);
        // A negated named angle is aimed too, written as its value.
        let values = BTreeMap::from([("Turn".to_owned(), "90 deg".to_owned())]);
        let rows = prepared(&turned("XY", false, 1.0, "-(Turn)"), &values).unwrap();
        assert_eq!(rows[1]["axis"]["dir"], json!([0.0, -1.0, 0.0]));
        assert_eq!(rows[1]["angle"], "-90 deg");
    }

    #[test]
    fn only_the_selected_region_decides_the_side() {
        let mut rows = turned("XY", false, -1.0, "90 deg");
        // A second square across the axis.
        rows[0]["sketch"]["points"] = json!([{"pos": [2, 0]}, {"pos": [6, 0]},
            {"pos": [-6, 0]}, {"pos": [-2, 0]}]);
        rows[0]["sketch"]["curves"] = json!([{"id": "l1", "type": "line", "a": 0, "b": 1},
            {"id": "l2", "type": "line", "a": 2, "b": 3}]);
        for profiles in [
            json!({"type": "curves", "loops": [["l2"]]}),
            json!({"type": "whole_boundaries", "profiles": [{"outer": ["l2"], "holes": []}]}),
        ] {
            rows[1]["profiles"] = profiles;
            assert_eq!(direction(&rows), [0.0, 1.0, 0.0]);
        }
        rows[1]["profiles"] = json!({"type": "curves", "loops": [["l1"]]});
        assert_eq!(direction(&rows), [0.0, -1.0, 0.0]);
        rows[1]["profiles"] = json!({"type": "all"});
        let sketches = HashMap::from([(1, rows[0].clone())]);
        assert_eq!(aim(&mut rows[1], &sketches, &BTreeMap::new()), Ok(false));
    }

    #[test]
    fn an_arc_is_sided_by_its_middle() {
        // A half disk about the axis: both ends and the center lie on it.
        for (ends, along) in [([[0, -2], [0, 2]], -1.0), ([[0, 2], [0, -2]], 1.0)] {
            let mut rows = turned("XY", false, 1.0, "90 deg");
            rows[0]["sketch"] = json!({
                "points": [{"pos": ends[0]}, {"pos": ends[1]}, {"pos": [0, 0]}],
                "curves": [{"id": "a", "type": "arc", "a": 0, "b": 1, "c": 2},
                    {"id": "l", "type": "line", "a": 1, "b": 0}]});
            assert_eq!(direction(&rows), [0.0, along, 0.0]);
        }
    }

    #[test]
    fn a_custom_plane_places_its_profile() {
        let mut rows = turned("XY", false, 1.0, "90 deg");
        // Sketch x is model Z and sketch y is model X, so the normal is model Y.
        rows[0]["plane"] = json!({"type": "custom", "plane":
            {"origin": [0, 0, 5], "x_dir": [0, 0, 1], "y_dir": [1, 0, 0]}});
        rows[1]["axis"] = json!({"type": "line", "origin": [0, 0, 5], "dir": [1, 0, 0]});
        assert_eq!(direction(&rows), [-1.0, 0.0, 0.0]);
    }

    #[test]
    fn a_sketch_line_axis_becomes_a_model_line() {
        for angle in ["90 deg", "360 deg"] {
            let mut rows = turned("XY", false, 1.0, angle);
            rows[0]["sketch"]["points"] = json!([{"pos": [2, 0]}, {"pos": [6, 0]},
                {"pos": [6, 4]}, {"pos": [0, 1]}, {"pos": [0, 3]}]);
            rows[0]["sketch"]["curves"] = json!([{"id": "l1", "type": "line", "a": 0, "b": 1},
                {"id": "axis", "type": "line", "construction": true, "a": 3, "b": 4}]);
            rows[1]["axis"] = json!({"type": "sketch_line", "curve": "axis"});
            let out = prepared(&rows, &BTreeMap::new()).unwrap();
            assert_eq!(out[1]["axis"]["type"], "line");
            assert_eq!(out[1]["axis"]["origin"], json!([0.0, 1.0, 0.0]));
            let along = if angle == "90 deg" { -2.0 } else { 2.0 };
            assert_eq!(out[1]["axis"]["dir"], json!([0.0, along, 0.0]));
            rows[1]["axis"]["curve"] = json!("gone");
            let why = prepared(&rows, &BTreeMap::new()).unwrap_err();
            assert!(why.contains("not a straight line"), "{why}");
        }
    }
}
