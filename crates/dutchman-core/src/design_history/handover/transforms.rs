//! Moves and copies of bodies that take several motions, one after another.
//!
//! The plain `move_bodies` has one shift or one turn. A move that does both is a kind of its own,
//! so a reader of the plain form never applies only a part of it. A scale changes the size of the
//! bodies and is a kind of its own for the same reason.

use serde_json::{json, Value};

use super::super::body::{self, Placement};
use super::super::json::{kind, number, payload, text, vector};
use super::super::{datum, ops};
use super::geometry::{along, dot, field3, P3};
use super::{bodies, faces, loft, repeat, Source};

/// The most steps one transformation is read with.
const LIMIT: usize = 10_000;

const ORIGIN: P3 = [0.0; 3];
const UP: P3 = [0.0, 0.0, 1.0];

const DISAGREE: &str = "its motions and the stored result of them disagree";
const UNUSABLE: &str = "its motions are not usable";

/// How far the axes of a frame may be from square to each other.
const SQUARE: f64 = 1e-9;

/// A move whose row both turns and shifts the bodies. The row holds the result only, and the
/// design's own list holds the order, so the two have to agree. `value` is the design's operation.
pub(super) fn in_order(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    value: &Value,
    copies: u64,
) -> Result<Value, String> {
    let motions = motions(source, value)?;
    let resolved = (|| {
        let turn = row.get("rotation")?;
        body::turned(
            field3(turn, "origin")?,
            field3(turn, "direction")?,
            turn.get("angle")?.as_f64()?,
            field3(row, "translation")?,
        )
    })()
    .ok_or("the axis it turns about is not resolved")?;
    agree(&motions, &resolved)?;
    moved(source, id, value, copies, &motions)
}

/// A move or a copy the projection has no row for: `row` says why. The design is read past the
/// row only when it states several motions, which is what the row can't hold in every order, a
/// move of one frame onto another, or copies that each go a part of the way.
pub(super) fn unprojected(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let value = payload(raw);
    let refusal = || {
        text(row, "projection_reason")
            .unwrap_or("only the source's own name for it is known")
            .to_owned()
    };
    faces::admitted(source, id)?;
    let steps = value
        .pointer("/transformation/steps")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    match steps {
        [step] if kind(step) == Some("scale") => return scaled(source, id, value, payload(step)),
        _ if steps.iter().any(|step| kind(step) == Some("scale")) => {
            return Err(
                "it scales the bodies together with other motions, which dutchman.history/1 has no description for yet"
                    .to_owned(),
            )
        }
        _ => {}
    }
    let framed = steps
        .iter()
        .any(|step| kind(step) == Some("frame_to_frame"));
    let motions =
        motions(source, value).map_err(|reason| if framed { reason } else { refusal() })?;
    let turns = motions
        .iter()
        .any(|motion| text(motion, "kind") == Some("rotate"));
    let parts = divisions(value);
    let divided = matches!(parts, Ok(parts) if parts != 1.0);
    if !divided && !framed && (!turns || motions.len() < 2) {
        return Err(refusal());
    }
    if motions.is_empty() {
        return Err("its motions leave the bodies where they are".to_owned());
    }
    known(value)?;
    let copies = copies(value)?;
    let parts = parts?;
    if let Some(stated) = value
        .pointer("/transformation/resolved")
        .filter(|stated| !stated.is_null())
    {
        agree(&motions, &body::placement(stated)?)?;
    }
    if parts == 1.0 {
        return moved(source, id, value, copies, &motions);
    }
    // Neither of these has a distance or angle that the design could divide.
    if framed {
        return Err(
            "it divides a move of one frame onto another, and which part each copy goes is not stated"
                .to_owned(),
        );
    }
    if steps.iter().any(|step| kind(step) == Some("fixed")) {
        return Err("it divides a motion that is stated as a matrix alone".to_owned());
    }
    let motions = motions
        .iter()
        .map(|motion| divided_motion(motion, parts))
        .collect::<Option<Vec<_>>>()
        .ok_or(UNUSABLE)?;
    moved(source, id, value, copies, &motions)
}

/// The motion with its distance or angle divided by `parts`.
fn divided_motion(motion: &Value, parts: f64) -> Option<Value> {
    let mut out = motion.clone();
    let key = match text(motion, "kind")? {
        "rotate" => "angle",
        "translate" => "distance",
        _ => return None,
    };
    let size = out.get_mut(key)?.as_object_mut()?;
    let value = size.get("value")?.as_f64()? / parts;
    size.insert("value".into(), json!(value));
    if size.contains_key("parameter") {
        let factor = size.get("factor").and_then(Value::as_f64).unwrap_or(1.0);
        size.insert("factor".into(), json!(factor / parts));
    }
    Some(out)
}

/// A step that only scales its bodies. `stated` is the design's own scale.
fn scaled(source: &Source<'_>, id: &str, value: &Value, stated: &Value) -> Result<Value, String> {
    known(value)?;
    ops::refuse_stated(stated, &["center", "factors"], &[])?;
    let transformation = value.get("transformation").unwrap_or(&Value::Null);
    ops::refuse_stated(transformation, &["steps", "resolved"], &[])?;
    let copies = copies(value)?;
    if divisions(value)? != 1.0 {
        return Err(
            "it divides its scale among its copies, which dutchman.history/1 has no description for yet"
                .to_owned(),
        );
    }
    let about = fixed_point(stated.get("center"))?;
    let factors = stated
        .get("factors")
        .filter(|factors| !factors.is_null())
        .ok_or("how much it scales is not stated")?;
    let sizes = payload(factors);
    let (scale, along_axes) = match kind(factors) {
        Some("uniform") => {
            let (factor, size) = factor(source, Some(sizes))?;
            let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            (
                json!({"kind": "uniform", "factor": factor}),
                axes.map(|axis| (axis, size)),
            )
        }
        Some("per_axis") => {
            let frame = sizes
                .get("frame")
                .filter(|frame| !frame.is_null())
                .ok_or("the directions of its factors are not stated")?;
            let axes = axes(faces::resolved(
                Some(frame),
                "the directions of its factors",
            )?)?;
            let mut listed = Vec::with_capacity(axes.len());
            let mut each = axes.map(|axis| (axis, 1.0));
            for (at, (axis, size)) in each.iter_mut().enumerate() {
                let (factor, read) = factor(source, sizes.pointer(&format!("/factors/{at}")))?;
                *size = read;
                listed.push(json!({"direction": *axis, "factor": factor}));
            }
            (json!({"kind": "by_direction", "factors": listed}), each)
        }
        _ => return Err("how much it scales has no description in dutchman.history/1 yet".into()),
    };
    if let Some(stored) = transformation
        .get("resolved")
        .filter(|stored| !stored.is_null())
    {
        let whole = scaling(about, &along_axes);
        if !body::same_placement(&whole, &body::placement(stored)?) {
            return Err("its scale and the stored result of it disagree".to_owned());
        }
    }
    let out = json!({"kind": "scale_bodies", "about": about, "scale": scale});
    finished(source, id, value, copies, out)
}

/// The point a scale leaves where it is.
fn fixed_point(center: Option<&Value>) -> Result<P3, String> {
    const POINT: &str = "the point it scales about";
    let center = center
        .filter(|center| !center.is_null())
        .ok_or_else(|| format!("{POINT} is not stated"))?;
    match kind(center) {
        Some("point") => {}
        // The file has no coordinates for it, and doesn't say whether several bodies share one.
        Some("centroid") => {
            return Err(format!(
                "{POINT} is a center of mass, and the file does not state where that is"
            ))
        }
        _ => {
            return Err(format!(
                "{POINT} has no description in dutchman.history/1 yet"
            ))
        }
    }
    let origin = datum::principal_origin(center);
    let point = match &origin {
        Some(origin) => origin,
        None => faces::resolved(Some(center), POINT)?,
    };
    vector(point)
        .filter(|point| point.iter().all(|n| n.is_finite()))
        .ok_or_else(|| format!("{POINT} is not resolved"))
}

/// A factor as it is handed over, and its number.
fn factor(source: &Source<'_>, stated: Option<&Value>) -> Result<(Value, f64), String> {
    let stated = stated
        .filter(|stated| !stated.is_null())
        .ok_or("one of its factors is not stated")?;
    let mut factor = source.stated(Some(stated), "mm")?;
    let size = factor
        .get("value")
        .and_then(Value::as_f64)
        .filter(|size| size.is_finite())
        .ok_or("one of its factors is not a number")?;
    if size == 0.0 {
        return Err("one of its factors is 0, which leaves no body".to_owned());
    }
    if size < 0.0 {
        return Err(
            "one of its factors is negative, which would also mirror the bodies; dutchman.history/1 has no description for that yet"
                .to_owned(),
        );
    }
    // A factor has no unit.
    if let Some(fields) = factor.as_object_mut() {
        fields.remove("unit");
    }
    Ok((factor, size))
}

/// The three directions of a frame. They have to be square to each other, because the factors
/// then act apart from each other.
fn axes(frame: &Value) -> Result<[P3; 3], String> {
    let axis = |key: &str| {
        field3(frame, key)
            .and_then(repeat::unit)
            .ok_or("the directions of its factors are not resolved")
    };
    let [x, y, z] = [axis("x_axis")?, axis("y_axis")?, axis("z_axis")?];
    if !square([x, y, z]) {
        return Err("the directions of its factors are not square to each other".to_owned());
    }
    Ok([x, y, z])
}

/// Where a scale about `center` puts a body, by its factor along each of three square axes.
fn scaling(center: P3, factors: &[(P3, f64); 3]) -> Placement {
    let rows = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    rows.map(|row: P3| {
        let [a, b, c] = factors.iter().fold(ORIGIN, |sum, (axis, factor)| {
            along(sum, *axis, factor * dot(*axis, row))
        });
        [a, b, c, dot(center, row) - dot([a, b, c], center)]
    })
}

/// Refuses what the design states about a move beyond the parts read here.
fn known(value: &Value) -> Result<(), String> {
    ops::refuse_stated(
        value,
        &[
            "bodies",
            "transformation",
            "mode",
            "native_options",
            "source_settings",
        ],
        &[],
    )
}

/// How many copies it makes, 0 for a move.
fn copies(value: &Value) -> Result<u64, String> {
    let mode = value
        .get("mode")
        .ok_or("whether it moves or copies the bodies is not stated")?;
    match kind(mode) {
        Some("move") => Ok(0),
        Some("copy") => {
            let count = number(
                mode.get("count")
                    .ok_or("how many copies it makes is not stated")?,
            )?;
            if count.fract() != 0.0 || !(1.0..=100_000.0).contains(&count) {
                return Err("how many copies it makes is not usable".to_owned());
            }
            Ok(count as u64)
        }
        _ => Err("whether it moves or copies the bodies is not stated".to_owned()),
    }
}

/// The number the distance or angle of each motion is divided by to get from one copy to the next.
/// It is 1 for a move.
fn divisions(value: &Value) -> Result<f64, String> {
    let mode = value.get("mode").unwrap_or(&Value::Null);
    if kind(mode) != Some("copy") {
        return Ok(1.0);
    }
    let parts = number(
        mode.get("divisions")
            .ok_or("how far apart its copies are is not stated")?,
    )?;
    if parts.fract() != 0.0 || !(1.0..=100_000.0).contains(&parts) {
        return Err("how far apart its copies are is not usable".to_owned());
    }
    Ok(parts)
}

/// The step itself, once its motions are proven.
fn moved(
    source: &Source<'_>,
    id: &str,
    value: &Value,
    copies: u64,
    motions: &[Value],
) -> Result<Value, String> {
    let out = json!({"kind": "move_bodies_in_order", "motions": motions});
    finished(source, id, value, copies, out)
}

/// Adds what every step on whole bodies here has: the bodies, the copies, and the names of
/// settings that change nothing.
fn finished(
    source: &Source<'_>,
    id: &str,
    value: &Value,
    copies: u64,
    mut out: Value,
) -> Result<Value, String> {
    faces::all_read(value)?;
    if let Some(fields) = out.as_object_mut() {
        fields.insert(
            "bodies".into(),
            bodies::bodies(source, id, value.get("bodies")),
        );
        fields.insert("copy".into(), json!(copies > 0));
        if copies > 0 {
            fields.insert("copies".into(), json!(copies));
        }
        if let Some(names) = loft::source_options(value) {
            fields.insert("source_options".into(), json!(names));
        }
    }
    Ok(out)
}

/// The motions the design lists, in its order. A step it keeps as a matrix alone is one turn
/// about an axis through the origin and then one shift, which together are that matrix. So is a
/// move of one frame onto another.
fn motions(source: &Source<'_>, value: &Value) -> Result<Vec<Value>, String> {
    let stated = value
        .get("transformation")
        .ok_or("its motion is not stated")?;
    ops::refuse_stated(stated, &["steps", "resolved"], &[])?;
    let steps = stated
        .get("steps")
        .and_then(Value::as_array)
        .filter(|steps| !steps.is_empty() && steps.len() <= LIMIT)
        .ok_or("its motion is not stated")?;
    let mut out = Vec::with_capacity(steps.len());
    for step in steps {
        let placement = match kind(step) {
            Some("fixed") => body::placement(payload(step))?,
            Some("frame_to_frame") => onto_frame(payload(step))?,
            _ => {
                out.extend(faces::motions(source, Some(&json!({"steps": [step]})))?);
                continue;
            }
        };
        let (by, turn) = body::fixed_motion(&placement)?;
        if let Some((direction, angle)) = turn {
            out.push(json!({"kind": "rotate",
                "axis": {"through": ORIGIN, "direction": direction},
                "angle": source.dimension(angle, "rad", None)}));
        }
        if let Some(direction) = repeat::unit(by) {
            out.push(json!({"kind": "translate", "direction": direction,
                "distance": source.dimension(dot(by, by).sqrt(), "mm", None)}));
        }
    }
    Ok(out)
}

/// Where a move of one frame onto another puts a body: the first frame lands on the second,
/// origin on origin and each axis on the axis of the same name.
fn onto_frame(step: &Value) -> Result<Placement, String> {
    let frame = |key: &str, what: &str| -> Result<(P3, [P3; 3]), String> {
        let frame = faces::resolved(step.get(key), what)?;
        let axis = |key: &str| field3(frame, key).and_then(repeat::unit);
        let read = (|| {
            Some((
                field3(frame, "origin")?,
                [axis("x_axis")?, axis("y_axis")?, axis("z_axis")?],
            ))
        })();
        read.filter(|(_, [x, y, z])| square([*x, *y, *z]))
            .ok_or_else(|| format!("{what} is not usable"))
    };
    let (start, [ax, ay, az]) = frame("from", "the frame it moves")?;
    let (end, [bx, by, bz]) = frame("to", "the frame it moves onto")?;
    let pairs = [(ax, bx), (ay, by), (az, bz)];
    let rows: [P3; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    Ok(rows.map(|row| {
        let [a, b, c] = pairs
            .iter()
            .fold(ORIGIN, |sum, (from, to)| along(sum, *from, dot(*to, row)));
        [a, b, c, dot(end, row) - dot([a, b, c], start)]
    }))
}

/// Whether three axes of length 1 are square to each other.
fn square([x, y, z]: [P3; 3]) -> bool {
    [dot(x, y), dot(y, z), dot(z, x)]
        .iter()
        .all(|lean| lean.abs() <= SQUARE)
}

/// Refuses motions that don't put a body where `stated` does.
fn agree(motions: &[Value], stated: &Placement) -> Result<(), String> {
    let composed = composed(motions).ok_or(UNUSABLE)?;
    if body::same_placement(&composed, stated) {
        Ok(())
    } else {
        Err(DISAGREE.to_owned())
    }
}

/// Where the motions put a body, applied one after another in the model's fixed coordinates.
fn composed(motions: &[Value]) -> Option<Placement> {
    let size = |motion: &Value, at: &str| motion.pointer(at).and_then(Value::as_f64);
    let mut whole = body::turned(ORIGIN, UP, 0.0, ORIGIN)?;
    for motion in motions {
        let next = match text(motion, "kind")? {
            "rotate" => {
                let axis = motion.get("axis")?;
                body::turned(
                    field3(axis, "through")?,
                    field3(axis, "direction")?,
                    size(motion, "/angle/value")?,
                    ORIGIN,
                )?
            }
            "translate" => {
                let direction = motion.get("direction").and_then(vector)?;
                let by = along(ORIGIN, direction, size(motion, "/distance/value")?);
                body::turned(ORIGIN, UP, 0.0, by)?
            }
            _ => return None,
        };
        whole = after(&next, &whole);
    }
    Some(whole)
}

/// The placement `first` followed by `next`.
fn after(next: &Placement, first: &Placement) -> Placement {
    let [x, y, z] = *first;
    next.map(|[a, b, c, by]| {
        let mut row = [0.0; 4];
        for (((out, x), y), z) in row.iter_mut().zip(x).zip(y).zip(z) {
            *out = a * x + b * y + c * z;
        }
        let [p, q, r, at] = row;
        [p, q, r, at + by]
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::super::Plan;
    use super::*;
    use std::collections::BTreeMap;
    use std::f64::consts::FRAC_PI_2;

    const STEP: &str = "step";

    fn xyz(x: f64, y: f64, z: f64) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    fn lit(value: impl Into<Value>) -> Value {
        let value: Value = value.into();
        json!({"kind": "literal", "value": value})
    }

    fn built(resolved: Value) -> Value {
        json!({"inputs": [], "after": [], "resolved_in": {}, "resolved": resolved})
    }

    fn moving() -> Value {
        json!({"kind": "move"})
    }

    fn operation(steps: Value, mode: Value) -> Value {
        json!({"kind": "transform_bodies", "value": {
            "bodies": {"at": {"kind": "input"}, "picks": {"kind": "named", "value": [
                {"target": {"kind": "feature_result", "value": "earlier"},
                    "resolved": [{"kind": "body", "value": "b1"}]}]}},
            "transformation": {"steps": steps}, "mode": mode,
            "native_options": {}, "source_settings": {}}})
    }

    fn plan(raw: &Value) -> Plan<'static> {
        let mut plan = super::super::bare_plan();
        plan.features.insert(
            STEP.to_owned(),
            Box::leak(Box::new(
                json!({"id": STEP, "definition": {"operation": raw}}),
            )),
        );
        plan.input_topologies
            .push(json!({"input_of": STEP, "bodies": ["b1", "b2"]}));
        plan
    }

    fn with_source<T>(raw: &Value, run: impl FnOnce(&Source<'_>) -> T) -> T {
        let plan = plan(raw);
        let design = json!({});
        let values = BTreeMap::new();
        let unmoved = |_: &str, _: &str| true;
        run(&Source {
            design: &design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: BTreeMap::new(),
            curves: BTreeMap::new(),
            values: &values,
        })
    }

    /// The step from its projected row, as the projection itself reads the same motions.
    fn from_row(raw: &Value) -> Result<Value, String> {
        let (by, turn) = body::motion(&raw["value"]["transformation"])?;
        let [x, y, z] = by;
        let mut row = json!({"copies": copies(&raw["value"])?, "translation": xyz(x, y, z)});
        if let Some(turn) = turn {
            row["rotation"] = turn;
        }
        with_source(raw, |source| bodies::move_bodies(source, STEP, &row, raw))
    }

    /// The step where the projection has no row for it.
    fn without_row(raw: &Value) -> Result<Value, String> {
        let row = json!({"projection_reason": "the row's own reason"});
        with_source(raw, |source| unprojected(source, STEP, &row, raw))
    }

    fn turn(angle: f64) -> Value {
        json!({"kind": "rotate", "value": {"angle": lit(angle), "axis": built(
            json!({"origin": xyz(1.0, 0.0, 0.0), "direction": xyz(0.0, 0.0, 1.0)}))}})
    }

    fn shift(distance: f64) -> Value {
        json!({"kind": "translate", "value": {"direction": built(xyz(1.0, 0.0, 0.0)),
            "distance": lit(distance)}})
    }

    fn turned_row() -> Value {
        json!({"kind": "rotate", "axis": {"through": [1.0, 0.0, 0.0], "direction": [0.0, 0.0, 1.0]},
            "angle": {"value": FRAC_PI_2, "unit": "rad"}})
    }

    fn shifted_row() -> Value {
        json!({"kind": "translate", "direction": [1.0, 0.0, 0.0],
            "distance": {"value": 5.0, "unit": "mm"}})
    }

    #[test]
    fn a_turn_then_a_shift_is_handed_over_in_that_order() {
        let raw = operation(json!([turn(FRAC_PI_2), shift(5.0)]), moving());
        assert_eq!(
            from_row(&raw).unwrap(),
            json!({"kind": "move_bodies_in_order", "bodies": {"stated": "listed", "ids": ["b1"]},
                "copy": false, "motions": [turned_row(), shifted_row()]})
        );
    }

    #[test]
    fn a_shift_then_a_turn_has_no_row_and_keeps_its_own_order() {
        let mut raw = operation(json!([shift(5.0), turn(FRAC_PI_2)]), moving());
        // The projection can't hold this order.
        assert!(from_row(&raw).is_err());
        let out = without_row(&raw).unwrap();
        assert_eq!(out["kind"], "move_bodies_in_order");
        assert_eq!(out["motions"], json!([shifted_row(), turned_row()]));
        // The point (1, 0, 0) goes to (6, 0, 0), and from there around the axis to (1, 5, 0).
        raw["value"]["transformation"]["resolved"] = json!([
            [0.0, -1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 4.0],
            [0.0, 0.0, 1.0, 0.0]
        ]);
        assert_eq!(without_row(&raw).unwrap()["motions"], out["motions"]);
        // The other order ends elsewhere, so this stored result contradicts the list.
        raw["value"]["transformation"]["resolved"] = json!([
            [0.0, -1.0, 0.0, 6.0],
            [1.0, 0.0, 0.0, -1.0],
            [0.0, 0.0, 1.0, 0.0]
        ]);
        let why = without_row(&raw).unwrap_err();
        assert!(why.contains("disagree"), "{why}");
    }

    #[test]
    fn a_row_that_contradicts_the_list_is_refused() {
        let raw = operation(json!([turn(FRAC_PI_2), shift(5.0)]), moving());
        let row = json!({"copies": 0, "translation": xyz(-5.0, 0.0, 0.0), "rotation":
            {"origin": xyz(1.0, 0.0, 0.0), "direction": xyz(0.0, 0.0, 1.0), "angle": FRAC_PI_2}});
        let why =
            with_source(&raw, |source| bodies::move_bodies(source, STEP, &row, &raw)).unwrap_err();
        assert!(why.contains("disagree"), "{why}");
    }

    #[test]
    fn a_matrix_that_turns_and_shifts_is_a_turn_and_then_a_shift() {
        let matrix = json!([
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 7.0]
        ]);
        let raw = operation(json!([{"kind": "fixed", "value": matrix}]), moving());
        let out = from_row(&raw).unwrap();
        assert_eq!(out["kind"], "move_bodies_in_order");
        assert_eq!(
            out["motions"][0]["axis"],
            json!({"through": [0.0, 0.0, 0.0], "direction": [0.0, 0.0, 1.0]})
        );
        let angle = out["motions"][0]["angle"]["value"].as_f64().unwrap();
        assert!((angle - FRAC_PI_2).abs() < 1e-12);
        assert_eq!(
            out["motions"][1],
            json!({"kind": "translate", "direction": [0.0, 0.0, 1.0],
                "distance": {"value": 7.0, "unit": "mm"}})
        );
    }

    #[test]
    fn copies_repeat_the_whole_list_or_a_part_of_each_motion() {
        let mode =
            |divisions: u32| json!({"kind": "copy", "count": lit(3), "divisions": lit(divisions)});
        let steps = json!([shift(5.0), turn(FRAC_PI_2)]);
        let out = without_row(&operation(steps.clone(), mode(1))).unwrap();
        assert_eq!(out["copy"], true);
        assert_eq!(out["copies"], 3);
        // Each copy goes a fifth of the way on from the one before it.
        let out = without_row(&operation(steps.clone(), mode(5))).unwrap();
        assert_eq!(
            out["motions"][0]["distance"],
            json!({"value": 1.0, "unit": "mm"})
        );
        assert_eq!(out["motions"][1]["angle"]["value"], json!(FRAC_PI_2 / 5.0));
        let out = without_row(&operation(json!([shift(5.0)]), mode(5))).unwrap();
        assert_eq!(out["kind"], "move_bodies_in_order");
        assert_eq!(out["motions"].as_array().unwrap().len(), 1);
        let copy = json!({"kind": "copy", "divisions": lit(1)});
        let why = without_row(&operation(steps.clone(), copy)).unwrap_err();
        assert!(why.contains("how many copies"), "{why}");
        let why = without_row(&operation(steps, json!({"kind": "copy", "count": lit(3)})));
        assert!(why.unwrap_err().contains("how far apart"));
        let matrix = json!([
            [1.0, 0.0, 0.0, 6.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ]);
        let fixed = json!([{"kind": "fixed", "value": matrix}]);
        let why = without_row(&operation(fixed, mode(2))).unwrap_err();
        assert!(why.contains("matrix alone"), "{why}");
        let scaled = json!([scale(point(xyz(0.0, 0.0, 0.0)), uniform(lit(2.0)))]);
        let why = without_row(&operation(scaled, mode(2))).unwrap_err();
        assert!(why.contains("divides its scale"), "{why}");
    }

    /// A move of the model's own frame at `from` onto the frame at `to` with the x axis `x` and
    /// the y axis `y`.
    fn onto(from: Value, to: Value, x: Value, y: Value) -> Value {
        let frame = |origin: Value, x: Value, y: Value| {
            built(json!({"origin": origin, "x_axis": x, "y_axis": y, "z_axis": xyz(0.0, 0.0, 1.0)}))
        };
        json!({"kind": "frame_to_frame", "value": {
            "from": frame(from, xyz(1.0, 0.0, 0.0), xyz(0.0, 1.0, 0.0)), "to": frame(to, x, y)}})
    }

    #[test]
    fn a_move_of_one_frame_onto_another_is_a_turn_and_then_a_shift() {
        let quarter = || (xyz(0.0, 1.0, 0.0), xyz(-1.0, 0.0, 0.0));
        let (x, y) = quarter();
        let step = onto(xyz(1.0, 0.0, 0.0), xyz(10.0, 1.0, 0.0), x, y);
        let mut raw = operation(json!([step]), moving());
        let out = without_row(&raw).unwrap();
        assert_eq!(out["kind"], "move_bodies_in_order");
        assert_eq!(
            out["motions"][0]["axis"],
            json!({"through": [0.0, 0.0, 0.0], "direction": [0.0, 0.0, 1.0]})
        );
        let angle = out["motions"][0]["angle"]["value"].as_f64().unwrap();
        assert!((angle - FRAC_PI_2).abs() < 1e-12);
        // The origin (1, 0, 0) of the first frame turns to (0, 1, 0) and shifts to (10, 1, 0).
        assert_eq!(out["motions"][1], {
            let mut shift = shifted_row();
            shift["distance"]["value"] = json!(10.0);
            shift
        });
        raw["value"]["transformation"]["resolved"] = json!([
            [0.0, -1.0, 0.0, 9.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ]);
        let why = without_row(&raw).unwrap_err();
        assert!(why.contains("disagree"), "{why}");
        // Frames that look the same way are only a shift apart.
        let still = (xyz(1.0, 0.0, 0.0), xyz(0.0, 1.0, 0.0));
        let step = onto(xyz(1.0, 2.0, 0.0), xyz(6.0, 2.0, 0.0), still.0, still.1);
        let out = without_row(&operation(json!([step]), moving())).unwrap();
        assert_eq!(out["motions"], json!([shifted_row()]));
    }

    #[test]
    fn a_move_between_frames_that_does_not_settle_the_motion_is_refused() {
        let zero = || xyz(0.0, 0.0, 0.0);
        let (x, y) = (|| xyz(1.0, 0.0, 0.0), || xyz(0.0, 1.0, 0.0));
        let mut open = onto(zero(), zero(), x(), y());
        open["value"]["to"]["resolved"] = Value::Null;
        for (step, word) in [
            (open, "the frame it moves onto is not resolved"),
            (
                onto(zero(), zero(), x(), xyz(0.6, 0.8, 0.0)),
                "the frame it moves onto is not usable",
            ),
            (onto(zero(), zero(), y(), x()), "mirrors"),
            (onto(zero(), zero(), x(), y()), "where they are"),
        ] {
            let why = without_row(&operation(json!([step]), moving())).unwrap_err();
            assert!(why.contains(word), "{word}: {why}");
        }
        let step = onto(zero(), xyz(4.0, 0.0, 0.0), x(), y());
        let mode = json!({"kind": "copy", "count": lit(3), "divisions": lit(2)});
        let why = without_row(&operation(json!([step]), mode)).unwrap_err();
        assert!(why.contains("divides a move"), "{why}");
    }

    #[test]
    fn a_part_of_a_motion_keeps_its_parameter() {
        let motion = json!({"kind": "translate", "direction": [1.0, 0.0, 0.0],
            "distance": {"value": 8.0, "unit": "mm", "parameter": "p", "factor": 2.0}});
        assert_eq!(
            divided_motion(&motion, 4.0).unwrap()["distance"],
            json!({"value": 2.0, "unit": "mm", "parameter": "p", "factor": 0.5})
        );
    }

    #[test]
    fn a_plain_shift_or_turn_is_written_as_before() {
        let out = from_row(&operation(json!([shift(5.0)]), moving())).unwrap();
        assert_eq!(
            out,
            json!({"kind": "move_bodies", "bodies": {"stated": "listed", "ids": ["b1"]},
                "copy": false, "motion": {"kind": "translate", "by": [5.0, 0.0, 0.0]}})
        );
        let out = from_row(&operation(json!([turn(FRAC_PI_2)]), moving())).unwrap();
        assert_eq!(out["kind"], "move_bodies");
        assert_eq!(out["motion"], turned_row());
        // Where the projection refuses one of these, its reason stays.
        for steps in [
            json!([shift(5.0)]),
            json!([turn(0.5)]),
            json!([shift(1.0), shift(2.0)]),
            json!([{"kind": "native", "value": "test:step"}]),
        ] {
            let why = without_row(&operation(steps, moving())).unwrap_err();
            assert_eq!(why, "the row's own reason");
        }
    }

    #[test]
    fn a_setting_that_is_not_read_refuses_an_ordered_move() {
        let mut raw = operation(json!([turn(FRAC_PI_2), shift(5.0)]), moving());
        raw["value"]["source_settings"] = json!({"test:color": 1});
        assert_eq!(
            from_row(&raw).unwrap()["source_options"],
            json!(["test:color"])
        );
        raw["value"]["native_options"] = json!({"test:mode": 1});
        assert!(from_row(&raw).unwrap_err().contains("test:mode"));
        let mut raw = operation(json!([shift(5.0), turn(FRAC_PI_2)]), moving());
        raw["value"].as_object_mut().unwrap().remove("mode");
        let why = without_row(&raw).unwrap_err();
        assert!(why.contains("moves or copies"), "{why}");
    }

    fn point(at: Value) -> Value {
        let mut point = built(at);
        point["kind"] = json!("point");
        point
    }

    fn scale(center: Value, factors: Value) -> Value {
        json!({"kind": "scale", "value": {"center": center, "factors": factors}})
    }

    fn uniform(factor: Value) -> Value {
        json!({"kind": "uniform", "value": factor})
    }

    fn per_axis(sizes: [f64; 3], y_axis: Value) -> Value {
        let frame = built(
            json!({"origin": xyz(0.0, 0.0, 0.0), "x_axis": xyz(0.0, 1.0, 0.0),
            "y_axis": y_axis, "z_axis": xyz(0.0, 0.0, 1.0)}),
        );
        json!({"kind": "per_axis", "value": {"factors": sizes.map(|size| lit(size)),
            "frame": frame}})
    }

    #[test]
    fn a_scale_has_its_fixed_point_and_its_factor() {
        let step = scale(point(xyz(1.0, 2.0, 3.0)), uniform(lit(2.5)));
        let mut raw = operation(json!([step]), moving());
        let expected = json!({"kind": "scale_bodies",
            "bodies": {"stated": "listed", "ids": ["b1"]}, "copy": false,
            "about": [1.0, 2.0, 3.0],
            "scale": {"kind": "uniform", "factor": {"value": 2.5}}});
        assert_eq!(without_row(&raw).unwrap(), expected);
        // A point at x = 1 stays there: 2.5 * 1 - 1.5 is 1.
        raw["value"]["transformation"]["resolved"] = json!([
            [2.5, 0.0, 0.0, -1.5],
            [0.0, 2.5, 0.0, -3.0],
            [0.0, 0.0, 2.5, -4.5]
        ]);
        assert_eq!(without_row(&raw).unwrap(), expected);
        raw["value"]["transformation"]["resolved"][0][3] = json!(0.0);
        let why = without_row(&raw).unwrap_err();
        assert!(why.contains("disagree"), "{why}");
    }

    #[test]
    fn a_scale_by_direction_has_a_factor_for_each_axis() {
        let center = point(xyz(1.0, 2.0, 3.0));
        let step = scale(center, per_axis([2.0, 3.0, 0.5], xyz(-1.0, 0.0, 0.0)));
        let mut raw = operation(json!([step]), moving());
        let expected = json!({"kind": "by_direction", "factors": [
            {"direction": [0.0, 1.0, 0.0], "factor": {"value": 2.0}},
            {"direction": [-1.0, 0.0, 0.0], "factor": {"value": 3.0}},
            {"direction": [0.0, 0.0, 1.0], "factor": {"value": 0.5}}]});
        assert_eq!(without_row(&raw).unwrap()["scale"], expected);
        raw["value"]["transformation"]["resolved"] = json!([
            [3.0, 0.0, 0.0, -2.0],
            [0.0, 2.0, 0.0, -2.0],
            [0.0, 0.0, 0.5, 1.5]
        ]);
        assert_eq!(without_row(&raw).unwrap()["scale"], expected);
    }

    #[test]
    fn a_scaled_copy_says_how_many() {
        let step = scale(point(xyz(0.0, 0.0, 0.0)), uniform(lit(2.0)));
        let mode = json!({"kind": "copy", "count": lit(2), "divisions": lit(1)});
        let out = without_row(&operation(json!([step]), mode)).unwrap();
        assert_eq!(out["copy"], true);
        assert_eq!(out["copies"], 2);
    }

    #[test]
    fn a_scale_the_file_does_not_settle_is_refused() {
        let zero = || point(xyz(0.0, 0.0, 0.0));
        let two = || uniform(lit(2.0));
        let square = xyz(-1.0, 0.0, 0.0);
        let mut unframed = per_axis([1.0, 2.0, 3.0], square.clone());
        unframed["value"]["frame"] = Value::Null;
        let mut partial = per_axis([1.0, 2.0, 3.0], square.clone());
        partial["value"]["factors"][1] = Value::Null;
        for (steps, word) in [
            (json!([scale(zero(), uniform(lit(0.0)))]), "is 0"),
            (json!([scale(zero(), uniform(lit(-1.0)))]), "is negative"),
            (
                json!([scale(zero(), per_axis([1.0, -2.0, 1.0], square))]),
                "is negative",
            ),
            (
                json!([scale(Value::Null, two())]),
                "scales about is not stated",
            ),
            (
                json!([scale(json!({"kind": "centroid"}), two())]),
                "center of mass",
            ),
            (
                json!([scale(point(Value::Null), two())]),
                "scales about is not resolved",
            ),
            (
                json!([scale(zero(), Value::Null)]),
                "how much it scales is not stated",
            ),
            (
                json!([scale(zero(), unframed)]),
                "directions of its factors are not stated",
            ),
            (
                json!([scale(zero(), partial)]),
                "one of its factors is not stated",
            ),
            (
                json!([scale(zero(), per_axis([1.0, 2.0, 3.0], xyz(1.0, 1.0, 0.0)))]),
                "not square",
            ),
            (
                json!([scale(zero(), two()), shift(5.0)]),
                "together with other motions",
            ),
        ] {
            let why = without_row(&operation(steps, moving())).unwrap_err();
            assert!(why.contains(word), "{word}: {why}");
        }
    }
}
