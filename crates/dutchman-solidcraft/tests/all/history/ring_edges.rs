//! Synthetic FreeCAD-style plate, pocket and pad states; no native CAD file or sampled
//! point fit supplies the circle. The before-blend state states its two analytic faces.

use super::*;

fn xyz([x, y, z]: [f64; 3]) -> Value {
    json!({"x": x, "y": y, "z": z})
}

fn direction([x, y, z]: [f64; 3], tilted: bool) -> [f64; 3] {
    if tilted {
        let q = std::f64::consts::FRAC_1_SQRT_2;
        [x, (y - z) * q, (y + z) * q]
    } else {
        [x, y, z]
    }
}

fn position(p: [f64; 3], tilted: bool) -> [f64; 3] {
    let [x, y, z] = direction(p, tilted);
    if tilted {
        [x + 3., y - 2., z + 4.]
    } else {
        [x, y, z]
    }
}

/// A 40 x 40 x 10 plate with a radius-6 pocket, or a radius-6, height-5 boss.
/// Two pockets are centered at X=10 and X=30; the right rim alone is selected.
fn plate_rim(boss: bool, tilted: bool, two: bool, kind: &str, own_curve: bool) -> Model {
    let base = closed_circle_blend_from(true, 0.0, true);
    let mut wire = dutchman_core::ir_wire::to_value(&base.ir).unwrap();
    let m = &mut wire["model"];
    for entity in m["sketch_entities"].as_array_mut().unwrap() {
        if entity["sketch"] == SKETCH {
            for end in ["start", "end"] {
                for axis in ["u", "v"] {
                    if let Some(value) = entity["geometry"][end][axis].as_f64() {
                        entity["geometry"][end][axis] = json!(value * 4.);
                    }
                }
            }
        } else if entity["sketch"] == HOLES {
            entity["geometry"]["radius"] = json!(6.);
            entity["geometry"]["center"] = json!({"u":if two {10.} else {20.},"v":20.});
        }
    }
    if two {
        let mut other = m["sketch_entities"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        other["id"] = json!("synthetic:ring:sketch-entity#right");
        other["geometry"]["center"]["u"] = json!(30.);
        m["sketch_entities"].as_array_mut().unwrap().push(other);
    }
    for parameter in m["parameters"].as_array_mut().unwrap() {
        if parameter["name"] == "side" {
            parameter["expression"] = json!("40 mm");
            parameter["value"]["value"] = json!(40.);
        }
    }
    let cut = &mut m["features"][3]["definition"]["value"]["value"];
    cut["direction"] =
        json!({"kind":"explicit","vector":xyz(direction([0.,0.,if boss {1.} else {-1.}],tilted))});
    if boss {
        cut["op"] = json!("join");
        cut["extent"]["side"]["termination"]["length"] = json!(5.);
    }
    if tilted {
        for sketch in m["sketches"].as_array_mut().unwrap() {
            let frame = &mut sketch["placement"]["frame"];
            let old = &frame["origin"];
            frame["origin"] = xyz(position(
                [
                    old["x"].as_f64().unwrap(),
                    old["y"].as_f64().unwrap(),
                    old["z"].as_f64().unwrap(),
                ],
                true,
            ));
            frame["normal"] = xyz(direction([0., 0., 1.], true));
        }
    }
    let state_id = m["feature_input_topologies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|state| state["input_of"] == "synthetic:closed:feature#0")
        .unwrap()["id"]
        .clone();
    let blend = &mut m["features"][4]["definition"]["value"];
    blend["kind"] = json!(kind);
    blend["value"] = if kind == "fillet" {
        json!({"groups":[{"radius":{"kind":"constant","radius":1.}}]})
    } else {
        json!({"groups":[{"spec":{"kind":"distance","distance":1.}}],"flip_direction":false})
    };
    blend["value"]["groups"][0]["edges"] = json!({"kind":"historical","value":{
        "state":state_id,
        "edges":[if two {"synthetic:ring:edge#right"} else {"synthetic:closed:edge#0"}],"native":"Top rim"}});
    let z = if boss { 15. } else { 10. };
    let xs = if two { vec![10., 30.] } else { vec![20.] };
    let input = m["feature_input_topologies"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|state| state["input_of"] == "synthetic:closed:feature#0")
        .unwrap();
    input["bodies"] = json!(["synthetic:closed:body#0"]);
    input["faces"] = json!([]);
    input["edge_geometry"] = json!([]);
    input["face_geometry"] = json!([]);
    input["face_owners"] = json!([]);
    input["edges"] = json!([]);
    for (i, x) in xs.into_iter().enumerate() {
        let edge = if i == 0 {
            "synthetic:closed:edge#0"
        } else {
            "synthetic:ring:edge#right"
        };
        let cap = format!("synthetic:ring:face#cap{i}");
        let barrel = format!("synthetic:ring:face#barrel{i}");
        let center = position([x, 20., z], tilted);
        let axis = direction([0., 0., 1.], tilted);
        input["edges"].as_array_mut().unwrap().push(json!(edge));
        input["edge_geometry"].as_array_mut().unwrap().push(json!({"edge":edge,
            "start":xyz(position([x+6.,20.,z],tilted)),"end":xyz(position([x+6.,20.,z],tilted)),
            "interior":xyz(position([x-6.,20.,z],tilted)),"tangent":xyz(direction([0.,-1.,0.],tilted)),
            "faces":[cap,barrel],"supports":[],"carrier":{"range":[0.,std::f64::consts::TAU],
                "curve":{"kind":"circle","center":xyz(center),"axis":xyz(axis),"radius":6.,"ref_direction":xyz([1.,0.,0.])}}}));
        for (face, surface) in [
            (
                cap,
                json!({"kind":"plane","origin":xyz(center),"normal":xyz(axis),"u_axis":xyz([1.,0.,0.])}),
            ),
            (
                barrel,
                json!({"kind":"cylinder","origin":xyz(position([x,20.,0.],tilted)),"axis":xyz(axis),
                "ref_direction":xyz([1.,0.,0.]),"radius":6.}),
            ),
        ] {
            input["faces"].as_array_mut().unwrap().push(json!(face));
            input["face_owners"]
                .as_array_mut()
                .unwrap()
                .push(json!({"face":face,"body":"synthetic:closed:body#0"}));
            input["face_geometry"]
                .as_array_mut()
                .unwrap()
                .push(json!({"face":face,"surface":surface,"reversed":false}));
        }
    }
    let ir = common::legacy::from_value(wire).unwrap();
    let mut typed = serde_json::to_value(ir).unwrap();
    if !own_curve {
        for evaluation in typed["design"]["evaluations"].as_array_mut().unwrap() {
            for edge in evaluation["content"]["delta"]["records"]["edges"]
                .as_array_mut()
                .unwrap()
            {
                if matches!(
                    edge["id"].as_str(),
                    Some("synthetic:closed:edge#0" | "synthetic:ring:edge#right")
                ) {
                    edge["carrier"] = json!({});
                }
            }
        }
    }
    Model {
        ir: dutchman_core::ir_wire::from_value(typed).unwrap(),
        name: "Synthetic plate".to_owned(),
        source_file: Some("synthetic-rim.FCStd".to_owned()),
        ..base
    }
}

#[test]
fn stored_surface_rims_reach_the_blend_with_their_exact_circle() {
    let _integration_test = crate::parallel_test();
    for (boss, tilted, two) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let model = plate_rim(boss, tilted, two, "chamfer", false);
        let wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
        let input = wire["model"]["feature_input_topologies"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["input_of"] == "synthetic:closed:feature#0")
            .unwrap();
        let samples = input["edge_geometry"].as_array().unwrap();
        assert_eq!(samples.len(), if two { 2 } else { 1 }, "{input}");
        for sample in samples {
            assert_eq!(sample["carrier"]["curve"]["kind"], "circle");
            assert_eq!(sample["carrier"]["curve"]["radius"], 6.);
        }
        let selected = &wire["model"]["features"][4]["definition"]["value"]["value"]["groups"][0]
            ["edges"]["value"]["edges"];
        assert_eq!(
            selected,
            &json!([if two {
                "synthetic:ring:edge#right"
            } else {
                "synthetic:closed:edge#0"
            }])
        );
    }
}

#[test]
fn stored_surface_rims_keep_older_targets_with_a_named_refusal() {
    let _integration_test = crate::parallel_test();
    let (_, report) = convert(
        &plate_rim(false, false, false, "chamfer", false),
        &SolidCraftWriter::new()
            .verification(Verification::Off)
            .target_version(Some("0.68.0".parse().unwrap())),
    );
    assert!(
        history_line(&report).contains("incident surfaces need SolidCraft 0.69 or newer"),
        "{report:?}"
    );
}

#[test]
fn explicit_non_circles_and_disagreeing_midpoints_still_refuse_surface_recovery() {
    let _integration_test = crate::parallel_test();
    for ellipse in [true, false] {
        let base = plate_rim(false, false, false, "chamfer", true);
        let mut typed = serde_json::to_value(&base.ir).unwrap();
        for evaluation in typed["design"]["evaluations"].as_array_mut().unwrap() {
            let records = &mut evaluation["content"]["delta"]["records"];
            let curve = records["edges"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["id"] == "synthetic:closed:edge#0")
                .map(|e| e["carrier"]["curve"].clone());
            if let Some(curve) = curve {
                let row = records["curves"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|c| c["id"] == curve)
                    .unwrap();
                if ellipse {
                    row["geometry"]["value"] = json!({"kind":"ellipse","center":xyz([20.,20.,10.]),
                        "axis":xyz([0.,0.,1.]),"major_direction":xyz([1.,0.,0.]),"major_radius":6.,"minor_radius":4.});
                } else {
                    row["geometry"]["value"]["ref_direction"] = xyz([0., 1., 0.]);
                }
            }
        }
        let model = Model {
            ir: dutchman_core::ir_wire::from_value(typed).unwrap(),
            ..base
        };
        let (_, report) = convert(
            &model,
            &SolidCraftWriter::new()
                .verification(Verification::Off)
                .target_version(Some("0.69.0".parse().unwrap())),
        );
        assert!(
            history_line(&report).contains("closed input curves other than proven circles"),
            "{report:?}"
        );
    }
}

#[test]
fn solidcraft_replays_stored_surface_rims_and_preserves_existing_circle_blends() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = solidcraft() else { return };
    let writer = replaying(&cli).target_version(Some("0.69.0".parse().unwrap()));
    for (boss, tilted, two, kind) in [
        (false, false, false, "chamfer"),
        (true, false, false, "chamfer"),
        (false, false, false, "fillet"),
        (false, true, false, "chamfer"),
        (false, false, true, "chamfer"),
    ] {
        let model = plate_rim(boss, tilted, two, kind, false);
        let (bytes, report) = written_with(&model, &writer);
        assert!(
            history_line(&report).starts_with("5 of 5 features rebuilt"),
            "{report:?}"
        );
        let (with_curve, reference_report) =
            convert(&plate_rim(boss, tilted, two, kind, true), &writer);
        let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let from_surfaces: Value =
            serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
        assert_eq!(
            from_surfaces["features"], with_curve["features"],
            "{reference_report:?}"
        );
        let measured = evaluated(&cli, &bytes);
        let [body] = measured["bodies"].as_array().unwrap().as_slice() else {
            panic!("{measured}")
        };
        let pi = std::f64::consts::PI;
        let original = if boss {
            16000. + 180. * pi
        } else {
            16000. - if two { 720. } else { 360. } * pi
        };
        let removed = if kind == "chamfer" {
            if boss {
                17. * pi / 3.
            } else {
                19. * pi / 3.
            }
        } else {
            pi * (41. / 3. - 3.5 * pi)
        };
        let expected = original - removed;
        let actual = body["volume_mm3"].as_f64().unwrap();
        assert!(
            (actual - expected).abs() < 0.5,
            "{boss}/{tilted}/{two}/{kind}: {actual} vs {expected}"
        );
        if two {
            // Removing material on the right moves the center of mass to the left.
            assert!(body["center_of_mass"][0].as_f64().unwrap() < 20.);
            assert!(
                (body["center_of_mass"][0].as_f64().unwrap()
                    - (20. * original - 30. * removed) / expected)
                    .abs()
                    < 1e-4
            );
        }
    }
}
