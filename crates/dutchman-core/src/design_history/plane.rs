//! Evaluate only constructions that explicitly fix a local origin and both axes.
//! Incidence with a face, three points, or a mid-plane alone does not fix that frame.
use serde_json::{json, Value};

use super::json::{kind, number, payload, vector, xyz};

type V = [f64; 3];
fn cross([a, b, c]: V, [d, e, f]: V) -> V {
    [b * f - c * e, c * d - a * f, a * e - b * d]
}
fn dot(a: V, b: V) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
fn unit(v: V) -> Option<V> {
    let length = dot(v, v).sqrt();
    (length.is_finite() && length > 1e-12).then(|| v.map(|c| c / length))
}
fn triple(value: &Value) -> Option<V> {
    Some([
        number(value.get("x")?).ok()?,
        number(value.get("y")?).ok()?,
        number(value.get("z")?).ok()?,
    ])
}

pub(super) fn resolve(construction: &Value) -> Option<Value> {
    // Do not interpret source methods, solution branches, or configuration overrides.
    if construction.get("mode").is_some() || construction.get("solution").is_some() {
        return None;
    }
    let inputs = construction.get("inputs")?.as_array()?;
    if inputs.len() != 3 {
        return None;
    }
    let (mut origin, mut x, mut y) = (None, None, None);
    for input in inputs {
        let role = input.get("role")?;
        let subject = role.get("subject")?.as_str()?;
        let relation = kind(role.get("relation")?)?;
        let reference = input.get("reference");
        let value = input.get("value");
        let target = match subject {
            "origin" => &mut origin,
            "x_axis" => &mut x,
            "y_axis" => &mut y,
            _ => return None,
        };
        if target.is_some() {
            return None;
        }
        *target = Some(match (subject, relation, reference, value) {
            ("origin", "coordinates", None, Some(v))
                if kind(v) == Some("position") && input.get("reversed").is_none() =>
            {
                triple(payload(v))?
            }
            ("origin", "coincident", Some(r), None)
                if kind(r) == Some("built")
                    && kind(payload(r)) == Some("point")
                    && input.get("reversed").is_none() =>
            {
                vector(payload(r).get("resolved")?)?
            }
            ("x_axis" | "y_axis", "parallel", Some(r), None)
                if kind(r) == Some("built") && kind(payload(r)) == Some("direction") =>
            {
                let direction = unit(vector(payload(r).get("resolved")?)?)?;
                if input.get("reversed").and_then(Value::as_bool) == Some(true) {
                    direction.map(|v| -v)
                } else {
                    direction
                }
            }
            _ => return None,
        });
    }
    let mut origin = origin?;
    let mut x = unit(x?)?;
    let mut y = unit(y?)?;
    if dot(x, y).abs() > 1e-9 {
        return None;
    }
    let mut normal = unit(cross(x, y))?;
    for step in construction.get("after")?.as_array()? {
        let operation = kind(step)?;
        let step = payload(step);
        let axis = match step.get("axis")?.as_str()? {
            "x" => x,
            "y" => y,
            "z" => normal,
            _ => return None,
        };
        match operation {
            "translate" => {
                let distance = number(step.get("distance")?).ok()?;
                for (coordinate, component) in origin.iter_mut().zip(axis) {
                    *coordinate += component * distance;
                }
            }
            "rotate" => {
                let angle = number(step.get("angle")?).ok()?;
                let rotate = |v: V| {
                    let c = cross(axis, v);
                    let d = dot(axis, v) * (1.0 - angle.cos());
                    let mut result = [0.0; 3];
                    for (((out, v), c), a) in result.iter_mut().zip(v).zip(c).zip(axis) {
                        *out = v * angle.cos() + c * angle.sin() + a * d;
                    }
                    result
                };
                x = rotate(x);
                y = rotate(y);
                normal = unit(cross(x, y))?;
            }
            _ => return None,
        }
    }
    origin
        .iter()
        .all(|v| v.is_finite())
        .then(|| json!({"origin":xyz(origin),"normal":xyz(normal),"x_axis":xyz(x)}))
}
