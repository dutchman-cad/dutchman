#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;
use crate::ir_read::Fallback;

fn document(kinds: Vec<Value>) -> Value {
    let features: Vec<_> = kinds
        .into_iter()
        .enumerate()
        .map(|(i, kind)| {
            json!({
                "id":format!("f{i}"), "definition":{"operation":{"kind":"sheet_metal","value":{
                    "kind":kind,"native_options":{},"source_settings":{}
                }}}
            })
        })
        .collect();
    let members: Vec<_> = features
        .iter()
        .map(|f| json!({"kind":"feature","value":f["id"]}))
        .collect();
    json!({"design":{"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":members}}],"features":features}})
}
fn legacy(_: Scope<'_>) -> Vec<Sheet> {
    vec![Sheet {
        feature: json!({"id":"legacy"}),
        operation: json!({"kind":"kept"}),
        input_topologies: Vec::new(),
    }]
}
#[test]
fn design_only_flat_pattern_keeps_the_legacy_noop() {
    let view =
        ReadView::from_test_document(document(vec![json!({"kind":"flat_pattern","value":{}})]));
    let result = read(&view, "part", legacy);
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(result.rows[0].operation["value"]["kind"], "FlatPattern");
}
#[test]
fn incomplete_suffix_discards_the_successful_prefix() {
    let view = ReadView::from_test_document(document(vec![
        json!({"kind":"flat_pattern","value":{}}),
        json!({"kind":"native","value":"Unknown"}),
    ]));
    let result = read(&view, "part", legacy);
    assert_eq!(result.source, Source::Legacy);
    assert_eq!(result.rows, legacy_for_comparison());
    assert!(matches!(result.fallback, Some(Fallback::Incomplete(_))));
}
fn legacy_for_comparison() -> Vec<Sheet> {
    vec![Sheet {
        feature: json!({"id":"legacy"}),
        operation: json!({"kind":"kept"}),
        input_topologies: Vec::new(),
    }]
}
#[test]
fn duplicate_identity_and_native_options_fall_back() {
    let mut wire = document(vec![json!({"kind":"flat_pattern","value":{}})]);
    let f = wire["design"]["features"][0].clone();
    wire["design"]["features"].as_array_mut().unwrap().push(f);
    assert_eq!(
        read(&ReadView::from_test_document(wire), "part", legacy).source,
        Source::Legacy
    );
    let mut wire = document(vec![json!({"kind":"flat_pattern","value":{}})]);
    wire["design"]["features"][0]["definition"]["operation"]["value"]["native_options"] =
        json!({"inventor:unknown":{"kind":"bool","value":{"kind":"literal","value":true}}});
    assert_eq!(
        read(&ReadView::from_test_document(wire), "part", legacy).source,
        Source::Legacy
    );
}
#[test]
fn value_depth_is_bounded_before_deserializing() {
    let mut wire = document(vec![json!({"kind":"flat_pattern","value":{}})]);
    let mut nested = json!(0);
    for _ in 0..20 {
        nested = json!([nested]);
    }
    wire["design"]["features"][0]["extra"] = nested;
    let result = read(&ReadView::from_test_document(wire), "part", legacy);
    assert_eq!(result.source, Source::Legacy);
    assert!(format!("{:?}", result.fallback).contains("deeply"));
}

#[test]
fn missing_and_colliding_scopes_keep_the_whole_baseline() {
    let mut wire = document(vec![json!({"kind":"flat_pattern","value":{}})]);
    wire["design"]["scopes"] = json!([]);
    assert_eq!(
        read(&ReadView::from_test_document(wire.clone()), "part", legacy).fallback,
        Some(Fallback::MissingScope)
    );
    wire["design"]["scopes"] =
        json!([{"definition":"part","roots":["root"]},{"definition":"part","roots":["other"]}]);
    assert_eq!(
        read(&ReadView::from_test_document(wire), "part", legacy).fallback,
        Some(Fallback::AmbiguousScope)
    );
}
#[test]
fn container_cycle_discards_all_rows() {
    let mut wire = document(vec![json!({"kind":"flat_pattern","value":{}})]);
    wire["design"]["containers"][0]["value"]["members"] =
        json!([{"kind":"container","value":"root"}]);
    let result = read(&ReadView::from_test_document(wire), "part", legacy);
    assert_eq!(result.source, Source::Legacy);
    assert_eq!(result.rows, legacy_for_comparison());
}

#[test]
fn native_sheet_cut_discards_a_flat_pattern_prefix() {
    let mut wire = document(vec![
        json!({"kind":"flat_pattern","value":{}}),
        json!({"kind":"flat_pattern","value":{}}),
    ]);
    wire["design"]["features"][1]["definition"]["operation"] = json!({"kind":"extrude","value":{"sheet_cut":{"cut_across_bends":true,"cut_normal_to_flat":true}}});
    let result = read(&ReadView::from_test_document(wire), "part", legacy);
    assert_eq!(result.source, Source::Legacy);
    assert_eq!(result.rows, legacy_for_comparison());
    assert!(format!("{:?}", result.fallback).contains("cut_across_bends"));
}

#[test]
fn wall_reads_literal_thickness_and_reverse_side_from_design_only() {
    let sketch = "synthetic:model:sketch#1";
    let mut wire = document(vec![
        json!({"kind":"flat_pattern","value":{}}),
        json!({"kind":"wall","value":{
            "profile":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch","value":sketch}}]}},
            "thickness":{"kind":"literal","value":1.25},"side":"against"
        }}),
    ]);
    wire["design"]["features"][0]["definition"]["operation"] =
        json!({"kind":"sketch","value":sketch});
    wire["design"]["sketches"] = json!([{"id":sketch,"owner":"f0"}]);
    let result = read(&ReadView::from_test_document(wire), "part", legacy);
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(
        result.rows[0].operation,
        json!({"kind":"sheet_metal_base_flange","value":{"profile":{"kind":"sketch","value":sketch},"thickness":1.25,"side":"reverse"}})
    );
}

#[test]
fn contour_keeps_explicit_entity_order_and_resolved_travel() {
    let sketch = "synthetic:model:sketch#1";
    let a = "synthetic:model:sketch-entity#1";
    let b = "synthetic:model:sketch-entity#2";
    let mut wire = document(vec![
        json!({"kind":"flat_pattern","value":{}}),
        json!({"kind":"contour_flange","value":{
            "profile":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch_entity","value":b}},{"target":{"kind":"sketch_entity","value":a}}]}},
            "extent":{"kind":"between","start":{"kind":"at_origin"},"end":{"kind":"amount","value":{"kind":"literal","value":12.0}}},
            "thickness":{"kind":"one_side","value":{"value":{"kind":"literal","value":2.0},"side":{"kind":"right"}}},
            "bend":{"radius":{"kind":"literal","value":3.0},"radius_side":"inside"},"vertex_bends":[]
        }}),
    ]);
    wire["design"]["features"][0]["definition"]["operation"] =
        json!({"kind":"sketch","value":sketch});
    wire["design"]["sketches"] = json!([{"id":sketch,"owner":"f0","plane":{"kind":"placed","resolved":{"origin":[0,0,0],"x_axis":[1,0,0],"z_axis":[0,0,1]}}}]);
    wire["design"]["sketch_entities"] = json!([{"id":a,"sketch":sketch},{"id":b,"sketch":sketch}]);
    let result = read(&ReadView::from_test_document(wire), "part", legacy);
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(
        result.rows[0]
            .operation
            .pointer("/value/construction/profile/value/entities"),
        Some(&json!([b, a]))
    );
    assert_eq!(
        result.rows[0]
            .operation
            .pointer("/value/construction/direction"),
        Some(&json!({"x":0.0,"y":0.0,"z":1.0}))
    );
}

#[test]
fn line_bend_cannot_impersonate_an_attached_plate_bend() {
    let wire = document(vec![
        json!({"kind":"flat_pattern","value":{}}),
        json!({"kind":"bend","value":{
            "line":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch_entity","value":"synthetic:model:sketch-entity#1"}}]}},
            "angle":{"kind":"literal","value":1.0}
        }}),
    ]);
    let result = read(&ReadView::from_test_document(wire), "part", legacy);
    assert_eq!(result.source, Source::Legacy);
    assert_eq!(result.rows, legacy_for_comparison());
    assert!(format!("{:?}", result.fallback).contains("attached plate"));
}

#[test]
fn native_cut_options_cannot_be_silently_skipped() {
    for flag in ["cut_across_bends", "cut_normal_to_flat"] {
        for arena in ["native_options", "source_settings"] {
            let mut wire = document(vec![
                json!({"kind":"flat_pattern","value":{}}),
                json!({"kind":"flat_pattern","value":{}}),
            ]);
            let mut options = serde_json::Map::new();
            options.insert(
                format!("freecad:{flag}"),
                json!({"kind":"bool","value":{"kind":"literal","value":true}}),
            );
            let mut data = serde_json::Map::new();
            data.insert(arena.into(), Value::Object(options));
            wire["design"]["features"][1]["definition"]["operation"] =
                json!({"kind":"extrude","value":data});
            let result = read(&ReadView::from_test_document(wire), "part", legacy);
            assert_eq!(result.source, Source::Legacy);
            assert_eq!(result.rows, legacy_for_comparison());
        }
    }
}

fn edge_document() -> Value {
    let cube = crate::ir_wire::to_value(&cadmpeg_ir::examples::unit_cube().unwrap()).unwrap();
    let edge = cube["geometry"]["edges"][0]["id"].clone();
    let mut wire = document(vec![json!({"kind":"flange","value":{
        "edges":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"entity","value":{"kind":"generated","value":{"kind":"edge","feature":"synthetic:model:feature#base","index":0}}}}]}},
        "height":{"kind":"distance","value":{"kind":"literal","value":5.0}},
        "angle":{"kind":"literal","value":1.0},"width":{"kind":"full"},
        "bend":{"radius":{"kind":"literal","value":1.0},"radius_side":"inside"},
        "height_datum":"outer_sharp","position":"material_outside"
    }})]);
    let delta = |records| json!({"records":records,"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
    let position = |side| json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":"f0"}}});
    wire["design"]["evaluations"] = json!([
        {"id":"before","scope":"part","status":"current","of":position("before"),"content":{"base":{"kind":"empty"},"delta":delta(cube["geometry"].clone())}},
        {"id":"after","scope":"part","status":"current","of":position("after"),"content":{"base":{"kind":"evaluation","value":"before"},"delta":delta(json!({}))}}
    ]);
    wire["design"]["evaluations"][0]["content"]["delta"]["names"] = json!([[{"kind":"edge","value":edge},{"name":{"kind":"generated","value":{"kind":"edge","feature":"synthetic:model:feature#base","index":0}}}]]);
    wire
}
#[test]
fn edge_flange_reads_only_its_stored_input_geometry() {
    let wire = edge_document();
    let result = read(&ReadView::from_test_document(wire), "part", legacy);
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    let row = &result.rows[0];
    assert_eq!(row.operation["kind"], "sheet_metal_edge_flange");
    assert_eq!(row.operation["value"]["height"]["value"], 5.0);
    assert_eq!(row.input_topologies.len(), 1);
    assert_eq!(row.input_topologies[0]["input_of"], "f0");
    assert_eq!(
        row.input_topologies[0]["edge_geometry"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
#[test]
fn missing_or_stale_flange_states_keep_the_legacy_scope() {
    for stale in [false, true] {
        let mut wire = edge_document();
        if stale {
            wire["design"]["evaluations"][0]["status"] = json!("stale");
        } else {
            wire["design"]["evaluations"] = json!([]);
        }
        let result = read(&ReadView::from_test_document(wire), "part", legacy);
        assert_eq!(result.source, Source::Legacy);
        assert_eq!(result.rows, legacy_for_comparison());
        assert!(format!("{:?}", result.fallback).contains("flange input state"));
    }
}

#[test]
fn ordinary_sheet_cut_preserves_span_direction_and_profile_owner() {
    let sketch = "synthetic:model:sketch#1";
    let mut wire = document(vec![
        json!({"kind":"flat_pattern","value":{}}),
        json!({"kind":"flat_pattern","value":{}}),
    ]);
    wire["design"]["features"][0]["definition"]["operation"] =
        json!({"kind":"sketch","value":sketch});
    wire["design"]["sketches"] = json!([{"id":sketch,"owner":"f0"}]);
    wire["design"]["features"][1]["definition"]["operation"] = json!({"kind":"extrude","value":{
        "profile":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch","value":sketch}}]}},
        "direction":{"kind":"profile_normal","reversed":{"kind":"literal","value":true}},"origin":{"kind":"profile_plane"},
        "span":{"kind":"between","start":{"kind":"at_origin"},"end":{"kind":"through_all"}},
        "output":{"boolean":{"kind":"apply","op":{"kind":"cut"}},"body":{"kind":"solid"}},"native_options":{},"source_settings":{}
    }});
    let result = read(&ReadView::from_test_document(wire.clone()), "part", legacy);
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(
        result.rows[0].operation,
        json!({"kind":"extrude","value":{
            "profile":{"kind":"planar","value":{"kind":"sketch","value":sketch}},"direction":{"kind":"reversed_profile_normal"},"start":{"kind":"profile_plane"},
            "extent":{"kind":"one_sided","side":{"termination":{"kind":"through_all"}}},"op":"cut","solid":true
        }})
    );
    wire["design"]["sketches"][0]["owner"] = json!("f1");
    assert_eq!(
        read(&ReadView::from_test_document(wire), "part", legacy).source,
        Source::Legacy
    );
}

#[test]
fn record_count_cap_precedes_feature_decoding() {
    let mut wire = document(vec![json!({"kind":"flat_pattern","value":{}})]);
    wire["design"]["features"] = json!(vec![Value::Null; 100_001]);
    let result = read(&ReadView::from_test_document(wire), "part", legacy);
    assert_eq!(result.source, Source::Legacy);
    assert!(format!("{:?}", result.fallback).contains("too many features"));
}

#[test]
fn timeline_order_suppression_and_native_provenance_survive_the_read() {
    let mut wire = document(vec![
        json!({"kind":"flat_pattern","value":{}}),
        json!({"kind":"flat_pattern","value":{}}),
    ]);
    wire["design"]["features"][0]["suppressed"] = json!({"kind":"literal","value":true});
    wire["design"]["features"][0]["native_ref"] = json!("synthetic-native-flat");
    let expected = wire["design"]["features"].as_array().unwrap().clone();
    wire["design"]["features"].as_array_mut().unwrap().reverse();
    let result = read(&ReadView::from_test_document(wire), "part", legacy);
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(
        result
            .rows
            .into_iter()
            .map(|row| row.feature)
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn rollback_cannot_be_silently_replayed_to_the_end() {
    let mut wire = document(vec![json!({"kind":"flat_pattern","value":{}})]);
    wire["design"]["containers"][0]["value"]["rollback"] =
        json!({"kind":"before","value":{"kind":"feature","value":"f0"}});
    let result = read(&ReadView::from_test_document(wire), "part", legacy);
    assert_eq!(result.source, Source::Legacy);
    assert_eq!(result.rows, legacy_for_comparison());
    assert!(format!("{:?}", result.fallback).contains("rollback"));
}

#[test]
fn missing_or_ambiguous_input_names_keep_the_legacy_scope() {
    for ambiguous in [false, true] {
        let mut wire = edge_document();
        let delta = &mut wire["design"]["evaluations"][0]["content"]["delta"];
        if ambiguous {
            let edge = delta["records"]["edges"][1]["id"].clone();
            let name = delta["names"][0][1].clone();
            delta["names"]
                .as_array_mut()
                .unwrap()
                .push(json!([{"kind":"edge","value":edge},name]));
        } else {
            delta["names"] = json!([]);
        }
        let result = read(&ReadView::from_test_document(wire), "part", legacy);
        assert_eq!(result.source, Source::Legacy);
        assert_eq!(result.rows, legacy_for_comparison());
        let detail = format!("{:?}", result.fallback);
        assert!(
            detail.contains(if ambiguous { "ambiguous" } else { "absent" }),
            "{detail}"
        );
    }
}
