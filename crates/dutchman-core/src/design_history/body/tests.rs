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
    ] {
        let mut op = json!({"kind":"combine","value":{"tools_after":"kept","native_options":{},"source_settings":{}}});
        op["value"][key] = value;
        assert!(normalize(&op).is_err());
    }
}
#[test]
fn source_settings_have_no_design_effect() {
    let mut op = json!({"kind":"split","value":{"native_options":{},"source_settings":{"unknown":true},
        "mode":{"kind":"mutual"}}});
    // The settings are not what stops this split: its mode is.
    let why = normalize(&op).unwrap_err();
    assert!(!why.contains("source_settings"), "{why}");
    op["value"]["native_options"] = json!({"unknown":true});
    assert!(normalize(&op).unwrap_err().contains("native_options"));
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
    // The source's own name for the pick does not change the identity.
    selection["picks"]["value"][0]["native"] =
        json!({"codec":"test","value":{"kind":"integers","value":[4]}});
    assert_eq!(
        named(Some(&selection), "body").unwrap(),
        ["test:model:body#1"]
    );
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
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let plan = Plan::new(&design).unwrap();
    assert!(moved_bodies(Some(&selection), "move", &plan)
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
    // Match the index built alongside stored topologies by project_design.
    plan.input_topologies_by_feature
        .insert("consumer".to_owned(), vec![0]);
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
fn a_pinned_selection_state_leaves_the_input_bodies_unambiguous() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    let pin = json!({"kind":"pinned","value":{"kind":"after","value":{"kind":"feature","value":"earlier"}}});
    plan.input_topologies = vec![
        json!({"id":"input","input_of":"consumer","bodies":["test:model:body#1"]}),
        json!({"id":"pinned","input_of":"consumer","bodies":["test:model:body#1"],"selection_at":pin}),
    ];
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"body","value":"test:model:body#1"}}]}});
    assert_eq!(
        input_bodies(&selection, "consumer", &plan).unwrap(),
        ["test:model:body#1"]
    );
    let boolean = crate::design_history::ops::all_input_bodies(&selection, "consumer", &plan);
    assert!(!boolean.is_err_and(|e| e.contains("ambiguous")));
    plan.input_topologies
        .push(json!({"id":"second","input_of":"consumer","bodies":[]}));
    assert!(input_bodies(&selection, "consumer", &plan)
        .unwrap_err()
        .contains("ambiguous"));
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

/// Producers `p0`, `p1`, ... in timeline order before `consumer`, none with a single known
/// body; `windows` states what each can have made.
fn unknown_producers(windows: &[&[&str]], held: &[&str]) -> Plan {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    for (at, bodies) in windows.iter().enumerate() {
        let id = format!("p{at}");
        plan.positions.insert(id.clone(), at);
        plan.target_windows.insert(
            id.clone(),
            crate::design_history::states::BodyWindow {
                bodies: bodies.iter().map(|body| (*body).to_owned()).collect(),
                stored_after: id,
            },
        );
    }
    plan.positions.insert("consumer".into(), windows.len());
    plan.positions.insert("later".into(), windows.len() + 1);
    plan.input_topologies = vec![json!({"id":"input","input_of":"consumer","bodies":held})];
    plan
}

fn every_body(plan: &Plan, producers: &[&str]) -> Result<(), String> {
    let picks: Vec<_> = producers
        .iter()
        .map(|id| json!({"target":{"kind":"feature_result","value":id}}))
        .collect();
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":picks}});
    crate::design_history::ops::all_input_bodies(&selection, "consumer", plan)
}

#[test]
fn producers_that_cannot_be_told_apart_select_every_body_only_together() {
    let two: &[&str] = &["a", "b"];
    let plan = unknown_producers(&[two, two], two);
    every_body(&plan, &["p0", "p1"]).unwrap();
    // The bodies stay unassigned: a consumer of single bodies is still refused.
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
        {"target":{"kind":"feature_result","value":"p0"}},
        {"target":{"kind":"feature_result","value":"p1"}}]}});
    assert!(input_bodies(&selection, "consumer", &plan).is_err());

    // The first pick gives way when the second can only take its body.
    let mut narrow = unknown_producers(&[two, &["a"]], two);
    every_body(&narrow, &["p0", "p1"]).unwrap();
    narrow
        .target_producers
        .insert("p1".into(), vec!["a".into()]);
    every_body(&narrow, &["p0", "p1"]).unwrap();

    let refused = |plan: &Plan, producers: &[&str], reason: &str| {
        let error = every_body(plan, producers).unwrap_err();
        assert!(error.contains(reason), "{error}");
    };
    refused(&plan, &["p0"], "named by 1 features and its input holds 2");
    refused(&plan, &["p0", "p0"], "names one feature twice");
    refused(&plan, &["p0", "later"], "does not come earlier");
    let same = unknown_producers(&[&["a"], &["a"]], two);
    refused(&same, &["p0", "p1"], "cannot be matched one to one");
    let three: &[&str] = &["a", "b", "c"];
    let plan_of_three = unknown_producers(&[three, three, three], three);
    refused(
        &plan_of_three,
        &["p0", "p1"],
        "named by 2 features and its input holds 3",
    );

    let gone = unknown_producers(&[two, &["consumed"]], two);
    refused(&gone, &["p0", "p1"], "consumed it");
    let mut known_gone = unknown_producers(&[two, two], two);
    known_gone
        .target_producers
        .insert("p1".into(), vec!["consumed".into()]);
    refused(&known_gone, &["p0", "p1"], "consumed it");

    let none = unknown_producers(&[two, &[]], two);
    refused(&none, &["p0", "p1"], "made no new body");
    let mut unstored = unknown_producers(&[two, two], two);
    unstored.target_windows.remove("p1");
    refused(&unstored, &["p0", "p1"], "without a stored result");
    // A state stored only from the consumer on says nothing about the producer.
    let mut late = unknown_producers(&[two, two], two);
    if let Some(window) = late.target_windows.get_mut("p1") {
        window.stored_after = "consumer".into();
    }
    refused(&late, &["p0", "p1"], "without a stored result");
}

#[test]
fn a_producer_that_made_no_body_is_named_in_plain_words() {
    let mut plan = unknown_producers(&[&[]], &["a"]);
    plan.target_producers.insert("p0".into(), Vec::new());
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
        {"target":{"kind":"feature_result","value":"p0"}}]}});
    let error = input_bodies(&selection, "consumer", &plan).unwrap_err();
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

#[test]
fn delete_face_missing_input_topology_keeps_heal_and_native_operand() {
    let d = json!({"scopes":[{"definition":"part","roots":["root"]}],"containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let plan = Plan::new(&d).unwrap();
    let sketches = Sketches::new(&d);
    let binder = Binder::new(&d);
    let faces = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"native","value":{}}}]}});
    let operation = json!({"kind":"delete_faces","value":{"faces":faces,"heal":{"kind":"extend"}}});
    let (row, _) = project(&operation, "f", &plan, &sketches, &binder).unwrap();
    assert_eq!(row["kind"], "delete_face");
    assert_eq!(row["value"]["heal"], true);
    assert_eq!(row["value"]["faces"]["kind"], "unresolved");
    assert_eq!(row["value"]["faces"]["value"]["source"], faces);
}

#[test]
fn a_move_projects_a_native_resolved_body_only_from_its_own_input() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    let sketches = Sketches::new(&design);
    let binder = Binder::new(&design);
    let operation = json!({"kind":"transform_bodies","value":{
        "bodies":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"native","value":{}},"native":{"codec":"f3d","value":{"kind":"integers","value":[7]}},
            "resolved":[{"kind":"body","value":"test:model:body#1"}]}]}},
        "mode":{"kind":"move"},"transformation":{"steps":[{"kind":"point_to_point","value":{
            "from":{"resolved":{"x":0.0,"y":0.0,"z":0.0}},
            "to":{"resolved":{"x":3.0,"y":0.0,"z":0.0}}}}]}}});
    plan.input_topologies =
        vec![json!({"id":"input","input_of":"move","bodies":["test:model:body#1"]})];
    let (mapped, _) =
        super::super::ops::project(&operation, "move", &plan, &sketches, &binder).unwrap();
    assert_eq!(mapped["kind"], "move_body");
    assert_eq!(
        mapped["value"]["bodies"]["value"]["bodies"],
        json!(["test:model:body#1"])
    );
    let mut alias = operation.clone();
    alias["value"]["bodies"]["picks"]["value"][0]["resolution"] = json!({"kind":"alias"});
    let (mapped, _) =
        super::super::ops::project(&alias, "move", &plan, &sketches, &binder).unwrap();
    assert_eq!(mapped["kind"], "move_body");
    plan.input_topologies[0]["bodies"] = json!(["test:model:body#2"]);
    assert!(super::super::ops::project(&operation, "move", &plan, &sketches, &binder).is_err());
    plan.input_topologies[0]["bodies"] = json!(["test:model:body#1"]);
    plan.input_topologies[0]["input_of"] = json!("other");
    assert!(super::super::ops::project(&operation, "move", &plan, &sketches, &binder).is_err());
}

#[test]
fn a_face_two_bodies_claim_names_neither() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"native","value":{}},"resolved":[{"kind":"face","value":"f"}]}]}});
    plan.input_topologies = vec![json!({"id":"input","input_of":"mirror","bodies":["a","b"],
        "faces":["f"],"face_owners":[{"face":"f","body":"a"}]})];
    assert_eq!(
        input_bodies(&selection, "mirror", &plan).unwrap(),
        vec!["a".to_owned()]
    );
    plan.input_topologies[0]["face_owners"] =
        json!([{"face":"f","body":"a"},{"face":"f","body":"b"}]);
    assert!(input_bodies(&selection, "mirror", &plan).is_err());
}

fn inventor_split(kept: Value, flag: bool) -> Value {
    json!({"kind":"split","value":{"native_options":{"inventor:property_6_boolean":{"kind":"bool","value":{"kind":"literal","value":flag}}},"source_settings":{},"mode":{"kind":"by_tools","kept":kept,"targets":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"native","value":{}}}]}},"tools":{"kind":"plane","inputs":[{"role":{"subject":"whole","relation":{"kind":"coincident"}},"reference":{"kind":"picks","value":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"datum","value":{"feature":"test:design:feature#1"}}}]}}}}],"after":[],"resolved_in":{}},"method":{"kind":"intersect"}}}})
}

#[test]
fn inventor_all_accepts_both_controls_and_keeps_the_plane() {
    for flag in [false, true] {
        let op = inventor_split(json!({"kind":"all","value":{"form":"bodies"}}), flag);
        let row = normalize(&op).unwrap();
        assert_eq!(row["value"]["kept"], op["value"]["mode"]["kept"]);
        assert_eq!(row["value"]["tool"]["kind"], "plane");
    }
}

#[test]
fn inventor_side_requires_a_complementary_control() {
    for side in [false, true] {
        let kept = json!({"kind":"side","value":{"side":{"kind":"literal","value":side}}});
        let row = normalize(&inventor_split(kept.clone(), !side)).unwrap();
        assert_eq!(row["value"]["kept"], kept);
        assert!(normalize(&inventor_split(kept, side))
            .unwrap_err()
            .contains("contradicts"));
    }
}

#[test]
fn inventor_unread_tool_stays_refused() {
    let mut op = inventor_split(json!({"kind":"all","value":{}}), false);
    op["value"]["mode"]["tools"] = json!({"kind":"unread"});
    assert!(normalize(&op).unwrap_err().contains("splitting tool"));
    op["value"]["mode"].as_object_mut().unwrap().remove("kept");
    assert!(normalize(&op).unwrap_err().contains("not stated"));
}

#[test]
fn split_one_body_proof_refuses_two_body_timeline() {
    let mut plan = Plan::new(&json!({"scopes":[{"definition":"part","roots":["root"]}],"containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]})).unwrap();
    for (id, position) in [("seed", 0), ("second", 1), ("split", 2)] {
        plan.positions.insert(id.into(), position);
    }
    let seed = json!({"suppressed":{"kind":"literal","value":false},"definition":{"operation":{"kind":"extrude","value":{"profile":{},"output":{"boolean":{"kind":"new_body"}}}}}});
    plan.features.insert("seed".into(), seed.clone());
    plan.features.insert("second".into(), seed);
    assert!(!super::super::ops::single_body_proof("split", &plan).unwrap());
    plan.positions.remove("second");
    assert!(super::super::ops::single_body_proof("split", &plan).unwrap());
}

#[test]
fn split_producer_target_requires_one_earlier_stored_body() {
    let mut plan = Plan::new(&json!({"scopes":[{"definition":"part","roots":["root"]}],"containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]})).unwrap();
    plan.positions.insert("producer".into(), 0);
    plan.positions.insert("split".into(), 1);
    plan.result_topologies =
        vec![json!({"output_of":"producer","members":[{"kind":"body","id":"body"}]})];
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"feature_result","value":"producer"}}]}});
    let resolved = producer_bodies(&selection, "split", &plan).unwrap();
    assert_eq!(
        resolved["picks"]["value"][0]["resolved"],
        json!([{"kind":"body","value":"body"}])
    );
    assert!(combine_selection(Some(&resolved), "split", &plan).is_ok());
    plan.input_topologies = vec![json!({"input_of":"split","bodies":["body"]})];
    assert_eq!(
        input_bodies(&selection, "split", &plan).unwrap(),
        vec!["body"]
    );
    plan.positions.insert("producer".into(), 2);
    assert!(producer_bodies(&selection, "split", &plan).is_none());
    plan.positions.insert("producer".into(), 0);
    plan.result_topologies[0]["members"] =
        json!([{"kind":"body","id":"a"},{"kind":"body","id":"b"}]);
    assert!(producer_bodies(&selection, "split", &plan).is_none());
}

#[test]
fn known_control_is_checked_before_unread_options_and_other_sources_stay_refused() {
    let kept = json!({"kind":"side","value":{"side":{"kind":"literal","value":true}}});
    let mut op = inventor_split(kept, true);
    op["value"]["native_options"]["synthetic:unread"] = json!({"kind":"unread"});
    assert!(normalize(&op).unwrap_err().contains("contradicts"));
    op["value"]["native_options"] = json!({});
    assert!(normalize(&op).unwrap_err().contains("kept pieces"));
}

#[test]
fn split_projection_needs_one_body_for_an_unread_or_native_target() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],"containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    let datum = "test:design:feature#1";
    for (id, position) in [("seed", 0), (datum, 1), ("second", 2), ("split", 3)] {
        plan.positions.insert(id.into(), position);
    }
    let seed = json!({"suppressed":{"kind":"literal","value":false},"definition":{"operation":{"kind":"extrude","value":{"profile":{},"output":{"boolean":{"kind":"new_body"}}}}}});
    plan.features.insert("seed".into(), seed.clone());
    plan.features.insert(
        datum.into(),
        json!({"definition":{"operation":{"kind":"datum","value":{}}}}),
    );
    plan.features.insert(
        "second".into(),
        json!({"definition":{"operation":{"kind":"sketch","value":{}}}}),
    );
    let sketches = Sketches::new(&design);
    let binder = Binder::new(&design);
    let native = inventor_split(json!({"kind":"all","value":{}}), false);
    let mut unread = native.clone();
    unread["value"]["mode"]["targets"]["picks"] = json!({"kind":"unread"});
    for (op, refusal) in [(&native, "native split target"), (&unread, "unread")] {
        plan.features.insert(
            "second".into(),
            json!({"definition":{"operation":{"kind":"sketch","value":{}}}}),
        );
        let (row, _) = project(op, "split", &plan, &sketches, &binder).unwrap();
        assert_eq!(row["value"]["targets"], json!({"kind":"only_body"}));
        plan.features.insert("second".into(), seed.clone());
        let why = project(op, "split", &plan, &sketches, &binder).unwrap_err();
        assert!(why.contains(refusal), "{why}");
    }
    let mut unstated = seed.clone();
    unstated.as_object_mut().unwrap().remove("suppressed");
    plan.features.insert("second".into(), unstated);
    let why = project(&unread, "split", &plan, &sketches, &binder).unwrap_err();
    assert!(why.contains("whether it is suppressed"), "{why}");
}

#[test]
fn repeated_resolved_body_picks_form_one_operand() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    plan.input_topologies = vec![
        json!({"input_of":"consumer","bodies":["test:geometry:body#a","test:geometry:body#b"]}),
    ];
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
        {"target":{"kind":"feature_result","value":"test:design:feature#1"},
         "resolved":[{"kind":"body","value":"test:geometry:body#a"}]},
        {"target":{"kind":"feature_result","value":"test:design:feature#2"},
         "resolved":[{"kind":"body","value":"test:geometry:body#a"}]},
        {"target":{"kind":"feature_result","value":"test:design:feature#3"},
         "resolved":[{"kind":"body","value":"test:geometry:body#b"}]}
    ]}});
    assert_eq!(
        named(Some(&selection), "body").unwrap(),
        ["test:geometry:body#a", "test:geometry:body#b"]
    );
    assert_eq!(
        input_bodies(&selection, "consumer", &plan).unwrap(),
        ["test:geometry:body#a", "test:geometry:body#b"]
    );
    let mut ambiguous = selection.clone();
    ambiguous["picks"]["value"][1]["resolved"] = json!([
        {"kind":"body","value":"test:geometry:body#a"},{"kind":"body","value":"test:geometry:body#b"}]);
    // A pick that names several bodies means all of them where the operand is a list.
    assert_eq!(
        named(Some(&ambiguous), "body").unwrap(),
        ["test:geometry:body#a", "test:geometry:body#b"]
    );
    let mut twice = selection.clone();
    twice["picks"]["value"][1]["resolved"] = json!([
        {"kind":"body","value":"test:geometry:body#a"},{"kind":"body","value":"test:geometry:body#a"}]);
    assert!(named(Some(&twice), "body").is_err());
    assert!(input_bodies(&ambiguous, "consumer", &plan).is_err());
    let mut absent = selection;
    absent["picks"]["value"][1]["resolved"] =
        json!([{"kind":"body","value":"test:geometry:body#absent"}]);
    assert!(input_bodies(&absent, "consumer", &plan).is_err());
}
