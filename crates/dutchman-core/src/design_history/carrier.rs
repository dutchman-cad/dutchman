//! Carrier-only witnesses are proved against members of the consumer's input state.
use super::json::kind;
use serde_json::{json, Value};

pub(super) fn only(w: &Value) -> bool {
    ["point", "endpoints", "direction"]
        .iter()
        .all(|key| w.get(*key).is_none_or(Value::is_null))
}

fn vector(v: &Value, key: &str) -> Option<[f64; 3]> {
    super::json::vector(v.get(key)?)
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = a;
    let [u, v, w] = b;
    [x - u, y - v, z - w]
}
fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(a, a).sqrt();
    (length.is_finite() && length > 1e-12).then(|| a.map(|x| x / length))
}
fn parallel(a: [f64; 3], b: [f64; 3]) -> bool {
    dot(sub(a, b), sub(a, b)).min(dot(sub(a, b.map(|x| -x)), sub(a, b.map(|x| -x)))) <= 1e-16
}
fn close(a: &Value, b: &Value, depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a
            .as_f64()
            .zip(b.as_f64())
            .is_some_and(|(a, b)| a.is_finite() && b.is_finite() && (a - b).abs() <= 1e-8),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| close(a, b, depth + 1))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, a)| b.get(k).is_some_and(|b| close(a, b, depth + 1)))
        }
        _ => a == b,
    }
}
fn coincides(a: &Value, b: &Value) -> bool {
    if kind(a).is_none() || kind(a) != kind(b) {
        return false;
    }
    let axis = match kind(a) {
        Some("line") => "direction",
        Some("plane") => "normal",
        Some("cylinder") => "axis",
        _ => return close(a, b, 0),
    };
    let Some((u, v)) = vector(a, axis)
        .and_then(unit)
        .zip(vector(b, axis).and_then(unit))
    else {
        return false;
    };
    let Some((p, q)) = vector(a, "origin").zip(vector(b, "origin")) else {
        return false;
    };
    if !parallel(u, v) {
        return false;
    }
    let delta = sub(p, q);
    let distance = if kind(a) == Some("plane") {
        dot(delta, u).abs()
    } else {
        let along = dot(delta, u);
        let perpendicular = sub(delta, u.map(|x| x * along));
        dot(perpendicular, perpendicular).sqrt()
    };
    distance <= 1e-8
        && (kind(a) != Some("cylinder")
            || a.get("radius")
                .zip(b.get("radius"))
                .is_some_and(|(a, b)| close(a, b, 0)))
}

pub(super) fn resolve<'a>(
    carrier: &Value,
    state: &'a Value,
    members: &'a [Value],
    entity: &str,
) -> Result<&'a str, String> {
    let label = kind(carrier).unwrap_or("carrier");
    let rows = state
        .get(format!("{entity}_geometry"))
        .and_then(Value::as_array);
    let matches = |id: &str| {
        rows.is_some_and(|rows| rows.iter().any(|row| {
        if row.get(entity).and_then(Value::as_str)!=Some(id) { return false; }
        if let Some(other) = row.get(if entity=="face" {"surface"} else {"curve"}) { return coincides(carrier,other); }
        // Existing line samples are already in the input body's placement.
        entity=="edge" && row.get("curve_kind").and_then(Value::as_str)==Some("line") && coincides(carrier,&json!({"kind":"line","origin":row.get("start"),"direction":row.get("tangent")}))
    }))
    };
    let mut candidates = members
        .iter()
        .filter_map(Value::as_str)
        .filter(|id| matches(id));
    let id = candidates
        .next()
        .ok_or_else(|| format!("its witness {label} matches no {entity} of the input body"))?;
    if candidates.next().is_some() {
        return Err(format!(
            "its witness {label} matches more than one {entity} of the input body"
        ));
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn box_line_carrier_is_unique_and_collinear_edges_are_ambiguous() {
        let line = json!({"kind":"line","origin":{"x":0.,"y":0.,"z":0.},"direction":{"x":1.,"y":0.,"z":0.}});
        let mut state = json!({"edge_geometry":[{"edge":"box-bottom","curve":line},{"edge":"collinear","curve":line}]});
        assert_eq!(
            resolve(&line, &state, &[json!("box-bottom")], "edge").unwrap(),
            "box-bottom"
        );
        assert!(resolve(
            &line,
            &state,
            &[json!("box-bottom"), json!("collinear")],
            "edge"
        )
        .unwrap_err()
        .contains("more than one edge"));
        state["edge_geometry"][0]["curve"]["origin"]["y"] = json!(5.);
        assert!(resolve(&line, &state, &[json!("box-bottom")], "edge")
            .unwrap_err()
            .contains("matches no edge"));
        assert!(resolve(&line, &state, &[json!("final-only")], "edge").is_err());
    }
    #[test]
    fn plane_and_cylinder_carriers_map_only_unique_input_faces() {
        for surface in [
            json!({"kind":"plane","origin":{"x":0.,"y":0.,"z":0.},"normal":{"x":0.,"y":0.,"z":1.}}),
            json!({"kind":"cylinder","origin":{"x":0.,"y":0.,"z":0.},"axis":{"x":0.,"y":0.,"z":1.},"radius":3.}),
        ] {
            let state = json!({"face_geometry":[{"face":"input","surface":surface},{"face":"other","surface":surface}]});
            assert_eq!(
                resolve(&surface, &state, &[json!("input")], "face").unwrap(),
                "input"
            );
            assert!(
                resolve(&surface, &state, &[json!("input"), json!("other")], "face")
                    .unwrap_err()
                    .contains("more than one face")
            );
        }
    }
}
