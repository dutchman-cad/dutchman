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
fn native_face_picks_resolve_only_in_the_consumers_input() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    plan.input_topologies = vec![json!({"id":"input","input_of":"consumer",
        "faces":["test:brep:face#1"]})];
    let mut selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"native","value":{}}}]}});
    assert_eq!(
        historical(Some(&selection), "consumer", &plan).unwrap_err(),
        "a native face reference is not supported yet"
    );
    selection["picks"]["value"][0]["resolved"] =
        json!([{"kind":"face","value":"test:brep:face#1"}]);
    assert_eq!(
        historical(Some(&selection), "consumer", &plan).unwrap(),
        json!({"kind":"historical","value":{"state":"input",
            "faces":["test:brep:face#1"],"native":"design input faces"}})
    );
    selection["picks"]["value"][0]["resolved"] =
        json!([{"kind":"body","value":"test:brep:face#1"}]);
    assert!(historical(Some(&selection), "consumer", &plan).is_err());
    selection["picks"]["value"][0]["resolved"] =
        json!([{"kind":"face","value":"test:brep:face#final-only"}]);
    plan.result_topologies = vec![json!({"id":"final","faces":["test:brep:face#final-only"]})];
    assert!(historical(Some(&selection), "consumer", &plan)
        .unwrap_err()
        .contains("input topology"));
    selection["at"] = json!({"kind":"output"});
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
fn repeated_resolved_body_picks_form_one_operand() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let mut plan = Plan::new(&design).unwrap();
    plan.input_topologies =
        vec![json!({"input_of":"consumer","bodies":["test:model:body#a","test:model:body#b"]})];
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
        {"target":{"kind":"feature_result","value":"test:design:feature#1"},"resolved":[{"kind":"body","value":"test:model:body#a"}]},
        {"target":{"kind":"feature_result","value":"test:design:feature#1"},
         "resolved":[{"kind":"body","value":"test:model:body#a"}]},
        {"target":{"kind":"feature_result","value":"test:design:feature#2"},"resolved":[{"kind":"body","value":"test:model:body#b"}]}
    ]}});
    assert_eq!(
        named(Some(&selection), "body").unwrap(),
        ["test:model:body#a", "test:model:body#b"]
    );
    assert_eq!(
        input_bodies(&selection, "consumer", &plan).unwrap(),
        ["test:model:body#a", "test:model:body#b"]
    );
    let mut ambiguous = selection.clone();
    ambiguous["picks"]["value"][1]["resolved"] = json!([
        {"kind":"body","value":"test:model:body#a"},{"kind":"body","value":"test:model:body#b"}]);
    assert!(named(Some(&ambiguous), "body").is_err());
    assert!(input_bodies(&ambiguous, "consumer", &plan).is_err());
    let mut absent = selection;
    absent["picks"]["value"][1]["resolved"] = json!([{"kind":"body","value":"absent"}]);
    assert!(input_bodies(&absent, "consumer", &plan).is_err());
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
    plan.input_topologies
        .push(json!({"id":"second","input_of":"consumer","bodies":[]}));
    assert!(input_bodies(&selection, "consumer", &plan)
        .unwrap_err()
        .contains("ambiguous"));
}

#[test]
fn moved_native_body_uses_explicit_resolution() {
    let mut selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"native","value":{}},
        "native":{"codec":"test","value":{"kind":"integers","value":[12]}},
        "resolved":[{"kind":"body","value":"resolved-body"}]}]}});
    assert_eq!(
        moved_bodies(Some(&selection)).unwrap(),
        vec!["resolved-body"]
    );
    selection["picks"]["value"][0]["resolved"] = json!([{"kind":"face","value":"face"}]);
    assert!(moved_bodies(Some(&selection)).is_err());
}

#[test]
fn moved_native_body_without_resolution_keeps_its_refusal() {
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"native","value":{}},
        "native":{"codec":"test","value":{"kind":"integers","value":[12]}}}]}});
    assert_eq!(
        moved_bodies(Some(&selection)).unwrap_err(),
        "a native body reference is not supported yet"
    );
}

#[test]
fn moved_native_body_still_refuses_occurrences() {
    let mut selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"native","value":{}},
        "native":{"codec":"test","value":{"kind":"integers","value":[12]}},
        "resolved":[{"kind":"occurrence","value":"test:occurrence#1"}]}]}});
    assert!(moved_bodies(Some(&selection)).is_err());
    selection["picks"]["value"][0]["resolved"] = json!([{"kind":"body","value":"test:body#1"}]);
    for field in ["context", "domain"] {
        let mut contextual = selection.clone();
        contextual["picks"]["value"][0][field] = json!({"occurrence":"test:occurrence#1"});
        assert_eq!(
            moved_bodies(Some(&contextual)).unwrap_err(),
            "moved body instances are not supported yet"
        );
    }
}

#[test]
fn moved_native_body_projects_the_resolved_body_and_motion() {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    let plan = Plan::new(&design).unwrap();
    let sketches = Sketches::new(&design);
    let binder = Binder::new(&design);
    let operation = json!({"kind":"transform_bodies","value":{
        "bodies":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"native","value":{}},
            "native":{"codec":"test","value":{"kind":"integers","value":[12]}},
            "resolved":[{"kind":"body","value":"test:body#1"}]}]}},
        "mode":{"kind":"move"},
        "transformation":{"steps":[{"kind":"translate","value":{
            "direction":{"resolved":[0,1,0]},"distance":{"kind":"literal","value":7}}}]},
        "native_options":{},"source_settings":{}}});
    let (row, _) = project(&operation, "move", &plan, &sketches, &binder).unwrap();
    assert_eq!(
        row,
        json!({"kind":"move_body","value":{
        "bodies":{"kind":"bodies","value":["test:body#1"]},
        "copies":0,"translation":{"x":0.0,"y":7.0,"z":0.0}}})
    );
    let mut fixed = operation;
    fixed["value"]["transformation"] = json!({"steps":[{"kind":"fixed",
        "value":[[1,0,0,0],[0,1,0,7],[0,0,1,0]]}],
        "resolved":[[1,0,0,0],[0,1,0,7],[0,0,1,0]]});
    let (fixed_row, _) = project(&fixed, "move", &plan, &sketches, &binder).unwrap();
    assert_eq!(fixed_row, row);
}

#[test]
fn motion_cache_matches_steps_without_moving_twice() {
    let mut transform = json!({"steps":[{"kind":"translate","value":{
        "direction":{"resolved":[0,1,0]},"distance":{"kind":"literal","value":7}}}]});
    let uncached = motion(&transform).unwrap();
    transform["resolved"] = json!([[1, 0, 0, 0], [0, 1, 0, 7], [0, 0, 1, 0]]);
    assert_eq!(motion(&transform).unwrap(), uncached);
    assert_eq!(uncached, ([0.0, 7.0, 0.0], None));
    transform["resolved"][1][3] = json!(14);
    assert_eq!(
        motion(&transform).unwrap_err(),
        "its stored transform does not match its steps"
    );
}

#[test]
fn motion_cache_composes_translation_steps() {
    let transform = json!({"steps":[
        {"kind":"point_to_point","value":{"from":{"resolved":[1,2,3]},"to":{"resolved":[4,6,8]}}},
        {"kind":"translate","value":{"direction":{"resolved":[1,0,0]},"distance":{"kind":"literal","value":2}}}
    ],"resolved":[[1,0,0,5],[0,1,0,4],[0,0,1,5]]});
    assert_eq!(motion(&transform).unwrap(), ([5.0, 4.0, 5.0], None));
}

#[test]
fn motion_cache_includes_rotation_pivot_and_following_translation() {
    let mut transform = json!({"steps":[
        {"kind":"rotate","value":{"axis":{"resolved":{"origin":[2,0,0],"direction":[0,0,2]}},"angle":{"kind":"literal","value":std::f64::consts::FRAC_PI_2}}},
        {"kind":"translate","value":{"direction":{"resolved":[0,0,1]},"distance":{"kind":"literal","value":3}}}
    ],"resolved":[[0,-1,0,2],[1,0,0,-2],[0,0,1,3]]});
    assert_eq!(motion(&transform).unwrap().0, [0.0, 0.0, 3.0]);
    transform["resolved"][0][1] = json!(1);
    assert_eq!(
        motion(&transform).unwrap_err(),
        "its stored transform does not match its steps"
    );
}

#[test]
fn motion_cache_refuses_malformed_matrices() {
    for cache in [
        json!(null),
        json!([]),
        json!([[1, 0, 0], [0, 1, 0], [0, 0, 1]]),
        json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, "unknown"]]),
    ] {
        let transform = json!({"steps":[{"kind":"translate","value":{
            "direction":{"resolved":[1,0,0]},"distance":{"kind":"literal","value":0}}}],"resolved":cache});
        assert_eq!(
            motion(&transform).unwrap_err(),
            "its stored transform does not match its steps"
        );
    }
}

#[test]
fn fixed_motion_moves_once_and_composes_in_order() {
    let fixed = json!({"kind":"fixed","value":[[0,-1,0,3],[1,0,0,4],[0,0,1,5]]});
    let mut transform = json!({"steps":[fixed],"resolved":[[0,-1,0,3],[1,0,0,4],[0,0,1,5]]});
    let (t, r) = motion(&transform).unwrap();
    assert_eq!(t, [3.0, 4.0, 5.0]);
    validate_motion_cache(&transform["resolved"], t, r.as_ref()).unwrap();
    transform["steps"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"translate","value":{
        "direction":{"resolved":[1,0,0]},"distance":{"kind":"literal","value":2}}}));
    transform["resolved"][0][3] = json!(5);
    let (t, r) = motion(&transform).unwrap();
    assert_eq!(t, [5.0, 4.0, 5.0]);
    validate_motion_cache(&transform["resolved"], t, r.as_ref()).unwrap();
    transform["resolved"][0][3] = json!(7);
    assert_eq!(
        motion(&transform).unwrap_err(),
        "its stored transform does not match its steps"
    );
}

#[test]
fn fixed_motion_refuses_nonrigid_matrices() {
    for matrix in [
        json!([[2, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0]]),
        json!([[1, 0.1, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0]]),
        json!([[-1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0]]),
        json!([[1, 0, 0, 0], [0, 1, 0, 0]]),
        json!([[1, 0, 0, null], [0, 1, 0, 0], [0, 0, 1, 0]]),
    ] {
        assert_eq!(
            motion(&json!({"steps":[{"kind":"fixed","value":matrix}]})).unwrap_err(),
            "its transform is not a rigid move"
        );
    }
}

#[test]
fn fixed_motion_preserves_half_turns_and_rotates_prior_translation() {
    for matrix in [
        json!([[1, 0, 0, 0], [0, -1, 0, 0], [0, 0, -1, 0]]),
        json!([[-1, 0, 0, 0], [0, 1, 0, 0], [0, 0, -1, 0]]),
        json!([[-1, 0, 0, 0], [0, -1, 0, 0], [0, 0, 1, 0]]),
    ] {
        let (t, r) = motion(&json!({"steps":[{"kind":"fixed","value":matrix}]})).unwrap();
        validate_motion_cache(&matrix, t, r.as_ref()).unwrap();
    }
    let matrix = json!([[0, -1, 0, 0], [1, 0, 0, 2], [0, 0, 1, 0]]);
    let (t,r) = motion(&json!({"steps":[
        {"kind":"translate","value":{"direction":{"resolved":[1,0,0]},"distance":{"kind":"literal","value":2}}},
        {"kind":"fixed","value":[[0,-1,0,0],[1,0,0,0],[0,0,1,0]]}
    ]})).unwrap();
    validate_motion_cache(&matrix, t, r.as_ref()).unwrap();
}
