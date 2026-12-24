//! Spatial sketch rows, retaining solved host coordinates and ordered Include selections.
use super::json::{bounded_label, kind, payload, text, vector, xyz};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn project(design: &Value, id: &str) -> Result<(Value, Vec<Value>, Vec<Value>), String> {
    let matches: Vec<_> = super::json::rows(design, "spatial_sketches")
        .filter(|r| text(r, "id") == Some(id))
        .collect();
    let [sketch] = matches.as_slice() else {
        return Err("spatial sketch identities are ambiguous or missing".into());
    };
    // Only Fusion keeps the solved curves of a sketch it cannot read in full.
    let fusion = id.starts_with("f3d:");
    if sketch
        .get("profiles")
        .is_some_and(|v| v.as_array().is_none_or(|v| !v.is_empty()))
    {
        return Err("spatial region winding and frame are not supported yet".into());
    }
    let entities: Vec<_> = super::json::rows(design, "spatial_sketch_entities")
        .filter(|r| text(r, "sketch") == Some(id))
        .collect();
    if entities.len() > 100_000 {
        return Err("too many spatial entities".into());
    }
    let ids: BTreeSet<_> = entities.iter().filter_map(|r| text(r, "id")).collect();
    if ids.len() != entities.len() {
        return Err("spatial entity identities are ambiguous".into());
    }
    let mut references = BTreeSet::new();
    let mut unresolved = false;
    for feature in super::json::rows(design, "features") {
        collect_references(feature, &mut references, &mut unresolved);
    }
    for entity in super::json::rows(design, "spatial_sketch_entities") {
        for field in ["definition", "roles"] {
            if let Some(value) = entity.get(field) {
                collect_references(value, &mut references, &mut unresolved);
            }
        }
    }
    let unused = |e: &&Value| {
        !unresolved
            && !references.contains(id)
            && text(e, "id").is_some_and(|id| !references.contains(id))
    };
    let rows = entities
        .iter()
        .map(|e| entity_row(e, id, &ids, unused(e), fusion))
        .collect::<Result<Vec<_>, _>>()?;
    // A curve the sketch leaves out is not carried as construction either.
    let left_out: BTreeSet<&str> = rows
        .iter()
        .filter(|row| {
            let geometry = row.get("geometry").and_then(kind);
            fusion && matches!(geometry, Some("native" | "not_carried"))
        })
        .filter_map(|row| text(row, "id"))
        .collect();
    let relations: Vec<_> = super::json::rows(design, "spatial_sketch_constraints")
        .filter(|r| text(r, "sketch") == Some(id))
        .collect();
    let ends = Ends::of(&rows, relations.len());
    let constraints = relations
        .into_iter()
        .map(|r| {
            let length = ends.line_length(r);
            let r = length.as_ref().unwrap_or(r);
            if fusion {
                constraint_row(r, id, &ids).or_else(|_| uncarried(r, id))
            } else {
                carried_or_counted(r, id, &ids)
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    let solved: BTreeSet<&str> = rows
        .iter()
        .filter(|row| {
            row.get("geometry")
                .and_then(kind)
                .is_some_and(|k| k != "native")
        })
        .filter_map(|row| text(row, "id"))
        .collect();
    for constraint in &constraints {
        if constraint
            .pointer("/definition/kind")
            .and_then(Value::as_str)
            == Some("fixed")
            // A constraint kept by its name only states no entity.
            && constraint.pointer("/definition/entity").is_some()
        {
            let target = constraint
                .pointer("/definition/entity")
                .and_then(Value::as_str);
            if !target.is_some_and(|id| solved.contains(id)) {
                return Err("spatial fixed constraint has no stored solved geometry".into());
            }
        }
    }
    let notes: Vec<_> = entities.iter().filter(|e| unused(e)).filter(|e| e.get("construction").and_then(Value::as_bool).is_none()).filter_map(|e| text(e, "id")).filter(|id| !left_out.contains(id)).map(|id| format!("spatial entity {id} has no stated construction state; carried as construction because no feature picks it")).collect();
    let mut row = json!({"id":id,"profiles":[],"construction_notes":notes});
    if entities
        .iter()
        .any(|e| !unused(e) && e.get("construction").and_then(Value::as_bool).is_none())
    {
        if let Some(fields) = row.as_object_mut() {
            fields.insert("construction_stated".into(), json!(false));
        }
    }
    if let (Some(name), Some(o)) = (text(sketch, "name"), row.as_object_mut()) {
        o.insert("name".into(), json!(name));
    }
    Ok((row, rows, constraints))
}
/// How far (mm) a stated point may lie from the end of its line: the length tolerance that Fusion
/// files state, 1e-6 cm.
const END_TOLERANCE: f64 = 1e-5;
/// The most comparisons of a dimension with a line in one sketch.
const MAX_END_COMPARISONS: usize = 10_000_000;

/// The solved points and line ends of one sketch.
struct Ends<'a> {
    points: BTreeMap<&'a str, [f64; 3]>,
    lines: Vec<(&'a str, [[f64; 3]; 2])>,
}

impl<'a> Ends<'a> {
    fn of(rows: &'a [Value], relations: usize) -> Self {
        let geometries = || {
            rows.iter()
                .filter_map(|r| Some((text(r, "id")?, r.get("geometry")?)))
        };
        let at = |geometry: &Value, key: &str| geometry.get(key).and_then(vector);
        let mut lines: Vec<_> = geometries()
            .filter(|(_, geometry)| kind(geometry) == Some("line"))
            .filter_map(|(id, geometry)| Some((id, [at(geometry, "start")?, at(geometry, "end")?])))
            .collect();
        if lines.len().saturating_mul(relations) > MAX_END_COMPARISONS {
            lines.clear();
        }
        Self {
            points: geometries()
                .filter(|(_, geometry)| kind(geometry) == Some("point"))
                .filter_map(|(id, geometry)| Some((id, at(geometry, "position")?)))
                .collect(),
            lines,
        }
    }

    /// A line's length can be stated as the straight distance between the points at its two
    /// ends. That relation as the line's length, when exactly one line runs between the points.
    fn line_length(&self, row: &Value) -> Option<Value> {
        let relation = row.get("relation")?;
        let body = payload(relation);
        if kind(relation) != Some("distance")
            || body.get("along").and_then(kind) != Some("aligned")
            || body.get("doubled").and_then(Value::as_bool) == Some(true)
        {
            return None;
        }
        let point = |key: &str| {
            let operand = body.get(key).filter(|v| kind(v) == Some("entity"))?;
            self.points.get(payload(operand).as_str()?).copied()
        };
        let (a, b) = (point("a")?, point("b")?);
        let near =
            |p: [f64; 3], q: [f64; 3]| p.iter().zip(q).all(|(p, q)| (p - q).abs() <= END_TOLERANCE);
        let mut found = self.lines.iter().filter(|(_, [start, end])| {
            (near(a, *start) && near(b, *end)) || (near(a, *end) && near(b, *start))
        });
        let (line, _) = found.next()?;
        if found.next().is_some() {
            return None;
        }
        let mut length = row.clone();
        length.as_object_mut()?.insert(
            "relation".into(),
            json!({"kind":"length","value":{"of":[line],"value":body.get("value")?}}),
        );
        Some(length)
    }
}

// A conservative reference inventory: strings outside picks may count an entity
// as selected, but can never incorrectly establish that it is unused.
fn collect_references<'a>(
    value: &'a Value,
    references: &mut BTreeSet<&'a str>,
    unresolved: &mut bool,
) {
    match value {
        Value::String(value) => {
            references.insert(value);
        }
        Value::Array(values) => {
            for value in values {
                collect_references(value, references, unresolved);
            }
        }
        Value::Object(fields) => {
            if let Some(picks) = fields.get("picks") {
                let members = match kind(picks) {
                    Some("named") => payload(picks).as_array(),
                    Some("rule") => payload(picks).get("resolved").and_then(Value::as_array),
                    _ => None,
                };
                let complete = members.is_some_and(|members| {
                    members.iter().all(|pick| {
                        pick.get("target").is_some_and(|target| {
                            kind(target).is_some() && payload(target).is_string()
                        })
                    })
                });
                *unresolved |= !complete;
            }
            for value in fields.values() {
                collect_references(value, references, unresolved);
            }
        }
        _ => {}
    }
}

fn entity_row(
    entity: &Value,
    sketch: &str,
    entities: &BTreeSet<&str>,
    unused: bool,
    fusion: bool,
) -> Result<Value, String> {
    let id = text(entity, "id").ok_or("a spatial entity has no id")?;
    let construction = entity
        .get("construction")
        .and_then(Value::as_bool)
        .unwrap_or(unused);
    let roles = entity
        .get("roles")
        .and_then(Value::as_array)
        .ok_or("spatial entity roles are missing")?;
    for role in roles {
        let target = text(role, "of").ok_or("a spatial role has no target")?;
        if !entities.contains(target) {
            return Err("a spatial role target is missing".into());
        }
        if !matches!(
            role.get("role").and_then(kind),
            Some("start" | "end" | "center")
        ) {
            return Err("this spatial entity role is not supported yet".into());
        }
    }
    let definition = entity
        .get("definition")
        .ok_or("a spatial entity has no definition")?;
    let mut row = json!({"id":id,"sketch":sketch,"construction":construction});
    let geometry = match kind(definition) {
        Some("free") => curve_row(payload(definition), fusion)?,
        Some("defined") => {
            let body = payload(definition);
            let form = body
                .get("form")
                .ok_or("a spatial defining form is missing")?;
            // An unread native curve still has an identity. Retain that row so
            // the sketch writer can report its omission and a sweep selecting it
            // can stop for that curve, without discarding the other solved curves.
            if kind(form) == Some("native") && body.get("solved").is_none_or(Value::is_null) {
                let native_kind = payload(form)
                    .as_str()
                    .ok_or("a spatial native curve kind is missing")?;
                if let Some(fields) = row.as_object_mut() {
                    fields.insert(
                        "geometry".into(),
                        json!({"kind":"native","native_kind":native_kind}),
                    );
                }
                return Ok(row);
            }
            if kind(form) != Some("derived") {
                return Err("this spatial defining form is not supported yet".into());
            }
            let derivation = payload(form);
            // Other sources carry only an Include with every source instance.
            if !fusion {
                if derivation.get("mode").and_then(kind) != Some("include") {
                    return Err("this spatial defining form is not supported yet".into());
                }
                let source = derivation
                    .get("source")
                    .ok_or("spatial Include source instances are missing")?;
                ordered_selection(source)?;
            }
            // The solved curve is already in the host sketch's coordinates, whatever model
            // geometry it came from. Applying a source transform again would place it twice.
            let solved = body
                .get("solved")
                .ok_or("spatial derived curve geometry is missing")?;
            // Written at its solved position, it no longer follows its source.
            if let (true, Some(fields)) = (fusion, row.as_object_mut()) {
                fields.insert("frozen".into(), json!(true));
            }
            curve_row(solved, fusion)?
        }
        _ => {
            return Err(
                "spatial Include geometry and source instances are not supported yet".into(),
            )
        }
    };
    if let Some(fields) = row.as_object_mut() {
        fields.insert("geometry".into(), geometry);
        if !roles.is_empty() {
            fields.insert("design_roles".into(), json!(roles));
        }
    }
    Ok(row)
}

/// Validate the public wire contract of an Include. In particular, occurrence paths
/// are part of identity: two instances of one edge must not collapse to one pick.
/// Rules without a cached result are incomplete.
fn ordered_selection(source: &Value) -> Result<(), String> {
    let _: cadmpeg_ir::design::selection::OrderedSelection = serde_json::from_value(source.clone())
        .map_err(|e| format!("spatial Include source instances cannot be read: {e}"))?;
    let picks = source
        .get("picks")
        .ok_or("spatial Include picks are missing")?;
    let members = match kind(picks) {
        Some("named") => payload(picks).as_array(),
        Some("rule") => payload(picks).get("resolved").and_then(Value::as_array),
        _ => None,
    }
    .filter(|members| !members.is_empty())
    .ok_or("spatial Include source instances are unresolved")?;
    if members
        .iter()
        .any(|pick| pick.get("target").and_then(kind) == Some("sketch_region"))
    {
        return Err("spatial region winding and frame are not supported yet".into());
    }
    Ok(())
}

/// A relation that cannot be read into a row keeps only its name, so the writer
/// reports it as not carried and the sketch keeps its solved curves.
fn uncarried(row: &Value, sketch: &str) -> Result<Value, String> {
    let id = text(row, "id").ok_or("a spatial constraint has no id")?;
    let relation = row.get("relation").unwrap_or(&Value::Null);
    let family = match kind(relation) {
        Some("native") => payload(relation).get("kind").and_then(Value::as_str),
        other => other,
    }
    .unwrap_or("unstated");
    let family = family.rsplit(':').next().unwrap_or(family);
    Ok(json!({"id":id,"sketch":sketch,"definition":{"kind":family}}))
}

/// The projected relation, or, when it has no projected form yet, a row that holds only its
/// kind. The curves are stored as the source last solved them, so they are complete without
/// the relation; the sketch writer counts such a row by kind as not carried. The row names no
/// parameter, so a dimension left out this way drives nothing. A relation that names an entity
/// the sketch does not hold still refuses the sketch: its geometry is incomplete.
fn carried_or_counted(
    row: &Value,
    sketch: &str,
    entities: &BTreeSet<&str>,
) -> Result<Value, String> {
    let id = text(row, "id").ok_or("a spatial constraint has no id")?;
    let relation = row
        .get("relation")
        .ok_or("a spatial constraint relation is missing")?;
    let family = kind(relation).ok_or("a spatial constraint family is missing")?;
    let mut named = Vec::new();
    relation_entities(payload(relation), false, &mut named);
    if let Some(missing) = named.into_iter().find(|id| !entities.contains(id)) {
        return Err(format!("spatial {family} operand {missing} is missing"));
    }
    Ok(constraint_row(row, sketch, entities).unwrap_or_else(|_| {
        let mut definition = json!({"kind":family});
        if let (Some(native), Some(fields)) = (
            text(payload(relation), "kind")
                .filter(|_| family == "native")
                .and_then(bounded_label),
            definition.as_object_mut(),
        ) {
            fields.insert("native_kind".into(), json!(native));
        }
        json!({"id":id,"sketch":sketch,"definition":definition})
    }))
}

/// Relation fields that hold sketch entity ids without an operand tag.
const ENTITY_FIELDS: [&str; 11] = [
    "of", "point", "pole", "contact", "pairs", "center", "centers", "edges", "circle", "seeds",
    "entities",
];

/// Collects the sketch entities a relation names. `ids` says that `value` stands where the
/// design layer puts bare entity ids. Model and frame operands name no sketch entity.
fn relation_entities<'a>(value: &'a Value, ids: bool, named: &mut Vec<&'a str>) {
    match value {
        Value::String(id) if ids => named.push(id),
        Value::Array(values) => {
            for value in values {
                relation_entities(value, ids, named);
            }
        }
        Value::Object(fields) => match kind(value) {
            Some("entity") => relation_entities(payload(value), true, named),
            Some("model" | "frame") => {}
            _ => {
                for (key, value) in fields {
                    let ids = ENTITY_FIELDS.contains(&key.as_str()) || (ids && key == "value");
                    relation_entities(value, ids, named);
                }
            }
        },
        _ => {}
    }
}

fn constraint_row(row: &Value, sketch: &str, entities: &BTreeSet<&str>) -> Result<Value, String> {
    let id = text(row, "id").ok_or("a spatial constraint has no id")?;
    for field in ["native_options", "source_settings"] {
        if row
            .get(field)
            .is_some_and(|v| v.as_object().is_none_or(|m| !m.is_empty()))
        {
            return Err(format!("spatial constraint {field} are not supported yet"));
        }
    }
    let relation = row
        .get("relation")
        .ok_or("a spatial constraint relation is missing")?;
    let family = kind(relation).ok_or("a spatial constraint family is missing")?;
    let body = payload(relation);
    let operand = |field| -> Result<&str, String> {
        let value = body
            .get(field)
            .ok_or_else(|| format!("spatial {family} operand {field} is missing"))?;
        if kind(value) != Some("entity") {
            return Err(format!("spatial {family} operand is not supported yet"));
        }
        let id = payload(value)
            .as_str()
            .ok_or("a spatial constraint entity id is missing")?;
        if !entities.contains(id) {
            return Err(format!("spatial {family} operand {id} is missing"));
        }
        Ok(id)
    };
    if body.get("contact").is_some() {
        return Err("spatial constraint contact operands are not supported yet".into());
    }
    let definition = match family {
        // The writer reports this unsupported relation while retaining the solved curve.
        "fixed" => json!({"kind":"fixed","entity":operand("of")?}),
        "length" => {
            let [entity] = body
                .get("of")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .ok_or("spatial length curves are missing")?
            else {
                return Err("spatial length of several curves is not supported yet".into());
            };
            let entity = entity
                .as_str()
                .filter(|id| entities.contains(id))
                .ok_or("a spatial constraint entity is missing")?;
            let dimension = body.get("value").ok_or("a spatial dimension is missing")?;
            if kind(dimension) != Some("parameter") {
                return Err("spatial length without a parameter is not supported yet".into());
            }
            json!({"kind":"line_length","entity":entity,"parameter":payload(dimension)})
        }
        "distance" => {
            if body.get("along").is_some() || body.get("doubled").is_some() {
                return Err("directed spatial distances are not supported yet".into());
            }
            let dimension = body.get("value").ok_or("a spatial dimension is missing")?;
            if kind(dimension) != Some("parameter") {
                return Err("spatial distance without a parameter is not supported yet".into());
            }
            json!({"kind":"point_distance","first":operand("a")?,"second":operand("b")?,"parameter":payload(dimension)})
        }
        "parallel" if body.pointer("/b/kind").and_then(Value::as_str) == Some("model") => {
            let selection = body
                .pointer("/b/value")
                .ok_or("its spatial axis is missing")?;
            if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input")
                || selection.as_object().is_none_or(|o| o.len() != 2)
                || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
            {
                return Err("its spatial axis is not an input principal axis".into());
            }
            let picks = selection
                .pointer("/picks/value")
                .and_then(Value::as_array)
                .ok_or("its spatial axis pick is missing")?;
            let [pick] = picks.as_slice() else {
                return Err("its spatial axis pick is ambiguous".into());
            };
            let target = pick
                .get("target")
                .ok_or("its spatial axis target is missing")?;
            if pick.as_object().is_none_or(|o| o.len() != 1)
                || kind(target) != Some("principal")
                || payload(target).get("container").is_some()
            {
                return Err("its spatial axis is not a definition principal axis".into());
            }
            let direction = match text(payload(target), "entity") {
                Some("x_axis") => [1.0, 0.0, 0.0],
                Some("y_axis") => [0.0, 1.0, 0.0],
                Some("z_axis") => [0.0, 0.0, 1.0],
                _ => return Err("its spatial principal pick is not an axis".into()),
            };
            json!({"kind":"parallel_to_direction","entity":operand("a")?,"direction":xyz(direction)})
        }
        "coincident" | "parallel" | "perpendicular" | "collinear" | "tangent" => {
            json!({"kind":family,"first":operand("a")?,"second":operand("b")?})
        }
        _ => {
            return Err(format!(
                "spatial {family} constraints are not supported yet"
            ))
        }
    };
    let mut out = json!({"id":id,"sketch":sketch,"definition":definition});
    if let Some(fields) = out.as_object_mut() {
        if let Some(name) = row.get("name") {
            fields.insert("name".into(), name.clone());
        }
        if let Some(active) = row.get("active") {
            if kind(active) != Some("literal") || !payload(active).is_boolean() {
                return Err("spatial constraint activity is not supported yet".into());
            }
            fields.insert("active".into(), payload(active).clone());
        }
    }
    Ok(out)
}

fn point(body: &Value, field: &str) -> Result<Value, String> {
    body.get(field)
        .and_then(vector)
        .filter(|p| p.iter().all(|v| v.is_finite()))
        .map(xyz)
        .ok_or_else(|| format!("a spatial curve's {field} is missing"))
}

fn scalar(body: &Value, field: &str) -> Result<f64, String> {
    body.get(field)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("a spatial curve's {field} is missing"))
}

/// The geometry row of one solved curve. A curve that cannot be written does not take
/// a Fusion sketch with it: its row says why, and the writer leaves out that one curve.
fn curve_row(solved: &Value, fusion: bool) -> Result<Value, String> {
    match curve(solved) {
        Err(why) if fusion => {
            let carrier = payload(solved).get("carrier").and_then(kind);
            let why = if carrier == Some("ellipse") {
                "ellipses and elliptical arcs in a 3D sketch are not supported yet".into()
            } else {
                why
            };
            Ok(json!({"kind":"not_carried","why":why}))
        }
        row => row,
    }
}

fn curve(curve: &Value) -> Result<Value, String> {
    let body = payload(curve);
    match kind(curve) {
        Some("point") => vector(body)
            .map(xyz)
            .map(|position| json!({"kind":"point","position":position}))
            .ok_or_else(|| "a spatial point is missing".into()),
        Some("line") => {
            Ok(json!({"kind":"line","start":point(body,"start")?,"end":point(body,"end")?}))
        }
        Some("circle") => Ok(json!({"kind":"circle","center":point(body,"center")?,
            "normal":point(body,"normal")?,"radius":scalar(body,"radius")?})),
        Some("bounded") => {
            let carrier = body.get("carrier").ok_or("a spatial carrier is missing")?;
            let range = body.get("range").and_then(Value::as_array);
            match kind(carrier) {
                Some("line") => {
                    let origin = carrier
                        .get("origin")
                        .and_then(vector)
                        .ok_or("a spatial line origin is missing")?;
                    let direction = carrier
                        .get("direction")
                        .and_then(vector)
                        .ok_or("a spatial line direction is missing")?;
                    let range = range.ok_or("a spatial line interval is missing")?;
                    let at = |i| -> Result<Value, String> {
                        let t = range
                            .get(i)
                            .and_then(Value::as_f64)
                            .ok_or("a spatial line bound is missing")?;
                        Ok(xyz([
                            origin[0] + t * direction[0],
                            origin[1] + t * direction[1],
                            origin[2] + t * direction[2],
                        ]))
                    };
                    Ok(json!({"kind":"line","start":at(0)?,"end":at(1)?}))
                }
                Some("circle") => {
                    let mut row = json!({"kind":"circle","center":point(carrier,"center")?,"normal":point(carrier,"axis")?,"radius":scalar(carrier,"radius")?,
                        "reference_direction":point(carrier,"ref_direction")?});
                    if let Some(range) = range {
                        let start = range
                            .first()
                            .cloned()
                            .ok_or("a spatial arc start is missing")?;
                        let end = range
                            .get(1)
                            .cloned()
                            .ok_or("a spatial arc end is missing")?;
                        row = json!({"kind":"arc","center":point(carrier,"center")?,"normal":point(carrier,"axis")?,"radius":scalar(carrier,"radius")?,
                            "reference_direction":point(carrier,"ref_direction")?,"start_angle":start,"end_angle":end});
                    }
                    Ok(row)
                }
                Some("nurbs") if range.is_none() => {
                    let mut curve = carrier.clone();
                    if let Some(fields) = curve.as_object_mut() {
                        fields.remove("kind");
                    }
                    Ok(json!({"kind":"nurbs","curve":curve}))
                }
                _ => Err(format!(
                    "a spatial {} curve with {} interval is not supported yet",
                    kind(carrier).unwrap_or("unstated"),
                    if range.is_some() {
                        "a bounded"
                    } else {
                        "an unstated"
                    }
                )),
            }
        }
        // Other families require their full frame and parameterization, never samples.
        Some(family) => Err(format!("spatial {family} geometry is not supported yet")),
        None => Err("a spatial curve has no kind".into()),
    }
}

/// A point of the plane that a flat 3D sketch curve lies in: an end of a line, the center of a
/// circle or an arc, or a pole of a spline. `None` for a point and for a curve that is not read.
pub(super) fn plane_point(entity: &Value) -> Option<[f64; 3]> {
    let definition = entity.get("definition")?;
    let solved = match kind(definition)? {
        "free" => payload(definition),
        "defined" => payload(definition).get("solved")?,
        _ => return None,
    };
    let row = curve(solved).ok()?;
    let point = match kind(&row)? {
        "line" => row.get("start"),
        "circle" | "arc" => row.get("center"),
        "nurbs" => row
            .pointer("/curve/poles/points/0")
            .map(|pole| pole.get("point").unwrap_or(pole)),
        _ => None,
    };
    point.and_then(vector)
}

#[cfg(test)]
mod tests;
