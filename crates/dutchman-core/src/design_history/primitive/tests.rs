use super::*;
#[test]
fn missing_shape_is_refused() {
    let design = json!({});
    let binder = Binder::new(&design);
    assert!(project(&json!({}), &binder).is_err());
}
#[test]
fn sphere_diameter_becomes_radius() {
    let design = json!({});
    let binder = Binder::new(&design);
    let row = project(&json!({"shape":{"kind":"sphere","value":{"radius":{"kind":"diameter","value":{"kind":"literal","value":12}}}},"output":{"boolean":{"kind":"new_body"}},"native_options":{},"source_settings":{}}), &binder).unwrap().0;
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
        let row = project(&json!({"shape":shape,"output":{"boolean":{"kind":"new_body"}},"native_options":{},"source_settings":{}}), &binder).unwrap().0;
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
        assert!(project(&json!({"shape":shape,"output":{"boolean":{"kind":"new_body"}},"native_options":{},"source_settings":{}}), &binder).is_err());
    }
}

#[test]
fn complete_cylinders_and_cones_use_a_full_turn() {
    let design = json!({});
    let binder = Binder::new(&design);
    for label in ["cylinder", "cone"] {
        let mut shape = json!({"kind":label,"value":{
            "height":{"kind":"literal","value":8.0},
            "radius":{"kind":"radius","value":{"kind":"literal","value":3.0}},
            "radii":[{"kind":"radius","value":{"kind":"literal","value":3.0}},
                     {"kind":"radius","value":{"kind":"literal","value":1.0}}]
        }});
        for angle in [
            None,
            Some(Value::Null),
            Some(json!({"kind":"literal","value":0.75})),
        ] {
            if let Some(angle) = &angle {
                shape["value"]["angle"] = angle.clone();
            }
            let row = project(
                &json!({"shape":shape,"output":{"boolean":{"kind":"new_body"}}}),
                &binder,
            )
            .unwrap()
            .0;
            let expected = if angle.as_ref().is_some_and(|v| !v.is_null()) {
                0.75
            } else {
                std::f64::consts::TAU
            };
            assert_eq!(row["value"]["solid"]["angle"], expected);
        }
        shape["value"]["angle"] = json!({"kind":"literal","value":"unread"});
        assert!(project(
            &json!({"shape":shape,"output":{"boolean":{"kind":"new_body"}}}),
            &binder
        )
        .is_err());
    }
}
