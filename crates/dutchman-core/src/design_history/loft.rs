//! Design operands projected for the existing history mapper.
use super::json::{at_input, kind, literal, payload, text};
use super::{parameters::Binder, sketch::Sketches, Plan};
use serde_json::{json, Value};
use std::collections::BTreeMap;
pub(super) fn project(
    operation: &Value,
    feature: &str,
    plan: &Plan,
    _sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Result<(Value, Vec<String>), String> {
    let _: cadmpeg_ir::design::ops::swept::Loft = serde_json::from_value(operation.clone())
        .map_err(|e| format!("the loft is not completely readable: {e}"))?;
    let sketches_rows: Vec<Value> = super::json::rows(plan.design, "sketches")
        .chain(super::json::rows(plan.design, "spatial_sketches"))
        .cloned()
        .collect();
    let entity_rows: Vec<Value> = super::json::rows(plan.design, "sketch_entities")
        .chain(super::json::rows(plan.design, "spatial_sketch_entities"))
        .cloned()
        .collect();
    let sketches = index(&sketches_rows)?;
    let entities = index(&entity_rows)?;
    let positions = plan
        .positions
        .iter()
        .map(|(k, v)| (k.as_str(), *v))
        .collect();
    let faces = |selection: &Value| super::body::historical(Some(selection), feature, plan);
    let profile = |selection: &Value| {
        let held = json!({"at": selection.get("at"), "picks": selection.get("picks")});
        let normalized = super::ops::native_sketch_profile(&held, feature, plan, _sketches)?;
        let selection = normalized.as_ref().unwrap_or(selection);
        let (sketch, _) = super::ops::profile(Some(selection), feature, plan, _sketches)?;
        let selection = _sketches.profile_selection(selection, sketch)?;
        Ok(_sketches.selected(&selection, sketch))
    };
    let selections = Selections {
        profile: &profile,
        faces: &faces,
        projected: _sketches,
        sketches: &sketches,
        entities: &entities,
        positions: &positions,
        consumer: *plan
            .positions
            .get(feature)
            .ok_or("a loft has no timeline position")?,
        input_after: plan.input_after(feature),
        own: plan.owned.get(feature).map_or(&[][..], Vec::as_slice),
    };
    let mut operation = operation.clone();
    if let Some(output) = operation.get("output") {
        let first = super::ops::first_body_output(output, feature, plan);
        if let Some(fields) = operation.as_object_mut() {
            fields.insert("output".into(), first);
        }
    }
    if feature.starts_with("onshape:") {
        drop_default_conditions(&mut operation);
    }
    let row = normalize(&operation, &selections, binder)?;
    let dependencies = super::sweep::dependencies(&row, feature, plan, _sketches)?;
    Ok((json!({"kind":"loft","value":row}), dependencies))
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

struct Selections<'a> {
    /// Reuses the extrude reader's sketch, boundary, and timeline proofs.
    profile: &'a dyn Fn(&Value) -> Result<Value, String>,
    /// Proves a face section's picks against the loft's input topology.
    faces: &'a dyn Fn(&Value) -> Result<Value, String>,
    projected: &'a Sketches<'a>,
    sketches: &'a BTreeMap<&'a str, &'a Value>,
    entities: &'a BTreeMap<&'a str, &'a Value>,
    positions: &'a BTreeMap<&'a str, usize>,
    consumer: usize,
    /// The feature the consumer's stored input state follows.
    input_after: Option<&'a str>,
    /// The sketches the consumer owns that no timeline feature carries. Each gets its own row,
    /// written just before the consumer.
    own: &'a [String],
}

impl Selections<'_> {
    fn sketch(&self, id: &str) -> Result<(), String> {
        let row = self
            .sketches
            .get(id)
            .ok_or("a loft section or path sketch is missing")?;
        let owner = text(row, "owner").ok_or("a loft sketch owner is missing")?;
        if self.own.iter().any(|own| own == id) {
            return Ok(());
        }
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
        if path
            && selection
                .get("native")
                .and_then(Value::as_array)
                .is_some_and(|names| {
                    names
                        .iter()
                        .any(|name| name.as_str() == Some("topological-edge rail"))
                })
        {
            return Err("a guide rail of topological edges is not mapped yet".into());
        }
        if !selection
            .get("at")
            .is_some_and(|at| at_input(at, self.input_after))
        {
            return Err("a loft section or path is not selected in its input state".into());
        }
        let picks = selection
            .get("picks")
            .ok_or("a loft selection has no picks")?;
        match kind(picks) {
            Some("named") => {}
            Some("unread") => {
                return Err(
                    "a loft section or path has unread picks; its profile identity is not stated"
                        .into(),
                )
            }
            Some("rule") => {
                return Err("loft section or path selection rules are not supported yet".into())
            }
            _ => return Err("a loft section or path has no stated pick kind".into()),
        }
        if selection.get("native").is_some() {
            return Err("a loft section or path has a native selection record whose profile meaning is not supported yet".into());
        }
        let picks = payload(picks)
            .as_array()
            .filter(|p| !p.is_empty())
            .ok_or("a loft selection is empty")?;
        // A sketch pick becomes a body face only when the source states that face.
        let stated = picks.iter().any(|pick| pick.get("resolved").is_some());
        if !path
            && !stated
            && picks.iter().any(|pick| {
                pick.pointer("/target/kind").and_then(Value::as_str) == Some("native")
                    && pick
                        .pointer("/target/value/within/kind")
                        .and_then(Value::as_str)
                        == Some("sketch")
            })
        {
            return (self.profile)(selection);
        }
        if !path && stated {
            // A face section keeps its input membership proof; the replay proves the face.
            let held = json!({"at": selection.get("at"), "picks": selection.get("picks")});
            let mut row = (self.faces)(&held)?;
            row.as_object_mut()
                .ok_or("a loft face section cannot be formed")?
                .insert("kind".into(), json!("historical_faces"));
            return Ok(row);
        }
        // A sketch plus named native regions is the same profile operand used by
        // extrude. Do not infer a sketch from a native name alone.
        if !path
            && picks.len() > 1
            && picks
                .iter()
                .any(|pick| pick.get("target").and_then(kind) == Some("native"))
        {
            return (self.profile)(selection);
        }
        let mut sketch = None;
        let mut curves = Vec::new();
        // A sole native section the source did not resolve may carry the source's own
        // name for it. It stays a native section, which the mapper refuses as one.
        if let [pick] = picks.as_slice() {
            if !path
                && pick.get("target").and_then(kind) == Some("native")
                && pick
                    .as_object()
                    .is_some_and(|p| p.keys().all(|k| k == "target" || k == "native"))
            {
                return Ok(json!({"kind":"native","value":"design native section"}));
            }
        }
        for pick in picks {
            if pick.as_object().is_none_or(|p| p.len() != 1) {
                return Err("loft selection contexts are not supported yet".into());
            }
            let target = pick.get("target").ok_or("a loft pick has no target")?;
            if !path && kind(target) == Some("sketch_loop_region") {
                return (self.profile)(selection);
            }
            if !path && kind(target) == Some("sketch_region") {
                let owner = text(payload(target), "sketch").ok_or("a loft region has no sketch")?;
                self.sketch(owner)?;
                if picks.iter().any(|p| {
                    p.pointer("/target/value/region/holes")
                        .and_then(Value::as_array)
                        .is_none()
                }) {
                    return Err("a loft region has no readable hole list".into());
                }
                if picks.iter().any(|p| {
                    p.pointer("/target/kind").and_then(Value::as_str) != Some("sketch_region")
                        || p.pointer("/target/value/sketch").and_then(Value::as_str) != Some(owner)
                }) {
                    return Err("a loft section crosses sketches or mixes selection kinds".into());
                }
                let selected = self.projected.selected(selection, owner);
                // One stated boundary can turn out to be an outline with holes in it.
                // Holes are kept only when the pick states them.
                let count =
                    |holes: Option<&Value>| holes.and_then(Value::as_array).map_or(0, Vec::len);
                let read: Vec<usize> = selected
                    .pointer("/value/regions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|r| count(r.get("holes").or_else(|| r.get("hole_boundaries"))))
                    .collect();
                let stated: Vec<usize> = picks
                    .iter()
                    .map(|p| count(p.pointer("/target/value/region/holes")))
                    .collect();
                if read.iter().any(|holes| *holes > 0) && read != stated {
                    return Err("loft regions with holes are not supported yet".into());
                }
                return Ok(super::sketch::whole_loops_as_profiles(selected));
            }
            if !matches!(kind(target), Some("sketch" | "sketch_entity")) {
                return Err(format!(
                    "a loft section or path pick of kind {} is not supported yet; it does not identify one sketch profile",
                    kind(target).unwrap_or("unstated")
                ));
            }
            let id = payload(target)
                .as_str()
                .ok_or("a loft target has no identity")?;
            if kind(target) == Some("sketch") {
                if picks.len() != 1 {
                    return Err("several loft sketch picks do not identify one profile".into());
                }
                self.sketch(id)?;
                return Ok(json!({"kind":"sketch","value":id}));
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
        if !path {
            let owner = sketch.ok_or("a loft section has no sketch")?;
            return Ok(
                json!({"kind":"sketch_entities","value":{"sketch":owner,"entities":curves}}),
            );
        }
        Ok(json!({"kind":"sketch_curves","value":{"sketch":sketch,"curves":curves}}))
    }
}

/// Onshape states its default end condition, which constrains nothing beyond the section.
fn drop_default_conditions(operation: &mut Value) {
    for section in operation
        .get_mut("sections")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if section.get("condition").and_then(kind) == Some("default") {
            if let Some(fields) = section.as_object_mut() {
                fields.remove("condition");
            }
        }
    }
}

/// `value` without the settings that state what the plain loft does.
fn without_plain(value: &Value, plain: impl Fn(&str, &Value) -> bool) -> Value {
    let mut value = value.clone();
    if let Some(fields) = value.as_object_mut() {
        fields.retain(|key, stated| !plain(key, stated));
    }
    value
}

/// Refuses the first of `keys` that `value` states, by its name.
fn absent(value: &Value, part: &str, keys: &[&str]) -> Result<(), String> {
    if let Some(key) = keys.iter().find(|k| value.get(k).is_some()) {
        let key = key.replace('_', " ");
        return Err(format!(
            "its loft {part} {key} control is not supported yet"
        ));
    }
    Ok(())
}

/// The wall of a thin loft: its thickness, the side of the sections it lies on, and the inside
/// radius of its corners, zero for sharp ones. A corner treatment the source leaves out stays
/// out, so the writer can refuse it where the sections have corners.
fn wall(body: &Value, binder: &Binder<'_>) -> Result<Value, String> {
    if body.get("start").is_some() || body.get("ends").is_some() {
        return Err(
            "a thin loft with a second wall or with treated wall ends is not supported yet".into(),
        );
    }
    let thickness = body
        .get("thickness")
        .ok_or("the thin loft's wall thickness is not stated")?;
    if kind(thickness) != Some("one_side") {
        return Err(
            "a thin loft with its wall on both sides of the sections is not supported yet".into(),
        );
    }
    let stated = payload(thickness);
    let value = stated
        .get("value")
        .ok_or("the thin loft's wall thickness is not stated")?;
    let side =
        match stated.get("side").and_then(kind) {
            Some(side @ ("left" | "right")) => side,
            Some(_) => return Err(
                "the thin loft's wall side is not the left or right of its open sections; this \
                 side is not supported yet"
                    .into(),
            ),
            None => return Err("the side of the thin loft's wall is not stated".into()),
        };
    let mut out = json!({"thickness": binder.number(value)?, "side": side});
    let radius = match body.get("corner_round") {
        None => return Ok(out),
        Some(corners) if kind(corners) == Some("sharp") => 0.0,
        Some(corners) if kind(corners) == Some("round") => binder.number(payload(corners))?,
        Some(_) => return Err("this corner form of a thin loft is not supported yet".into()),
    };
    out.as_object_mut()
        .ok_or("a thin loft row cannot be formed")?
        .insert("inside_radius".into(), json!(radius));
    Ok(out)
}

fn normalize(
    value: &Value,
    selections: &Selections<'_>,
    binder: &Binder<'_>,
) -> Result<Value, String> {
    for key in ["native_options", "source_settings"] {
        if value.get(key).and_then(Value::as_object).is_none() {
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
    let coupled = without_plain(value, |key, stated| {
        key == "correspondence"
            && stated.get("mode").is_none()
            && stated
                .get("connectors")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
    });
    absent(&coupled, "vertex", &["correspondence"])?;
    let mut sections = Vec::new();
    let point = |p: &Value| -> Result<Value, String> {
        let sharp = without_plain(p, |key, stated| {
            key == "condition" && kind(stated) == Some("sharp")
        });
        absent(&sharp, "point", &["condition"])?;
        let p = p.get("point").ok_or("a loft point is missing")?;
        if p.get("resolved_in")
            .and_then(Value::as_object)
            .is_none_or(|m| !m.is_empty())
        {
            return Err("loft point configurations are not supported yet".into());
        }
        // A point the source names without a position is refused by the writer by name.
        let Some(position) = p.get("resolved") else {
            return Ok(json!({"kind":"point","value":{"kind":"native_point",
                "value":"unresolved design point"}}));
        };
        let v =
            super::json::vector(position).ok_or("a loft point section has no resolved position")?;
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
        let plain = without_plain(section, |key, stated| match key {
            "flip" | "trim_support" => literal(stated).and_then(Value::as_bool) == Some(false),
            "condition" => kind(stated) == Some("free"),
            _ => false,
        });
        absent(
            &plain,
            "section",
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
    if let Some(options) = value
        .get("native_options")
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty())
    {
        let names = json!(options.keys().collect::<Vec<_>>());
        out.as_object_mut()
            .ok_or("a loft row cannot be formed")?
            .insert("native_option_names".into(), names);
    }
    if value
        .get("source_settings")
        .and_then(Value::as_object)
        .is_some_and(|m| m.keys().any(|key| !super::json::records_dependencies(key)))
    {
        return Err("loft native options are not supported yet".into());
    }
    let object = out.as_object_mut().ok_or("a loft row cannot be formed")?;
    let shape = value
        .get("shape")
        .ok_or("loft shape controls are missing")?;
    let smoothed = without_plain(shape, |key, stated| {
        key == "smoothing" && stated.as_object().is_some_and(|set| set.is_empty())
    });
    absent(
        &smoothed,
        "shape",
        &["style", "rebuild", "smoothing", "section_law"],
    )?;
    // Ending at the first and last section is what the writer's loft does.
    if let Some(relimit) = shape.get("relimit") {
        match literal(relimit).and_then(Value::as_bool) {
            Some(true) => {}
            Some(false) => {
                return Err("a loft extended past its end sections is not supported yet".into())
            }
            None => return Err("its loft relimit control is not resolved".into()),
        }
    }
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
            Some("solid" | "thin") => json!(true),
            Some("sheet") => json!(false),
            _ => return Err("the loft output form is unresolved".into()),
        },
    );
    if let Some(body) = output.get("body").filter(|b| kind(b) == Some("thin")) {
        object.insert("wall".into(), wall(body, binder)?);
    }
    let boolean = output.get("boolean");
    let op = match boolean.and_then(kind) {
        Some("new_body") => "new_body",
        Some("apply") => {
            let b = boolean.ok_or("loft combination is missing")?;
            if b.get("targets")
                .is_some_and(|targets| kind(targets) != Some("all"))
            {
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
        let plain = without_plain(guide, |key, stated| match key {
            "tangency" => matches!(kind(stated), Some("free" | "default")),
            "influence" => stated.as_str() == Some("global"),
            _ => false,
        });
        absent(&plain, "guide", &["tangency", "influence"])?;
        rails.push(selections.selection(guide.get("path").ok_or("a loft path is missing")?, true)?);
    }
    // A spine changes the surface between the sections.
    if value.get("spine").is_some() {
        return Err("its loft spine control is not supported yet".into());
    }
    if !rails.is_empty() {
        object.insert("guidance".into(), json!({"kind":"guides","value":rails}));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
