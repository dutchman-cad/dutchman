//! Experimental constraint rows. No converter calls this reader.
//! A missing neutral fact declines the scope rather than guessing solver intent.
use super::json::{kind, payload, text};
use super::parameters::Parameter;
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const MAX_RECORDS: usize = 100_000;
const MAX_VALUES: usize = 1_000_000;

#[derive(Debug, PartialEq)]
pub(crate) struct Constraints {
    pub(crate) owner: String,
    pub(crate) sketch: String,
    pub(crate) rows: Vec<Value>,
    pub(crate) parameters: Vec<Parameter>,
}

pub(crate) fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<Constraints>,
) -> ScopeRead<Constraints, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        for arena in [
            "sketch_constraints",
            "sketch_entities",
            "sketches",
            "parameters",
        ] {
            if scope.design.rows(arena).len() > MAX_RECORDS {
                return Err(format!(
                    "too many {arena} records to read sketch constraints"
                ));
            }
        }
        let geometry = super::sketch_geometry::read(view, definition, |_| Vec::new());
        if geometry.source != Source::Design {
            return Err(format!(
                "constraint sketch ownership is not established: {:?}",
                geometry.fallback
            ));
        }
        let parameters = super::parameters::read(view, definition, |_| Vec::new());
        if parameters.source != Source::Design
            && parameters.fallback != Some(crate::ir_read::Fallback::EmptyDesign)
        {
            return Err(format!(
                "constraint parameters are not established: {:?}",
                parameters.fallback
            ));
        }
        let mut parameter_index = BTreeMap::new();
        for parameter in &parameters.rows {
            parameter_index.insert(parameter.id.as_str(), parameter);
        }
        let mut entities = BTreeMap::new();
        for entity in scope.design.rows("sketch_entities") {
            let id = text(entity, "id").ok_or("a constraint entity has no id")?;
            let sketch = text(entity, "sketch").ok_or("a constraint entity has no sketch")?;
            let curve = entity.get("definition").map(payload).and_then(kind);
            if entities.insert(id, (sketch, curve)).is_some() {
                return Err("constraint entity identities are ambiguous".into());
            }
        }
        let mut all_sketches = BTreeSet::new();
        for sketch in scope.design.rows("sketches") {
            let id = text(sketch, "id").ok_or("a constraint sketch has no id")?;
            if !all_sketches.insert(id) {
                return Err("constraint sketch identities are ambiguous".into());
            }
        }
        let mut grouped: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
        let mut ids = BTreeSet::new();
        let mut budget = MAX_VALUES;
        for row in scope.design.rows("sketch_constraints") {
            bounded(row, 0, &mut budget)?;
            let id = text(row, "id").ok_or("a constraint has no id")?;
            if !ids.insert(id) {
                return Err(format!("constraint {id} is ambiguous"));
            }
            let sketch = text(row, "sketch").ok_or("a constraint has no sketch")?;
            if !all_sketches.contains(sketch) {
                return Err("a constraint names a missing sketch".into());
            }
            grouped.entry(sketch).or_default().push(row);
        }
        let mut out = Vec::new();
        for geometry in geometry.rows {
            let sketch = text(&geometry.sketch, "id").ok_or("a constraint sketch has no id")?;
            let mut reader = Relations {
                sketch,
                entities: &entities,
                parameters: &parameter_index,
                used: BTreeSet::new(),
            };
            let mut rows = Vec::new();
            for row in grouped.get(sketch).into_iter().flatten() {
                rows.push(reader.row(row)?);
            }
            let used = reader.used;
            // Keep the parameter reader's owner/position order, not reference order.
            let selected = parameters
                .rows
                .iter()
                .filter(|p| used.contains(p.id.as_str()))
                .map(|p| Parameter {
                    id: p.id.clone(),
                    owner: p.owner.clone(),
                    entry: p.entry.clone(),
                })
                .collect();
            out.push(Constraints {
                owner: geometry.owner,
                sketch: sketch.into(),
                rows,
                parameters: selected,
            });
        }
        Ok(out)
    })
}

fn bounded(value: &Value, depth: usize, remaining: &mut usize) -> Result<(), String> {
    *remaining = remaining
        .checked_sub(1)
        .ok_or("too many constraint values")?;
    if depth > 16 {
        return Err("constraint values are nested too deeply".into());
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
        Value::String(text) if text.len() > 65_536 => {
            return Err("constraint text is too long".into());
        }
        _ => (),
    }
    Ok(())
}

struct Relations<'a> {
    sketch: &'a str,
    entities: &'a BTreeMap<&'a str, (&'a str, Option<&'a str>)>,
    parameters: &'a BTreeMap<&'a str, &'a Parameter>,
    used: BTreeSet<String>,
}
impl Relations<'_> {
    fn entity(&self, value: &Value) -> Result<String, String> {
        let id = value.as_str().ok_or("a constraint entity id is missing")?;
        if self.entities.get(id).map(|(sketch, _)| *sketch) != Some(self.sketch) {
            return Err("a constraint entity is missing or outside its sketch".into());
        }
        Ok(id.into())
    }
    fn operand(&self, value: &Value) -> Result<String, String> {
        if kind(value) != Some("entity") {
            return Err("frame or model constraint operands are not supported yet".into());
        }
        self.entity(payload(value))
    }
    fn dimension(&mut self, value: &Value, definition: &mut Value) -> Result<(), String> {
        match kind(value) {
            // Legacy dimensions bind a parameter; do not manufacture one for a literal.
            Some("literal") => {
                return Err("literal constraint dimensions are not supported yet".into())
            }
            Some("parameter") => {
                let id = payload(value)
                    .as_str()
                    .ok_or("a dimension parameter id is missing")?;
                let parameter = self
                    .parameters
                    .get(id)
                    .ok_or_else(|| format!("dimension parameter {id} is missing"))?;
                let expected_unit = if text(definition, "kind") == Some("angle") {
                    "deg"
                } else {
                    "mm"
                };
                if parameter.entry.unit != Some(expected_unit) {
                    return Err("the constraint dimension parameter has a different unit".into());
                }
                self.used.insert(id.into());
                if let Some(fields) = definition.as_object_mut() {
                    fields.insert("parameter".into(), json!(id));
                }
            }
            _ => return Err("this constraint dimension binding is not supported yet".into()),
        }
        Ok(())
    }
    fn row(&mut self, row: &Value) -> Result<Value, String> {
        for key in ["native_options", "source_settings"] {
            if row
                .get(key)
                .is_some_and(|v| v.as_object().is_none_or(|m| !m.is_empty()))
            {
                return Err(format!("constraint {key} are not supported yet"));
            }
        }
        let relation = row
            .get("relation")
            .ok_or("a constraint relation is missing")?;
        let family = kind(relation).ok_or("a constraint family is missing")?;
        let definition = self
            .relation(family, payload(relation))
            .map_err(|reason| format!("{family} constraint: {reason}"))?;
        let mut result = json!({"id": text(row,"id").ok_or("a constraint id is missing")?, "sketch": self.sketch, "definition": definition});
        if let Some(fields) = result.as_object_mut() {
            if let Some(name) = row.get("name") {
                fields.insert("name".into(), name.clone());
            }
            if let Some(active) = row.get("active") {
                if kind(active) != Some("literal") || !payload(active).is_boolean() {
                    return Err(format!("{family} constraint activity is not supported yet"));
                }
                fields.insert("active".into(), payload(active).clone());
            }
        }
        // Do not fabricate status, driving, or virtual-space flags.
        Ok(result)
    }
    fn relation(&mut self, family: &str, body: &Value) -> Result<Value, String> {
        let field = |key| {
            body.get(key)
                .ok_or_else(|| format!("the {key} operand is missing"))
        };
        let result = match family {
            "coincident" => {
                json!({"kind":family,"entities":[self.operand(field("a")?)?,self.operand(field("b")?)?]})
            }
            "concentric" | "collinear" | "parallel" | "perpendicular" | "tangent" | "curvature" => {
                if body.get("contact").is_some() {
                    return Err("contact operands are not supported yet".into());
                }
                json!({"kind":family,"first":self.operand(field("a")?)?,"second":self.operand(field("b")?)?})
            }
            "horizontal" | "vertical" => {
                if body.get("b").is_some() {
                    return Err("two-point alignment is not supported yet".into());
                }
                json!({"kind":family,"entity":self.operand(field("a")?)?})
            }
            "fixed" => json!({"kind":family,"entity":self.operand(field("of")?)?}),
            "midpoint" => {
                json!({"kind":family,"point":{"kind":"entity","value":self.entity(field("point")?)?},"entity":self.operand(field("of")?)?})
            }
            "symmetric" => {
                let a = self.operand(field("a")?)?;
                let b = self.operand(field("b")?)?;
                let about = self.operand(field("about")?)?;
                let curve = |id: &str| self.entities.get(id).and_then(|(_, curve)| *curve);
                if curve(&a) != Some("point") || curve(&b) != Some("point") {
                    return Err("curve symmetry is not supported yet".into());
                }
                match curve(&about) {
                    Some("line") => {
                        json!({"kind":family,"first":{"kind":"entity","value":a},"second":{"kind":"entity","value":b},"axis":about})
                    }
                    Some("point") => {
                        json!({"kind":"point_symmetric","first":{"kind":"entity","value":a},"second":{"kind":"entity","value":b},"center":{"kind":"entity","value":about}})
                    }
                    _ => return Err("this symmetry carrier is not supported yet".into()),
                }
            }
            "equal" => {
                let members = field("members")?
                    .as_array()
                    .ok_or("equal members are missing")?;
                let [a, b] = members.as_slice() else {
                    return Err("equal member sets are not supported yet".into());
                };
                json!({"kind":family,"first":self.operand(a)?,"second":self.operand(b)?})
            }
            "radial" => {
                let measure = text(body, "measure").ok_or("the radial measure is missing")?;
                if !matches!(measure, "radius" | "diameter") {
                    return Err("this radial measure is not supported yet".into());
                }
                let mut result = json!({"kind":measure,"entity":self.entity(field("of")?)?});
                self.dimension(field("value")?, &mut result)?;
                result
            }
            "distance" => {
                if body.get("along").is_some() || body.get("doubled").is_some() {
                    return Err("directed or doubled distance is not supported yet".into());
                }
                let mut result = json!({"kind":family,"entities":[self.operand(field("a")?)?,self.operand(field("b")?)?]});
                self.dimension(field("value")?, &mut result)?;
                result
            }
            "angle" => {
                if body.get("sector").is_some() {
                    return Err("angle sectors are not supported yet".into());
                }
                let between = field("between")?;
                if kind(between) != Some("between") {
                    return Err("this angle operand family is not supported yet".into());
                }
                let pair = payload(between)
                    .as_array()
                    .ok_or("angle operands are missing")?;
                let [a, b] = pair.as_slice() else {
                    return Err("angle needs two operands".into());
                };
                let mut result =
                    json!({"kind":family,"first":self.operand(a)?,"second":self.operand(b)?});
                self.dimension(field("value")?, &mut result)?;
                result
            }
            _ => return Err(format!("{family} is not supported yet")),
        };
        Ok(result)
    }
}
#[cfg(test)]
#[path = "sketch_constraints/tests.rs"]
mod tests;
