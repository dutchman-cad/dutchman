//! A typed design-layer thin extrusion, mapped from the typed record alone.
//!
//! The model-history row of the same feature is not read: it can state a region
//! profile, a new body or another termination that the typed record, which keeps the
//! picked curves, the span and the Boolean, does not. No native-format options cross
//! the writer seam.
use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::Context;

/// A thin extrusion read from its typed record.
pub(super) struct Thin {
    /// The sketch the picked curves belong to.
    pub sketch: String,
    /// The SolidCraft `thin` block: curves, side and thickness.
    pub thin: Value,
    /// The extrusion in the model-history row shape the extrude mapper reads, built from
    /// the typed record alone.
    pub definition: Value,
    /// The parameter expression of a nonzero start offset, when the typed start amount is
    /// bound to a parameter the history writes.
    pub start_expression: Option<String>,
    /// The parameter expression of a blind distance, likewise.
    pub distance_expression: Option<String>,
}

/// A typed piece this mapping does not handle, by name.
fn refusal(field: &str) -> String {
    format!(
        "the typed thin extrusion's {field} is not supported yet; this thin extrude is not supported yet"
    )
}

/// A typed extrusion read up to, and not including, mapping its curves.
struct Typed {
    sketch: String,
    entities: Vec<Value>,
    definition: Value,
    start_expression: Option<String>,
    distance_expression: Option<String>,
}

/// A typed dimension: its value in the design's units, and the name and negation of the
/// parameter it is bound to, when the history writes that parameter.
struct Dim {
    value: f64,
    bound: Option<(String, bool)>,
}

fn dimension(ctx: &Context, dimension: Option<&Value>) -> Option<Dim> {
    let dimension = dimension?;
    let payload = dimension.get("value");
    let negated = match dimension.get("kind").and_then(Value::as_str)? {
        "literal" => {
            return payload
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
                .map(|value| Dim { value, bound: None })
        }
        "parameter" => false,
        "negated" => true,
        _ => return None,
    };
    let id = payload?.as_str()?;
    let mut rows = ctx
        .design
        .get("parameters")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| row.get("id").and_then(Value::as_str) == Some(id));
    let row = rows.next()?;
    if rows.next().is_some() {
        return None;
    }
    let value = row
        .pointer("/value/value")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())?;
    let name = row
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| ctx.params.values().any(|written| written == name))
        .map(str::to_owned);
    Some(Dim {
        value: if negated { -value } else { value },
        bound: name.map(|name| (name, negated)),
    })
}

/// The non-construction curves of a sketch, by id.
fn sketch_curves(ctx: &Context, sketch: &str) -> Vec<Value> {
    ctx.arena("sketch_entities")
        .iter()
        .filter(|entity| {
            entity.get("sketch").and_then(Value::as_str) == Some(sketch)
                && entity.get("construction").and_then(Value::as_bool) == Some(false)
                && entity
                    .pointer("/geometry/kind")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| !matches!(kind, "point" | "reference_line"))
        })
        .filter_map(|entity| entity.get("id").cloned())
        .collect()
}

pub(super) fn map(feature: &Value, ctx: &Context) -> Result<Option<Thin>, String> {
    let Some(id) = feature.get("id").and_then(Value::as_str) else {
        return Ok(None);
    };
    let mut records = ctx
        .design
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| f.get("id").and_then(Value::as_str) == Some(id));
    let Some(record) = records.next() else {
        return Ok(None);
    };
    // Readers can supply typed design records beside ordinary model history.
    // Only an explicit thin output needs this bridge; other records leave
    // the model projection's mapping and refusal reason in control.
    if record
        .pointer("/definition/operation/value/output/body/kind")
        .and_then(Value::as_str)
        != Some("thin")
    {
        return Ok(None);
    }
    if records.next().is_some() {
        return Err(refusal("feature identity (duplicate records)"));
    }
    let op = record
        .pointer("/definition/operation")
        .ok_or_else(|| refusal("operation"))?;
    if op.get("kind").and_then(Value::as_str) != Some("extrude") {
        return Err(refusal("operation kind"));
    }
    let design = op.get("value").ok_or_else(|| refusal("operation value"))?;
    let body = design
        .pointer("/output/body")
        .ok_or_else(|| refusal("output body"))?;
    if body.get("kind").and_then(Value::as_str) != Some("thin") {
        return Err(refusal("output body kind"));
    }
    if !crate::VersionGate::ThinExtrude.supported(ctx.target_version) {
        return Err(
            "thin extrudes need SolidCraft 0.44 or newer; kept the final geometry".to_owned(),
        );
    }
    let typed = typed_extrusion(design, ctx)?;
    if body.get("ends").is_some() || body.get("corner_round").is_some() {
        return Err("thin-wall end and corner treatments are not supported yet".to_owned());
    }
    let mapped = ctx
        .sketches
        .get(&typed.sketch)
        .ok_or("the thin extrude sketch is not mapped yet")?;
    let mut curves = Vec::new();
    for entity in &typed.entities {
        let curve = mapped
            .curve(entity.as_str().ok_or_else(|| refusal("profile/curves"))?)
            .ok_or("the thin extrude curve is not mapped yet")?;
        curves.extend(curve.ids());
    }
    if curves.is_empty() {
        return Err("the thin extrude selects no curves".to_owned());
    }
    let thickness = body.get("thickness").ok_or_else(|| refusal("thickness"))?;
    let mm = |value: Option<&Value>, positive: bool| -> Result<String, String> {
        let value = dimension(ctx, value)
            .map(|dim| dim.value)
            .filter(|v| if positive { *v > 0.0 } else { *v >= 0.0 })
            .ok_or("the thin-wall thickness has no supported length")?;
        Ok(format!("{value} mm"))
    };
    let mut thin = json!({"curves":curves});
    let fields = thin.as_object_mut().ok_or_else(|| refusal("output body"))?;
    match thickness.get("kind").and_then(Value::as_str) {
        Some("symmetric") => {
            fields.insert("thickness".into(), json!(mm(thickness.get("value"), true)?));
        }
        Some("one_side") => {
            let side = thickness
                .pointer("/value/side/kind")
                .and_then(Value::as_str)
                .ok_or("the thin-wall side is not resolved")?;
            if !matches!(side, "inside" | "outside") {
                return Err("directional left/right thin walls are not supported yet".to_owned());
            }
            fields.insert("side".into(), json!(side));
            fields.insert(
                "thickness".into(),
                json!(mm(thickness.pointer("/value/value"), true)?),
            );
        }
        Some("offsets") => {
            fields.insert("side".into(), json!("two_sides"));
            fields.insert(
                "thickness".into(),
                json!(mm(thickness.pointer("/value/inside"), false)?),
            );
            fields.insert(
                "thickness2".into(),
                json!(mm(thickness.pointer("/value/outside"), false)?),
            );
        }
        _ => return Err("this thin-wall thickness is not supported yet".to_owned()),
    }
    Ok(Some(Thin {
        sketch: typed.sketch,
        thin,
        definition: typed.definition,
        start_expression: typed.start_expression,
        distance_expression: typed.distance_expression,
    }))
}

/// Reads the typed extrusion's profile, span, direction and Boolean. Each part the typed
/// record states is used as stated; a part that is not supported is refused by name.
fn typed_extrusion(design: &Value, ctx: &Context) -> Result<Typed, String> {
    for field in ["draft", "fit", "outside", "sheet_cut", "loops"] {
        if design.get(field).is_some() {
            return Err(refusal(&format!("options.{field}")));
        }
    }
    // `native_options` holds decoder-side details; no key of it feeds the
    // thin output below, so its content never blocks the mapping.
    if design
        .get("source_settings")
        .and_then(Value::as_object)
        .is_none_or(|v| !v.is_empty())
    {
        return Err(refusal("options.source_settings"));
    }
    if !matches!(
        design.pointer("/origin/kind").and_then(Value::as_str),
        Some("profile_plane")
    ) {
        return Err(refusal("start/origin"));
    }
    if design.pointer("/direction/kind").and_then(Value::as_str) != Some("profile_normal") {
        return Err(refusal("direction kind"));
    }
    let mut reversed = design
        .pointer("/direction/reversed")
        .filter(|r| r.get("kind").and_then(Value::as_str) == Some("literal"))
        .and_then(|r| r.get("value"))
        .and_then(Value::as_bool)
        .ok_or_else(|| refusal("direction reversed"))?;

    // Profile: the sketch curves the picks denote.
    let (sketch, entities) = match typed_profile(design.get("profile")) {
        TypedProfile::Curves(curves) => {
            let mut sketches = BTreeSet::new();
            let mut seen = BTreeSet::new();
            for curve in &curves {
                let name = curve.as_str().ok_or_else(|| refusal("profile/curves"))?;
                let row = ctx
                    .arena("sketch_entities")
                    .iter()
                    .find(|row| row.get("id").and_then(Value::as_str) == Some(name))
                    .ok_or_else(|| refusal("profile/curves"))?;
                sketches.insert(row.get("sketch").and_then(Value::as_str).unwrap_or(""));
                seen.insert(name);
            }
            let mut sketches = sketches.into_iter();
            match (sketches.next(), sketches.next()) {
                (Some(sketch), None) if !sketch.is_empty() && seen.len() == curves.len() => {
                    (sketch.to_owned(), curves)
                }
                _ => return Err(refusal("profile/curves")),
            }
        }
        TypedProfile::Sketch(name) => {
            let curves = sketch_curves(ctx, &name);
            if curves.is_empty() {
                return Err(refusal("profile/curves"));
            }
            (name, curves)
        }
        TypedProfile::Region => return Err(refusal("profile kind (region picks)")),
        TypedProfile::Other => return Err(refusal("profile kind")),
    };

    // Span. Heights are along the typed direction; a start amount is where the span
    // begins behind the profile plane, as in the model-history projection of the same span.
    let span = design.get("span").ok_or_else(|| refusal("span"))?;
    let mut start_amount: Option<Dim> = None;
    let mut distance_expression = None;
    let mut blind = |length: &Dim| -> Value {
        if let Some((name, false)) = &length.bound {
            distance_expression = Some(name.clone());
        }
        json!({"termination":{"kind":"blind","length":length.value}})
    };
    let extent = match span.get("kind").and_then(Value::as_str) {
        Some("symmetric") => {
            let amount = dimension(ctx, span.get("amount"))
                .filter(|d| d.value > 0.0)
                .ok_or_else(|| refusal("span amount"))?;
            let total = match span.get("measure").and_then(Value::as_str) {
                Some("total") => amount.value,
                Some("per_side") if (2.0 * amount.value).is_finite() => 2.0 * amount.value,
                _ => return Err(refusal("span measure")),
            };
            // A per-side amount has no parameter holding the total.
            let total = Dim {
                value: total,
                bound: amount
                    .bound
                    .filter(|_| span.get("measure").and_then(Value::as_str) == Some("total")),
            };
            json!({"kind":"symmetric","side":blind(&total)})
        }
        Some("between") => {
            match span.pointer("/start/kind").and_then(Value::as_str) {
                Some("at_origin") => {}
                Some("amount") => {
                    let amount = dimension(ctx, span.pointer("/start/value"))
                        .filter(|d| d.value != 0.0)
                        .ok_or_else(|| refusal("span start amount"))?;
                    start_amount = Some(amount);
                }
                _ => return Err(refusal("span start")),
            }
            let end = span.get("end").ok_or_else(|| refusal("span end"))?;
            let side = match end.get("kind").and_then(Value::as_str) {
                Some("amount") => {
                    if start_amount.is_some() {
                        return Err(refusal("span start amount with an amount end"));
                    }
                    let length = dimension(ctx, end.get("value"))
                        .filter(|d| d.value != 0.0)
                        .ok_or_else(|| refusal("span end amount"))?;
                    // A negative end runs against the direction.
                    if length.value < 0.0 {
                        reversed = !reversed;
                    }
                    let magnitude = Dim {
                        value: length.value.abs(),
                        bound: length.bound.filter(|_| length.value > 0.0),
                    };
                    blind(&magnitude)
                }
                Some("through_all") => json!({"termination":{"kind":"through_all"}}),
                Some("to_geometry") => json!({"termination":{
                    "kind":"to_face","face":to_geometry_face(end)?}}),
                _ => return Err(refusal("span end kind")),
            };
            json!({"kind":"one_sided","side":side})
        }
        _ => return Err(refusal("span kind")),
    };

    // The start offset along the profile normal: a start amount sits behind the profile
    // plane along the direction.
    let mut start = json!({"kind":"profile_plane"});
    let mut start_expression = None;
    if let Some(amount) = &start_amount {
        let sign = if reversed { 1.0 } else { -1.0 }
            * if amount.bound.as_ref().is_some_and(|b| b.1) {
                -1.0
            } else {
                1.0
            };
        // `value` already carries the negation of a negated parameter.
        let offset = if reversed {
            amount.value
        } else {
            -amount.value
        };
        start = json!({"kind":"offset_profile_plane","offset":offset});
        if let Some((name, _)) = &amount.bound {
            start_expression = Some(if sign > 0.0 {
                name.clone()
            } else {
                format!("-{name}")
            });
        }
    }

    let op = match design.pointer("/output/boolean") {
        Some(b) if b.get("kind").and_then(Value::as_str) == Some("new_body") => "new_body",
        Some(b) if b.get("kind").and_then(Value::as_str) == Some("apply") => {
            if b.get("targets")
                .is_some_and(|t| t.get("kind").and_then(Value::as_str) != Some("all"))
            {
                return Err(refusal("boolean targets"));
            }
            match b.pointer("/op/kind").and_then(Value::as_str) {
                Some("join") => "join",
                Some("cut") => "cut",
                Some("intersect") => "intersect",
                _ => return Err(refusal("boolean")),
            }
        }
        _ => return Err(refusal("boolean")),
    };

    let definition = json!({
        "profile": {"kind":"planar","value":{"kind":"sketch_entities",
            "value":{"sketch":sketch,"entities":entities}}},
        "direction": {"kind": if reversed {"reversed_profile_normal"} else {"profile_normal"}},
        "start": start,
        "extent": extent,
        "op": op,
    });
    Ok(Typed {
        sketch,
        entities,
        definition,
        start_expression,
        distance_expression,
    })
}

/// The one face an up-to-geometry end names, as the face selection the extrude mapper
/// reads for an up-to-face end.
fn to_geometry_face(end: &Value) -> Result<Value, String> {
    if end.get("offset").is_some() {
        return Err(refusal("span end offset"));
    }
    let selection = end
        .get("value")
        .ok_or_else(|| refusal("span end geometry"))?;
    let picks = selection
        .pointer("/picks/value")
        .or_else(|| selection.as_array().map(|_| selection))
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| selection.get("target").map(|_| vec![selection.clone()]))
        .ok_or_else(|| refusal("span end geometry"))?;
    let faces: Option<Vec<&str>> = picks
        .iter()
        .map(|pick| {
            (pick.pointer("/target/kind").and_then(Value::as_str) == Some("face"))
                .then(|| pick.pointer("/target/value").and_then(Value::as_str))
                .flatten()
        })
        .collect();
    match faces.as_deref() {
        Some([face]) => Ok(json!({"kind":"faces","value":[face]})),
        _ => Err(refusal("span end geometry (needs exactly one face pick)")),
    }
}

/// What the typed operation's profile picks, by kind.
enum TypedProfile {
    /// Picks of sketch curves.
    Curves(Vec<Value>),
    /// A pick of a whole sketch.
    Sketch(String),
    /// Picks of closed regions.
    Region,
    Other,
}

fn typed_profile(profile: Option<&Value>) -> TypedProfile {
    let Some(profile) = profile else {
        return TypedProfile::Other;
    };
    let picks = (profile.pointer("/at/kind").and_then(Value::as_str) == Some("input")
        && profile.pointer("/picks/kind").and_then(Value::as_str) == Some("named"))
    .then(|| profile.pointer("/picks/value").and_then(Value::as_array))
    .flatten();
    let Some(picks) = picks else {
        return TypedProfile::Other;
    };
    let target = |pick: &Value, kind: &str| -> Option<Value> {
        (pick.pointer("/target/kind").and_then(Value::as_str) == Some(kind))
            .then(|| pick.pointer("/target/value").cloned())
            .flatten()
    };
    if picks
        .iter()
        .any(|p| p.pointer("/target/kind").and_then(Value::as_str) == Some("sketch_region"))
    {
        return TypedProfile::Region;
    }
    if let [only] = picks.as_slice() {
        if let Some(name) = target(only, "sketch").and_then(|v| v.as_str().map(str::to_owned)) {
            return TypedProfile::Sketch(name);
        }
    }
    let curves: Option<Vec<Value>> = picks.iter().map(|p| target(p, "sketch_entity")).collect();
    curves.map_or(TypedProfile::Other, TypedProfile::Curves)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: &str, construction: bool) -> Value {
        json!({"id":id,"sketch":"synthetic:sketch","construction":construction,
            "geometry":{"kind":"line"}})
    }

    /// A model whose history row says nothing true about the thin feature.
    fn model() -> Value {
        json!({
            "direction":{"kind":"reversed_profile_normal"},
            "start":{"kind":"profile_plane"},
            "extent":{"kind":"one_sided","side":{"termination":{"kind":"blind","length":1}}},
            "op":"new_body",
            "profile":{"kind":"sketch_regions","value":{"sketch":"synthetic:sketch"}},
            "sketch_entities":[line("synthetic:a", false), line("synthetic:b", false),
                line("synthetic:c", false), line("synthetic:x", true)]
        })
    }

    fn curve_picks(ids: &[&str]) -> Value {
        Value::Array(
            ids.iter()
                .map(|id| json!({"target":{"kind":"sketch_entity","value":id}}))
                .collect(),
        )
    }

    /// Three open curves, a start amount bound to a parameter, an end up to a face, a join.
    fn operation() -> Value {
        json!({
            "origin":{"kind":"profile_plane"},
            "direction":{"kind":"profile_normal","reversed":{"kind":"literal","value":false}},
            "span":{"kind":"between",
                "start":{"kind":"amount","value":{"kind":"parameter","value":"synthetic:p"}},
                "end":{"kind":"to_geometry","value":{"at":{"kind":"input"},"picks":{
                    "kind":"named","value":[{"target":{"kind":"face","value":"synthetic:face"}}]}}}},
            "output":{"body":{"kind":"thin","thickness":{"kind":"one_side","value":{
                "side":{"kind":"inside"},"value":{"kind":"literal","value":2}}}},
                "boolean":{"kind":"apply","op":{"kind":"join"},"targets":{"kind":"all"}}},
            "profile":{"at":{"kind":"input"},"picks":{"kind":"named",
                "value":curve_picks(&["synthetic:a","synthetic:b","synthetic:c"])}},
            "native_options":{"Side2WallThickness":1}, "source_settings":{}
        })
    }

    fn design_with(operation: &Value) -> Value {
        json!({
            "parameters":[{"id":"synthetic:p","name":"Offset",
                "value":{"kind":"length","value":3.0}}],
            "features":[{"id":"synthetic:feature",
                "definition":{"operation":{"kind":"extrude","value":operation}}}]
        })
    }

    fn typed(operation: &Value) -> Result<Typed, String> {
        let model = model();
        let design = design_with(operation);
        let mut ctx = Context::new(&model);
        ctx.design = &design;
        ctx.params.insert("model:p".to_owned(), "Offset".to_owned());
        typed_extrusion(operation, &ctx)
    }

    #[test]
    fn other_typed_operations_leave_model_history_in_control() {
        let feature = json!({"id": "synthetic:test:feature#extrude"});
        let model = json!({});
        for operation in [
            json!({"kind":"unresolved", "value":{"family":"extrude"}}),
            json!({"kind":"native", "value":{"kind":"synthetic:extrude"}}),
            json!({"kind":"extrude", "value":{"output":{"body":{"kind":"solid"}}}}),
            json!({"kind":"extrude", "value":{"output":{"body":{"kind":"surface"}}}}),
        ] {
            let design = json!({"features":[{
                "id": feature["id"], "definition":{"operation":operation}
            }]});
            let mut ctx = Context::new(&model);
            ctx.design = &design;
            assert!(map(&feature, &ctx).unwrap().is_none(), "{design}");
        }
    }

    #[test]
    fn three_open_curves_with_a_start_amount_an_end_face_and_a_join_map_from_the_typed_record() {
        // The model row (a region, a new body, a one-unit blind span, reversed) is not read.
        let typed = typed(&operation()).unwrap();
        assert_eq!(typed.sketch, "synthetic:sketch");
        assert_eq!(
            typed.entities,
            [
                json!("synthetic:a"),
                json!("synthetic:b"),
                json!("synthetic:c")
            ]
        );
        assert_eq!(
            typed.definition,
            json!({
                "profile":{"kind":"planar","value":{"kind":"sketch_entities","value":{
                    "sketch":"synthetic:sketch",
                    "entities":["synthetic:a","synthetic:b","synthetic:c"]}}},
                "direction":{"kind":"profile_normal"},
                "start":{"kind":"offset_profile_plane","offset":-3.0},
                "extent":{"kind":"one_sided","side":{"termination":{
                    "kind":"to_face","face":{"kind":"faces","value":["synthetic:face"]}}}},
                "op":"join"
            })
        );
        // The start amount keeps its parameter.
        assert_eq!(typed.start_expression.as_deref(), Some("-Offset"));
        assert_eq!(typed.distance_expression, None);
    }

    #[test]
    fn a_reversed_direction_flips_the_start_offset_and_its_expression() {
        let mut operation = operation();
        operation["direction"]["reversed"]["value"] = json!(true);
        let typed = typed(&operation).unwrap();
        assert_eq!(
            typed.definition["direction"]["kind"],
            "reversed_profile_normal"
        );
        assert_eq!(typed.definition["start"]["offset"], json!(3.0));
        assert_eq!(typed.start_expression.as_deref(), Some("Offset"));
    }

    #[test]
    fn blind_and_through_all_spans_and_every_boolean_map() {
        let mut op = operation();
        op["span"] = json!({"kind":"between","start":{"kind":"at_origin"},
            "end":{"kind":"amount","value":{"kind":"parameter","value":"synthetic:p"}}});
        let typed_blind = typed(&op).unwrap();
        assert_eq!(
            typed_blind.definition["extent"],
            json!({"kind":"one_sided","side":{"termination":{"kind":"blind","length":3.0}}})
        );
        assert_eq!(typed_blind.distance_expression.as_deref(), Some("Offset"));
        op["span"]["end"] = json!({"kind":"through_all"});
        assert_eq!(
            typed(&op).unwrap().definition["extent"]["side"]["termination"]["kind"],
            "through_all"
        );
        op["span"] = json!({"kind":"symmetric","measure":"per_side",
            "amount":{"kind":"literal","value":2.0}});
        assert_eq!(
            typed(&op).unwrap().definition["extent"],
            json!({"kind":"symmetric","side":{"termination":{"kind":"blind","length":4.0}}})
        );
        for (boolean, expected) in [
            (json!({"kind":"new_body"}), "new_body"),
            (
                json!({"kind":"apply","op":{"kind":"cut"},"targets":{"kind":"all"}}),
                "cut",
            ),
            (
                json!({"kind":"apply","op":{"kind":"intersect"}}),
                "intersect",
            ),
        ] {
            op["output"]["boolean"] = boolean;
            assert_eq!(typed(&op).unwrap().definition["op"], expected);
        }
    }

    #[test]
    fn a_whole_sketch_pick_takes_every_drawn_curve() {
        let mut op = operation();
        op["profile"]["picks"]["value"] =
            json!([{"target":{"kind":"sketch","value":"synthetic:sketch"}}]);
        let typed = typed(&op).unwrap();
        assert_eq!(typed.entities.len(), 3, "the construction line is left out");
    }

    #[test]
    fn unsupported_typed_pieces_refuse_by_name() {
        let two_faces = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
            {"target":{"kind":"face","value":"synthetic:f1"}},
            {"target":{"kind":"face","value":"synthetic:f2"}}]}});
        for (pointer, replacement, field) in [
            ("/origin/kind", json!("offset"), "start/origin"),
            ("/direction/kind", json!("vector"), "direction kind"),
            (
                "/direction/reversed",
                json!({"kind":"parameter","value":"p"}),
                "direction reversed",
            ),
            ("/span/end/kind", json!("to_object"), "span end kind"),
            (
                "/span/end/value",
                two_faces,
                "span end geometry (needs exactly one face pick)",
            ),
            ("/span/start/kind", json!("from_face"), "span start"),
            ("/output/boolean/kind", json!("unknown"), "boolean"),
            (
                "/output/boolean/targets",
                json!({"kind":"named"}),
                "boolean targets",
            ),
            ("/profile/picks/value", json!([]), "profile/curves"),
            (
                "/profile/picks/value",
                curve_picks(&["synthetic:missing"]),
                "profile/curves",
            ),
            (
                "/profile/picks/value",
                json!([{"target":{"kind":"sketch_region","value":"r"}}]),
                "profile kind (region picks)",
            ),
            (
                "/source_settings",
                json!({"synthetic":true}),
                "options.source_settings",
            ),
        ] {
            let mut changed = operation();
            *changed.pointer_mut(pointer).unwrap() = replacement;
            let reason = typed(&changed).err().unwrap_or_default();
            assert!(
                reason.contains(&format!(
                    "typed thin extrusion's {field} is not supported yet;"
                )),
                "{pointer}: {reason}"
            );
        }
        // A start amount and an amount end together: the heights are not guessed.
        let mut op = operation();
        op["span"]["end"] = json!({"kind":"amount","value":{"kind":"literal","value":5}});
        let reason = typed(&op).err().unwrap_or_default();
        assert!(
            reason.contains("span start amount with an amount end"),
            "{reason}"
        );
        // Draft is a typed piece with no thin mapping.
        let mut op = operation();
        op["draft"] = json!({});
        assert!(typed(&op)
            .err()
            .unwrap_or_default()
            .contains("options.draft"));
    }

    #[test]
    fn explicit_thin_output_still_checks_its_operation() {
        let feature = json!({"id":"synthetic:test:feature#extrude"});
        let model = json!({});
        let design = json!({"features":[{
            "id":feature["id"], "definition":{"operation":{
                "kind":"unresolved", "value":{"output":{"body":{"kind":"thin"}}}
            }}
        }]});
        let mut ctx = Context::new(&model);
        ctx.design = &design;
        assert!(map(&feature, &ctx)
            .err()
            .unwrap()
            .contains("operation kind is not supported yet"));
    }

    #[test]
    fn pairing_is_by_feature_id_not_position() {
        let model = model();
        let extrude = |id: &str, body: Value| {
            let mut op = operation();
            op["output"]["body"] = body;
            json!({"id":id,"definition":{"operation":{"kind":"extrude","value":op}}})
        };
        let design = json!({"features":[
            extrude("synthetic:solid", json!({"kind":"solid"})),
            {"id":"synthetic:sketch-row","definition":{"operation":{"kind":"sketch"}}},
            extrude("synthetic:thin", json!({"kind":"thin","thickness":{"kind":"symmetric",
                "value":{"kind":"literal","value":2}}})),
        ]});
        let mut ctx = Context::new(&model);
        ctx.design = &design;
        // The non-thin neighbour is left to the model projection.
        assert!(map(&json!({"id":"synthetic:solid"}), &ctx)
            .unwrap()
            .is_none());
        // A row with no typed record is left alone.
        assert!(map(&json!({"id":"synthetic:missing"}), &ctx)
            .unwrap()
            .is_none());
        // The thin feature pairs with its own record; the unmapped sketch is what stops it.
        let reason = map(&json!({"id":"synthetic:thin"}), &ctx).err().unwrap();
        assert!(reason.contains("sketch is not mapped yet"), "{reason}");
    }
}
