use super::*;

fn literal(value: f64) -> Value {
    json!({"kind": "literal", "value": value})
}

fn coil(shape: &Value, boolean: &Value) -> Value {
    json!({
        "section": {"kind": "generated", "shape": shape, "placement": "inside"},
        "helix": {
            "placement": {"inputs": [], "after": [], "resolved_in": {}, "resolved": {
                "origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                "x_axis": {"x": 1.0, "y": 0.0, "z": 0.0},
                "y_axis": {"x": 0.0, "y": 1.0, "z": 0.0},
                "z_axis": {"x": 0.0, "y": 0.0, "z": 1.0}}},
            "start": {"kind": "radius",
                "radius": {"kind": "diameter", "value": literal(20.0)}},
            "shape": {"kind": "helix", "value": {"law": {"kind": "pitch_turns",
                "value": {"pitch": literal(5.0), "turns": literal(3.0)}}}},
            "hand": {"kind": "literal", "value": "right"}},
        "output": {"body": {"kind": "solid"}, "boolean": boolean},
        "native_options": {}, "source_settings": {}})
}

fn projected(inner: Option<f64>, boolean: &Value) -> Result<Value, String> {
    let mut circle = json!({"diameter": literal(2.0)});
    if let Some(inner) = inner {
        circle["inner_diameter"] = literal(inner);
    }
    let operation = coil(&json!({"kind": "circle", "value": circle}), boolean);
    let design = json!({
        "scopes": [{"definition": "part", "roots": ["root"]}],
        "containers": [{"kind": "ordered", "value": {"id": "root", "kind": "timeline",
            "members": [{"kind": "feature", "value": "coil"}]}}],
        "features": [{"id": "coil"}]});
    let plan = Plan::new(&design).unwrap();
    project(&operation, "coil", &plan, &Binder::new(&design)).map(|(row, _)| row)
}

#[test]
fn a_hollow_section_keeps_both_diameters() {
    let new_body = json!({"kind": "new_body"});
    let section = |inner| {
        projected(inner, &new_body)
            .unwrap()
            .pointer("/value/construction/section")
            .cloned()
    };
    assert_eq!(
        section(None),
        Some(json!({"kind": "circular", "diameter": 2.0}))
    );
    assert_eq!(
        section(Some(1.0)),
        Some(json!({"kind": "circular", "diameter": 2.0, "inner_diameter": 1.0}))
    );
}

#[test]
fn an_inner_diameter_that_leaves_no_wall_or_no_hole_is_refused() {
    for inner in [2.0, 3.0] {
        assert_eq!(
            projected(Some(inner), &json!({"kind": "new_body"})).unwrap_err(),
            "a coil of hollow section is not mapped yet when its inner diameter is zero or not \
             smaller than its outer diameter"
        );
    }
    // A stated length must be positive, so the operand itself is refused.
    for inner in [0.0, -1.0] {
        let reason = projected(Some(inner), &json!({"kind": "new_body"})).unwrap_err();
        assert!(
            reason.contains("inner_diameter") && reason.contains("must be positive"),
            "{reason}"
        );
    }
}

#[test]
fn a_hollow_coil_changes_no_earlier_body() {
    for op in ["join", "cut", "intersect"] {
        let boolean = json!({"kind": "apply", "op": {"kind": op}, "targets": {"kind": "all"}});
        let full = projected(None, &boolean).unwrap();
        assert_eq!(full.pointer("/value/result/operation"), Some(&json!(op)));
        assert_eq!(
            projected(Some(1.0), &boolean).unwrap_err(),
            "a coil of hollow section that joins, cuts, or intersects a body is not mapped yet: \
             cutting its inside could also remove material that was there before"
        );
    }
}

#[test]
fn a_coil_turns_the_way_its_bound_hand_resolves_to() {
    let section = json!({"kind": "circle", "value": {"diameter": literal(2.0)}});
    let turned = |hand: Value, value: Value| {
        let mut operation = coil(&section, &json!({"kind": "new_body"}));
        operation["helix"]["hand"] = hand;
        let design = json!({
            "scopes": [{"definition": "part", "roots": ["root"]}],
            "containers": [{"kind": "ordered", "value": {"id": "root", "kind": "timeline",
                "members": [{"kind": "feature", "value": "coil"}]}}],
            "parameters": [{"id": "test:design:parameter#hand", "name": "Hand", "kind": {"kind": "text"},
                "value": value}],
            "features": [{"id": "coil"}]});
        let plan = Plan::new(&design).unwrap();
        project(&operation, "coil", &plan, &Binder::new(&design)).map(|(row, _)| row)
    };
    let bound = json!({"kind": "parameter", "value": "test:design:parameter#hand"});
    for hand in ["left", "right"] {
        let stated = json!({"kind": "literal", "value": hand});
        let text = json!({"kind": "text", "value": hand});
        assert_eq!(
            turned(bound.clone(), text).unwrap(),
            turned(stated, json!(null)).unwrap()
        );
    }
    let unread = turned(bound, json!(null)).unwrap_err();
    assert_eq!(unread, "its turning sense is not stated");
}
