//! Internal hole transaction; no converter calls this reader.
use super::json::{kind, number, payload};
use crate::input_edges::stored_state::{self, Request};
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq)]
pub struct Hole {
    pub feature: Value,
    pub operation: Value,
}

pub fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<Hole>,
) -> ScopeRead<Hole, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let mut budget = 1_000_000;
        for arena in ["features", "containers", "scopes", "sketches", "sketch_entities"] {
            if scope.design.rows(arena).len() > 100_000 { return Err("too many hole records".into()); }
            for row in scope.design.rows(arena) { super::sketch_geometry::bounded(row, 0, &mut budget)?; }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != Source::Design { return Err(format!("hole timeline is not complete: {:?}", timeline.fallback)); }
        let mut features = BTreeMap::new();
        for feature in scope.design.rows("features") {
            let id = feature.get("id").and_then(Value::as_str).ok_or("a hole feature has no id")?;
            if features.insert(id, feature).is_some() { return Err("hole feature identities are ambiguous".into()); }
        }
        let mut rows = Vec::new();
        let mut available = BTreeSet::new();
        for id in timeline.rows.iter().flat_map(|r| &r.members) {
            available.insert(id.as_str());
            let feature = features.get(id.as_str()).ok_or("a hole feature is missing")?;
            let op = feature.pointer("/definition/operation").ok_or("a hole operation is missing")?;
            match kind(op) {
                Some("hole") => {
                    for key in ["placement", "driven_by", "unstated"] {
                        if feature.get(key).is_some() { return Err(format!("hole {key} is not supported yet")); }
                    }
                    if feature.pointer("/definition/assembly").is_some() {
                        return Err("assembly hole participation is not supported yet".into());
                    }
                    let operation = build(payload(op), scope.design.rows("sketches"), scope.design.rows("sketch_entities"))?;
                    let profile = operation.pointer("/value/profile");
                    let sketch_id = profile.and_then(|profile| match kind(profile) {
                        Some("sketch") => payload(profile).as_str(),
                        Some("sketch_entities") => payload(profile).get("sketch").and_then(Value::as_str),
                        _ => None,
                    });
                    if let Some(sketch_id) = sketch_id {
                        let sketch = scope.design.find("sketches", sketch_id).ok_or("its hole sketch is missing")?;
                        let owner = sketch.get("owner").and_then(Value::as_str).ok_or("its hole sketch owner is missing")?;
                        if !available.contains(owner) {
                            return Err("its hole sketch is not available at the input".into());
                        }
                    }
                    rows.push(Hole { feature: (*feature).clone(), operation });
                },
                Some("native" | "unresolved") | None => return Err("its hole construction is not resolved".into()),
                _ => (),
            }
        }
        let requests: Vec<_> = rows.iter().map(|row| {
            let id = row.feature.get("id").cloned().unwrap_or(Value::Null);
            let position = |side| json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}});
            Request { feature: id.as_str().unwrap_or_default().to_owned(), input: position("before"), result: position("after") }
        }).collect();
        if !requests.is_empty() {
            let states = stored_state::read(view, definition, None, &requests, Vec::new);
            if states.source != Source::Design {
                return Err(format!("hole state is not complete: {:?}", states.fallback));
            }
            for (row, state) in rows.iter().zip(&states.rows) {
                for path in ["/value/face/value", "/value/extent/face/value"] {
                    for face in row.operation.pointer(path).and_then(Value::as_array).into_iter().flatten() {
                        let id = face.as_str().ok_or("its hole face identity is missing")?;
                        if state.input.records.get("faces").is_none_or(|faces| !faces.contains_key(id)) {
                            return Err("its hole face is not in the input evaluation".into());
                        }
                    }
                }
            }
        }
        Ok(rows)
    })
}

fn build(op: &Value, sketches: &[Value], entities: &[Value]) -> Result<Value, String> {
    // The pinned type rejects unknown facts rather than silently discarding them.
    let _: cadmpeg_ir::design::ops::dressup::Hole = serde_json::from_value(op.clone())
        .map_err(|e| format!("the hole is not completely readable: {e}"))?;
    for key in ["targets"] {
        if op.get(key).is_some() {
            return Err(format!("hole {key} is not supported yet"));
        }
    }
    for key in ["series", "native_options"] {
        if op.get(key).is_some_and(|v| {
            v.as_array().is_some_and(|a| !a.is_empty())
                || v.as_object().is_some_and(|a| !a.is_empty())
        }) {
            return Err(format!("hole {key} is not supported yet"));
        }
    }
    let shape = op.get("shape").ok_or("its hole shape is not resolved")?;
    if kind(shape) != Some("bore") {
        return Err("its hole shape is not supported yet".into());
    }
    for key in ["taper", "near_chamfer", "neck_chamfer", "far_chamfer"] {
        if shape.get(key).is_some() {
            return Err(format!("hole {key} is not supported yet"));
        }
    }
    let diameter = number(
        shape
            .get("diameter")
            .ok_or("its positive bore diameter is not given")?,
    )?;
    if op.get("extent").is_none() {
        return Err("its hole extent is not resolved".into());
    }
    if shape.get("head").is_none() {
        return Err("its hole entry form is not resolved".into());
    }
    if shape.get("bottom").is_none() && op.get("extent").and_then(kind) == Some("amount") {
        return Err("its hole bottom is not resolved".into());
    }
    let mut form = json!({"kind":"simple"});
    if let Some(head) = shape.get("head") {
        let name = kind(head).ok_or("its hole head is not resolved")?;
        if name != "plain" {
            if !matches!(name, "counterbore" | "countersink") {
                return Err("its hole head is not supported yet".into());
            }
            form = json!({"kind":name});
            for key in ["diameter", "depth", "angle"] {
                if let Some(value) = payload(head).get(key) {
                    form.as_object_mut()
                        .ok_or("its head is missing")?
                        .insert(key.into(), json!(number(value)?));
                }
            }
        }
    }
    if kind(&form) == Some("countersink") {
        let bore = diameter;
        let entry = form.get("diameter").and_then(Value::as_f64);
        let angle = form.get("angle").and_then(Value::as_f64);
        let depth = form.get("depth").and_then(Value::as_f64);
        match (entry, angle, depth) {
            (Some(entry), None, Some(depth)) if entry > bore && depth > 0.0 => {
                form.as_object_mut().ok_or("its head is missing")?.insert(
                    "angle".into(),
                    json!(2.0 * ((entry - bore) / (2.0 * depth)).atan()),
                );
            }
            (None, Some(angle), Some(depth))
                if angle > 0.0 && angle < std::f64::consts::PI && depth > 0.0 =>
            {
                let entry = bore + 2.0 * depth * (angle / 2.0).tan();
                if !entry.is_finite() {
                    return Err("its entry diameter is not resolved".into());
                }
                form.as_object_mut()
                    .ok_or("its head is missing")?
                    .insert("diameter".into(), json!(entry));
            }
            _ => (),
        }
        // The legacy form stores diameter and angle, not the derived recess depth.
        form.as_object_mut()
            .ok_or("its head is missing")?
            .remove("depth");
    }
    if kind(&form) == Some("counterbore") && form.get("depth").is_none() {
        return Err("its counterbore depth is not given".into());
    }
    if matches!(kind(&form), Some("counterbore" | "countersink")) && form.get("diameter").is_none()
    {
        return Err("its entry diameter must be greater than its bore diameter".into());
    }
    if kind(&form) == Some("countersink") && form.get("angle").is_none() {
        return Err("its countersink angle is not given".into());
    }
    let mut result = json!({"shape":{"construction":{"kind":"form","value":{"kind":form}}}});
    result
        .get_mut("shape")
        .and_then(Value::as_object_mut)
        .ok_or("its shape is missing")?
        .insert("diameter".into(), json!(diameter));
    let fields = result.as_object_mut().ok_or("its hole is missing")?;
    if let Some(start) = op.get("start") {
        let faces = face_ids(start)?;
        fields.insert("face".into(), json!({"kind":"faces","value":faces}));
    }
    if let Some(bottom) = shape.get("bottom") {
        let value = match kind(bottom) {
            Some("flat") => json!({"kind":"flat"}),
            Some("trimmed") if op.get("extent").and_then(kind) == Some("to_geometry") => {
                json!({"kind":"flat"})
            }
            Some("drill_point") => {
                json!({"kind":"angled","included_angle":number(payload(bottom).get("angle").ok_or("its drill point angle is missing")?)?,
                "depth_to_tip":match payload(bottom).get("depth_to").and_then(Value::as_str) { Some("tip") => true, Some("shoulder") => false, _ => return Err("its drill point depth reference is missing".into()) }})
            }
            _ => return Err("its hole bottom is not supported yet".into()),
        };
        fields.insert("bottom".into(), value);
    }
    if let Some(extent) = op.get("extent") {
        fields.insert(
            "extent".into(),
            match kind(extent) {
                Some("through_all") => json!({"kind":"through_all"}),
                Some("amount") => json!({"kind":"blind","length":number(payload(extent))?}),
                Some("to_geometry") => {
                    if ["offset", "extend", "far"]
                        .iter()
                        .any(|key| payload(extent).get(key).is_some())
                    {
                        return Err("modified hole face limits are not supported yet".into());
                    }
                    let faces = face_ids(
                        payload(extent)
                            .get("target")
                            .ok_or("its face is not resolved")?,
                    )?;
                    json!({"kind":"to_face","face":{"kind":"faces","value":faces}})
                }
                _ => return Err("its hole extent is not supported yet".into()),
            },
        );
    }
    let direction = op.get("direction").map(resolved).transpose()?;
    if let Some(direction) = &direction {
        fields.insert("direction".into(), direction.clone());
    }
    let positions = op
        .get("positions")
        .ok_or("its hole positions are missing")?;
    match kind(positions) {
        Some("placed") => {
            let direction = direction.ok_or("its hole direction is not resolved")?;
            let mut placements = Vec::new();
            for point in payload(positions)
                .as_array()
                .ok_or("its hole positions are missing")?
            {
                placements.push(
                    json!({"kind":"directed","position":resolved(point)?,"direction":direction}),
                );
            }
            if placements.is_empty() {
                return Err("its hole positions are missing".into());
            }
            fields.insert("placements".into(), json!(placements));
        }
        Some("points") => {
            let selection = payload(positions)
                .get("points")
                .ok_or("its sketch points are missing")?;
            let picks = selection_picks(selection)?;
            let mut sketch = None;
            let mut selected_entities = Vec::new();
            for pick in picks {
                let target = pick.get("target").ok_or("its hole target is missing")?;
                match kind(target) {
                    Some("sketch") if sketch.is_none() => sketch = Some(payload(target).clone()),
                    Some("sketch_entity") => {
                        selected_entities.push(payload(target).clone());
                    }
                    _ => return Err("its hole point target is not supported yet".into()),
                }
            }
            if !selected_entities.is_empty() {
                if sketch.is_some() {
                    return Err("mixed hole sketch and entity picks are not supported yet".into());
                }
                for id in &selected_entities {
                    let mut matches = entities.iter().filter(|e| e.get("id") == Some(id));
                    let entity = matches.next().ok_or("its hole sketch point is missing")?;
                    if matches.next().is_some() {
                        return Err("its hole sketch point is ambiguous".into());
                    }
                    let owner = entity
                        .get("sketch")
                        .ok_or("its hole point sketch is missing")?;
                    if sketch.as_ref().is_some_and(|s| s != owner) {
                        return Err(
                            "hole points from different sketches are not supported yet".into()
                        );
                    }
                    sketch = Some(owner.clone());
                }
            }
            let sketch = sketch.ok_or("its hole sketch is missing")?;
            if sketches
                .iter()
                .filter(|s| s.get("id") == Some(&sketch))
                .count()
                != 1
            {
                return Err("its hole sketch is missing or ambiguous".into());
            }
            fields.insert("profile".into(), if selected_entities.is_empty() {
                json!({"kind":"sketch","value":sketch})
            } else {
                json!({"kind":"sketch_entities","value":{"sketch":sketch,"entities":selected_entities}})
            });
            let filter = match payload(positions).get("centers").and_then(Value::as_array) {
                Some(centers) => {
                    let names = centers.iter().filter_map(Value::as_str).collect::<Vec<_>>();
                    if names.len() == 3 {
                        "all".to_owned()
                    } else {
                        names.join("_and_")
                    }
                }
                None if !selected_entities.is_empty() => "all".to_owned(),
                None => return Err("its hole center sources are missing".into()),
            };
            fields.insert("profile_filter".into(), json!(filter));
        }
        _ => return Err("its hole positions are not supported yet".into()),
    }
    if let Some(thread) = op.get("thread") {
        let mut spec = json!({"kind":"threaded","cosmetic":true});
        for key in ["standard", "modeled", "hand", "length"] {
            if thread.get(key).is_none() {
                return Err(format!("its hole thread {key} is not resolved"));
            }
        }
        if thread.get("minor_diameter").is_some() || thread.get("pitch_diameter").is_some() {
            return Err("hole minor or pitch diameter controls are not supported yet".into());
        }
        let target = spec.as_object_mut().ok_or("its thread is missing")?;
        if let Some(standard) = thread.get("standard") {
            if let Some(size) = standard.get("size") {
                target.insert(
                    "designation".into(),
                    super::json::literal(size)
                        .ok_or("its thread designation is bound to a parameter")?
                        .clone(),
                );
            }
            for key in ["standard", "class"] {
                if let Some(value) = standard.get(key) {
                    target.insert(key.into(), value.clone());
                }
            }
        }
        for key in ["pitch", "major_diameter"] {
            if let Some(value) = thread.get(key) {
                target.insert(key.into(), json!(number(value)?));
            }
        }
        if let Some(value) = thread.get("modeled") {
            target.insert(
                "modeled".into(),
                super::json::literal(value)
                    .ok_or("its modeled thread flag is unresolved")?
                    .clone(),
            );
        }
        if let Some(value) = thread.get("hand") {
            target.insert("hand".into(), value.clone());
        }
        if let Some(length) = thread.get("length") {
            target.insert(
                "depth".into(),
                match kind(length) {
                    Some("full") => json!({"kind":"hole_depth"}),
                    Some("standard") => json!({"kind":"tapped_standard"}),
                    Some("blind") => json!({"kind":"blind","depth":number(payload(length))?}),
                    _ => return Err("its thread depth is not supported yet".into()),
                },
            );
        }
        result
            .pointer_mut("/shape/construction/value")
            .and_then(Value::as_object_mut)
            .ok_or("its hole form is missing")?
            .insert("specification".into(), spec);
    }
    let row = json!({"kind":"hole","value":result});
    let _: cadmpeg_ir::features::FeatureOperation = serde_json::from_value(row.clone())
        .map_err(|error| format!("the hole operands are not completely readable: {error}"))?;
    Ok(row)
}

fn resolved(value: &Value) -> Result<Value, String> {
    if value
        .get("resolved_in")
        .and_then(Value::as_object)
        .is_some_and(|v| !v.is_empty())
    {
        return Err("hole configurations are not supported yet".into());
    }
    if value
        .get("inputs")
        .and_then(Value::as_array)
        .is_some_and(|v| !v.is_empty())
    {
        return Err("hole construction inputs are not supported yet".into());
    }
    value
        .get("resolved")
        .filter(|v| !v.is_null())
        .cloned()
        .ok_or_else(|| "its hole placement is not resolved".into())
}

fn selection_picks(selection: &Value) -> Result<&Vec<Value>, String> {
    if selection.get("native").is_some()
        || selection.pointer("/at/kind").and_then(Value::as_str) != Some("input")
    {
        return Err("its hole selection is not at the input state".into());
    }
    if selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named") {
        return Err("its hole selection is not resolved".into());
    }
    let picks = selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty())
        .ok_or("its hole picks are missing")?;
    if picks.iter().any(|pick| {
        pick.as_object().is_none_or(|fields| {
            fields
                .keys()
                .any(|key| key != "target" && key != "resolved")
                || (fields.contains_key("resolved")
                    && pick.get("target").and_then(kind) != Some("entity"))
        })
    }) {
        return Err("hole instance or trimmed picks are not supported yet".into());
    }
    Ok(picks)
}

/// A geometric pick names meaning; its cached resolution supplies record IDs.
/// The scope transaction separately checks those IDs in the input evaluation.
fn face_ids(selection: &Value) -> Result<Vec<Value>, String> {
    let mut faces = Vec::new();
    for pick in selection_picks(selection)? {
        if pick.get("target").and_then(kind) != Some("entity") {
            return Err("its hole face selection is not supported yet".into());
        }
        let resolved = pick
            .get("resolved")
            .and_then(Value::as_array)
            .filter(|values| !values.is_empty())
            .ok_or("its face is not resolved")?;
        for entity in resolved {
            if kind(entity) != Some("face") {
                return Err("its hole selection does not resolve to faces".into());
            }
            faces.push(payload(entity).clone());
        }
    }
    Ok(faces)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    #[test]
    fn whole_scope_fallback_preserves_rows() {
        let wire = json!({"design":{"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"h"}],"rollback":{"kind":"end"}}}],
            "features":[{"id":"h","definition":{"operation":{"kind":"unresolved"}}}]}});
        let baseline = vec![Hole {
            feature: json!({"name":"Legacy refusal"}),
            operation: Value::Null,
        }];
        let result = read(&ReadView::from_test_document(wire), "part", |_| {
            baseline.clone()
        });
        assert_eq!(result.source, Source::Legacy);
        assert_eq!(result.rows, baseline);
        assert!(result.fallback.is_some());
    }
    #[test]
    fn bounds_refuse_deep_constructions() {
        let mut value = Value::Null;
        for _ in 0..70 {
            value = json!([value]);
        }
        let mut budget = 1000;
        assert!(super::super::sketch_geometry::bounded(&value, 0, &mut budget).is_err());
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod operand_tests {
    use super::*;
    fn operation() -> Value {
        let point = json!({"x":1,"y":2,"z":0});
        let construction = |v| json!({"inputs":[],"after":[],"resolved_in":{},"resolved":v});
        json!({"positions":{"kind":"placed","value":[construction(point)]},
            "direction":construction(json!({"x":0,"y":0,"z":-1})),
            "shape":{"kind":"bore","diameter":{"kind":"literal","value":5},"head":{"kind":"plain"},"bottom":{"kind":"flat"}},
            "extent":{"kind":"amount","value":{"kind":"literal","value":6}},
            "series":[],"native_options":{},"source_settings":{}})
    }
    #[test]
    fn an_incomplete_suffix_discards_the_successful_prefix() {
        let feature =
            json!({"id":"first","definition":{"operation":{"kind":"hole","value":operation()}}});
        let wire = json!({"design":{"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","members":[
                {"kind":"feature","value":"first"},{"kind":"feature","value":"last"}],"rollback":{"kind":"end"}}}],
            "features":[feature,{"id":"last","definition":{"operation":{"kind":"unresolved"}}}]}});
        let baseline = vec![Hole {
            feature: json!({"name":"legacy prefix and refusal"}),
            operation: Value::Null,
        }];
        let result = read(&ReadView::from_test_document(wire), "part", |_| {
            baseline.clone()
        });
        assert_eq!(result.source, Source::Legacy);
        assert_eq!(result.rows, baseline);
        assert!(result.fallback.is_some());
    }
    #[test]
    fn blind_depth_and_tapped_controls_keep_their_values() {
        let mut op = operation();
        op["thread"] = json!({"standard":{"standard":"ISO","size":{"kind":"literal","value":"M6x1"},"class":"6H"},
            "pitch":{"kind":"literal","value":1},"hand":"left","modeled":{"kind":"literal","value":false},
            "length":{"kind":"blind","value":{"kind":"literal","value":4}}});
        let row = build(&op, &[], &[]).unwrap();
        assert_eq!(row["value"]["extent"], json!({"kind":"blind","length":6.0}));
        let spec = &row["value"]["shape"]["construction"]["value"]["specification"];
        assert_eq!(spec["designation"], "M6x1");
        assert_eq!(spec["hand"], "left");
        assert_eq!(spec["depth"], json!({"kind":"blind","depth":4.0}));
    }
    #[test]
    fn selected_sketch_points_and_face_limits_keep_source_ids() {
        let sketch = "synthetic:model:sketch#1";
        let entity = "synthetic:model:sketch-entity#1";
        let face = "synthetic:model:face#1";
        let selection = |kind, id| {
            let pick = if kind == "face" {
                json!({"target":{"kind":"entity","value":{"kind":"generated","value":{"kind":"face","feature":"synthetic:model:feature#0","index":0}}},
                    "resolved":[{"kind":"face","value":id}]})
            } else {
                json!({"target":{"kind":kind,"value":id}})
            };
            json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[pick]}})
        };
        let mut op = operation();
        op["positions"] =
            json!({"kind":"points","value":{"points":selection("sketch_entity", entity)}});
        op["extent"] = json!({"kind":"to_geometry","value":{"target":selection("face", face)}});
        let row = build(
            &op,
            &[json!({"id":sketch})],
            &[json!({"id":entity,"sketch":sketch})],
        )
        .unwrap();
        assert_eq!(
            row["value"]["profile"],
            json!({"kind":"sketch_entities","value":{"sketch":sketch,"entities":[entity]}})
        );
        assert_eq!(
            row["value"]["extent"],
            json!({"kind":"to_face","face":{"kind":"faces","value":[face]}})
        );
        op["positions"] = json!({"kind":"points","value":{"points":selection("sketch", sketch),"centers":["points"]}});
        op["start"] = selection("face", face);
        let row = build(&op, &[json!({"id":sketch})], &[]).unwrap();
        assert_eq!(
            row["value"]["profile"],
            json!({"kind":"sketch","value":sketch})
        );
        assert_eq!(row["value"]["profile_filter"], "points");
        assert_eq!(row["value"]["face"], json!({"kind":"faces","value":[face]}));
    }
    #[test]
    fn equivalent_countersink_controls_keep_the_same_form() {
        let mut op = operation();
        op["shape"]["head"] = json!({"kind":"countersink","value":{
            "diameter":{"kind":"literal","value":9},"depth":{"kind":"literal","value":2}}});
        let row = build(&op, &[], &[]).unwrap();
        let form = &row["value"]["shape"]["construction"]["value"]["kind"];
        assert_eq!(form["diameter"], 9.0);
        assert!((form["angle"].as_f64().unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    }
    #[test]
    fn incomplete_or_unsupported_operands_are_refused() {
        for key in ["positions", "shape", "direction"] {
            let mut op = operation();
            op.as_object_mut().unwrap().remove(key);
            assert!(build(&op, &[], &[]).is_err(), "{key}");
        }
        let mut op = operation();
        op["extent"] = json!({"kind":"amount","value":{"kind":"parameter","value":"synthetic:model:parameter#1"}});
        assert!(build(&op, &[], &[]).is_err());
        let mut op = operation();
        op["native_options"] = json!({"unread":true});
        assert!(build(&op, &[], &[]).is_err());
    }
}
