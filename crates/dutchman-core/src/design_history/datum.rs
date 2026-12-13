//! Datum features for the history projection. Stored resolved values are authoritative; this
//! is not a construction solver. Unmodified principal-plane picks also state a placement.
use serde_json::{json, Value};

use super::json::{kind, payload};

const MAX_VALUES: usize = 100_000;

struct Datum {
    element: String,
    resolved: Vec<Value>,
}

/// Reads one datum feature completely from its own record: its typed operation, no overrides,
/// and every construction resolved.
fn row(feature: &Value) -> Result<Datum, String> {
    let operation = feature
        .pointer("/definition/operation")
        .ok_or("a datum operation is missing")?;
    bounded(feature)?;
    if feature.get("unstated").is_some()
        || feature.get("placement").is_some()
        || feature.get("driven_by").is_some()
        || feature.pointer("/definition/assembly").is_some()
    {
        return Err("datum overrides are not supported yet".into());
    }
    let datum = payload(operation);
    // A frame's native options name the records of its picks (`f3d:reference:N` record
    // indexes): provenance only, its placement is fully resolved.
    let frame = datum
        .get("element")
        .and_then(kind)
        .is_some_and(|name| name == "frame");
    if datum.get("link").is_some() {
        return Err("datum link is not supported yet".into());
    }
    let options = datum
        .get("native_options")
        .and_then(Value::as_object)
        .ok_or("datum native options are not completely readable")?;
    for (key, value) in options {
        // Creo record classes and parent references describe the source records, not
        // the construction's resolved geometry. Fusion frame picks are likewise provenance.
        let provenance = matches!(
            key.as_str(),
            "creo:row_classes" | "creo:parents" | "creo:parent_feature_ids" | "creo:schema_class"
        ) || (frame
            && key.starts_with("f3d:reference:")
            && value.get("kind").and_then(Value::as_str) == Some("integer"));
        if !provenance {
            return Err(format!("datum native option {key} is not supported yet"));
        }
    }
    let typed: cadmpeg_ir::design::ops::datum::Datum =
        serde_json::from_value(payload(operation).clone())
            .map_err(|error| format!("the datum is not completely readable: {error}"))?;
    let _ = typed;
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
                .or_else(|| match name {
                    "plane" => principal_frame(construction),
                    "points" => principal_origin(construction),
                    _ => None,
                })
                .ok_or_else(|| {
                    match name {
                        "points" => "its datum point is not resolved",
                        "axis" => "its datum axis is not resolved",
                        _ => "its plane origin is not resolved",
                    }
                    .to_owned()
                })?,
        );
    }
    Ok(Datum {
        element: name.to_owned(),
        resolved,
    })
}

/// A single unmodified coincidence reference; extra constraints or placement steps
/// require a resolved value rather than a guessed construction result.
pub(super) fn coincident_target(construction: &Value) -> Option<&Value> {
    if !construction.get("after")?.as_array()?.is_empty()
        || !construction.get("resolved_in")?.as_object()?.is_empty()
        || ["solution", "mode"]
            .iter()
            .any(|key| construction.get(key).is_some_and(|v| !v.is_null()))
    {
        return None;
    }
    let [input] = construction.get("inputs")?.as_array()?.as_slice() else {
        return None;
    };
    if input.pointer("/role/subject")?.as_str()? != "whole"
        || input.pointer("/role/relation/kind")?.as_str()? != "coincident"
        || ["value", "reversed"]
            .iter()
            .any(|key| input.get(key).is_some_and(|v| !v.is_null()))
    {
        return None;
    }
    let reference = input.get("reference")?;
    if kind(reference)? != "picks" {
        return None;
    }
    let selection = payload(reference);
    if selection.pointer("/at/kind")?.as_str()? != "input"
        || selection.get("native").is_some_and(|v| !v.is_null())
    {
        return None;
    }
    let picks = selection.get("picks")?;
    if kind(picks)? != "named" {
        return None;
    }
    let [pick] = payload(picks).as_array()?.as_slice() else {
        return None;
    };
    if ["context", "native", "domain", "witness", "resolved"]
        .iter()
        .any(|key| pick.get(key).is_some_and(|v| !v.is_null()))
    {
        return None;
    }
    pick.get("target")
}

/// The built-in Origin is a point, not an unresolved plane. Its principal
/// reference states its position even when cadmpeg omits the resolved cache.
fn principal_origin(construction: &Value) -> Option<Value> {
    let target = coincident_target(construction)?;
    if kind(target)? != "principal" {
        return None;
    }
    let target = payload(target);
    if target.get("entity")?.as_str()? != "origin"
        || target.get("container").is_some_and(|v| !v.is_null())
    {
        return None;
    }
    Some(super::json::xyz([0.0; 3]))
}

/// Preserve the older SolidWorks principal datum frames, including their axis
/// directions: Front/XY, Top/XZ and Right/YZ in the design reader's vocabulary.
pub(super) fn principal_frame(construction: &Value) -> Option<Value> {
    let target = coincident_target(construction)?;
    if kind(target)? != "principal" {
        return None;
    }
    let target = payload(target);
    if target.get("container").is_some_and(|v| !v.is_null()) {
        return None;
    }
    let (normal, x) = match target.get("entity")?.as_str()? {
        "xy_plane" => ([0.0, -1.0, 0.0], [0.0, 0.0, -1.0]),
        "xz_plane" => ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        "yz_plane" => ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
        _ => return None,
    };
    Some(json!({"origin": super::json::xyz([0.0; 3]),
        "normal": super::json::xyz(normal), "x_axis": super::json::xyz(x)}))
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
        // A coordinate frame (a Fusion joint origin) builds nothing; joints read their frames
        // from the design, so the history keeps it as the resolved frame only.
        "frame" => Ok(json!({"kind": "datum_frame", "value": {"frame": {
            "origin": placed(first, "origin", "frame origin")?,
            "x_axis": placed(first, "x_axis", "frame axis")?,
            "y_axis": placed(first, "y_axis", "frame axis")?,
            "z_axis": placed(first, "z_axis", "frame axis")?,
        }}})),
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
pub(super) mod tests {
    use super::*;

    fn feature(element: &str, resolved: Value) -> Value {
        let construction = json!({"inputs":[],"after":[],"resolved_in":{},"resolved":resolved});
        let value = if element == "points" {
            json!([construction])
        } else {
            construction
        };
        json!({"id":"p","name":"Offset","definition":{"operation":{"kind":"datum","value":{
            "element":{"kind":element,"value":value},"native_options":{},"source_settings":{}}}}})
    }

    fn plane() -> Value {
        json!({"origin":{"x":0.0,"y":0.0,"z":4.0},"normal":{"x":0.0,"y":0.0,"z":1.0},
            "x_axis":{"x":1.0,"y":0.0,"z":0.0}})
    }

    pub(crate) fn principal(entity: &str) -> Value {
        let mut wire = feature("plane", Value::Null);
        wire.pointer_mut("/definition/operation/value/element/value")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("resolved");
        wire["definition"]["operation"]["value"]["element"]["value"]["inputs"] = json!([{
            "role":{"subject":"whole","relation":{"kind":"coincident"}},
            "reference":{"kind":"picks","value":{"at":{"kind":"input"},
                "picks":{"kind":"named","value":[{"target":{"kind":"principal",
                    "value":{"entity":entity}}}]}}}
        }]);
        wire
    }

    #[test]
    fn stated_principal_origin_projects_as_a_point() {
        let mut wire = principal("origin");
        let construction = wire["definition"]["operation"]["value"]["element"]["value"].clone();
        wire["definition"]["operation"]["value"]["element"] =
            json!({"kind":"points","value":[construction]});
        assert_eq!(
            project(&wire).unwrap(),
            json!({"kind":"datum_point",
            "value":{"position":{"x":0.,"y":0.,"z":0.}}})
        );
        wire["definition"]["operation"]["value"]["element"]["value"][0]["resolved"] =
            json!({"x":2.,"y":3.,"z":4.});
        assert_eq!(
            project(&wire).unwrap()["value"]["position"],
            json!({"x":2.,"y":3.,"z":4.})
        );
        wire["definition"]["operation"]["value"]["element"]["value"][0]
            .as_object_mut()
            .unwrap()
            .remove("resolved");
        wire["definition"]["operation"]["value"]["element"]["value"][0]["inputs"] = json!([]);
        assert_eq!(
            project(&wire).unwrap_err(),
            "its datum point is not resolved"
        );
    }

    #[test]
    fn a_plane_pick_does_not_supply_a_point_origin() {
        let mut wire = principal("xy_plane");
        let construction = wire["definition"]["operation"]["value"]["element"]["value"].clone();
        wire["definition"]["operation"]["value"]["element"] =
            json!({"kind":"points","value":[construction]});
        assert!(project(&wire).is_err());
    }

    #[test]
    fn principal_planes_keep_the_older_main_axis_directions() {
        for (entity, normal, x) in [
            ("xy_plane", [0., -1., 0.], [0., 0., -1.]),
            ("xz_plane", [0., 0., 1.], [1., 0., 0.]),
            ("yz_plane", [1., 0., 0.], [0., 0., -1.]),
        ] {
            let projected = project(&principal(entity)).unwrap();
            assert_eq!(
                projected["value"]["frame"],
                json!({
                "origin":super::super::json::xyz([0.;3]),
                "normal":super::super::json::xyz(normal),
                "u_axis":super::super::json::xyz(x)})
            );
        }
    }

    #[test]
    fn principal_inputs_do_not_replace_a_resolved_frame() {
        let mut wire = principal("xy_plane");
        wire["definition"]["operation"]["value"]["element"]["value"]["resolved"] = plane();
        assert_eq!(row(&wire).unwrap().resolved, vec![plane()]);
    }

    #[test]
    fn modified_or_nonlocal_principal_constructions_need_a_resolved_frame() {
        let original = principal("xy_plane");
        for (path, value) in [
            ("/definition/operation/value/element/value/inputs/0/reversed", json!(true)),
            ("/definition/operation/value/element/value/inputs/0/reference/value/picks/value/0/target/value/container", json!("other")),
            ("/definition/operation/value/element/value/inputs/0/role/subject", json!("origin")),
        ] {
            let mut wire = original.clone();
            // Optional fields are absent on the wire; insert them on their parent.
            let (parent, key) = path.rsplit_once('/').unwrap();
            wire.pointer_mut(parent).unwrap().as_object_mut().unwrap().insert(key.into(), value);
            assert!(project(&wire).is_err());
        }
    }

    #[test]
    fn design_only_plane_keeps_complete_source_row_and_resolved_frame() {
        let wire = feature("plane", plane());
        let datum = row(&wire).unwrap();
        assert_eq!(datum.resolved[0]["origin"]["z"], 4.0);
        let projected = project(&wire).unwrap();
        assert_eq!(projected["kind"], "datum_plane");
    }

    #[test]
    fn a_frame_is_projected_from_its_resolved_axes() {
        let frame = json!({"origin":{"x":1.0,"y":2.0,"z":3.0},"x_axis":{"x":1.0,"y":0.0,"z":0.0},
            "y_axis":{"x":0.0,"y":1.0,"z":0.0},"z_axis":{"x":0.0,"y":0.0,"z":1.0}});
        let mut wire = feature("frame", frame);
        wire["definition"]["operation"]["value"]["native_options"] = json!({"f3d:reference:0": {"kind": "integer", "value": {"kind": "literal", "value": 12}}});
        let projected = project(&wire).unwrap();
        assert_eq!(projected["kind"], "datum_frame");
        wire["definition"]["operation"]["value"]["native_options"] =
            json!({"f3d:other": {"kind": "integer", "value": 12}});
        assert!(project(&wire).is_err());
        assert_eq!(projected["value"]["frame"]["origin"]["z"], 3.0);
        assert_eq!(projected["value"]["frame"]["z_axis"]["z"], 1.0);
    }

    #[test]
    fn axes_and_points_keep_resolved_values() {
        let point = json!({"x":2.0,"y":3.0,"z":5.0});
        let axis = json!({"origin":point,"direction":{"x":0.0,"y":0.0,"z":1.0}});
        assert_eq!(
            row(&feature("axis", axis.clone())).unwrap().resolved,
            vec![axis]
        );
        assert_eq!(
            project(&feature(
                "axis",
                json!({"origin":point,"direction":{"x":0.0,"y":0.0,"z":1.0}})
            ))
            .unwrap()["kind"],
            "datum_axis"
        );
        assert_eq!(
            row(&feature("points", point.clone())).unwrap().resolved,
            vec![point]
        );
    }

    #[test]
    fn a_datum_link_is_refused_by_name() {
        let mut wire = feature("plane", plane());
        wire["definition"]["operation"]["value"]["link"] = json!({"source": "synthetic"});
        assert_eq!(
            project(&wire).unwrap_err(),
            "datum link is not supported yet"
        );
    }

    #[test]
    fn an_unresolved_datum_is_declined() {
        let mut wire = feature("plane", plane());
        wire.pointer_mut("/definition/operation/value/element/value")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("resolved");
        assert_eq!(
            project(&wire).unwrap_err(),
            "its plane origin is not resolved"
        );
    }
}
