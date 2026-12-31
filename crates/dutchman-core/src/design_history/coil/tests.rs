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
    projected_on(Vec::new(), inner, boolean)
}

/// The coil on the stored input states `inputs`.
fn projected_on(inputs: Vec<Value>, inner: Option<f64>, boolean: &Value) -> Result<Value, String> {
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
    let mut plan = Plan::new(&design).unwrap();
    plan.input_topologies = inputs;
    plan.input_index.take();
    project(&operation, "coil", &plan, &Binder::new(&design)).map(|(row, _)| row)
}

#[test]
fn an_unread_target_stays_as_the_one_body_the_stored_state_holds() {
    for op in ["join", "cut", "intersect"] {
        let mut boolean = json!({"kind": "apply", "op": {"kind": op}, "targets": {
            "kind": "selected", "at": {"kind": "input"}, "picks": {"kind": "unread"}}});
        let state = json!({"input_of": "coil", "bodies": ["body"]});
        let row = projected_on(vec![state.clone()], None, &boolean).unwrap();
        assert_eq!(row["value"]["result"]["operation"], op);
        assert_eq!(row["value"]["proven_target"], "body");
        assert!(row["value"].get("targets").is_none());
        // Every body is another decision, so the row doesn't change.
        boolean["targets"] = json!({"kind": "all"});
        let row = projected_on(vec![state], None, &boolean).unwrap();
        assert!(row["value"].get("proven_target").is_none());
    }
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
