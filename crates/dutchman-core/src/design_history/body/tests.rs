use super::*;

#[test]
fn boolean_disposition_is_preserved() {
    for (disposition, keep) in [("kept", true), ("consumed", false)] {
        let op = json!({"kind":"combine","value":{"tools_after":disposition,"op":{"kind":"cut"},"native_options":{},"source_settings":{}}});
        let mapped = normalize(&op).unwrap();
        assert_eq!(mapped.pointer("/value/keep_tools"), Some(&json!(keep)));
        assert_eq!(mapped.pointer("/value/op"), Some(&json!("cut")));
    }
}
#[test]
fn boolean_options_cannot_disappear() {
    for (key, value) in [
        ("tools_after", json!("absorbed")),
        ("new_component", json!({"occurrence":"synthetic"})),
        ("native_options", json!({"unknown":true})),
        ("source_settings", json!({"unknown":true})),
    ] {
        let mut op = json!({"kind":"combine","value":{"tools_after":"kept","native_options":{},"source_settings":{}}});
        op["value"][key] = value;
        assert!(normalize(&op).is_err());
    }
}
#[test]
fn unresolved_motion_is_refused() {
    assert!(motion(&json!({"steps":[]})).is_err());
    assert!(motion(&json!({"steps":[{"kind":"scale","value":{}}]})).is_err());
}
#[test]
fn translation_preserves_coordinates() {
    let (delta, rotation) = motion(&json!({"steps":[{"kind":"translate","value":{"direction":{"resolved":[0,1,0]},"distance":{"kind":"literal","value":7}}}]})).unwrap();
    assert_eq!(delta, [0.0, 7.0, 0.0]);
    assert!(rotation.is_none());
}
#[test]
fn split_refuses_unstated_kept_pieces_and_methods() {
    assert!(normalize(&json!({"kind":"split","value":{"native_options":{},"source_settings":{},"mode":{"kind":"mutual"}}})).is_err());
}

#[test]
fn resolved_picks_preserve_identity_and_refuse_instance_options() {
    let mut selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"feature_result","value":"test:design:feature#1"},
        "resolved":[{"kind":"body","value":"test:model:body#1"}]}]}});
    assert_eq!(
        named(Some(&selection), "body").unwrap(),
        ["test:model:body#1"]
    );
    assert!(named(Some(&selection), "face").is_err());
    selection["picks"]["value"][0]["context"] = json!({"occurrence":"instance"});
    assert!(named(Some(&selection), "body").is_err());
}

#[test]
fn resolved_face_profiles_require_input_membership() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}], "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"feature_result","value":"test:design:feature#1"},
        "resolved":[{"kind":"face","value":"test:brep:face#1"}]}]}});
    assert!(historical(Some(&selection), "consumer", &plan).is_err());
    plan.input_topologies =
        vec![json!({"id":"input","input_of":"consumer","faces":["test:brep:face#1"]})];
    assert_eq!(
        historical(Some(&selection), "consumer", &plan).unwrap()["value"]["faces"],
        json!(["test:brep:face#1"])
    );
    plan.input_topologies[0]["faces"] = json!([]);
    assert!(historical(Some(&selection), "consumer", &plan).is_err());
}

#[test]
fn unresolved_native_body_picks_keep_the_named_refusal() {
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"native","value":{}}}]}});
    assert!(moved_bodies(Some(&selection))
        .unwrap_err()
        .contains("native body reference"));
    assert!(named(Some(&selection), "body")
        .unwrap_err()
        .contains("native body reference"));
}

#[test]
fn split_dispatch_uses_resolved_topology_instead_of_the_producer() {
    let selection = |kind: &str| {
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"feature_result","value":"test:design:feature#1"},
        "resolved":[{"kind":kind,"value":format!("test:model:{kind}#1")}]}]}})
    };
    for (target, label) in [("body", "split_body"), ("face", "split_face")] {
        for tool in ["body", "face"] {
            let operation = json!({"kind":"split","value":{"native_options":{},"source_settings":{},
                "mode":{"kind":"by_tools","targets":selection(target),
                    "tools":{"kind":"geometry","tools":selection(tool),"extend":{"kind":"off"}},
                    "method":{"kind":"intersect"}}}});
            let row = normalize(&operation).unwrap();
            assert_eq!(row["kind"], label);
            assert_eq!(
                row["value"]["tool"]["kind"],
                if tool == "face" { "faces" } else { "body" }
            );
        }
    }
    let ambiguous = json!({"target":{"kind":"feature_result","value":"test:design:feature#1"},
        "resolved":[{"kind":"body","value":"test:model:body#1"},{"kind":"face","value":"test:model:face#1"}]});
    assert!(selection_kind(&ambiguous).is_none());
}

#[test]
fn boolean_projection_keeps_both_produced_operands() {
    let d = json!({"scopes":[{"definition":"part","roots":["root"]}],"containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&d).unwrap();
    for (id, position) in [("target-maker", 0), ("tool-maker", 1), ("f", 2)] {
        plan.positions.insert(id.into(), position);
    }
    plan.result_topologies = vec![
        json!({"output_of":"target-maker","members":[{"kind":"body","id":"test:model:body#target"}]}),
        json!({"output_of":"tool-maker","members":[{"kind":"body","id":"test:model:body#tool"}]}),
    ];
    let sketches = Sketches::new(&d);
    let binder = Binder::new(&d);
    // The design wire states a native pick's source name beside its target.
    let pick = |id: &str| json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"native","value":{}},"native":{"codec":"synthetic","value":{"kind":"text","value":"opaque"}},"resolved":[{"kind":"body","value":id}]}]}});
    for op in ["join", "cut", "intersect"] {
        for keep in [true, false] {
            let mut operation = json!({"kind":"combine","value":{"target":pick("test:model:body#target"),"tools":pick("test:model:body#tool"),"op":{"kind":op},"tools_after":if keep {"kept"} else {"consumed"},"native_options":{},"source_settings":{}}});
            let (row, dependencies) = project(&operation, "f", &plan, &sketches, &binder).unwrap();
            assert_eq!(row["value"]["op"], op);
            assert_eq!(row["value"]["keep_tools"], keep);
            for (operand, producer, body) in [
                ("target", "target-maker", "target"),
                ("tools", "tool-maker", "tool"),
            ] {
                assert_eq!(
                    row["value"]["operands"][operand],
                    json!({"kind":"generated","value":{"bodies":[{"feature":producer,"local_id":format!("test:model:body#{body}")}]}})
                );
            }
            assert_eq!(dependencies, ["target-maker", "tool-maker"]);
            operation["value"]["tools"] = pick("test:model:body#never-produced");
            assert!(project(&operation, "f", &plan, &sketches, &binder)
                .unwrap_err()
                .contains("no unique earlier stored result"));
        }
    }
    plan.positions.insert("tool-maker".into(), 3);
    assert!(combine_selection(Some(&pick("test:model:body#tool")), "f", &plan).is_err());
}

#[test]
fn native_face_picks_keep_the_named_refusal() {
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"native","value":{}}}]}});
    assert_eq!(
        named(Some(&selection), "face").unwrap_err(),
        "a native face reference is not supported yet"
    );
}

#[test]
fn accepted_combine_operands_do_not_require_stored_result_resolution() {
    let d = json!({"scopes":[{"definition":"part","roots":["root"]}],"containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let plan = Plan::new(&d).unwrap();
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"feature_result","value":"test:design:feature#1"},
        "resolved":[{"kind":"body","value":"test:model:body#1"}]}]}});
    let (row, dependencies) = combine_selection(Some(&selection), "consumer", &plan).unwrap();
    assert_eq!(row, json!({"kind":"bodies","value":["test:model:body#1"]}));
    assert!(dependencies.is_empty());
    let native = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"native","value":{}}}]}});
    assert_eq!(
        combine_selection(Some(&native), "consumer", &plan).unwrap_err(),
        // The refusal now also says why no body could be bound.
        "a native body reference is not supported yet: no resolved body in an earlier evaluation"
    );
}

#[test]
fn body_operands_bind_only_to_the_consumers_evaluation() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    plan.input_topologies = vec![json!({"id":"input","input_of":"consumer",
        "bodies":["test:model:body#1"],"faces":["test:model:face#1"],
        "face_owners":[{"face":"test:model:face#1","body":"test:model:body#1"}],
        "edges":["test:model:edge#1"],"edge_geometry":[{"edge":"test:model:edge#1","faces":["test:model:face#1"]}]})];
    for (target, resolved) in [
        (json!({"kind":"body","value":"test:model:body#1"}), None),
        (
            json!({"kind":"feature_result","value":"test:design:feature#1"}),
            Some(json!({"kind":"body","value":"test:model:body#1"})),
        ),
        (
            json!({"kind":"native","value":{}}),
            Some(json!({"kind":"body","value":"test:model:body#1"})),
        ),
        (
            json!({"kind":"native","value":{}}),
            Some(json!({"kind":"face","value":"test:model:face#1"})),
        ),
        (
            json!({"kind":"native","value":{}}),
            Some(json!({"kind":"edge","value":"test:model:edge#1"})),
        ),
    ] {
        let mut pick = json!({"target":target});
        if let Some(resolved) = resolved {
            pick["resolved"] = json!([resolved]);
        }
        let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[pick]}});
        assert_eq!(
            input_bodies(&selection, "consumer", &plan).unwrap(),
            ["test:model:body#1"]
        );
        assert!(input_bodies(&selection, "later", &plan).is_err());
    }
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"native","value":{}},"resolved":[{"kind":"body","value":"test:model:body#later"}]}]}});
    assert!(input_bodies(&selection, "consumer", &plan)
        .unwrap_err()
        .contains("not resolved"));
}

#[test]
fn native_body_face_witness_uses_the_extent_resolver() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    let surface = json!({"kind":"plane","origin":{"x":0,"y":0,"z":7},"normal":{"x":0,"y":0,"z":1}});
    plan.input_topologies = vec![json!({"id":"input","input_of":"consumer",
        "bodies":["body"],"faces":["face"],"face_owners":[{"face":"face","body":"body"}],
        "face_geometry":[{"face":"face","surface":surface,"reversed":false}]})];
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"native","value":{}},"witness":{"surface":surface}}]}});
    assert_eq!(
        input_bodies(&selection, "consumer", &plan).unwrap(),
        ["body"]
    );
    plan.input_topologies[0]["bodies"] = json!([]);
    assert!(input_bodies(&selection, "consumer", &plan).is_err());
}

#[test]
fn native_body_edge_witness_requires_unique_input_ownership() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    let start = json!({"x":0,"y":0,"z":0});
    let end = json!({"x":2,"y":0,"z":0});
    let point = json!({"x":1,"y":0,"z":0});
    plan.input_topologies = vec![json!({"id":"input","input_of":"consumer",
        "bodies":["body"],"edges":["edge"],
        "face_owners":[{"face":"face","body":"body"}],
        "edge_geometry":[{"edge":"edge","faces":["face"],"start":start,"end":end,"interior":point}]})];
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"native","value":{}},"witness":{"endpoints":[start,end],"point":point}}]}});
    assert_eq!(
        input_bodies(&selection, "consumer", &plan).unwrap(),
        ["body"]
    );
    plan.input_topologies[0]["face_owners"] = json!([]);
    assert!(input_bodies(&selection, "consumer", &plan).is_err());
}

#[test]
fn split_face_normalization_preserves_sketch_tools() {
    for (kind, ids) in [
        ("sketch", vec!["test:model:sketch#1"]),
        (
            "sketch_entity",
            vec!["test:model:sketch-entity#1", "test:model:sketch-entity#2"],
        ),
    ] {
        let picks: Vec<_> = ids
            .iter()
            .map(|id| json!({"target":{"kind":kind,"value":id}}))
            .collect();
        let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":picks}});
        let operation = json!({"kind":"split","value":{"native_options":{},"source_settings":{},
            "mode":{"kind":"by_tools","targets":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{
                "target":{"kind":"entity","value":{}},"resolved":[{"kind":"face","value":"test:model:face#1"}]}]}},
                "tools":{"kind":"geometry","tools":selection,"extend":{"kind":"extended"}},"method":{"kind":"intersect"}}}});
        let row = normalize(&operation).unwrap();
        assert_eq!(row["kind"], "split_face");
        assert_eq!(
            row["value"]["method"],
            json!({"kind":"surface_intersection","extend":true})
        );
        if kind == "sketch" {
            assert_eq!(
                row["value"]["tool"],
                json!({"kind":"sketch","value":ids[0]})
            );
        } else {
            assert_eq!(
                row["value"]["tool"],
                json!({"kind":"path","value":selection})
            );
        }
    }
}

#[test]
fn a_body_named_by_its_feature_needs_one_held_result_of_an_earlier_feature() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    plan.positions = [("maker", 0), ("consumer", 1), ("later", 2)]
        .map(|(id, at)| (id.to_owned(), at))
        .into();
    plan.target_producers = [("maker", vec!["body"]), ("later", vec!["body"])]
        .map(|(id, made)| (id.to_owned(), made.into_iter().map(str::to_owned).collect()))
        .into();
    plan.input_topologies = vec![json!({"id":"input","input_of":"consumer","bodies":["body"]})];
    let named = |feature: &str| {
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"feature_result","value":feature}}]}})
    };
    let maker = named("maker");
    assert_eq!(input_bodies(&maker, "consumer", &plan).unwrap(), ["body"]);
    let later = input_bodies(&named("later"), "consumer", &plan).unwrap_err();
    assert!(later.contains("does not come earlier"), "{later}");

    // The pick's own resolution decides, not the feature.
    let mut resolved = maker.clone();
    resolved["picks"]["value"][0]["resolved"] = json!([{"kind":"body","value":"absent"}]);
    assert!(input_bodies(&resolved, "consumer", &plan).is_err());

    // A body the pick does not name stays outside the Boolean, so the Boolean is refused.
    plan.input_topologies[0]["bodies"] = json!(["body", "other"]);
    assert_eq!(input_bodies(&maker, "consumer", &plan).unwrap(), ["body"]);
    let some = crate::design_history::ops::all_input_bodies(&maker, "consumer", &plan).unwrap_err();
    assert!(some.contains("only some input bodies"), "{some}");

    plan.input_topologies[0]["bodies"] = json!(["other"]);
    let consumed = input_bodies(&maker, "consumer", &plan).unwrap_err();
    assert!(consumed.contains("consumed"), "{consumed}");

    plan.target_producers
        .insert("maker".into(), vec!["body".into(), "other".into()]);
    let several = input_bodies(&maker, "consumer", &plan).unwrap_err();
    assert!(several.contains("made 2 bodies"), "{several}");
    plan.target_producers.clear();
    let unstored = input_bodies(&maker, "consumer", &plan).unwrap_err();
    assert!(unstored.contains("without a stored result"), "{unstored}");
}

/// `p0`, `p1`, ... each state a new body before `consumer`. No stored state separates them; the
/// first one after them shows `bodies` as new, and the consumer's input holds `held`.
fn unknown_producers(count: usize, bodies: &[&str], held: &[&str]) -> Plan {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    let ids: Vec<String> = (0..count).map(|at| format!("p{at}")).collect();
    let window = std::rc::Rc::new(crate::design_history::states::BodyWindow {
        bodies: bodies.iter().map(|body| (*body).to_owned()).collect(),
        changers: ids.clone(),
        stored_after: ids.last().unwrap().clone(),
    });
    for (at, id) in ids.iter().enumerate() {
        plan.positions.insert(id.clone(), at);
        plan.features.insert(id.clone(), new_body_feature());
        plan.target_windows.insert(id.clone(), window.clone());
    }
    plan.positions.insert("consumer".into(), count);
    plan.positions.insert("later".into(), count + 1);
    plan.target_gaps.insert("consumer".into(), Vec::new());
    plan.input_topologies = vec![json!({"id":"input","input_of":"consumer","bodies":held})];
    plan
}

fn new_body_feature() -> Value {
    json!({"definition":{"operation":{"kind":"extrude",
        "value":{"output":{"boolean":{"kind":"new_body"}}}}}})
}

fn named_by(producers: &[&str]) -> Value {
    let picks: Vec<_> = producers
        .iter()
        .map(|id| json!({"target":{"kind":"feature_result","value":id}}))
        .collect();
    json!({"at":{"kind":"input"},"picks":{"kind":"named","value":picks}})
}

fn every_body(plan: &Plan, producers: &[&str]) -> Result<(), String> {
    crate::design_history::ops::all_input_bodies(&named_by(producers), "consumer", plan)
}

fn assert_refused(plan: &Plan, producers: &[&str], reason: &str) {
    let error = every_body(plan, producers).unwrap_err();
    assert!(error.contains(reason), "{error}");
}

#[test]
fn producers_that_cannot_be_told_apart_select_every_body_only_together() {
    let two: &[&str] = &["a", "b"];
    let plan = unknown_producers(2, two, two);
    every_body(&plan, &["p0", "p1"]).unwrap();
    every_body(&plan, &["p1", "p0"]).unwrap();
    // The bodies stay unassigned: a consumer of single bodies is still refused.
    assert!(input_bodies(&named_by(&["p0", "p1"]), "consumer", &plan).is_err());
    // One name whose only body a later stored state shows.
    every_body(&unknown_producers(1, &["a"], &["a"]), &["p0"]).unwrap();

    assert_refused(&plan, &["p0"], "without a stored result");
    assert_refused(&plan, &["p0", "p0"], "names one feature twice");
    assert_refused(&plan, &["p0", "later"], "does not come earlier");
    let three = unknown_producers(3, &["a", "b", "c"], &["a", "b", "c"]);
    assert_refused(
        &three,
        &["p0", "p1"],
        "named by 2 features and its input holds 3",
    );
    // One feature made two bodies, of which one is gone: the names do not say which is meant.
    assert_refused(
        &unknown_producers(2, &["a", "b", "c"], two),
        &["p0", "p1"],
        "(features: 2, new bodies: 3)",
    );
    assert_refused(
        &unknown_producers(2, &["a"], &["a"]),
        &["p0", "p1"],
        "(features: 2, new bodies: 1)",
    );
    assert_refused(
        &unknown_producers(2, &["a", "gone"], two),
        &["p0", "p1"],
        "consumed it",
    );
    assert_refused(
        &unknown_producers(2, &[], two),
        &["p0", "p1"],
        "made no new body",
    );
}

#[test]
fn a_producer_without_a_stored_state_before_the_consumer_is_refused() {
    let two: &[&str] = &["a", "b"];
    let mut unstored = unknown_producers(2, two, two);
    unstored.target_windows.remove("p1");
    assert_refused(&unstored, &["p0", "p1"], "without a stored result");
    // A state stored only from the consumer on says nothing about the producer.
    let mut late = unknown_producers(2, two, two);
    let window = std::rc::Rc::new(crate::design_history::states::BodyWindow {
        bodies: vec!["a".into(), "b".into()],
        changers: vec!["p0".into(), "p1".into()],
        stored_after: "consumer".into(),
    });
    for id in ["p0", "p1"] {
        late.target_windows.insert(id.into(), window.clone());
    }
    assert_refused(&late, &["p0", "p1"], "without a stored result");
}

#[test]
fn a_known_producer_counts_beside_one_that_is_not() {
    let two: &[&str] = &["a", "b"];
    let mut plan = unknown_producers(1, &["b"], two);
    plan.positions = [("known", 0), ("p0", 1), ("consumer", 2)]
        .map(|(id, at)| (id.to_owned(), at))
        .into();
    plan.target_producers
        .insert("known".into(), vec!["a".into()]);
    every_body(&plan, &["known", "p0"]).unwrap();
    // Both names mean one body, so the other input body has no name.
    plan.target_producers
        .insert("known".into(), vec!["b".into()]);
    assert_refused(&plan, &["known", "p0"], "cannot be matched one to one");
    plan.target_producers
        .insert("known".into(), vec!["gone".into()]);
    assert_refused(&plan, &["known", "p0"], "consumed it");
}

#[test]
fn a_body_added_after_the_stored_input_state_stops_the_match() {
    let two: &[&str] = &["a", "b"];
    let mut plan = unknown_producers(2, two, two);
    plan.target_gaps
        .insert("consumer".into(), vec!["between".into()]);
    plan.features.insert("between".into(), new_body_feature());
    assert_refused(&plan, &["p0", "p1"], "after the last stored state");
    plan.features.insert(
        "between".into(),
        json!({"definition":{"operation":{"kind":"fillet","value":{}}}}),
    );
    every_body(&plan, &["p0", "p1"]).unwrap();
    // Without the place of the input state nothing is known about the features before it.
    plan.target_gaps.clear();
    assert_refused(&plan, &["p0", "p1"], "after the last stored state");
}

#[test]
fn an_unnamed_feature_that_can_change_the_bodies_stops_the_match() {
    let two: &[&str] = &["a", "b"];
    let between = |feature: Value| {
        let mut plan = unknown_producers(3, two, two);
        plan.features.insert("p1".into(), feature);
        plan
    };
    let operation = |kind: &str| json!({"definition":{"operation":{"kind":kind,"value":{}}}});
    for kind in ["fillet", "chamfer", "thread"] {
        every_body(&between(operation(kind)), &["p0", "p2"]).unwrap();
    }
    for kind in ["combine", "hole", "stored", "native"] {
        assert_refused(
            &between(operation(kind)),
            &["p0", "p2"],
            "another feature that can add or remove a body",
        );
    }
    assert_refused(
        &between(new_body_feature()),
        &["p0", "p2"],
        "another feature that can add or remove a body",
    );
    let mut suppressed = new_body_feature();
    suppressed["suppressed"] = json!({"kind":"literal","value":true});
    every_body(&between(suppressed), &["p0", "p2"]).unwrap();
    // A suppression that is not read is no proof that the feature does nothing.
    let mut bound = new_body_feature();
    bound["suppressed"] = json!({"kind":"parameter","value":"switch"});
    assert_refused(
        &between(bound.clone()),
        &["p0", "p2"],
        "another feature that can add or remove a body",
    );
    let mut named = unknown_producers(2, two, two);
    named.features.insert("p1".into(), bound);
    assert_refused(&named, &["p0", "p1"], "does not state a new body");
}

#[test]
fn a_producer_that_made_no_body_is_named_in_plain_words() {
    let mut plan = unknown_producers(1, &[], &["a"]);
    plan.target_producers.insert("p0".into(), Vec::new());
    let error = input_bodies(&named_by(&["p0"]), "consumer", &plan).unwrap_err();
    assert!(error.contains("made no new body"), "{error}");
}

#[test]
fn a_body_selection_may_state_the_record_that_lists_its_named_bodies() {
    let mut selection = json!({"at":{"kind":"input"},"native":["record"],
        "picks":{"kind":"named","value":[{"target":{"kind":"body","value":"body"}}]}});
    let mut plan = Plan::new(&json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]}))
    .unwrap();
    plan.input_topologies = vec![json!({"id":"input","input_of":"consumer","bodies":["body"]})];
    assert_eq!(
        input_bodies(&selection, "consumer", &plan).unwrap(),
        ["body"]
    );

    // The record never replaces a body that a pick leaves unnamed.
    let mut unnamed = selection.clone();
    unnamed["picks"]["value"]
        .as_array_mut()
        .unwrap()
        .push(json!({"target":{"kind":"native","value":{}}}));
    assert!(input_bodies(&unnamed, "consumer", &plan).is_err());

    for records in [json!(["record", "other"]), json!([" "]), json!("record")] {
        selection["native"] = records;
        let refused = input_bodies(&selection, "consumer", &plan).unwrap_err();
        assert!(refused.contains("exactly one source record"), "{refused}");
    }

    let unread = json!({"at":{"kind":"input"},"native":["record"],"picks":{"kind":"unread"}});
    let refused = input_bodies(&unread, "consumer", &plan).unwrap_err();
    assert!(refused.contains("only a source record"), "{refused}");
}
