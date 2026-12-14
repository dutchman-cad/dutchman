//! Recover an unstated symmetric measure only from the feature's own new cap planes.
use super::{
    json::{kind, vector},
    parameters::Binder,
    states::StateIndex,
};
use serde_json::{json, Value};

pub(super) fn resolve(design: &mut Value, states: &StateIndex<'_>) {
    let snapshot = design.clone();
    let binder = Binder::new(&snapshot);
    let Some(features) = design.get_mut("features").and_then(Value::as_array_mut) else {
        return;
    };
    for feature in features {
        let Some(id) = feature.get("id").and_then(Value::as_str) else {
            continue;
        };
        if feature
            .pointer("/definition/operation/kind")
            .and_then(Value::as_str)
            != Some("extrude")
        {
            continue;
        }
        let Some(op) = feature.pointer("/definition/operation/value") else {
            continue;
        };
        let Some(span) = op.get("span") else { continue };
        if kind(span) != Some("symmetric")
            || span
                .get("measure")
                .is_some_and(|m| !m.is_null() && m.as_str() != Some("unstated"))
        {
            continue;
        }
        if op.pointer("/origin/kind").and_then(Value::as_str) != Some("profile_plane")
            || op.pointer("/direction/kind").and_then(Value::as_str) != Some("profile_normal")
        {
            continue;
        }
        let Some(picks) = op.pointer("/profile/picks/value").and_then(Value::as_array) else {
            continue;
        };
        let [pick] = picks.as_slice() else { continue };
        if pick.pointer("/target/kind").and_then(Value::as_str) != Some("sketch") {
            continue;
        }
        let Some(sketch) = snapshot
            .get("sketches")
            .and_then(Value::as_array)
            .and_then(|rows| {
                rows.iter()
                    .find(|s| s.get("id") == pick.pointer("/target/value"))
            })
        else {
            continue;
        };
        if sketch.pointer("/plane/kind").and_then(Value::as_str) != Some("placed") {
            continue;
        }
        let Some(frame) = sketch.pointer("/plane/resolved") else {
            continue;
        };
        let Some(amount) = span.get("amount").and_then(|a| binder.number(a).ok()) else {
            continue;
        };
        let Some((before, after)) = states.symmetric_states(id) else {
            continue;
        };
        if let Some(measure) = prove(&before, &after, frame, amount) {
            if let Some(span) = feature
                .pointer_mut("/definition/operation/value/span")
                .and_then(Value::as_object_mut)
            {
                span.insert("measure".into(), json!(measure));
            }
        }
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
fn prove(before: &Value, after: &Value, frame: &Value, amount: f64) -> Option<&'static str> {
    let origin = vector(frame.get("origin")?)?;
    let normal = vector(frame.get("z_axis")?)?;
    if !origin.into_iter().chain(normal).all(f64::is_finite)
        || !amount.is_finite()
        || amount <= 0.0
        || (dot(normal, normal) - 1.0).abs() > 1e-10
    {
        return None;
    }
    // Stored surfaces are in body coordinates. Do not compare different placements.
    let identity = serde_json::to_value(cadmpeg_ir::transform::Transform::identity()).ok()?;
    for state in [before, after] {
        if state.get("bodies")?.as_array()?.iter().any(|b| {
            b.get("transform")
                .is_some_and(|t| !t.is_null() && t != &identity)
        }) {
            return None;
        }
    }
    let old = before.get("faces")?.as_array()?;
    let faces = after.get("faces")?.as_array()?;
    let surfaces = after.get("surfaces")?.as_array()?;
    if faces.len() > 10_000 || old.len() > 10_000 || surfaces.len() > 10_000 {
        return None;
    }
    let old_ids: std::collections::BTreeSet<&str> = old
        .iter()
        .map(|face| face.get("id")?.as_str())
        .collect::<Option<_>>()?;
    let surface_by_id: std::collections::BTreeMap<&str, &Value> = surfaces
        .iter()
        .map(|surface| Some((surface.get("id")?.as_str()?, surface)))
        .collect::<Option<_>>()?;
    if surface_by_id.len() != surfaces.len() {
        return None;
    }
    let mut distances = Vec::new();
    for face in faces {
        if old_ids.contains(face.get("id")?.as_str()?) {
            continue;
        }
        let surface = surface_by_id
            .get(face.get("surface")?.as_str()?)?
            .pointer("/geometry/value")?;
        if kind(surface) != Some("plane") {
            continue;
        }
        let n = vector(surface.get("normal")?)?;
        if !n.into_iter().all(f64::is_finite)
            || (dot(n, n) - 1.0).abs() > 1e-10
            || (dot(n, normal).abs() - 1.0).abs() > 1e-10
        {
            continue;
        }
        let p = vector(surface.get("origin")?)?;
        let d = dot(p, normal) - dot(origin, normal);
        if !d.is_finite() {
            return None;
        }
        if !distances.iter().any(|v: &f64| (*v - d).abs() <= 1e-7) {
            distances.push(d);
        }
    }
    let [a, b] = distances.as_slice() else {
        return None;
    };
    if (a + b).abs() > 1e-7 || a * b >= 0.0 {
        return None;
    }
    let half = a.abs();
    if (2.0 * half - amount).abs() <= 1e-7 {
        Some("whole")
    } else if (half - amount).abs() <= 1e-7 {
        Some("half")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn state(a: f64, b: f64) -> Value {
        json!({"bodies":[],"faces":[{"id":"a","surface":"s"},{"id":"b","surface":"t"}],
            "surfaces":[{"id":"s","geometry":{"value":{"kind":"plane","origin":[0,0,a],"normal":[0,0,1]}}},
            {"id":"t","geometry":{"value":{"kind":"plane","origin":[0,0,b],"normal":[0,0,-1]}}}]})
    }
    #[test]
    fn new_centered_caps_distinguish_whole_and_half_without_names() {
        let before = json!({"bodies":[],"faces":[]});
        let frame = json!({"origin":[0,0,0],"z_axis":[0,0,1]});
        assert_eq!(
            prove(&before, &state(-3.0, 3.0), &frame, 6.0),
            Some("whole")
        );
        assert_eq!(prove(&before, &state(-6.0, 6.0), &frame, 6.0), Some("half"));
        assert_eq!(prove(&before, &state(-3.0, 4.0), &frame, 6.0), None);
        assert_eq!(
            prove(&state(-3.0, 3.0), &state(-3.0, 3.0), &frame, 6.0),
            None
        );
        assert_eq!(prove(&before, &state(-2.0, 2.0), &frame, 6.0), None);
        let mut moved = state(-3.0, 3.0);
        moved["bodies"] = json!([{"transform":{"translation":[0,0,1]}}]);
        assert_eq!(prove(&before, &moved, &frame, 6.0), None);
        let mut ambiguous = state(-3.0, 3.0);
        ambiguous["faces"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"c","surface":"u"}));
        ambiguous["surfaces"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"u","geometry":{"value":{
            "kind":"plane","origin":[0,0,9],"normal":[0,0,1]}}}));
        assert_eq!(prove(&before, &ambiguous, &frame, 6.0), None);
    }
}
