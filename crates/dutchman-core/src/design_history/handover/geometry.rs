//! Curves, surfaces, and frames under this schema's own names, with points as plain arrays.

use serde_json::{json, Value};

use super::super::json::{kind, text, vector};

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

/// A sketch curve.
pub(super) fn flat_curve(row: &Value) -> Value {
    let p = |key: &str| row.get(key).and_then(point2);
    let n = |key: &str| number(row, key);
    let bounds = || {
        let [from, to] = row.get("bounds")?.as_array()?.as_slice() else {
            return None;
        };
        Some((from.as_f64()?, to.as_f64()?))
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
            if let (Some((from, to)), Some(fields)) = (bounds(), out.as_object_mut()) {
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
        _ => None,
    };
    read.unwrap_or_else(|| json!({"kind": "unread", "source_kind": native}))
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
        "nurbs" => spline(row, space_pole),
        _ => None,
    };
    read.unwrap_or_else(|| json!({"kind": "unread", "source_kind": native}))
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
    read.unwrap_or_else(|| json!({"kind": "unread", "source_kind": native}))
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
