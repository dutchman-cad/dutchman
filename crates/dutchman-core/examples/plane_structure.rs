//! Private-file probe: stdout contains only allowlisted structure, never source values.
use std::path::Path;

use dutchman_core::{Format, Report};
use serde_json::{json, Value};

fn present(v: &Value, key: &str) -> bool {
    v.get(key).is_some_and(|v| !v.is_null())
}

fn payload(v: &Value) -> &Value {
    v.get("value").unwrap_or(v)
}

// Unknown/native strings are never echoed, including strings that happen to
// occur in a field called kind. The vocabulary is the public IR schema only.
fn tag(v: &Value) -> &str {
    match v.get("kind").and_then(Value::as_str) {
        Some(
            s @ ("datum" | "points" | "plane" | "axis" | "frame" | "placed" | "block" | "sketch"
            | "unresolved" | "native" | "stored" | "principal" | "face" | "edge" | "vertex"
            | "feature" | "feature_result" | "sketch_entity" | "picks" | "built" | "named"
            | "unread" | "coincident" | "offset" | "distance" | "angle" | "parallel"
            | "perpendicular" | "point" | "direction" | "input" | "current" | "pinned"
            | "start" | "after" | "state" | "tool" | "extrude" | "revolve" | "sweep" | "loft"
            | "fillet" | "chamfer" | "pattern" | "mirror" | "hole" | "shell" | "sheet_metal"
            | "boolean" | "transform" | "spatial_sketch" | "length" | "literal" | "tangent"
            | "midway" | "at_parameter" | "coordinates" | "center" | "centroid" | "axis_of"
            | "projection" | "principal_normal" | "binormal" | "radius" | "limit" | "fold"),
        ) => s,
        None => "absent",
        _ => "other",
    }
}

// Exact public feature-type tokens recognized by the pinned SolidWorks codec's
// classify_type_token / classify_xml_element allowlists. Never echo an arbitrary
// native CodecName: its suffix may be source-supplied text.
fn native_kind(operation: &Value) -> &str {
    if tag(operation) != "native" {
        return "none";
    }
    let Some(kind) = payload(operation)
        .get("kind")
        .and_then(Value::as_str)
        .and_then(|s| s.strip_prefix("sldprt:"))
    else {
        return "other";
    };
    match kind {
        kind @ ("3DPoint"
        | "Body-Delete"
        | "Body-Delete/Keep"
        | "Body-Delete/Keep "
        | "Body-Move/Copy"
        | "BossExtrude"
        | "BossLoft"
        | "Boundary"
        | "BoundaryBoss"
        | "BoundaryCut"
        | "Chamfer"
        | "CirPattern"
        | "CircularPattern"
        | "Combine"
        | "CompositeCurve"
        | "Coordinate System"
        | "CoordinateSystem"
        | "CrvPattern"
        | "CurveDrivenPattern"
        | "CurvePattern"
        | "Cut"
        | "Cut-Loft"
        | "Cut-Sweep"
        | "CutExtrude"
        | "CutLoft"
        | "CutWithSurface"
        | "DeleteBody"
        | "DeleteFace"
        | "Dome"
        | "Draft"
        | "EquationCurve"
        | "EquationDrivenCurve"
        | "ExtendSurface"
        | "Extrude"
        | "Extrusion"
        | "FillSurface"
        | "FilledSurface"
        | "Fillet"
        | "Flex"
        | "Helix"
        | "Helix/Spiral"
        | "HelixSpiral"
        | "Hole"
        | "HoleWizard"
        | "KeepBody"
        | "Knit"
        | "KnitSurface"
        | "LinearPattern"
        | "Loft"
        | "Mirror"
        | "Move Face"
        | "MoveBody"
        | "MoveCopyBody"
        | "MoveFace"
        | "OffsetSurface"
        | "Pattern"
        | "Plane"
        | "ProjectedCurve"
        | "ProjectionCurve"
        | "ReferenceAxis"
        | "ReferenceCoordinateSystem"
        | "ReferencePlane"
        | "ReferencePoint"
        | "ReplaceFace"
        | "Revolution"
        | "Revolve"
        | "Rib"
        | "Ruled Surface"
        | "RuledSurface"
        | "Scale"
        | "Shell"
        | "Sketch"
        | "Split Line"
        | "Surface-Extend"
        | "Surface-Extrude"
        | "Surface-Fill"
        | "Surface-Knit"
        | "Surface-Loft"
        | "Surface-Offset"
        | "Surface-Sweep"
        | "Surface-Trim"
        | "SurfaceCut"
        | "SurfaceExtend"
        | "SurfaceRuled"
        | "SurfaceTrim"
        | "Sweep"
        | "Thicken"
        | "Thickness"
        | "TrimSurface"
        | "VarFillet"
        | "Wrap") => kind,
        _ => "other",
    }
}

fn principal(v: &Value) -> &str {
    match v.get("entity").and_then(Value::as_str) {
        Some(
            s @ ("origin" | "xy_plane" | "xz_plane" | "yz_plane" | "x_axis" | "y_axis" | "z_axis"
            | "frame"),
        ) => s,
        _ => "other",
    }
}

fn has_origin(v: &Value, depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    match v {
        Value::Object(o) => present(v, "origin") || o.values().any(|v| has_origin(v, depth + 1)),
        Value::Array(a) => a.iter().any(|v| has_origin(v, depth + 1)),
        _ => false,
    }
}

fn target_summary(target: &Value, design: &Value) -> Value {
    let body = payload(target);
    let reference_feature = if tag(target) == "datum" {
        design
            .get("features")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|f| f.get("id") == body.get("feature"))
    } else {
        None
    };
    let referenced =
        reference_feature.and_then(|f| f.pointer("/definition/operation/value/element"));
    json!({"target":tag(target), "principal": if tag(target) == "principal" {principal(body)} else {"none"},
    "container":present(body,"container"), "part":present(body,"part"),
    "reference_plane_kind":referenced.map(tag),
    "reference_overrides":reference_feature.map(|f| json!({
        "placement":present(f,"placement"), "driven_by":present(f,"driven_by"),
        "unstated":present(f,"unstated"),
        "link":f.pointer("/definition/operation/value").is_some_and(|v| present(v,"link")),
        "native_options":f.pointer("/definition/operation/value/native_options").and_then(Value::as_object).is_some_and(|o| !o.is_empty())})),
    "reference_resolved":referenced.is_some_and(|e| present(payload(e),"resolved")),
    "reference_origin":referenced.is_some_and(|e| has_origin(e,0)),
    "reference_construction":referenced.map(|e| {
        let c = payload(e);
        json!({"after":c.get("after").and_then(Value::as_array).is_some_and(|v| !v.is_empty()),
            "mode":present(c,"mode"),"solution":present(c,"solution"),
            "resolved_in":c.get("resolved_in").and_then(Value::as_object).is_some_and(|v| !v.is_empty()),
            "input_roles":c.get("inputs").and_then(Value::as_array).into_iter().flatten()
                .map(|i| json!({"relation":tag(&i["role"]["relation"]),
                    "whole":i.pointer("/role/subject").and_then(Value::as_str) == Some("whole"),
                    "reversed":present(i,"reversed"),"value":present(i,"value"),
                    "anchor":tag(&i["reference"]["value"]["at"])})).collect::<Vec<_>>()})
    }),
    "reference_principal":referenced.map(|e| {
        let target = payload(e).pointer("/inputs/0/reference/value/picks/value/0/target").unwrap_or(&Value::Null);
        if tag(target) == "principal" { principal(payload(target)) } else { "none" }
    })})
}

fn construction(v: &Value, design: &Value) -> Value {
    let inputs: Vec<_> = v
        .get("inputs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|i| {
            let reference = i.get("reference").unwrap_or(&Value::Null);
            let selection = payload(reference);
            let picks = selection.get("picks").unwrap_or(&Value::Null);
            let targets: Vec<_> = payload(picks)
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| {
                    let mut summary =
                        target_summary(p.get("target").unwrap_or(&Value::Null), design);
                    summary["witness"] = json!(present(p, "witness"));
                    summary["witness_origin"] =
                        json!(p.get("witness").is_some_and(|w| has_origin(w, 0)));
                    summary["witness_point"] = json!(p.get("witness").is_some_and(|w| {
                        tag(w) == "point" && ["x", "y", "z"].iter().all(|k| present(payload(w), k))
                    }));
                    summary["resolved"] = json!(present(p, "resolved"));
                    summary["context"] = json!(present(p, "context"));
                    summary
                })
                .collect();
            let subject = match i.pointer("/role/subject").and_then(Value::as_str) {
                Some(s @ ("whole" | "origin" | "x_axis" | "y_axis" | "z_axis")) => s,
                _ => "other",
            };
            json!({"subject":subject, "relation":tag(&i["role"]["relation"]),
            "reference":tag(reference), "anchor":tag(&selection["at"]),
            "picks":tag(picks), "targets":targets,
            "value":present(i,"value"), "value_kind":tag(&i["value"]),
            "offset":tag(&i["role"]["relation"]) == "offset",
            "angle":tag(&i["role"]["relation"]) == "angle",
            "built_kind":if tag(reference) == "built" {tag(payload(reference))} else {"none"},
            "built_resolved":tag(reference) == "built" && present(payload(reference),"resolved"),
            "built_origin":tag(reference) == "built" && has_origin(payload(reference),0),
            "reversed":present(i,"reversed")})
        })
        .collect();
    json!({"resolved":present(v,"resolved"), "resolved_origin":v.get("resolved").is_some_and(|r| has_origin(r,0)),
        "resolved_point":v.get("resolved").is_some_and(|r| ["x","y","z"].iter().all(|k| present(r,k))),
        "resolved_in":v.get("resolved_in").and_then(Value::as_object).is_some_and(|o| !o.is_empty()),
        "inputs_present":present(v,"inputs"), "inputs":inputs,
        "after_present":v.get("after").and_then(Value::as_array).is_some_and(|a| !a.is_empty()),
        "mode":present(v,"mode"), "solution":present(v,"solution"),
        "offset":present(v,"offset"), "angle":present(v,"angle"),
        "origin_anywhere_in_construction":has_origin(v,0)})
}

fn summary(design: &Value, id: &str) -> Option<Value> {
    let feature = design
        .get("features")?
        .as_array()?
        .iter()
        .find(|f| f.get("id").and_then(Value::as_str) == Some(id))?;
    let operation = feature.pointer("/definition/operation")?;
    let sketch = if tag(operation) == "sketch" {
        design
            .get("sketches")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|s| s.get("id") == operation.get("value"))
    } else {
        None
    };
    let element = sketch
        .and_then(|s| s.get("plane"))
        .or_else(|| payload(operation).get("element"))
        .unwrap_or(&Value::Null);
    let constructions: Vec<_> = if tag(element) == "points" {
        payload(element)
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| construction(v, design))
            .collect()
    } else {
        vec![construction(payload(element), design)]
    };
    let evaluations: Vec<_> = design
        .get("evaluations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|e| {
            e.pointer("/of/value").and_then(Value::as_str) == Some(id)
                || e.pointer("/of/value/value/value").and_then(Value::as_str) == Some(id)
        })
        .map(|e| {
            json!({"kind":tag(&e["of"]), "content":present(e,"content"),
        "origin_in_content":e.get("content").is_some_and(|v| has_origin(v,0))})
        })
        .collect();
    let related_sketches: Vec<_> = design
        .get("sketches")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|s| {
            s.pointer("/plane/inputs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|i| {
                    i.pointer("/reference/value/picks/value")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .any(|p| {
                            p.pointer("/target/kind").and_then(Value::as_str) == Some("datum")
                                && p.pointer("/target/value/feature").and_then(Value::as_str)
                                    == Some(id)
                        })
                })
        })
        .map(|s| {
            json!({"plane":tag(&s["plane"]),
            "resolved":present(&s["plane"],"resolved"),
            "origin":s.pointer("/plane/resolved").is_some_and(|v| has_origin(v,0))})
        })
        .collect();
    Some(json!({"operation":tag(operation), "element":tag(element),
        "constructions":constructions, "evaluations":evaluations, "related_sketches":related_sketches,
        "native_kind":native_kind(operation),
        "feature_origin":has_origin(feature,0), "placement":present(feature,"placement")}))
}

fn run() -> Option<Value> {
    let mut args = std::env::args_os().skip(1);
    let path = args.next()?;
    let id = args.next()?.into_string().ok()?;
    let model = dutchman_core::read(
        Format::SolidWorksPart,
        Path::new(&path),
        &mut Report::default(),
    )
    .ok()?;
    let design = serde_json::to_value(&model.ir.design).ok()?;
    summary(&design, &id)
}

fn main() {
    // Errors also have a fixed vocabulary, so paths and decoder messages cannot leak.
    let value = run().unwrap_or_else(|| json!({"probe":"feature_not_read"}));
    if let Ok(text) = serde_json::to_string(&value) {
        println!("{text}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_kinds_require_an_exact_public_solidworks_type() {
        assert_eq!(
            native_kind(&json!({"kind":"native","value":{"kind":"sldprt:CutExtrude"}})),
            "CutExtrude"
        );
        for kind in [
            "sldprt:private-name",
            "other:CutExtrude",
            "sldprt:CutExtrude-private",
            "sldprt:cutextrude",
        ] {
            assert_eq!(
                native_kind(&json!({"kind":"native","value":{"kind":kind}})),
                "other"
            );
        }
    }

    #[test]
    fn private_strings_and_values_do_not_reach_the_summary() {
        let design = json!({"features":[{"id":"private-id", "name":"private-name",
            "definition":{"operation":{"kind":"datum","value":{"element":{"kind":"points",
            "value":[{"inputs":[],"after":[],"resolved_in":{},"resolved":{"x":17.,"y":29.,"z":43.}}]}}}}}]});
        let text = summary(&design, "private-id").unwrap().to_string();
        for secret in ["private-id", "private-name", "17", "29", "43"] {
            assert!(!text.contains(secret));
        }
        assert!(text.contains("resolved_point"));
        assert_eq!(tag(&json!({"kind":"private-name"})), "other");
    }
}
