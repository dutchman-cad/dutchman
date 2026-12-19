use super::*;
use crate::ir_read::{Fallback, Source};

fn document() -> Value {
    json!({"design": {
        "scopes": [{"definition": "part", "roots": ["timeline"]}],
        "containers": [{"kind": "ordered", "value": {"id": "timeline", "members": [
            {"kind": "feature", "value": "feature"}], "rollback": {"kind": "end"}}}],
        "features": [{"id": "feature"}],
        "sketches": [{"id": "sketch", "owner": "feature", "name": "Sketch",
            "plane": {"kind": "placed", "resolved": {
                "origin": [2,3,4], "x_axis": [0,1,0], "z_axis": [1,0,0]}}}],
        "sketch_entities": []
    }})
}

fn entity(id: &str, geometry: Value, construction: bool) -> Value {
    json!({"id": id, "sketch": "sketch", "construction": construction,
        "roles": [], "definition": {"kind": "free", "value": geometry}})
}

fn legacy() -> Vec<Geometry> {
    vec![Geometry {
        owner: "feature".into(),
        sketch: json!({"id": "sketch",
        "name": "Sketch", "profiles": [], "placement": {"kind": "resolved", "frame": {
            "origin": {"x":2.0,"y":3.0,"z":4.0}, "normal": {"x":1.0,"y":0.0,"z":0.0},
            "u_axis": {"x":0.0,"y":1.0,"z":0.0}}}}),
        entities: vec![],
    }]
}

#[test]
fn geometry_rows_match_legacy_on_the_same_document() {
    let curves = [
        (
            "line",
            json!({"kind":"line","value":{"start":{"u":0,"v":0},"end":{"u":2,"v":3}}}),
            json!({"kind":"line","start":{"u":0.0,"v":0.0},"end":{"u":2.0,"v":3.0}}),
        ),
        (
            "point",
            json!({"kind":"point","value":{"u":3,"v":2}}),
            json!({"kind":"point","position":{"u":3.0,"v":2.0}}),
        ),
        (
            "circle",
            json!({"kind":"circle","value":{"center":{"u":0,"v":0},"radius":2}}),
            json!({"kind":"circle","center":{"u":0.0,"v":0.0},"radius":2.0}),
        ),
        (
            "arc",
            json!({"kind":"arc","value":{"center":{"u":0,"v":0},"radius":2,"start":0,"end":1}}),
            json!({"kind":"arc","center":{"u":0.0,"v":0.0},"radius":2.0,"start_angle":0.0,"end_angle":1.0}),
        ),
        (
            "reverse",
            json!({"kind":"arc","value":{"center":{"u":0,"v":0},"radius":2,"start":1,"end":0}}),
            json!({"kind":"arc","center":{"u":0.0,"v":0.0},"radius":2.0,"start_angle":1.0,"end_angle":0.0}),
        ),
    ];
    let mut doc = document();
    doc["design"]["sketch_entities"] = json!(curves
        .iter()
        .enumerate()
        .map(|(i, (id, curve, _))| entity(id, curve.clone(), i % 2 == 0))
        .collect::<Vec<_>>());
    let mut baseline = legacy();
    baseline[0].entities = curves
        .iter()
        .enumerate()
        .map(|(i, (id, _, curve))| {
            json!({
        "id":id,"sketch":"sketch","construction":i%2==0,"endpoint_refs":[],"geometry":curve})
        })
        .collect();
    doc["model"] = json!({"sketch_entities":baseline[0].entities});
    let view = ReadView::from_test_document(doc);
    let result = read(&view, "part", |_| baseline);
    assert_eq!(result.source, Source::Design);
    assert_eq!(
        result.rows[0].entities,
        view.model().rows("sketch_entities")
    );
    assert_eq!(result.rows[0].sketch, legacy()[0].sketch);
}

#[test]
fn design_only_reads_do_not_need_legacy_arenas() {
    let view = ReadView::from_test_document(document());
    let result = read(&view, "part", |_| panic!("legacy must not run"));
    assert_eq!(result.source, Source::Design);
    assert_eq!(result.rows, legacy());
}

fn refuses(doc: Value, reason: &str) {
    let view = ReadView::from_test_document(doc);
    let result = read(&view, "part", |_| legacy());
    assert_eq!(result.source, Source::Legacy);
    assert_eq!(result.rows, legacy());
    match result.fallback {
        Some(Fallback::Incomplete(message)) => assert!(message.contains(reason), "{message}"),
        other => panic!("unexpected fallback {other:?}"),
    }
}

#[test]
fn unknown_construction_discards_a_complete_prefix() {
    let mut doc = document();
    let good = entity("a", json!({"kind":"point","value":{"u":1,"v":2}}), true);
    let mut unknown = good.clone();
    unknown["id"] = json!("b");
    unknown.as_object_mut().unwrap().remove("construction");
    doc["design"]["sketch_entities"] = json!([good, unknown]);
    refuses(doc, "construction state is unknown");
}

#[test]
fn missing_and_ambiguous_owners_fall_back() {
    let mut doc = document();
    doc["design"]["sketches"][0]["owner"] = json!("missing");
    refuses(doc, "owner is missing");
    let mut doc = document();
    let second = json!({"definition":"other","roots":["timeline"]});
    doc["design"]["scopes"].as_array_mut().unwrap().push(second);
    refuses(doc, "owner is ambiguous");
}

#[test]
fn missing_and_degenerate_frames_fall_back() {
    let mut doc = document();
    doc["design"]["sketches"][0]["plane"]
        .as_object_mut()
        .unwrap()
        .remove("resolved");
    refuses(doc, "frame is unresolved");
    let mut doc = document();
    doc["design"]["sketches"][0]["plane"]["resolved"]["z_axis"] = json!([0, 1, 0]);
    refuses(doc, "orthonormal");
}

#[test]
fn unknown_and_derived_geometry_is_not_partially_read() {
    for definition in [
        json!({"kind":"free","value":{"kind":"unknown"}}),
        json!({"kind":"include"}),
    ] {
        let mut doc = document();
        let mut row = entity("a", Value::Null, false);
        row["definition"] = definition;
        doc["design"]["sketch_entities"] = json!([row]);
        refuses(doc, "not supported yet");
    }
}

#[test]
fn conics_keep_axes_and_parameter_bounds() {
    for family in ["ellipse", "hyperbola"] {
        let input = json!({"kind":family,"value":{"center":{"u":2,"v":3},
            "major":[0,1],"radii":[4,2],"range":[0,1]}});
        let expected = json!({"kind":family,"center":{"u":2.0,"v":3.0},
            "major_angle":std::f64::consts::FRAC_PI_2,"major_radius":4.0,
            "minor_radius":2.0,"bounds":[0.0,1.0]});
        assert_eq!(curve(&input).unwrap(), expected);
    }
    assert_eq!(
        curve(&json!({"kind":"parabola","value":{"vertex":{"u":0,"v":0},
        "axis":[1,0],"focal":2,"range":[-1,1]}}))
        .unwrap(),
        json!({"kind":"parabola","vertex":{"u":0.0,"v":0.0},"axis_angle":0.0,
            "focal_length":2.0,"bounds":[-1.0,1.0]})
    );
}

#[test]
fn duplicate_entities_and_orphans_fall_back() {
    let row = entity("a", json!({"kind":"point","value":{"u":1,"v":2}}), false);
    let mut doc = document();
    doc["design"]["sketch_entities"] = json!([row, row]);
    refuses(doc, "ambiguous");
    let mut doc = document();
    let mut orphan = row;
    orphan["sketch"] = json!("missing");
    doc["design"]["sketch_entities"] = json!([orphan]);
    refuses(doc, "missing sketch");
}

#[test]
fn curves_are_bounded_before_decoding() {
    let mut budget = 2;
    assert!(bounded(&json!([1, 2, 3]), 0, &mut budget).is_err());
    let mut budget = MAX_VALUES;
    assert!(bounded(&Value::Null, 17, &mut budget).is_err());
}

#[test]
fn checked_splines_keep_the_legacy_payload() {
    let spline = json!({"degree":1,"knots":[0,0,1,1],"periodic":false,
        "poles":{"kind":"polynomial","points":[{"u":0,"v":0},{"u":2,"v":3}]}});
    let input = json!({"kind":"nurbs","value":spline});
    let converted = curve(&input).unwrap();
    let checked: cadmpeg_ir::geometry::pcurve::PcurveNurbs =
        serde_json::from_value(spline).unwrap();
    assert_eq!(converted, json!({"kind":"nurbs","curve":checked}));
    assert!(curve(&json!({"kind":"nurbs","value":{"degree":0}})).is_err());
}
