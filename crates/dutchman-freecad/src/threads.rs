//! Saved modeled threads: the groove SolidCraft cuts, as a helix sweep in the Body. This file
//! reads the designation and where the groove starts. The macro reads the face, and draws the
//! section and the sweep.

use serde_json::{json, Value};

use crate::primitives::{add, dot, point, unit, Vector};
use crate::saved::{only, Frame, NEUTRAL};

/// The Python these steps need, after the functions the other steps add.
pub(crate) const PRELUDE: &str = include_str!("threads.py");

/// Marks a row prepared here. Rows from other sources never have it, so their macros keep
/// refusing threads.
pub(crate) const PREPARED: &str = "saved_thread";

/// On a tapped hole's thread: the id of the row that drills the hole for it.
pub(crate) const DRILL: &str = "drill";

/// The settings of a thread that this form covers, or that cannot change its shape.
const USED: &[&str] = &[
    "face",
    "designation",
    "modeled",
    "length",
    "from",
    "offset",
    "clearance",
    "hand",
    "starts",
    "series",
    "series_from_designation",
    "start_on_face",
    "continuous_flanks",
    "cone_tip",
    "steep_flank",
    "old_auto_size",
    "single_face_selection",
    "target_bodies",
];

/// The pitches of the ISO 261 coarse threads, by diameter, in millimeters.
const COARSE: &[(f64, f64)] = &[
    (1.0, 0.25),
    (1.2, 0.25),
    (1.4, 0.3),
    (1.6, 0.35),
    (2.0, 0.4),
    (2.5, 0.45),
    (3.0, 0.5),
    (3.5, 0.6),
    (4.0, 0.7),
    (5.0, 0.8),
    (6.0, 1.0),
    (8.0, 1.25),
    (10.0, 1.5),
    (12.0, 1.75),
    (14.0, 2.0),
    (16.0, 2.0),
    (18.0, 2.5),
    (20.0, 2.5),
    (22.0, 2.5),
    (24.0, 3.0),
    (27.0, 3.0),
    (30.0, 3.5),
    (33.0, 3.5),
    (36.0, 4.0),
    (39.0, 4.0),
    (42.0, 4.5),
    (45.0, 4.5),
    (48.0, 5.0),
    (52.0, 5.0),
    (56.0, 5.5),
    (60.0, 5.5),
    (64.0, 6.0),
    (68.0, 6.0),
];

/// How far a saved axis may be from the vertical and still take the vertical cylinder's frame.
const VERTICAL: f64 = 0.9;

/// Whether `row` is a thread that cuts its groove.
pub(crate) fn modeled(row: &Value) -> bool {
    row.get("type").and_then(Value::as_str) == Some("thread")
        && row.get("modeled").and_then(Value::as_bool) == Some(true)
}

/// Whether the macro for `rows` needs [`PRELUDE`].
pub(crate) fn needed(rows: &[Value]) -> bool {
    rows.iter().any(|row| row.get(PREPARED).is_some())
}

/// A thread's basic size, in millimeters.
#[derive(Debug, PartialEq)]
struct Size {
    major: f64,
    pitch: f64,
    left: bool,
}

fn positive(text: &str) -> Option<f64> {
    text.parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value > 0.0)
}

/// A Unified size in inches: `#10`, `1/4`, `1-1/8`, or `0.25`.
fn inches(text: &str) -> Option<f64> {
    if let Some(number) = text.strip_prefix('#') {
        let number = number.parse::<u8>().ok().filter(|n| *n <= 12)?;
        return Some(f64::from(number).mul_add(0.013, 0.06));
    }
    let fraction = |text: &str| -> Option<f64> {
        match text.split_once('/') {
            Some((top, bottom)) => Some(positive(top)? / positive(bottom)?),
            None => positive(text),
        }
    };
    match text.split_once('-') {
        Some((whole, part)) => Some(positive(whole)? + fraction(part)?),
        None => fraction(text),
    }
}

/// The ISO metric or Unified thread a designation names, without a class.
fn size(designation: &str) -> Result<Size, String> {
    let unsupported = || {
        format!("a modeled {designation:?} thread is not supported yet, only ISO metric and Unified threads without a class")
    };
    let text = designation.trim().to_ascii_uppercase();
    let (text, left) = match text
        .strip_suffix("-LH")
        .or_else(|| text.strip_suffix(" LH"))
    {
        Some(rest) => (rest.trim_end(), true),
        None => (text.as_str(), false),
    };
    if let Some(metric) = text.strip_prefix('M') {
        let (major, pitch) = match metric.split_once('X') {
            Some((major, pitch)) => (positive(major), positive(pitch)),
            None => {
                let major = positive(metric);
                let pitch = major.and_then(|major| {
                    COARSE
                        .iter()
                        .find(|(size, _)| (size - major).abs() < 1e-9)
                        .map(|(_, pitch)| *pitch)
                });
                (major, pitch)
            }
        };
        let (major, pitch) = major.zip(pitch).ok_or_else(unsupported)?;
        return Ok(Size { major, pitch, left });
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let [dimensions, "UNC" | "UNF" | "UNEF" | "UN"] = words.as_slice() else {
        return Err(unsupported());
    };
    let (major, per_inch) = dimensions.rsplit_once('-').ok_or_else(unsupported)?;
    let major = inches(major).ok_or_else(unsupported)?;
    let per_inch = positive(per_inch).ok_or_else(unsupported)?;
    Ok(Size {
        major: major * 25.4,
        pitch: 25.4 / per_inch,
        left,
    })
}

fn cross(a: Vector, b: Vector) -> Vector {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    [a1 * b2 - a2 * b1, a2 * b0 - a0 * b2, a0 * b1 - a1 * b0]
}

/// The y axis of the plane SolidCraft draws a cylinder's circle on, when the cylinder's axis
/// is the unit vector `up`.
fn circle_across(up: Vector) -> Option<Vector> {
    let [_, _, along_z] = up;
    let aside = if along_z.abs() > VERTICAL {
        [1.0, 0.0, 0.0]
    } else {
        cross([0.0, 0.0, 1.0], up)
    };
    let along = dot(aside, up);
    let [a, b, c] = aside;
    let [x, y, z] = up;
    let x_axis = unit([a - x * along, b - y * along, c - z * along])?;
    Some(cross(up, x_axis))
}

/// The number at the start of an evaluated length, such as `12 mm`.
fn millimeters(row: &Value, key: &str) -> Option<f64> {
    row.get(key)?
        .as_str()?
        .strip_suffix(" mm")?
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

/// The axis of the frame the threaded face was made on, and where its frame starts round that axis.
/// `None` for a face that SolidCraft does not know the start of, such as a hole's wall.
fn face_start(row: &Value, sources: &[Value]) -> Option<(Vector, Vector)> {
    if row.get("start_on_face").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let name = row.get("face_names")?.get(0)?.as_str()?;
    let (id, role) = name.strip_prefix('F')?.split_once(':')?;
    let id: u64 = id.parse().ok()?;
    let find = |id: u64| {
        sources
            .iter()
            .find(|source| source.get("id").and_then(Value::as_u64) == Some(id))
    };
    let source = find(id)?;
    match source.get("type").and_then(Value::as_str)? {
        "cylinder" if role == "side" => {
            let axis = match source.get("axis") {
                None => [0.0, 0.0, 1.0],
                axis => point(axis)?,
            };
            // The frame stands on the saved axis, also under a negative height.
            let up = unit(axis)?;
            Some((up, circle_across(up)?))
        }
        "extrude" if source.get("thin").is_none_or(Value::is_null) => {
            let curve = role.strip_prefix("side:")?;
            let sketch = find(source.get("sketch")?.as_u64()?)?;
            let circle = sketch
                .get("sketch")?
                .get("curves")?
                .as_array()?
                .iter()
                .any(|candidate| {
                    candidate.get("id").and_then(Value::as_str) == Some(curve)
                        && candidate.get("type").and_then(Value::as_str) == Some("circle")
                });
            if !circle {
                return None;
            }
            let frame = Frame::of(sketch.get("plane")?).ok()?;
            // The frame is the sketch plane's, also when the extrude runs against it.
            Some((unit(frame.normal())?, unit(frame.y)?))
        }
        _ => None,
    }
}

/// What the report says about a tapped hole whose thread is only drawn.
pub(crate) const TAPPED_NOTE: &str =
    "its thread is cosmetic, which changes no solid; only the drilled hole is rebuilt";

/// Whether `row` is a tapped hole.
pub(crate) fn tapped(row: &Value) -> bool {
    row.get("type").and_then(Value::as_str) == Some("hole")
        && row
            .get("thread")
            .and_then(Value::as_str)
            .is_some_and(|designation| !designation.is_empty())
}

/// A tapped hole as the plain hole to drill and, when its thread is modeled, the thread to cut
/// into the wall of that hole. SolidCraft drills a modeled one at the thread's minor diameter
/// instead of the saved tap drill.
pub(crate) fn split_tapped(row: &Value) -> Result<(Value, Option<Value>), String> {
    let mut hole = row.clone();
    let fields = hole.as_object_mut().ok_or("it is not a feature")?;
    let designation = fields.remove("thread").unwrap_or_default();
    let class = fields.remove("thread_class");
    let depth = fields
        .remove("thread_depth")
        .filter(|value| !value.is_null());
    if fields.remove("modeled").and_then(|value| value.as_bool()) != Some(true) {
        return Ok((hole, None));
    }
    if class.is_some_and(|class| !class.is_null() && class != "") {
        return Err("a modeled thread with a class is not supported yet".to_owned());
    }
    let form = row
        .get("hole")
        .and_then(|form| form.get("type"))
        .and_then(Value::as_str);
    if form != Some("simple") {
        return Err("only a simple hole takes a modeled thread yet".to_owned());
    }
    let position = point(row.get("position"))
        .filter(|_| row.get("points").is_none_or(Value::is_null))
        .ok_or("a modeled thread in holes placed by a sketch is not supported yet")?;
    let way = point(row.get("direction"))
        .and_then(unit)
        .ok_or("it has no direction")?;
    let size = size(designation.as_str().unwrap_or_default())?;
    let minor = size.major - 5.0 * 3.0_f64.sqrt() / 8.0 * size.pitch;
    fields.insert("diameter".to_owned(), format!("{minor} mm").into());
    // A point on the wall of the drilled hole, a little way in from its mouth.
    let inward = millimeters(row, "depth").map_or(size.pitch / 4.0, |depth| depth / 2.0);
    let [way_x, _, _] = way;
    let aside = if way_x.abs() < VERTICAL {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let aside = unit(cross(way, aside)).ok_or("it has no direction")?;
    let wall = add(add(position, way, inward), aside, minor / 2.0);
    let mut thread = json!({"id": row.get("id"), "name": row.get("name"), "type": "thread",
        "modeled": true, "designation": designation, "face": wall, "from": position,
        "start_on_face": true});
    if let (Some(depth), Some(fields)) = (depth, thread.as_object_mut()) {
        fields.insert("length".to_owned(), depth);
    }
    Ok((hole, Some(thread)))
}

/// Checks one evaluated modeled thread, and writes it as the macro takes it. `sources` are the
/// design's evaluated rows, and `moved` says that a step before this one moved faces or bodies.
pub(crate) fn prepare(row: &mut Value, sources: &[Value], moved: bool) -> Result<(), String> {
    only(row, USED, NEUTRAL)?;
    let face = row.get("face").filter(|face| point(Some(face)).is_some());
    let face = face.ok_or("its face is not a point")?.clone();
    if row
        .get("from")
        .is_some_and(|from| !from.is_null() && point(Some(from)).is_none())
    {
        return Err("its start is not a point".to_owned());
    }
    let designation = row
        .get("designation")
        .and_then(Value::as_str)
        .ok_or("a modeled thread without a designation is not supported yet")?;
    let mut size = size(designation)?;
    match row.get("hand").and_then(Value::as_str) {
        None | Some("" | "right") => {}
        Some("left") => size.left = true,
        Some(_) => return Err("a thread of both hands is not supported yet".to_owned()),
    }
    if row
        .get("starts")
        .is_some_and(|starts| !starts.is_null() && starts.as_u64() != Some(1))
    {
        return Err("a thread of several starts is not supported yet".to_owned());
    }
    let mut clearance = 0.0;
    if row.get("clearance").is_some_and(|value| !value.is_null()) {
        clearance = millimeters(row, "clearance")
            .filter(|value| *value >= 0.0)
            .ok_or("its clearance is not a length of zero or more")?;
    }
    for key in ["length", "offset"] {
        if row.get(key).is_some_and(|value| !value.is_null()) && millimeters(row, key).is_none() {
            return Err(format!("its {key} is not a length"));
        }
    }
    let start = face_start(row, sources);
    if start.is_some() && moved {
        return Err(
            "a thread after a step that moves faces or bodies is not supported yet".to_owned(),
        );
    }
    let fields = row.as_object_mut().ok_or("it is not a feature")?;
    fields.retain(|_, value| !value.is_null());
    if let Some((along, across)) = start {
        fields.insert(
            "start".to_owned(),
            json!({"along": along, "across": across}),
        );
    }
    fields.insert(
        "thread_form".to_owned(),
        json!({"major": size.major, "pitch": size.pitch, "left": size.left,
            "clearance": clearance}),
    );
    // As the steps on picked faces have it, to find the body the thread belongs to.
    fields.insert("faces".to_owned(), json!([face]));
    fields.insert(PREPARED.to_owned(), Value::Bool(true));
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use dutchman_core::Report;
    use dutchman_solidcraft::saved;

    use super::*;
    use crate::FreeCadWriter;

    fn thread(extra: &Value) -> Value {
        let mut row = json!({"id": 2, "name": "Screw", "type": "thread", "modeled": true,
            "face": [5.0, 0.0, 10.0], "face_names": ["F1:side"], "designation": "M10x1.5",
            "start_on_face": true, "continuous_flanks": true, "cone_tip": true});
        for (key, value) in extra.as_object().unwrap() {
            row[key.as_str()] = value.clone();
        }
        row
    }

    fn rod() -> Value {
        json!({"id": 1, "name": "Rod", "type": "cylinder", "base": [0.0, 0.0, 0.0],
            "axis": [0.0, 0.0, 1.0], "radius": "5 mm", "height": "20 mm",
            "operation": "new_body"})
    }

    #[test]
    fn designations_give_the_basic_size() {
        let of = |text: &str| size(text).unwrap();
        assert_eq!(
            of("M10"),
            Size {
                major: 10.0,
                pitch: 1.5,
                left: false
            }
        );
        assert!(of("m8x1-LH").left);
        let inch = of("1/4-20 UNC");
        assert!((inch.major - 6.35).abs() < 1e-12 && (inch.pitch - 1.27).abs() < 1e-12);
        assert!((of("#10-24 UNC").major - 4.826).abs() < 1e-12);
        assert!((of("1-1/8-7 UNC").major - 28.575).abs() < 1e-12);
        for text in ["M10x1.5-6g", "1/4-20 UNC-2A", "NPT 1/2", "Tr20x4", "M11"] {
            assert!(
                size(text).unwrap_err().contains("not supported yet"),
                "{text}"
            );
        }
    }

    #[test]
    fn a_cylinder_starts_on_the_y_axis_of_its_circle() {
        let mut row = thread(&json!({}));
        prepare(&mut row, &[rod()], false).unwrap();
        assert_eq!(row["start"]["across"], json!([0.0, 1.0, 0.0]));
        assert_eq!(row["faces"], json!([[5.0, 0.0, 10.0]]));
        assert_eq!(row[PREPARED], true);
        let mut row = thread(&json!({"face_names": ["F9:bore:side:0"]}));
        prepare(&mut row, &[rod()], true).unwrap();
        assert!(row.get("start").is_none());
    }

    #[test]
    fn the_frame_follows_the_saved_axis_and_not_the_way_the_height_runs() {
        let mut source = rod();
        source["height"] = json!("-20 mm");
        let mut row = thread(&json!({}));
        prepare(&mut row, &[source], false).unwrap();
        assert_eq!(row["start"]["along"], json!([0.0, 0.0, 1.0]));
        let mut source = rod();
        source["axis"] = json!([1.0, 0.0, 0.0]);
        let mut row = thread(&json!({}));
        prepare(&mut row, &[source], false).unwrap();
        assert_eq!(row["start"]["across"], json!([0.0, 0.0, 1.0]));
    }

    #[test]
    fn settings_without_a_form_are_refused() {
        let why = |extra: Value| prepare(&mut thread(&extra), &[rod()], false).unwrap_err();
        assert!(why(json!({"hand": "both"})).contains("both hands"));
        assert!(why(json!({"starts": 2})).contains("several starts"));
        assert!(why(json!({"class": "6g"})).contains("class"));
        assert!(why(json!({"ease_out": {"turns": 1}})).contains("ease_out"));
        assert!(why(json!({"tip": "start"})).contains("tip"));
        assert!(why(json!({"face": [1, 2]})).contains("not a point"));
        assert!(prepare(&mut thread(&json!({})), &[rod()], true)
            .unwrap_err()
            .contains("moves faces or bodies"));
    }

    #[test]
    fn a_tapped_hole_is_drilled_and_then_threaded() {
        let hole = json!({"id": 2, "name": "Tap", "type": "hole", "position": [0, 0, 20],
            "direction": [0, 0, -1], "diameter": "8.5 mm", "hole": {"type": "simple"},
            "thread": "M10x1.5", "thread_depth": "8 mm", "modeled": true});
        assert!(tapped(&hole));
        let (drill, thread) = split_tapped(&hole).unwrap();
        let minor: f64 = millimeters(&drill, "diameter").unwrap();
        assert!((minor - 8.376_202).abs() < 1e-6);
        assert!(drill.get("thread").is_none());
        let thread = thread.unwrap();
        assert!(modeled(&thread));
        assert_eq!(thread["length"], "8 mm");
        let mut drawn = hole.clone();
        drawn["modeled"] = json!(false);
        let (drill, thread) = split_tapped(&drawn).unwrap();
        assert_eq!(drill["diameter"], "8.5 mm");
        assert!(thread.is_none());
        let mut counterbored = hole.clone();
        counterbored["hole"] = json!({"type": "counterbore"});
        assert!(split_tapped(&counterbored).unwrap_err().contains("simple"));
    }

    #[test]
    fn a_modeled_thread_reaches_the_macro() {
        let design = json!({"format": "solidcraft/98", "name": "Screw", "units": "mm",
            "params": [], "features": [rod(), thread(&json!({"length": "8 mm"}))]});
        let design = saved::read(&serde_json::to_vec(&design).unwrap()).unwrap();
        let part = &design.parts[0];
        let mut out = Vec::new();
        let mut report = Report::default();
        FreeCadWriter::new()
            .write_history(
                "Screw",
                &part.mapping,
                &part.parameters,
                None,
                &mut out,
                &mut report,
            )
            .unwrap();
        let script = String::from_utf8(out).unwrap();
        assert!(script.contains("def thread_step("));
        assert!(script.contains("def picked_faces("));
    }
}
