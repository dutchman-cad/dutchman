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
fn whole_spheres_and_tori_that_state_their_full_range_are_kept() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let design = json!({});
    let binder = Binder::new(&design);
    let n = |v: f64| json!({"kind":"literal","value":v});
    let r = |v: f64| json!({"kind":"radius","value":n(v)});
    let row = |shape: Value| {
        project(
            &json!({"shape":shape,"output":{"boolean":{"kind":"new_body"}},"native_options":{},"source_settings":{}}),
            &binder,
        )
    };
    let sphere = |low: f64, high: f64, around: f64| json!({"kind":"sphere","value":{"radius":r(6.0),"latitudes":[n(low),n(high)],"longitude":n(around)}});
    let torus = |low: f64, high: f64, around: f64| json!({"kind":"torus","value":{"radii":[r(9.0),r(2.0)],"latitudes":[n(low),n(high)],"longitude":n(around)}});
    let whole = row(sphere(-FRAC_PI_2, FRAC_PI_2, TAU)).unwrap().0;
    assert_eq!(whole.pointer("/value/radius"), Some(&json!(6.0)));
    let whole = row(torus(-PI, PI, TAU)).unwrap().0;
    assert_eq!(whole.pointer("/value/major_radius"), Some(&json!(9.0)));
    for part in [
        sphere(0.0, FRAC_PI_2, TAU),
        sphere(-FRAC_PI_2, FRAC_PI_2, PI),
        torus(-PI, 0.0, TAU),
        torus(-PI, PI, PI),
    ] {
        assert!(row(part).unwrap_err().contains("partial"));
    }
}
