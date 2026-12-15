//! Internal sweep operand transaction. No converter calls this reader.
use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::json::{kind, number, payload, text, vector, xyz};
use crate::input_edges::stored_state::{self, Request};
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};

#[derive(Debug, Clone, PartialEq)]
pub struct Sweep {
    /// Complete source identity, suppression, parameters and provenance.
    pub feature: Value,
    /// Legacy-shaped operands for the existing sweep mapper, never a new writer.
    pub operation: Value,
}

pub fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<Sweep>,
) -> ScopeRead<Sweep, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let mut budget = 1_000_000;
        for arena in [
            "features",
            "sketches",
            "sketch_entities",
            "spatial_sketches",
            "spatial_sketch_entities",
        ] {
            let rows = scope.design.rows(arena);
            if rows.len() > 100_000 {
                return Err(format!("too many {arena} records to read sweeps"));
            }
            for row in rows {
                super::sketch_geometry::bounded(row, 0, &mut budget)?;
            }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != Source::Design {
            return Err(format!(
                "sweep timeline is not complete: {:?}",
                timeline.fallback
            ));
        }
        let owners = super::sketch_geometry::owners(scope)?;
        for member in timeline.rows.iter().flat_map(|row| &row.members) {
            if owners.get(member).is_none_or(|claims| {
                claims.len() != 1 || claims.first().is_none_or(|claim| claim != definition)
            }) {
                return Err("sweep feature ownership is ambiguous".into());
            }
        }
        let features = index(scope.design.rows("features"))?;
        let mut sketches = index(scope.design.rows("sketches"))?;
        for (id, row) in index(scope.design.rows("spatial_sketches"))? {
            if sketches.insert(id, row).is_some() {
                return Err("sweep sketch identities are ambiguous".into());
            }
        }
        let mut entities = index(scope.design.rows("sketch_entities"))?;
        for (id, row) in index(scope.design.rows("spatial_sketch_entities"))? {
            if entities.insert(id, row).is_some() {
                return Err("sweep curve identities are ambiguous".into());
            }
        }
        let members: Vec<_> = timeline.rows.iter().flat_map(|row| &row.members).collect();
        let positions: BTreeMap<_, _> = members
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i))
            .collect();
        let mut out = Vec::new();
        let mut requests = Vec::new();
        for id in members {
            let feature = features
                .get(id.as_str())
                .ok_or("a sweep feature is missing")?;
            let Some(op) = feature.pointer("/definition/operation") else {
                continue;
            };
            if matches!(kind(op), Some("native" | "unresolved")) {
                return Err("a sweep operation is not resolved".into());
            }
            if kind(op) != Some("sweep") {
                continue;
            }
            if ["unstated", "placement", "driven_by"]
                .iter()
                .any(|k| feature.get(k).is_some())
            {
                return Err("sweep overrides are not supported yet".into());
            }
            let operation = payload(op);
            let _: cadmpeg_ir::design::ops::swept::Sweep =
                serde_json::from_value(operation.clone())
                    .map_err(|e| format!("the sweep is not completely readable: {e}"))?;
            for field in ["native_options", "source_settings"] {
                if operation
                    .get(field)
                    .and_then(Value::as_object)
                    .is_none_or(|v| !v.is_empty())
                {
                    return Err(format!("sweep {field} are not supported yet"));
                }
            }
            let selection = Selections {
                sketches: &sketches,
                entities: &entities,
                positions: &positions,
                consumer: id,
            };
            let row = normalize(operation, &selection)?;
            out.push(Sweep {
                feature: (*feature).clone(),
                operation: row,
            });
            requests.push(Request {
                feature: id.clone(),
                input: position(id, "before"),
                result: position(id, "after"),
            });
        }
        if !requests.is_empty() {
            let states = stored_state::read(view, definition, None, &requests, Vec::new);
            if states.source != Source::Design {
                return Err(format!(
                    "sweep state is not complete: {:?}",
                    states.fallback
                ));
            }
        }
        Ok(out)
    })
}

fn index(rows: &[Value]) -> Result<BTreeMap<&str, &Value>, String> {
    let mut out = BTreeMap::new();
    for row in rows {
        let id = text(row, "id").ok_or("a sweep operand has no id")?;
        if out.insert(id, row).is_some() {
            return Err("sweep operand identities are ambiguous".into());
        }
    }
    Ok(out)
}

fn position(id: &str, side: &str) -> Value {
    json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}})
}

struct Selections<'a> {
    sketches: &'a BTreeMap<&'a str, &'a Value>,
    entities: &'a BTreeMap<&'a str, &'a Value>,
    positions: &'a BTreeMap<&'a str, usize>,
    consumer: &'a str,
}

impl Selections<'_> {
    fn read(&self, selection: &Value, what: &str) -> Result<Value, String> {
        if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input")
            || selection.get("native").is_some()
        {
            return Err(format!("its {what} has no resolved input selection"));
        }
        let picks = selection
            .get("picks")
            .ok_or_else(|| format!("its {what} is not resolved"))?;
        let picks = match kind(picks) {
            Some("named") => payload(picks).as_array(),
            _ => None,
        }
        .filter(|p| !p.is_empty())
        .ok_or_else(|| format!("its {what} is not resolved"))?;
        let mut sketch_id = None;
        let mut curves = Vec::new();
        let mut spatial = false;
        for pick in picks {
            if pick.as_object().is_none_or(|p| p.len() != 1) {
                return Err(format!(
                    "its {what} occurrence or orientation is not supported yet"
                ));
            }
            let target = pick
                .get("target")
                .ok_or_else(|| format!("its {what} is not resolved"))?;
            let id = payload(target)
                .as_str()
                .ok_or_else(|| format!("its {what} target is missing"))?;
            let sketch = match kind(target) {
                Some("sketch") if picks.len() == 1 => id,
                Some("sketch_entity" | "spatial_sketch_entity") => {
                    spatial = kind(target) == Some("spatial_sketch_entity");
                    let entity = self
                        .entities
                        .get(id)
                        .ok_or_else(|| format!("its {what} curve is missing"))?;
                    curves.push(id);
                    text(entity, "sketch").ok_or("a sweep curve has no sketch")?
                }
                _ => return Err(format!("its {what} selection is not supported yet")),
            };
            if sketch_id.is_some_and(|s| s != sketch) {
                return Err(format!("its {what} spans several sketches"));
            }
            sketch_id = Some(sketch);
        }
        let id = sketch_id.ok_or_else(|| format!("its {what} is not resolved"))?;
        let sketch = self
            .sketches
            .get(id)
            .ok_or_else(|| format!("its {what} sketch is missing"))?;
        let owner = text(sketch, "owner").ok_or("a sweep sketch has no owner")?;
        let producer = self
            .positions
            .get(owner)
            .ok_or("a sweep sketch owner is outside the scope")?;
        let consumer = self
            .positions
            .get(self.consumer)
            .ok_or("a sweep is outside the scope")?;
        if producer >= consumer {
            return Err(format!("its {what} sketch is not available at input"));
        }
        if curves.is_empty() {
            return Ok(json!({"kind":"sketch","value":id}));
        }
        Ok(
            json!({"kind":if spatial {"spatial_sketch_curves"} else {"sketch_curves"},
            "value":{"sketch":id,"curves":curves}}),
        )
    }
}

/// Project only explicit, unoriented bodies at the feature input.
fn targets(value: &Value) -> Result<Option<Value>, String> {
    let refusal = "its sweep targets are not supported yet";
    if kind(value) == Some("all") {
        return Ok(None);
    }
    if kind(value) != Some("selected")
        || value.pointer("/at/kind").and_then(Value::as_str) != Some("input")
        || value.get("native").is_some()
    {
        return Err(refusal.into());
    }
    let picks = value
        .get("picks")
        .filter(|p| kind(p) == Some("named"))
        .and_then(|p| payload(p).as_array())
        .filter(|p| !p.is_empty())
        .ok_or(refusal)?;
    let mut bodies = Vec::new();
    for pick in picks {
        if pick.as_object().is_none_or(|p| p.len() != 1) {
            return Err(refusal.into());
        }
        let target = pick
            .get("target")
            .filter(|t| kind(t) == Some("body"))
            .ok_or(refusal)?;
        let id = payload(target).as_str().ok_or(refusal)?;
        if !bodies.contains(&id) {
            bodies.push(id);
        }
    }
    Ok(Some(json!({"kind":"bodies","value":bodies})))
}

fn normalize(op: &Value, selections: &Selections<'_>) -> Result<Value, String> {
    let section = op
        .get("section")
        .ok_or("its sweep section is not resolved")?;
    let section = match kind(section) {
        Some("profile") => {
            let profile = selections.read(section, "section")?;
            json!({"kind":"profile","value":{"kind":"planar","value":profile}})
        }
        Some("generated") => json!({"kind":"generated"}),
        _ => return Err("its sweep section is not resolved".into()),
    };
    let output = op.get("output").ok_or("its swept shape is not resolved")?;
    let shape = match output.get("body").and_then(kind) {
        Some("solid") => "solid",
        Some("sheet") => "surface",
        _ => return Err("its swept shape is not resolved".into()),
    };
    let boolean = output
        .get("boolean")
        .ok_or("its sweep combination is not resolved")?;
    let targets = boolean.get("targets").map(targets).transpose()?;
    let boolean = match kind(boolean) {
        Some("new_body") => "new_body",
        Some("apply") => {
            match boolean.get("op").and_then(kind) {
                Some(k @ ("join" | "cut" | "intersect")) => k,
                _ => return Err("its sweep combination is not supported yet".into()),
            }
        }
        _ => return Err("its sweep targets are not supported yet".into()),
    };
    let path = selections.read(op.get("path").ok_or("it has no path")?, "path")?;
    let mut row =
        json!({"kind":"sweep","shape":{"kind":shape,"section":section,"op":boolean},"path":path});
    let fields = row
        .as_object_mut()
        .ok_or("a sweep row could not be built")?;
    if let Some(Some(targets)) = targets {
        fields.insert("targets".into(), targets);
    }
    if let Some(extent) = op.get("extent") {
        fields.insert("path_extent".into(), extent_row(extent)?);
    }
    if op
        .get("placement")
        .is_some_and(|p| kind(p) != Some("in_place"))
        || op
            .get("limits")
            .and_then(Value::as_object)
            .is_none_or(|v| !v.is_empty())
    {
        return Err("sweep positioning or relimiting is not supported yet".into());
    }
    if let Some(transition) = op.get("transition") {
        let name = match kind(transition) {
            Some("carried") => "transformed",
            Some("mitre") => "right_corner",
            Some("round") => "round_corner",
            _ => return Err("its sweep corner transition is not supported yet".into()),
        };
        fields.insert("transition".into(), json!(name));
    }
    let controls = op.get("controls").ok_or("its sweep controls are missing")?;
    if let Some(orientation) = controls.get("orientation") {
        let value = match kind(orientation) {
            Some("minimum_twist") => json!({"kind":"corrected_frenet"}),
            Some("fixed") => json!({"kind":"fixed"}),
            Some("direction") => {
                let construction = payload(orientation);
                if construction
                    .get("resolved_in")
                    .and_then(Value::as_object)
                    .is_none_or(|v| !v.is_empty())
                {
                    return Err("its sweep binormal configurations are not supported yet".into());
                }
                let direction = construction
                    .get("resolved")
                    .and_then(vector)
                    .ok_or("its sweep binormal direction is not resolved")?;
                json!({"kind":"binormal","direction":xyz(direction)})
            }
            Some("curve") => json!({"kind":"auxiliary"}),
            Some("surface") => json!({"kind":"guide_surface"}),
            Some(k @ ("frenet" | "follow_path")) => json!({"kind":k}),
            _ => return Err("its sweep orientation is not supported yet".into()),
        };
        fields.insert("orientation".into(), value);
    }
    if let Some(twist) = controls.get("twist") {
        if kind(twist) != Some("angle") {
            return Err("sweep twist laws are not supported yet".into());
        }
        fields.insert("twist".into(), json!(number(payload(twist))?));
    }
    if let Some(scaling) = controls.get("scaling") {
        match kind(scaling) {
            Some("taper") => {
                fields.insert("taper".into(), json!(number(payload(scaling))?));
            }
            Some("law") if kind(payload(scaling)) == Some("linear") => {
                let law = payload(payload(scaling));
                let start = number(
                    law.get("start")
                        .ok_or("its sweep start scale is not resolved")?,
                )?;
                if start != 1.0 {
                    return Err("sweeps with a scaled start section are not supported yet".into());
                }
                let end = number(
                    law.get("end")
                        .ok_or("its sweep end scale is not resolved")?,
                )?;
                fields.insert("scale".into(), json!(end));
            }
            _ => return Err("sweep scale laws are not supported yet".into()),
        }
    }
    let guides = op
        .get("guides")
        .and_then(Value::as_array)
        .ok_or("its sweep guides are missing")?;
    if guides.len() > 1 {
        return Err("several sweep guides are not supported yet".into());
    }
    if let Some(guide) = guides.first() {
        let mut rail = json!({"path":selections.read(guide.get("path").ok_or("its guide rail is missing")?, "guide rail")?});
        if let Some(extent) = guide.get("extent") {
            if let Some(fields) = rail.as_object_mut() {
                fields.insert("extent".into(), extent_row(extent)?);
            }
        }
        fields.insert("guide_rail".into(), rail);
    }
    Ok(row)
}

fn extent_row(extent: &Value) -> Result<Value, String> {
    let mut row = serde_json::Map::new();
    for (source, target) in [("along", "along_fraction"), ("against", "against_fraction")] {
        if let Some(value) = extent.get(source) {
            row.insert(target.into(), json!(number(value)?));
        }
    }
    Ok(Value::Object(row))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir_read::Fallback;

    fn selection(id: &str) -> Value {
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
            {"target":{"kind":"sketch","value":id}}]}})
    }

    fn document() -> Value {
        let mut section = selection("test:model:sketch#s");
        section["kind"] = json!("profile");
        let delta = json!({"records":{},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
        json!({"design":{
            "scopes":[{"definition":"part","roots":["t"]}],
            "containers":[{"kind":"ordered","value":{"id":"t","members":[
                {"kind":"feature","value":"sk"},{"kind":"feature","value":"sw"}]}}],
            "features":[{"id":"sw","name":"Sweep","suppressed":false,
                "definition":{"operation":{"kind":"sweep","value":{
                    "section":section,"path":selection("test:model:sketch#s"),"controls":{},"guides":[],
                    "limits":{},"output":{"body":{"kind":"solid"},"boolean":{"kind":"new_body"}},
                    "native_options":{},"source_settings":{}}}}}, {"id":"sk"}],
            "sketches":[{"id":"test:model:sketch#s","owner":"sk"}],
            "evaluations":[
                {"id":"in","scope":"part","status":"current","of":position("sw","before"),"content":{"base":{"kind":"empty"},"delta":delta}},
                {"id":"out","scope":"part","status":"current","of":position("sw","after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":delta}}]
        }})
    }

    fn baseline(doc: &Value) -> Vec<Sweep> {
        vec![Sweep {
            feature: doc["design"]["features"][0].clone(),
            operation: json!({
            "kind":"sweep","shape":{"kind":"solid","section":{"kind":"profile","value":{
                "kind":"planar","value":{"kind":"sketch","value":"test:model:sketch#s"}}},"op":"new_body"},
            "path":{"kind":"sketch","value":"test:model:sketch#s"}}),
        }]
    }

    #[test]
    fn unsupported_sweep_targets_keep_the_named_refusal() {
        for target in [
            json!({"kind":"selected","at":{"kind":"input"},"picks":{"kind":"unread"}}),
            json!({"kind":"selected","at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"face","value":"face"}}]}}),
        ] {
            let mut doc = document();
            doc["design"]["features"][0]["definition"]["operation"]["value"]["output"]["boolean"] =
                json!({"kind":"apply","op":{"kind":"cut"},"targets":target});
            let result = read(&ReadView::from_test_document(doc), "part", |_| vec![]);
            assert_eq!(result.source, Source::Legacy);
            assert!(format!("{:?}", result.fallback)
                .contains("its sweep targets are not supported yet"));
        }
    }

    #[test]
    fn ordered_rows_match_the_baseline_without_legacy_arenas() {
        for with_legacy in [true, false] {
            let mut doc = document();
            let expected = baseline(&doc);
            if with_legacy {
                doc["model"] = json!({"features":expected[0].feature});
            }
            let result = read(&ReadView::from_test_document(doc), "part", |_| {
                expected.clone()
            });
            assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
            assert_eq!(result.rows, expected);
            assert_eq!(result.fallback, None);
        }
    }

    #[test]
    fn solid_surface_boolean_twist_and_extent_operands_are_preserved() {
        for (body, shape) in [("solid", "solid"), ("sheet", "surface")] {
            for boolean in ["new_body", "join", "cut", "intersect"] {
                let mut doc = document();
                let op = &mut doc["design"]["features"][0]["definition"]["operation"]["value"];
                op["output"]["body"] = json!({"kind":body});
                op["output"]["boolean"] = if boolean == "new_body" {
                    json!({"kind":boolean})
                } else {
                    json!({"kind":"apply","op":{"kind":boolean}})
                };
                op["controls"] = json!({"orientation":{"kind":"fixed"},"twist":{"kind":"angle","value":{"kind":"literal","value":0.5}}});
                op["extent"] = json!({"along":{"kind":"literal","value":0.5}});
                let result = read(&ReadView::from_test_document(doc), "part", |_| vec![]);
                assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
                let op = &result.rows[0].operation;
                assert_eq!(op["shape"]["kind"], shape);
                assert_eq!(op["shape"]["op"], boolean);
                assert_eq!(op["orientation"]["kind"], "fixed");
                assert_eq!(op["twist"], 0.5);
                assert_eq!(op["path_extent"]["along_fraction"], 0.5);
            }
        }
    }

    #[test]
    fn unresolved_path_or_section_keeps_the_whole_scope_and_reason() {
        for field in ["path", "section"] {
            let mut doc = document();
            let expected = baseline(&doc);
            doc["design"]["features"][0]["definition"]["operation"]["value"][field]["picks"] =
                json!({"kind":"unread"});
            let result = read(&ReadView::from_test_document(doc), "part", |_| {
                expected.clone()
            });
            assert_eq!(result.rows, expected);
            assert_eq!(result.source, Source::Legacy);
            assert_eq!(
                result.fallback,
                Some(Fallback::Incomplete(format!("its {field} is not resolved")))
            );
        }
    }

    #[test]
    fn stale_missing_and_cyclic_states_never_publish_a_prefix() {
        for mode in ["missing", "stale", "cycle"] {
            let mut doc = document();
            let expected = baseline(&doc);
            match mode {
                "missing" => doc["design"]["evaluations"] = json!([]),
                "stale" => doc["design"]["evaluations"][0]["status"] = json!("stale"),
                _ => {
                    doc["design"]["evaluations"][0]["content"]["base"] =
                        json!({"kind":"evaluation","value":"out"})
                }
            }
            let result = read(&ReadView::from_test_document(doc), "part", |_| {
                expected.clone()
            });
            assert_eq!(result.source, Source::Legacy);
            assert_eq!(result.rows, expected);
            assert!(
                matches!(result.fallback, Some(Fallback::Incomplete(ref r)) if r.contains("state"))
            );
        }
    }

    #[test]
    fn duplicate_scope_ids_forward_sketches_and_depth_are_refused() {
        for mode in ["scope", "id", "forward", "depth"] {
            let mut doc = document();
            let expected = baseline(&doc);
            match mode {
                "scope" => {
                    let row = doc["design"]["scopes"][0].clone();
                    doc["design"]["scopes"].as_array_mut().unwrap().push(row);
                }
                "id" => {
                    let row = doc["design"]["sketches"][0].clone();
                    doc["design"]["sketches"].as_array_mut().unwrap().push(row);
                }
                "forward" => doc["design"]["sketches"][0]["owner"] = json!("sw"),
                _ => {
                    let mut value = json!(0);
                    for _ in 0..20 {
                        value = json!([value]);
                    }
                    doc["design"]["features"][0]["extra"] = value;
                }
            }
            let result = read(&ReadView::from_test_document(doc), "part", |_| {
                expected.clone()
            });
            assert_eq!(result.source, Source::Legacy);
            assert_eq!(result.rows, expected);
            assert!(result.fallback.is_some());
        }
    }
}
