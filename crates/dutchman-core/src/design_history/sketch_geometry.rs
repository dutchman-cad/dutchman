//! Complete, internal planar geometry reads. Constraints are deliberately separate.
use super::json::{kind, payload, text, vector, xyz};
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const MAX_RECORDS: usize = 100_000;
const MAX_VALUES: usize = 1_000_000;

/// The legacy-shaped rows consumed by the sketch mapper, without constraints.
#[derive(Debug, PartialEq)]
pub(crate) struct Geometry {
    pub(crate) owner: String,
    pub(crate) sketch: Value,
    pub(crate) entities: Vec<Value>,
}

pub(crate) fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<Geometry>,
) -> ScopeRead<Geometry, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        for arena in [
            "scopes",
            "containers",
            "features",
            "sketches",
            "sketch_entities",
        ] {
            if scope.design.rows(arena).len() > MAX_RECORDS {
                return Err(format!("too many {arena} records to read sketch geometry"));
            }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| Vec::new());
        if timeline.source != Source::Design {
            return Err(format!(
                "sketch ownership is not established: {:?}",
                timeline.fallback
            ));
        }
        let ownership = owners(scope)?;
        complete(scope, &ownership)
    })
}

/// Index once, then walk explicit container membership. A shared feature retains every
/// scope claim; neither arena order nor a display name decides ownership.
fn owners(scope: Scope<'_>) -> Result<BTreeMap<String, Vec<String>>, String> {
    let mut containers = BTreeMap::new();
    for row in scope.design.rows("containers") {
        let id = text(payload(row), "id").ok_or("a container has no id")?;
        if containers.insert(id, row).is_some() {
            return Err("a sketch ownership container is ambiguous".into());
        }
    }
    let mut features = BTreeSet::new();
    for row in scope.design.rows("features") {
        let id = text(row, "id").ok_or("a feature has no id")?;
        if !features.insert(id) {
            return Err("a sketch owner feature is ambiguous".into());
        }
    }
    let mut result: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut remaining = MAX_VALUES;
    for record in scope.design.rows("scopes") {
        let definition = text(record, "definition").ok_or("a scope has no definition")?;
        let roots = record
            .get("roots")
            .and_then(Value::as_array)
            .ok_or("scope roots are missing")?;
        let mut pending: Vec<_> = roots
            .iter()
            .map(|root| {
                root.as_str()
                    .map(|id| (id, 0usize))
                    .ok_or("a scope root has no id")
            })
            .collect::<Result<_, _>>()?;
        let mut visited = BTreeSet::new();
        while let Some((id, depth)) = pending.pop() {
            remaining = remaining
                .checked_sub(1)
                .ok_or("too many sketch ownership records")?;
            if depth > 16 || !visited.insert(id) {
                return Err("sketch ownership containers are repeated or nested too deeply".into());
            }
            let container = containers
                .get(id)
                .ok_or("a sketch ownership container is missing")?;
            let members = payload(container)
                .get("members")
                .and_then(Value::as_array)
                .ok_or("container members are missing")?;
            for member in members {
                remaining = remaining
                    .checked_sub(1)
                    .ok_or("too many sketch ownership members")?;
                let (what, target) =
                    super::json::member(member).ok_or("a container member is missing")?;
                match what {
                    "container" => pending.push((target, depth + 1)),
                    "feature" if features.contains(target) => {
                        result
                            .entry(target.into())
                            .or_default()
                            .push(definition.into());
                    }
                    _ => return Err("this sketch ownership member is not supported yet".into()),
                }
            }
        }
    }
    Ok(result)
}

fn complete(
    scope: Scope<'_>,
    ownership: &BTreeMap<String, Vec<String>>,
) -> Result<Vec<Geometry>, String> {
    let mut entities: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    let mut ids = BTreeSet::new();
    for entity in scope.design.rows("sketch_entities") {
        let id = text(entity, "id").ok_or("a sketch entity has no id")?;
        if !ids.insert(id) {
            return Err(format!("the sketch entity {id} is ambiguous"));
        }
        let sketch = text(entity, "sketch").ok_or("a sketch entity has no sketch")?;
        entities.entry(sketch).or_default().push(entity);
    }
    let mut sketches = BTreeSet::new();
    let mut output = Vec::new();
    for sketch in scope.design.rows("sketches") {
        let id = text(sketch, "id").ok_or("a sketch has no id")?;
        if !sketches.insert(id) {
            return Err(format!("the sketch {id} is ambiguous"));
        }
        let owner = text(sketch, "owner").ok_or("a sketch has no owner")?;
        let owners = ownership
            .get(owner)
            .ok_or("a sketch owner is missing from the design scopes")?;
        let [definition] = owners.as_slice() else {
            return Err("a sketch owner is ambiguous".into());
        };
        if definition != scope.definition {
            continue;
        }
        let placement = placement(sketch)?;
        let mut row = json!({"id": id, "placement": placement, "profiles": []});
        if let (Some(name), Some(object)) = (text(sketch, "name"), row.as_object_mut()) {
            object.insert("name".into(), json!(name));
        }
        let mut rows = Vec::new();
        for entity in entities.get(id).into_iter().flatten() {
            rows.push(entity_row(entity, id)?);
        }
        output.push(Geometry {
            owner: owner.into(),
            sketch: row,
            entities: rows,
        });
    }
    if entities.keys().any(|id| !sketches.contains(id)) {
        return Err("a sketch entity names a missing sketch".into());
    }
    Ok(output)
}

fn placement(sketch: &Value) -> Result<Value, String> {
    let plane = sketch.get("plane").ok_or("a sketch has no plane")?;
    if kind(plane) != Some("placed") {
        return Err("this sketch plane is not supported yet".into());
    }
    let frame = plane
        .get("resolved")
        .ok_or("the sketch frame is unresolved")?;
    let origin = frame
        .get("origin")
        .and_then(vector)
        .ok_or("the sketch origin is missing")?;
    let x = frame
        .get("x_axis")
        .and_then(vector)
        .ok_or("the sketch x axis is missing")?;
    let z = frame
        .get("z_axis")
        .and_then(vector)
        .ok_or("the sketch normal is missing")?;
    let dot = |a: [f64; 3], b: [f64; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    if origin.into_iter().chain(x).chain(z).any(|v| !v.is_finite())
        || (dot(x, x) - 1.0).abs() > 1e-9
        || (dot(z, z) - 1.0).abs() > 1e-9
        || dot(x, z).abs() > 1e-9
    {
        return Err("the sketch frame axes are not orthonormal".into());
    }
    Ok(
        json!({"kind": "resolved", "frame": {"origin": xyz(origin), "normal": xyz(z), "u_axis": xyz(x)}}),
    )
}

fn entity_row(entity: &Value, sketch: &str) -> Result<Value, String> {
    let id = text(entity, "id").ok_or("a sketch entity has no id")?;
    let construction = entity
        .get("construction")
        .and_then(Value::as_bool)
        .ok_or("a sketch entity's construction state is unknown")?;
    if entity
        .get("roles")
        .and_then(Value::as_array)
        .is_none_or(|roles| !roles.is_empty())
    {
        return Err("sketch entity roles are not supported yet".into());
    }
    let definition = entity
        .get("definition")
        .ok_or("a sketch entity has no definition")?;
    if kind(definition) != Some("free") {
        return Err("defined sketch entities are not supported yet".into());
    }
    // Bound the tree before cloning spline payloads or invoking their checked decoder.
    let mut remaining = MAX_VALUES;
    bounded(definition, 0, &mut remaining)?;
    Ok(
        json!({"id": id, "sketch": sketch, "construction": construction,
        "endpoint_refs": [], "geometry": curve(payload(definition))?}),
    )
}

fn bounded(value: &Value, depth: usize, remaining: &mut usize) -> Result<(), String> {
    *remaining = remaining
        .checked_sub(1)
        .ok_or("a sketch curve has too many values")?;
    if depth > 16 {
        return Err("a sketch curve is nested too deeply".into());
    }
    match value {
        Value::Array(values) => {
            for value in values {
                bounded(value, depth + 1, remaining)?;
            }
        }
        Value::Object(values) => {
            for value in values.values() {
                bounded(value, depth + 1, remaining)?;
            }
        }
        _ => (),
    }
    Ok(())
}

fn point(value: &Value) -> Result<Value, String> {
    let u = value.get("u").and_then(Value::as_f64);
    let v = value.get("v").and_then(Value::as_f64);
    match (u, v) {
        (Some(u), Some(v)) => Ok(json!({"u": u, "v": v})),
        _ => Err("a point is malformed".to_owned()),
    }
}

fn pair(value: Option<&Value>) -> Option<[f64; 2]> {
    let list = value?.as_array()?;
    let [a, b] = list.as_slice() else {
        return None;
    };
    Some([a.as_f64()?, b.as_f64()?])
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
    value
        .get(key)
        .ok_or_else(|| format!("a curve has no {key}"))
}

fn scalar(value: &Value, key: &str) -> Result<f64, String> {
    field(value, key)?
        .as_f64()
        .ok_or_else(|| format!("the curve's {key} is malformed"))
}

fn curve(curve: &Value) -> Result<Value, String> {
    let body = payload(curve);
    match kind(curve) {
        Some("point") => Ok(json!({"kind": "point", "position": point(body)?})),
        Some("line") => Ok(json!({
            "kind": "line",
            "start": point(field(body, "start")?)?,
            "end": point(field(body, "end")?)?,
        })),
        Some("infinite_line") => {
            let [u, v] = pair(body.get("direction")).ok_or("the line's direction is malformed")?;
            Ok(json!({
                "kind": "reference_line",
                "origin": point(field(body, "through")?)?,
                "direction": {"u": u, "v": v},
            }))
        }
        Some("circle") => Ok(json!({
            "kind": "circle",
            "center": point(field(body, "center")?)?,
            "radius": scalar(body, "radius")?,
        })),
        Some("arc") => Ok(json!({
            "kind": "arc",
            "center": point(field(body, "center")?)?,
            "radius": scalar(body, "radius")?,
            "start_angle": scalar(body, "start")?,
            "end_angle": scalar(body, "end")?,
        })),
        Some(family @ ("ellipse" | "hyperbola")) => {
            let [x, y] = pair(body.get("major")).ok_or("the ellipse's major axis is malformed")?;
            let [major, minor] =
                pair(body.get("radii")).ok_or("the ellipse's radii are malformed")?;
            let mut row = json!({
                "kind": family,
                "center": point(field(body, "center")?)?,
                "major_angle": y.atan2(x),
                "major_radius": major,
                "minor_radius": minor,
            });
            if let (Some(bounds), Some(object)) = (body.get("range"), row.as_object_mut()) {
                let [start, end] = pair(Some(bounds)).ok_or("the ellipse's range is malformed")?;
                object.insert("bounds".to_owned(), json!([start, end]));
            }
            Ok(row)
        }
        Some("parabola") => {
            let [x, y] = pair(body.get("axis")).ok_or("the parabola axis is missing")?;
            let mut row = json!({"kind": "parabola", "vertex": point(field(body, "vertex")?)?,
                "axis_angle": y.atan2(x), "focal_length": scalar(body, "focal")?});
            if let Some(bounds) = body.get("range") {
                let bounds = pair(Some(bounds)).ok_or("the parabola range is missing")?;
                if let Some(object) = row.as_object_mut() {
                    object.insert("bounds".into(), json!(bounds));
                }
            }
            Ok(row)
        }
        Some("nurbs") => {
            let curve: cadmpeg_ir::geometry::pcurve::PcurveNurbs =
                serde_json::from_value(body.clone()).map_err(|e| format!("the spline: {e}"))?;
            Ok(json!({"kind": "nurbs", "curve": curve}))
        }
        Some(other) => Err(format!("a {other} curve is not supported yet")),
        None => Err("a curve is malformed".to_owned()),
    }
}

#[cfg(test)]
#[path = "sketch_geometry/tests.rs"]
mod tests;
