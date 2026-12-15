//! Sweeps, as SolidCraft sweep features.
//!
//! A solid or surface sweep of one sketch profile along planar sketch curves maps with
//! rotation-minimizing, fixed or fixed-binormal orientation, optional twist and end scale,
//! or one guide rail. A whole-sketch path or rail maps when it has one curve. Taper, explicit
//! corner transitions, several sections, partial paths, tangent extension, simplification
//! and other orientation or profile interpolation laws are not mapped.

use serde_json::{json, Map, Value};

use super::extrude::{body_names, operation};
use super::profile::profile;
use super::sketch::number;
use super::{name, Context};

/// How far from the whole path (as a fraction of it) a sweep's extent may be and still be it.
const WHOLE: f64 = 1e-9;

/// Maps a sweep feature whose operation is `definition`.
pub(crate) fn map(feature: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    let shape = definition.get("shape").unwrap_or(&Value::Null);
    let surface = match shape.get("kind").and_then(Value::as_str) {
        Some("solid") => false,
        Some("surface") => true,
        _ => return Err("its swept shape is not resolved".to_owned()),
    };
    if shape
        .get("sections")
        .and_then(Value::as_array)
        .is_some_and(|sections| !sections.is_empty())
    {
        return Err("sweeps through several sections are not mapped yet".to_owned());
    }
    let section = shape.get("section").unwrap_or(&Value::Null);
    match section.get("kind").and_then(Value::as_str) {
        Some("profile") => {}
        Some("generated") => {
            return Err("sweeps with generated circular sections are not mapped yet".to_owned())
        }
        _ => return Err("its sweep section is not resolved".to_owned()),
    }
    if definition.get("path_tangent").and_then(Value::as_bool) == Some(true) {
        return Err(
            "sweeps that extend the path through tangent-connected edges are not mapped yet"
                .to_owned(),
        );
    }
    if definition.get("linearize").and_then(Value::as_bool) == Some(true) {
        return Err(
            "sweeps that simplify linear edges and planar faces are not mapped yet".to_owned(),
        );
    }
    let (sketch_id, profiles) = profile(section.get("value"), ctx)?;
    let sketch = ctx
        .sketches
        .get(&sketch_id)
        .ok_or("its sketch is not an earlier mapped sketch")?
        .feature;

    let topological =
        definition.pointer("/path/kind").and_then(Value::as_str) == Some("historical_edges");
    let (path_sketch, path, edges) = if topological {
        if !crate::VersionGate::TopologicalEdges.supported(ctx.target_version) {
            return Err("sweep paths of input edges need SolidCraft 0.44 or newer; choose a newer target to keep this feature editable".to_owned());
        }
        let selection = definition.get("path").ok_or("it has no path")?;
        let (inputs, points) = super::blend::historical(feature, selection, ctx)?;
        super::blend::connected(&inputs)?;
        if let Some((sketch, path)) = super::edge_path::sketch(feature, selection, &inputs, ctx)? {
            (Some(sketch), path, None)
        } else {
            (None, Vec::new(), Some((inputs, points)))
        }
    } else {
        let (sketch, path) = curves(definition.get("path"), ctx, "path")?;
        (Some(sketch), path, None)
    };
    whole(definition.get("path_extent"), "path")?;

    let mut extra = Map::new();
    match definition
        .pointer("/orientation/kind")
        .and_then(Value::as_str)
    {
        None | Some("corrected_frenet") => {}
        Some("fixed") => {
            extra.insert("orientation".to_owned(), json!("parallel"));
        }
        Some("binormal") => {
            let direction = definition.pointer("/orientation/direction");
            let coordinates = ["x", "y", "z"]
                .map(|axis| number(direction.and_then(|direction| direction.get(axis))));
            let [Some(x), Some(y), Some(z)] = coordinates else {
                return Err("its sweep binormal direction is not resolved".to_owned());
            };
            extra.insert("orientation".to_owned(), json!({"direction": [x, y, z]}));
        }
        Some("auxiliary") => {
            return Err("sweeps oriented by an auxiliary path are not mapped yet".to_owned())
        }
        Some("guide_surface") => {
            return Err("sweeps oriented by guide faces are not mapped yet".to_owned())
        }
        Some(other) => {
            return Err(format!(
                "sweeps oriented by {} are not mapped yet",
                other.replace('_', " ")
            ))
        }
    }
    match definition.get("transition").and_then(Value::as_str) {
        None | Some("transformed") => {}
        Some(transition) => {
            return Err(format!(
                "sweeps with {} corner transitions are not mapped yet",
                transition.trim_end_matches("_corner").replace('_', " ")
            ))
        }
    }
    match definition.get("transformation").and_then(Value::as_str) {
        None | Some("constant") => {}
        Some(transformation) => {
            let law = match transformation {
                "multi_section" => "multiple",
                "s_shape" => "S-shaped",
                "interpolation" => "native smooth",
                other => other,
            };
            return Err(format!(
                "sweeps with {law} section interpolation are not mapped yet"
            ));
        }
    }
    if number(definition.get("taper")).is_some_and(|taper| taper != 0.0) {
        return Err("tapered sweeps are not mapped yet".to_owned());
    }
    if let Some(scale) = number(definition.get("scale")).filter(|scale| *scale != 1.0) {
        if !(0.01..=100.0).contains(&scale) {
            return Err("sweep end scales outside 0.01 to 100 are not mapped yet".to_owned());
        }
        extra.insert("scale".to_owned(), json!(scale.to_string()));
    }
    if let Some(twist) = number(definition.get("twist")).filter(|twist| *twist != 0.0) {
        if twist.abs() > 4.0 * std::f64::consts::TAU {
            return Err("sweep twists beyond four turns are not mapped yet".to_owned());
        }
        extra.insert(
            "twist".to_owned(),
            json!(format!("{} deg", twist.to_degrees())),
        );
    }
    if let Some(rail) = definition.get("guide_rail").filter(|rail| !rail.is_null()) {
        if ["orientation", "twist", "scale"]
            .iter()
            .any(|key| extra.contains_key(*key))
        {
            return Err(
                "sweeps combining a guide rail with orientation, twist, or scale are not mapped yet"
                    .to_owned(),
            );
        }
        let (rail_sketch, rail_curves) = curves(rail.get("path"), ctx, "guide rail")?;
        whole(rail.get("extent"), "guide rail")?;
        extra.insert(
            "rails".to_owned(),
            json!([{"sketch": rail_sketch, "curves": rail_curves}]),
        );
    }
    let operation = if surface {
        "new_body"
    } else {
        operation(shape.get("op"))?
    };
    if let Some(selection) = definition.get("targets") {
        if surface || !crate::VersionGate::ScopedBodies.supported(ctx.target_version) {
            return Err("its sweep targets are not supported yet".into());
        }
        extra.insert(
            "targets".into(),
            json!(super::modify::body_names(feature, selection, ctx)?),
        );
    }
    let body_names = body_names(feature, ctx, operation);

    ctx.topological_replay_required |= topological;
    let id = ctx.id();
    ctx.builds = true;
    let mut out = json!({
        "id": id,
        "name": name(feature).map(str::to_owned).unwrap_or_else(|| format!("Sweep{id}")),
        "type": if surface { "surface_sweep" } else { "sweep" },
        "suppressed": false,
        "sketch": sketch,
        "profiles": profiles,
        "operation": operation,
    });
    if let Some(fields) = out.as_object_mut() {
        if let Some((inputs, points)) = edges {
            // Body-edge paths leave the sketch-path fields empty in the saved feature.
            fields.insert("path_sketch".to_owned(), json!(0));
            fields.insert("path".to_owned(), json!([]));
            fields.insert("path_edges".to_owned(), json!(points));
            ctx.blends.push(super::blend::Pending {
                feature: 0,
                outcome: 0,
                subject: String::new(),
                edges: inputs,
                angle_chamfer: false,
                curvature: false,
                square_faces: false,
                unequal: None,
                face: None,
                extra: None,
                trimmed: false,
                path: true,
            });
        } else {
            fields.insert("path_sketch".to_owned(), json!(path_sketch));
            fields.insert("path".to_owned(), json!(path));
        }
        if surface {
            fields.remove("operation");
        }
        fields.extend(extra);
        if let Some(names) = body_names {
            fields.insert("body_names".to_owned(), json!(names));
        }
    }
    Ok(out)
}

/// The SolidCraft sketch feature and curve ids a path of sketch curves uses; `what` names it
/// in the reason when it cannot be mapped.
pub(super) fn curves(
    path: Option<&Value>,
    ctx: &Context,
    what: &str,
) -> Result<(u64, Vec<String>), String> {
    let path = path.ok_or_else(|| format!("it has no {what}"))?;
    // A whole sketch with one non-construction curve has an unambiguous path. For
    // several curves, the sketch's entity table does not establish traversal order.
    if path.get("kind").and_then(Value::as_str) == Some("sketch") {
        let sketch = path
            .get("value")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("its {what} sketch is not resolved"))?;
        let mapped = ctx
            .sketches
            .get(sketch)
            .ok_or_else(|| format!("its {what} sketch is not an earlier mapped sketch"))?;
        let mut entities = ctx.arena("sketch_entities").iter().filter(|entity| {
            entity.get("sketch").and_then(Value::as_str) == Some(sketch)
                && entity.get("construction").and_then(Value::as_bool) != Some(true)
                && entity.pointer("/geometry/kind").and_then(Value::as_str) != Some("point")
        });
        let entity = entities
            .next()
            .ok_or_else(|| format!("its {what} sketch has no path curves"))?;
        if entities.next().is_some() {
            return Err(format!(
                "a whole-sketch {what} with several curves has no resolved traversal order"
            ));
        }
        let curve = entity
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| mapped.curve(id))
            .ok_or_else(|| format!("its {what} uses a curve the sketch does not carry"))?;
        return Ok((mapped.feature, curve.ids()));
    }
    match path.get("kind").and_then(Value::as_str) {
        Some("sketch_curves") => {}
        Some("spatial_sketch_curves") => return spatial_curves(path.get("value"), ctx, what),
        Some("spatial_sketch_selection") => {
            return Err(format!(
                "a {what} in a 3D sketch given by native selection records is not mapped yet"
            ))
        }
        Some("unresolved") => return Err(format!("its {what} is not resolved")),
        Some("native") => {
            return Err(format!(
                "a {what} given by a native reference is not mapped yet"
            ))
        }
        Some("edges" | "historical_edges") => {
            return Err(format!("a {what} of topological edges is not mapped yet"))
        }
        Some("curves") => {
            return Err(format!(
                "a {what} of geometric curves outside a sketch is not mapped yet"
            ))
        }
        _ => return Err(format!("its {what} is not a set of sketch curves")),
    }
    let value = path.get("value").unwrap_or(&Value::Null);
    let sketch = value
        .get("sketch")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("its {what} is malformed"))?;
    let mapped = ctx
        .sketches
        .get(sketch)
        .ok_or_else(|| format!("its {what} sketch is not an earlier mapped sketch"))?;
    let ids = value
        .get("curves")
        .and_then(Value::as_array)
        .filter(|curves| !curves.is_empty())
        .ok_or_else(|| format!("its {what} is malformed"))?
        .iter()
        .map(|entity| {
            entity
                .as_str()
                .and_then(|entity| mapped.curve(entity))
                .map(|curve| curve.ids())
                .ok_or_else(|| format!("its {what} uses a curve the sketch does not carry"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((mapped.feature, ids.into_iter().flatten().collect()))
}

/// The SolidCraft sketch feature and wire ids of curves picked in a 3D sketch.
fn spatial_curves(
    value: Option<&Value>,
    ctx: &Context,
    what: &str,
) -> Result<(u64, Vec<String>), String> {
    let value = value.unwrap_or(&Value::Null);
    let sketch = value
        .get("sketch")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("its {what} is malformed"))?;
    let mapped = ctx
        .spatial
        .get(sketch)
        .ok_or_else(|| format!("its {what} sketch is not an earlier mapped 3D sketch"))?;
    let mut ids = Vec::new();
    for entity in value
        .get("curves")
        .and_then(Value::as_array)
        .filter(|curves| !curves.is_empty())
        .ok_or_else(|| format!("its {what} is malformed"))?
    {
        let wires = entity
            .as_str()
            .and_then(|entity| mapped.wires.get(entity))
            .ok_or_else(|| format!("its {what} uses a curve the 3D sketch does not carry"))?;
        ids.extend(wires.iter().cloned());
    }
    Ok((mapped.feature, ids))
}

/// Refuses an extent that is not the whole of a path or rail.
fn whole(extent: Option<&Value>, what: &str) -> Result<(), String> {
    let Some(extent) = extent.filter(|extent| !extent.is_null()) else {
        return Ok(());
    };
    let along = number(extent.get("along_fraction")).unwrap_or(1.0);
    let against = number(extent.get("against_fraction")).unwrap_or(0.0);
    if (along - 1.0).abs() > WHOLE || against.abs() > WHOLE {
        return Err(format!(
            "sweeps along part of their {what} are not mapped yet"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod design_port_tests {
    use super::*;
    use crate::history::sketch::{Curve, Mapped, Shape};
    use dutchman_core::design_history::design_port::{read_sweeps, ReadView, Source};
    use std::collections::BTreeMap;

    fn selection() -> Value {
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
            {"target":{"kind":"sketch","value":"test:model:sketch#s"}}]}})
    }

    fn context(model: &Value) -> Context<'_> {
        let mut ctx = Context::testing(model);
        ctx.sketches.insert(
            "test:model:sketch#s".into(),
            Mapped {
                feature: 1,
                normal: [0.0, 0.0, 1.0],
                origin: [0.0; 3],
                x_dir: [1.0, 0.0, 0.0],
                y_dir: [0.0, 1.0, 0.0],
                points: vec![("center".into(), [0.0, 0.0])],
                point_displacement: 0.0,
                shapes: BTreeMap::from([(
                    "e".into(),
                    Shape::Curve(Curve {
                        pieces: vec![],
                        index: 0,
                        id: "circle".into(),
                        kind: "circle",
                        start: None,
                        end: None,
                        center: Some(0),
                    }),
                )]),
            },
        );
        ctx
    }

    #[test]
    fn design_sweep_operands_keep_complete_mapped_rows_and_named_refusals() {
        let model = json!({"sketches":[{"id":"test:model:sketch#s","profiles":[]}],"sketch_entities":[{
            "id":"e","sketch":"test:model:sketch#s","construction":false,"geometry":{"kind":"circle",
                "center":{"x":0.0,"y":0.0},"radius":2.0}}]});
        for variant in [
            "solid",
            "cut_target",
            "join_target",
            "all_targets",
            "surface",
            "fixed",
            "minimum_twist",
            "binormal",
            "scale",
            "twist",
            "partial",
            "taper",
            "rail",
            "generated",
            "transition",
        ] {
            let feature = json!({"id":"sw","name":"Sweep","suppressed":false});
            let mut section = selection();
            section["kind"] = json!("profile");
            let mut op = json!({"section":section,"path":selection(),"controls":{},"guides":[],
                "limits":{},"output":{"body":{"kind":"solid"},"boolean":{"kind":"new_body"}},
                "native_options":{},"source_settings":{}});
            let mut legacy = json!({"kind":"sweep","shape":{"kind":"solid","section":{
                "kind":"profile","value":{"kind":"planar","value":{"kind":"sketch","value":"test:model:sketch#s"}}},
                "op":"new_body"},"path":{"kind":"sketch","value":"test:model:sketch#s"}});
            match variant {
                "cut_target" | "join_target" | "all_targets" => {
                    let operation = if variant == "join_target" {
                        "join"
                    } else {
                        "cut"
                    };
                    let targets = if variant == "all_targets" {
                        json!({"kind":"all"})
                    } else {
                        json!({"kind":"selected","at":{"kind":"input"},"picks":{"kind":"named","value":[
                            {"target":{"kind":"body","value":"body-a"}}]}})
                    };
                    op["output"]["boolean"] =
                        json!({"kind":"apply","op":{"kind":operation},"targets":targets});
                    legacy["shape"]["op"] = json!(operation);
                    if variant != "all_targets" {
                        legacy["targets"] = json!({"kind":"bodies","value":["body-a"]});
                    }
                }

                "surface" => {
                    op["output"]["body"]["kind"] = json!("sheet");
                    legacy["shape"]["kind"] = json!("surface");
                }
                "fixed" => {
                    op["controls"]["orientation"] = json!({"kind":"fixed"});
                    legacy["orientation"] = json!({"kind":"fixed"});
                }
                "twist" => {
                    op["controls"]["twist"] =
                        json!({"kind":"angle","value":{"kind":"literal","value":0.25}});
                    legacy["twist"] = json!(0.25);
                }
                "minimum_twist" => {
                    op["controls"]["orientation"] = json!({"kind":"minimum_twist"});
                    legacy["orientation"] = json!({"kind":"corrected_frenet"});
                }
                "binormal" => {
                    op["controls"]["orientation"] = json!({"kind":"direction","value":{
                        "inputs":[],"after":[],"resolved_in":{},"resolved":{"x":0.0,"y":0.0,"z":1.0}}});
                    legacy["orientation"] =
                        json!({"kind":"binormal","direction":{"x":0.0,"y":0.0,"z":1.0}});
                }
                "scale" => {
                    op["controls"]["scaling"] = json!({"kind":"law","value":{"kind":"linear","value":{
                        "start":{"kind":"literal","value":1.0},"end":{"kind":"literal","value":2.0}}}});
                    legacy["scale"] = json!(2.0);
                }
                "taper" => {
                    op["controls"]["scaling"] =
                        json!({"kind":"taper","value":{"kind":"literal","value":0.25}});
                    legacy["taper"] = json!(0.25);
                }
                "partial" => {
                    op["extent"] = json!({"along":{"kind":"literal","value":0.5}});
                    legacy["path_extent"] = json!({"along_fraction":0.5});
                }
                "rail" => {
                    op["guides"] = json!([{"path":selection()}]);
                    legacy["guide_rail"] =
                        json!({"path":{"kind":"sketch","value":"test:model:sketch#s"}});
                }
                "generated" => {
                    op["section"] = json!({"kind":"generated","shape":{"kind":"circle","value":{"diameter":{"kind":"literal","value":4.0}}}});
                    legacy["shape"]["section"] = json!({"kind":"generated"});
                }
                "transition" => {
                    op["transition"] = json!({"kind":"round"});
                    legacy["transition"] = json!("round_corner");
                }
                _ => {}
            }
            let position = |side| json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":"sw"}}});
            let delta = json!({"records":{},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
            let mut source = feature.clone();
            source["definition"] = json!({"operation":{"kind":"sweep","value":op}});
            let design = json!({"scopes":[{"definition":"part","roots":["t"]}],
                "containers":[{"kind":"ordered","value":{"id":"t","members":[
                    {"kind":"feature","value":"sk"},{"kind":"feature","value":"sw"}]}}],
                "features":[source,{"id":"sk"}],"sketches":[{"id":"test:model:sketch#s","owner":"sk"}],
                "evaluations":[
                    {"id":"in","scope":"part","status":"current","of":position("before"),"content":{"base":{"kind":"empty"},"delta":delta}},
                    {"id":"out","scope":"part","status":"current","of":position("after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":delta}}]});
            for has_legacy in [true, false] {
                let mut doc = json!({"design":design});
                if has_legacy {
                    doc["model"] = model.clone();
                }
                let rows = read_sweeps(&ReadView::from_test_document(doc), "part", |_| vec![]);
                assert_eq!(
                    rows.source,
                    Source::Design,
                    "{variant}: {:?}",
                    rows.fallback
                );
                let mut before = context(&model);
                let mut after = context(&model);
                for ctx in [&mut before, &mut after] {
                    ctx.named_bodies.extend([
                        ("body-a".into(), "Body A".into()),
                        ("body-b".into(), "Body B".into()),
                    ]);
                }
                let expected = map(&feature, &legacy, &mut before);
                if matches!(variant, "partial" | "taper" | "generated" | "transition") {
                    assert!(expected.is_err(), "{variant}");
                } else {
                    assert!(expected.is_ok(), "{variant}: {expected:?}");
                }
                let actual = map(&rows.rows[0].feature, &rows.rows[0].operation, &mut after);
                assert_eq!(actual, expected, "{variant}");
                if matches!(variant, "cut_target" | "join_target") {
                    assert_eq!(actual.as_ref().unwrap()["targets"], json!(["Body A"]));
                }
                assert_eq!(after.builds, before.builds);
                assert_eq!(
                    after.topological_replay_required,
                    before.topological_replay_required
                );
            }
        }
    }
}
