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
fn a_witnessed_combine_pick_needs_its_body_in_the_input() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    plan.positions.insert("maker".into(), 0);
    plan.positions.insert("consumer".into(), 1);
    plan.result_topologies =
        vec![json!({"output_of":"maker","members":[{"kind":"body","id":"test:model:body#a"}]})];
    plan.input_topologies =
        vec![json!({"id":"before","input_of":"consumer","bodies":["test:model:body#b"]})];
    let pick = |target: Value, witness: bool| {
        let mut one =
            json!({"target":target,"resolved":[{"kind":"body","value":"test:model:body#a"}]});
        if witness {
            one["witness"] = json!({"point":{"x":0,"y":0,"z":0}});
        }
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[one]}})
    };
    let native = json!({"kind":"native","value":{}});
    let result = json!({"kind":"feature_result","value":"test:design:feature#1"});
    // An earlier step made the body, but the Combine's own input does not hold it.
    for target in [&native, &result] {
        assert!(
            combine_selection(Some(&pick(target.clone(), true)), "consumer", &plan)
                .unwrap_err()
                .contains("not in this step's input")
        );
        assert!(combine_selection(Some(&pick(target.clone(), false)), "consumer", &plan).is_ok());
    }
    // Once the input holds it, the witness changes nothing.
    plan.input_topologies =
        vec![json!({"id":"before","input_of":"consumer","bodies":["test:model:body#a"]})];
    for target in [native, result] {
        let (row, _) = combine_selection(Some(&pick(target, true)), "consumer", &plan).unwrap();
        assert_eq!(
            row,
            json!({"kind":"historical","value":{"state":"before","bodies":["test:model:body#a"]}})
        );
    }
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
    assert!(named(Some(&ambiguous), "body").is_err());
    assert!(input_bodies(&ambiguous, "consumer", &plan).is_err());
    let mut absent = selection;
    absent["picks"]["value"][1]["resolved"] =
        json!([{"kind":"body","value":"test:geometry:body#absent"}]);
    assert!(input_bodies(&absent, "consumer", &plan).is_err());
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

#[test]
fn a_body_selection_may_state_the_record_that_lists_its_named_bodies() {
    let mut selection = json!({"at":{"kind":"input"},"native":["record"],
        "picks":{"kind":"named","value":[{"target":{"kind":"body","value":"body"}}]}});
    let mut plan = Plan::new(Box::leak(Box::new(
        json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]}),
    )))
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

/// A pick of one synthetic body; `name` keeps two picks of one body distinct, as real ones are.
fn picked(name: u8, body: u8) -> Value {
    json!({"target":{"kind":"feature_result","value":format!("test:design:feature#{name}")},
        "resolved":[{"kind":"body","value":format!("test:model:body#{body}")}]})
}

fn named_picks(picks: &[Value]) -> Value {
    json!({"at":{"kind":"input"},"picks":{"kind":"named","value":picks}})
}

fn input_plan() -> Plan<'static> {
    // The plan borrows the design; a test can leave this one allocated.
    let design = Box::leak(Box::new(
        json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]}),
    ));
    let mut plan = Plan::new(design).unwrap();
    plan.input_topologies = vec![json!({"id":"input","input_of":"consumer",
        "bodies":["test:model:body#1","test:model:body#2"]})];
    plan
}

#[test]
fn repeated_picks_of_one_body_count_once_in_a_combine() {
    let plan = input_plan();
    let alias = {
        let mut pick = picked(4, 2);
        pick["resolution"] = json!({"kind":"alias"});
        pick
    };
    for picks in [
        vec![picked(1, 2), picked(2, 1), picked(3, 2)],
        vec![picked(1, 2), picked(2, 1), picked(1, 2)],
        vec![picked(1, 2), picked(2, 1), alias.clone()],
    ] {
        let (row, _) = combine_selection(Some(&named_picks(&picks)), "consumer", &plan).unwrap();
        assert_eq!(
            row,
            json!({"kind":"bodies","value":["test:model:body#2","test:model:body#1"]})
        );
        // Outside a set of bodies the repeat is still refused.
        assert!(selection(Some(&named_picks(&picks))).is_err());
    }
    // A mark with no other pick to repeat is not proof of anything.
    assert!(combine_selection(Some(&named_picks(&[alias])), "consumer", &plan).is_err());
}

#[test]
fn repeated_picks_of_one_body_move_it_once() {
    let twice = named_picks(&[picked(1, 2), picked(2, 1), picked(3, 2)]);
    assert_eq!(
        moved_bodies(Some(&twice)).unwrap(),
        ["test:model:body#2", "test:model:body#1"]
    );
    // A pick with several resolutions is not collapsed; the mapper refuses the repeat.
    let mut several = picked(3, 2);
    several["resolved"] = json!([{"kind":"body","value":"test:model:body#2"},
        {"kind":"body","value":"test:model:body#1"}]);
    let kept = moved_bodies(Some(&named_picks(&[picked(1, 2), several]))).unwrap();
    assert_eq!(kept.len(), 3);
}

#[test]
fn repeated_picks_of_one_input_body_count_once() {
    let plan = input_plan();
    let twice = named_picks(&[picked(1, 2), picked(2, 1), picked(3, 2)]);
    assert_eq!(
        input_bodies(&twice, "consumer", &plan).unwrap(),
        ["test:model:body#1", "test:model:body#2"]
    );
}

#[test]
fn a_repeat_does_not_hide_a_pick_that_is_refused_on_its_own() {
    let plan = input_plan();
    let mut other_body = picked(3, 2);
    other_body["target"] = json!({"kind":"body","value":"test:model:body#1"});
    for picks in [
        [picked(1, 2), other_body.clone()],
        [other_body.clone(), picked(1, 2)],
    ] {
        let selected = named_picks(&picks);
        for error in [
            input_bodies(&selected, "consumer", &plan).unwrap_err(),
            moved_bodies(Some(&selected)).unwrap_err(),
            combine_selection(Some(&selected), "consumer", &plan).unwrap_err(),
        ] {
            assert!(error.contains("ambiguous"), "{error}");
        }
    }
    let mut several = picked(3, 2);
    several["resolved"] = json!([{"kind":"body","value":"test:model:body#2"},
        {"kind":"body","value":"test:model:body#1"}]);
    let mut instance = picked(3, 2);
    instance["context"] = json!({"occurrence":"instance"});
    for bad in [several, instance] {
        let selected = named_picks(&[picked(1, 2), bad]);
        assert!(input_bodies(&selected, "consumer", &plan).is_err());
        assert!(combine_selection(Some(&selected), "consumer", &plan).is_err());
    }
    let mut ambiguous = input_plan();
    let state = ambiguous.input_topologies[0].clone();
    ambiguous.input_topologies.push(state);
    let twice = named_picks(&[picked(1, 2), picked(3, 2)]);
    assert!(input_bodies(&twice, "consumer", &ambiguous)
        .unwrap_err()
        .contains("ambiguous"));
}

#[test]
fn repeated_faces_and_edges_stay_refused() {
    for expected in ["face", "edge"] {
        let pick = |name: u8| {
            json!({"target":{"kind":"feature_result","value":format!("test:design:feature#{name}")},
                "resolved":[{"kind":expected,"value":format!("test:model:{expected}#1")}]})
        };
        assert_eq!(
            named(Some(&named_picks(&[pick(1), pick(2)])), expected).unwrap_err(),
            "its body selection repeats a body"
        );
    }
}

#[test]
fn a_pinned_combine_operand_counts_one_body_once_and_a_seed_list_does_not() {
    let mut plan = input_plan();
    plan.positions.insert("test:design:feature#1".into(), 0);
    plan.positions.insert("consumer".into(), 1);
    let pick = json!({"target":{"kind":"feature_result","value":"test:design:feature#1"},
        "resolved":[{"kind":"body","value":"test:model:body#1"}]});
    let mut selected = named_picks(&[pick.clone(), pick]);
    selected["at"] = json!({"kind":"pinned","value":{"kind":"after",
        "value":{"kind":"feature","value":"test:design:feature#1"}}});
    let (row, _) = combine_selection(Some(&selected), "consumer", &plan).unwrap();
    assert_eq!(
        row,
        json!({"kind":"generated","value":{"bodies":[
            {"feature":"test:design:feature#1","local_id":"test:model:body#1"}]}})
    );
    assert!(
        crate::design_history::pattern::generated_seeds(&selected, "consumer", &plan, false)
            .is_err()
    );
}

#[test]
fn face_edits_accept_a_source_record_beside_a_proven_input_face() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    let plane =
        |z: i32| json!({"kind":"plane","origin":{"x":0,"y":0,"z":z},"normal":{"x":0,"y":0,"z":1}});
    plan.input_topologies = vec![json!({"id":"input","input_of":"consumer",
        "faces":["low","high"],"face_geometry":[
            {"face":"low","surface":plane(0),"reversed":false},
            {"face":"high","surface":plane(7),"reversed":false}]})];
    let sketches = Sketches::new(&design);
    let binder = Binder::new(&design);
    let delete = |picks: Value| {
        let operation = json!({"kind":"delete_faces","value":{
            "faces":{"at":{"kind":"input"},"picks":{"kind":"named","value":picks}},
            "heal":{"kind":"extend"},"native_options":{},"source_settings":{}}});
        project(&operation, "consumer", &plan, &sketches, &binder).map(|(row, _)| row)
    };
    let record = json!({"codec":"synthetic","value":{"kind":"integers","value":[7]}});
    let low = json!({"target":{"kind":"feature_result","value":"test:design:feature#1"},
        "resolved":[{"kind":"face","value":"low"}]});
    for high in [
        json!({"target":{"kind":"native","value":{}},"native":record,
            "resolved":[{"kind":"face","value":"high"}]}),
        json!({"target":{"kind":"feature_result","value":"test:design:feature#1"},
            "native":record,"resolved":[{"kind":"face","value":"high"}]}),
        json!({"target":{"kind":"native","value":{}},"native":record,
            "witness":{"surface":plane(7)}}),
    ] {
        let row = delete(json!([low, high])).unwrap();
        assert_eq!(row["kind"], "delete_face");
        assert_eq!(
            row["value"]["faces"]["value"]["faces"],
            json!(["low", "high"])
        );
        assert_eq!(row["value"]["faces"]["value"]["state"], "input");
    }
    for unproven in [
        json!({"target":{"kind":"native","value":{}},"native":record}),
        json!({"target":{"kind":"native","value":{}},"native":record,
            "resolved":[{"kind":"face","value":"later"}]}),
        json!({"target":{"kind":"native","value":{}},"witness":{"surface":plane(3)}}),
    ] {
        let refused = delete(json!([low, unproven])).unwrap_err();
        assert!(
            refused.contains("neither a resolved input face"),
            "{refused}"
        );
    }
}
