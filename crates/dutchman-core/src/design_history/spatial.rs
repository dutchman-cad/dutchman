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
            if constraints.get(id).is_some_and(|r| !r.is_empty()) {
                return Err("spatial design constraints are not supported yet".into());
            }
            let mut rows = Vec::new();
            for entity in entities.get(id).into_iter().flatten() {
                rows.push(entity_row(entity, id)?);
            }
            let mut row = json!({"id":id,"profiles":[]});
            if let (Some(name), Some(object)) = (text(sketch, "name"), row.as_object_mut()) {
                object.insert("name".into(), json!(name));
            }
            out.push(Spatial {
                owner: owner.into(),
                sketch: row,
                entities: rows,
                constraints: Vec::new(),
            });
        }
        Ok(out)
    })
}

fn entity_row(entity: &Value, sketch: &str) -> Result<Value, String> {
    let id = text(entity, "id").ok_or("a spatial entity has no id")?;
    let construction = entity
        .get("construction")
        .and_then(Value::as_bool)
        .ok_or("a spatial entity's construction state is unknown")?;
    if entity
        .get("roles")
        .and_then(Value::as_array)
        .is_none_or(|r| !r.is_empty())
    {
        return Err("spatial entity roles are not supported yet".into());
    }
    let definition = entity
        .get("definition")
        .ok_or("a spatial entity has no definition")?;
    if kind(definition) != Some("free") {
        return Err("spatial Include geometry and source instances are not supported yet".into());
    }
    Ok(json!({"id":id,"sketch":sketch,"construction":construction,
        "geometry":curve(payload(definition))?}))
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
            assert_eq!(result.source, Source::Design);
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
    fn unknown_construction_roles_and_include_never_publish_partial_rows() {
        for (field, value, reason) in [
            ("construction", Value::Null, "construction state"),
            ("roles", json!(["reference"]), "roles"),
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
}
