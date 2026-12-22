//! Carrier-only edge witnesses are proved against the consumer's input state.
use super::json::kind;
use serde_json::{json, Value};

pub(super) fn only(w: &Value) -> bool {
    w.as_object().is_some_and(|fields| {
        fields
            .keys()
            .all(|key| matches!(key.as_str(), "curves" | "point" | "endpoints" | "direction"))
    }) && ["point", "endpoints", "direction"]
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
// None means that a carrier is not readable enough to contradict an identity.
fn coincides(a: &Value, b: &Value) -> Option<bool> {
    fn readable(c: &Value) -> Option<(&str, [f64; 3], [f64; 3], f64)> {
        let k = kind(c)?;
        let (origin, axis, radius) = match k {
            "line" => ("origin", "direction", 0.0),
            "circle" => (
                "center",
                "axis",
                c.get("radius")?
                    .as_f64()
                    .filter(|r| r.is_finite() && *r > 0.0)?,
            ),
            _ => return None,
        };
        Some((k, vector(c, origin)?, unit(vector(c, axis)?)?, radius))
    }
    let (ka, p, u, ra) = readable(a)?;
    let (kb, q, v, rb) = readable(b)?;
    if ka != kb || !parallel(u, v) {
        return Some(false);
    }
    let delta = sub(p, q);
    let distance = if ka == "line" {
        let perpendicular = sub(delta, u.map(|x| x * dot(delta, u)));
        dot(perpendicular, perpendicular).sqrt()
    } else {
        dot(delta, delta).sqrt()
    };
    Some(distance <= 1e-8 && (ra - rb).abs() <= 1e-8)
}
fn geometry(row: &Value) -> Option<Value> {
    row.pointer("/carrier/curve")
        .or_else(|| row.get("curve"))
        .cloned()
        .or_else(|| {
            (row.get("curve_kind").and_then(Value::as_str) == Some("line")).then(
                || json!({"kind":"line","origin":row.get("start"),"direction":row.get("tangent")}),
            )
        })
}
pub(super) fn check_identity<'a>(
    pick: &Value,
    state: &Value,
    id: &'a str,
) -> Result<&'a str, String> {
    if let Some(witness) = pick.get("witness").filter(|w| only(w)) {
        if let Some([curve]) = witness
            .get("curves")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        {
            if state
                .get("edge_geometry")
                .and_then(Value::as_array)
                .is_some_and(|rows| {
                    rows.iter()
                        .filter(|row| row.get("edge").and_then(Value::as_str) == Some(id))
                        .filter_map(geometry)
                        .any(|stored| coincides(curve, &stored) == Some(false))
                })
            {
                return Err("its edge identity and stored input carrier disagree".into());
            }
        }
    }
    Ok(id)
}
pub(super) fn resolve<'a>(
    carrier: &Value,
    state: &'a Value,
    members: &'a [Value],
) -> Result<&'a str, String> {
    let rows = state.get("edge_geometry").and_then(Value::as_array);
    if members.len() > 10_000 || rows.is_some_and(|rows| rows.len() > 10_000) {
        return Err("its input topology exceeds the blend resolution limit".into());
    }
    let label = kind(carrier).unwrap_or("carrier");
    let mut candidates = members.iter().filter_map(Value::as_str).filter(|id| {
        rows.is_some_and(|rows| {
            rows.iter().any(|row| {
                row.get("edge").and_then(Value::as_str) == Some(*id)
                    && geometry(row).is_some_and(|stored| coincides(carrier, &stored) == Some(true))
            })
        })
    });
    let id = candidates
        .next()
        .ok_or_else(|| format!("its witness {label} matches no edge of the input body"))?;
    if candidates.next().is_some() {
        return Err(format!(
            "its witness {label} matches more than one edge of the input body"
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
            resolve(&line, &state, &[json!("box-bottom")]).unwrap(),
            "box-bottom"
        );
        assert!(
            resolve(&line, &state, &[json!("box-bottom"), json!("collinear")])
                .unwrap_err()
                .contains("more than one edge")
        );
        state["edge_geometry"][0]["curve"]["origin"]["y"] = json!(5.);
        assert!(resolve(&line, &state, &[json!("box-bottom")])
            .unwrap_err()
            .contains("matches no edge"));
        assert!(resolve(&line, &state, &[json!("final-only")]).is_err());
    }
}
