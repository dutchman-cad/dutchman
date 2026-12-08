//! Extrude reader parity through the test-only core boundary.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
use dutchman_core::design_port::{read_extrudes, ReadView, Source};
use dutchman_core::{ir_wire, FeatureOutcome, Loss, Model, Report};
use serde_json::{json, Value};
fn document() -> Value {
    let mut wire = ir_wire::to_value(&cadmpeg_ir::examples::unit_cube().unwrap()).unwrap();
    wire["model"]["features"] = json!([{"id":"f","ordinal":0,"name":"Sketch","dependencies":[],"outputs":[],"source_properties":{},"source_content":[],"definition":{"kind":"operation","value":{"kind":"sketch","value":{"sketch":{"kind":"planar","sketch":"s"}}}}}]);
    wire["model"]["sketches"] = json!([{"id":"s","name":"Sketch","placement":{"kind":"resolved","frame":{"origin":{"x":0,"y":0,"z":0},"normal":{"x":0,"y":0,"z":1},"u_axis":{"x":1,"y":0,"z":0}}},"profiles":[]}]);
    wire["model"]["parameters"] = json!([{"id":"synthetic:model:parameter#1","ordinal":0,"name":"ProofDepth","expression":"6 mm","value":{"kind":"length","value":6.0},"dependencies":[],"properties":{}}]);
    wire["model"]["sketch_entities"] = json!([
        {"id":"a","sketch":"s","construction":false,"endpoint_refs":[],"geometry":{"kind":"line","start":{"u":0,"v":0},"end":{"u":4,"v":0}}},
        {"id":"b","sketch":"s","construction":false,"endpoint_refs":[],"geometry":{"kind":"circle","center":{"u":0,"v":0},"radius":2}}
    ]);
    // Horizontal circle: a deliberately unmappable neutral relation, to prove loss rows.
    wire["model"]["sketch_constraints"] = json!([
        {"id":"c0","name":"Level","sketch":"s","definition":{"kind":"horizontal","entity":"a"}},
        {"id":"c1","name":"Circle level","sketch":"s","definition":{"kind":"horizontal","entity":"b"}}
    ]);
    wire["design"] = json!({
        "scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"f"}],"rollback":{"kind":"end"}}}],
        "features":[{"id":"f"}],
        "sketches":[{"id":"s","owner":"f","plane":{"kind":"placed","resolved":{"origin":[0,0,0],"x_axis":[1,0,0],"z_axis":[0,0,1]}}}],
        "sketch_entities":[
            {"id":"a","sketch":"s","construction":false,"roles":[],"definition":{"kind":"free","value":{"kind":"line","value":{"start":{"u":0,"v":0},"end":{"u":4,"v":0}}}}},
            {"id":"b","sketch":"s","construction":false,"roles":[],"definition":{"kind":"free","value":{"kind":"circle","value":{"center":{"u":0,"v":0},"radius":2}}}}
        ],
        "sketch_constraints":[
            {"id":"c0","name":"Level","sketch":"s","relation":{"kind":"horizontal","value":{"a":{"kind":"entity","value":"a"}}}},
            {"id":"c1","name":"Circle level","sketch":"s","relation":{"kind":"horizontal","value":{"a":{"kind":"entity","value":"b"}}}}
        ]
    });
    qualify(&mut wire);
    wire
}
fn qualify(value: &mut Value) {
    match value {
        Value::String(id) => {
            let qualified = match id.as_str() {
                "f" => Some("synthetic:model:feature#1"),
                "s" => Some("synthetic:model:sketch#1"),
                "a" => Some("synthetic:model:sketch-entity#1"),
                "b" => Some("synthetic:model:sketch-entity#2"),
                "c0" => Some("synthetic:model:sketch-constraint#1"),
                "c1" => Some("synthetic:model:sketch-constraint#2"),
                _ => None,
            };
            if let Some(qualified) = qualified {
                *id = qualified.into();
            }
        }
        Value::Array(values) => values.iter_mut().for_each(qualify),
        Value::Object(values) => values.values_mut().for_each(qualify),
        _ => (),
    }
}
fn mapped(mut wire: Value) -> (Value, Vec<FeatureOutcome>, Vec<Loss>) {
    // The proof applies only the internal reader's rows. Do not invoke production projection.
    let typed = wire["design"]["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row.pointer("/definition/operation/kind") == Some(&json!("extrude")))
        .cloned()
        .collect::<Vec<_>>();
    wire["design"] =
        ir_wire::to_value(&cadmpeg_ir::examples::unit_cube().unwrap()).unwrap()["design"].clone();
    let mut model = Model {
        ir: ir_wire::from_value(wire).unwrap(),
        fidelity: None,
        name: "Sketch proof".into(),
        source_file: None,
        source_step: None,
        configuration_geometry: Default::default(),
        merge_bodies: false,
        openscad: None,
        assembly: None,
    };
    for row in typed {
        model
            .ir
            .design
            .features
            .push(serde_json::from_value(row).unwrap());
    }
    let mut report = Report::default();
    let mapped = dutchman_solidcraft::mapped_history(&model, &mut report);
    let rows = json!({"features":mapped.features,"sketches":mapped.sketches,
        "parameters":mapped.parameter_values});
    (rows, mapped.outcomes, report.losses().to_vec())
}
const E: &str = "synthetic:model:feature#2";
const D: &str = "synthetic:model:feature#3";
fn lit(v: f64) -> Value {
    json!({"kind":"literal","value":v})
}
fn pick(kind: &str, id: &str) -> Value {
    let picked = if matches!(kind, "body" | "face" | "vertex") {
        json!({"target":{"kind":"entity","value":{"kind":"generated","value":{"kind":kind,"feature":"synthetic:model:feature#1","index":0}}},"resolved":[{"kind":kind,"value":id}]})
    } else if kind == "feature" {
        json!({"target":{"kind":"datum","value":{"feature":id}}})
    } else {
        json!({"target":{"kind":kind,"value":id}})
    };
    json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[picked]}})
}

fn position(id: &str, side: &str) -> Value {
    json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}})
}
fn construction(resolved: Value) -> Value {
    json!({"inputs":[],"after":[],"resolved_in":{},"resolved":resolved})
}
fn frame() -> Value {
    json!({"origin":{"x":0.,"y":0.,"z":5.},"normal":{"x":0.,"y":0.,"z":1.},"x_axis":{"x":1.,"y":0.,"z":0.}})
}
fn plane() -> Value {
    json!({"origin":{"x":0.,"y":0.,"z":5.},"normal":{"x":0.,"y":0.,"z":1.},"u_axis":{"x":1.,"y":0.,"z":0.}})
}
fn fixtures(case: &str, boolean: &str) -> Value {
    let mut wire = document();
    let sketch = "synthetic:model:sketch#1";
    let geometry = wire["geometry"].clone();
    let body = geometry["bodies"][0]["id"].as_str().unwrap();
    let face_row = if case == "normal_offset" {
        geometry["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| {
                geometry["surfaces"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|surface| {
                        surface["id"] == row["surface"]
                            && surface
                                .pointer("/geometry/value/normal/z")
                                .and_then(Value::as_f64)
                                .is_some_and(|z| z.abs() > 0.99)
                    })
            })
            .unwrap()
    } else {
        &geometry["faces"][0]
    };
    let face = face_row["id"].as_str().unwrap();
    let vertex = geometry["vertices"][0]["id"].as_str().unwrap();
    let amount = |v| json!({"kind":"amount","value":lit(v)});
    let origin = json!({"kind":"at_origin"});
    let mut source = json!({"profile":pick("sketch",sketch),"direction":{"kind":"profile_normal","reversed":{"kind":"literal","value":false}},"origin":{"kind":"profile_plane"},
        "span":{"kind":"between","start":origin,"end":amount(6.)},"output":{"body":{"kind":"solid"},"boolean":if boolean=="new_body" {json!({"kind":"new_body"})} else {json!({"kind":"apply","op":{"kind":boolean},"targets":{"kind":"all"}})}},"native_options":{},"source_settings":{}});
    let mut legacy = json!({"profile":{"kind":"planar","value":{"kind":"sketch","value":sketch}},"direction":{"kind":"profile_normal"},"start":{"kind":"profile_plane"},"extent":{"kind":"one_sided","side":{"termination":{"kind":"blind","length":6.}}},"op":boolean,"solid":true});
    let resolved = |faces: Value| json!({"kind":"faces","value":faces});
    match case {
        "symmetric" => {
            source["span"] = json!({"kind":"symmetric","amount":lit(6.),"measure":"total"});
            legacy["extent"] =
                json!({"kind":"symmetric","side":{"termination":{"kind":"blind","length":6.}}});
        }
        "two_sided" => {
            source["span"]["start"] = amount(2.);
            legacy["extent"] = json!({"kind":"two_sided","first":{"termination":{"kind":"blind","length":6.}},"second":{"termination":{"kind":"blind","length":2.}}});
        }
        "through_all" | "next" | "last" => {
            source["span"]["end"] = json!({"kind":case});
            legacy["extent"]["side"]["termination"] = json!({"kind":match case {"next"=>"through_next","last"=>"to_last",_=>"through_all"}});
        }
        "face" | "body" | "offset" | "normal_offset" | "two_sided_face" => {
            let target = if case == "body" {
                pick("body", body)
            } else {
                pick("face", face)
            };
            source["span"]["end"] = json!({"kind":"to_geometry","value":{"target":target}});
            let mut faces = if case == "body" {
                geometry["faces"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row["id"].clone())
                    .collect::<Vec<_>>()
            } else {
                vec![json!(face)]
            };
            faces.sort_by_key(|v| v.as_str().unwrap().to_owned());
            legacy["extent"]["side"]["termination"] =
                json!({"kind":"to_shape","target":resolved(json!(faces))});
            if matches!(case, "offset" | "normal_offset") {
                source["span"]["end"]["value"]["offset"] = json!({"kind":if case=="normal_offset" {"distance"} else {"translated"},"value":lit(1.)});
                legacy["extent"]["side"]["termination"] = json!({"kind":"to_face","face":resolved(json!([face])),"offset":if case=="normal_offset" {
                        let surface=geometry["surfaces"].as_array().unwrap().iter().find(|surface|surface["id"]==face_row["surface"]).unwrap();
                        surface["geometry"]["value"]["normal"]["z"].as_f64().unwrap()*if face_row["sense"]=="forward" {1.} else {-1.}
                    } else {1.}});
            }
        }
        "plane" | "datum" | "datum_start" => {
            let mut c = construction(frame());
            if case.starts_with("datum") {
                c["inputs"] = json!([{"reference":{"kind":"picks","value":pick("feature",D)}}]);
            }
            source["span"]["end"] = json!({"kind":"to_plane","value":c});
            legacy["extent"]["side"]["termination"] = json!({"kind":"to_plane","plane":plane(),"native":"design plane","source":"work_plane"});
            if case == "datum_start" {
                source["origin"] =
                    json!({"kind":"plane","value":source["span"]["end"]["value"].clone()});
                source["span"]["end"] = amount(6.);
                legacy["extent"]["side"]["termination"] = json!({"kind":"blind","length":6.});
                legacy["start"] = json!({"kind":"from_plane","plane":plane(),"native":"design plane","source":"work_plane"});
            }
        }
        "vertex" => {
            let c = json!({"inputs":[{"reference":{"kind":"picks","value":pick("vertex",vertex)}}],"after":[],"resolved_in":{},"resolved":{"x":0.,"y":0.,"z":5.}});
            source["span"]["end"] = json!({"kind":"to_point","value":c});
            legacy["extent"]["side"]["termination"] =
                json!({"kind":"to_vertex","vertex":{"kind":"unresolved"}});
        }
        "start_offset" => {
            source["origin"] = json!({"kind":"offset","value":lit(1.)});
            legacy["start"] = json!({"kind":"offset_profile_plane","offset":1.});
        }
        "draft" => {
            source["draft"] = json!({"end":lit(0.1)});
            legacy["extent"]["side"]["draft"] = json!(0.1);
        }
        "direction" | "datum_direction" => {
            source["direction"] =
                json!({"kind":"along","direction":construction(json!({"x":0.,"y":0.,"z":1.}))});
            legacy["direction"] = json!({"kind":"explicit","vector":{"x":0.,"y":0.,"z":1.}});
            if case == "datum_direction" {
                source["direction"]["direction"] = json!({"inputs":[{"reference":{"kind":"picks","value":pick("feature",D)}}],"after":[],"resolved_in":{},"resolved":{"x":0.,"y":0.,"z":1.}});
            }
        }
        "targets" => {
            if boolean != "new_body" {
                source["output"]["boolean"]["targets"] = {
                    let mut selection = pick("body", body);
                    selection["kind"] = json!("selected");
                    selection
                };
            }
        }
        "thin" | "thin_one" | "thin_offsets" => {
            let entity = "synthetic:model:sketch-entity#2";
            source["profile"] = pick("sketch_entity", entity);
            source["output"]["body"] = json!({"kind":"thin","thickness":match case {
                "thin_one"=>json!({"kind":"one_side","value":{"value":lit(0.5),"side":{"kind":"inside"}}}),
                "thin_offsets"=>json!({"kind":"offsets","value":{"inside":lit(0.5),"outside":lit(0.3)}}),
                _=>json!({"kind":"symmetric","value":lit(0.5)})}});
            legacy["profile"] = json!({"kind":"planar","value":{"kind":"sketch_entities","value":{"sketch":sketch,"entities":[entity]}}});
        }
        _ => {}
    }
    if case == "two_sided_face" {
        source["span"]["start"] = amount(2.);
        legacy["extent"] = json!({"kind":"two_sided","first":legacy["extent"]["side"].clone(),"second":{"termination":{"kind":"blind","length":2.}}});
    }
    if case == "sheet" {
        source["output"]["body"] = json!({"kind":"sheet"});
        legacy["solid"] = json!(false);
    }
    if case == "start_face" {
        source["origin"] =
            json!({"kind":"faces","value":{"faces":pick("face",face),"offset":lit(1.)}});
        legacy["start"] = json!({"kind":"from_face","face":resolved(json!([face])),"offset":1.});
    }
    let row = json!({"id":E,"ordinal":1,"name":"Extrude proof","suppressed":false,"dependencies":[],"outputs":[],"source_properties":{},"source_content":[],"definition":{"kind":"operation","value":{"kind":"extrude","value":legacy}}});
    wire["model"]["features"].as_array_mut().unwrap().push(row);
    wire["design"]["features"][0]["definition"] =
        json!({"operation":{"kind":"sketch","value":sketch}});
    wire["design"]["features"].as_array_mut().unwrap().push(json!({"id":E,"name":"Extrude proof","suppressed":{"kind":"literal","value":false},"definition":{"operation":{"kind":"extrude","value":source}}}));
    wire["design"]["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"feature","value":E}));
    if case.starts_with("datum") {
        wire["design"]["features"].as_array_mut().unwrap().push(json!({"id":D,"definition":{"operation":{"kind":"datum","value":{"element":if case=="datum_direction" {json!({"kind":"axis","value":construction(json!({"origin":{"x":0.,"y":0.,"z":0.},"direction":{"x":0.,"y":0.,"z":1.}}))})} else {json!({"kind":"plane","value":construction(frame())})},"native_options":{},"source_settings":{}}}}}));
        wire["design"]["containers"][0]["value"]["members"]
            .as_array_mut()
            .unwrap()
            .insert(1, json!({"kind":"feature","value":D}));
    }
    let mut evaluations = vec![];
    for id in if case.starts_with("datum") {
        vec![D, E]
    } else {
        vec![E]
    } {
        for side in ["before", "after"] {
            evaluations.push(json!({"id":format!("{id}-{side}"),"scope":"part","status":"current","of":position(id,side),"content":{"base":{"kind":"empty"},"delta":{"records":geometry,"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}}));
        }
    }
    wire["design"]["evaluations"] = json!(evaluations);
    wire
}
#[test]
fn all_extent_and_boolean_rows_match_the_legacy_mapper() {
    for case in [
        "blind",
        "symmetric",
        "two_sided",
        "two_sided_face",
        "through_all",
        "next",
        "last",
        "face",
        "body",
        "offset",
        "normal_offset",
        "plane",
        "datum",
        "vertex",
        "start_offset",
        "start_face",
        "sheet",
        "draft",
        "direction",
        "datum_direction",
        "datum_start",
        "targets",
        "thin",
        "thin_one",
        "thin_offsets",
    ] {
        for boolean in ["new_body", "join", "cut", "intersect"] {
            let wire = fixtures(case, boolean);
            let expected = mapped(wire.clone());
            if matches!(case, "blind" | "thin") && boolean == "new_body" {
                assert!(
                    expected.0["features"]["Ok"]
                        .as_array()
                        .is_some_and(|rows| rows.iter().any(|row| row["type"] == "extrude")),
                    "the {case} proof must rebuild an extrude: {:?}",
                    expected.0
                );
            }
            assert!(!expected.0["parameters"].as_object().unwrap().is_empty());
            assert!(
                !expected.2.is_empty(),
                "the proof must compare nonempty loss rows"
            );
            for design_only in [false, true] {
                let mut input = wire.clone();
                if design_only {
                    input.as_object_mut().unwrap().remove("model");
                }
                let result =
                    read_extrudes(&ReadView::from_test_document(input), "part", |_| vec![]);
                assert_eq!(
                    result.source,
                    Source::Design,
                    "{case}/{boolean}: {:?}",
                    result.fallback
                );
                assert_eq!(result.rows.len(), 1);
                assert_eq!(
                    result.rows[0].operation, wire["model"]["features"][1]["definition"]["value"],
                    "{case}/{boolean}"
                );
                if case == "targets" && boolean != "new_body" {
                    assert_eq!(
                        result.rows[0].evidence["target_bodies"]
                            .as_array()
                            .unwrap()
                            .len(),
                        1
                    );
                }
                let mut actual = wire.clone();
                actual["model"]["features"][1]["definition"]["value"] =
                    result.rows[0].operation.clone();
                assert_eq!(mapped(actual), expected, "{case}/{boolean}");
            }
        }
    }
}
#[test]
fn unresolved_limit_keeps_the_complete_legacy_refusal_and_reason() {
    let mut wire = fixtures("face", "new_body");
    wire["design"]["features"][1]["definition"]["operation"]["value"]["span"]["end"]["value"]
        ["target"] = pick("face", "synthetic:model:face#missing");
    let expected = mapped(wire.clone());
    let baseline = vec![dutchman_core::design_port::Extrude {
        feature: wire["model"]["features"][1].clone(),
        operation: wire["model"]["features"][1]["definition"]["value"].clone(),
        evidence: Value::Null,
    }];
    let result = read_extrudes(&ReadView::from_test_document(wire.clone()), "part", |_| {
        baseline.clone()
    });
    assert_eq!(result.source, Source::Legacy);
    assert_eq!(result.rows, baseline);
    assert!(format!("{:?}", result.fallback).contains("input evaluation"));
    let mut actual = wire;
    actual["model"]["features"][1]["definition"]["value"] = result.rows[0].operation.clone();
    assert_eq!(mapped(actual), expected);
}

#[test]
fn incomplete_shapes_keep_the_scope_baseline_and_specific_reason() {
    for (case, reason) in [
        ("far", "far-side"),
        ("thin", "thickness"),
        ("datum", "datum"),
        ("targets", "input evaluation"),
    ] {
        let mut wire = fixtures(
            match case {
                "thin" => "thin",
                "datum" => "datum",
                "targets" => "targets",
                _ => "face",
            },
            "cut",
        );
        let op = &mut wire["design"]["features"][1]["definition"]["operation"]["value"];
        match case {
            "far" => op["span"]["end"]["value"]["far"] = json!({"kind":"literal","value":true}),
            "thin" => {
                op["output"]["body"]["thickness"] =
                    json!({"kind":"native","value":"source thickness not read"})
            }
            "datum" => {
                op["span"]["end"]["value"]["inputs"][0]["reference"]["value"] =
                    pick("feature", "synthetic:model:feature#missing")
            }
            _ => {
                op["output"]["boolean"]["targets"]["picks"]["value"][0]["resolved"][0]["value"] =
                    json!("synthetic:model:body#missing")
            }
        }
        let expected = mapped(wire.clone());
        let baseline = vec![dutchman_core::design_port::Extrude {
            feature: wire["model"]["features"][1].clone(),
            operation: wire["model"]["features"][1]["definition"]["value"].clone(),
            evidence: Value::Null,
        }];
        let result = read_extrudes(&ReadView::from_test_document(wire.clone()), "part", |_| {
            baseline.clone()
        });
        assert_eq!(result.source, Source::Legacy, "{case}");
        assert_eq!(result.rows, baseline);
        assert!(
            format!("{:?}", result.fallback).contains(reason),
            "{case}: {:?}",
            result.fallback
        );
        wire["model"]["features"][1]["definition"]["value"] = result.rows[0].operation.clone();
        assert_eq!(mapped(wire), expected);
    }
}

#[test]
fn structured_name_without_cached_ids_resolves_in_the_input_evaluation() {
    let mut wire = fixtures("face", "new_body");
    let expected = mapped(wire.clone());
    let pick = &mut wire["design"]["features"][1]["definition"]["operation"]["value"]["span"]
        ["end"]["value"]["target"]["picks"]["value"][0];
    let entity = pick["resolved"][0].clone();
    let name = pick["target"]["value"].clone();
    pick.as_object_mut().unwrap().remove("resolved");
    wire["design"]["evaluations"][0]["content"]["delta"]["names"] = json!([[entity,{"name":name}]]);
    let result = read_extrudes(&ReadView::from_test_document(wire.clone()), "part", |_| {
        panic!("the input name is complete")
    });
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(
        result.rows[0].operation,
        wire["model"]["features"][1]["definition"]["value"]
    );
    wire["model"]["features"][1]["definition"]["value"] = result.rows[0].operation.clone();
    assert_eq!(mapped(wire), expected);
}
