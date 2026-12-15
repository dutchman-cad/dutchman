//! Atomic spatial sketch reads for the internal design port.
//! Keep this disconnected from conversion until the complete parity gate passes.
use super::json::{kind, payload, text, vector, xyz};
use crate::ir_read::{ReadView, ScopeRead, Source};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const MAX_RECORDS: usize = 100_000;
const MAX_VALUES: usize = 1_000_000;

#[derive(Debug, PartialEq)]
pub struct Spatial {
    pub owner: String,
    pub sketch: Value,
    pub entities: Vec<Value>,
    pub constraints: Vec<Value>,
    /// Notes for the caller to carry into its report.
    pub notes: Vec<String>,
}

pub fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(crate::ir_read::Scope<'_>) -> Vec<Spatial>,
) -> ScopeRead<Spatial, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let mut budget = MAX_VALUES;
        for arena in [
            "scopes",
            "containers",
            "features",
            "spatial_sketches",
            "spatial_sketch_entities",
            "spatial_sketch_constraints",
        ] {
            let rows = scope.design.rows(arena);
            if rows.len() > MAX_RECORDS {
                return Err(format!("too many {arena} records to read spatial sketches"));
            }
            for row in rows {
                super::sketch_geometry::bounded(row, 0, &mut budget)?;
            }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| Vec::new());
        if timeline.source != Source::Design {
            return Err(format!(
                "spatial sketch ownership is not established: {:?}",
                timeline.fallback
            ));
        }
        let owners = super::sketch_geometry::owners(scope)?;
        let mut sketches = BTreeMap::new();
        for sketch in scope.design.rows("spatial_sketches") {
            let id = text(sketch, "id").ok_or("a spatial sketch has no id")?;
            if sketches.insert(id, sketch).is_some() {
                return Err("spatial sketch identities are ambiguous".into());
            }
        }
        let mut entities: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
        let mut ids = BTreeSet::new();
        for row in scope.design.rows("spatial_sketch_entities") {
            let id = text(row, "id").ok_or("a spatial entity has no id")?;
            if !ids.insert(id) {
                return Err("spatial entity identities are ambiguous".into());
            }
            let sketch = text(row, "sketch").ok_or("a spatial entity has no sketch")?;
            if !sketches.contains_key(sketch) {
                return Err("a spatial entity names a missing sketch".into());
            }
            entities.entry(sketch).or_default().push(row);
        }
        let mut constraints: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
        let mut ids = BTreeSet::new();
        for row in scope.design.rows("spatial_sketch_constraints") {
            let id = text(row, "id").ok_or("a spatial constraint has no id")?;
            if !ids.insert(id) {
                return Err("spatial constraint identities are ambiguous".into());
            }
            let sketch = text(row, "sketch").ok_or("a spatial constraint has no sketch")?;
            if !sketches.contains_key(sketch) {
                return Err("a spatial constraint names a missing sketch".into());
            }
            constraints.entry(sketch).or_default().push(row);
        }
        // Scan once, after bounding all source trees. Include solved derivations as
        // consumers as well as features. Unknown picks cannot prove non-use.
        let mut references = BTreeSet::new();
        let mut unresolved = false;
        for feature in scope.design.rows("features") {
            collect_references(feature, &mut references, &mut unresolved);
        }
        for entity in scope.design.rows("spatial_sketch_entities") {
            for field in ["definition", "roles"] {
                if let Some(value) = entity.get(field) {
                    collect_references(value, &mut references, &mut unresolved);
                }
            }
        }
        let mut out = Vec::new();
        // Preserve source arena order, including repeated names and distinct instances.
        for sketch in scope.design.rows("spatial_sketches") {
            let id = text(sketch, "id").ok_or("a spatial sketch has no id")?;
            let owner = text(sketch, "owner").ok_or("a spatial sketch has no owner")?;
            let claims = owners
                .get(owner)
                .ok_or("a spatial sketch owner is missing")?;
            let [claim] = claims.as_slice() else {
                return Err("a spatial sketch owner is ambiguous".into());
            };
            if claim != definition {
                continue;
            }
            // No region may be silently replaced by an empty profile list.
            if sketch
                .get("profiles")
                .and_then(Value::as_array)
                .is_none_or(|p| !p.is_empty())
            {
                return Err("spatial region winding and frame are not supported yet".into());
            }
            let entity_ids: BTreeSet<_> = entities
                .get(id)
                .into_iter()
                .flatten()
                .filter_map(|e| text(e, "id"))
                .collect();
            let mut rows = Vec::new();
            let mut notes = Vec::new();
            for entity in entities.get(id).into_iter().flatten() {
                let entity_id = text(entity, "id").ok_or("a spatial entity has no id")?;
                let unused = !unresolved
                    && !references.contains(entity_id)
                    && !references.contains(id);
                let unknown = entity
                    .get("construction")
                    .and_then(Value::as_bool)
                    .is_none();
                rows.push(entity_row(entity, id, &entity_ids, unused)?);
                if unknown {
                    notes.push(format!(
                        "spatial entity {entity_id} has no stated construction state; carried as construction because no feature picks it"
                    ));
                }
            }
            let mut row = json!({"id":id,"profiles":[]});
            if let (Some(name), Some(object)) = (text(sketch, "name"), row.as_object_mut()) {
                object.insert("name".into(), json!(name));
            }
            out.push(Spatial {
                owner: owner.into(),
                sketch: row,
                constraints: constraints
                    .get(id)
                    .into_iter()
                    .flatten()
                    .map(|row| constraint_row(row, id, &entity_ids))
                    .collect::<Result<_, _>>()?,
                entities: rows,
                notes,
            });
        }
        Ok(out)
    })
}

// A conservative reference inventory: strings outside picks may keep a refusal,
// but can never incorrectly establish that a selected entity is unused.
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
) -> Result<Value, String> {
    let id = text(entity, "id").ok_or("a spatial entity has no id")?;
    let construction = entity
        .get("construction")
        .and_then(Value::as_bool)
        .or_else(|| unused.then_some(true))
        .ok_or("a spatial entity's construction state is unknown")?;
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
        Some("free") => curve(payload(definition))?,
        Some("defined") => {
            let body = payload(definition);
            let form = body
                .get("form")
                .ok_or("a spatial defining form is missing")?;
            if kind(form) != Some("derived")
                || payload(form).get("mode").and_then(kind) != Some("include")
            {
                return Err("this spatial defining form is not supported yet".into());
            }
            let source = payload(form)
                .get("source")
                .ok_or("spatial Include source instances are missing")?;
            ordered_selection(source)?;
            // The solved curve is already in the host sketch's coordinates. Applying
            // the occurrence transform again would place an Include twice.
            let solved = body
                .get("solved")
                .ok_or("spatial Include solved geometry is missing")?;
            if let Some(fields) = row.as_object_mut() {
                fields.insert("design_derivation".into(), payload(form).clone());
            }
            curve(solved)?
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

/// Validate the public wire contract before retaining the complete selection. In
/// particular, occurrence paths are part of identity: two instances of one edge
/// must not collapse to one pick. Rules without a cached result are incomplete.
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
        // Other families require their full frame and parameterization, never samples.
        Some(family) => Err(format!("spatial {family} geometry is not supported yet")),
        None => Err("a spatial curve has no kind".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir_read::Fallback;

    fn document() -> Value {
        json!({"design":{
            "scopes":[{"definition":"part","roots":["t"]}],
            "containers":[{"kind":"ordered","value":{"id":"t","members":[
                {"kind":"feature","value":"f"}],"rollback":{"kind":"end"}}}],
            "features":[{"id":"f"}],
            "spatial_sketches":[{"id":"s","owner":"f","name":"Sketch","profiles":[]}],
            "spatial_sketch_entities":[{"id":"e","sketch":"s","construction":false,
                "roles":[],"definition":{"kind":"free","value":{"kind":"line","value":{
                    "start":[1,2,3],"end":[4,6,9]}}}}]
        }})
    }

    fn baseline() -> Vec<Spatial> {
        vec![Spatial {
            owner: "f".into(),
            sketch: json!({"id":"s","name":"Sketch","profiles":[]}),
            entities: vec![
                json!({"id":"e","sketch":"s","construction":false,"geometry":{
                "kind":"line","start":{"x":1.0,"y":2.0,"z":3.0},"end":{"x":4.0,"y":6.0,"z":9.0}}}),
            ],
            constraints: vec![],
            notes: vec![],
        }]
    }

    #[test]
    fn spatial_rows_match_the_legacy_baseline_and_design_only_read() {
        let mut doc = document();
        doc["model"] = json!({"spatial_sketches":[baseline()[0].sketch]});
        for legacy_present in [true, false] {
            if !legacy_present {
                doc.as_object_mut().unwrap().remove("model");
            }
            let view = ReadView::from_test_document(doc.clone());
            let result = read(&view, "part", |_| baseline());
            assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
            assert_eq!(result.rows, baseline());
            assert_eq!(result.fallback, None);
        }
    }

    #[test]
    fn incomplete_regions_keep_the_entire_legacy_scope_and_reason() {
        let mut doc = document();
        doc["design"]["spatial_sketches"][0]["profiles"] =
            json!([{"boundary":[{"entity":"e","reversed":true}]}]);
        let result = read(&ReadView::from_test_document(doc), "part", |_| baseline());
        assert_eq!(result.source, Source::Legacy);
        assert_eq!(result.rows, baseline());
        assert_eq!(
            result.fallback,
            Some(Fallback::Incomplete(
                "spatial region winding and frame are not supported yet".into()
            ))
        );
    }

    #[test]
    fn unsupported_roles_and_include_never_publish_partial_rows() {
        for (field, value, reason) in [
            ("roles", json!(["reference"]), "role"),
            ("definition", json!({"kind":"include"}), "source instances"),
        ] {
            let mut doc = document();
            doc["design"]["spatial_sketch_entities"][0][field] = value;
            let result = read(&ReadView::from_test_document(doc), "part", |_| baseline());
            assert_eq!(result.rows, baseline());
            assert!(
                matches!(result.fallback,Some(Fallback::Incomplete(ref r)) if r.contains(reason))
            );
        }
    }

    #[test]
    fn unknown_construction_is_carried_only_when_unused() {
        for picks in [
            json!({"kind":"named","value":[]}),
            json!({"kind":"named","value":[{"target":{"kind":"spatial_sketch_entity","value":"other"}}]}),
            json!({"kind":"named","value":[{"target":{"kind":"spatial_sketch_entity","value":"e"}}]}),
            json!({"kind":"rule","value":{"resolved":[{"target":{"kind":"spatial_sketch_entity","value":"e"}}]}}),
            json!({"kind":"unread"}),
        ] {
            let mut doc = document();
            doc["design"]["spatial_sketch_entities"][0]["construction"] = Value::Null;
            doc["design"]["features"][0]["definition"] = json!({"operation":{
                "kind":"sweep","value":{"path":{"picks":picks}}}});
            let result = read(&ReadView::from_test_document(doc), "part", |_| baseline());
            if picks == json!({"kind":"named","value":[]})
                || picks.pointer("/value/0/target/value") == Some(&json!("other"))
            {
                assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
                assert_eq!(result.rows[0].entities[0]["construction"], true);
                assert_eq!(result.rows[0].notes.len(), 1);
                assert!(result.rows[0].notes[0].contains("carried as construction"));
            } else {
                assert_eq!(result.rows, baseline());
                assert!(matches!(result.fallback,
                    Some(Fallback::Incomplete(ref r)) if r.contains("construction state is unknown")));
            }
        }
    }

    #[test]
    fn duplicate_entities_and_scope_claims_are_refused() {
        let mut doc = document();
        let duplicate = doc["design"]["spatial_sketch_entities"][0].clone();
        doc["design"]["spatial_sketch_entities"]
            .as_array_mut()
            .unwrap()
            .push(duplicate);
        let result = read(&ReadView::from_test_document(doc), "part", |_| baseline());
        assert!(
            matches!(result.fallback,Some(Fallback::Incomplete(ref r)) if r.contains("ambiguous"))
        );
        let mut doc = document();
        let duplicate = doc["design"]["scopes"][0].clone();
        doc["design"]["scopes"]
            .as_array_mut()
            .unwrap()
            .push(duplicate);
        let result = read(&ReadView::from_test_document(doc), "part", |_| baseline());
        assert_eq!(result.fallback, Some(Fallback::AmbiguousScope));
    }
    fn included_document() -> Value {
        let mut doc = document();
        let free = doc["design"]["spatial_sketch_entities"][0]["definition"]["value"].clone();
        let source = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
            {"target":{"kind":"spatial_sketch_entity","value":"test:model:spatial_sketch_entity#source"},
             "context":{"kind":"occurrence","value":[{"occurrence":{"kind":"occurrence","value":"test:model:occurrence#left"}}]}},
            {"target":{"kind":"spatial_sketch_entity","value":"test:model:spatial_sketch_entity#source"},
             "context":{"kind":"occurrence","value":[{"occurrence":{"kind":"occurrence","value":"test:model:occurrence#right"}}]}}
        ]}});
        doc["design"]["spatial_sketch_entities"][0]["definition"] = json!({"kind":"defined","value":{
            "form":{"kind":"derived","value":{"mode":{"kind":"include"},"source":source}},
            "solved":free}});
        doc
    }

    #[test]
    fn include_keeps_ordered_instances_and_host_coordinates_without_legacy() {
        let doc = included_document();
        let expected = doc["design"]["spatial_sketch_entities"][0]["definition"]["value"]["form"]
            ["value"]
            .clone();
        let result = read(&ReadView::from_test_document(doc), "part", |_| baseline());
        assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
        assert_eq!(
            result.rows[0].entities[0]["geometry"],
            baseline()[0].entities[0]["geometry"]
        );
        assert_eq!(result.rows[0].entities[0]["design_derivation"], expected);
    }

    #[test]
    fn include_without_solved_geometry_declines_the_whole_scope() {
        let mut doc = included_document();
        doc["design"]["spatial_sketch_entities"][0]["definition"]["value"]
            .as_object_mut()
            .unwrap()
            .remove("solved");
        let result = read(&ReadView::from_test_document(doc), "part", |_| baseline());
        assert_eq!(result.rows, baseline());
        assert!(
            matches!(result.fallback,Some(Fallback::Incomplete(ref r)) if r.contains("solved geometry"))
        );
    }

    #[test]
    fn roles_and_constraints_keep_explicit_entities_and_refuse_missing_operands() {
        let mut doc = document();
        let point = json!({"id":"p","sketch":"s","construction":false,
            "roles":[{"of":"e","role":{"kind":"start"}}],
            "definition":{"kind":"free","value":{"kind":"point","value":[1,2,3]}}});
        doc["design"]["spatial_sketch_entities"]
            .as_array_mut()
            .unwrap()
            .push(point);
        doc["design"]["spatial_sketch_constraints"] = json!([{"id":"c","sketch":"s",
            "relation":{"kind":"coincident","value":{"a":{"kind":"entity","value":"p"},
                "b":{"kind":"entity","value":"e"}}}}]);
        let result = read(&ReadView::from_test_document(doc.clone()), "part", |_| {
            baseline()
        });
        assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
        assert_eq!(
            result.rows[0].constraints[0]["definition"],
            json!({"kind":"coincident","first":"p","second":"e"})
        );
        assert_eq!(
            result.rows[0].entities[1]["design_roles"],
            json!([{"of":"e","role":{"kind":"start"}}])
        );
        doc["design"]["spatial_sketch_constraints"][0]["relation"]["value"]["b"]["value"] =
            json!("missing");
        let result = read(&ReadView::from_test_document(doc), "part", |_| baseline());
        assert_eq!(result.rows, baseline());
        assert!(
            matches!(result.fallback,Some(Fallback::Incomplete(ref r)) if r.contains("operand missing"))
        );
    }
    #[test]
    fn repeated_includes_keep_each_placed_solved_curve() {
        let mut doc = included_document();
        let mut second = doc["design"]["spatial_sketch_entities"][0].clone();
        second["id"] = json!("placed");
        second["definition"]["value"]["solved"]["value"]["start"] = json!([11, 22, 33]);
        second["definition"]["value"]["solved"]["value"]["end"] = json!([14, 26, 39]);
        doc["design"]["spatial_sketch_entities"]
            .as_array_mut()
            .unwrap()
            .push(second);
        let result = read(&ReadView::from_test_document(doc), "part", |_| baseline());
        assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
        assert_eq!(result.rows[0].entities.len(), 2);
        assert_eq!(
            result.rows[0].entities[0]["geometry"]["start"],
            json!({"x":1.0,"y":2.0,"z":3.0})
        );
        assert_eq!(
            result.rows[0].entities[1]["geometry"]["start"],
            json!({"x":11.0,"y":22.0,"z":33.0})
        );
    }

    #[test]
    fn unresolved_selection_and_excessive_depth_decline_atomically() {
        let mut doc = included_document();
        doc["design"]["spatial_sketch_entities"][0]["definition"]["value"]["form"]["value"]
            ["source"]["picks"] = json!({"kind":"unread"});
        let result = read(&ReadView::from_test_document(doc), "part", |_| baseline());
        assert_eq!(result.rows, baseline());
        assert!(
            matches!(result.fallback,Some(Fallback::Incomplete(ref r)) if r.contains("unresolved"))
        );
        let mut doc = document();
        let mut nested = json!(0);
        for _ in 0..20 {
            nested = json!([nested]);
        }
        doc["design"]["spatial_sketch_entities"][0]["roles"] = nested;
        let result = read(&ReadView::from_test_document(doc), "part", |_| baseline());
        assert_eq!(result.rows, baseline());
        assert!(
            matches!(result.fallback,Some(Fallback::Incomplete(ref r)) if r.contains("deeply"))
        );
    }
    #[test]
    fn unrepresentable_region_keeps_legacy_winding_and_frame() {
        let mut doc = included_document();
        doc["design"]["spatial_sketches"][0]["profiles"] = json!([{
            "outer":[{"entity":"e"}],"holes":[]}]);
        let mut legacy = baseline();
        legacy[0].sketch["profiles"] = json!([{
            "origin":{"x":3.0,"y":4.0,"z":5.0},
            "normal":{"x":0.0,"y":0.0,"z":-1.0},
            "u_axis":{"x":1.0,"y":0.0,"z":0.0},
            "boundary":[{"entity":"e","reversed":true}]}]);
        let result = read(&ReadView::from_test_document(doc), "part", |_| {
            let mut rows = baseline();
            rows[0].sketch = legacy[0].sketch.clone();
            rows
        });
        assert_eq!(result.source, Source::Legacy);
        assert_eq!(result.rows, legacy);
        assert_eq!(
            result.fallback,
            Some(Fallback::Incomplete(
                "spatial region winding and frame are not supported yet".into()
            ))
        );
    }
}
