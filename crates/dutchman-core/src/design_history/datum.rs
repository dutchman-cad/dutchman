//! Internal datum transaction. Stored resolved values are authoritative.
//! Without one, only explicit local-frame inputs are evaluated.
use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::json::{kind, payload, text};
use crate::input_edges::stored_state::{self, Request};
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};

const MAX_VALUES: usize = 100_000;

#[derive(Debug, PartialEq, Clone)]
pub struct Datum {
    /// Keep the complete source row for identity, options and provenance proofs.
    pub feature: Value,
    pub element: String,
    pub resolved: Vec<Value>,
}

/// Read all datum rows in timeline order, or keep the entire legacy scope.
/// The caller supplies legacy rows so a failed prefix cannot alter refusals.
pub fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<Datum>,
) -> ScopeRead<Datum, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != Source::Design {
            return Err(format!(
                "datum timeline is not complete: {:?}",
                timeline.fallback
            ));
        }
        let mut features = BTreeMap::new();
        for feature in scope.design.rows("features") {
            let id = text(feature, "id").ok_or("a datum feature has no id")?;
            if features.insert(id, feature).is_some() {
                return Err("a datum feature id is repeated".into());
            }
        }
        let mut rows = Vec::new();
        let mut requests = Vec::new();
        for id in timeline.rows.iter().flat_map(|row| &row.members) {
            let feature = features
                .get(id.as_str())
                .ok_or("a datum feature is missing")?;
            let operation = feature
                .pointer("/definition/operation")
                .ok_or("a datum operation is missing")?;
            if kind(operation) != Some("datum") {
                // An unresolved operation may hide a datum. Do not silently skip it.
                if matches!(kind(operation), Some("unresolved" | "native")) {
                    return Err("its datum plane is not supported yet".into());
                }
                continue;
            }
            let datum = row(feature)?;
            requests.push(Request {
                feature: id.clone(),
                input: position(id, "before"),
                result: position(id, "after"),
            });
            rows.push(datum);
        }
        if !requests.is_empty() {
            let states = stored_state::read(view, definition, None, &requests, Vec::new);
            if states.source != Source::Design {
                return Err(format!(
                    "datum state is not complete: {:?}",
                    states.fallback
                ));
            }
        }
        Ok(rows)
    })
}

/// Reads one datum feature completely from its own record: its typed operation, no overrides,
/// and every construction resolved or fully specified by explicit frame inputs.
/// It states nothing about the stored states around the
/// feature, which [`read`] checks on top.
pub(super) fn row(feature: &Value) -> Result<Datum, String> {
    let operation = feature
        .pointer("/definition/operation")
        .ok_or("a datum operation is missing")?;
    bounded(feature)?;
    let typed: cadmpeg_ir::design::ops::datum::Datum =
        serde_json::from_value(payload(operation).clone())
            .map_err(|error| format!("the datum is not completely readable: {error}"))?;
    let _ = typed;
    if feature.get("unstated").is_some()
        || feature.get("placement").is_some()
        || feature.get("driven_by").is_some()
        || feature.pointer("/definition/assembly").is_some()
    {
        return Err("datum overrides are not supported yet".into());
    }
    let datum = payload(operation);
    if datum.get("link").is_some()
        || datum
            .get("native_options")
            .and_then(Value::as_object)
            .is_none_or(|v| !v.is_empty())
    {
        return Err("datum links or native options are not supported yet".into());
    }
    let element = datum.get("element").ok_or("a datum element is missing")?;
    let name = kind(element).ok_or("a datum kind is missing")?;
    let constructions: Vec<&Value> = if name == "points" {
        payload(element)
            .as_array()
            .filter(|v| !v.is_empty())
            .ok_or("its datum points are not resolved")?
            .iter()
            .collect()
    } else {
        vec![payload(element)]
    };
    let mut resolved = Vec::new();
    for construction in constructions {
        if construction
            .get("resolved_in")
            .and_then(Value::as_object)
            .is_none_or(|v| !v.is_empty())
        {
            return Err("datum configurations are not supported yet".into());
        }
        resolved.push(
            construction
                .get("resolved")
                .filter(|v| !v.is_null())
                .cloned()
                .or_else(|| {
                    if name == "plane" {
                        super::plane::resolve(construction)
                    } else {
                        None
                    }
                })
                .ok_or("its plane origin is not resolved")?,
        );
    }
    Ok(Datum {
        feature: feature.clone(),
        element: name.to_owned(),
        resolved,
    })
}

/// The model-history operation of a datum feature: a plane, an axis or a point, as the
/// model layer states them, from what the design resolved. The construction that placed it
/// is not carried; the mapper reads the resolved placement.
pub(super) fn project(feature: &Value) -> Result<Value, String> {
    let datum = row(feature)?;
    let first = datum.resolved.first().unwrap_or(&Value::Null);
    match datum.element.as_str() {
        "plane" => Ok(json!({"kind": "datum_plane", "value": {"frame": {
            "origin": placed(first, "origin", "plane origin")?,
            "normal": placed(first, "normal", "plane normal")?,
            "u_axis": placed(first, "x_axis", "plane axis")?,
        }}})),
        // The model layer nests the axis under `axis` (`FeatureOperation::DatumAxis { axis }`).
        "axis" => Ok(json!({"kind": "datum_axis", "value": {"axis": {
            "origin": placed(first, "origin", "axis origin")?,
            "direction": placed(first, "direction", "axis direction")?,
            "inputs": [], "native_options": {}, "source_settings": {},
        }}})),
        "points" if datum.resolved.len() == 1 => Ok(json!({"kind": "datum_point", "value": {
            "position": point(first, "point")?,
        }})),
        "points" => Err("a datum of several points is not projected yet".to_owned()),
        other => Err(format!("a datum {other} is not projected yet")),
    }
}

/// A resolved coordinate triple as a model-history point or vector.
fn point(value: &Value, what: &str) -> Result<Value, String> {
    super::json::vector(value)
        .map(super::json::xyz)
        .ok_or_else(|| format!("its datum {what} is not resolved"))
}

fn placed(resolved: &Value, key: &str, what: &str) -> Result<Value, String> {
    point(resolved.get(key).unwrap_or(&Value::Null), what)
}

fn position(id: &str, side: &str) -> Value {
    json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}})
}

fn bounded(value: &Value) -> Result<(), String> {
    let mut pending = vec![(value, 0usize)];
    let mut remaining = MAX_VALUES;
    while let Some((value, depth)) = pending.pop() {
        remaining = remaining.checked_sub(1).ok_or("too many datum values")?;
        if depth > 64 {
            return Err("datum construction exceeds the depth cap".into());
        }
        match value {
            Value::Array(values) => {
                if values.len() > remaining {
                    return Err("too many datum values".into());
                }
                pending.extend(values.iter().map(|v| (v, depth + 1)));
            }
            Value::Object(values) => {
                if values.len() > remaining {
                    return Err("too many datum values".into());
                }
                pending.extend(values.values().map(|v| (v, depth + 1)));
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document() -> Value {
        let construction = json!({"inputs":[],"after":[],"resolved_in":{},"resolved":{
            "origin":{"x":0.0,"y":0.0,"z":4.0},"normal":{"x":0.0,"y":0.0,"z":1.0},
            "x_axis":{"x":1.0,"y":0.0,"z":0.0}}});
        let delta = json!({"records":{},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
        json!({"design":{
            "scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[{"kind":"feature","value":"p"}]}}],
            "features":[{"id":"p","name":"Offset","definition":{"operation":{"kind":"datum","value":{
                "element":{"kind":"plane","value":construction},"native_options":{},"source_settings":{}}}}}],
            "evaluations":[
                {"id":"in","scope":"part","status":"current","of":position("p","before"),"content":{"base":{"kind":"empty"},"delta":delta}},
                {"id":"out","scope":"part","status":"current","of":position("p","after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":delta}}]}})
    }

    #[test]
    fn design_only_plane_keeps_complete_source_row_and_resolved_frame() {
        let wire = document();
        let view = ReadView::from_test_document(wire.clone());
        let result = read(&view, "part", |_| vec![]);
        assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
        assert_eq!(result.rows[0].feature, wire["design"]["features"][0]);
        assert_eq!(result.rows[0].resolved[0]["origin"]["z"], 4.0);
    }

    #[test]
    fn axes_points_and_assembly_frames_keep_resolved_values() {
        let point = json!({"x":2.0,"y":3.0,"z":5.0});
        for (element, resolved) in [
            ("points", point.clone()),
            (
                "axis",
                json!({"origin":point,"direction":{"x":0.0,"y":0.0,"z":1.0}}),
            ),
            (
                "frame",
                json!({"origin":point,"x_axis":{"x":1.0,"y":0.0,"z":0.0},
                "y_axis":{"x":0.0,"y":1.0,"z":0.0},"z_axis":{"x":0.0,"y":0.0,"z":1.0}}),
            ),
        ] {
            let mut wire = document();
            let construction = json!({"inputs":[],"after":[],"resolved_in":{},"resolved":resolved});
            wire["design"]["features"][0]["definition"]["operation"]["value"]["element"] = json!({"kind":element,"value":if element == "points" {json!([construction])} else {construction}});
            let view = ReadView::from_test_document(wire);
            let result = read(&view, "part", |_| vec![]);
            assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
            assert_eq!(result.rows[0].resolved, vec![resolved]);
        }
    }

    #[test]
    fn incomplete_scope_keeps_legacy_rows_and_reason() {
        for mutation in ["missing", "stale", "duplicate", "unresolved"] {
            let mut wire = document();
            match mutation {
                "missing" => wire["design"]["evaluations"] = json!([]),
                "stale" => wire["design"]["evaluations"][0]["status"] = json!("stale"),
                "duplicate" => {
                    let row = wire["design"]["features"][0].clone();
                    wire["design"]["features"].as_array_mut().unwrap().push(row);
                }
                _ => {
                    wire["design"]["features"][0]["definition"]["operation"]["kind"] =
                        json!("unresolved");
                }
            }
            let baseline = vec![Datum {
                feature: json!({"name":"legacy refusal"}),
                element: "plane".into(),
                resolved: vec![],
            }];
            let view = ReadView::from_test_document(wire);
            let result = read(&view, "part", |_| baseline.clone());
            assert_eq!(result.source, Source::Legacy);
            assert_eq!(result.rows, baseline);
            assert!(result.fallback.is_some());
        }
    }
}

#[cfg(test)]
mod construction_tests {
    use super::*;

    fn literal(value: f64) -> Value {
        json!({"kind":"literal","value":value})
    }

    fn construction(origin: [f64; 3], after: Value) -> Value {
        let direction = |subject: &str, direction: [f64; 3]| {
            json!({"role":{"subject":subject,"relation":{"kind":"parallel"}},
                "reference":{"kind":"built","value":{"kind":"direction",
                    "inputs":[],"after":[],"resolved_in":{},
                    "resolved":super::super::json::xyz(direction)}}})
        };
        let [x, y, z] = origin;
        json!({"inputs":[
            {"role":{"subject":"origin","relation":{"kind":"coordinates"}},
                "value":{"kind":"position","value":{"x":literal(x),"y":literal(y),"z":literal(z)}}},
            direction("x_axis", [1.0,0.0,0.0]),
            direction("y_axis", [0.0,1.0,0.0])],
            "after":after,"resolved_in":{}})
    }

    fn feature(construction: Value) -> Value {
        json!({"id":"synthetic:plane","definition":{"operation":{"kind":"datum","value":{
            "element":{"kind":"plane","value":construction},
            "native_options":{},"source_settings":{}}}}})
    }

    #[test]
    fn complete_plane_frames_project_without_a_cached_placement() {
        // Entirely synthetic CADIR. The frame is explicit rather than inferred from a
        // source method name or the arbitrary parameter origin of a supporting face.
        for (origin, after, expected, normal) in [
            (
                [2.0, 3.0, 4.0],
                json!([
                    {"kind":"translate","value":{"axis":"z","distance":literal(-2.0)}}
                ]),
                [2.0, 3.0, 2.0],
                [0.0, 0.0, 1.0],
            ),
            (
                [2.0, 3.0, 4.0],
                json!([
                    {"kind":"rotate","value":{"axis":"x","angle":literal(std::f64::consts::FRAC_PI_2)}}
                ]),
                [2.0, 3.0, 4.0],
                [0.0, -1.0, 0.0],
            ),
            ([2.0, 3.0, 5.0], json!([]), [2.0, 3.0, 5.0], [0.0, 0.0, 1.0]),
            ([0.0, 0.0, 2.0], json!([]), [0.0, 0.0, 2.0], [0.0, 0.0, 1.0]),
        ] {
            let projected = project(&feature(construction(origin, after))).unwrap();
            let frame = &projected["value"]["frame"];
            assert_eq!(frame["origin"], super::super::json::xyz(expected));
            let actual = super::super::json::vector(&frame["normal"]).unwrap();
            for (actual, expected) in actual.into_iter().zip(normal) {
                assert!((actual - expected).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn a_built_point_can_explicitly_anchor_the_plane_frame() {
        let mut c = construction([0.0; 3], json!([]));
        c["inputs"][0] = json!({"role":{"subject":"origin","relation":{"kind":"coincident"}},
            "reference":{"kind":"built","value":{"kind":"point","inputs":[],
                "after":[],"resolved_in":{},"resolved":{"x":2.0,"y":3.0,"z":5.0}}}});
        assert_eq!(
            project(&feature(c)).unwrap()["value"]["frame"]["origin"]["z"],
            5.0
        );
    }

    #[test]
    fn incomplete_or_ambiguous_plane_constructions_keep_the_named_refusal() {
        // Each geometric relation alone leaves the local frame undetermined.
        for relation in ["offset", "angle", "coincident", "midway"] {
            let c = json!({"inputs":[{"role":{"subject":"whole","relation":{"kind":relation}}}],
                "after":[],"resolved_in":{}});
            assert_eq!(
                project(&feature(c)).unwrap_err(),
                "its plane origin is not resolved"
            );
        }
        for mutation in ["parameter", "axes", "mode", "solution", "step", "duplicate"] {
            let mut c = construction([0.0; 3], json!([]));
            match mutation {
                "parameter" => {
                    c["inputs"][0]["value"]["value"]["x"] = json!({"kind":"parameter","value":"p"});
                }
                "axes" => c["inputs"][2] = c["inputs"][1].clone(),
                "mode" => c["mode"] = json!({}),
                "solution" => c["solution"] = json!(0),
                "step" => {
                    c["after"] = json!([{"kind":"flip","value":literal(1.0)}]);
                }
                _ => c["inputs"].as_array_mut().unwrap().push(json!({})),
            }
            // Some mutations are refused by the typed CADIR reader before evaluation.
            assert!(project(&feature(c)).is_err(), "{mutation}");
        }
    }

    #[test]
    fn cached_plane_placement_keeps_precedence_over_inputs_and_steps() {
        let mut c = construction([0.0; 3], json!([]));
        c["resolved"] = json!({"origin":{"x":7.0,"y":8.0,"z":9.0},
            "normal":{"x":0.0,"y":0.0,"z":1.0},"x_axis":{"x":1.0,"y":0.0,"z":0.0}});
        assert_eq!(
            project(&feature(c)).unwrap()["value"]["frame"]["origin"]["z"],
            9.0
        );
    }
}
