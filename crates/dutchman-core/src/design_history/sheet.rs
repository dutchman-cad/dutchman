//! Sheet-metal operands carried over from the design-first sheet reader.
use serde_json::{json, Value};

use super::json::{kind, payload, text};
use super::parameters::Binder;
use super::pick::{states_only, NAME_AND_WITNESS};
use super::sketch::Sketches;
use super::Plan;

pub(super) fn project(
    sheet: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Result<(Value, Vec<String>), String> {
    let inherited = governing_sheet(sheet, feature, plan, binder)?;
    let sheet = &inherited;
    let source_settings = unread_source_settings(sheet, plan);
    if source_settings > 0 && !checked_construction(sheet) {
        return Err("sheet-metal source_settings are not supported yet; their construction has no established SolidCraft equivalent".into());
    }
    let mut row = if sheet.pointer("/kind/kind").and_then(Value::as_str) == Some("flange") {
        flange(sheet, feature, plan, binder)?
    } else if is_fold(sheet) {
        fold(sheet, feature, plan, sketches, binder)?
    } else {
        operation(sheet, feature, sketches, binder, plan)?
    };
    if let (Some(shape), Some(fields)) = (
        unread_bend_relief(sheet, feature, plan),
        row.get_mut("value").and_then(Value::as_object_mut),
    ) {
        fields.insert("unread_bend_relief".into(), json!(shape));
    }
    // `fold` refuses every option it doesn't read.
    if (unread_options(sheet, plan) && !is_fold(sheet)) || source_settings > 0 {
        if let Some(fields) = row.get_mut("value").and_then(Value::as_object_mut) {
            fields.insert("unread_sheet_options".into(), json!(true));
            if source_settings > 0 {
                fields.insert(
                    "unread_source_settings_count".into(),
                    json!(source_settings),
                );
            }
        }
    }
    let mut dependencies = Vec::new();
    if let Some(sketch) = row
        .pointer("/value/profile/value")
        .and_then(Value::as_str)
        .or_else(|| {
            row.pointer("/value/profile/value/sketch")
                .and_then(Value::as_str)
        })
        .or_else(|| {
            row.pointer("/value/construction/profile/value/sketch")
                .and_then(Value::as_str)
        })
        .or_else(|| row.pointer("/value/line/sketch").and_then(Value::as_str))
    {
        dependencies.push(super::ops::carrier(sketch, feature, plan, sketches)?.to_owned());
    }
    Ok((row, dependencies))
}

// These codec options duplicate typed operands. Compare the complete representation,
// including selection order, provenance and witnesses; resolving to the same geometry
// is not evidence that a different recipe means the same thing.
pub(super) fn checked_attachment_options(sheet: &Value) -> Result<Value, String> {
    let mut checked = sheet.clone();
    let operation = sheet.pointer("/kind/kind").and_then(Value::as_str);
    if !matches!(operation, Some("attached_plate" | "attached_bend")) {
        return Ok(checked);
    }
    let Some(options) = sheet.get("native_options").and_then(Value::as_object) else {
        return Ok(checked);
    };
    for (name, option) in options {
        let expected = match name.as_str() {
            "inventor:attachment_edges" => sheet
                .pointer("/kind/value/attachment")
                .filter(|v| !v.is_null())
                .map(|v| json!({"kind":"ordered_selection","value":v})),
            "inventor:attachment" if operation == Some("attached_bend") => sheet
                .pointer("/kind/value/attachment/native")
                .and_then(Value::as_array)
                .filter(|v| v.len() == 1)
                .and_then(|v| v.first())
                .and_then(Value::as_str)
                .map(|v| json!({"kind":"text","value":{"kind":"literal","value":v}})),
            "inventor:paired_plate" if operation == Some("attached_bend") => sheet
                .pointer("/kind/value/plate")
                .and_then(Value::as_str)
                .map(|v| json!({"kind":"text","value":{"kind":"literal","value":v}})),
            _ if operation == Some("attached_bend") => {
                let path = match name.as_str() {
                    "inventor:minimum_remnant" => "/kind/value/relief/minimum_remnant",
                    "inventor:relief_depth" => "/kind/value/relief/depth",
                    "inventor:relief_width" => "/kind/value/relief/width",
                    "inventor:seam_gap" => "/kind/value/relief/seam_gap",
                    "inventor:transition_radius" => "/kind/value/transition_radius",
                    _ => "",
                };
                if path.is_empty() {
                    None
                } else {
                    sheet
                        .pointer(path)
                        .filter(|v| !v.is_null())
                        .map(|v| json!({"kind":"length","value":v}))
                }
            }
            _ => None,
        };
        let expected = expected.ok_or_else(|| format!(
            "sheet-metal native option {name} is not supported yet; it has no matching typed operand"
        ))?;
        if *option != expected {
            return Err(format!(
                "sheet-metal native option {name} is not supported yet; it differs from its typed operand"
            ));
        }
    }
    if let Some(options) = checked
        .get_mut("native_options")
        .and_then(Value::as_object_mut)
    {
        options.clear();
    }
    Ok(checked)
}

// A rule applies only within its own ordered scope. Multiple preceding applications
// cannot be assigned to a body without an explicit rule reference.
fn governing_sheet(
    sheet: &Value,
    feature: &str,
    plan: &Plan,
    binder: &Binder<'_>,
) -> Result<Value, String> {
    let mut sheet = sheet.clone();
    let is_flange = sheet.pointer("/kind/kind").and_then(Value::as_str) == Some("flange");
    if !matches!(
        sheet.pointer("/kind/kind").and_then(Value::as_str),
        Some("wall" | "flange" | "bend" | "attached_bend")
    ) || sheet
        .pointer("/kind/value/rule")
        .is_some_and(|v| !v.is_null())
    {
        return Ok(sheet);
    }
    let scope = plan
        .order
        .scopes
        .iter()
        .find(|scope| scope.members.iter().any(|id| id == feature));
    let mut candidates = Vec::new();
    if let Some(scope) = scope {
        for id in scope.members.iter().take_while(|id| id.as_str() != feature) {
            let Some(record) = plan.features.get(id) else {
                continue;
            };
            if super::suppressed(record)? == Some(true) {
                continue;
            }
            let Some(operation) = record.pointer("/definition/operation") else {
                continue;
            };
            if kind(operation) == Some("sheet_metal")
                && payload(operation)
                    .pointer("/kind/kind")
                    .and_then(Value::as_str)
                    == Some("apply_rule")
            {
                candidates.push(payload(operation));
            }
        }
    }
    if candidates.len() > 1 {
        return Err(
            "its governing sheet-metal rule is ambiguous; state one rule for this body".into(),
        );
    }
    if let Some(candidate) = candidates.first() {
        let operands = applied_rule(candidate, feature, plan, binder)?;
        if let Some(data) = sheet
            .pointer_mut("/kind/value")
            .and_then(Value::as_object_mut)
        {
            if is_flange {
                data.entry("bend")
                    .or_insert_with(|| json!({"radius_side":"inside"}));
            }
            data.insert(
                "rule".into(),
                json!({
                    "thickness": {"kind":"literal","value":operands.get("thickness")},
                    "bend_radius": {"kind":"literal","value":operands.get("bend_radius")},
                    "k_factor": {"kind":"literal","value":operands.get("neutral_factor")}
                }),
            );
            if matches!(data.get("inside_radius"), None | Some(Value::Null))
                && data.contains_key("plate")
            {
                data.insert(
                    "inside_radius".into(),
                    json!({"kind":"literal","value":operands.get("bend_radius")}),
                );
            }
        }
    }
    Ok(sheet)
}

fn applied_rule(
    sheet: &Value,
    feature: &str,
    plan: &Plan,
    binder: &Binder<'_>,
) -> Result<Value, String> {
    let data = sheet
        .pointer("/kind/value")
        .ok_or("its sheet-metal rule operands are missing")?;
    super::ops::refuse_stated(
        data,
        &["rule"],
        &[("bodies", "sheet-metal rule body selection")],
    )?;
    if data.get("rule").is_none_or(Value::is_null) {
        return Err("its sheet-metal rule is missing".into());
    }
    let mut operands = json!({});
    rule(data, feature, &mut operands, plan, binder)?;
    for name in ["thickness", "bend_radius", "neutral_factor"] {
        if operands.get(name).is_none() {
            return Err(format!("its sheet-metal rule {name} is missing"));
        }
    }
    Ok(operands)
}

// Only constructions whose rebuilt geometry can be checked may defer option maps.
fn checked_construction(sheet: &Value) -> bool {
    matches!(
        sheet.pointer("/kind/kind").and_then(Value::as_str),
        Some("wall" | "contour_flange" | "flange")
    )
}

fn unread_options(sheet: &Value, plan: &Plan) -> bool {
    let nonempty = |value: &Value| {
        value
            .get("native_options")
            .and_then(Value::as_object)
            .is_some_and(|fields| !fields.is_empty())
    };
    nonempty(sheet)
        || sheet.pointer("/kind/value/rule").is_some_and(|rule| {
            nonempty(rule)
                || rule.as_str().is_some_and(|id| {
                    super::json::rows(plan.design, "sheet_metal_rules")
                        .any(|rule| text(rule, "id") == Some(id) && nonempty(rule))
                })
        })
}

// An Onshape rule names only the shape of its bend relief, its size being a ratio the
// design layer doesn't carry. No bend of a base sheet or of a full-edge flange is cut by it,
// and rebuilt geometry is checked, so the shape is reported rather than stopping the sheet.
fn unread_bend_relief(sheet: &Value, feature: &str, plan: &Plan) -> Option<String> {
    if !feature.starts_with("onshape:") {
        return None;
    }
    let rule = sheet.pointer("/kind/value/rule")?.as_str()?;
    let relief = super::json::rows(&plan.design, "sheet_metal_rules")
        .find(|row| text(row, "id") == Some(rule))?
        .pointer("/bend/relief")?;
    let shape = relief.get("shape")?;
    kind(shape).or_else(|| shape.as_str()).map(str::to_owned)
}

// NativeOption states value types, not codec-key semantics. Typed shape operands
// still pass through their own checks before any opaque settings can be deferred.
fn unread_source_settings(sheet: &Value, plan: &Plan) -> usize {
    let count = |value: &Value| {
        value
            .get("source_settings")
            .and_then(Value::as_object)
            .map_or(0, |fields| fields.len())
    };
    let rule_count = sheet.pointer("/kind/value/rule").map_or(0, |rule| {
        if let Some(id) = rule.as_str() {
            super::json::rows(plan.design, "sheet_metal_rules")
                .find(|rule| text(rule, "id") == Some(id))
                .map_or(0, count)
        } else {
            count(rule)
        }
    });
    count(sheet).saturating_add(rule_count)
}

// Rules are operands, not opaque native settings. Keep unknown settings visible.
fn rule(
    data: &Value,
    feature: &str,
    row: &mut Value,
    plan: &Plan,
    binder: &Binder<'_>,
) -> Result<(), String> {
    let Some(rule) = data.get("rule").filter(|v| !v.is_null()) else {
        return Ok(());
    };
    let resolved;
    let rule = if rule.is_object() {
        rule
    } else {
        let id = rule
            .as_str()
            .ok_or("its sheet-metal rule is not resolved yet")?;
        let rules = plan
            .design
            .get("sheet_metal_rules")
            .and_then(Value::as_array)
            .filter(|rows| rows.len() <= 100_000)
            .ok_or("its sheet-metal rule is not resolved yet")?;
        let mut matches = rules.iter().filter(|rule| text(rule, "id") == Some(id));
        let rule = matches
            .next()
            .ok_or("its sheet-metal rule is not resolved yet")?;
        if matches.next().is_some() {
            return Err("its sheet-metal rule identity is ambiguous".into());
        }
        super::ops::refuse_stated(
            rule,
            &[
                "id",
                "scope",
                "name",
                "thickness",
                "bend",
                "allowance",
                "native_ref",
                "native_options",
                "source_settings",
            ],
            &[],
        )?;
        let bend = rule
            .get("bend")
            .ok_or("its sheet-metal rule bend is missing")?;
        let known: &[&str] = if feature.starts_with("onshape:") {
            &["radius", "radius_side", "relief"]
        } else {
            &["radius", "radius_side"]
        };
        super::ops::refuse_stated(bend, known, &[])?;
        // A stated relief width or depth is a number that would be lost.
        if let Some(relief) = bend.get("relief").filter(|v| !v.is_null()) {
            super::ops::refuse_stated(relief, &["shape"], &[])
                .map_err(|why| format!("its sheet-metal rule bend relief: {why}"))?;
        }
        if bend.get("radius").is_some() && text(bend, "radius_side") != Some("inside") {
            return Err("its sheet-metal rule radius side is not supported yet".into());
        }
        let allowance = rule.get("allowance").filter(|v| !v.is_null());
        if allowance.is_some_and(|v| kind(v) != Some("k_factor")) {
            return Err("its sheet-metal rule allowance is not supported yet".into());
        }
        resolved = json!({"thickness":rule.get("thickness"), "bend_radius":bend.get("radius"),
        "k_factor":allowance.map(payload)});
        &resolved
    };
    super::ops::refuse_stated(rule, &["thickness", "bend_radius", "k_factor"], &[])
        .map_err(|why| format!("its sheet-metal rule: {why}"))?;
    for (source, target) in [
        ("thickness", "thickness"),
        ("bend_radius", "bend_radius"),
        ("k_factor", "neutral_factor"),
    ] {
        // An operation can state a bend radius of its own in place of its rule's.
        if source == "bend_radius" && row.get(target).is_some() {
            continue;
        }
        if let Some(value) = rule.get(source).filter(|v| !v.is_null()) {
            let value = binder
                .number(value)
                .map_err(|why| format!("its sheet-metal rule {source}: {why}"))?;
            if (source == "thickness" && value <= 0.0)
                || (source == "bend_radius" && value < 0.0)
                || (source == "k_factor" && !(0.0..=1.0).contains(&value))
            {
                return Err(format!(
                    "its sheet-metal rule {source} is outside the supported range"
                ));
            }
            if row
                .get(target)
                .is_some_and(|old| old.as_f64() != Some(value))
            {
                return Err(format!(
                    "its sheet-metal rule {source} conflicts with the operation"
                ));
            }
            if let Some(fields) = row.as_object_mut() {
                fields.insert(target.into(), json!(value));
            }
        }
    }
    Ok(())
}

fn operation(
    sheet: &Value,
    feature: &str,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
    plan: &Plan,
) -> Result<Value, String> {
    super::ops::refuse_stated(sheet, &["kind", "native_options", "source_settings"], &[])?;
    for key in ["native_options", "source_settings"] {
        if checked_construction(sheet) && sheet.get(key).is_some_and(Value::is_object) {
            continue;
        }
        if sheet
            .get(key)
            .and_then(Value::as_object)
            .is_none_or(|v| !v.is_empty())
        {
            let names = sheet
                .get(key)
                .and_then(Value::as_object)
                .map(|fields| {
                    fields
                        .keys()
                        .take(8)
                        .map(|key| key.chars().take(128).collect::<String>())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_else(|| "unresolved fields".into());
            return Err(format!("sheet-metal {key} ({names}) are not supported yet; their construction has no established SolidCraft equivalent"));
        }
    }
    let operation = sheet.get("kind").ok_or("a sheet-metal kind is missing")?;
    let data = payload(operation);
    match kind(operation) {
        Some("apply_rule") => {
            let operands = applied_rule(sheet, feature, plan, binder)?;
            Ok(json!({"kind":"sheet_metal_rule", "value":operands}))
        }
        Some("hem") => {
            let reason = if data.get("side").is_none() {
                "a hem with unresolved fold direction is not supported yet"
            } else {
                match kind(data.get("form").unwrap_or(&Value::Null)) {
                    Some("rolled") => "a rolled hem is not supported yet",
                    Some("teardrop") => "a teardrop hem is not supported yet",
                    Some("native") if data.pointer("/form/value").and_then(Value::as_str) == Some("gap_length") => "an unresolved flat-or-open hem is not supported yet",
                    Some("native") if data.pointer("/form/value").and_then(Value::as_str).is_some_and(|v| matches!(v, "flat developed length" | "open developed length")) => "a hem specified by developed length is not supported yet; SolidCraft requires length to the outer face",
                    _ => "this hem form is not supported yet",
                }
            };
            Err(reason.into())
        }
        Some("wall") => {
            super::ops::refuse_stated(data, &["profile", "thickness", "side", "rule"], &[])?;
            let mut rule_operands = json!({});
            rule(data, feature, &mut rule_operands, plan, binder)?;
            let profile = profile(
                data.get("profile").ok_or("its profile is missing")?,
                feature,
                plan,
                sketches,
            )?;
            let mut row = json!({"profile":profile});
            if let Some(v) = data.get("thickness") {
                if let Some(fields) = row.as_object_mut() {
                    fields.insert("thickness".into(), json!(binder.number(v)?));
                }
            }
            if let Some(v) = data.get("side") {
                let side = match v.as_str() {
                    Some("along") => "forward",
                    Some("against") => "reverse",
                    Some("symmetric") => "symmetric",
                    _ => return Err("its sheet thickness side is not supported yet".into()),
                };
                if let Some(fields) = row.as_object_mut() {
                    fields.insert("side".into(), json!(side));
                }
            }
            rule(data, feature, &mut row, plan, binder)?;
            Ok(json!({"kind":"sheet_metal_base_flange", "value":row}))
        }
        Some("contour_flange") => {
            super::ops::refuse_stated(
                data,
                &["profile", "extent", "thickness", "bend", "rule"],
                &[("vertex_bends", "vertex bends")],
            )?;
            let thickness = data
                .get("thickness")
                .ok_or("its contour thickness is missing")?;
            let (thickness, side) = match kind(thickness) {
                Some("symmetric") => (Some(payload(thickness)), "centered"),
                Some("one_side") => {
                    let thickness = payload(thickness);
                    let side = match thickness.get("side").and_then(kind) {
                        Some("left") => "left",
                        Some("right") => "right",
                        _ => return Err("its contour thickness side is not supported yet".into()),
                    };
                    (thickness.get("value"), side)
                }
                _ => return Err("its contour thickness is not on one side".into()),
            };
            let bend = data.get("bend").ok_or("its contour bend is missing")?;
            super::ops::refuse_stated(bend, &["radius", "radius_side"], &[])?;
            let (extent, reversed) = super::extent::extrude(
                data.get("extent").ok_or("its contour extent is missing")?,
                binder,
            )?;
            let selection = data
                .get("profile")
                .ok_or("its contour profile is missing")?;
            if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input")
                || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
                || selection.get("native").is_some()
            {
                return Err("its contour profile has no complete input selection".into());
            }
            let picks = selection
                .pointer("/picks/value")
                .and_then(Value::as_array)
                .filter(|v| !v.is_empty() && v.len() <= 10_000)
                .ok_or("its contour profile picks are missing or too numerous")?;
            let mut sketch = None;
            let mut entities = Vec::new();
            for pick in picks {
                let target = pick.get("target").ok_or("its contour target is missing")?;
                if kind(target) == Some("sketch")
                    && picks.len() == 1
                    && pick.as_object().is_some_and(|v| v.len() == 1)
                {
                    let owner = payload(target)
                        .as_str()
                        .ok_or("its contour sketch identity is missing")?;
                    let (_, curves, _) = sketches.build(owner)?;
                    let mut curves: Vec<Value> = curves
                        .into_iter()
                        .filter(|curve| {
                            curve.get("construction").and_then(Value::as_bool) != Some(true)
                        })
                        .collect();
                    // A FreeCAD sketch lists its curves in the order they were drawn, points
                    // among them, and its first line gives the direction the side is judged by.
                    if feature.starts_with("fcstd:") {
                        curves.retain(|curve| {
                            curve.pointer("/geometry/kind").and_then(Value::as_str) != Some("point")
                        });
                        curves = drawn_chain(curves)?;
                    }
                    for curve in curves {
                        let id = curve
                            .get("id")
                            .and_then(Value::as_str)
                            .ok_or("its contour curve identity is missing")?
                            .to_owned();
                        entities.push(id);
                    }
                    sketch = Some(owner);
                    continue;
                }
                if kind(target) != Some("sketch_entity") || !states_only(pick, NAME_AND_WITNESS) {
                    return Err("its contour profile is not an ordered sketch-entity chain".into());
                }
                let id = payload(target)
                    .as_str()
                    .ok_or("its contour entity identity is missing")?;
                let owner = sketches
                    .sketch_of(id)
                    .ok_or("its contour entity is missing")?;
                if sketch.is_some_and(|s| s != owner) {
                    return Err("its contour entities belong to different sketches".into());
                }
                sketch = Some(owner);
                entities.push(id.to_owned());
            }
            let sketch = sketch.ok_or("its contour sketch is missing")?;
            if !super::sketch::unsolved_entities(sketches, sketch).is_empty() {
                return Err("its contour sketch has curves without solved geometry; this is not supported yet".into());
            }
            let (record, _, _) = sketches.build(sketch)?;
            let direction = record
                .pointer("/placement/frame/normal")
                .and_then(super::json::vector)
                .ok_or("its contour travel frame is not resolved")?;
            let direction = if reversed {
                direction.map(|n| -n)
            } else {
                direction
            };
            let thickness = binder.number(thickness.ok_or("its contour thickness is missing")?)?;
            let stated =
                binder.number(bend.get("radius").ok_or("its contour radius is missing")?)?;
            let radius = match text(bend, "radius_side") {
                Some("inside") => Some(stated),
                Some("outside") => Some(stated - thickness).filter(|radius| *radius > 0.0),
                // A profile of one curve has no corner, so the radius bends nothing.
                None if bend.get("radius_side").is_none() && entities.len() == 1 => None,
                _ => return Err("its contour inside radius is not stated".into()),
            };
            if radius.is_none() && text(bend, "radius_side") == Some("outside") {
                return Err("its contour bend has an outside radius no larger than its thickness; this is not supported yet".into());
            }
            let mut construction = json!({
                "profile":{"kind":"sketch_entities","value":{"sketch":sketch,"entities":entities}},
                "direction":super::json::xyz(direction),"extent":extent,"thickness":thickness,"side":side
            });
            let mut operands = json!({"thickness":thickness});
            if let Some(fields) = construction.as_object_mut() {
                match radius {
                    Some(radius) => fields.insert("inside_radius".into(), json!(radius)),
                    None => fields.insert("unused_bend_radius".into(), json!(stated)),
                };
            }
            if let (Some(radius), Some(fields)) = (radius, operands.as_object_mut()) {
                fields.insert("bend_radius".into(), json!(radius));
            }
            rule(data, feature, &mut operands, plan, binder)?;
            if let (Some(factor), Some(fields)) =
                (operands.get("neutral_factor"), construction.as_object_mut())
            {
                fields.insert("neutral_factor".into(), factor.clone());
            }
            Ok(json!({"kind":"sheet_metal_contour_flange","value":{"construction":construction}}))
        }
        Some("attached_plate") => {
            super::ops::refuse_stated(data, &["profile", "thickness", "side", "attachment"], &[])?;
            let profile = profile(
                data.get("profile")
                    .ok_or("its attached-plate profile is missing")?,
                feature,
                plan,
                sketches,
            )?;
            let side = match text(data, "side") {
                Some("along") => "forward",
                Some("against") => "reverse",
                Some("symmetric") => "symmetric",
                _ => {
                    return Err(
                        "its attached-plate thickness side is missing or not supported yet".into(),
                    )
                }
            };
            let attachment = attachment(data, feature, plan, binder)?;
            Ok(json!({"kind":"sheet_metal_attached_plate","value":{
                "profile":profile,"thickness":binder.number(data.get("thickness").ok_or("its attached-plate thickness is missing")?)?,
                "side":side,"attachment":attachment}}))
        }
        Some("bend") | Some("attached_bend") => {
            super::ops::refuse_stated(
                data,
                &[
                    "plate",
                    "rule",
                    "attachment",
                    "inside_radius",
                    "relief",
                    "transition",
                    "transition_form",
                    "transition_radius",
                ],
                &[],
            )?;
            rule(data, feature, &mut json!({}), plan, binder)?;
            let plate =
                text(data, "plate").ok_or("its attached bend plate reference is missing")?;
            let attachment = attachment(data, feature, plan, binder)?;
            let mut row = json!({"plate":plate,"attachment":attachment,
                "inside_radius":binder.number(data.get("inside_radius").ok_or("its attached bend inside_radius is missing")?)?});
            if data.get("transition_form").is_some() || data.get("transition_radius").is_some() {
                let mut transition = serde_json::Map::new();
                if let Some(form) = data.get("transition_form") {
                    transition.insert("form".into(), form.clone());
                }
                if let Some(radius) = data.get("transition_radius") {
                    transition.insert("radius".into(), json!(binder.number(radius)?));
                }
                if let Some(fields) = row.as_object_mut() {
                    fields.insert("transition".into(), Value::Object(transition));
                }
            }
            for key in ["relief", "transition"] {
                if let Some(value) = data.get(key) {
                    let mut value = value.clone();
                    let allowed: &[&str] = if key == "relief" {
                        &["form", "width", "depth", "minimum_remnant", "seam_gap"]
                    } else {
                        &["form", "radius"]
                    };
                    super::ops::refuse_stated(&value, allowed, &[])?;
                    if let Some(fields) = value.as_object_mut() {
                        for (name, operand) in fields.iter_mut() {
                            if name != "form" {
                                *operand = json!(binder.number(operand)?);
                            }
                        }
                    }
                    if let Some(fields) = row.as_object_mut() {
                        fields.insert(key.into(), value);
                    }
                }
            }
            Ok(json!({"kind":"sheet_metal_bend","value":row}))
        }
        Some("unchanged_corner") => unchanged_corner(data, feature, plan),
        Some("flange") => {
            Err("its edge flange needs complete historical input edge geometry".into())
        }
        Some("flat_pattern") => {
            super::ops::refuse_stated(data, &[], &[])?;
            Ok(json!({"kind":"native", "value":{"kind":"FlatPattern","parameters":{}}}))
        }
        Some(other) => Err(format!(
            "sheet-metal {other} operands are not supported yet"
        )),
        None => Err("a sheet-metal kind is missing".into()),
    }
}

/// Whether the sheet operation bends a sheet along a line, rather than joining two plates.
fn is_fold(sheet: &Value) -> bool {
    sheet.pointer("/kind/kind").and_then(Value::as_str) == Some("bend")
        && sheet.pointer("/kind/value/line").is_some()
}

/// A bend of a sheet along one line of a sketch on it.
fn fold(
    sheet: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Result<Value, String> {
    super::ops::refuse_stated(sheet, &["kind", "native_options", "source_settings"], &[])?;
    let data = sheet
        .pointer("/kind/value")
        .ok_or("its bend operands are missing")?;
    super::ops::refuse_stated(
        data,
        &[
            "line",
            "angle",
            "radius",
            "radius_side",
            "zone",
            "line_face",
            "fixed_side",
            "rule",
        ],
        &[("flat_length", "a flat length of its bend")],
    )?;
    let selection = data.get("line").ok_or("its bend line is missing")?;
    if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input")
        || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
        || selection.get("native").is_some()
    {
        return Err("its bend line has no complete input selection".into());
    }
    let picks = selection.pointer("/picks/value").and_then(Value::as_array);
    let Some([pick]) = picks.map(Vec::as_slice) else {
        return Err("a bend along more than one line is not supported yet".into());
    };
    let target = pick.get("target").ok_or("its bend line is missing")?;
    if kind(target) != Some("sketch_entity") || !states_only(pick, NAME_AND_WITNESS) {
        return Err("a bend along anything but a sketch line is not supported yet".into());
    }
    let line = payload(target)
        .as_str()
        .ok_or("its bend line identity is missing")?;
    let sketch = sketches
        .sketch_of(line)
        .ok_or("its bend line belongs to no sketch")?;
    if !super::sketch::unsolved_entities(sketches, sketch).is_empty() {
        return Err(
            "its bend line sketch has curves without solved geometry; this is not supported yet"
                .into(),
        );
    }
    let (_, curves, _) = sketches.build(sketch)?;
    if !curves.iter().any(|curve| {
        text(curve, "id") == Some(line)
            && curve.pointer("/geometry/kind").and_then(Value::as_str) == Some("line")
    }) {
        return Err("a bend along anything but a sketch line is not supported yet".into());
    }
    if text(data, "radius_side") != Some("inside") {
        return Err("its bend's inside radius is not stated".into());
    }
    let one_of = |key: &str, allowed: &[&str], missing: &str| -> Result<String, String> {
        text(data, key)
            .filter(|value| allowed.contains(value))
            .map(str::to_owned)
            .ok_or_else(|| missing.to_owned())
    };
    let zone = one_of(
        "zone",
        &["moving_side", "centered", "fixed_side"],
        "where its bend lies about its line is not stated in a supported form yet",
    )?;
    let line_face = one_of(
        "line_face",
        &["inner", "outer"],
        "whether its line lies inside or outside the bend is not stated",
    )?;
    let fixed_side = one_of(
        "fixed_side",
        &["left", "right"],
        "which side of its line stays in place is not stated",
    )?;
    let mut row = json!({
        "line": {"sketch": sketch, "entity": line},
        "angle": binder.number(data.get("angle").ok_or("its bend angle is not stated")?)?,
        "bend_radius": binder.number(data.get("radius").ok_or("its bend radius is not stated")?)?,
        "zone": zone, "line_face": line_face, "fixed_side": fixed_side,
    });
    // Every setting of a bend can move it, so an option that isn't read refuses it.
    let options = sheet.get("native_options").and_then(Value::as_object);
    if let Some(unread) = options
        .into_iter()
        .flat_map(|options| options.keys())
        .find(|key| *key != "fcstd:kfactor")
    {
        return Err(format!(
            "its bend setting {unread} is not supported yet; it could change the bend"
        ));
    }
    freecad_wall_options(sheet, &mut row, binder)?;
    let mut operands = json!({"bend_radius": row.get("bend_radius")});
    if let (Some(factor), Some(fields)) = (row.get("neutral_factor"), operands.as_object_mut()) {
        fields.insert("neutral_factor".into(), factor.clone());
    }
    rule(data, feature, &mut operands, plan, binder)?;
    let factor = operands
        .get("neutral_factor")
        .cloned()
        .ok_or("its bend states no K-factor, so how long the bend is flat is not known")?;
    if let Some(fields) = row.as_object_mut() {
        fields.insert("neutral_factor".into(), factor);
        if let Some(thickness) = operands.get("thickness") {
            fields.insert("thickness".into(), thickness.clone());
        }
    }
    Ok(json!({"kind":"sheet_metal_fold","value":row}))
}

/// The curves of a drawn profile as one chain, traveling the way its first listed line runs.
fn drawn_chain(curves: Vec<Value>) -> Result<Vec<Value>, String> {
    const OPEN: &str = "its contour profile is not one open chain of lines and arcs";
    /// More curves than any sheet profile has.
    const LIMIT: usize = 2_000;
    if curves.len() > LIMIT {
        return Err("its contour profile has too many curves".into());
    }
    if curves.len() < 2 {
        return Ok(curves);
    }
    // The design lists entities by id, so the drawn order is their number's.
    let number = |curve: &Value| {
        text(curve, "id")
            .and_then(|id| id.rsplit(':').next())
            .and_then(|number| number.parse::<u64>().ok())
    };
    let mut left: Vec<(Value, [[f64; 2]; 2])> = Vec::new();
    for curve in curves {
        let ends = curve_ends(&curve).ok_or(OPEN)?;
        left.push((curve, ends));
    }
    if left.iter().any(|(curve, _)| number(curve).is_none()) {
        return Err("the order its contour profile was drawn in is not known".into());
    }
    left.sort_by_key(|(curve, _)| number(curve));
    let near = |a: [f64; 2], b: [f64; 2]| {
        let [au, av] = a;
        let [bu, bv] = b;
        (au - bu).hypot(av - bv) < 1e-6
    };
    let (first, [start, end]) = left.remove(0);
    if first.pointer("/geometry/kind").and_then(Value::as_str) != Some("line") {
        return Err("the first curve of its contour profile is not a line, so the side of its thickness is not known".into());
    }
    let mut take = |at: [f64; 2]| -> Result<Option<(Value, [f64; 2])>, String> {
        let mut touching = left
            .iter()
            .enumerate()
            .filter(|(_, (_, [a, b]))| near(*a, at) || near(*b, at))
            .map(|(index, _)| index);
        let Some(index) = touching.next() else {
            return Ok(None);
        };
        if touching.next().is_some() {
            return Err(OPEN.into());
        }
        let (curve, [a, b]) = left.remove(index);
        Ok(Some((curve, if near(a, at) { b } else { a })))
    };
    let mut before = Vec::new();
    let mut at = start;
    while let Some((curve, next)) = take(at)? {
        before.push(curve);
        at = next;
    }
    let mut chain: Vec<Value> = before.into_iter().rev().collect();
    chain.push(first);
    at = end;
    while let Some((curve, next)) = take(at)? {
        chain.push(curve);
        at = next;
    }
    if !left.is_empty() {
        return Err(OPEN.into());
    }
    Ok(chain)
}

/// The end points of a projected line or arc.
fn curve_ends(curve: &Value) -> Option<[[f64; 2]; 2]> {
    let geometry = curve.get("geometry")?;
    let point = |key: &str| {
        let at = geometry.get(key)?;
        Some([at.get("u")?.as_f64()?, at.get("v")?.as_f64()?])
    };
    match kind(geometry)? {
        "line" => Some([point("start")?, point("end")?]),
        "arc" => {
            let [u, v] = point("center")?;
            let radius = geometry.get("radius")?.as_f64()?;
            let at = |key: &str| {
                let angle = geometry.get(key)?.as_f64()?;
                Some([u + radius * angle.cos(), v + radius * angle.sin()])
            };
            Some([at("start_angle")?, at("end_angle")?])
        }
        _ => None,
    }
}

// Use the same complete named selection and input-state membership proof as a flange.
fn attachment(
    data: &Value,
    feature: &str,
    plan: &Plan,
    binder: &Binder<'_>,
) -> Result<Value, String> {
    let edges = data
        .get("attachment")
        .ok_or("its attached sheet attachment selection is missing")?;
    let sheet = json!({"kind":{"kind":"flange","value":{"edges":edges,"bend":{"radius_side":"inside"}}},
        "native_options":{},"source_settings":{}});
    let row = flange(&sheet, feature, plan, binder)?;
    row.pointer("/value/edges")
        .cloned()
        .ok_or_else(|| "its attachment edges are missing".into())
}

// Require named, local sketch operands before using the shared region proof.
fn profile(
    value: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
) -> Result<Value, String> {
    let picks = value
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .filter(|picks| !picks.is_empty() && picks.len() <= 10_000)
        .ok_or("its sheet profile needs a bounded set of named sketch picks")?;
    if picks.iter().any(|pick| {
        !matches!(
            pick.pointer("/target/kind").and_then(Value::as_str),
            Some("sketch" | "sketch_region" | "sketch_loop_region" | "sketch_entity")
        )
    }) {
        let selected = super::sheet_boundary::prove(value, sketches)?;
        let sketch = selected
            .pointer("/value/sketch")
            .and_then(Value::as_str)
            .ok_or("its sheet boundary sketch is missing")?;
        super::ops::carrier(sketch, feature, plan, sketches)?;
        return Ok(selected);
    }
    // `profile` proves membership and availability, including owned stored-state
    // copies only when they have a preceding history carrier.
    let (sketch, _) = super::ops::profile(Some(value), feature, plan, sketches)?;
    if !super::sketch::unsolved_entities(sketches, sketch).is_empty() {
        return Err(
            "its sheet sketch has curves without solved geometry; this is not supported yet".into(),
        );
    }
    let (selected, _) = super::ops::swept_profile(Some(value), feature, plan, sketches, false)?;
    Ok(selected)
}

fn flange(sheet: &Value, feature: &str, plan: &Plan, binder: &Binder<'_>) -> Result<Value, String> {
    super::ops::refuse_stated(sheet, &["kind", "native_options", "source_settings"], &[])?;
    for key in ["native_options", "source_settings"] {
        if checked_construction(sheet) && sheet.get(key).is_some_and(Value::is_object) {
            continue;
        }
        if sheet
            .get(key)
            .and_then(Value::as_object)
            .is_none_or(|v| !v.is_empty())
        {
            let names = sheet
                .get(key)
                .and_then(Value::as_object)
                .map(|fields| {
                    fields
                        .keys()
                        .take(8)
                        .map(|key| key.chars().take(128).collect::<String>())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_else(|| "unresolved fields".into());
            return Err(format!("sheet-metal {key} ({names}) are not supported yet; their construction has no established SolidCraft equivalent"));
        }
    }
    let data = sheet
        .pointer("/kind/value")
        .ok_or("its flange operands are missing")?;
    super::ops::refuse_stated(
        data,
        &[
            "rule",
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
    if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input") {
        return Err("its edge pick can't be matched to the model before it".into());
    }
    if selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
        || selection.get("native").is_some()
    {
        return Err("its flange edges need a complete named input selection".into());
    }
    let picks = selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty() && v.len() <= 4)
        .ok_or("a flange needs one to four resolved input edges")?;
    // `None` is an Onshape pick that only its witness places in the input state.
    let mut named = Vec::new();
    for pick in picks {
        let target = pick
            .get("target")
            .ok_or("its flange edge target is missing")?;
        if feature.starts_with("onshape:")
            && kind(target) == Some("native")
            && pick.get("resolved").is_none()
            && pick.pointer("/native/codec").and_then(Value::as_str) == Some("onshape")
        {
            named.push((pick, None));
            continue;
        }
        let edge = if let Some(resolved) = pick.get("resolved") {
            // A native target's name and witness are checked against the input state below.
            let native = kind(target) == Some("native");
            let known: &[&str] = if native {
                super::pick::WITH_RESOLVED
            } else {
                &["target", "resolved"]
            };
            super::ops::refuse_stated(pick, known, &[])?;
            let [identity] = resolved
                .as_array()
                .map(Vec::as_slice)
                .ok_or("its flange edge identities are malformed")?
            else {
                return Err("its flange needs one identity per input edge".into());
            };
            if !(native || super::body::topology_target(target, "edge"))
                || kind(identity) != Some("edge")
            {
                return Err("its flange does not select whole named input edges".into());
            }
            payload(identity)
        } else {
            if kind(target) != Some("edge") || !states_only(pick, NAME_AND_WITNESS) {
                return Err("its flange does not select whole named input edges".into());
            }
            payload(target)
        }
        .as_str()
        .ok_or("its flange input edge identity is missing")?;
        named.push((pick, Some(edge)));
    }
    let mut states = plan
        .input_topologies
        .iter()
        .filter(|s| super::implicit_input_of(s, feature));
    let state = states
        .next()
        .ok_or("its flange input state is missing; it needs this feature's input edge geometry")?;
    if states.next().is_some() {
        return Err("its flange input state is ambiguous".into());
    }
    let members = state
        .get("edges")
        .and_then(Value::as_array)
        .ok_or("its flange input names are missing")?;
    if members.is_empty() {
        return Err("its flange input topology has no edges".into());
    }
    let mut edges = Vec::new();
    for (pick, edge) in named {
        let edge = match edge {
            Some(edge) => edge,
            None => super::ops::witnessed_edge(pick, state, members)?,
        };
        if edges.contains(&edge) {
            return Err("its flange edge is repeated".into());
        }
        edges.push(edge);
    }
    if !edges
        .iter()
        .all(|e| members.iter().any(|m| m.as_str() == Some(e)))
    {
        return Err("its selected flange edge does not belong to its input body".into());
    }
    for (pick, edge) in picks.iter().zip(&edges) {
        if pick.get("target").and_then(kind) == Some("native")
            && super::native_picks::resolve(pick, state, Some("edge"))
                != Some(json!({"kind":"edge","value":edge}))
        {
            return Err(super::native_picks::DISAGREEMENT.into());
        }
    }
    if state
        .get("edge_geometry")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty)
    {
        return Err("its flange input topology has no edge geometry".into());
    }
    // A curved carrier can now have a sample, but that does not prove a straight
    // flange attachment. Preserve the refusal for these newly sampled edges.
    if state
        .get("edge_geometry")
        .and_then(Value::as_array)
        .is_some_and(|rows| {
            rows.iter().any(|row| {
                text(row, "edge").is_some_and(|id| edges.contains(&id))
                    && matches!(text(row, "curve_kind"), Some("ellipse" | "nurbs"))
            })
        })
    {
        return Err("its flange input topology has no edge geometry".into());
    }
    let state_id = state
        .get("id")
        .ok_or("its flange input state is missing; it needs this feature's input edge geometry")?;
    let mut row = serde_json::Map::new();
    row.insert("edges".into(), json!({"kind":"historical","value":{"state":state_id,"edges":edges,"native":"design input edges"}}));
    if let Some(height) = data.get("height") {
        if kind(height) != Some("distance") {
            return Err("a flange height ending at an object is not supported yet".into());
        }
        row.insert(
            "height".into(),
            json!({"kind":"distance","value":binder.number(payload(height))?}),
        );
    }
    if let Some(angle) = data.get("angle") {
        row.insert("angle".into(), json!(binder.number(angle)?));
    }
    if let Some(width) = data.get("width") {
        let width = match kind(width) {
            Some("full") => json!({"kind":"full_edge"}),
            Some("from_ends") => json!({"kind":"from_ends",
                "start":setback(payload(width), "first", binder)?,
                "end":setback(payload(width), "second", binder)?}),
            _ => return Err("a flange spanning only part of its edge is not supported yet".into()),
        };
        row.insert("width".into(), width);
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
                "at_edge" => "at_edge",
                "tangent_to_side" => "tangent_to_side",
                "outer_radius_inside" => "outer_radius_inside",
                _ => return Err("its flange bend position is not supported yet".into()),
            }),
        );
    }
    let bend = data.get("bend").ok_or("its flange bend is missing")?;
    super::ops::refuse_stated(bend, &["radius", "radius_side", "relief"], &[])?;
    if let Some(relief) = bend.get("relief").filter(|v| !v.is_null()) {
        row.insert("relief".into(), bend_relief(relief, binder)?);
    }
    if let Some(radius) = bend.get("radius") {
        if text(bend, "radius_side") != Some("inside") {
            return Err("its flange inside radius is not stated".into());
        }
        row.insert("bend_radius".into(), json!(binder.number(radius)?));
    } else if sheet.pointer("/native_options/f3d:bend_radius").is_some() {
        // cadmpeg names a radius of the flange's own here when it is 0. The rule's isn't used.
        return Err("its flange has a sharp bend (radius 0); this is not supported yet".into());
    }
    let mut row = Value::Object(row);
    rule(data, feature, &mut row, plan, binder)?;
    freecad_wall_options(sheet, &mut row, binder)?;
    Ok(json!({"kind":"sheet_metal_edge_flange","value":row}))
}

/// How far a flange stops short of one end of its edge.
fn setback(ends: &Value, end: &str, binder: &Binder<'_>) -> Result<f64, String> {
    let value = ends
        .get(end)
        .filter(|v| !v.is_null())
        .ok_or("its flange states no distance from an end of its edge")?;
    Some(binder.number(value)?)
        .filter(|distance| *distance >= 0.0)
        .ok_or_else(|| "its flange runs past an end of its edge; this is not supported yet".into())
}

/// The bend relief a FreeCAD wall states. It is cut only where the wall stops short of its
/// edge's end, which the writer decides. Other relief shapes keep their refusal.
fn bend_relief(relief: &Value, binder: &Binder<'_>) -> Result<Value, String> {
    super::ops::refuse_stated(relief, &["shape", "width", "depth"], &[])
        .map_err(|why| format!("its bend relief: {why}"))?;
    let shape = relief
        .get("shape")
        .filter(|shape| kind(shape) == Some("native"))
        .and_then(|shape| payload(shape).as_str());
    let shape = match shape {
        Some("fcstd:Rectangle") => "rectangle",
        Some("fcstd:Round") => "round",
        _ => return Err("its bend relief shape is not supported yet".into()),
    };
    let mut row = json!({"shape":shape});
    for key in ["width", "depth"] {
        if let (Some(value), Some(fields)) = (
            relief.get(key).filter(|v| !v.is_null()),
            row.as_object_mut(),
        ) {
            fields.insert(key.into(), json!(binder.number(value)?));
        }
    }
    Ok(row)
}

/// Reads the settings a FreeCAD wall keeps as native options and SolidCraft has a field for:
/// the K-factor, and the gap of walls mitered at a common corner. The options read are listed,
/// so the report names only the others.
fn freecad_wall_options(sheet: &Value, row: &mut Value, binder: &Binder<'_>) -> Result<(), String> {
    let Some(options) = sheet.get("native_options").and_then(Value::as_object) else {
        return Ok(());
    };
    let Some(fields) = row.as_object_mut() else {
        return Ok(());
    };
    let mut read = Vec::new();
    if let Some(option) = options
        .get("fcstd:kfactor")
        .filter(|option| kind(option) == Some("real"))
    {
        let factor = binder.number(payload(option))?;
        if (0.0..=1.0).contains(&factor) && !fields.contains_key("neutral_factor") {
            fields.insert("neutral_factor".into(), json!(factor));
            read.push("fcstd:kfactor");
        }
    }
    let mitered = options
        .get("fcstd:AutoMiter")
        .filter(|option| kind(option) == Some("bool"))
        .is_some_and(|option| payload(payload(option)) == &json!(true));
    if let Some(gap) = options
        .get("fcstd:minGap")
        .filter(|option| mitered && kind(option) == Some("length"))
    {
        fields.insert("miter_gap".into(), json!(binder.number(payload(gap))?));
        read.extend(["fcstd:AutoMiter", "fcstd:minGap"]);
    }
    if !read.is_empty() {
        fields.insert("read_sheet_options".into(), json!(read));
    }
    Ok(())
}

// This variant proves geometry and topology unchanged. The bend is provenance,
// not a recipe requiring replay or correspondence with a newly built bend.
fn unchanged_corner(data: &Value, feature: &str, plan: &Plan) -> Result<Value, String> {
    super::ops::refuse_stated(data, &["bend"], &[])?;
    if plan.input_topologies.iter().any(|state| {
        super::implicit_input_of(state, feature)
            && state.get("corner_changes").and_then(Value::as_bool) == Some(true)
    }) {
        return Err(
            "its corner is read as changing no shape, but the body stored after it differs".into(),
        );
    }
    let bend = text(data, "bend").ok_or("its unchanged corner names no bend")?;
    Ok(json!({"kind":"sheet_metal_corner","value":{"bend":bend,"effect":"unchanged"}}))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod profile_tests {
    use super::super::tests::{feature_id, sketch_id, square_sketch};
    use super::*;

    #[test]
    fn wall_keeps_a_proven_region_and_refuses_unknown_boundaries() {
        let (sketch, entities) = square_sketch(1, 1);
        let edges: Vec<_> = entities.iter().map(|e| json!({"entity":e["id"]})).collect();
        let d = json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[
                {"kind":"feature","value":feature_id(1)}, {"kind":"feature","value":feature_id(2)}]}}],
            "features":[{"id":feature_id(1),"definition":{"operation":{"kind":"sketch","value":sketch_id(1)}}},
                {"id":feature_id(2),"definition":{"operation":{"kind":"sheet_metal","value":{"kind":{"kind":"wall","value":{"profile":{"picks":{"value":[{"target":{"kind":"sketch_region","value":{"sketch":sketch_id(1),"region":{"outer":edges,"holes":[]}}}}]}}}}}}}}],
            "sketches":[sketch],"sketch_entities":entities});
        let plan = Plan::new(&d).unwrap();
        let sketches = Sketches::new(&d);
        let mut sheet = json!({"native_options":{},"source_settings":{},"kind":{"kind":"wall","value":{
            "thickness":{"kind":"literal","value":1.0},"side":"along",
            "profile":{"at":{"kind":"input"},"picks":{"kind":"named","value":[
                {"target":{"kind":"sketch_region","value":{"sketch":sketch_id(1),"region":{"outer":edges,"holes":[]}}}}]}}}}});
        let binder = Binder::new(&d);
        let (row, dependencies) =
            project(&sheet, &feature_id(2), &plan, &sketches, &binder).unwrap();
        assert_eq!(row["value"]["profile"]["kind"], "sketch_profiles");
        assert_eq!(dependencies, [feature_id(1)]);
        sheet["kind"]["value"]["profile"]["picks"]["value"][0]["target"]["value"]["region"]
            ["outer"][0]["entity"] = json!("missing");
        assert!(project(&sheet, &feature_id(2), &plan, &sketches, &binder).is_err());
        sheet["kind"]["value"]["profile"]["at"]["kind"] = json!("output");
        assert!(project(&sheet, &feature_id(2), &plan, &sketches, &binder).is_err());
    }
}
