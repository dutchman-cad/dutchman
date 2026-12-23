#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;

fn picked(path: &[&str], native: Option<&str>) -> Value {
    let mut pick = json!({"target": {"kind": "component"}});
    if !path.is_empty() {
        let steps: Vec<Value> = path
            .iter()
            .map(|id| json!({"occurrence": {"kind": "occurrence", "value": id}}))
            .collect();
        pick["context"] = json!({"kind": "occurrence", "value": steps});
    }
    if let Some(name) = native {
        pick["native"] = json!({"codec": "fcstd", "value": {"kind": "text", "value": name}});
    }
    json!([{"reference": {"kind": "picks", "value": {"at": {"kind": "current"},
        "picks": {"kind": "named", "value": [pick]}}}}])
}

fn point(x: f64, y: f64, z: f64) -> Value {
    json!({"x": x, "y": y, "z": z})
}

fn connector(kind: &str, path: &[&str]) -> Value {
    let resolved = match kind {
        "point" => point(1.0, 2.0, 3.0),
        "axis" => json!({"origin": point(1.0, 2.0, 3.0), "direction": point(0.0, 1.0, 0.0)}),
        "plane" => json!({"origin": point(1.0, 2.0, 3.0), "normal": point(0.0, 1.0, 0.0),
            "x_axis": point(1.0, 0.0, 0.0)}),
        _ => json!({"origin": point(1.0, 2.0, 3.0), "x_axis": point(0.0, 1.0, 0.0),
            "y_axis": point(-1.0, 0.0, 0.0), "z_axis": point(0.0, 0.0, 1.0)}),
    };
    json!({"kind": kind, "inputs": picked(path, None), "resolved": resolved})
}

fn document(kind: Value, sides: [&str; 2]) -> Value {
    let joint = json!({"kind": kind, "connectors": [
        connector(sides[0], &["fcstd:a"]), connector(sides[1], &["fcstd:b", "fcstd:c"])],
        "native_options": {"fcstd:Offset1.px": {"kind": "real", "value": 3.0}},
        "source_settings": {"fcstd:AngleMin": {"kind": "angle", "value": 0.0}}});
    json!({
        "native": {"fcstd": {}},
        "model": {"occurrences": [{"id": "fcstd:holder", "prototype": "fcstd:inner"}]},
        "design": {
            "scopes": [],
            "parameters": [{"id": "fcstd:p", "value": {"kind": "number", "value": 0.5}}],
            "features": [{"id": "fcstd:joint", "name": "Test joint",
                "definition": {"operation": {"kind": "joint", "value": joint}}}],
        },
    })
}

fn motion(motion: Value, limits: Value) -> Value {
    json!({"kind": "motion", "value": {"motion": motion, "offset": {}, "limits": limits,
        "drives": []}})
}

fn only(document: &Value) -> Value {
    assert!(reads(document));
    let rows = read(document);
    assert_eq!(rows.len(), 1);
    rows[0].clone()
}

#[test]
fn a_joint_keeps_its_name_its_parts_and_its_limits() {
    let limits = json!([{"kind": "rotation", "axis": "z", "limits": {
        "min": {"kind": "negated", "value": "fcstd:p"},
        "max": {"kind": "literal", "value": 1.0}}}]);
    let row = only(&document(
        motion(json!({"kind": "revolute", "value": {"axis": "z"}}), limits),
        ["frame", "frame"],
    ));
    assert_eq!(row["name"], "Test joint");
    assert_eq!(row["suppressed"], false);
    assert_eq!(row["as_placed"], true);
    assert_eq!(
        row.pointer("/operands/value/kind/angular_limits").unwrap(),
        &json!({"minimum": -0.5, "maximum": 1.0})
    );
    assert_eq!(
        row.pointer("/operands/value/connectors/1/operand/container")
            .unwrap(),
        &json!({"kind": "occurrence", "occurrence": "fcstd:b", "occurrence_path": ["fcstd:c"]})
    );
    assert_eq!(
        row.pointer("/operands/value/connectors/0/frame").unwrap(),
        &json!([
            [0.0, -1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 2.0],
            [0.0, 0.0, 1.0, 3.0]
        ])
    );
}

#[test]
fn a_distance_joint_is_what_it_holds() {
    let offset = |value: f64| json!({"offset": {"kind": "literal", "value": value}});
    let distance = |value: f64| json!({"distance": {"kind": "literal", "value": value}});
    let kind = |kind: &str, value: Value| json!({"kind": kind, "value": value});
    for (stated, sides, expected) in [
        (
            kind("coincident", offset(7.0)),
            ["plane", "point"],
            "point_on_plane",
        ),
        (
            kind("coincident", offset(7.0)),
            ["plane", "axis"],
            "line_on_plane",
        ),
        (kind("coincident", json!({})), ["point", "point"], "ball"),
        (
            kind("concentric", json!({})),
            ["axis", "axis"],
            "axis_coincidence",
        ),
        (
            kind("point_on_axis", distance(0.0)),
            ["point", "axis"],
            "point_on_axis",
        ),
        (kind("distance", distance(0.0)), ["point", "point"], "ball"),
    ] {
        let row = only(&document(stated.clone(), sides));
        assert_eq!(
            row.pointer("/operands/value/kind/kind")
                .and_then(Value::as_str),
            Some(expected),
            "{stated}: {row}"
        );
        // The axis holds the point, so it is the first side.
        let first = row
            .pointer("/operands/value/connectors/0/operand/container/occurrence")
            .and_then(Value::as_str);
        let swapped = expected == "point_on_axis";
        assert_eq!(first, Some(if swapped { "fcstd:b" } else { "fcstd:a" }));
    }
    for (stated, sides, reason) in [
        (
            kind("distance", distance(6.0)),
            ["axis", "axis"],
            "parallel axes apart",
        ),
        (
            kind("distance", distance(6.0)),
            ["point", "point"],
            "two points apart",
        ),
        (
            kind("point_on_axis", distance(6.0)),
            ["point", "axis"],
            "away from an axis",
        ),
        (
            kind("distance", json!({})),
            ["frame", "frame"],
            "measured between",
        ),
        (
            json!({"kind": "native", "value": "Universal"}),
            ["frame", "frame"],
            "Universal joints",
        ),
    ] {
        let row = only(&document(stated, sides));
        assert_eq!(row["name"], "Test joint");
        assert_eq!(row["as_placed"], true);
        let said = row["frame_projection_error"].as_str().unwrap();
        assert!(said.contains(reason), "{said}");
    }
}

#[test]
fn a_connector_on_the_assembly_itself_names_the_assembly() {
    let mut document = document(json!({"kind": "parallel"}), ["frame", "frame"]);
    let inputs = "/design/features/0/definition/operation/value/connectors/0/inputs";
    *document.pointer_mut(inputs).unwrap() = picked(&[], Some("Origin.X_Axis"));
    let container = "/operands/value/connectors/0/operand/container";
    assert_eq!(
        only(&document).pointer(container).unwrap(),
        &json!({"kind": "root"})
    );
    document["design"]["features"][0]["component"] = json!("fcstd:inner");
    assert_eq!(
        only(&document).pointer(container).unwrap(),
        &json!({"kind": "occurrence", "occurrence": "fcstd:holder"})
    );
    *document.pointer_mut(inputs).unwrap() = picked(&[], Some("other.FCStd#Body.Face1"));
    let row = only(&document);
    assert!(row["frame_projection_error"]
        .as_str()
        .unwrap()
        .contains("another file"));
}

#[test]
fn a_grounded_part_is_read_without_any_joint() {
    let document = json!({"native": {"fcstd": {}}, "design": {"scopes": [
        {"occurrences": {"fcstd:a": {"grounded": true}, "fcstd:b": {}}}]}});
    let row = only(&document);
    assert_eq!(row["id"], "fcstd:a:ground");
    assert!(!reads(
        &json!({"native": {"f3d": {}}, "design": document["design"]})
    ));
}

#[test]
fn a_grounded_part_is_named_as_the_object_that_grounds_it() {
    let document = json!({
        "native": {"fcstd": {
            "joints": [{"object": "o:ground", "kind": "grounded", "references": [{"object": "o:a"}]}],
            "properties": [{"owner": "o:ground", "name": "Label",
                "values": [{"tag": "String", "attributes": {"value": "GroundedJoint"}}]}],
        }},
        "model": {"occurrences": [{"id": "fcstd:a", "native_ref": "o:a"}]},
        "design": {"scopes": [{"occurrences": {"fcstd:a": {"grounded": true}}}]},
    });
    assert_eq!(only(&document)["name"], "GroundedJoint");
}
