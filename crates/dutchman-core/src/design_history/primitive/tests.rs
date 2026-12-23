use super::*;

/// Projects `value` as the operation of a feature that has the members of `feature`.
fn project(
    value: &Value,
    feature: &Value,
    binder: &Binder<'_>,
) -> Result<(Value, Vec<String>), String> {
    let mut row = feature.clone();
    row["id"] = json!("consumer");
    let source = json!({"features":[row]});
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    plan.design = &source;
    super::project(value, "consumer", &plan, binder)
}
#[test]
fn missing_shape_is_refused() {
    let design = json!({});
    let binder = Binder::new(&design);
    assert!(project(&json!({}), &json!({}), &binder).is_err());
}
#[test]
fn sphere_diameter_becomes_radius() {
    let design = json!({});
    let binder = Binder::new(&design);
    let row = project(&json!({"shape":{"kind":"sphere","value":{"radius":{"kind":"diameter","value":{"kind":"literal","value":12}}}},"output":{"boolean":{"kind":"new_body"}},"native_options":{},"source_settings":{}}), &json!({}), &binder).unwrap().0;
    assert_eq!(row.pointer("/value/radius"), Some(&json!(6.0)));
}
#[test]
fn placed_shapes_preserve_dimensions() {
    let design = json!({});
    let binder = Binder::new(&design);
    let n = |v| json!({"kind":"literal","value":v});
    let r = |v| json!({"kind":"radius","value":n(v)});
    for (shape, expected) in [
        (
            json!({"kind":"box","value":{"size":[n(2),n(3),n(4)]}}),
            "block",
        ),
        (
            json!({"kind":"cylinder","value":{"radius":r(2),"height":n(4),"angle":n(7)}}),
            "primitive",
        ),
        (
            json!({"kind":"cone","value":{"radii":[r(2),r(1)],"height":n(4),"angle":n(7)}}),
            "primitive",
        ),
        (
            json!({"kind":"torus","value":{"radii":[r(5),r(1)]}}),
            "torus",
        ),
    ] {
        let row = project(&json!({"shape":shape,"output":{"boolean":{"kind":"new_body"}},"native_options":{},"source_settings":{}}), &json!({}), &binder).unwrap().0;
        assert_eq!(kind(&row), Some(expected));
    }
}
#[test]
fn partial_spheres_and_unknown_shapes_are_refused() {
    let design = json!({});
    let binder = Binder::new(&design);
    for shape in [
        json!({"kind":"sphere","value":{"longitude":{"kind":"literal","value":1}}}),
        json!({"kind":"ellipsoid","value":{}}),
    ] {
        assert!(project(&json!({"shape":shape,"output":{"boolean":{"kind":"new_body"}},"native_options":{},"source_settings":{}}), &json!({}), &binder).is_err());
    }
}

/// A cylinder and a cone, each with `angle` when it is stated.
fn turned(angle: Option<Value>) -> [Value; 2] {
    let n = |v: f64| json!({"kind":"literal","value":v});
    let r = |v: f64| json!({"kind":"radius","value":n(v)});
    [
        json!({"kind":"cylinder","value":{"radius":r(3.0),"height":n(8.0)}}),
        json!({"kind":"cone","value":{"radii":[r(3.0), r(1.0)],"height":n(8.0)}}),
    ]
    .map(|mut shape| {
        if let Some(angle) = &angle {
            shape["value"]["angle"] = angle.clone();
        }
        json!({"shape":shape,"output":{"boolean":{"kind":"new_body"}},"native_options":{},"source_settings":{}})
    })
}
/// The projected sweep of the cylinder and of the cone, or why each is refused.
fn sweeps(angle: Option<Value>, feature: &Value, design: &Value) -> [Result<f64, String>; 2] {
    let binder = Binder::new(design);
    turned(angle).map(|value| {
        project(&value, feature, &binder).map(|(row, _)| {
            row.pointer("/value/solid/angle")
                .and_then(Value::as_f64)
                .unwrap()
        })
    })
}
/// A design whose one parameter, an angle named `Sweep`, resolves to `value`.
fn sweep_parameter(value: Option<f64>) -> Value {
    let mut row = json!({"id":"p","name":"Sweep",
        "kind":{"kind":"quantity","value":{"length":0,"mass":0,"angle":1,"time":0}},
        "unit":[{"symbol":"rad","power":1}]});
    if let Some(value) = value {
        row["value"] = json!({"kind":"number","value":value});
    }
    json!({"parameters":[row]})
}
#[test]
fn an_absent_primitive_angle_is_a_full_turn() {
    for sweep in sweeps(None, &json!({}), &json!({})) {
        assert_eq!(sweep, Ok(std::f64::consts::TAU));
    }
}
#[test]
fn an_absent_primitive_angle_of_a_partly_read_feature_is_refused() {
    let marked = json!({"unstated":"members"});
    for sweep in sweeps(None, &marked, &json!({})) {
        let reason = sweep.unwrap_err();
        assert!(reason.contains("sweep angle is not known"), "{reason}");
    }
    // The mark is about what is absent: a stated angle is still the feature's own.
    let stated = json!({"kind":"literal","value":1.5});
    for sweep in sweeps(Some(stated), &marked, &json!({})) {
        assert_eq!(sweep, Ok(1.5));
    }
}
#[test]
fn a_literal_primitive_angle_is_kept() {
    for angle in [std::f64::consts::TAU, 0.75] {
        let stated = json!({"kind":"literal","value":angle});
        for sweep in sweeps(Some(stated), &json!({}), &json!({})) {
            assert_eq!(sweep, Ok(angle));
        }
    }
}
#[test]
fn a_bound_primitive_angle_needs_a_resolved_parameter() {
    let bound = json!({"kind":"parameter","value":"p"});
    for sweep in sweeps(
        Some(bound.clone()),
        &json!({}),
        &sweep_parameter(Some(1.25)),
    ) {
        assert_eq!(sweep, Ok(1.25));
    }
    for (design, expected) in [
        (
            sweep_parameter(None),
            "the parameter Sweep has no resolved value",
        ),
        (json!({}), "dimension parameter p is missing"),
    ] {
        for sweep in sweeps(Some(bound.clone()), &json!({}), &design) {
            let reason = sweep.unwrap_err();
            assert!(reason.contains("sweep angle"), "{reason}");
            assert!(reason.contains(expected), "{reason}");
        }
    }
}
#[test]
fn a_malformed_primitive_angle_is_refused() {
    for angle in [
        Value::Null,
        json!(1.5),
        json!({"kind":"literal"}),
        json!({"kind":"literal","value":"unread"}),
        json!({"kind":"unread"}),
    ] {
        for sweep in sweeps(Some(angle.clone()), &json!({}), &json!({})) {
            let reason = sweep.unwrap_err();
            assert!(
                reason.contains("sweep angle is not readable"),
                "{angle}: {reason}"
            );
        }
    }
}
