//! Curves, surfaces, and frames under this schema's own names, with points as plain arrays.

use serde_json::{json, Value};

use super::super::json::{kind, rows, text, vector};

pub(super) type P3 = [f64; 3];
pub(super) type P2 = [f64; 2];

pub(super) fn cross(a: P3, b: P3) -> P3 {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

pub(super) fn dot(a: P3, b: P3) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// `a + b * scale`.
pub(super) fn along(a: P3, b: P3, scale: f64) -> P3 {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    [ax + bx * scale, ay + by * scale, az + bz * scale]
}

pub(super) fn field3(value: &Value, key: &str) -> Option<P3> {
    value
        .get(key)
        .and_then(vector)
        .filter(|v| v.iter().all(|n| n.is_finite()))
}

pub(super) fn number(value: &Value, key: &str) -> Option<f64> {
    value
        .get(key)
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
}

/// A point of a sketch, from `{u, v}`.
pub(super) fn point2(value: &Value) -> Option<P2> {
    Some([number(value, "u")?, number(value, "v")?])
}

/// A plane or sketch frame from the row's `origin`, `normal`, and `u_axis`.
pub(super) fn frame(value: &Value) -> Option<Value> {
    let origin = field3(value, "origin")?;
    let normal = field3(value, "normal")?;
    let x_axis = field3(value, "u_axis")?;
    Some(
        json!({"origin": origin, "x_axis": x_axis, "y_axis": cross(normal, x_axis),
        "normal": normal}),
    )
}

/// How far past a full turn the range of an ellipse may reach by rounding.
const TURN_ROUNDING: f64 = 1e-9;

/// The letters of a text whose place and size are known. What the row leaves out is `null`.
fn letters(row: &Value) -> Option<Value> {
    let place = row.get("placement")?;
    // `native` stands for a side only the source knows.
    let side = |key: &str| {
        row.get(key).and_then(kind).map(|side| match side {
            "native" => "not_described",
            named => named,
        })
    };
    Some(json!({"kind": "text", "says": text(row, "text")?,
        "at": place.get("anchor").and_then(point2)?, "angle": number(place, "rotation")?,
        "font": text(row, "font_family"), "height": number(row, "height")?,
        "weight": number(row, "font_weight"),
        "italic": row.get("italic").and_then(Value::as_bool),
        "width_factor": number(row, "width_factor"),
        "horizontal": side("horizontal_alignment"), "vertical": side("vertical_alignment")}))
}

/// A curve or a surface that has no description, and why. `known` are the kinds this schema has.
fn unread(native: &str, known: &[&str], what: &str) -> Value {
    let reason = if native == "transformed" {
        "its placement can't be read, or gives it a shape we have no description for".to_owned()
    } else if known.contains(&native) {
        format!(
            "the file doesn't state everything about this {what}, or states a value we can't use"
        )
    } else {
        format!("dutchman.history/1 has no description for this kind of {what} yet")
    };
    json!({"kind": "unread", "source_kind": native, "reason": reason})
}

const FLAT: &[&str] = &[
    "point",
    "line",
    "reference_line",
    "circle",
    "arc",
    "ellipse",
    "parabola",
    "hyperbola",
    "nurbs",
    "text",
];
const CURVES: &[&str] = &[
    "line",
    "circle",
    "ellipse",
    "parabola",
    "hyperbola",
    "nurbs",
    "polyline",
];
const SURFACES: &[&str] = &["plane", "cylinder", "sphere", "torus"];

/// A sketch curve.
pub(super) fn flat_curve(row: &Value) -> Value {
    let p = |key: &str| row.get(key).and_then(point2);
    let n = |key: &str| number(row, key);
    let bounds = || {
        let [from, to] = row.get("bounds")?.as_array()?.as_slice() else {
            return None;
        };
        let (from, to) = (from.as_f64()?, to.as_f64()?);
        // `from` is below `to` in every row, so a range the other way isn't guessed at.
        (from.is_finite() && to.is_finite() && from < to).then_some((from, to))
    };
    let native = kind(row).unwrap_or("unknown");
    let read = match native {
        "point" => p("position").map(|at| json!({"kind": "point", "at": at})),
        "line" => p("start")
            .zip(p("end"))
            .map(|(start, end)| json!({"kind": "line", "start": start, "end": end})),
        "reference_line" => p("origin")
            .zip(p("direction"))
            .map(|(at, along)| json!({"kind": "infinite_line", "through": at, "direction": along})),
        "circle" => p("center")
            .zip(n("radius"))
            .map(|(center, radius)| json!({"kind": "circle", "center": center, "radius": radius})),
        "arc" => (|| {
            let from = n("start_angle")?;
            // The end is the first turn past the start, so `from` is always below `to`.
            let turn = (n("end_angle")? - from).rem_euclid(std::f64::consts::TAU);
            // Equal ends could be a full turn or nothing.
            if turn <= 0.0 {
                return None;
            }
            Some(
                json!({"kind": "arc", "center": p("center")?, "radius": n("radius")?,
                "from": from, "to": from + turn}),
            )
        })(),
        "ellipse" => (|| {
            let mut out = json!({"kind": "ellipse", "center": p("center")?,
                "major_angle": n("major_angle")?, "major_radius": n("major_radius")?,
                "minor_radius": n("minor_radius")?});
            if row.get("bounds").is_some_and(|bounds| !bounds.is_null()) {
                let (from, to) = bounds()
                    .filter(|(from, to)| to - from <= std::f64::consts::TAU + TURN_ROUNDING)?;
                let fields = out.as_object_mut()?;
                fields.insert("from".into(), json!(from));
                fields.insert("to".into(), json!(to));
            }
            Some(out)
        })(),
        "parabola" => (|| {
            let (from, to) = bounds()?;
            Some(json!({"kind": "parabola", "vertex": p("vertex")?,
                "axis_angle": n("axis_angle")?, "focal_length": n("focal_length")?,
                "from": from, "to": to}))
        })(),
        "hyperbola" => (|| {
            let (from, to) = bounds()?;
            Some(json!({"kind": "hyperbola", "center": p("center")?,
                "major_angle": n("major_angle")?, "major_radius": n("major_radius")?,
                "minor_radius": n("minor_radius")?, "from": from, "to": to}))
        })(),
        "nurbs" => row.get("curve").and_then(|curve| spline(curve, flat_pole)),
        "text" => letters(row),
        _ => None,
    };
    read.unwrap_or_else(|| unread(native, FLAT, "curve"))
}

fn flat_pole(value: &Value) -> Option<Vec<f64>> {
    point2(value).map(|p| p.to_vec())
}

pub(super) fn space_pole(value: &Value) -> Option<Vec<f64>> {
    vector(value).map(|p| p.to_vec())
}

/// A B-spline: degree, the full knot list, the poles, and a weight for each when it is rational.
pub(super) fn spline(curve: &Value, pole: fn(&Value) -> Option<Vec<f64>>) -> Option<Value> {
    let points = curve.pointer("/poles/points")?.as_array()?;
    let rational = curve.get("poles").and_then(kind) == Some("rational");
    let mut poles = Vec::with_capacity(points.len());
    let mut weights = Vec::new();
    for point in points {
        if rational {
            poles.push(pole(point.get("point")?)?);
            weights.push(point.get("weight")?.as_f64()?);
        } else {
            poles.push(pole(point)?);
        }
    }
    let mut out = json!({"kind": "spline", "degree": curve.get("degree")?.as_u64()?,
        "knots": curve.get("knots")?, "poles": poles,
        "periodic": curve.get("periodic").and_then(Value::as_bool) == Some(true)});
    if rational {
        out.as_object_mut()?
            .insert("weights".into(), json!(weights));
    }
    Some(out)
}

/// Straight steps from point to point. `within` is how far (mm) the source says they stay from
/// the curve they stand for.
fn polyline(row: &Value) -> Option<Value> {
    let samples = row.get("samples")?;
    let (points, parameters) = if kind(samples)? == "parameterized" {
        let mut points = Vec::new();
        let mut parameters = Vec::new();
        for vertex in rows(samples, "vertices") {
            points.push(field3(vertex, "point")?);
            parameters.push(number(vertex, "parameter")?);
        }
        (points, Some(parameters))
    } else {
        let points = samples.get("points")?.as_array()?;
        let points = points.iter().map(vector).collect::<Option<Vec<P3>>>()?;
        (points, None)
    };
    if points.len() < 2 {
        return None;
    }
    let mut out = json!({"kind": "polyline", "points": points,
        "within": number(row, "chordal_deflection")});
    if let Some(parameters) = parameters {
        out.as_object_mut()?
            .insert("parameters".into(), json!(parameters));
    }
    Some(out)
}

/// A curve as [`curve`] describes it, moved by the three rows of an affine placement. `None` for
/// a placement that would make another kind of curve of it.
fn moved(mut curve: Value, placement: &Value) -> Option<Value> {
    let mut turn = [[0.0; 3]; 3];
    let mut shift = [0.0; 3];
    let stated = placement.as_array().filter(|rows| rows.len() == 3)?;
    for ((row, turn), shift) in stated.iter().zip(&mut turn).zip(&mut shift) {
        let [x, y, z, w] = row.as_array()?.as_slice() else {
            return None;
        };
        *turn = [x.as_f64()?, y.as_f64()?, z.as_f64()?];
        *shift = w.as_f64()?;
    }
    let turned = |v: P3| turn.map(|row| dot(row, v));
    let placed = |v: P3| along(turned(v), shift, 1.0);
    let shape = text(&curve, "kind")?.to_owned();
    if shape == "unread" {
        return None;
    }
    let [x, y, z] = turn;
    let same = |value: f64, wanted: f64| (value - wanted).abs() <= 1e-9;
    let rigid = [x, y, z].iter().all(|row| same(dot(*row, *row), 1.0))
        && same(dot(x, y), 0.0)
        && same(dot(y, z), 0.0)
        && same(dot(z, x), 0.0);
    // Only the points of a spline or a polyline carry its whole shape.
    if !rigid && !matches!(shape.as_str(), "spline" | "polyline") {
        return None;
    }
    // Parameters run right-handed around the axis, which a mirror turns over.
    let hand = if dot(cross(x, y), z) < 0.0 { -1.0 } else { 1.0 };
    let fields = curve.as_object_mut()?;
    for (key, value) in fields.iter_mut() {
        match key.as_str() {
            "through" | "center" | "vertex" => *value = json!(placed(vector(value)?)),
            "direction" | "x_axis" => *value = json!(turned(vector(value)?)),
            "axis" => *value = json!(along([0.0; 3], turned(vector(value)?), hand)),
            "poles" | "points" => {
                for point in value.as_array_mut()? {
                    *point = json!(placed(vector(point)?));
                }
            }
            _ => {}
        }
    }
    if !rigid && shape == "polyline" {
        // A stretch changes the distance too, by an amount we don't work out.
        fields.insert("within".into(), Value::Null);
    }
    Some(curve)
}

/// The curve an edge runs along. A straight one is unbounded here: its ends belong to the edge.
pub(super) fn curve(row: &Value) -> Value {
    let native = kind(row).unwrap_or("unknown");
    let v = |key: &str| field3(row, key);
    let n = |key: &str| number(row, key);
    let read = match native {
        "line" => v("origin")
            .zip(v("direction"))
            .map(|(at, along)| json!({"kind": "infinite_line", "through": at, "direction": along})),
        "circle" => (|| {
            Some(
                json!({"kind": "circle", "center": v("center")?, "axis": v("axis")?,
                "x_axis": v("ref_direction")?, "radius": n("radius")?}),
            )
        })(),
        "ellipse" => (|| {
            Some(
                json!({"kind": "ellipse", "center": v("center")?, "axis": v("axis")?,
                "x_axis": v("major_direction")?, "major_radius": n("major_radius")?,
                "minor_radius": n("minor_radius")?}),
            )
        })(),
        "parabola" => (|| {
            Some(
                json!({"kind": "parabola", "vertex": v("vertex")?, "axis": v("axis")?,
                "x_axis": v("major_direction")?, "focal_length": n("focal_distance")?}),
            )
        })(),
        "hyperbola" => (|| {
            Some(
                json!({"kind": "hyperbola", "center": v("center")?, "axis": v("axis")?,
                "x_axis": v("major_direction")?, "major_radius": n("major_radius")?,
                "minor_radius": n("minor_radius")?}),
            )
        })(),
        "nurbs" => spline(row, space_pole),
        "polyline" => polyline(row),
        "transformed" => row
            .get("basis")
            .zip(row.get("transform"))
            .and_then(|(basis, rows)| moved(curve(basis), rows)),
        _ => None,
    };
    read.unwrap_or_else(|| unread(native, CURVES, "curve"))
}

/// The surface of a face. `reversed` says the face's outward side is against the surface's own
/// normal. A plane's normal is turned to point out of the body; a curved surface says whether the
/// material is `inside` it (a shaft) or `outside` it (a hole).
pub(super) fn surface(row: &Value, reversed: bool) -> Value {
    let native = kind(row).unwrap_or("unknown");
    let v = |key: &str| field3(row, key);
    let n = |key: &str| number(row, key);
    // A negative radius turns the surface's own normal around.
    let material = |radius: f64| {
        if reversed == (radius < 0.0) {
            "inside"
        } else {
            "outside"
        }
    };
    let read = match native {
        "plane" => v("origin").zip(v("normal")).map(|(origin, normal)| {
            let normal = if reversed {
                along([0.0; 3], normal, -1.0)
            } else {
                normal
            };
            json!({"kind": "plane", "origin": origin, "normal": normal})
        }),
        "cylinder" => (|| {
            let radius = n("radius")?;
            Some(
                json!({"kind": "cylinder", "origin": v("origin")?, "axis": v("axis")?,
                "radius": radius, "material": material(radius)}),
            )
        })(),
        // An elliptical cone has no description here.
        "cone" if n("ratio").is_none_or(|ratio| ratio == 1.0) => (|| {
            Some(
                json!({"kind": "cone", "origin": v("origin")?, "axis": v("axis")?,
                "radius": n("radius")?, "half_angle": n("half_angle")?,
                "material": material(1.0)}),
            )
        })(),
        "sphere" => (|| {
            let radius = n("radius")?;
            Some(
                json!({"kind": "sphere", "center": v("center")?, "radius": radius.abs(),
                "material": material(radius)}),
            )
        })(),
        "torus" => (|| {
            let radius = n("minor_radius")?;
            Some(
                json!({"kind": "torus", "center": v("center")?, "axis": v("axis")?,
                "major_radius": n("major_radius")?, "minor_radius": radius.abs(),
                "material": material(radius)}),
            )
        })(),
        _ => None,
    };
    read.unwrap_or_else(|| {
        // The cones we have no words for are the elliptical ones.
        if native == "cone" && n("ratio").is_some_and(|ratio| ratio != 1.0) {
            unread(native, &[], "surface")
        } else if native == "cone" {
            unread(native, &["cone"], "surface")
        } else {
            unread(native, SURFACES, "surface")
        }
    })
}

/// A point of a spline, by de Boor's recurrence on homogeneous poles.
pub(super) fn spline_point(spline: &Value, t: f64) -> Option<Vec<f64>> {
    let degree = usize::try_from(spline.get("degree")?.as_u64()?).ok()?;
    let knots: Vec<f64> = spline
        .get("knots")?
        .as_array()?
        .iter()
        .filter_map(Value::as_f64)
        .collect();
    let poles = spline.get("poles")?.as_array()?;
    let weights = spline.get("weights").and_then(Value::as_array);
    let count = poles.len();
    if degree == 0 || degree > 25 || count <= degree || knots.len() < count + degree + 1 {
        return None;
    }
    let (low, high) = (*knots.get(degree)?, *knots.get(count)?);
    let t = t.max(low).min(high);
    // The last non-empty span that starts at or before `t`.
    let span = (degree..count).rev().find(|i| {
        knots
            .get(*i)
            .zip(knots.get(i + 1))
            .is_some_and(|(a, b)| *a <= t && a < b)
    })?;
    let mut work: Vec<Vec<f64>> = Vec::with_capacity(degree + 1);
    for i in span - degree..=span {
        let weight = match weights {
            Some(weights) => weights.get(i)?.as_f64()?,
            None => 1.0,
        };
        let mut row: Vec<f64> = poles
            .get(i)?
            .as_array()?
            .iter()
            .filter_map(Value::as_f64)
            .map(|x| x * weight)
            .collect();
        row.push(weight);
        work.push(row);
    }
    for level in 1..=degree {
        for j in (level..=degree).rev() {
            let i = span - degree + j;
            let (a, b) = (*knots.get(i)?, *knots.get(i + degree + 1 - level)?);
            let mix = if b > a { (t - a) / (b - a) } else { 0.0 };
            let before = work.get(j - 1)?.clone();
            for (x, y) in work.get_mut(j)?.iter_mut().zip(before) {
                *x = y * (1.0 - mix) + *x * mix;
            }
        }
    }
    let last = work.get(degree)?;
    let (weight, rest) = last.split_last()?;
    let point: Vec<f64> = rest.iter().map(|x| x / weight).collect();
    point.iter().all(|x| x.is_finite()).then_some(point)
}

/// The parameter range of a spline.
pub(super) fn spline_range(spline: &Value) -> Option<(f64, f64)> {
    let degree = usize::try_from(spline.get("degree")?.as_u64()?).ok()?;
    let count = spline.get("poles")?.as_array()?.len();
    let knots = spline.get("knots")?.as_array()?;
    Some((knots.get(degree)?.as_f64()?, knots.get(count)?.as_f64()?))
}

/// A point of a curve in space: an edge's carrier, as [`curve`] describes it, or a line or an arc
/// of a 3D sketch.
pub(super) fn curve_point(curve: &Value, t: f64) -> Option<P3> {
    match text(curve, "kind")? {
        // A fraction of the way from its start to its end.
        "line" => {
            let (start, end) = (field3(curve, "start")?, field3(curve, "end")?);
            Some(along(start, along(end, start, -1.0), t))
        }
        shape @ ("circle" | "arc" | "ellipse") => {
            let x = field3(curve, "x_axis")?;
            let y = cross(field3(curve, "axis")?, x);
            let (major, minor) = if shape != "ellipse" {
                let radius = number(curve, "radius")?;
                (radius, radius)
            } else {
                (
                    number(curve, "major_radius")?,
                    number(curve, "minor_radius")?,
                )
            };
            let at = along(field3(curve, "center")?, x, major * t.cos());
            Some(along(at, y, minor * t.sin()))
        }
        "parabola" => {
            let x = field3(curve, "x_axis")?;
            let y = cross(field3(curve, "axis")?, x);
            let focal = number(curve, "focal_length")?;
            let at = along(field3(curve, "vertex")?, x, focal * t * t);
            Some(along(at, y, 2.0 * focal * t))
        }
        "hyperbola" => {
            let x = field3(curve, "x_axis")?;
            let y = cross(field3(curve, "axis")?, x);
            let major = number(curve, "major_radius")? * t.cosh();
            let at = along(field3(curve, "center")?, x, major);
            Some(along(at, y, number(curve, "minor_radius")? * t.sinh()))
        }
        "spline" => {
            let point = spline_point(curve, t)?;
            let [x, y, z] = point.as_slice() else {
                return None;
            };
            Some([*x, *y, *z])
        }
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    const UNSTATED: &str =
        "the file doesn't state everything about this curve, or states a value we can't use";

    fn at(x: f64, y: f64, z: f64) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    fn close(a: P3, b: P3) {
        assert!(
            a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9),
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn a_text_says_its_letters_font_size_and_place() {
        let row = json!({"kind": "text", "text": "Ab", "font_family": "Any", "height": 4.0,
            "placement": {"anchor": {"u": 1.0, "v": 2.0}, "rotation": 0.5},
            "font_weight": 700, "horizontal_alignment": {"kind": "center"},
            "vertical_alignment": {"kind": "native"}});
        assert_eq!(
            flat_curve(&row),
            json!({"kind": "text", "says": "Ab", "at": [1.0, 2.0], "angle": 0.5, "font": "Any",
                "height": 4.0, "weight": 700.0, "italic": null, "width_factor": null,
                "horizontal": "center", "vertical": "not_described"})
        );
    }

    #[test]
    fn a_text_without_a_place_or_a_height_is_unread() {
        for row in [
            json!({"kind": "text", "text": "Ab", "height": 4.0}),
            json!({"kind": "text", "text": "Ab",
                "placement": {"anchor": {"u": 1.0, "v": 2.0}, "rotation": 0.0}}),
        ] {
            assert_eq!(
                flat_curve(&row),
                json!({"kind": "unread", "source_kind": "text", "reason": UNSTATED})
            );
        }
    }

    fn ellipse(bounds: Value) -> Value {
        let mut row = json!({"kind": "ellipse", "center": {"u": 1.0, "v": 2.0},
            "major_angle": 0.25, "major_radius": 5.0, "minor_radius": 3.0});
        row["bounds"] = bounds;
        flat_curve(&row)
    }

    #[test]
    fn a_whole_ellipse_and_a_part_of_one_are_told_apart() {
        let whole = json!({"kind": "ellipse", "center": [1.0, 2.0], "major_angle": 0.25,
            "major_radius": 5.0, "minor_radius": 3.0});
        assert_eq!(ellipse(Value::Null), whole);
        let mut part = whole;
        part["from"] = json!(0.5);
        part["to"] = json!(2.0);
        assert_eq!(ellipse(json!([0.5, 2.0])), part);
    }

    #[test]
    fn a_curve_with_a_range_that_cannot_be_read_is_unread() {
        let unread = json!({"kind": "unread", "source_kind": "ellipse", "reason": UNSTATED});
        for bounds in [json!([2.0, 0.5]), json!([0.0, 7.0]), json!([1.0])] {
            assert_eq!(ellipse(bounds), unread);
        }
        let row = json!({"kind": "parabola", "vertex": {"u": 0.0, "v": 0.0}, "axis_angle": 0.0,
            "focal_length": 1.0, "bounds": [1.0, 1.0]});
        assert_eq!(flat_curve(&row)["kind"], "unread");
    }

    #[test]
    fn a_parabola_and_a_hyperbola_in_the_model_have_their_frame_and_their_points() {
        let read = curve(&json!({"kind": "parabola", "vertex": at(1.0, 0.0, 0.0),
            "axis": at(0.0, 0.0, 1.0), "major_direction": at(1.0, 0.0, 0.0),
            "focal_distance": 2.0}));
        assert_eq!(
            read,
            json!({"kind": "parabola", "vertex": [1.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0],
                "x_axis": [1.0, 0.0, 0.0], "focal_length": 2.0})
        );
        close(curve_point(&read, 3.0).unwrap(), [19.0, 12.0, 0.0]);
        let read = curve(&json!({"kind": "hyperbola", "center": at(0.0, 0.0, 5.0),
            "axis": at(0.0, 0.0, 1.0), "major_direction": at(1.0, 0.0, 0.0),
            "major_radius": 3.0, "minor_radius": 4.0}));
        assert_eq!(read["major_radius"], 3.0);
        close(
            curve_point(&read, 1.0).unwrap(),
            [3.0 * 1.0_f64.cosh(), 4.0 * 1.0_f64.sinh(), 5.0],
        );
    }

    #[test]
    fn a_polyline_keeps_its_points_parameters_and_error() {
        let points = [at(0.0, 0.0, 0.0), at(1.0, 0.0, 0.0)];
        let plain = json!({"kind": "polyline",
            "samples": {"kind": "unparameterized", "points": points}});
        assert_eq!(
            curve(&plain),
            json!({"kind": "polyline", "points": [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
                "within": null})
        );
        let [first, last] = points;
        let timed = json!({"kind": "polyline", "chordal_deflection": 0.01,
            "samples": {"kind": "parameterized", "vertices": [
                {"parameter": 0.0, "point": first}, {"parameter": 2.0, "point": last}]}});
        let read = curve(&timed);
        assert_eq!(read["parameters"], json!([0.0, 2.0]));
        assert_eq!(read["within"], 0.01);
    }

    #[test]
    fn a_placed_curve_is_described_where_it_is() {
        let circle = json!({"kind": "circle", "center": at(1.0, 0.0, 0.0),
            "axis": at(0.0, 0.0, 1.0), "ref_direction": at(1.0, 0.0, 0.0), "radius": 2.0});
        let placed = |transform: Value| {
            curve(&json!({"kind": "transformed", "basis": circle, "transform": transform}))
        };
        // A mirror across the plane x = 0, and 3 up.
        let read = placed(json!([
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 3.0]
        ]));
        for t in [0.0, 0.7, 2.0] {
            close(
                curve_point(&read, t).unwrap(),
                [-1.0 - 2.0 * f64::cos(t), 2.0 * f64::sin(t), 3.0],
            );
        }
        // Stretched, it isn't a circle.
        let read = placed(json!([
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ]));
        assert_eq!(read["kind"], "unread");
        assert_eq!(read["source_kind"], "transformed");
        assert!(read["reason"].as_str().unwrap().contains("placement"));
    }

    #[test]
    fn a_curve_of_a_kind_we_do_not_know_keeps_its_name() {
        let row = json!({"kind": "degenerate", "point": at(0.0, 0.0, 0.0)});
        assert_eq!(
            curve(&row),
            json!({"kind": "unread", "source_kind": "degenerate",
                "reason": "dutchman.history/1 has no description for this kind of curve yet"})
        );
    }

    #[test]
    fn a_surface_we_cannot_describe_says_why() {
        let cone = |ratio: f64, radius: Value| {
            let row = json!({"kind": "cone", "origin": at(0.0, 0.0, 0.0),
                "axis": at(0.0, 0.0, 1.0), "radius": radius, "half_angle": 0.5, "ratio": ratio});
            surface(&row, false)
        };
        assert_eq!(cone(1.0, json!(2.0))["kind"], "cone");
        let why = |read: Value| read["reason"].as_str().unwrap().to_owned();
        assert!(why(cone(2.0, json!(2.0))).contains("no description"));
        assert!(why(cone(1.0, Value::Null)).contains("doesn't state everything"));
        let row = json!({"kind": "nurbs"});
        assert!(why(surface(&row, false)).contains("this kind of surface"));
    }
}
