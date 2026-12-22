#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
use super::*;
use crate::ir_read::Fallback;

fn position(feature: &str) -> Value {
    json!({"kind":"state","value":{"kind":"after","value":{"kind":"feature","value":feature}}})
}
fn evaluation(id: &str, feature: &str, topology: Value) -> Value {
    json!({"id":id,"scope":"part","status":"current","of":position(feature),
        "content":{"base":{"kind":"empty"},"delta":{"records":topology,
        "removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}})
}
fn request(feature: &str, id: &str) -> BodyRequest {
    BodyRequest {
        state: Request {
            feature: feature.to_owned(),
            input: position(feature),
            result: position(feature),
        },
        bodies: vec![id.to_owned()],
        aliases: BTreeMap::new(),
    }
}
fn view(evaluations: Vec<Value>) -> ReadView {
    ReadView::from_test_document(json!({"design":{"scopes":[{"definition":"part"}],
        "evaluations":evaluations}}))
}
fn geometry() -> Value {
    serde_json::to_value(cadmpeg_ir::examples::unit_cube().unwrap().geometry).unwrap()
}
fn baseline(feature: &str, mut topology: Value) -> BodyView {
    // Topology arenas have no timeline ordering. The resolver indexes their IDs;
    // only feature requests and body selections carry authoring order.
    for rows in topology.as_object_mut().unwrap().values_mut() {
        if let Some(rows) = rows.as_array_mut() {
            rows.sort_by_key(|row| row["id"].as_str().map(str::to_owned));
        }
    }
    BodyView {
        feature: feature.to_owned(),
        state_of: topology["bodies"][0]["id"].as_str().unwrap().to_owned(),
        body: topology["bodies"][0].clone(),
        topology,
    }
}
fn model() -> Model {
    Model {
        ir: cadmpeg_ir::examples::unit_cube().unwrap(),
        fidelity: None,
        name: "Synthetic".into(),
        source_file: None,
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        preview: None,
        merge_bodies: false,
        openscad: None,
    }
}

#[test]
fn stored_rows_match_the_complete_legacy_baseline_without_legacy_arenas() {
    let mut topology = geometry();
    topology["bodies"][0]["visible"] = json!(false);
    let legacy = baseline("pad", topology.clone());
    let input = view(vec![evaluation("a", "pad", topology)]);
    let result = read(
        &input,
        "part",
        None,
        &[request("pad", &legacy.state_of)],
        || panic!("design only"),
    );
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(result.fallback, None);
    // Compare full body/topology rows: names, visibility, transforms, provenance,
    // shell references and every edge/face record, not just the body count.
    assert_eq!(result.rows, vec![legacy]);
    assert_eq!(result.rows[0].body["visible"], false);
}

#[test]
fn a_persistent_id_keeps_two_versions_in_timeline_request_order() {
    let first = geometry();
    let mut second = first.clone();
    second["bodies"][0]["name"] = json!("Pocket result");
    second["bodies"][0]["visible"] = json!(true);
    let a = baseline("pad", first.clone());
    let b = baseline("pocket", second.clone());
    let result = read(
        &view(vec![
            evaluation("b", "pocket", second),
            evaluation("a", "pad", first),
        ]),
        "part",
        None,
        &[request("pad", &a.state_of), request("pocket", &b.state_of)],
        Vec::new,
    );
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(result.rows, vec![a.clone(), b.clone()]);
    assert_ne!(
        produced(&BodyIndex::new(&result.rows), "pad").unwrap().body,
        produced(&BodyIndex::new(&result.rows), "pocket")
            .unwrap()
            .body
    );
    assert_eq!(
        output_body(
            &BTreeMap::new(),
            &BodyIndex::new(&result.rows),
            "pad",
            &a.state_of,
            true
        ),
        Some(&a.body)
    );
    assert_eq!(
        output_body(
            &BTreeMap::new(),
            &BodyIndex::new(&result.rows),
            "pocket",
            &b.state_of,
            true
        ),
        Some(&b.body)
    );
}

#[test]
fn current_geometry_and_writer_gates_keep_the_legacy_precedence() {
    let row = baseline("pad", geometry());
    let rows = vec![row.clone()];
    let mut current = BTreeMap::new();
    let mut final_body = row.body.clone();
    final_body["name"] = json!("Final");
    current.insert(row.state_of.clone(), final_body.clone());
    for gate in [false, true] {
        assert_eq!(
            output_body(&current, &BodyIndex::new(&rows), "pad", &row.state_of, gate),
            Some(&final_body)
        );
    }
    assert_eq!(
        output_body(
            &BTreeMap::new(),
            &BodyIndex::new(&rows),
            "pad",
            &row.state_of,
            false
        ),
        None
    );
    assert!(nested_model(&model(), &row, "Stored", false)
        .unwrap_err()
        .contains("0.40"));
    assert_eq!(
        output_body(
            &BTreeMap::new(),
            &BodyIndex::new(&rows),
            "other",
            &row.state_of,
            true
        ),
        None
    );
}

#[test]
fn ambiguity_and_multi_body_bases_keep_the_existing_refusal() {
    let a = baseline("pad", geometry());
    let rows = vec![a.clone()];
    assert_eq!(
        history_body(&BodyIndex::new(&rows), "pad", &[&a.state_of]),
        Some(&a)
    );
    assert!(history_body(&BodyIndex::new(&rows), "pad", &[]).is_none());
    assert!(history_body(&BodyIndex::new(&rows), "pad", &["one", "two"]).is_none());
    let rows = vec![a.clone(), a.clone()];
    assert!(produced(&BodyIndex::new(&rows), "pad").is_none());
    assert!(output_body(
        &BTreeMap::new(),
        &BodyIndex::new(&rows),
        "pad",
        &a.state_of,
        true
    )
    .is_none());
}

#[test]
fn failed_second_body_discards_the_design_prefix_with_its_reason() {
    let topology = geometry();
    let legacy = baseline("pad", topology.clone());
    let mut requests = vec![request("pad", &legacy.state_of)];
    requests[0].bodies.push("absent".into());
    let result = read(
        &view(vec![evaluation("a", "pad", topology)]),
        "part",
        None,
        &requests,
        || vec![legacy.clone()],
    );
    assert_eq!(result.source, Source::Legacy);
    assert_eq!(result.rows, vec![legacy]);
    assert!(
        matches!(result.fallback,Some(Fallback::Incomplete(ref why)) if why.contains("absent at"))
    );
}

#[test]
fn stale_and_wrong_scope_states_preserve_the_stored_fallback() {
    for case in 0..3 {
        let topology = geometry();
        let legacy = baseline("pad", topology.clone());
        let mut evaluation = evaluation("a", "pad", topology);
        let reason = match case {
            0 => {
                evaluation["status"] = json!("stale");
                "stale"
            }
            1 => {
                evaluation["scope"] = json!("another");
                "absent"
            }
            _ => {
                evaluation["configuration"] = json!("another");
                "absent"
            }
        };
        let result = read(
            &view(vec![evaluation]),
            "part",
            None,
            &[request("pad", &legacy.state_of)],
            || vec![legacy.clone()],
        );
        assert_eq!(result.rows, vec![legacy]);
        assert_eq!(result.source, Source::Legacy);
        assert!(
            matches!(result.fallback,Some(Fallback::Incomplete(ref why)) if why.contains(reason))
        );
    }
}

#[test]
fn hidden_nested_copy_keeps_source_tolerances_and_measured_totals() {
    let model = model();
    let mut topology = geometry();
    topology["bodies"][0]["visible"] = json!(false);
    let row = baseline("pad", topology.clone());
    let part = nested_model(&model, &row, "Stored", true).unwrap();
    let expected = crate::with_bodies(&model, &[&row.state_of], "Stored".into()).unwrap();
    assert_eq!(
        serde_json::to_value(&part.ir.source).unwrap(),
        serde_json::to_value(&model.ir.source).unwrap()
    );
    assert_eq!(
        serde_json::to_value(part.ir.tolerances).unwrap(),
        serde_json::to_value(model.ir.tolerances).unwrap()
    );
    assert_eq!(
        part.ir.geometry.bodies.len(),
        expected.ir.geometry.bodies.len()
    );
    assert_eq!(
        part.ir.geometry.faces.len(),
        expected.ir.geometry.faces.len()
    );
    // The hidden copy's complete topology (including measured properties) survives.
    let got = serde_json::to_value(&part.ir.geometry).unwrap();
    assert_eq!(got["bodies"][0], topology["bodies"][0]);
    assert!(part.ir.model.history_bodies.is_empty());
    assert!(part.ir.model.features.is_empty());
}

#[test]
fn duplicate_selections_and_request_caps_fall_back_atomically() {
    let topology = geometry();
    let legacy = baseline("pad", topology.clone());
    let mut requests = vec![request("pad", &legacy.state_of)];
    requests[0].bodies.push(legacy.state_of.clone());
    let input = view(vec![evaluation("a", "pad", topology)]);
    let result = read(&input, "part", None, &requests, || vec![legacy.clone()]);
    assert_eq!(result.rows, vec![legacy.clone()]);
    assert!(
        matches!(result.fallback,Some(Fallback::Incomplete(ref why)) if why.contains("repeated"))
    );
    requests[0].bodies = vec![legacy.state_of.clone(); LIMIT + 1];
    let result = read(&input, "part", None, &requests, || vec![legacy.clone()]);
    assert_eq!(result.rows, vec![legacy]);
    assert!(
        matches!(result.fallback,Some(Fallback::Incomplete(ref why)) if why.contains("too many"))
    );
}

#[test]
fn stored_copy_aliases_are_local_to_the_requested_position() {
    let topology = geometry();
    let original = baseline("pad", topology.clone());
    let mut request = request("pad", "final-body");
    request
        .aliases
        .insert("final-body".into(), original.state_of.clone());
    let result = read(
        &view(vec![evaluation("a", "pad", topology)]),
        "part",
        None,
        &[request],
        Vec::new,
    );
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(result.rows[0].state_of, "final-body");
    assert_eq!(
        output_body(
            &BTreeMap::new(),
            &BodyIndex::new(&result.rows),
            "pad",
            "final-body",
            true
        ),
        Some(&original.body)
    );
    assert_eq!(
        output_body(
            &BTreeMap::new(),
            &BodyIndex::new(&result.rows),
            "pad",
            &original.state_of,
            true
        ),
        Some(&original.body)
    );
}

#[test]
fn unreadable_topology_keeps_the_whole_legacy_scope() {
    let topology = geometry();
    let legacy = baseline("pad", topology.clone());
    let mut bad = topology.clone();
    bad["bodies"][0]["shells"] = json!(["synthetic:missing:shell#1"]);
    let result = read(
        &view(vec![
            evaluation("a", "pad", topology),
            evaluation("b", "pocket", bad),
        ]),
        "part",
        None,
        &[
            request("pad", &legacy.state_of),
            request("pocket", &legacy.state_of),
        ],
        || vec![legacy.clone()],
    );
    assert_eq!(result.source, Source::Legacy);
    assert_eq!(result.rows, vec![legacy]);
    assert!(matches!(result.fallback, Some(Fallback::Incomplete(_))));
}

#[test]
fn unprojected_state_metadata_keeps_a_named_legacy_fallback() {
    let topology = geometry();
    let legacy = baseline("pad", topology.clone());
    let mut row = evaluation("a", "pad", topology);
    row["content"]["delta"]["owners"] = json!({legacy.state_of.clone():"part"});
    let result = read(
        &view(vec![row]),
        "part",
        None,
        &[request("pad", &legacy.state_of)],
        || vec![legacy.clone()],
    );
    assert_eq!(result.rows, vec![legacy]);
    assert!(
        matches!(result.fallback, Some(Fallback::Incomplete(ref why)) if why.contains("state-map projection"))
    );
}
