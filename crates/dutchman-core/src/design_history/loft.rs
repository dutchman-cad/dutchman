//! Internal loft reading transaction. No converter invokes this adapter.
use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::json::{kind, literal, payload, text};
use crate::input_edges::stored_state::{self, Request};
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};

#[derive(Debug, Clone, PartialEq)]
pub struct Loft {
    /// Preserve the source envelope independently of the normalized operands.
    pub feature: Value,
    pub definition: Value,
}

pub fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<Loft>,
) -> ScopeRead<Loft, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let mut budget = 1_000_000;
        for arena in ["features", "sketches", "sketch_entities", "evaluations"] {
            if scope.design.rows(arena).len() > 100_000 {
                return Err(format!("too many {arena} to read lofts"));
            }
            for row in scope.design.rows(arena) {
                super::sketch_geometry::bounded(row, 0, &mut budget)?;
            }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != Source::Design {
            return Err(format!(
                "loft timeline is not complete: {:?}",
                timeline.fallback
            ));
        }
        let members: Vec<_> = timeline.rows.iter().flat_map(|r| &r.members).collect();
        let positions: BTreeMap<_, _> = members
            .iter()
            .enumerate()
            .map(|(n, id)| (id.as_str(), n))
            .collect();
        let features = index(scope.design.rows("features"))?;
        let sketches = index(scope.design.rows("sketches"))?;
        let entities = index(scope.design.rows("sketch_entities"))?;
        let mut rows = Vec::new();
        let mut requests = Vec::new();
        for id in members {
            let feature = features
                .get(id.as_str())
                .ok_or("a loft feature is missing")?;
            let op = feature
                .pointer("/definition/operation")
                .ok_or("a loft operation is missing")?;
            if matches!(kind(op), Some("native" | "unresolved")) {
                return Err("the source has not supplied resolved loft operands".into());
            }
            if kind(op) != Some("loft") {
                continue;
            }
            if ["unstated", "placement", "driven_by"]
                .iter()
                .any(|k| feature.get(k).is_some())
                || feature.pointer("/definition/assembly").is_some()
            {
                return Err("loft overrides are not supported yet".into());
            }
            let value = payload(op);
            let _: cadmpeg_ir::design::ops::swept::Loft = serde_json::from_value(value.clone())
                .map_err(|e| format!("the loft is not completely readable: {e}"))?;
            let selections = Selections {
                sketches: &sketches,
                entities: &entities,
                positions: &positions,
                consumer: *positions
                    .get(id.as_str())
                    .ok_or("a loft has no timeline position")?,
            };
            let normalized = normalize(value, &selections)?;
            rows.push(Loft {
                feature: (*feature).clone(),
                definition: normalized,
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
                return Err(format!("loft state is not complete: {:?}", states.fallback));
            }
        }
        Ok(rows)
    })
}

fn index(rows: &[Value]) -> Result<BTreeMap<&str, &Value>, String> {
    let mut out = BTreeMap::new();
    for row in rows {
        let id = text(row, "id").ok_or("a loft operand has no identity")?;
        if out.insert(id, row).is_some() {
            return Err("loft operand identities are ambiguous".into());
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
    consumer: usize,
}

impl Selections<'_> {
    fn sketch(&self, id: &str) -> Result<(), String> {
        let row = self
            .sketches
            .get(id)
            .ok_or("a loft section or path sketch is missing")?;
        let owner = text(row, "owner").ok_or("a loft sketch owner is missing")?;
        let producer = self
            .positions
            .get(owner)
            .ok_or("a loft sketch belongs to another scope")?;
        if *producer >= self.consumer {
            return Err("a loft input sketch is not available before the loft".into());
        }
        Ok(())
    }

    fn selection(&self, selection: &Value, path: bool) -> Result<Value, String> {
        if selection.get("at").and_then(kind) != Some("input") || selection.get("native").is_some()
        {
            return Err("a loft section or path has no resolved input selection".into());
        }
        let picks = selection
            .get("picks")
            .ok_or("a loft selection has no picks")?;
        if kind(picks) != Some("named") {
            return Err("a loft section or path is unresolved".into());
        }
        let picks = payload(picks)
            .as_array()
            .filter(|p| !p.is_empty())
            .ok_or("a loft selection is empty")?;
        let mut sketch = None;
        let mut curves = Vec::new();
        for pick in picks {
            if pick.as_object().is_none_or(|p| p.len() != 1) {
                return Err("loft selection contexts are not supported yet".into());
            }
            let target = pick.get("target").ok_or("a loft pick has no target")?;
            let id = payload(target)
                .as_str()
                .ok_or("a loft target has no identity")?;
            if kind(target) == Some("sketch") && picks.len() == 1 {
                self.sketch(id)?;
                return Ok(json!({"kind":"sketch","value":id}));
            }
            if !path || kind(target) != Some("sketch_entity") {
                return Err("this loft section selection is not supported yet".into());
            }
            let entity = self
                .entities
                .get(id)
                .ok_or("a loft path entity is missing")?;
            let owner = text(entity, "sketch").ok_or("a loft path entity has no sketch")?;
            self.sketch(owner)?;
            if sketch.is_some_and(|s| s != owner) {
                return Err("a loft path crosses sketches".into());
            }
            sketch = Some(owner);
            curves.push(id);
        }
        Ok(json!({"kind":"sketch_curves","value":{"sketch":sketch,"curves":curves}}))
    }
}

fn absent(value: &Value, keys: &[&str]) -> Result<(), String> {
    if keys.iter().any(|k| value.get(k).is_some()) {
        return Err("these loft shape or section controls are not supported yet".into());
    }
    Ok(())
}

fn normalize(value: &Value, selections: &Selections<'_>) -> Result<Value, String> {
    for key in ["native_options", "source_settings"] {
        if value
            .get(key)
            .and_then(Value::as_object)
            .is_none_or(|m| !m.is_empty())
        {
            return Err("loft native options are not supported yet".into());
        }
    }
    if value
        .get("cross")
        .and_then(Value::as_array)
        .is_none_or(|v| !v.is_empty())
    {
        return Err("cross loft sections are not supported yet".into());
    }
    absent(value, &["correspondence"])?;
    let mut sections = Vec::new();
    let point = |p: &Value| -> Result<Value, String> {
        absent(p, &["condition"])?;
        let p = p.get("point").ok_or("a loft point is missing")?;
        if p.get("resolved_in")
            .and_then(Value::as_object)
            .is_none_or(|m| !m.is_empty())
        {
            return Err("loft point configurations are not supported yet".into());
        }
        let v = p
            .get("resolved")
            .and_then(super::json::vector)
            .ok_or("a loft point section has no resolved position")?;
        Ok(json!({"kind":"point","value":{"kind":"point","value":super::json::xyz(v)}}))
    };
    if let Some(start) = value.get("start") {
        sections.push(point(start)?);
    }
    for section in value
        .get("sections")
        .and_then(Value::as_array)
        .ok_or("loft sections are missing")?
    {
        absent(
            section,
            &["flip", "seam", "condition", "trim_support", "spine_point"],
        )?;
        let form = section
            .get("form")
            .ok_or("a loft section form is missing")?;
        if kind(form) != Some("profile") {
            return Err("placed loft sections are not supported yet".into());
        }
        sections.push(json!({"kind":"profile","value":selections.selection(form, false)?}));
    }
    if let Some(end) = value.get("end") {
        sections.push(point(end)?);
    }
    let mut out = json!({"sections":sections});
    let object = out.as_object_mut().ok_or("a loft row cannot be formed")?;
    let shape = value
        .get("shape")
        .ok_or("loft shape controls are missing")?;
    absent(
        shape,
        &["style", "rebuild", "relimit", "smoothing", "section_law"],
    )?;
    for key in ["closed", "ruled", "max_degree"] {
        if let Some(d) = shape.get(key) {
            object.insert(
                key.into(),
                literal(d)
                    .ok_or("a loft shape control is unresolved")?
                    .clone(),
            );
        }
    }
    let output = value.get("output").ok_or("loft output is missing")?;
    object.insert(
        "solid".into(),
        match output.get("body").and_then(kind) {
            Some("solid") => json!(true),
            Some("sheet") => json!(false),
            _ => return Err("the loft output form is unresolved".into()),
        },
    );
    let boolean = output.get("boolean");
    let op = match boolean.and_then(kind) {
        Some("new_body") => "new_body",
        Some("apply") => {
            let b = boolean.ok_or("loft combination is missing")?;
            if b.get("targets").is_some() {
                return Err("named loft combination targets are not supported yet".into());
            }
            b.get("op")
                .and_then(kind)
                .filter(|op| matches!(*op, "join" | "cut" | "intersect"))
                .unwrap_or("unresolved")
        }
        _ => "unresolved",
    };
    object.insert("op".into(), json!(op));
    let guides = value
        .get("guides")
        .and_then(Value::as_array)
        .ok_or("loft guides are missing")?;
    let mut rails = Vec::new();
    for guide in guides {
        absent(guide, &["tangency", "influence"])?;
        rails.push(selections.selection(guide.get("path").ok_or("a loft path is missing")?, true)?);
    }
    if value.get("spine").is_some() {
        return Err("lofts along a centerline are not mapped yet".into());
    }
    if !rails.is_empty() {
        object.insert("guidance".into(), json!({"kind":"guides","value":rails}));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn document() -> Value {
        let pick = |id| json!({"kind":"profile","at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch","value":id}}]}});
        let delta = json!({"records":{},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
        json!({"design":{
            "scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","members":[
                {"kind":"feature","value":"a"},{"kind":"feature","value":"b"},
                {"kind":"feature","value":"loft"}]}}],
            "features":[{"id":"a","definition":{"operation":{"kind":"sketch"}}},
                {"id":"b","definition":{"operation":{"kind":"sketch"}}},
                {"id":"loft","name":"Transition","suppressed":false,"definition":{"operation":{"kind":"loft","value":{
                    "sections":[{"form":pick("test:design:sketch#2")},{"form":pick("test:design:sketch#1")}],
                    "cross":[],"guides":[],"shape":{},"output":{"body":{"kind":"solid"},"boolean":{"kind":"new_body"}},
                    "native_options":{},"source_settings":{}}}}}],
            "sketches":[{"id":"test:design:sketch#1","owner":"a"},{"id":"test:design:sketch#2","owner":"b"}],
            "evaluations":[{"id":"in","scope":"part","status":"current","of":position("loft","before"),"content":{"base":{"kind":"empty"},"delta":delta}},
                {"id":"out","scope":"part","status":"current","of":position("loft","after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":delta}}]
        }})
    }

    #[test]
    fn design_only_loft_preserves_order_and_source_envelope() {
        let wire = document();
        let expected = wire["design"]["features"][2].clone();
        let rows = read(&ReadView::from_test_document(wire), "part", |_| vec![]);
        assert_eq!(rows.source, Source::Design, "{:?}", rows.fallback);
        assert_eq!(rows.rows[0].feature, expected);
        assert_eq!(
            rows.rows[0].definition,
            json!({"sections":[
            {"kind":"profile","value":{"kind":"sketch","value":"test:design:sketch#2"}},
            {"kind":"profile","value":{"kind":"sketch","value":"test:design:sketch#1"}}],"solid":true,"op":"new_body"})
        );
    }

    #[test]
    fn incomplete_scope_keeps_all_legacy_rows_with_a_reason() {
        for case in [
            "missing",
            "future",
            "duplicate",
            "stale",
            "cycle",
            "unresolved",
            "path",
            "depth",
            "count",
            "scope",
            "optional",
        ] {
            let mut wire = document();
            match case {
                "missing" => wire["design"]["sketches"] = json!([]),
                "future" => wire["design"]["sketches"][0]["owner"] = json!("loft"),
                "duplicate" => {
                    let row = wire["design"]["sketches"][0].clone();
                    wire["design"]["sketches"].as_array_mut().unwrap().push(row);
                }
                "stale" => wire["design"]["evaluations"][0]["status"] = json!("stale"),
                "cycle" => {
                    wire["design"]["evaluations"][0]["content"]["base"] =
                        json!({"kind":"evaluation","value":"out"})
                }
                "unresolved" => {
                    wire["design"]["features"][2]["definition"]["operation"]["value"]["sections"]
                        [0]["form"]["picks"] = json!({"kind":"unresolved"})
                }
                "count" => {
                    wire["design"]["sketch_entities"] = Value::Array(vec![Value::Null; 100_001])
                }
                "optional" => {
                    wire["design"]["features"][2]["definition"]["operation"]["value"]["shape"]
                        ["closed"] = Value::Null
                }
                "path" => {
                    wire["design"]["features"][2]["definition"]["operation"]["value"]["guides"] =
                        json!([{"path":{"at":{"kind":"input"},"picks":{"kind":"unresolved"}}}])
                }
                "scope" => wire["design"]["sketches"][0]["owner"] = json!("elsewhere"),
                _ => {
                    let mut nested = json!(0);
                    for _ in 0..70 {
                        nested = json!([nested]);
                    }
                    wire["design"]["features"][2]["extra"] = nested;
                }
            }
            let old = vec![Loft {
                feature: json!({"id":"legacy"}),
                definition: json!({"native":"retained"}),
            }];
            let rows = read(&ReadView::from_test_document(wire), "part", |_| old.clone());
            assert_eq!(rows.source, Source::Legacy, "{case}");
            assert_eq!(rows.rows, old);
            assert!(
                matches!(rows.fallback, Some(crate::ir_read::Fallback::Incomplete(ref reason)) if !reason.is_empty()),
                "{case}"
            );
        }
    }
}
