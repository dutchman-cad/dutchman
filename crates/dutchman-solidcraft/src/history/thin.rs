//! A typed design-layer thin output paired with its model-history projection.
//! No native-format options cross the writer seam.
use serde_json::{json, Value};

use super::{profile::planar, Context};

pub(super) fn map(
    feature: &Value,
    model: &Value,
    ctx: &Context,
) -> Result<Option<(String, Value)>, String> {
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
    let refusal = |field: &str| {
        format!(
        "the typed extrusion and its model-history projection disagree on {field}; this thin extrude is not supported yet"
    )
    };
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
    for field in ["draft", "fit", "outside", "sheet_cut"] {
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
        model.pointer("/direction/kind").and_then(Value::as_str),
        Some("profile_normal" | "reversed_profile_normal")
    ) {
        return Err("this thin-wall extrusion direction is not supported yet".to_owned());
    }
    let mut bad: Vec<&str> = Vec::new();
    for (field, agrees) in [
        (
            "start/origin",
            design.pointer("/origin/kind").and_then(Value::as_str) == Some("profile_plane")
                && model.pointer("/start/kind").and_then(Value::as_str) == Some("profile_plane"),
        ),
        (
            "direction kind",
            design.pointer("/direction/kind").and_then(Value::as_str) == Some("profile_normal"),
        ),
        (
            "direction reversed",
            design.pointer("/direction/reversed")
                == Some(
                    &json!({"kind":"literal","value":model.pointer("/direction/kind").and_then(Value::as_str)==Some("reversed_profile_normal")}),
                ),
        ),
    ] {
        if !agrees {
            bad.push(field);
        }
    }
    // Both sides normalize to one termination form, so equivalent spans
    // agree and a different one is named.
    let from_model = model_termination(model.get("extent"));
    let from_typed = typed_termination(design.get("span"));
    match (&from_model, &from_typed) {
        (Ok(m), Ok(t)) if m.agrees(t) => {}
        (Err(field), _) | (_, Err(field)) => bad.push(*field),
        _ => bad.push("span/extent"),
    }
    let boolean = match model.get("op").and_then(Value::as_str) {
        Some("new_body") => Some(json!({"kind":"new_body"})),
        Some(op @ ("join" | "cut" | "intersect")) => {
            Some(json!({"kind":"apply","op":{"kind":op},"targets":{"kind":"all"}}))
        }
        _ => None,
    };
    if boolean.is_none() || design.pointer("/output/boolean") != boolean.as_ref() {
        bad.push("boolean");
    }
    let profile = planar(model.get("profile").ok_or_else(|| refusal("profile"))?);
    // A model-history projection can name the whole sketch rather than repeat
    // the typed operation's curve picks. Resolve that representation without
    // inventing wall semantics: thickness and side remain on the typed body.
    let whole = profile.get("kind").and_then(Value::as_str) == Some("sketch");
    let sketch = if whole {
        profile.get("value").and_then(Value::as_str)
    } else {
        profile.pointer("/value/sketch").and_then(Value::as_str)
    }
    .ok_or_else(|| refusal("profile/curves"))?;
    let entities: Vec<Value> = if whole {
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
            .map(|entity| {
                entity
                    .get("id")
                    .cloned()
                    .ok_or_else(|| refusal("profile/curve identity"))
            })
            .collect::<Result<_, _>>()?
    } else if profile.get("kind").and_then(Value::as_str) == Some("sketch_entities") {
        profile
            .pointer("/value/entities")
            .and_then(Value::as_array)
            .ok_or_else(|| refusal("profile/curves"))?
            .clone()
    } else {
        return Err(refusal("profile kind"));
    };
    let picks: Vec<_> = entities
        .iter()
        .map(|e| json!({"target":{"kind":"sketch_entity","value":e}}))
        .collect();
    let named_curves = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":picks}});
    let named_sketch = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch","value":sketch}}]}});
    if design.get("profile") != Some(&named_curves)
        && !(whole && design.get("profile") == Some(&named_sketch))
    {
        bad.push("profile/curves");
    }
    if !bad.is_empty() {
        return Err(refusal(&bad.join(", ")));
    }
    let mapped = ctx
        .sketches
        .get(sketch)
        .ok_or("the thin extrude sketch is not mapped yet")?;
    let mut curves = Vec::new();
    for entity in &entities {
        let curve = mapped
            .curve(entity.as_str().ok_or_else(|| refusal("profile/curves"))?)
            .ok_or("the thin extrude curve is not mapped yet")?;
        curves.extend(curve.ids());
    }
    if curves.is_empty() {
        return Err("the thin extrude selects no curves".to_owned());
    }
    if body.get("ends").is_some() || body.get("corner_round").is_some() {
        return Err("thin-wall end and corner treatments are not supported yet".to_owned());
    }
    let thickness = body.get("thickness").ok_or_else(|| refusal("thickness"))?;
    let mm = |value: Option<&Value>, positive: bool| -> Result<String, String> {
        let value = value
            .filter(|v| v.get("kind").and_then(Value::as_str) == Some("literal"))
            .and_then(|v| v.get("value"))
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && if positive { *v > 0.0 } else { *v >= 0.0 })
            .ok_or("the thin-wall thickness has no supported literal length")?;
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
    Ok(Some((sketch.to_owned(), thin)))
}

/// A span end reduced to what it does to the solid, whichever side described it.
#[derive(Debug, PartialEq)]
enum Termination {
    /// One way from the profile plane, to this distance.
    Blind(f64),
    /// One way from the profile plane, through everything.
    ThroughAll,
    /// Both ways about the profile plane, this far in total.
    Symmetric(f64),
}

impl Termination {
    fn agrees(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Blind(a), Self::Blind(b)) | (Self::Symmetric(a), Self::Symmetric(b)) => {
                (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
            }
            (Self::ThroughAll, Self::ThroughAll) => true,
            _ => false,
        }
    }
}

fn literal_number(value: Option<&Value>) -> Option<f64> {
    let value = value?;
    match value.get("kind").and_then(Value::as_str) {
        Some("literal") => value.get("value")?.as_f64(),
        _ => value.as_f64(),
    }
    .filter(|v| v.is_finite() && *v > 0.0)
}

/// The model-history extent: `one_sided` or `symmetric` over a blind or
/// through-all side, or an equal-length `two_sided` pair (which is symmetric).
fn model_termination(extent: Option<&Value>) -> Result<Termination, &'static str> {
    let extent = extent.ok_or("span/extent")?;
    let end = |side: Option<&Value>| match side
        .and_then(|s| s.pointer("/termination/kind"))
        .and_then(Value::as_str)
    {
        Some("blind") => literal_number(side.and_then(|s| s.pointer("/termination/length")))
            .map(Termination::Blind)
            .ok_or("span/extent length"),
        Some("through_all") => Ok(Termination::ThroughAll),
        Some(_) => Err("span/extent termination kind"),
        None => Err("span/extent termination"),
    };
    match extent.get("kind").and_then(Value::as_str) {
        Some("one_sided") => end(extent.get("side")),
        Some("symmetric") => match end(extent.get("side"))? {
            Termination::Blind(total) => Ok(Termination::Symmetric(total)),
            _ => Err("span/extent symmetric length"),
        },
        Some("two_sided") => match (end(extent.get("first"))?, end(extent.get("second"))?) {
            (Termination::Blind(a), Termination::Blind(b)) if (a - b).abs() <= 1e-9 * a => {
                Ok(Termination::Symmetric(a + b))
            }
            _ => Err("span/extent two-sided lengths"),
        },
        _ => Err("span/extent kind"),
    }
}

/// The typed span: `between` the profile plane and an amount or through-all
/// end, or `symmetric` by a total amount.
fn typed_termination(span: Option<&Value>) -> Result<Termination, &'static str> {
    let span = span.ok_or("span/extent")?;
    match span.get("kind").and_then(Value::as_str) {
        Some("between") => {
            if span.pointer("/start/kind").and_then(Value::as_str) != Some("at_origin") {
                return Err("span/extent start");
            }
            match span.pointer("/end/kind").and_then(Value::as_str) {
                Some("amount") => literal_number(span.pointer("/end/value"))
                    .map(Termination::Blind)
                    .ok_or("span/extent length"),
                Some("through_all") => Ok(Termination::ThroughAll),
                _ => Err("span/extent termination kind"),
            }
        }
        Some("symmetric") => {
            if span.get("measure").and_then(Value::as_str) != Some("total") {
                return Err("span/extent measure");
            }
            literal_number(span.get("amount"))
                .map(Termination::Symmetric)
                .ok_or("span/extent symmetric length")
        }
        _ => Err("span/extent kind"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            assert_eq!(map(&feature, &model, &ctx).unwrap(), None, "{design}");
        }
    }

    #[test]
    fn disagreements_name_the_field() {
        let feature = json!({"id":"synthetic:feature"});
        let model = json!({
            "direction":{"kind":"profile_normal"},
            "start":{"kind":"profile_plane"},
            "extent":{"kind":"one_sided","side":{"termination":{"kind":"blind","length":7}}},
            "op":"new_body",
            "profile":{"kind":"sketch","value":"synthetic:sketch"}
        });
        let operation = json!({
            "origin":{"kind":"profile_plane"},
            "direction":{"kind":"profile_normal","reversed":{"kind":"literal","value":false}},
            "span":{"kind":"between","start":{"kind":"at_origin"},
                "end":{"kind":"amount","value":{"kind":"literal","value":7}}},
            "output":{"body":{"kind":"thin","thickness":{"kind":"one_side","value":{
                "side":{"kind":"inside"},"value":{"kind":"literal","value":2}}}},
                "boolean":{"kind":"new_body"}},
            "profile":{"at":{"kind":"input"},"picks":{"kind":"named","value":[
                {"target":{"kind":"sketch","value":"synthetic:sketch"}}]}},
            "native_options":{}, "source_settings":{}
        });
        for (pointer, replacement, field) in [
            ("/origin/kind", json!("offset"), "start/origin"),
            ("/direction/kind", json!("vector"), "direction kind"),
            (
                "/direction/reversed/value",
                json!(true),
                "direction reversed",
            ),
            ("/span/end/value/value", json!(9), "span/extent"),
            ("/output/boolean/kind", json!("apply"), "boolean"),
            ("/profile/picks/value", json!([]), "profile/curves"),
            (
                "/source_settings",
                json!({"synthetic":true}),
                "options.source_settings",
            ),
        ] {
            let mut changed = operation.clone();
            *changed.pointer_mut(pointer).unwrap() = replacement;
            let design = json!({"features":[{
                "id":"synthetic:feature",
                "definition":{"operation":{"kind":"extrude","value":changed}}
            }]});
            let mut ctx = Context::new(&model);
            ctx.design = &design;
            let reason = map(&feature, &model, &ctx).unwrap_err();
            assert!(
                reason.contains(&format!("disagree on {field};")),
                "{reason}"
            );
        }
    }

    #[test]
    fn unused_native_options_do_not_block_and_used_thin_values_still_do() {
        let feature = json!({"id":"synthetic:feature"});
        let model = json!({
            "direction":{"kind":"profile_normal"},
            "start":{"kind":"profile_plane"},
            "extent":{"kind":"one_sided","side":{"termination":{"kind":"blind","length":7}}},
            "op":"new_body",
            "profile":{"kind":"sketch_entities","value":{"sketch":"synthetic:sketch",
                "entities":["synthetic:curve"]}}
        });
        let operation = |native: Value, span: i64| {
            json!({"features":[{
            "id":"synthetic:feature",
            "definition":{"operation":{"kind":"extrude","value":{
                "origin":{"kind":"profile_plane"},
                "direction":{"kind":"profile_normal","reversed":{"kind":"literal","value":false}},
                "span":{"kind":"between","start":{"kind":"at_origin"},
                    "end":{"kind":"amount","value":{"kind":"literal","value":span}}},
                "output":{"body":{"kind":"thin","thickness":{"kind":"symmetric",
                    "value":{"kind":"literal","value":2}}},
                    "boolean":{"kind":"new_body"}},
                "profile":{"at":{"kind":"input"},"picks":{"kind":"named","value":[
                    {"target":{"kind":"sketch_entity","value":"synthetic:curve"}}]}},
                "native_options": native, "source_settings":{}
            }}}}]})
        };
        let run = |design: &Value| {
            let mut ctx = Context::new(&model);
            ctx.design = design;
            map(&feature, &model, &ctx)
        };
        // Unused native_options keys never reach the refusal for options.
        let design = operation(json!({"synthetic_key":{"a":1}}), 7);
        let outcome = run(&design);
        if let Err(reason) = &outcome {
            assert!(!reason.contains("options.native_options"), "{reason}");
        }
        // A used value still refuses by its field name.
        let design = operation(json!({"synthetic_key":{"a":1}}), 9);
        let reason = run(&design).unwrap_err();
        assert!(reason.contains("disagree on span/extent;"), "{reason}");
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
        assert!(map(&feature, &model, &ctx)
            .unwrap_err()
            .contains("projection disagree"));
    }

    #[test]
    fn equivalent_terminations_agree_and_different_ones_refuse() {
        let blind = |n: f64| json!({"termination":{"kind":"blind","length":n}});
        let through = json!({"termination":{"kind":"through_all"}});
        let amount = |n: f64| json!({"kind":"literal","value":n});
        let agree = |model: Value, typed: Value| {
            model_termination(Some(&model))
                .unwrap()
                .agrees(&typed_termination(Some(&typed)).unwrap())
        };
        let between = |end: Value| json!({"kind":"between","start":{"kind":"at_origin"},"end":end});
        let sym = |n: f64| json!({"kind":"symmetric","amount":amount(n),"measure":"total"});
        // One-sided blind and through-all.
        assert!(agree(
            json!({"kind":"one_sided","side":blind(7.0)}),
            between(json!({"kind":"amount","value":amount(7.0)}))
        ));
        assert!(agree(
            json!({"kind":"one_sided","side":through}),
            between(json!({"kind":"through_all"}))
        ));
        // Symmetric, and an equal two-sided pair, both mean 8 in total.
        assert!(agree(
            json!({"kind":"symmetric","side":blind(8.0)}),
            sym(8.0)
        ));
        assert!(agree(
            json!({"kind":"two_sided","first":blind(4.0),"second":blind(4.0)}),
            sym(8.0)
        ));
        // Different terminations do not agree.
        assert!(!agree(
            json!({"kind":"one_sided","side":blind(7.0)}),
            between(json!({"kind":"through_all"}))
        ));
        assert!(!agree(
            json!({"kind":"one_sided","side":blind(8.0)}),
            sym(8.0)
        ));
        assert!(!agree(
            json!({"kind":"two_sided","first":blind(3.0),"second":blind(5.0)}),
            sym(8.0)
        ));
        // Unreadable forms name their field.
        let other = json!({"kind":"one_sided","side":{"termination":{"kind":"to_object"}}});
        assert_eq!(
            model_termination(Some(&other)),
            Err("span/extent termination kind")
        );
        let mut each = sym(4.0);
        each["measure"] = json!("each_side");
        assert_eq!(typed_termination(Some(&each)), Err("span/extent measure"));
    }

    #[test]
    fn every_disagreeing_field_is_reported_together() {
        let feature = json!({"id":"synthetic:feature"});
        let model = json!({
            "direction":{"kind":"profile_normal"},
            "start":{"kind":"profile_plane"},
            "extent":{"kind":"symmetric","side":{"termination":{"kind":"blind","length":8}}},
            "op":"new_body",
            "profile":{"kind":"sketch","value":"synthetic:sketch"}
        });
        let design = json!({"features":[{
        "id":"synthetic:feature",
        "definition":{"operation":{"kind":"extrude","value":{
            "origin":{"kind":"offset"},
            "direction":{"kind":"profile_normal","reversed":{"kind":"literal","value":false}},
            "span":{"kind":"between","start":{"kind":"at_origin"},
                "end":{"kind":"amount","value":{"kind":"literal","value":8}}},
            "output":{"body":{"kind":"thin","thickness":{"kind":"symmetric",
                "value":{"kind":"literal","value":2}}},
                "boolean":{"kind":"apply"}},
            "profile":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch","value":"synthetic:other"}}]}},
            "source_settings":{}
        }}}}]});
        let mut ctx = Context::new(&model);
        ctx.design = &design;
        let reason = map(&feature, &model, &ctx).unwrap_err();
        assert!(
            reason.contains("disagree on start/origin, span/extent, boolean, profile/curves;"),
            "{reason}"
        );
    }
}
