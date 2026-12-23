//! Sheet-metal operands carried over from the design-first sheet reader.
use serde_json::{json, Value};

use super::json::{kind, payload, text};
use super::parameters::Binder;
use super::sketch::Sketches;
use super::Plan;

mod chain;

const RADIUS_ASSUMED: &str = "the bend radius of its sheet-metal rule is taken as the inside radius; the file doesn't say which radius it is";
const RULE_RELIEF_DROPPED: &str =
    "the bend relief of its sheet-metal rule isn't kept; a bend over a whole edge has no notch";
const RELIEF_DROPPED: &str =
    "its bend relief isn't kept; a flange over a whole edge has no notch at its ends";
const FACTOR_DROPPED: &str = "its neutral factor isn't kept, because it is not a number from 0 to 1; the flat pattern uses SolidCraft's default";
const ATTACHED_FACTOR_DROPPED: &str =
    "its own neutral factor isn't kept; its bends unfold by the rule of the sheet it is attached to";
const RULE_THICKNESS: &str = "the file gives its thickness only in the sheet-metal rule of the document, so that thickness is used";
const RIGHT_OF_LINES: &str = "its thickness side code 1 is read as the right side of its profile, seen along the drawn direction of the profile's lines";
const LEFT_OF_LINES: &str = "its thickness side code 2 is read as the left side of its profile, seen along the drawn direction of the profile's lines";
const TWO_SIDED_WIDTH: &str = "its width runs to both sides of the profile, so it is written as one sweep from a copy of the profile at the far side; a later change of the profile sketch doesn't change the copy";

pub(super) fn project(
    sheet: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Result<(Value, Vec<String>), String> {
    let source_settings = unread_source_settings(sheet, plan);
    if source_settings > 0 && !checked_construction(sheet) {
        return Err("sheet-metal source_settings are not supported yet; their construction has no established SolidCraft equivalent".into());
    }
    let mut row = if sheet.pointer("/kind/kind").and_then(Value::as_str) == Some("flange") {
        flange(sheet, feature, plan, binder)?
    } else {
        operation(sheet, feature, sketches, binder, plan)?
    };
    let read = row
        .get_mut("value")
        .and_then(Value::as_object_mut)
        .and_then(|fields| fields.get(READ_OPTIONS).cloned())
        .unwrap_or(Value::Null);
    if unread_options(sheet, &read, plan) || source_settings > 0 {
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
    {
        dependencies.push(super::ops::carrier(sketch, feature, plan, sketches)?.to_owned());
    }
    Ok((row, dependencies))
}

/// The field of a projected row that lists the native options its operands came from.
pub(super) const READ_OPTIONS: &str = "read_sheet_options";

/// Whether the list `read` of used native options holds `key`.
pub(super) fn is_read(read: &Value, key: &str) -> bool {
    read.as_array()
        .is_some_and(|read| read.iter().any(|used| used.as_str() == Some(key)))
}

// Only constructions whose rebuilt geometry can be checked may defer option maps.
fn checked_construction(sheet: &Value) -> bool {
    matches!(
        sheet.pointer("/kind/kind").and_then(Value::as_str),
        Some("wall" | "contour_flange" | "flange")
    )
}

fn unread_options(sheet: &Value, read: &Value, plan: &Plan) -> bool {
    let nonempty = |value: &Value| {
        value
            .get("native_options")
            .and_then(Value::as_object)
            .is_some_and(|fields| !fields.is_empty())
    };
    sheet
        .get("native_options")
        .and_then(Value::as_object)
        .is_some_and(|fields| fields.keys().any(|key| !is_read(read, key)))
        || sheet.pointer("/kind/value/rule").is_some_and(|rule| {
            nonempty(rule)
                || rule.as_str().is_some_and(|id| {
                    super::json::rows(&plan.design, "sheet_metal_rules")
                        .any(|rule| text(rule, "id") == Some(id) && nonempty(rule))
                })
        })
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
            super::json::rows(&plan.design, "sheet_metal_rules")
                .find(|rule| text(rule, "id") == Some(id))
                .map_or(0, count)
        } else {
            count(rule)
        }
    });
    count(sheet).saturating_add(rule_count)
}

// Rules are operands, not opaque native settings. Keep unknown settings visible.
// Returns the readings of the rule that the source does not state.
fn rule(
    data: &Value,
    row: &mut Value,
    plan: &Plan,
    binder: &Binder<'_>,
) -> Result<Vec<&'static str>, String> {
    let mut assumed = Vec::new();
    let Some(rule) = data.get("rule").filter(|v| !v.is_null()) else {
        return Ok(assumed);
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
        super::ops::refuse_stated(bend, &["radius", "radius_side", "relief"], &[])?;
        if bend.get("radius").is_some_and(super::ops::stated) {
            match bend.get("radius_side").filter(|v| !v.is_null()) {
                None => assumed.push(RADIUS_ASSUMED),
                Some(side) if side.as_str() == Some("inside") => {}
                Some(_) => {
                    return Err("its sheet-metal rule radius side is not supported yet".into())
                }
            }
        }
        // Every construction that reads a rule bends whole edges or none, so no notch is cut.
        if bend.get("relief").is_some_and(super::ops::stated) {
            assumed.push(RULE_RELIEF_DROPPED);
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
    Ok(assumed)
}

/// Records the readings that the source does not state on a projected row. The writer keeps
/// such a feature only when the rebuilt body matches the stored one.
fn assume(row: &mut Value, assumed: &[&str]) {
    if assumed.is_empty() {
        return;
    }
    if let Some(fields) = row.get_mut("value").and_then(Value::as_object_mut) {
        fields.insert("assumptions".into(), json!(assumed));
    }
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
            rule(data, &mut rule_operands, plan, binder)?;
            super::ops::profile(data.get("profile"), feature, plan, sketches)?;
            let (profile, _) =
                super::ops::swept_profile(data.get("profile"), feature, plan, sketches)?;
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
            let assumed = rule(data, &mut row, plan, binder)?;
            let mut row = json!({"kind":"sheet_metal_base_flange", "value":row});
            assume(&mut row, &assumed);
            Ok(row)
        }
        Some("contour_flange") => contour_flange(sheet, data, feature, sketches, binder, plan),
        Some("attached_plate") => {
            super::ops::refuse_stated(data, &["profile", "thickness", "side", "attachment"], &[])?;
            let profile = profile(
                data.get("profile")
                    .ok_or("its attached-plate profile is missing")?,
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
                    "attachment",
                    "inside_radius",
                    "relief",
                    "transition",
                    "transition_form",
                    "transition_radius",
                ],
                &[],
            )?;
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
        Some("unchanged_corner") => unchanged_corner(data),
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

/// A contour flange: a sheet of its own along an extent, or one attached to edges of an
/// earlier sheet.
fn contour_flange(
    sheet: &Value,
    data: &Value,
    feature: &str,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
    plan: &Plan,
) -> Result<Value, String> {
    super::ops::refuse_stated(
        data,
        &[
            "profile",
            "edges",
            "width",
            "extent",
            "thickness",
            "bend",
            "rule",
        ],
        &[("vertex_bends", "vertex bends")],
    )?;
    let attached = data.get("edges").filter(|v| !v.is_null());
    let mut assumed = Vec::new();
    let mut read = Vec::new();
    let (thickness, side, along_lines) = match data.get("thickness").filter(|v| !v.is_null()) {
        Some(thickness) => {
            let (thickness, side) = one_sided(thickness, binder)?;
            (thickness, side, false)
        }
        // How a side code lies to a profile that starts at an edge is not the same.
        None if attached.is_some() => return Err("its contour thickness is missing".into()),
        None => {
            let (thickness, side, key) = coded_thickness(sheet, data, plan, binder)?;
            assumed.push(RULE_THICKNESS);
            assumed.push(if side == "left" {
                LEFT_OF_LINES
            } else {
                RIGHT_OF_LINES
            });
            read.push(key);
            (thickness, side, true)
        }
    };
    let bend = data.get("bend").ok_or("its contour bend is missing")?;
    if attached.is_some() && bend.get("relief").is_some_and(super::ops::stated) {
        super::ops::refuse_stated(bend, &["radius", "radius_side", "relief"], &[])?;
        assumed.push(RELIEF_DROPPED);
    } else {
        super::ops::refuse_stated(bend, &["radius", "radius_side"], &[])?;
    }
    if text(bend, "radius_side") != Some("inside") {
        return Err("its contour inside radius is not stated".into());
    }
    let radius = binder.number(bend.get("radius").ok_or("its contour radius is missing")?)?;
    let (sketch, entities) = contour_profile(
        data.get("profile")
            .ok_or("its contour profile is missing")?,
        sketches,
        along_lines,
    )?;
    let mut construction = json!({
        "profile":{"kind":"sketch_entities","value":{"sketch":sketch,"entities":entities}},
        "thickness":thickness,"inside_radius":radius,"side":side
    });
    let fields = construction
        .as_object_mut()
        .ok_or("its contour construction is malformed")?;
    let own_factor = native_option(sheet, "neutral_factor");
    if let Some(edges) = attached {
        if data.get("extent").is_some_and(super::ops::stated) {
            return Err(
                "it states both attached edges and an extent of its own; this is not supported yet"
                    .into(),
            );
        }
        match data.get("width").and_then(kind) {
            Some("full") => {}
            Some(_) => {
                return Err(
                    "a contour flange along only part of its edges is not supported yet".into(),
                )
            }
            None => return Err("how far it runs along its edges is not stated".into()),
        }
        // A bend of the feature may differ from the bend its rule suggests, so only the
        // thickness must agree with the rule.
        let mut operands = json!({"thickness":thickness});
        rule(data, &mut operands, plan, binder)?;
        if own_factor.is_some() {
            assumed.push(ATTACHED_FACTOR_DROPPED);
        }
        fields.insert("edges".into(), sheet_edges(edges, feature, plan)?);
    } else {
        if data.get("width").is_some_and(super::ops::stated) {
            return Err(
                "it states a width along an edge but no edge; this is not supported yet".into(),
            );
        }
        let (extent, reversed) = super::extent::extrude(
            data.get("extent").ok_or("its contour extent is missing")?,
            binder,
        )?;
        let (record, _, _) = sketches.build(&sketch)?;
        let direction = record
            .pointer("/placement/frame/normal")
            .and_then(super::json::vector)
            .ok_or("its contour travel frame is not resolved")?;
        let direction = if reversed {
            direction.map(|n| -n)
        } else {
            direction
        };
        if extent.get("kind").and_then(Value::as_str) == Some("two_sided") {
            assumed.push(TWO_SIDED_WIDTH);
        }
        fields.insert("extent".into(), extent);
        fields.insert("direction".into(), super::json::xyz(direction));
        let mut operands = json!({"thickness":thickness,"bend_radius":radius});
        assumed.extend(rule(data, &mut operands, plan, binder)?);
        if let Some(factor) = operands.get("neutral_factor") {
            fields.insert("neutral_factor".into(), factor.clone());
        } else if let Some((key, value)) = own_factor {
            match binder.number(value) {
                Ok(factor) if (0.0..=1.0).contains(&factor) => {
                    fields.insert("neutral_factor".into(), json!(factor));
                    read.push(key);
                }
                _ => assumed.push(FACTOR_DROPPED),
            }
        }
    }
    let mut row =
        json!({"kind":"sheet_metal_contour_flange","value":{"construction":construction}});
    if !read.is_empty() {
        if let Some(fields) = row.get_mut("value").and_then(Value::as_object_mut) {
            fields.insert(READ_OPTIONS.into(), json!(read));
        }
    }
    assume(&mut row, &assumed);
    Ok(row)
}

/// The thickness and the side of a sheet that lies on one side of its profile.
fn one_sided(thickness: &Value, binder: &Binder<'_>) -> Result<(f64, &'static str), String> {
    if kind(thickness) == Some("symmetric") {
        return Err("its contour thickness is centered on its profile".into());
    }
    if kind(thickness) != Some("one_side") {
        return Err("its contour thickness is not on one side".into());
    }
    let thickness = payload(thickness);
    let side = match thickness.get("side").and_then(kind) {
        Some("left") => "left",
        Some("right") => "right",
        _ => return Err("its contour thickness side is not supported yet".into()),
    };
    let value = binder.number(
        thickness
            .get("value")
            .ok_or("its contour thickness is missing")?,
    )?;
    Ok((value, side))
}

/// The thickness and side of a contour flange whose source keeps the side as a native code and
/// the thickness only in the one sheet-metal rule of the document, with the key of the code.
fn coded_thickness<'a>(
    sheet: &'a Value,
    data: &Value,
    plan: &Plan,
    binder: &Binder<'_>,
) -> Result<(f64, &'static str, &'a str), String> {
    let missing = "its contour thickness is missing";
    let (key, code) = native_option(sheet, "thickness_side").ok_or(missing)?;
    if key != "solidedge:thickness_side" {
        return Err(missing.into());
    }
    let side = match binder.number(code) {
        Ok(1.0) => "right",
        Ok(2.0) => "left",
        _ => return Err("its contour thickness side code is not supported yet".into()),
    };
    let named = text(data, "rule");
    let mut rules = super::json::rows(&plan.design, "sheet_metal_rules")
        .filter(|rule| named.is_none_or(|id| text(rule, "id") == Some(id)));
    let (Some(rule), None) = (rules.next(), rules.next()) else {
        return Err(missing.into());
    };
    if named.is_none() && super::json::rows(&plan.design, "scopes").count() > 1 {
        return Err(
            "its contour thickness is missing, and the document holds several parts whose sheet-metal rule could give it"
                .into(),
        );
    }
    let thickness = binder.number(rule.get("thickness").ok_or(missing)?)?;
    if thickness <= 0.0 {
        return Err("its sheet-metal rule thickness is outside the supported range".into());
    }
    Ok((thickness, side, key))
}

/// The key and value of the native option whose name ends in `name`.
fn native_option<'a>(sheet: &'a Value, name: &str) -> Option<(&'a str, &'a Value)> {
    sheet
        .get("native_options")
        .and_then(Value::as_object)?
        .iter()
        .find(|(key, _)| key.rsplit(':').next() == Some(name))
        .map(|(key, option)| (key.as_str(), payload(option)))
}

/// The sketch and the ordered curves of a contour profile: the curves the source lists, or
/// every curve of the one whole sketch it names. With `along_lines` the chain runs the way its
/// lines were drawn.
fn contour_profile(
    selection: &Value,
    sketches: &Sketches<'_>,
    along_lines: bool,
) -> Result<(String, Vec<String>), String> {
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
    if let [pick] = picks.as_slice() {
        if pick.get("target").and_then(kind) == Some("sketch") {
            let whole = profile(selection)?;
            let sketch = whole
                .get("value")
                .and_then(Value::as_str)
                .ok_or("its contour sketch is missing")?;
            let (_, rows, _) = sketches.build(sketch)?;
            return Ok((sketch.to_owned(), chain::ordered(&rows, along_lines)?));
        }
    }
    if along_lines {
        return Err("its contour thickness side is given for a whole sketch, but its profile is a list of curves; this is not supported yet".into());
    }
    let mut sketch = None;
    let mut entities = Vec::new();
    for pick in picks {
        let target = pick.get("target").ok_or("its contour target is missing")?;
        if kind(target) != Some("sketch_entity") || pick.as_object().is_none_or(|v| v.len() != 1) {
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
    Ok((sketch.to_owned(), entities))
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

/// The end points of straight edges that the source stores with each pick, in place of a
/// topology identity. `None` when a pick names or resolves an edge. The writer must find each
/// one as a whole edge of the body it rebuilds.
fn stored_edges(picks: &[Value]) -> Result<Option<Value>, String> {
    let native = |pick: &Value| {
        pick.get("target").and_then(kind) == Some("native")
            && pick.get("resolved").is_none_or(|v| !super::ops::stated(v))
    };
    if !picks.iter().all(native) {
        return Ok(None);
    }
    let unread = "its flange edge is stored without both end points of a straight edge, which is not supported yet";
    let mut edges = Vec::new();
    for pick in picks {
        super::ops::refuse_stated(pick, &["target", "native", "witness", "resolved"], &[])?;
        let witness = pick.get("witness").ok_or(unread)?;
        // A curved edge states its curve; only a straight edge is given by its ends alone.
        if witness.get("curves").is_some_and(super::ops::stated)
            || witness
                .get("direction")
                .and_then(super::json::vector)
                .is_none()
        {
            return Err(unread.into());
        }
        let [start, end] = witness
            .get("endpoints")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .ok_or(unread)?
        else {
            return Err(unread.into());
        };
        for point in [start, end] {
            super::json::vector(point).ok_or(unread)?;
        }
        let edge = json!({"start": start, "end": end});
        if edges.contains(&edge) {
            return Err("its flange edge is repeated".into());
        }
        edges.push(edge);
    }
    Ok(Some(json!({"kind":"stored_edges","value":edges})))
}

/// The picked edges as members of the feature's own input state.
fn historical_edges(picks: &[Value], feature: &str, plan: &Plan) -> Result<Value, String> {
    let mut edges = Vec::new();
    for pick in picks {
        let target = pick
            .get("target")
            .ok_or("its flange edge target is missing")?;
        let edge = if let Some(resolved) = pick.get("resolved") {
            super::ops::refuse_stated(pick, &["target", "resolved"], &[])?;
            let [identity] = resolved
                .as_array()
                .map(Vec::as_slice)
                .ok_or("its flange edge identities are malformed")?
            else {
                return Err("its flange needs one identity per input edge".into());
            };
            if !super::body::topology_target(target, "edge") || kind(identity) != Some("edge") {
                return Err("its flange does not select whole named input edges".into());
            }
            payload(identity)
        } else {
            if kind(target) != Some("edge") || pick.as_object().is_none_or(|v| v.len() != 1) {
                return Err("its flange does not select whole named input edges".into());
            }
            payload(target)
        }
        .as_str()
        .ok_or("its flange input edge identity is missing")?;
        if edges.contains(&edge) {
            return Err("its flange edge is repeated".into());
        }
        edges.push(edge);
    }
    let mut states = plan
        .input_topologies
        .iter()
        .filter(|s| text(s, "input_of") == Some(feature));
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
    if !edges
        .iter()
        .all(|e| members.iter().any(|m| m.as_str() == Some(e)))
    {
        return Err("its selected flange edge does not belong to its input body".into());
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
    Ok(
        json!({"kind":"historical","value":{"state":state_id,"edges":edges,"native":"design input edges"}}),
    )
}

/// The edges of an earlier sheet that a flange grows from.
fn sheet_edges(selection: &Value, feature: &str, plan: &Plan) -> Result<Value, String> {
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
    match stored_edges(picks)? {
        Some(edges) => Ok(edges),
        None => historical_edges(picks, feature, plan),
    }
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
    let edges = sheet_edges(
        data.get("edges").ok_or("its flange edges are missing")?,
        feature,
        plan,
    )?;
    let mut row = serde_json::Map::new();
    row.insert("edges".into(), edges);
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
        if kind(width) != Some("full") {
            return Err("a flange spanning only part of its edge is not supported yet".into());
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
    let mut assumed = Vec::new();
    // The notches lie past the ends of the flange, so past the sheet for a whole edge.
    let whole = data.get("width").and_then(kind) == Some("full");
    if whole && bend.get("relief").is_some_and(super::ops::stated) {
        super::ops::refuse_stated(bend, &["radius", "radius_side", "relief"], &[])?;
        assumed.push(RELIEF_DROPPED);
    } else {
        super::ops::refuse_stated(bend, &["radius", "radius_side"], &[])?;
    }
    if let Some(radius) = bend.get("radius") {
        if text(bend, "radius_side") != Some("inside") {
            return Err("its flange inside radius is not stated".into());
        }
        row.insert("bend_radius".into(), json!(binder.number(radius)?));
    }
    let mut row = Value::Object(row);
    assumed.extend(rule(data, &mut row, plan, binder)?);
    let mut row = json!({"kind":"sheet_metal_edge_flange","value":row});
    assume(&mut row, &assumed);
    Ok(row)
}

// This variant proves geometry and topology unchanged. The bend is provenance,
// not a recipe requiring replay or correspondence with a newly built bend.
fn unchanged_corner(data: &Value) -> Result<Value, String> {
    super::ops::refuse_stated(data, &["bend"], &[])?;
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
