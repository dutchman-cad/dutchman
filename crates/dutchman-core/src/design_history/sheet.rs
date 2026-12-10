//! Internal, atomic sheet-metal operation reader. No converter calls this module.
use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::json::{kind, number, payload, text};
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};

#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    /// Complete authoring feature, including suppression and native provenance.
    pub feature: Value,
    /// Operation in the legacy mapper's vocabulary.
    pub operation: Value,
    /// Historical edge witnesses reconstructed only from the input evaluation.
    pub input_topologies: Vec<Value>,
}

#[allow(dead_code)]
pub fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<Sheet>,
) -> ScopeRead<Sheet, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let mut budget = 1_000_000;
        for arena in ["features", "scopes", "containers", "sheet_metal_rules", "sketches", "sketch_entities"] {
            let records = scope.design.rows(arena);
            if records.len() > 100_000 {
                return Err(format!("too many {arena} records to read sheet metal"));
            }
            for record in records {
                super::sketch_geometry::bounded(record, 0, &mut budget)?;
            }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != Source::Design {
            return Err(format!("sheet-metal timeline is incomplete: {:?}", timeline.fallback));
        }
        if timeline.rows.iter().flat_map(|r| &r.positions).any(|p| matches!(p.rollback, super::timeline::scoped::Rollback::Before { .. })) {
            return Err("sheet-metal rollback positions are not supported yet".into());
        }
        let mut features = BTreeMap::new();
        for feature in scope.design.rows("features") {
            let id = text(feature, "id").ok_or("a sheet-metal feature has no identity")?;
            if features.insert(id, feature).is_some() {
                return Err("sheet-metal feature identities are repeated".into());
            }
        }
        let mut rows = Vec::new();
        for id in timeline.rows.iter().flat_map(|r| &r.members) {
            let feature = features.get(id.as_str()).ok_or("a sheet-metal feature is missing")?;
            let operation = feature.pointer("/definition/operation").ok_or("a sheet-metal operation is missing")?;
            if matches!(kind(operation), Some("native" | "unresolved") | None) {
                return Err("a native or unresolved operation may hide sheet metal".into());
            }
            if kind(operation) != Some("sheet_metal") {
                if kind(operation) == Some("extrude") {
                    let data = payload(operation);
                    let native_cut = ["native_options", "source_settings"].iter().any(|arena| data.get(*arena).and_then(Value::as_object).is_some_and(|options| options.keys().any(|key| key.ends_with("cut_across_bends") || key.ends_with("cut_normal_to_flat"))));
                    if data.get("sheet_cut").is_some() || native_cut {
                        return Err("sheet cuts with native cut_across_bends or cut_normal_to_flat options are not supported yet".into());
                    }
                    if data.pointer("/output/boolean/op/kind").and_then(Value::as_str) == Some("cut") {
                        envelope(feature)?;
                        let projected = cut(data)?;
                        let sketch = projected.pointer("/value/profile/value/value").and_then(Value::as_str).ok_or("its cut profile sketch is missing")?;
                        profile_available(scope, id, sketch, &timeline.rows.iter().flat_map(|r| &r.members).collect::<Vec<_>>(), &mut budget)?;
                        rows.push(Sheet { feature: (*feature).clone(), operation: projected, input_topologies: Vec::new() });
                    }
                }
                continue;
            }
            envelope(feature)?;
            let sheet = payload(operation);
            let _: cadmpeg_ir::design::ops::sheet_metal::SheetMetal = serde_json::from_value(sheet.clone())
                .map_err(|e| format!("sheet-metal operands are not completely readable: {e}"))?;
            let (projected, input_topologies) = if sheet.pointer("/kind/kind").and_then(Value::as_str) == Some("flange") {
                budget = budget.checked_sub(scope.design.rows("evaluations").len()).ok_or("sheet-metal state lookup exceeds the work cap")?;
                flange(view, definition, id, sheet, &mut budget)?
            } else {
                (project(sheet, scope, &mut budget)?, Vec::new())
            };
            if let Some(sketch) = projected.pointer("/value/profile/value").and_then(Value::as_str).or_else(|| projected.pointer("/value/construction/profile/value/sketch").and_then(Value::as_str)) {
                profile_available(scope, id, sketch, &timeline.rows.iter().flat_map(|r| &r.members).collect::<Vec<_>>(), &mut budget)?;
            }
            rows.push(Sheet { feature: (*feature).clone(), operation: projected, input_topologies });
        }
        Ok(rows)
    })
}

fn project(sheet: &Value, scope: Scope<'_>, budget: &mut usize) -> Result<Value, String> {
    super::ops::refuse_stated(sheet, &["kind", "native_options", "source_settings"], &[])?;
    for key in ["native_options", "source_settings"] {
        if sheet
            .get(key)
            .and_then(Value::as_object)
            .is_none_or(|v| !v.is_empty())
        {
            return Err(format!("sheet-metal {key} are not supported yet"));
        }
    }
    let operation = sheet.get("kind").ok_or("a sheet-metal kind is missing")?;
    let data = payload(operation);
    match kind(operation) {
        Some("wall") => {
            super::ops::refuse_stated(data, &["profile", "thickness", "side"], &[])?;
            let profile = profile(data.get("profile").ok_or("its profile is missing")?)?;
            let mut row = json!({"profile":profile});
            if let Some(v) = data.get("thickness") { if let Some(fields) = row.as_object_mut() { fields.insert("thickness".into(), json!(number(v)?)); } }
            if let Some(v) = data.get("side") {
                let side = match v.as_str() {
                    Some("along") => "forward", Some("against") => "reverse",
                    _ => return Err("its sheet thickness side is not supported yet".into()),
                };
                if let Some(fields) = row.as_object_mut() { fields.insert("side".into(), json!(side)); }
            }
            Ok(json!({"kind":"sheet_metal_base_flange", "value":row}))
        }
        Some("contour_flange") => {
            super::ops::refuse_stated(data, &["profile", "extent", "thickness", "bend"], &[])?;
            let thickness = data.get("thickness").ok_or("its contour thickness is missing")?;
            if kind(thickness) != Some("one_side") {
                return Err("its contour thickness is not on one side".into());
            }
            let thickness = payload(thickness);
            let side = match thickness.get("side").and_then(kind) {
                Some("left") => "left", Some("right") => "right",
                _ => return Err("its contour thickness side is not supported yet".into()),
            };
            let bend = data.get("bend").ok_or("its contour bend is missing")?;
            super::ops::refuse_stated(bend, &["radius", "radius_side"], &[])?;
            if text(bend, "radius_side") != Some("inside") {
                return Err("its contour inside radius is not stated".into());
            }
            let (extent, reversed) = super::extent::extrude(data.get("extent").ok_or("its contour extent is missing")?, &super::parameters::Binder::literal_only())?;
            if reversed { return Err("a reversed contour extent is not supported yet".into()); }
            let selection = data.get("profile").ok_or("its contour profile is missing")?;
            if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input") || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named") || selection.get("native").is_some() {
                return Err("its contour profile has no complete input selection".into());
            }
            let picks = selection.pointer("/picks/value").and_then(Value::as_array).filter(|v| !v.is_empty() && v.len() <= 10_000).ok_or("its contour profile picks are missing or too numerous")?;
            let mut sketch = None;
            let mut entities = Vec::new();
            for pick in picks {
                let target = pick.get("target").ok_or("its contour target is missing")?;
                if kind(target) != Some("sketch_entity") || pick.as_object().is_none_or(|v| v.len() != 1) {
                    return Err("its contour profile is not an ordered sketch-entity chain".into());
                }
                let id = payload(target).as_str().ok_or("its contour entity identity is missing")?;
                *budget = budget.checked_sub(scope.design.rows("sketch_entities").len()).ok_or("contour entity lookup exceeds the work cap")?;
                let mut matches = scope.design.rows("sketch_entities").iter().filter(|e| text(e, "id") == Some(id));
                let entity = matches.next().ok_or("its contour entity is missing")?;
                if matches.next().is_some() { return Err("its contour entity is ambiguous".into()); }
                let owner = text(entity, "sketch").ok_or("its contour entity has no sketch")?;
                if sketch.is_some_and(|s| s != owner) { return Err("its contour entities belong to different sketches".into()); }
                sketch = Some(owner);
                entities.push(id);
            }
            let sketch = sketch.ok_or("its contour sketch is missing")?;
            let record = scope.design.find("sketches", sketch).ok_or("its contour sketch is missing")?;
            let direction = record.pointer("/plane/resolved/z_axis").and_then(super::json::vector).ok_or("its contour travel frame is not resolved")?;
            let thickness = number(thickness.get("value").ok_or("its contour thickness is missing")?)?;
            let radius = number(bend.get("radius").ok_or("its contour radius is missing")?)?;
            Ok(json!({"kind":"sheet_metal_contour_flange","value":{"construction":{
                "profile":{"kind":"sketch_entities","value":{"sketch":sketch,"entities":entities}},
                "direction":super::json::xyz(direction),"extent":extent,"thickness":thickness,"inside_radius":radius,"side":side
            }}}))
        }
        Some("flange") => Err("its edge flange needs complete historical input edge geometry".into()),
        // The old attached-plate bend is not the neutral line-bend operation.
        // Keep the complete legacy scope until their operand correspondence exists.
        Some("bend") => Err("its legacy attached plate, attachment, relief, and transition correspondence is not supported yet".into()),
        Some("flat_pattern") => {
            super::ops::refuse_stated(data, &[], &[])?;
            Ok(json!({"kind":"native", "value":{"kind":"FlatPattern","parameters":{}}}))
        }
        Some(other) => Err(format!("sheet-metal {other} operands are not supported yet")),
        None => Err("a sheet-metal kind is missing".into()),
    }
}

fn profile(value: &Value) -> Result<Value, String> {
    let selection = value;
    if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input")
        || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
        || selection.get("native").is_some()
    {
        return Err("its sheet profile has no complete input selection".into());
    }
    let picks = selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .ok_or("its sheet profile picks are missing")?;
    let [pick] = picks.as_slice() else {
        return Err("its sheet profile is not one whole sketch".into());
    };
    let target = pick
        .get("target")
        .ok_or("its sheet profile target is missing")?;
    if kind(target) != Some("sketch") || pick.as_object().is_none_or(|p| p.len() != 1) {
        return Err("its sheet profile is not one whole sketch".into());
    }
    Ok(json!({"kind":"sketch", "value":payload(target)}))
}

#[cfg(test)]
mod tests;

fn flange(
    view: &ReadView,
    definition: &str,
    feature: &str,
    sheet: &Value,
    budget: &mut usize,
) -> Result<(Value, Vec<Value>), String> {
    use crate::input_edges::stored_state::{self, Request};
    for key in ["native_options", "source_settings"] {
        if sheet
            .get(key)
            .and_then(Value::as_object)
            .is_none_or(|v| !v.is_empty())
        {
            return Err(format!("sheet-metal {key} are not supported yet"));
        }
    }
    let data = sheet
        .pointer("/kind/value")
        .ok_or("its flange operands are missing")?;
    super::ops::refuse_stated(
        data,
        &[
            "edges",
            "height",
            "angle",
            "width",
            "bend",
            "height_datum",
            "position",
        ],
        &[],
    )?;
    let selection = data.get("edges").ok_or("its flange edges are missing")?;
    if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input")
        || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
        || selection.get("native").is_some()
    {
        return Err("its flange edges need a complete named input selection".into());
    }
    let picks = selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty() && v.len() <= 4)
        .ok_or("a flange needs one to four resolved input edges")?;
    let mut names = Vec::new();
    for pick in picks {
        let target = pick
            .get("target")
            .ok_or("its flange edge target is missing")?;
        if kind(target) != Some("entity") || pick.as_object().is_none_or(|v| v.len() != 1) {
            return Err("its flange does not select whole named input edges".into());
        }
        let name = payload(target);
        if names.contains(&name) {
            return Err("its flange edge is repeated".into());
        }
        names.push(name);
    }
    let position = |side| json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":feature}}});
    let requests = [Request {
        feature: feature.into(),
        input: position("before"),
        result: position("after"),
    }];
    let states = stored_state::read(view, definition, None, &requests, Vec::new);
    if states.source != Source::Design {
        return Err(format!(
            "its flange input state is incomplete: {:?}",
            states.fallback
        ));
    }
    let state = states
        .rows
        .first()
        .ok_or("its flange input state is missing")?;
    if state
        .input
        .maps
        .iter()
        .chain(state.result.maps.iter())
        .any(|(arena, entries)| arena != "names" && !entries.is_empty())
    {
        return Err("flange input state maps are not supported yet".into());
    }
    let entries = state
        .input
        .maps
        .get("names")
        .ok_or("its flange input names are missing")?;
    let mut edges = Vec::new();
    for name in names {
        *budget = budget
            .checked_sub(entries.len())
            .ok_or("flange name resolution exceeds the work cap")?;
        let mut matches = entries
            .iter()
            .filter(|(_, entry)| entry.get("name") == Some(name));
        let (key, _) = matches
            .next()
            .ok_or("its flange edge name is absent from the input state")?;
        if matches.next().is_some() {
            return Err("its flange edge name is ambiguous in the input state".into());
        }
        let reference: Value = serde_json::from_str(key)
            .map_err(|e| format!("its flange edge reference is not supported yet: {e}"))?;
        if kind(&reference) != Some("edge") {
            return Err("its flange name does not resolve to an input edge".into());
        }
        let id = payload(&reference)
            .as_str()
            .ok_or("its flange input edge identity is missing")?
            .to_owned();
        if edges.contains(&id) {
            return Err("its flange edge is repeated".into());
        }
        edges.push(id);
    }
    let mut topology = serde_json::Map::new();
    for (arena, records) in &state.input.records {
        *budget = budget
            .checked_sub(records.len())
            .ok_or("flange topology exceeds the work cap")?;
        topology.insert(arena.clone(), json!(records.values().collect::<Vec<_>>()));
    }
    let bodies = state
        .input
        .records
        .get("bodies")
        .ok_or("its flange input body is missing")?;
    if bodies.len() != 1 {
        return Err("its flange input needs one proven sheet body".into());
    }
    let (body_id, body) = bodies
        .first_key_value()
        .ok_or("its flange input body is missing")?;
    let mut children: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    let mut records = BTreeMap::new();
    for (arena, values) in &state.input.records {
        for (id, row) in values {
            records.insert(id.as_str(), row);
            let parent = match arena.as_str() {
                "regions" => "body",
                "faces" => "shell",
                _ => continue,
            };
            if let Some(parent) = text(row, parent) {
                children.entry(parent).or_default().push(row);
            }
        }
    }
    let reachable = crate::input_edges::reachable(body, &records, &children, budget)
        .ok_or("its flange input body topology is incomplete")?;
    if !edges.iter().all(|edge| reachable.contains(edge.as_str())) {
        return Err("its flange edges do not belong to its input body".into());
    }
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry = serde_json::from_value(Value::Object(topology))
        .map_err(|e| format!("its flange input topology is not supported yet: {e}"))?;
    let mut geometry = Vec::new();
    for edge in &edges {
        *budget = budget
            .checked_sub(records.len())
            .ok_or("flange edge sampling exceeds the work cap")?;
        geometry.push(
            crate::input_edges::sample(&ir, edge, body_id)
                .ok_or("its flange input edge geometry is not completely readable")?,
        );
    }
    let state_id = format!("{feature}:stored-input-edges");
    let input = json!({"id":state_id,"input_of":feature,"edges":edges,"edge_geometry":geometry,"bodies":[],"faces":[],"face_owners":[],"face_geometry":[],"body_writers":[],"vertices":[]});
    let mut row = serde_json::Map::new();
    row.insert("edges".into(), json!({"kind":"historical","value":{"state":state_id,"edges":edges,"native":"design input edges"}}));
    if let Some(height) = data.get("height") {
        if kind(height) != Some("distance") {
            return Err("its flange height reference is not supported yet".into());
        }
        row.insert(
            "height".into(),
            json!({"kind":"distance","value":number(payload(height))?}),
        );
    }
    if let Some(angle) = data.get("angle") {
        row.insert("angle".into(), json!(number(angle)?));
    }
    if let Some(width) = data.get("width") {
        if kind(width) != Some("full") {
            return Err("its partial flange width is not supported yet".into());
        }
        row.insert("width".into(), json!({"kind":"full_edge"}));
    }
    if let Some(datum) = text(data, "height_datum") {
        row.insert(
            "height_datum".into(),
            json!(match datum {
                "outer_sharp" => "outer_faces",
                "inner_sharp" => "inner_faces",
                _ => return Err("its flange height datum is not supported yet".into()),
            }),
        );
    }
    if let Some(position) = text(data, "position") {
        row.insert(
            "bend_position".into(),
            json!(match position {
                "material_inside" => "inside",
                "material_outside" => "outside",
                _ => return Err("its flange bend position is not supported yet".into()),
            }),
        );
    }
    let bend = data.get("bend").ok_or("its flange bend is missing")?;
    super::ops::refuse_stated(bend, &["radius", "radius_side"], &[])?;
    if let Some(radius) = bend.get("radius") {
        if text(bend, "radius_side") != Some("inside") {
            return Err("its flange inside radius is not stated".into());
        }
        row.insert("bend_radius".into(), json!(number(radius)?));
    }
    Ok((
        json!({"kind":"sheet_metal_edge_flange","value":row}),
        vec![input],
    ))
}

fn cut(data: &Value) -> Result<Value, String> {
    super::ops::refuse_stated(
        data,
        &[
            "profile",
            "direction",
            "origin",
            "span",
            "output",
            "native_options",
            "source_settings",
        ],
        &[],
    )?;
    for key in ["native_options", "source_settings"] {
        if data
            .get(key)
            .and_then(Value::as_object)
            .is_some_and(|v| !v.is_empty())
        {
            return Err(format!("sheet cut {key} are not supported yet"));
        }
    }
    let output = data.get("output").ok_or("its cut output is missing")?;
    super::ops::refuse_stated(output, &["boolean", "body"], &[])?;
    if output.pointer("/boolean/kind").and_then(Value::as_str) != Some("apply")
        || output.pointer("/boolean/targets").is_some()
    {
        return Err("its sheet cut names target bodies, which are not supported yet".into());
    }
    let profile = profile(data.get("profile").ok_or("its cut profile is missing")?)?;
    let direction = data
        .get("direction")
        .ok_or("its cut direction is missing")?;
    if kind(direction) != Some("profile_normal") {
        return Err("its cut direction is not the profile normal".into());
    }
    let mut reversed = match direction.get("reversed") {
        None => false,
        Some(value) => super::json::literal(value)
            .and_then(Value::as_bool)
            .ok_or("its cut direction is parameter-bound")?,
    };
    let start = match data.get("origin") {
        Some(value) if kind(value) == Some("profile_plane") => json!({"kind":"profile_plane"}),
        Some(value) if kind(value) == Some("offset") => {
            json!({"kind":"offset_profile_plane","offset":number(payload(value))?})
        }
        _ => return Err("its cut origin is not completely readable".into()),
    };
    let (extent, against) = super::extent::extrude(
        data.get("span").ok_or("its cut span is missing")?,
        &super::parameters::Binder::literal_only(),
    )?;
    reversed ^= against;
    let mut row = json!({"profile":{"kind":"planar","value":profile},"direction":{"kind":if reversed {"reversed_profile_normal"} else {"profile_normal"}},"start":start,"extent":extent,"op":"cut"});
    if let Some(body) = output.get("body") {
        let solid = match kind(body) {
            Some("solid") => true,
            Some("sheet") => false,
            _ => return Err("its sheet cut body form is not supported yet".into()),
        };
        if let Some(fields) = row.as_object_mut() {
            fields.insert("solid".into(), json!(solid));
        }
    }
    Ok(json!({"kind":"extrude","value":row}))
}

fn envelope(feature: &Value) -> Result<(), String> {
    if feature.get("unstated").is_some()
        || feature.get("placement").is_some()
        || feature.get("driven_by").is_some()
        || feature.get("component").is_some()
        || feature.pointer("/definition/assembly").is_some()
    {
        return Err("sheet-metal overrides or unstated operands are not supported yet".into());
    }
    Ok(())
}

fn profile_available(
    scope: Scope<'_>,
    feature: &str,
    sketch: &str,
    ordered: &[&String],
    budget: &mut usize,
) -> Result<(), String> {
    *budget = budget
        .checked_sub(scope.design.rows("sketches").len())
        .ok_or("sheet-metal lookup exceeds the work cap")?;
    let mut matches = scope
        .design
        .rows("sketches")
        .iter()
        .filter(|s| text(s, "id") == Some(sketch));
    let selected = matches
        .next()
        .ok_or("its sheet profile sketch is missing")?;
    if matches.next().is_some() {
        return Err("its sheet profile sketch is ambiguous".into());
    }
    let owner = text(selected, "owner").ok_or("its sheet profile sketch has no owner")?;
    *budget = budget
        .checked_sub(ordered.len())
        .ok_or("sheet-metal timeline lookup exceeds the work cap")?;
    let producer = ordered
        .iter()
        .position(|f| f.as_str() == owner)
        .ok_or("its sheet profile belongs to another scope")?;
    let consumer = ordered
        .iter()
        .position(|f| f.as_str() == feature)
        .ok_or("its sheet feature has no timeline position")?;
    if producer >= consumer {
        return Err("its sheet profile is not available at input".into());
    }
    Ok(())
}
