//! Tests of the bodies only a stored state holds, on synthetic CADIR built in code.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::{consumed_by, input_topology, made_by, topology};
use crate::design_history::tests::{
    blind, construction, cut, datum, design_only, extrude, feature, feature_id, new_body,
    sketch_id, square_sketch, xyz,
};

const SCOPE: &str = "test:design:product-definition#1";

/// The unit cube's geometry with every id renamed, so that it is a body the final geometry
/// does not hold.
fn elsewhere(ir: &CadIr) -> Value {
    let text = serde_json::to_string(&ir.geometry).unwrap();
    serde_json::from_str(&text.replace("synthetic:cube:", "synthetic:earlier:")).unwrap()
}

/// An evaluation of the state after `feature` holding `records`.
fn state(n: u32, feature: u32, records: &Value) -> Value {
    let mut complete = json!(cadmpeg_ir::document::Topology::default());
    complete
        .as_object_mut()
        .unwrap()
        .extend(records.as_object().unwrap().clone());
    let records = &complete;
    json!({
        "id": format!("test:design:evaluation#{n}"), "scope": SCOPE, "status": "current",
        "of": {"kind": "state", "value": {"kind": "after",
            "value": {"kind": "feature", "value": feature_id(feature)}}},
        "content": {"base": {"kind": "empty"}, "delta": {"records": records, "removed": [],
            "names": [], "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}
    })
}

/// The cube, then a cut of it, with the evaluations `evaluations` states.
fn history(evaluations: impl FnOnce(&Value, &Value) -> Vec<Value>) -> CadIr {
    let ir = design_only(
        vec![
            feature(1, "Base", extrude(1, Some(blind(5.0)), new_body())),
            feature(2, "Hole", extrude(2, Some(blind(2.0)), cut())),
        ],
        vec![square_sketch(1, 1), square_sketch(2, 2)],
        None,
    );
    let earlier = elsewhere(&ir);
    let mut nothing = earlier.clone();
    for arena in nothing.as_object_mut().unwrap().values_mut() {
        *arena = json!([]);
    }
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    wire["design"]["evaluations"] = Value::Array(evaluations(&earlier, &nothing));
    crate::ir_wire::from_str(&wire.to_string()).unwrap()
}

#[test]
fn captured_tools_supplement_state_outputs_without_duplicating_bodies() {
    for distinct in [false, true] {
        let ir = history(|earlier, nothing| {
            let tool_records = if distinct {
                serde_json::from_str::<Value>(
                    &serde_json::to_string(earlier)
                        .unwrap()
                        .replace("synthetic:earlier:", "synthetic:tool:"),
                )
                .unwrap()
            } else {
                earlier.clone()
            };
            let mut tool = state(3, 1, &tool_records);
            tool["of"] = json!({"kind":"tool","value":feature_id(1)});
            vec![state(1, 1, earlier), state(2, 2, nothing), tool]
        });
        let made = made_by(&ir, &feature_id(1));
        assert_eq!(made.len(), if distinct { 2 } else { 1 }, "{made:?}");
        assert_eq!(made[0].id, "synthetic:earlier:body#0");
        for body in &made {
            let records = topology(&ir, body).unwrap();
            assert!(records
                .bodies
                .iter()
                .any(|record| record.id.as_str() == body.id));
            assert!(!records.faces.is_empty());
        }
        if distinct {
            assert_eq!(made[1].id, "synthetic:tool:body#0");
        } else {
            assert_eq!(made[0].evaluation, "test:design:evaluation#1");
        }
    }
}

#[test]
fn a_body_only_a_stored_state_holds_is_the_one_its_feature_made() {
    let ir = history(|earlier, nothing| vec![state(1, 1, earlier), state(2, 2, nothing)]);
    let made = made_by(&ir, &feature_id(1));
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(made[0].id, "synthetic:earlier:body#0");
    assert_eq!(made[0].state_of, None);
    // The second feature made nothing: its state holds no body.
    assert!(made_by(&ir, &feature_id(2)).is_empty());
}

#[test]
fn a_body_the_state_before_a_feature_holds_and_after_it_does_not_is_consumed_by_it() {
    let ir = history(|earlier, nothing| vec![state(1, 1, earlier), state(2, 2, nothing)]);
    let consumed = consumed_by(&ir, &feature_id(2));
    assert_eq!(consumed.len(), 1, "{consumed:?}");
    assert_eq!(consumed[0].id, "synthetic:earlier:body#0");
    assert!(consumed_by(&ir, &feature_id(1)).is_empty());
    let records = topology(&ir, &consumed[0]).unwrap();
    assert_eq!(records.bodies.len(), 1);
    assert_eq!(records.bodies[0].id.as_str(), "synthetic:earlier:body#0");
    assert!(!records.faces.is_empty());
}

#[test]
fn no_stored_state_means_no_history_body() {
    let ir = history(|_, _| Vec::new());
    assert!(made_by(&ir, &feature_id(1)).is_empty());
    assert!(consumed_by(&ir, &feature_id(2)).is_empty());
    // Only the state after the consumer is stored: nothing says what it consumed.
    let ir = history(|_, nothing| vec![state(2, 2, nothing)]);
    assert!(consumed_by(&ir, &feature_id(2)).is_empty());
    assert!(made_by(&ir, &feature_id(3)).is_empty());
}

#[test]
fn the_earlier_state_of_a_body_the_final_geometry_still_holds_is_kept_only_when_it_differs() {
    // The same body, the same faces: nothing to keep.
    let same = history(|_, _| Vec::new());
    let geometry = serde_json::to_value(&same.geometry).unwrap();
    let ir = history(|_, nothing| vec![state(1, 1, &geometry), state(2, 2, nothing)]);
    assert!(made_by(&ir, &feature_id(1)).is_empty());
    // The same body with one face fewer: the state a later feature changed.
    let mut fewer = geometry.clone();
    fewer["faces"].as_array_mut().unwrap().pop();
    let ir = history(|_, nothing| vec![state(1, 1, &fewer), state(2, 2, nothing)]);
    let made = made_by(&ir, &feature_id(1));
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(made[0].state_of.as_deref(), Some("synthetic:cube:body#0"));
}

#[test]
fn the_input_topology_of_a_feature_is_the_state_stored_before_it() {
    let ir = history(|earlier, nothing| vec![state(1, 1, earlier), state(2, 2, nothing)]);
    let input = input_topology(&ir, &feature_id(2)).unwrap();
    assert_eq!(input["input_of"], feature_id(2));
    assert_eq!(input["faces"].as_array().unwrap().len(), 6, "{input}");
    assert_eq!(input["edges"].as_array().unwrap().len(), 12);
    let samples = input["edge_geometry"].as_array().unwrap();
    assert_eq!(samples.len(), 12);
    // Each cube edge borders two faces.
    assert!(samples
        .iter()
        .all(|sample| sample["faces"].as_array().unwrap().len() == 2));
    // And names the vertex at each end, apart on an open edge.
    assert!(samples.iter().all(|sample| {
        sample["ends_vertices"]["start"].is_string()
            && sample["ends_vertices"]["start"] != sample["ends_vertices"]["end"]
    }));
    let view = crate::ir_wire::to_value(&ir).unwrap();
    assert_eq!(view["model"]["feature_input_topologies"], json!([input]));
    let again = crate::ir_wire::from_value(view).unwrap();
    assert_eq!(
        input_topology(&again, &feature_id(2)),
        input_topology(&ir, &feature_id(2))
    );
    // The first feature has no stored state before it.
    assert!(input_topology(&ir, &feature_id(1)).is_none());
}

#[test]
fn final_outputs_bind_only_bodies_first_appearing_after_the_feature() {
    let mut ir = history(|_, _| Vec::new());
    let geometry = serde_json::to_value(&ir.geometry).unwrap();
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    wire["design"]["evaluations"] = json!([state(1, 1, &geometry), state(2, 2, &geometry)]);
    ir = crate::ir_wire::from_value(wire).unwrap();
    assert_eq!(
        super::final_outputs(&ir, &feature_id(1)),
        vec!["synthetic:cube:body#0"]
    );
    assert!(super::final_outputs(&ir, &feature_id(2)).is_empty());
    let mut report = crate::Report::default();
    let (rows, _) = crate::design_history::project(&ir, &mut report).unwrap();
    assert_eq!(
        rows["features"][1]["outputs"],
        json!(["synthetic:cube:body#0"])
    );
    assert!(!report
        .losses()
        .iter()
        .any(|loss| loss.code.as_deref() == Some(crate::design_history::CODE_UNBOUND_PARTS)));
}

#[test]
fn indexed_outputs_match_stored_state_bindings() {
    let base = history(|_, _| Vec::new());
    let geometry = serde_json::to_value(&base.geometry).unwrap();
    let ir = history(|_, nothing| vec![state(1, 1, &geometry), state(2, 2, nothing)]);
    let index = super::OutputIndex::new(&ir);
    for id in [feature_id(1), feature_id(2), feature_id(99)] {
        assert_eq!(
            index.final_outputs(&ir, &id),
            super::final_outputs(&ir, &id)
        );
    }
}

#[test]
fn indexed_output_positions_scale_without_changing_order() {
    let ir = design_only(
        (1..=2_000)
            .map(|n| feature(n, "Base", extrude(1, Some(blind(5.0)), new_body())))
            .collect(),
        vec![square_sketch(1, 1)],
        None,
    );
    let index = super::OutputIndex::new(&ir);
    assert_eq!(index.places.len(), 2_000);
    // Check every position against the previous feature, without quadratic reference scans.
    for n in 2..=2_000 {
        let previous = index.places.get(&feature_id(n - 1)).unwrap();
        let current = index.places.get(&feature_id(n)).unwrap();
        assert_eq!(current.before, previous.after);
        assert!(index.final_outputs(&ir, &feature_id(n)).is_empty());
        assert!(index.named_outputs(&feature_id(n)).is_empty());
    }
}

#[test]
fn feature_and_body_reads_share_one_resolution_per_evaluation() {
    let ir = history(|earlier, nothing| vec![state(1, 1, earlier), state(2, 2, nothing)]);
    let index = super::StateIndex::new(&ir);
    let made = index.made_by(&feature_id(1));
    assert_eq!(made, made_by(&ir, &feature_id(1)));
    assert_eq!(
        index.consumed_by(&feature_id(2)),
        consumed_by(&ir, &feature_id(2))
    );
    assert_eq!(index.topology(&made[0]), topology(&ir, &made[0]));
    let first = index.records("test:design:evaluation#1").unwrap();
    let second = index.records("test:design:evaluation#1").unwrap();
    assert!(std::rc::Rc::ptr_eq(&first, &second));
    assert_eq!(index.resolved.borrow().len(), 2);
}

#[test]
fn evaluation_lookup_visits_only_the_requested_position_at_scale() {
    let ir = history(|_, _| Vec::new());
    let scope = ir.design.scopes.first().unwrap();
    let records = serde_json::to_value(cadmpeg_ir::document::Topology::default()).unwrap();
    for n in [64, 256, 1024] {
        let evaluations: Vec<cadmpeg_ir::design::evaluation::Evaluation> = (1..=n)
            .map(|i| serde_json::from_value(state(i, i, &records)).unwrap())
            .collect();
        let index = super::Evaluations::new(&evaluations);
        // Reverse order makes a whole-document scan examine a quadratic number
        // of candidates. Repeated reads model several picks of each feature.
        for i in (1..=n).rev() {
            let position = cadmpeg_ir::design::refs::Position::After(
                cadmpeg_ir::design::refs::Member::Feature(
                    serde_json::from_value(json!(feature_id(i))).unwrap(),
                ),
            );
            for _ in 0..4 {
                let found = index.at(scope, &position).unwrap();
                assert_eq!(found.id.as_str(), format!("test:design:evaluation#{i}"));
                assert!(std::ptr::eq(
                    found,
                    *index.ids.get(found.id.as_str()).unwrap()
                ));
            }
        }
        assert_eq!(index.visited.get(), n as usize * 4);
    }
}

#[test]
fn evaluation_indexes_keep_the_first_matching_duplicate() {
    let ir = history(|_, _| Vec::new());
    let scope = ir.design.scopes.first().unwrap();
    let records = serde_json::to_value(cadmpeg_ir::document::Topology::default()).unwrap();
    let mut no_content = state(1, 1, &records);
    no_content.as_object_mut().unwrap().remove("content");
    let evaluations = vec![
        serde_json::from_value(no_content).unwrap(),
        serde_json::from_value(state(1, 1, &records)).unwrap(),
        serde_json::from_value(state(2, 1, &records)).unwrap(),
    ];
    let index = super::Evaluations::new(&evaluations);
    let position =
        cadmpeg_ir::design::refs::Position::After(cadmpeg_ir::design::refs::Member::Feature(
            serde_json::from_value(json!(feature_id(1))).unwrap(),
        ));
    assert!(std::ptr::eq(
        index.at(scope, &position).unwrap(),
        &evaluations[1]
    ));
    assert!(std::ptr::eq(
        *index.ids.get("test:design:evaluation#1").unwrap(),
        &evaluations[0]
    ));
}

#[test]
fn historical_output_bindings_require_the_producers_stored_geometry() {
    for captured in [false, true] {
        let ir = history(|earlier, nothing| {
            if captured {
                vec![state(1, 1, earlier), state(2, 2, nothing)]
            } else {
                Vec::new()
            }
        });
        let mut wire = serde_json::to_value(&ir).unwrap();
        wire["design"]["names"] = json!([[{"kind":"body","value":"synthetic:earlier:body#0"},
            {"name":{"kind":"generated","value":{"kind":"body","feature":feature_id(1),"role":{"kind":"body"}}}}]]);
        let ir = crate::ir_wire::from_value(wire).unwrap();
        let (rows, _) = crate::design_history::project(&ir, &mut crate::Report::default()).unwrap();
        let base = rows["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == feature_id(1))
            .unwrap();
        assert_eq!(
            base["outputs"],
            if captured {
                json!(["synthetic:earlier:body#0"])
            } else {
                json!([])
            }
        );
    }
}

/// The Base Feature's evaluation is in one stream/scope; the blend and an
/// intervening unevaluated feature are in another nested stream of the same product.
fn cross_stream_blend() -> Value {
    let ir = crate::design_history::tests::two_scopes(
        vec![
            feature(1, "Base", extrude(1, Some(blind(5.0)), new_body())),
            feature(
                2,
                "Unevaluated",
                crate::design_history::tests::native("test:edit"),
            ),
            feature(
                3,
                "Fillet",
                json!({"kind":"fillet","value":{
                "sets":[{"kind":"edges","edges":{"at":{"kind":"input"},
                    "picks":{"kind":"named","value":[{"target":{"kind":"feature_result","value":feature_id(1)},
                        "resolved":[{"kind":"edge","value":"synthetic:earlier:edge#0"}]}]}},
                    "section":{"size":{"kind":"radius","value":{"kind":"literal","value":1.0}}},
                    "hold":[null,null]}],
                "controls":{"corners":[],"limits":[],"transitions":[]},
                "native_options":{},"source_settings":{}}}),
            ),
        ],
        vec![square_sketch(1, 1)],
        &[2, 3],
    );
    let records = elsewhere(&ir);
    let edge = records["edges"][0]["id"].clone();
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    wire["design"]["features"][2]["definition"]["operation"]["value"]["sets"][0]["edges"]
        ["picks"]["value"][0]["resolved"][0]["value"] = edge;
    // Separate streams of one product share checkpoints; different product
    // definitions have isolated evaluation states.
    wire["design"]["scopes"].as_array_mut().unwrap().truncate(1);
    wire["design"]["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"container","value":"test:design:container#2"}));
    wire["design"]["evaluations"] = json!([state(1, 1, &records)]);
    wire
}

fn projected_blend(wire: Value) -> Value {
    let ir = crate::ir_wire::from_value(wire).unwrap();
    let (rows, _) = crate::design_history::project(&ir, &mut crate::Report::default()).unwrap();
    rows["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == feature_id(3))
        .unwrap()["definition"]["value"]
        .clone()
}

#[test]
fn blend_input_uses_the_nearest_global_evaluation_across_streams() {
    let wire = cross_stream_blend();
    let edge =
        wire["design"]["evaluations"][0]["content"]["delta"]["records"]["edges"][0]["id"].clone();
    let operation = projected_blend(wire.clone());
    assert_eq!(operation["kind"], "fillet", "{operation}");
    assert_eq!(
        operation["value"]["groups"][0]["edges"]["value"]["edges"],
        json!([edge])
    );
    // An evaluation at or after the consumer cannot supply its input, even if it
    // contains exactly the requested ids.
    let mut only_later = wire.clone();
    only_later["design"]["evaluations"][0]["of"]["value"]["value"]["value"] = json!(feature_id(3));
    only_later["design"]["evaluations"][0]["scope"] = json!("test:design:product-definition#1");
    assert_eq!(projected_blend(only_later)["kind"], "native");
    let mut missing_ids = wire.clone();
    missing_ids["design"]["features"][2]["definition"]["operation"]["value"]["sets"][0]["edges"]
        ["picks"]["value"][0]["resolved"][0]["value"] = json!("test:brep:edge#missing");
    assert_eq!(projected_blend(missing_ids)["kind"], "native");
    // A newer evaluated boundary supersedes the old one. Never search farther
    // back just to find ids that are absent from the nearest state.
    let mut nearer = wire;
    let geometry =
        serde_json::to_value(cadmpeg_ir::examples::unit_cube().unwrap().geometry).unwrap();
    let mut evaluation = state(2, 2, &geometry);
    evaluation["scope"] = json!("test:design:product-definition#1");
    nearer["design"]["evaluations"]
        .as_array_mut()
        .unwrap()
        .push(evaluation);
    assert_eq!(projected_blend(nearer)["kind"], "native");
}

#[test]
fn pinned_capture_cannot_supply_a_body_before_its_new_body_extrude() {
    let ir = history(|_, _| Vec::new());
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    let geometry = serde_json::to_value(&ir.geometry).unwrap();
    let root = wire["design"]["scopes"][0]["roots"][0].clone();
    let body = geometry["bodies"][0]["id"].clone();
    wire["design"]["names"] = json!([[{"kind":"body","value":body},
        {"name":{"kind":"generated","value":{"kind":"body","feature":feature_id(1),
        "role":{"kind":"body"},"index":0}}}]]);
    let mut captured = state(77, 1, &geometry);
    captured["of"]["value"] = json!({"kind":"start","value":root});
    wire["design"]["evaluations"] = json!([captured]);
    let early = crate::ir_wire::from_value(wire.clone()).unwrap();
    let at = json!({"kind":"pinned","value":{"kind":"start","value":root}});
    assert!(super::StateIndex::new(&early)
        .pinned_input_topology(&feature_id(2), &at)
        .is_none());

    // The identical geometry is admissible once its producer has executed.
    let at = json!({"kind":"pinned","value":{"kind":"after","value":{"kind":"feature","value":feature_id(1)}}});
    wire["design"]["evaluations"][0]["of"]["value"] = at["value"].clone();
    let after = crate::ir_wire::from_value(wire).unwrap();
    assert!(super::StateIndex::new(&after)
        .pinned_input_topology(&feature_id(2), &at)
        .is_some());
}

#[test]
fn pinned_blend_input_honors_the_exact_position_without_fallback() {
    let mut wire = cross_stream_blend();
    let at = json!({"kind":"pinned","value":{"kind":"after","value":{"kind":"feature","value":feature_id(1)}}});
    wire["design"]["features"][2]["definition"]["operation"]["value"]["sets"][0]["edges"]["at"] =
        at;
    let geometry =
        serde_json::to_value(cadmpeg_ir::examples::unit_cube().unwrap().geometry).unwrap();
    let mut evaluation = state(2, 2, &geometry);
    evaluation["scope"] = json!("test:design:product-definition#1");
    wire["design"]["evaluations"]
        .as_array_mut()
        .unwrap()
        .push(evaluation);
    assert_eq!(projected_blend(wire.clone())["kind"], "fillet");
    // The pin exists, but its geometry has none of the requested ids.
    wire["design"]["features"][2]["definition"]["operation"]["value"]["sets"][0]["edges"]["at"]
        ["value"]["value"]["value"] = json!(feature_id(2));
    assert_eq!(projected_blend(wire.clone())["kind"], "native");
    // Removing the pinned evaluation must not fall back to the older Base Feature.
    wire["design"]["evaluations"].as_array_mut().unwrap().pop();
    assert_eq!(projected_blend(wire)["kind"], "native");
}

#[test]
fn blend_input_refuses_ambiguous_boundaries_and_future_pins() {
    let wire = cross_stream_blend();
    let mut ambiguous = wire.clone();
    let mut duplicate = ambiguous["design"]["evaluations"][0].clone();
    duplicate["id"] = json!("test:design:evaluation#2");
    ambiguous["design"]["evaluations"]
        .as_array_mut()
        .unwrap()
        .push(duplicate);
    assert_eq!(projected_blend(ambiguous.clone())["kind"], "native");

    let at = json!({"kind":"pinned","value":{"kind":"after","value":{"kind":"feature","value":feature_id(1)}}});
    ambiguous["design"]["features"][2]["definition"]["operation"]["value"]["sets"][0]["edges"]
        ["at"] = at.clone();
    assert_eq!(projected_blend(ambiguous)["kind"], "native");

    let mut future = wire;
    future["design"]["features"][2]["definition"]["operation"]["value"]["sets"][0]["edges"]["at"] =
        at;
    future["design"]["features"][2]["definition"]["operation"]["value"]["sets"][0]["edges"]["at"]
        ["value"]["value"]["value"] = json!(feature_id(3));
    future["design"]["evaluations"][0]["of"]["value"]["value"]["value"] = json!(feature_id(3));
    future["design"]["evaluations"][0]["scope"] = json!("test:design:product-definition#1");
    assert_eq!(projected_blend(future)["kind"], "native");
}

#[test]
fn current_base_delta_samples_unranged_line_edges_for_bounded_blends() {
    let mut wire = cross_stream_blend();
    let mut records =
        serde_json::to_value(cadmpeg_ir::examples::unit_cube().unwrap().geometry).unwrap();
    // SolidWorks evaluation deltas retain curve carriers and endpoint vertices,
    // but omit parameter intervals. Keep the face loops and coedge adjacency.
    for edge in records["edges"].as_array_mut().unwrap() {
        let curve = edge["carrier"]["curve"].clone();
        edge["carrier"] = json!({"curve":curve});
    }
    let edge = records["edges"][0]["id"].clone();
    let mut evaluation = state(1, 1, &records);
    evaluation["content"]["base"] = json!({"kind":"current","value":{
        "kind":"after","value":{"kind":"feature","value":feature_id(1)}}});
    wire["design"]["evaluations"] = json!([evaluation]);
    // Declare which history position the scope's current geometry represents.
    wire["design"]["scopes"][0]["current"] = json!([{
        "at":{"kind":"after","value":{"kind":"feature","value":feature_id(1)}},
        "bodies":["synthetic:cube:body#0"],"poses":[],"status":"current"}]);
    let ir = crate::ir_wire::from_str(&wire.to_string()).unwrap();
    let evaluation = ir.design.evaluations.first().unwrap();
    let resolved = ir.resolved_evaluation_state(
        &evaluation.id,
        &cadmpeg_core::decode::ResourceLimits::default(),
    );
    assert!(resolved.is_ok(), "{resolved:?}");
    let input = input_topology(&ir, &feature_id(3)).unwrap();
    assert_eq!(input["edge_geometry"].as_array().unwrap().len(), 12);
    let chosen = input["edge_geometry"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["edge"] == edge)
        .unwrap();
    assert_eq!(chosen["faces"].as_array().unwrap().len(), 2);
    let face_name = |i: usize| {
        json!({"kind":"generated","value":{
        "kind":"face","feature":feature_id(1),"role":{"kind":"side"},
        "generator":{"kind":"sketch_entity","value":format!("test:sketch:entity#{i}")}}})
    };
    let faces = records["faces"].as_array().unwrap();
    let names: Vec<_> = faces
        .iter()
        .enumerate()
        .map(|(i, f)| json!([{"kind":"face","value":f["id"]},{"name":face_name(i)}]))
        .collect();
    wire["design"]["evaluations"][0]["content"]["delta"]["names"] = json!(names);
    let beside = chosen["faces"].as_array().unwrap();
    let adjacent: Vec<_> = faces
        .iter()
        .enumerate()
        .filter(|(_, f)| beside.contains(&f["id"]))
        .map(|(i, _)| face_name(i))
        .collect();
    let ends: Vec<_> = faces
        .iter()
        .enumerate()
        .filter(|(_, f)| !beside.contains(&f["id"]))
        .take(2)
        .map(|(i, _)| face_name(i))
        .collect();
    wire["design"]["features"][2]["definition"]["operation"]["value"]["sets"][0]["edges"]
        ["picks"]["value"][0] = json!({"target":{"kind":"entity","value":{"kind":"bounded","value":{"faces":adjacent,"ends":ends}}},
            "resolved":[{"kind":"edge","value":edge}]});
    let projected = projected_blend(wire);
    assert_eq!(projected["kind"], "fillet", "{projected}");
    assert_eq!(
        projected["value"]["groups"][0]["edges"]["kind"],
        "historical"
    );
}

#[test]
fn input_topology_keeps_native_only_edge_names() {
    let native = json!({"codec":"synthetic","value":{"kind":"text","value":"edge pick"}});
    let ir = history(|earlier, nothing| {
        let mut before = state(1, 1, earlier);
        let edge = earlier["edges"][0]["id"].clone();
        before["content"]["delta"]["names"] = json!([
            [{"kind":"edge","value":edge}, {"native":native}]
        ]);
        vec![before, state(2, 2, nothing)]
    });
    let input = input_topology(&ir, &feature_id(2)).unwrap();
    let rows = input["entity_names"].as_array().unwrap();
    assert!(rows.iter().any(|row| row["native"] == native));
}

#[test]
fn every_input_topology_consumer_requests_the_recorded_previous_state() {
    // Synthetic CADIR supplies the same recorded cube to each consumer. Operation
    // payloads are irrelevant to admission, so vary only the projected kind here.
    let ir = history(|earlier, nothing| vec![state(1, 1, earlier), state(2, 2, nothing)]);
    for kind in [
        "datum",
        "extrude",
        "sweep",
        "loft",
        "revolve",
        "hole",
        "fillet",
        "chamfer",
        "shell",
        "draft",
        "offset",
        "sheet_metal",
        "move_faces",
        "delete_faces",
        "replace_faces",
        "split",
        "pattern",
    ] {
        let mut wire = crate::ir_wire::to_value(&ir).unwrap();
        wire["design"]["features"][1]["definition"]["operation"]["kind"] = json!(kind);
        let plan = crate::design_history::Plan::new(&wire["design"]).unwrap();
        assert!(plan.reads_input_topology(&feature_id(2)), "{kind}");
        let index = super::StateIndex::new(&ir);
        let input = if kind == "pattern" {
            index.input_bodies(&feature_id(2))
        } else {
            index.input_topology(&feature_id(2))
        }
        .unwrap();
        assert_eq!(
            input["bodies"],
            json!(["synthetic:earlier:body#0"]),
            "{kind}"
        );
    }
}

#[test]
fn replace_faces_uses_the_previous_recorded_state_and_refuses_two_candidates() {
    for ambiguous in [false, true] {
        let mut ir = history(|earlier, nothing| {
            let mut evaluations = vec![state(1, 1, earlier), state(2, 2, nothing)];
            if ambiguous {
                evaluations.push(state(3, 1, earlier));
            }
            evaluations
        });
        let unambiguous =
            history(|earlier, nothing| vec![state(1, 1, earlier), state(2, 2, nothing)]);
        let face = input_topology(&unambiguous, &feature_id(2)).unwrap()["faces"][0].clone();
        let faces = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"entity","value":{"kind":"generated","value":{
                "kind":"face","feature":feature_id(1)}}},"resolved":[{"kind":"face","value":face}]
        }]}});
        let mut wire = crate::ir_wire::to_value(&ir).unwrap();
        wire["design"]["features"][1]["definition"]["operation"] = json!({
            "kind":"replace_faces","value":{"faces":faces,"replacement":faces,"native_options":{},"source_settings":{}}
        });
        ir = crate::ir_wire::from_value(wire).unwrap();
        let mut report = crate::Report::default();
        let (rows, _) = crate::design_history::project(&ir, &mut report).unwrap();
        let inputs = rows["feature_input_topologies"].as_array().unwrap();
        assert_eq!(inputs.len(), usize::from(!ambiguous), "{rows}");
        let wire = crate::ir_wire::to_value(&ir).unwrap();
        let mut plan = crate::design_history::Plan::new(&wire["design"]).unwrap();
        plan.input_topologies = inputs.clone();
        let result = crate::design_history::body::historical(Some(&faces), &feature_id(2), &plan);
        if ambiguous {
            assert_eq!(result.unwrap_err(), "its input topology is missing");
        } else {
            assert_eq!(result.unwrap()["value"]["faces"], json!([face]));
        }
    }
}

#[test]
fn unread_join_uses_one_changed_body_in_adjacent_cadir_states() {
    // Synthetic cube topology only. A retained face and an added face witness
    // the joined body; an independent renamed cube must remain untouched.
    for (two_bodies, touch_both) in [(false, false), (true, false), (true, true)] {
        let ir = history(|earlier, _| {
            let mut before = earlier.clone();
            if two_bodies {
                let second: Value = serde_json::from_str(
                    &earlier
                        .to_string()
                        .replace("synthetic:earlier:", "synthetic:second:"),
                )
                .unwrap();
                for (arena, rows) in second.as_object().unwrap() {
                    before[arena]
                        .as_array_mut()
                        .unwrap()
                        .extend(rows.as_array().unwrap().clone());
                }
            }
            let mut after = before.clone();
            let faces = after["faces"].as_array_mut().unwrap();
            let mut added = faces[0].clone();
            added["id"] = json!("synthetic:joined:face#1");
            faces.push(added);
            if touch_both {
                let mut added = faces
                    .iter()
                    .find(|face| {
                        face["id"]
                            .as_str()
                            .unwrap()
                            .starts_with("synthetic:second:")
                    })
                    .unwrap()
                    .clone();
                added["id"] = json!("synthetic:joined:face#2");
                faces.push(added);
            }
            vec![state(1, 1, &before), state(2, 2, &after)]
        });
        let target = super::StateIndex::new(&ir).unique_join(&feature_id(2));
        assert_eq!(
            target.as_deref(),
            if touch_both {
                None
            } else {
                Some("synthetic:earlier:body#0")
            }
        );
    }
}

/// A cube feature, `between` members that leave the bodies as they are, then a cut. The state
/// after the cube is stored; the cut is the last feature.
fn input_after_of_cut_after(between: Vec<Value>) -> Option<String> {
    let consumer = between.len() as u32 + 2;
    let mut features = vec![feature(1, "Base", extrude(1, Some(blind(5.0)), new_body()))];
    features.extend(between);
    features.push(feature(
        consumer,
        "Hole",
        extrude(2, Some(blind(2.0)), cut()),
    ));
    let ir = design_only(
        features,
        vec![square_sketch(1, 1), square_sketch(2, consumer)],
        None,
    );
    let earlier = elsewhere(&ir);
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    wire["design"]["evaluations"] = json!([state(1, 1, &earlier)]);
    let ir = crate::ir_wire::from_str(&wire.to_string()).unwrap();
    let input = input_topology(&ir, &feature_id(consumer)).unwrap();
    input["input_after"].as_str().map(str::to_owned)
}

fn sketch_feature(n: u32) -> Value {
    feature(
        n,
        "Section",
        json!({"kind": "sketch", "value": sketch_id(2)}),
    )
}

fn plane_feature(n: u32) -> Value {
    let plane = construction(
        json!({"origin": xyz([0.0; 3]), "normal": xyz([0.0, 0.0, 1.0]),
        "x_axis": xyz([1.0, 0.0, 0.0])}),
    );
    datum(n, "Plane", "plane", plane)
}

#[test]
fn input_after_names_the_feature_right_before_the_consumer() {
    assert_eq!(input_after_of_cut_after(Vec::new()), Some(feature_id(1)));
}

#[test]
fn input_after_skips_a_sketch_between_the_feature_and_the_consumer() {
    assert_eq!(
        input_after_of_cut_after(vec![sketch_feature(2)]),
        Some(feature_id(1))
    );
}

#[test]
fn input_after_skips_planes_and_sketches_between_the_feature_and_the_consumer() {
    assert_eq!(
        input_after_of_cut_after(vec![plane_feature(2), sketch_feature(3)]),
        Some(feature_id(1))
    );
}

#[test]
fn input_after_is_unset_when_only_sketches_come_before_the_consumer() {
    // The state stored after the cube is not this feature's input: nothing precedes it.
    let ir = design_only(
        vec![
            sketch_feature(1),
            feature(2, "Hole", extrude(2, Some(blind(2.0)), cut())),
        ],
        vec![square_sketch(2, 1)],
        None,
    );
    let earlier = elsewhere(&ir);
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    wire["design"]["evaluations"] = json!([state(1, 1, &earlier)]);
    let ir = crate::ir_wire::from_str(&wire.to_string()).unwrap();
    let input = input_topology(&ir, &feature_id(2)).unwrap();
    assert!(input.get("input_after").is_none(), "{input}");
}

#[test]
fn datums_do_not_claim_bodies_or_resolve_output_snapshots() {
    let ir = history(|earlier, nothing| vec![state(1, 1, earlier), state(2, 2, nothing)]);
    let mut wire = serde_json::to_value(&ir).unwrap();
    wire["design"]["features"][0]["definition"]["operation"] =
        plane_feature(1)["definition"]["operation"].clone();
    let ir = crate::ir_wire::from_value(wire).unwrap();
    let index = super::StateIndex::new(&ir);
    let id = feature_id(1);
    assert!(index.made_by(&id).is_empty());
    assert!(index.final_outputs(&id).is_empty());
    assert!(index.named_outputs(&id).is_empty());
    assert!(index.unique_join(&id).is_none());
    assert!(index.resolved.borrow().is_empty());
}

#[test]
fn design_history_empty_deltas_share_base_state() {
    let ir = history(|records, nothing| {
        let base = state(1, 1, records);
        let mut first = state(2, 2, nothing);
        first["content"]["base"] =
            json!({"kind": "evaluation", "value": "test:design:evaluation#1"});
        let mut second = state(3, 2, nothing);
        second["content"]["base"] =
            json!({"kind": "evaluation", "value": "test:design:evaluation#2"});
        vec![base, first, second]
    });
    let index = super::StateIndex::new(&ir);
    let last = index.resolve(&ir.design.evaluations[2]).unwrap();
    for evaluation in &ir.design.evaluations {
        let stored = index.resolve(evaluation).unwrap();
        assert!(std::rc::Rc::ptr_eq(&last, &stored));
        assert_eq!(last.state, stored.state);
        let original = ir
            .resolved_evaluation_state(
                &evaluation.id,
                &cadmpeg_core::decode::ResourceLimits::default(),
            )
            .unwrap();
        assert_eq!(*stored.state, original);
    }
    assert_eq!(index.resolver.borrow().stats().applied_deltas, 1);
}

#[test]
fn design_history_empty_delta_cycles_are_not_states() {
    let mut ir = history(|_, nothing| vec![state(1, 1, nothing), state(2, 2, nothing)]);
    let first = ir.design.evaluations[0].id.clone();
    let second = ir.design.evaluations[1].id.clone();
    ir.design.evaluations[0].content.as_mut().unwrap().base =
        cadmpeg_ir::design::evaluation::StateBase::Evaluation(second);
    ir.design.evaluations[1].content.as_mut().unwrap().base =
        cadmpeg_ir::design::evaluation::StateBase::Evaluation(first);
    let index = super::StateIndex::new(&ir);
    assert!(index.resolve(&ir.design.evaluations[0]).is_none());
}

#[test]
fn design_history_empty_delta_cache_is_bounded() {
    let ir = history(|records, nothing| {
        let mut evaluations = vec![state(1, 1, records)];
        for n in 2..=70 {
            let mut evaluation = state(n, 2, nothing);
            evaluation["content"]["base"] =
                json!({"kind": "evaluation", "value": format!("test:design:evaluation#{}", n - 1)});
            evaluations.push(evaluation);
        }
        evaluations
    });
    let index = super::StateIndex::new(&ir);
    for evaluation in &ir.design.evaluations {
        assert!(index.resolve(evaluation).is_some());
        assert!(index.resolved.borrow().len() <= 64);
    }
    assert_eq!(index.resolver.borrow().stats().applied_deltas, 1);
}

#[test]
fn design_history_duplicate_evaluation_ids_keep_first_record() {
    let mut ir = history(|records, nothing| vec![state(1, 1, records), state(2, 2, nothing)]);
    ir.design.evaluations[1].id = ir.design.evaluations[0].id.clone();
    let index = super::StateIndex::new(&ir);
    let duplicate = index.resolve(&ir.design.evaluations[1]).unwrap();
    let original = ir
        .resolved_evaluation_state(
            &ir.design.evaluations[0].id,
            &cadmpeg_core::decode::ResourceLimits::default(),
        )
        .unwrap();
    assert_eq!(*duplicate.state, original);
}

#[test]
fn exact_input_position_survives_a_shared_traversal_boundary() {
    let ir = history(|earlier, nothing| vec![state(1, 1, earlier), state(2, 2, nothing)]);
    let mut index = super::StateIndex::new(&ir);
    let place = index.outputs.places.get(&feature_id(2)).unwrap();
    let position = place.before.clone();
    let rank = *index
        .outputs
        .positions
        .get(&(SCOPE.to_owned(), position.clone()))
        .unwrap();
    // Model two container positions sharing this traversal boundary. The
    // rank alone is ambiguous; the exact stored position remains unique.
    index
        .input_evaluations
        .insert((SCOPE.to_owned(), rank), None);
    assert!(index.input_topology(&feature_id(2)).is_some());
    // Two evaluations of the exact position must still be refused.
    index
        .pinned_evaluations
        .insert((SCOPE.to_owned(), position), None);
    assert!(index.input_topology(&feature_id(2)).is_none());
}

#[test]
fn missing_feature_members_refuse_without_structural_proof() {
    for position in [0, 1] {
        let mut ir = history(|earlier, _| vec![state(1, 1, earlier)]);
        let missing = serde_json::from_value(json!({
            "kind": "feature", "value": "f3d:design:timeline-item#42"
        }))
        .unwrap();
        let cadmpeg_ir::design::container::Container::Ordered { members, .. } =
            ir.design.containers.first_mut().unwrap()
        else {
            panic!("synthetic history must have an ordered container");
        };
        members.insert(position, missing);
        let design = crate::ir_wire::to_value(&ir).unwrap();
        assert!(crate::design_history::Plan::new(&design["design"]).is_err());
    }
}

#[test]
fn input_topology_resolves_a_long_chain_of_stored_evaluations() {
    let ir = history(|earlier, _| {
        let mut evaluations = vec![state(1, 1, earlier)];
        for n in 2..=40 {
            let mut evaluation = state(n, 1, &json!({}));
            evaluation["content"] = json!({
                "base": {"kind":"evaluation", "value":format!("test:design:evaluation#{}", n - 1)},
                "delta": {"records":cadmpeg_ir::document::Topology::default(), "removed":[], "names":[], "owners":{},
                    "members":{}, "instance_bodies":[], "poses":[]}
            });
            // Only the last checkpoint is the consumer's exact input position.
            evaluations.last_mut().unwrap()["of"] = json!({"kind":"tool","value":feature_id(1)});
            evaluations.push(evaluation);
        }
        evaluations
    });
    let input = input_topology(&ir, &feature_id(2)).unwrap();
    assert_eq!(input["faces"].as_array().unwrap().len(), 6);
    assert_eq!(input["edges"].as_array().unwrap().len(), 12);
}

#[test]
fn input_evaluations_isolate_scopes_at_the_same_boundary() {
    let ir = history(|earlier, _| vec![state(1, 1, earlier)]);
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    let second_scope = "test:design:product-definition#0";
    let mut scope = wire["design"]["scopes"][0].clone();
    scope["definition"] = json!(second_scope);
    wire["design"]["scopes"].as_array_mut().unwrap().push(scope);
    let mut evaluation = wire["design"]["evaluations"][0].clone();
    evaluation["id"] = json!("test:design:evaluation#2");
    evaluation["scope"] = json!(second_scope);
    wire["design"]["evaluations"]
        .as_array_mut()
        .unwrap()
        .push(evaluation.clone());
    let ir: CadIr = crate::ir_wire::from_str(&wire.to_string()).unwrap();
    let mut index = super::StateIndex::new(&ir);
    assert!(index.input_topology(&feature_id(2)).is_some());
    for scope in [SCOPE, second_scope] {
        let bucket = index
            .input_evaluations
            .iter()
            .find(|((definition, _), _)| definition == scope)
            .unwrap()
            .1;
        assert_eq!(bucket.unwrap().scope.as_str(), scope);
        index.outputs.places.get_mut(&feature_id(2)).unwrap().scope = ir
            .design
            .scopes
            .iter()
            .find(|s| s.definition.as_str() == scope)
            .unwrap();
        assert_eq!(
            index
                .input_evaluation(&feature_id(2), None)
                .unwrap()
                .scope
                .as_str(),
            scope
        );
        assert!(index.input_topology(&feature_id(2)).is_some());
    }
    evaluation["id"] = json!("test:design:evaluation#3");
    wire["design"]["evaluations"]
        .as_array_mut()
        .unwrap()
        .push(evaluation);
    // Make the duplicated scope the selected scope too.
    wire["design"]["scopes"].as_array_mut().unwrap().reverse();
    let ir: CadIr = crate::ir_wire::from_str(&wire.to_string()).unwrap();
    let index = super::StateIndex::new(&ir);
    assert!(index.input_topology(&feature_id(2)).is_none());
    assert_eq!(
        index.input_failure(&feature_id(2)),
        "ambiguous evaluations for its input"
    );
}

#[test]
fn missing_input_diagnostics_distinguish_lookup_and_resolution() {
    let ir = history(|_, _| vec![]);
    let index = super::StateIndex::new(&ir);
    assert_eq!(
        index.input_failure(&feature_id(2)),
        "no evaluation found for its input"
    );
    let ir = history(|earlier, _| {
        let mut evaluation = state(1, 1, earlier);
        evaluation["content"]["base"] =
            json!({"kind":"evaluation","value":"test:design:evaluation#missing"});
        vec![evaluation]
    });
    let index = super::StateIndex::new(&ir);
    let reason = index.input_failure(&feature_id(2));
    assert!(reason.contains("could not resolve"), "{reason}");
    assert!(
        reason.contains("test:design:evaluation#missing"),
        "{reason}"
    );
}

#[test]
fn shared_checkpoint_resolver_requires_current_base() {
    let mut wire = cross_stream_blend();
    let records =
        serde_json::to_value(cadmpeg_ir::examples::unit_cube().unwrap().geometry).unwrap();
    let position = json!({"kind":"after","value":{"kind":"feature","value":feature_id(1)}});
    let mut evaluation = state(1, 1, &json!({}));
    evaluation["content"]["base"] = json!({"kind":"current","value":position});
    evaluation["content"]["delta"] = json!(cadmpeg_ir::design::evaluation::StateDelta::default());
    wire["design"]["evaluations"] = json!([evaluation]);
    wire["geometry"] = records.clone();
    for present in [true, false] {
        wire["design"]["scopes"][0]["current"] = if present {
            json!([{"at":position,"bodies":[records["bodies"][0]["id"]],"poses":[],"status":"current"}])
        } else {
            json!([])
        };
        let ir = crate::ir_wire::from_str(&wire.to_string()).unwrap();
        let index = super::StateIndex::new(&ir);
        let result = index.records(ir.design.evaluations.first().unwrap().id.as_str());
        if present {
            assert_eq!(
                serde_json::to_value(result.unwrap().as_ref()).unwrap(),
                records
            );
        } else {
            assert!(
                result.is_none(),
                "A missing current base supplies no checkpoint evidence"
            );
        }
    }
}

#[test]
fn large_multiscope_blend_samples_the_complete_selected_body() {
    let mut wire = cross_stream_blend();
    // Store the checkpoint in the consumer's second scope, after its preceding member.
    wire["design"]["evaluations"][0]["scope"] = wire["design"]["scopes"][1]["definition"].clone();
    wire["design"]["evaluations"][0]["of"]["value"]["value"]["value"] = json!(feature_id(2));
    let checkpoint = &mut wire["design"]["evaluations"][0]["content"]["delta"]["records"];
    let mut inner = checkpoint["loops"][0].clone();
    inner["id"] = json!("synthetic:earlier:inner-loop");
    let outer = checkpoint["faces"][0]["loops"]["loops"][0].clone();
    checkpoint["faces"][0]["loops"] =
        json!({"kind":"classified","outer":outer,"inner":[inner["id"]]});
    checkpoint["loops"].as_array_mut().unwrap().push(inner);
    let original = wire["design"]["evaluations"][0]["content"]["delta"]["records"].clone();
    let records = wire["design"]["evaluations"][0]["content"]["delta"]["records"]
        .as_object_mut()
        .unwrap();
    for n in 0..340 {
        let extra: Value = serde_json::from_str(
            &original
                .to_string()
                .replace("synthetic:earlier:", &format!("synthetic:other{n}:")),
        )
        .unwrap();
        for (arena, rows) in extra.as_object().unwrap() {
            records
                .get_mut(arena)
                .unwrap()
                .as_array_mut()
                .unwrap()
                .extend(rows.as_array().unwrap().iter().cloned());
        }
    }
    assert_eq!(projected_blend(wire.clone())["kind"], "fillet");
    wire["design"]["features"][2]["definition"]["operation"]["value"]["sets"][0]["edges"]
        ["picks"]["value"][0]["resolved"][0]["value"] = json!("synthetic:absent:edge#0");
    assert_eq!(projected_blend(wire)["kind"], "native");
}

#[test]
fn large_blend_rule_seeds_keep_checkpoint_membership_and_bounds() {
    let mut wire = cross_stream_blend();
    let original = wire["design"]["evaluations"][0]["content"]["delta"]["records"].clone();
    let records = wire["design"]["evaluations"][0]["content"]["delta"]["records"]
        .as_object_mut()
        .unwrap();
    for n in 0..340 {
        let extra: Value = serde_json::from_str(
            &original
                .to_string()
                .replace("synthetic:earlier:", &format!("synthetic:additional{n}:")),
        )
        .unwrap();
        for (arena, rows) in extra.as_object().unwrap() {
            records
                .get_mut(arena)
                .unwrap()
                .as_array_mut()
                .unwrap()
                .extend(rows.as_array().unwrap().iter().cloned());
        }
    }
    let selection =
        &mut wire["design"]["features"][2]["definition"]["operation"]["value"]["sets"][0]["edges"];
    let mut seed = selection["picks"]["value"][0].clone();
    seed["target"] = json!({"kind":"native","value":{}});
    selection["picks"] = json!({"kind":"rule","value":{"terms":[{
        "rule":{"kind":"explicit"},"seeds":[seed]
    }]}});
    let ir = crate::ir_wire::from_value(wire.clone()).unwrap();
    let input = input_topology(&ir, &feature_id(3)).unwrap();
    assert_eq!(input["bodies"].as_array().unwrap().len(), 1);
    assert_eq!(input["faces"].as_array().unwrap().len(), 6);
    assert_eq!(input["edges"].as_array().unwrap().len(), 12);
    assert_eq!(projected_blend(wire.clone())["kind"], "fillet");
    // A resolved edge absent from this checkpoint must not borrow final geometry.
    wire["design"]["features"][2]["definition"]["operation"]["value"]["sets"][0]["edges"]
        ["picks"]["value"]["terms"][0]["seeds"][0]["resolved"][0]["value"] =
        json!("synthetic:missing:edge#0");
    let ir = crate::ir_wire::from_value(wire).unwrap();
    assert!(input_topology(&ir, &feature_id(3)).is_none());
}

#[test]
fn selected_face_checkpoints_keep_complete_dependencies_and_bounds() {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let face = cube.faces.first().unwrap().id.as_str();
    let edge = cube.edges.first().unwrap().id.as_str();
    let original = serde_json::to_value(&cube).unwrap();
    let mut large = original.clone();
    for n in 0..340 {
        let extra: Value = serde_json::from_str(
            &original
                .to_string()
                .replace("synthetic:cube:", &format!("synthetic:extra{n}:")),
        )
        .unwrap();
        for (arena, rows) in extra.as_object().unwrap() {
            large[arena]
                .as_array_mut()
                .unwrap()
                .extend(rows.as_array().unwrap().iter().cloned());
        }
    }
    let large = serde_json::from_value(large).unwrap();
    for kind in ["extrude", "delete_faces"] {
        for (entity_kind, id) in [("face", face), ("edge", edge)] {
            let operation = json!({"kind":kind,"value":{"selection":{"resolved":[
                {"kind":entity_kind,"value":id}
            ]}}});
            let selected = super::selected_operation_records(&operation, &large).unwrap();
            assert_eq!(
                serde_json::to_value(&selected).unwrap(),
                serde_json::to_value(&cube).unwrap()
            );
        }
        assert!(super::selected_operation_records(&json!({"kind":kind}), &cube).is_none());
        assert!(super::selected_operation_records(
            &json!({"kind":kind,"resolved":[
                {"kind":"face","value":"synthetic:missing:face"}
            ]}),
            &cube
        )
        .is_none());
    }
}

#[test]
fn selected_blend_follows_classified_face_boundaries() {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let mut rows = serde_json::to_value(&cube).unwrap();
    for face in rows["faces"].as_array_mut().unwrap() {
        let loops = face["loops"]["loops"].as_array().unwrap().clone();
        face["loops"] = json!({"kind":"classified","outer":loops[0],"inner":[]});
    }
    let classified = serde_json::from_value(rows).unwrap();
    let selected = super::selected_operation_records(
        &json!({"kind":"chamfer","resolved":[
            {"kind":"edge","value":cube.edges.first().unwrap().id.as_str()}
        ]}),
        &classified,
    )
    .unwrap();
    assert_eq!(selected.faces.len(), cube.faces.len());
    assert_eq!(selected.coedges.len(), cube.coedges.len());
}

#[test]
fn selected_closure_keeps_colliding_rows_and_inner_boundaries() {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    for classified in [false, true] {
        let mut rows = serde_json::to_value(&cube).unwrap();
        let mut hole = rows["loops"][0].clone();
        hole["id"] = json!("synthetic:hole:loop");
        let outer = rows["faces"][0]["loops"]["loops"][0].clone();
        rows["faces"][0]["loops"] = if classified {
            json!({"kind":"classified","outer":outer,"inner":[hole["id"]]})
        } else {
            json!({"kind":rows["faces"][0]["loops"]["kind"],"loops":[outer,hole["id"]]})
        };
        // Geometry arenas can share an identity. Neither row may hide the other's
        // dependencies when the selected topology retains both rows.
        let mut carrier = rows["curves"][0].clone();
        carrier["id"] = hole["id"].clone();
        rows["loops"].as_array_mut().unwrap().push(hole);
        rows["curves"].as_array_mut().unwrap().push(carrier);
        let records = serde_json::from_value(rows.clone()).unwrap();
        let selected = super::selected_operation_records(
            &json!({"kind":"delete_faces","value":{"faces":{"target":{
                "kind":"face","value":cube.faces[0].id.as_str()
            }}}}),
            &records,
        )
        .unwrap();
        assert_eq!(serde_json::to_value(selected).unwrap(), rows);
    }
}

#[test]
fn selected_targets_require_exact_checkpoint_identities() {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    for (kind, id) in [
        ("face", cube.faces[0].id.as_str()),
        ("edge", cube.edges[0].id.as_str()),
        ("body", cube.bodies[0].id.as_str()),
    ] {
        let target = json!({"kind":kind,"value":id});
        assert!(super::selected_operation_records(
            &json!({"kind":"extrude","selection":{"target":target}}),
            &cube
        )
        .is_some());
        assert!(super::selected_operation_records(
            &json!({"kind":"extrude","selection":{"target":target,"resolved":[]}}),
            &cube
        )
        .is_none());
    }
    assert!(super::selected_operation_records(
        &json!({"kind":"extrude","selection":{"target":{"kind":"face","value":"synthetic:other:face#0"}}}), &cube).is_none());
}

#[test]
fn selected_after_keeps_input_bodies_when_blend_seeds_disappear() {
    let before = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let mut rows = serde_json::to_value(&before).unwrap();
    // Rename only boundary identities, updating every reference consistently.
    let ids: Vec<String> = ["faces", "loops", "coedges", "edges"]
        .into_iter()
        .flat_map(|arena| rows[arena].as_array().unwrap().iter())
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    let mut text = rows.to_string();
    for id in ids {
        text = text.replace(&format!("\"{id}\""), &format!("\"{id}:blend\""));
    }
    rows = serde_json::from_str(&text).unwrap();
    let after = serde_json::from_value(rows.clone()).unwrap();
    let selected = super::selected_after_records(&before, &after).unwrap();
    assert_eq!(serde_json::to_value(selected).unwrap(), rows);
    let mut unrelated = after.clone();
    unrelated.bodies.clear();
    assert!(super::selected_after_records(&before, &unrelated).is_none());
}

#[test]
fn selected_closure_follows_boundary_ids_across_body_ownership() {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let mut rows = serde_json::to_value(&cube).unwrap();
    let mut other: Value = serde_json::from_str(
        &rows
            .to_string()
            .replace("synthetic:cube:", "synthetic:other:"),
    )
    .unwrap();
    // A face uses a loop whose declared owner is in another body. Identity,
    // rather than ownership, determines the boundary dependency.
    let borrowed = other["loops"][0]["id"].clone();
    let kind = rows["faces"][0]["loops"]["kind"].clone();
    rows["faces"][0]["loops"] = json!({"kind":kind,"loops":[borrowed]});
    for (arena, values) in other.as_object_mut().unwrap() {
        rows[arena]
            .as_array_mut()
            .unwrap()
            .extend(values.as_array().unwrap().iter().cloned());
    }
    // Exercise the same shared resolver used by production, as well as the subset.
    let ir = history(|_, _| vec![state(1, 1, &rows)]);
    let index = super::StateIndex::new(&ir);
    let resolved = index.records("test:design:evaluation#1").unwrap();
    assert_eq!(serde_json::to_value(resolved.as_ref()).unwrap(), rows);
    let records = serde_json::from_value(rows).unwrap();
    let selected = super::selected_operation_records(
        &json!({"kind":"chamfer","resolved":[{"kind":"body","value":cube.bodies[0].id.as_str()}]}),
        &records,
    )
    .unwrap();
    let selected = serde_json::to_value(selected).unwrap();
    assert!(selected["loops"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["id"] == borrowed));
    let boundary = &other["loops"][0]["boundary"]["coedges"];
    for id in boundary.as_array().unwrap() {
        assert!(selected["coedges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| &row["id"] == id));
    }
}

#[test]
fn large_selected_closure_keeps_coedge_owned_by_another_faces_loop() {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let original = serde_json::to_value(&cube).unwrap();
    let mut rows = original.clone();
    let borrowed = rows["coedges"][0]["id"].clone();
    let owner = rows["loops"][1]["id"].clone();
    assert_ne!(rows["coedges"][0]["owner_loop"], owner);
    rows["coedges"][0]["owner_loop"] = owner;
    for n in 0..340 {
        let extra: Value = serde_json::from_str(
            &original
                .to_string()
                .replace("synthetic:cube:", &format!("synthetic:filler{n}:")),
        )
        .unwrap();
        for (arena, values) in extra.as_object().unwrap() {
            rows[arena]
                .as_array_mut()
                .unwrap()
                .extend(values.as_array().unwrap().iter().cloned());
        }
    }
    let ir = history(|_, _| vec![state(1, 1, &rows)]);
    let index = super::StateIndex::new(&ir);
    let resolved = index.records("test:design:evaluation#1").unwrap();
    assert!(resolved.faces.len() > super::SAMPLED_EDGES);
    let selected = super::selected_operation_records(
        &json!({"kind":"chamfer","resolved":[{"kind":"face","value":cube.faces[0].id.as_str()}]}),
        &resolved,
    )
    .unwrap();
    let selected = serde_json::to_value(selected).unwrap();
    assert_eq!(
        selected["faces"].as_array().unwrap().len(),
        cube.faces.len()
    );
    assert!(selected["coedges"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == borrowed));
    // Every forward boundary reference of every included face must resolve.
    for face in selected["faces"].as_array().unwrap() {
        let loops = &face["loops"];
        let ids: Vec<_> = match loops["kind"].as_str().unwrap() {
            "classified" => std::iter::once(&loops["outer"])
                .chain(loops["inner"].as_array().unwrap())
                .collect(),
            _ => loops["loops"].as_array().unwrap().iter().collect(),
        };
        for id in ids {
            let boundary = selected["loops"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| &r["id"] == id)
                .unwrap();
            for coedge in boundary["boundary"]["coedges"].as_array().unwrap() {
                assert!(selected["coedges"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| &r["id"] == coedge));
            }
        }
    }
}

/// Reverse history deltas retain unchanged boundaries from the current base,
/// including when a later checkpoint is resolved before its ancestors.
#[test]
fn current_base_boundary_survives_reverse_delta_chain() {
    let ir = history(|records, empty| {
        let mut root = state(1, 2, empty);
        root["content"]["base"] = json!({"kind":"current", "value":{
            "kind":"after", "value":{"kind":"feature", "value":feature_id(2)}}});
        let mut evaluations = vec![root];
        for n in 2..=120 {
            let mut next = state(n, 1, empty);
            next["content"]["base"] = json!({"kind":"evaluation",
                "value":format!("test:design:evaluation#{}", n - 1)});
            // Remove and reinsert an unrelated record in the same delta.
            let row = &records["coedges"][0];
            next["content"]["delta"]["removed"] = json!([
                {"kind":"coedge", "value":row["id"]}]);
            next["content"]["delta"]["records"]["coedges"] = json!([row]);
            evaluations.push(next);
        }
        evaluations
    });
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    wire["design"]["scopes"][0]["current"] = json!([{
        "at":{"kind":"after", "value":{"kind":"feature", "value":feature_id(2)}},
        "bodies":ir.geometry.bodies.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
        "poses":[], "status":"current"
    }]);
    let ir = crate::ir_wire::from_str(&wire.to_string()).unwrap();
    let index = super::StateIndex::new(&ir);
    for at in [119, 0, 60, 118, 1, 119] {
        let evaluation = &ir.design.evaluations[at];
        let warm = index.resolve(evaluation).unwrap();
        let cold = super::StateIndex::new(&ir).resolve(evaluation).unwrap();
        assert_eq!(warm.state.records(), cold.state.records());
        for row in &ir.geometry.coedges {
            assert!(warm.state.records().coedges.iter().any(|r| r.id == row.id));
        }
    }
}

#[test]
fn selected_operation_seed_depth_and_count_are_bounded() {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let body = ir.geometry.bodies.first().unwrap().id.as_str();
    let selection = json!({"target":{"kind":"body","value":body}});
    let operation = json!({"kind":"extrude","selection":selection});
    assert!(super::selected_operation_records(&operation, &ir.geometry).is_some());
    let mut nested = selection.clone();
    for _ in 0..65 {
        nested = json!({"nested":nested});
    }
    assert!(super::selected_operation_records(
        &json!({"kind":"extrude","selection":nested}),
        &ir.geometry
    )
    .is_none());
    let seeds: Vec<_> = (0..=super::SAMPLED_EDGES)
        .map(|n| json!({"kind":"body","value":format!("synthetic:body#{n}")}))
        .collect();
    assert!(super::selected_operation_records(
        &json!({"kind":"extrude","resolved":seeds}),
        &ir.geometry
    )
    .is_none());
}
