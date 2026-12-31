use super::*;

fn empty_design() -> Value {
    json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]})
}

/// Projects `value` as the operation of a feature that has the members of `feature`.
fn project(
    value: &Value,
    feature: &Value,
    binder: &Binder<'_>,
) -> Result<(Value, Vec<String>), String> {
    let mut row = feature.clone();
    row["id"] = json!("consumer");
    let source = json!({"features":[row]});
    let design = empty_design();
    let mut plan = Plan::new(&design).unwrap();
    plan.design = &source;
    super::project(value, "consumer", &plan, binder)
}

fn piece(
    value: &Value,
    sketch: &str,
    name: &str,
    binder: &Binder<'_>,
) -> Result<Option<Piece>, String> {
    let design = empty_design();
    let plan = Plan::new(&design).unwrap();
    super::piece(value, "consumer", &plan, sketch, name, binder)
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
fn incomplete_and_unknown_shapes_are_refused() {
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

fn degrees(angle: f64) -> Value {
    json!({"kind": "literal", "value": angle.to_radians()})
}

fn millimeters(length: f64) -> Value {
    json!({"kind": "radius", "value": {"kind": "literal", "value": length}})
}

fn sphere(latitudes: Option<[f64; 2]>, longitude: Option<f64>) -> Value {
    bounded(
        json!({"kind": "sphere", "value": {"radius": millimeters(10.0)}}),
        latitudes,
        longitude,
    )
}

fn torus(latitudes: Option<[f64; 2]>, longitude: Option<f64>) -> Value {
    bounded(
        json!({"kind": "torus", "value": {"radii": [millimeters(10.0), millimeters(2.0)]}}),
        latitudes,
        longitude,
    )
}

fn bounded(mut shape: Value, latitudes: Option<[f64; 2]>, longitude: Option<f64>) -> Value {
    if let Some(latitudes) = latitudes {
        shape["value"]["latitudes"] = json!(latitudes.map(degrees));
    }
    if let Some(longitude) = longitude {
        shape["value"]["longitude"] = degrees(longitude);
    }
    json!({"shape": shape, "output": {"boolean": {"kind": "new_body"}},
        "native_options": {}, "source_settings": {}})
}

fn piece_of(value: &Value) -> Result<Option<Piece>, String> {
    let design = json!({});
    piece(value, "ball/profile", "Ball profile", &Binder::new(&design))
}

/// The volume the section encloses when it turns: the angle times the integral of u over the
/// section, which is that of u²/2 dv around its edges. Each edge must start where the last
/// one ended.
fn volume(piece: &Piece) -> f64 {
    let uv = |p: &Value| [p["u"].as_f64().unwrap(), p["v"].as_f64().unwrap()];
    let mut points: Vec<[f64; 2]> = Vec::new();
    for entity in &piece.entities {
        let geometry = &entity["geometry"];
        let edge: Vec<[f64; 2]> = if geometry["kind"] == "line" {
            vec![uv(&geometry["start"]), uv(&geometry["end"])]
        } else {
            let [u, v] = uv(&geometry["center"]);
            let radius = geometry["radius"].as_f64().unwrap();
            let start = geometry["start_angle"].as_f64().unwrap_or(0.0);
            let end = geometry["end_angle"].as_f64().unwrap_or(TAU);
            (0..=4000)
                .map(|i| start + (end - start) * f64::from(i) / 4000.0)
                .map(|angle| [u + radius * angle.cos(), v + radius * angle.sin()])
                .collect()
        };
        if let Some(last) = points.last() {
            assert!((last[0] - edge[0][0]).hypot(last[1] - edge[0][1]) < 1e-9);
        }
        points.extend(edge);
    }
    let (first, last) = (points[0], points[points.len() - 1]);
    assert!((last[0] - first[0]).hypot(last[1] - first[1]) < 1e-9);
    let moment: f64 = points
        .windows(2)
        .map(|w| {
            (w[0][0].powi(2) + w[0][0] * w[1][0] + w[1][0].powi(2)) / 6.0 * (w[1][1] - w[0][1])
        })
        .sum();
    let angle = piece
        .revolve
        .pointer("/value/construction/value/extent/termination/angle")
        .and_then(Value::as_f64)
        .unwrap();
    moment * angle
}

#[test]
fn pieces_of_a_sphere_or_torus_become_a_revolved_section() {
    // Flat ends across the axis: the third is 5√3 mm tall on a 10 mm disk. The torus pieces
    // are sectors of the tube, whose centroid lies 4r/3π out from its center (Pappus).
    let tall = 75.0_f64.sqrt();
    let quarter_tube = PI * (10.0 + 8.0 / (3.0 * PI));
    for (value, edges, expected) in [
        (sphere(Some([0.0, 90.0]), None), 3, 2_094.395_102),
        (sphere(None, Some(90.0)), 2, 1_047.197_551),
        (
            sphere(Some([0.0, 60.0]), Some(360.0)),
            4,
            PI * (100.0 * tall - tall.powi(3) / 3.0),
        ),
        (
            sphere(Some([-90.0, 0.0]), Some(180.0)),
            3,
            2_094.395_102 / 2.0,
        ),
        (torus(None, Some(90.0)), 1, 20.0 * PI * PI),
        (torus(Some([0.0, 90.0]), Some(180.0)), 3, PI * quarter_tube),
        (torus(Some([-180.0, 180.0]), Some(270.0)), 1, 60.0 * PI * PI),
    ] {
        let piece = piece_of(&value).unwrap().unwrap();
        assert_eq!(piece.entities.len(), edges, "{value}");
        assert_eq!(
            piece.sketch["profiles"][0].as_array().unwrap().len(),
            edges,
            "{value}"
        );
        let got = volume(&piece);
        assert!(
            (got - expected).abs() < 1e-2,
            "{got} vs {expected}: {value}"
        );
        assert_eq!(piece.revolve["value"]["op"], "new_body");
    }
}

#[test]
fn a_piece_stands_in_its_placement() {
    let mut value = sphere(Some([0.0, 90.0]), Some(90.0));
    let axis = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
    value["placement"] = json!({"resolved_in": {}, "resolved": {"origin": axis(1.0, 2.0, 3.0),
        "x_axis": axis(0.0, 1.0, 0.0), "y_axis": axis(0.0, 0.0, 1.0),
        "z_axis": axis(1.0, 0.0, 0.0)}});
    value["output"] = json!({"boolean": {"kind": "apply", "op": {"kind": "cut"}}});
    let piece = piece_of(&value).unwrap().unwrap();
    assert_eq!(
        piece.sketch["placement"]["frame"],
        json!({"origin": axis(1.0, 2.0, 3.0), "normal": axis(0.0, 0.0, -1.0),
            "u_axis": axis(0.0, 1.0, 0.0)})
    );
    assert_eq!(
        piece.revolve["value"]["construction"]["value"]["axis"],
        json!({"origin": axis(1.0, 2.0, 3.0), "direction": axis(1.0, 0.0, 0.0)})
    );
    assert_eq!(piece.revolve["value"]["op"], "cut");
}

#[test]
fn whole_shapes_that_state_their_bounds_stay_primitives() {
    let design = json!({});
    let binder = Binder::new(&design);
    for (value, expected) in [
        (sphere(Some([-90.0, 90.0]), Some(360.0)), "sphere"),
        (torus(Some([-180.0, 180.0]), Some(360.0)), "torus"),
        (torus(None, Some(360.0)), "torus"),
    ] {
        assert!(piece_of(&value).unwrap().is_none());
        assert_eq!(
            kind(&project(&value, &json!({}), &binder).unwrap().0),
            Some(expected)
        );
    }
}

#[test]
fn bounds_that_make_no_solid_are_refused() {
    let mut unread = sphere(Some([0.0, 90.0]), None);
    unread["shape"]["value"]["latitudes"][1] = Value::Null;
    let mut spindle = torus(None, Some(90.0));
    spindle["shape"]["value"]["radii"][1] = millimeters(11.0);
    let mut unknown = sphere(None, Some(90.0));
    unknown["skew"] = json!(1);
    assert!(piece_of(&unknown).is_err());
    for (value, reason) in [
        (sphere(Some([30.0, 30.0]), None), "enclose no solid"),
        (sphere(Some([60.0, 30.0]), None), "enclose no solid"),
        (sphere(Some([0.0, 100.0]), None), "pass the poles"),
        (sphere(None, Some(0.0)), "makes no solid"),
        (sphere(None, Some(-90.0)), "makes no solid"),
        (sphere(None, Some(400.0)), "makes no solid"),
        (torus(Some([90.0, 90.0]), None), "enclose no solid"),
        (torus(Some([-200.0, 200.0]), None), "pass a full turn"),
        (torus(None, Some(0.0)), "makes no solid"),
        (unread, "not resolved"),
        (spindle, "crosses its own axis"),
    ] {
        let got = piece_of(&value).err().unwrap();
        assert!(got.contains(reason), "{got}: {value}");
    }
}

#[test]
fn the_section_and_the_turn_name_their_own_parameters() {
    let parameter = |id: &str, name: &str, length: u8, angle: u8, value: f64| {
        json!({"id": id, "name": name, "kind": {"kind": "quantity",
                "value": {"length": length, "mass": 0, "angle": angle, "time": 0}},
            "value": {"kind": "number", "value": value}})
    };
    let design = json!({"parameters": [
        parameter("p1", "Radius", 1, 0, 10.0),
        parameter("p2", "Angle3", 0, 1, FRAC_PI_2),
    ]});
    let binder = Binder::new(&design);
    let mut value = sphere(None, None);
    value["shape"]["value"]["radius"]["value"] = json!({"kind": "parameter", "value": "p1"});
    value["shape"]["value"]["longitude"] = json!({"kind": "parameter", "value": "p2"});
    let piece = piece(&value, "ball/profile", "Ball profile", &binder)
        .unwrap()
        .unwrap();
    assert_eq!(piece.bound, ["Radius"]);
    assert_eq!(binder.take(), ["Angle3"]);
}

#[test]
fn a_leaning_cylinder_is_refused() {
    let design = json!({});
    let binder = Binder::new(&design);
    let [upright, _] = turned(None);
    assert!(project(&upright, &json!({}), &binder).is_ok());
    for key in ["fcstd:FirstAngle", "fcstd:SecondAngle"] {
        let mut leaning = upright.clone();
        leaning["native_options"][key] =
            json!({"kind": "angle", "value": {"kind": "literal", "value": 0.1}});
        let why = project(&leaning, &json!({}), &binder).unwrap_err();
        assert!(why.contains("leans from its axis"), "{why}");
    }
}

#[test]
fn primitives_and_partial_primitive_revolves_share_the_input_target_proof() {
    let empty = empty_design();
    let mut plan = Plan::new(&empty).unwrap();
    plan.input_topologies = vec![json!({"input_of":"consumer","bodies":["a"]})];
    let design = json!({});
    let binder = Binder::new(&design);
    for partial in [false, true] {
        let mut value = sphere(None, partial.then_some(90.0));
        value["output"] = json!({"boolean":{"kind":"apply","op":{"kind":"cut"},
            "targets":{"kind":"selected","at":{"kind":"input"},"picks":{"kind":"unread"}}}});
        if partial {
            let piece = super::piece(
                &value,
                "consumer",
                &plan,
                "ball/profile",
                "Ball profile",
                &binder,
            )
            .unwrap()
            .unwrap();
            assert_eq!(piece.revolve["value"]["op"], "cut");
            assert_eq!(piece.revolve["value"]["proven_target"], "a");
        } else {
            let (row, _) = super::project(&value, "consumer", &plan, &binder).unwrap();
            assert_eq!(row["value"]["op"], "cut");
            assert_eq!(row["value"]["proven_target"], "a");
        }
        let mut multiple = Plan::new(&empty).unwrap();
        multiple.input_topologies = vec![json!({"input_of":"consumer","bodies":["a","b"]})];
        if partial {
            assert!(super::piece(
                &value,
                "consumer",
                &multiple,
                "ball/profile",
                "Ball profile",
                &binder
            )
            .is_err());
        } else {
            assert!(super::project(&value, "consumer", &multiple, &binder).is_err());
        }
    }
}
