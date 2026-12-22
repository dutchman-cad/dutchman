//! Conservative geometric settlement of explicitly ambiguous source picks.
use super::json::{kind, payload, text, vector};
use serde_json::{json, Value};

pub(super) const NOTE: &str =
    "the edge was chosen from several candidates on one tangent chain, which give the same blend";
pub(super) const ELIMINATION_NOTE: &str =
    "the edge was chosen because the other candidates have no blend face along them";
const REFUSAL: &str = "one of its edge picks did not resolve to a single edge in its input state: several candidate edges remained, which is not supported yet";

pub(super) fn contains(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.values().any(contains),
        Value::Array(rows) => rows.iter().any(contains),
        Value::String(s) => s == "multiple_candidates",
        _ => false,
    }
}

pub(super) fn settle_bound(
    operation: &mut Value,
    feature: &str,
    states: &[Value],
    assumed: &mut [bool; 2],
    binder: Option<&super::parameters::Binder<'_>>,
) -> Result<bool, String> {
    if !contains(operation) {
        return Ok(false);
    }
    if states.len() > 10_000 {
        return Err(REFUSAL.into());
    }
    let original = operation.clone();
    let mut used = std::collections::HashSet::new();
    walk(operation, feature, states, assumed, &mut used, None, binder)?;
    Ok(*operation != original)
}

#[cfg(test)]
fn settle(
    operation: &mut Value,
    feature: &str,
    states: &[Value],
    assumed: &mut bool,
) -> Result<bool, String> {
    let mut notes = [false; 2];
    let result = settle_bound(operation, feature, states, &mut notes, None);
    *assumed = notes.into_iter().any(|note| note);
    result
}

fn walk(
    value: &mut Value,
    feature: &str,
    states: &[Value],
    assumed: &mut [bool; 2],
    used: &mut std::collections::HashSet<String>,
    radius: Option<f64>,
    binder: Option<&super::parameters::Binder<'_>>,
) -> Result<(), String> {
    let radius = stated_radius(value, binder).or(radius);
    if value.get("picks").is_some() && contains(value) {
        let mut matching = states.iter().filter(|s| {
            text(s, "input_of") == Some(feature)
                && match value.pointer("/at/kind").and_then(Value::as_str) {
                    Some("input") => s.get("selection_at").is_none(),
                    Some("pinned") => s.get("selection_at") == value.get("at"),
                    _ => false,
                }
        });
        let state = matching.next().ok_or(REFUSAL)?;
        if matching.next().is_some() {
            return Err(REFUSAL.into());
        }
        let path = if value.pointer("/picks/kind").and_then(Value::as_str) == Some("named") {
            "/picks/value"
        } else {
            "/picks/value/resolved"
        };
        let picks = value
            .pointer_mut(path)
            .and_then(Value::as_array_mut)
            .filter(|p| p.len() <= 256)
            .ok_or(REFUSAL)?;
        let mut options = Vec::new();
        for pick in picks.iter() {
            if !contains(pick) {
                if pick.pointer("/resolution/kind").and_then(Value::as_str) != Some("alias") {
                    let members = state
                        .get("edges")
                        .and_then(Value::as_array)
                        .ok_or(REFUSAL)?;
                    let id = super::ops::resolve_blend_edge(pick, state, members)?;
                    options.push(vec![id.to_owned()]);
                } else {
                    options.push(Vec::new());
                }
                continue;
            }
            let resolution = pick.get("resolution").ok_or(REFUSAL)?;
            let details = resolution.get("value").unwrap_or(resolution);
            if text(details, "reason") != Some("multiple_candidates") {
                return Err(REFUSAL.into());
            }
            let candidates = details
                .get("candidates")
                .and_then(Value::as_array)
                .filter(|r| r.len() >= 2 && r.len() <= 256)
                .ok_or(REFUSAL)?;
            let ids: Option<Vec<&str>> = candidates
                .iter()
                .map(|r| {
                    (kind(r) == Some("edge"))
                        .then(|| payload(r).as_str())
                        .flatten()
                })
                .collect();
            let ids = ids.ok_or(REFUSAL)?;
            let members = state
                .get("edges")
                .and_then(Value::as_array)
                .filter(|r| r.len() <= 10_000)
                .ok_or(REFUSAL)?;
            if ids
                .iter()
                .any(|id| !members.iter().any(|m| m.as_str() == Some(id)))
            {
                return Err(REFUSAL.into());
            }
            // Connectivity alone does not prove the operation propagates across these seeds.
            let survivors = {
                // None is an unmodeled kind or incomplete evidence, never disproof.
                let evidence: Vec<_> = ids
                    .iter()
                    .map(|id| (*id, seed(state, id, radius)))
                    .collect();
                let remaining: Vec<_> = evidence
                    .iter()
                    .filter(|(_, proof)| *proof != Some(false))
                    .map(|(id, _)| (*id).to_owned())
                    .collect();
                if remaining.len() != 1 {
                    return Err(REFUSAL.into());
                }
                if evidence.iter().any(|(_, proof)| proof.is_none()) {
                    if let Some(note) = assumed.get_mut(1) {
                        *note = true;
                    }
                }
                remaining
            };
            if survivors.is_empty() {
                return Err(REFUSAL.into());
            }
            options.push(survivors);
        }
        let assignment = unique_assignment(&options, used).ok_or(REFUSAL)?;
        for (pick, chosen) in picks.iter_mut().zip(assignment) {
            let Some(chosen) = chosen else {
                continue;
            };
            used.insert(chosen.clone());
            if !contains(pick) {
                continue;
            }
            let fields = pick.as_object_mut().ok_or(REFUSAL)?;
            fields.remove("resolution");
            fields.insert("resolved".into(), json!([{"kind":"edge","value":chosen}]));
        }
        return Ok(());
    }
    match value {
        Value::Object(fields) => {
            for child in fields.values_mut() {
                walk(child, feature, states, assumed, used, radius, binder)?;
            }
        }
        Value::Array(rows) => {
            for child in rows {
                walk(child, feature, states, assumed, used, radius, binder)?;
            }
        }
        _ => {}
    }
    Ok(())
}
// Stop after two solutions, and refuse if the search budget is exhausted.
fn unique_assignment(
    options: &[Vec<String>],
    used: &std::collections::HashSet<String>,
) -> Option<Vec<Option<String>>> {
    fn visit(
        options: &[Vec<String>],
        used: &mut std::collections::HashSet<String>,
        path: &mut Vec<Option<String>>,
        answers: &mut Vec<Vec<Option<String>>>,
        budget: &mut usize,
    ) {
        if *budget == 0 || answers.len() > 1 {
            return;
        }
        *budget -= 1;
        let Some(row) = options.get(path.len()) else {
            answers.push(path.clone());
            return;
        };
        if row.is_empty() {
            path.push(None);
            visit(options, used, path, answers, budget);
            path.pop();
        } else {
            for id in row {
                if used.insert(id.clone()) {
                    path.push(Some(id.clone()));
                    visit(options, used, path, answers, budget);
                    path.pop();
                    used.remove(id);
                }
            }
        }
    }
    let mut answers = Vec::new();
    let mut budget = 100_000;
    visit(
        options,
        &mut used.clone(),
        &mut Vec::new(),
        &mut answers,
        &mut budget,
    );
    if budget == 0 || answers.len() != 1 {
        return None;
    }
    answers.pop()
}
fn stated_radius(value: &Value, binder: Option<&super::parameters::Binder<'_>>) -> Option<f64> {
    let size = value.pointer("/section/size").or_else(|| value.get("size"));
    let radius = if let Some(size) = size {
        (kind(size) == Some("radius")).then_some(payload(size))?
    } else {
        let radius = value.get("radius")?;
        if kind(radius) != Some("constant") {
            return None;
        }
        radius.get("radius")?
    };
    let r = binder
        .and_then(|b| b.number(radius).ok())
        .or_else(|| radius.as_f64())
        .or_else(|| {
            (kind(radius) == Some("literal"))
                .then(|| payload(radius).as_f64())
                .flatten()
        })?;
    (r.is_finite() && r > 0.).then_some(r)
}
fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let n = dot(v, v).sqrt();
    (n.is_finite() && n > 0.).then(|| v.map(|x| x / n))
}
fn parallel(a: [f64; 3], b: [f64; 3]) -> bool {
    (1. - dot(a, b).abs()).abs() <= 1e-6
}
fn seed(state: &Value, id: &str, radius: Option<f64>) -> Option<bool> {
    fn bounded(value: &Value) -> bool {
        match value {
            Value::Number(n) => n.as_f64().is_some_and(|n| n.is_finite() && n.abs() <= 1e50),
            Value::Array(rows) => rows.iter().all(bounded),
            Value::Object(fields) => fields.values().all(bounded),
            _ => true,
        }
    }
    let r = radius?;
    if !r.is_finite() || r <= 0. || r > 1e50 || !bounded(state) {
        return None;
    }
    let edge = sample(state, id)?;
    let after = state.get("blend_after")?;
    let old = state.get("faces")?.as_array()?;
    let faces = after.get("faces")?.as_array()?;
    let geometry = after.get("face_geometry")?.as_array()?;
    if geometry.len() > 10_000 {
        return None;
    }
    let a = vector(edge.get("start")?)?;
    let b = vector(edge.get("end")?)?;
    // Planes and longitudinal cylinders give a constant computable dihedral.
    if text(edge, "curve_kind") == Some("circle") {
        return circular_seed(state, edge, after, r);
    }
    if text(edge, "curve_kind") != Some("line") {
        return None;
    }
    let direction = unit(sub(b, a))?;
    let length = dot(sub(b, a), direction);
    if !length.is_finite() || length <= 0. {
        return None;
    }
    let beside = edge.get("faces")?.as_array()?;
    if beside.len() != 2 {
        return None;
    }
    let normals: Option<Vec<_>> = beside
        .iter()
        .map(|f| {
            let face = state
                .get("face_geometry")?
                .as_array()?
                .iter()
                .find(|row| row.get("face") == Some(f))?;
            let surface = face.get("surface")?;
            let n = match text(surface, "kind")? {
                "plane" => unit(vector(surface.get("normal")?)?)?,
                "cylinder" => {
                    let axis = unit(vector(surface.get("axis")?)?)?;
                    if !parallel(axis, direction) {
                        return None;
                    }
                    let offset = sub(a, vector(surface.get("origin")?)?);
                    let projection = dot(offset, axis);
                    unit(sub(offset, axis.map(|x| x * projection)))?
                }
                _ => return None,
            };
            Some(if face.get("reversed").and_then(Value::as_bool)? {
                n.map(|x| -x)
            } else {
                n
            })
        })
        .collect();
    let normals = normals?;
    let cosine = dot(*normals.first()?, *normals.get(1)?).clamp(-1., 1.);
    let half_sine = ((1. + cosine) / 2.).sqrt();
    if half_sine <= 1e-6 {
        return None;
    }
    let distance = r / half_sine;
    if !distance.is_finite() {
        return None;
    }
    for face in geometry {
        let f = face.get("face")?;
        if old.contains(f) || !faces.contains(f) {
            continue;
        }
        let surface = face.get("surface")?;
        if text(surface, "kind") != Some("cylinder") {
            continue;
        }
        let axis = unit(vector(surface.get("axis")?)?)?;
        if !parallel(axis, direction) {
            continue;
        }
        if (surface.get("radius")?.as_f64()? - r).abs() > r * 1e-5 {
            continue;
        }
        let offset = sub(vector(surface.get("origin")?)?, a);
        let actual = dot(cross(offset, direction), cross(offset, direction)).sqrt();
        if !actual.is_finite() {
            return None;
        }
        if (actual - distance).abs() > r * 1e-5 {
            continue;
        }
        // Bound the trimmed face from its sampled boundary, not the infinite cylinder.
        let rows = after.get("edge_geometry")?.as_array()?;
        if rows.len() > 10_000 {
            return None;
        }
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        for boundary in rows {
            if !boundary.get("faces")?.as_array()?.contains(f) {
                continue;
            }
            for key in ["start", "interior", "end"] {
                let t = dot(sub(vector(boundary.get(key)?)?, a), direction);
                if !t.is_finite() {
                    return None;
                }
                low = low.min(t);
                high = high.max(t);
            }
        }
        if high.min(length) - low.max(0.) >= 0.8 * length {
            return Some(true);
        }
    }
    // Omitted or unmodeled output geometry cannot prove absence.
    None
}
// Prove the common right-angle circular corner between a coaxial cylinder
// and an axial plane. Other circular corner configurations remain unproved.
fn circular_seed(state: &Value, edge: &Value, after: &Value, r: f64) -> Option<bool> {
    let circle = edge.pointer("/carrier/curve")?;
    if text(circle, "kind") != Some("circle") {
        return None;
    }
    let center = vector(circle.get("center")?)?;
    let axis = unit(vector(circle.get("axis")?)?)?;
    let radius = circle.get("radius")?.as_f64()?;
    if !radius.is_finite() || radius <= 0. {
        return None;
    }
    let adjacent = edge.get("faces")?.as_array()?;
    if adjacent.len() != 2 {
        return None;
    }
    let mut plane = false;
    let mut cylinder = false;
    for id in adjacent {
        let surface = state
            .get("face_geometry")?
            .as_array()?
            .iter()
            .find(|f| f.get("face") == Some(id))?
            .get("surface")?;
        match text(surface, "kind")? {
            "plane" => {
                plane = parallel(unit(vector(surface.get("normal")?)?)?, axis)
                    && dot(sub(vector(surface.get("origin")?)?, center), axis).abs() <= r * 1e-5
            }
            "cylinder" => {
                cylinder = parallel(unit(vector(surface.get("axis")?)?)?, axis)
                    && dot(
                        cross(sub(vector(surface.get("origin")?)?, center), axis),
                        cross(sub(vector(surface.get("origin")?)?, center), axis),
                    )
                    .sqrt()
                        <= r * 1e-5
                    && (surface.get("radius")?.as_f64()? - radius).abs() <= r * 1e-5
            }
            _ => return None,
        }
    }
    if !plane || !cylinder {
        return None;
    }
    let old = state.get("faces")?.as_array()?;
    let range = edge.pointer("/carrier/range")?.as_array()?;
    let start = range.first()?.as_f64()?;
    let end = range.get(1)?.as_f64()?;
    // Full circles have no angular trim ambiguity. Partial arcs need a trim proof.
    if ((end - start).abs() - std::f64::consts::TAU).abs() > 1e-6 {
        return None;
    }
    for face in after.get("face_geometry")?.as_array()?.iter().take(10_000) {
        let id = face.get("face")?;
        if old.contains(id) || !after.get("faces")?.as_array()?.contains(id) {
            continue;
        }
        let surface = face.get("surface")?;
        if text(surface, "kind") != Some("torus") {
            continue;
        }
        if !parallel(unit(vector(surface.get("axis")?)?)?, axis) {
            continue;
        }
        let offset = sub(
            vector(surface.get("center").or_else(|| surface.get("origin"))?)?,
            center,
        );
        if dot(cross(offset, axis), cross(offset, axis)).sqrt() > r * 1e-5
            || (dot(offset, axis).abs() - r).abs() > r * 1e-5
            || (surface.get("minor_radius")?.as_f64()? - r).abs() > r * 1e-5
            || ((surface.get("major_radius")?.as_f64()? - radius).abs() - r).abs() > r * 1e-5
        {
            continue;
        }
        // A full circular boundary coaxial with the torus proves angular coverage.
        for boundary in after.get("edge_geometry")?.as_array()?.iter().take(10_000) {
            if !boundary.get("faces")?.as_array()?.contains(id) {
                continue;
            }
            let curve = boundary.pointer("/carrier/curve")?;
            let range = boundary.pointer("/carrier/range")?.as_array()?;
            if text(curve, "kind") == Some("circle")
                && parallel(unit(vector(curve.get("axis")?)?)?, axis)
                && ((range.get(1)?.as_f64()? - range.first()?.as_f64()?).abs()
                    - std::f64::consts::TAU)
                    .abs()
                    <= 1e-6
            {
                return Some(true);
            }
        }
    }
    // Omitted or unmodeled output geometry cannot prove absence.
    None
}
fn sample<'a>(state: &'a Value, id: &str) -> Option<&'a Value> {
    let rows = state.get("edge_geometry")?.as_array()?;
    if rows.len() > 10_000 {
        return None;
    }
    let mut matches = rows.iter().filter(|r| text(r, "edge") == Some(id));
    let row = matches.next()?;
    matches.next().is_none().then_some(row)
}
fn sub([a, b, c]: [f64; 3], [x, y, z]: [f64; 3]) -> [f64; 3] {
    [a - x, b - y, c - z]
}
fn cross([a, b, c]: [f64; 3], [x, y, z]: [f64; 3]) -> [f64; 3] {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
#[cfg(test)]
fn tangent(row: &Value, end: &str) -> Option<[f64; 3]> {
    let a = vector(row.get("start")?)?;
    let b = vector(row.get("end")?)?;
    match text(row, "curve_kind")? {
        "line" => Some(sub(b, a)),
        "ellipse" => {
            let curve = row.pointer("/carrier/curve")?;
            let center = vector(curve.get("center")?)?;
            let major = unit(vector(curve.get("major_direction")?)?)?;
            let minor = cross(unit(vector(curve.get("axis")?)?)?, major);
            let ra = curve.get("major_radius")?.as_f64()?;
            let rb = curve.get("minor_radius")?.as_f64()?;
            if !ra.is_finite() || !rb.is_finite() || ra <= 0. || rb <= 0. {
                return None;
            }
            let point = sub(vector(row.get(end)?)?, center);
            let cosine = dot(point, major) / ra;
            let sine = dot(point, minor) / rb;
            Some(std::array::from_fn(|i| {
                -ra * sine * major.get(i).copied().unwrap_or(0.)
                    + rb * cosine * minor.get(i).copied().unwrap_or(0.)
            }))
        }
        "circle" => {
            let p = vector(row.get("interior")?)?;
            let u = sub(p, a);
            let v = sub(b, a);
            let n = cross(u, v);
            let denom = 2.0 * dot(n, n);
            if !denom.is_finite() || denom <= 0.0 {
                return None;
            }
            let x = cross(v, n);
            let y = cross(n, u);
            let offset = x
                .into_iter()
                .zip(y)
                .map(|(x, y)| (dot(u, u) * x + dot(v, v) * y) / denom)
                .collect::<Vec<_>>();
            let offset = [*offset.first()?, *offset.get(1)?, *offset.get(2)?];
            Some(cross(n, sub(sub(vector(row.get(end)?)?, a), offset)))
        }
        _ => None,
    }
}
#[cfg(test)]
fn connected(a: &Value, b: &Value) -> bool {
    for x in ["start", "end"] {
        for y in ["start", "end"] {
            if a.get("ends_vertices")
                .and_then(|r| r.get(x))
                .and_then(Value::as_str)
                .zip(
                    b.get("ends_vertices")
                        .and_then(|r| r.get(y))
                        .and_then(Value::as_str),
                )
                .is_some_and(|(a, b)| a == b)
            {
                if let Some((u, v)) = tangent(a, x).zip(tangent(b, y)) {
                    let length = (dot(u, u) * dot(v, v)).sqrt();
                    if length.is_finite()
                        && length > 0.0
                        && (1.0 - dot(u, v).abs() / length).abs() <= 1e-6
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}
#[cfg(test)]
fn one_chain(state: &Value, ids: &[&str]) -> bool {
    let Some(rows) = state
        .get("edge_geometry")
        .and_then(Value::as_array)
        .filter(|r| r.len() <= 10_000)
    else {
        return false;
    };
    let Some(first) = ids.first().and_then(|id| sample(state, id)) else {
        return false;
    };
    let mut reached = vec![first];
    let mut cursor = 0;
    while let Some(row) = reached.get(cursor).copied() {
        for next in rows {
            if !reached.contains(&next) && connected(row, next) {
                reached.push(next);
            }
        }
        cursor += 1;
    }
    ids.iter()
        .all(|id| reached.iter().any(|r| text(r, "edge") == Some(id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn selection() -> Value {
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"native"},"resolution":{"kind":"unresolved","value":{"reason":"multiple_candidates","candidates":[{"kind":"edge","value":"a"},{"kind":"edge","value":"b"}]}}}]}})
    }
    fn state() -> Value {
        let edge = |id: &str, x: f64, start: &str, end: &str| json!({"edge":id,"curve_kind":"line","start":[x,0.,0.],"end":[x+1.,0.,0.],"ends_vertices":{"start":start,"end":end},"faces":["new"]});
        json!({"input_of":"blend","edges":["a","b"],"faces":["old"],"edge_geometry":[edge("a",0.,"v0","v1"),edge("b",1.,"v1","v2")]})
    }
    #[test]
    fn candidate_tangent_chain_requires_operation_proof() {
        let mut pick = selection();
        let mut note = false;
        assert!(settle(&mut pick, "blend", &[state()], &mut note).is_err());
        assert!(!note);
    }
    #[test]
    fn blend_candidates_deleted_edges_with_only_input_faces_refuse() {
        let mut input = state();
        input["edge_geometry"][1]["ends_vertices"]["start"] = json!("other");
        // Input adjacency cannot name a face introduced by the blend.
        for edge in input["edge_geometry"].as_array_mut().unwrap() {
            edge["faces"] = json!(["old"]);
        }
        input["blend_after"] = json!({"edges":[],"faces":["new"]});
        let mut note = false;
        assert!(settle(&mut selection(), "blend", &[input], &mut note).is_err());
        assert!(!note);
    }
    fn block() -> Value {
        let mut input = state();
        input["edge_geometry"][0] = json!({"edge":"a","curve_kind":"line","start":[0.,0.,0.],"end":[10.,0.,0.],"faces":["p","q"]});
        input["edge_geometry"][1] = json!({"edge":"b","curve_kind":"line","start":[0.,0.,0.],"end":[0.,10.,0.],"faces":["p","q"]});
        input["faces"] = json!(["p", "q"]);
        input["face_geometry"] = json!([
            {"face":"p","surface":{"kind":"plane","normal":[0.,1.,0.]},"reversed":false},
            {"face":"q","surface":{"kind":"plane","normal":[0.,0.,1.]},"reversed":false}]);
        input["blend_after"] = json!({"faces":["blend"],"face_geometry":[{"face":"blend","surface":{"kind":"cylinder","origin":[0.,1.,1.],"axis":[1.,0.,0.],"radius":1.}}],"edge_geometry":[{"faces":["blend"],"start":[0.,1.,0.],"interior":[5.,1.,0.],"end":[10.,1.,0.]}]});
        input
    }
    #[test]
    fn blend_candidates_cylinder_proves_longitudinal_seed() {
        let input = block();
        assert_eq!(seed(&input, "a", Some(1.)), Some(true));
        assert_eq!(seed(&input, "b", Some(1.)), None);
        let mut pick = selection();
        pick["radius"] = json!({"kind":"constant","radius":1.});
        assert!(settle(&mut pick, "blend", &[input], &mut false).is_err());
    }
    #[test]
    fn blend_candidates_wrong_radius_short_extent_and_no_proof_refuse() {
        let mut input = block();
        assert_eq!(seed(&input, "a", Some(2.)), None);
        input["blend_after"]["edge_geometry"][0]["end"] = json!([2., 1., 0.]);
        input["blend_after"]["edge_geometry"][0]["interior"] = json!([1., 1., 0.]);
        assert_eq!(seed(&input, "a", Some(1.)), None);
        let mut pick = selection();
        pick["radius"] = json!({"kind":"constant","radius":1.});
        assert!(settle(&mut pick, "blend", &[input], &mut false).is_err());
    }
    #[test]
    fn missing_after_geometry_cannot_eliminate_candidates() {
        let mut input = block();
        input["blend_after"]["face_geometry"] = json!([]);
        let mut pick = selection();
        pick["radius"] = json!({"kind":"constant","radius":1.});
        assert!(settle(&mut pick, "blend", &[input], &mut false).is_err());
    }
    #[test]
    fn tangent_seeds_without_propagation_refuse() {
        assert!(settle(&mut selection(), "blend", &[state()], &mut false).is_err());
    }
    #[test]
    fn extreme_seed_coordinates_refuse() {
        let mut input = block();
        input["blend_after"]["face_geometry"][0]["surface"]["origin"] = json!([1e308, -1e308, 0.]);
        assert_eq!(seed(&input, "a", Some(1.)), None);
    }
    #[test]
    fn blend_candidates_two_undisproven_refuse() {
        let mut input = block();
        input["edge_geometry"][1]["curve_kind"] = json!("ellipse");
        let mut pick = selection();
        pick["radius"] = json!({"kind":"constant","radius":1.});
        assert_eq!(seed(&input, "a", Some(1.)), Some(true));
        assert!(settle(&mut pick, "blend", &[input], &mut false).is_err());
    }
    #[test]
    fn blend_candidates_all_disproven_refuse() {
        let mut input = block();
        input["blend_after"]["face_geometry"] = json!([]);
        assert_eq!(seed(&input, "a", Some(1.)), None);
        assert_eq!(seed(&input, "b", Some(1.)), None);
        let mut pick = selection();
        pick["radius"] = json!({"kind":"constant","radius":1.});
        assert!(settle(&mut pick, "blend", &[input], &mut false).is_err());
    }
    #[test]
    fn blend_candidates_shared_candidate_requires_unique_assignment() {
        let used = std::collections::HashSet::new();
        assert_eq!(
            unique_assignment(
                &[vec!["a".into(), "shared".into()], vec!["shared".into()]],
                &used
            ),
            Some(vec![Some("a".into()), Some("shared".into())])
        );
        assert!(unique_assignment(
            &[
                vec!["a".into(), "shared".into()],
                vec!["a".into(), "shared".into()]
            ],
            &used
        )
        .is_none());
        assert!(
            unique_assignment(&[vec!["shared".into()], vec!["shared".into()]], &used).is_none()
        );
    }
    #[test]
    fn blend_candidates_transitive_chain() {
        let mut input = state();
        let mut third = input["edge_geometry"][1].clone();
        third["edge"] = json!("c");
        third["start"] = json!([2., 0., 0.]);
        third["end"] = json!([3., 0., 0.]);
        third["ends_vertices"] = json!({"start":"v2","end":"v3"});
        input["edge_geometry"].as_array_mut().unwrap().push(third);
        assert!(one_chain(&input, &["a", "c"]));
    }
    #[test]
    fn blend_candidates_ellipse_endpoint_derivative() {
        let edge = json!({"curve_kind":"ellipse","start":[4.,0.,0.],"end":[0.,2.,0.],"carrier":{"curve":{"kind":"ellipse","center":[0.,0.,0.],"axis":[0.,0.,1.],"major_direction":[1.,0.,0.],"major_radius":4.,"minor_radius":2.}}});
        assert_eq!(tangent(&edge, "start"), Some([0., 2., 0.]));
        assert_eq!(tangent(&edge, "end"), Some([-4., 0., 0.]));
    }
    #[test]
    fn single_resolution_is_unchanged() {
        let mut pick = selection();
        pick["picks"]["value"][0]
            .as_object_mut()
            .unwrap()
            .remove("resolution");
        pick["picks"]["value"][0]["resolved"] = json!([{"kind":"edge","value":"b"}]);
        let original = pick.clone();
        assert!(!settle(&mut pick, "blend", &[state()], &mut false).unwrap());
        assert_eq!(pick, original);
    }
}
