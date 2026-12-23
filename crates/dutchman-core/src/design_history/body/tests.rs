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

/// A plan with a body maker, two datum planes and a sketch around the feature `split`. The
/// split's input state holds one body with a flat and a round face.
fn split_plan(design: &Value) -> Plan {
    let mut plan = Plan::new(design).unwrap();
    for (id, position) in [("maker", 0), ("plane", 1), ("split", 2), ("later", 3)] {
        plan.positions.insert(id.into(), position);
        let kind = if id == "maker" { "extrude" } else { "datum" };
        plan.features.insert(
            id.into(),
            json!({"id":id,"definition":{"operation":{"kind":kind}}}),
        );
    }
    plan.input_topologies = vec![json!({"id":"input","input_of":"split",
        "bodies":["test:model:body#1","test:model:body#2"],
        "faces":["test:model:face#flat","test:model:face#round"],
        "face_geometry":[
            {"face":"test:model:face#flat","surface":{"kind":"plane"},"reversed":false},
            {"face":"test:model:face#round","surface":{"kind":"cylinder"},"reversed":false}]})];
    plan
}

/// Native picks of entities the state before the split holds, with their source record names.
fn native_picks(expected: &str, ids: &[&str]) -> Value {
    let picks: Vec<Value> = ids
        .iter()
        .enumerate()
        .map(|(n, id)| {
            json!({"target":{"kind":"native","value":{}},
                "native":{"codec":"sldprt","value":{"kind":"integers","value":[n]}},
                "resolved":[{"kind":expected,"value":id}]})
        })
        .collect();
    json!({"at":{"kind":"input"},"native":["test:record#1"],"picks":{"kind":"named","value":picks}})
}

fn datum_picks(ids: &[&str]) -> Value {
    let picks: Vec<Value> = ids
        .iter()
        .map(|id| json!({"target":{"kind":"datum","value":{"feature":id}}}))
        .collect();
    json!({"at":{"kind":"input"},"picks":{"kind":"named","value":picks}})
}

fn plane_tool(id: &str) -> Value {
    json!({"kind":"plane","after":[],"resolved_in":{},"inputs":[{
        "role":{"subject":"whole","relation":{"kind":"coincident"}},
        "reference":{"kind":"picks","value":datum_picks(&[id])}}]})
}

fn split_operation(targets: Value, tools: Value) -> Value {
    json!({"kind":"split","value":{"native_options":{},"source_settings":{},
        "mode":{"kind":"by_tools","targets":targets,"tools":tools}}})
}

const EMPTY_DESIGN: &str = r#"{"scopes":[{"definition":"part","roots":["root"]}],
    "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]}"#;

fn projected_split(operation: &Value) -> Projection {
    let design: Value = serde_json::from_str(EMPTY_DESIGN).unwrap();
    let plan = split_plan(&design);
    project(
        operation,
        "split",
        &plan,
        &Sketches::new(&design),
        &Binder::new(&design),
    )
}

#[test]
fn a_split_without_a_stated_result_keeps_its_one_body_and_its_plane_or_face() {
    let body = native_picks("body", &["test:model:body#1"]);
    let (row, used) = projected_split(&split_operation(body.clone(), plane_tool("plane"))).unwrap();
    assert_eq!(
        row,
        json!({"kind":"split_body","value":{
            "targets":{"kind":"historical","value":{"state":"input","bodies":["test:model:body#1"]}},
            "tool":{"kind":"plane","value":{"plane":"plane"}},
            "kept":{"kind":"stored_result"}}})
    );
    assert_eq!(used, ["plane"]);

    let face = json!({"kind":"geometry","tools":native_picks("face", &["test:model:face#flat"])});
    let (row, used) = projected_split(&split_operation(body, face)).unwrap();
    assert_eq!(row["value"]["tool"]["kind"], "faces");
    assert_eq!(
        row["value"]["tool"]["value"]["value"]["faces"],
        json!(["test:model:face#flat"])
    );
    assert!(used.is_empty());
}

#[test]
fn a_split_without_a_stated_result_names_the_operand_it_is_missing() {
    let one = || native_picks("body", &["test:model:body#1"]);
    let geometry = |tools: Value| json!({"kind":"geometry","tools":tools});
    let unread = json!({"at":{"kind":"input"},"picks":{"kind":"unread"}});
    let unresolved = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"native","value":{}}}]}});
    let mut moved_plane = plane_tool("plane");
    moved_plane["after"] = json!([{"kind":"translate"}]);
    let mut part = plane_tool("plane");
    part["inputs"][0]["reference"]["value"]["picks"]["value"][0]["target"]["value"]["part"] =
        json!("x_axis");
    for (targets, tools, reason) in [
        (
            unread.clone(),
            plane_tool("plane"),
            "does not state which bodies it cuts",
        ),
        (
            unresolved.clone(),
            plane_tool("plane"),
            "not resolved in this feature's earlier input",
        ),
        (
            native_picks("body", &["test:model:body#1", "test:model:body#2"]),
            plane_tool("plane"),
            "splitting several bodies at once",
        ),
        (
            native_picks("body", &["test:model:body#absent"]),
            plane_tool("plane"),
            "not resolved in this feature's earlier input",
        ),
        (one(), plane_tool("later"), "does not come before it"),
        (one(), plane_tool("maker"), "is not a datum plane"),
        (one(), plane_tool("absent"), "splitting datum is missing"),
        (one(), moved_plane, "not one stated datum plane"),
        (one(), part, "one part of a datum"),
        (one(), geometry(unread), "does not state what cuts the body"),
        (
            one(),
            geometry(unresolved),
            "splitting face is not resolved",
        ),
        (
            one(),
            geometry(datum_picks(&["plane", "maker"])),
            "multiple splitting datum planes",
        ),
        (
            one(),
            geometry(native_picks(
                "face",
                &["test:model:face#flat", "test:model:face#round"],
            )),
            "several faces or planes at once",
        ),
    ] {
        let why = projected_split(&split_operation(targets, tools)).unwrap_err();
        assert!(why.contains(reason), "{why} does not say {reason}");
    }
    let mut opaque = split_operation(one(), plane_tool("plane"));
    opaque["value"]["native_options"] = json!({"test:option":true});
    assert!(projected_split(&opaque)
        .unwrap_err()
        .contains("native_options"));
}

#[test]
fn a_split_that_states_its_method_still_keeps_every_piece() {
    // The neighbor: a stated intersection reads as before, without a stored-result proof.
    let operation = json!({"kind":"split","value":{"native_options":{},"source_settings":{},
        "mode":{"kind":"by_tools","targets":native_picks("body", &["test:model:body#1"]),
            "tools":{"kind":"geometry","tools":{"at":{"kind":"input"},"picks":{"kind":"named",
                "value":[{"target":{"kind":"feature_result","value":"plane"}}]}},
                "extend":{"kind":"off"}},
            "method":{"kind":"intersect"}}}});
    assert!(!leaves_result_unstated(payload(&operation)));
    assert!(!projects_a_sketch(payload(&operation)));
    let row = normalize(&operation).unwrap();
    assert!(row["value"].get("kept").is_none());
    assert_eq!(row["value"]["tool"]["value"]["plane"], "plane");
}

#[test]
fn a_projected_split_line_states_whether_its_faces_are_flat() {
    let line = |targets: Value| {
        json!({"kind":"split","value":{"native_options":{},"source_settings":{},
            "mode":{"kind":"by_tools","targets":targets,
                "tools":{"kind":"geometry","tools":{"at":{"kind":"input"},"picks":{"kind":"named",
                    "value":[{"target":{"kind":"sketch","value":"test:model:sketch#absent"}}]}}},
                "method":{"kind":"project","value":{"kind":"sketch_normal"}},
                "kept":{"kind":"all","value":{}}}}})
    };
    for (faces, flat) in [
        (&["test:model:face#flat"][..], true),
        (&["test:model:face#round"][..], false),
        (
            &["test:model:face#flat", "test:model:face#round"][..],
            false,
        ),
    ] {
        let (row, _) = projected_split(&line(native_picks("face", faces))).unwrap();
        assert_eq!(row["kind"], "split_face");
        assert_eq!(row["value"]["targets"]["value"]["faces"], json!(faces));
        assert_eq!(
            row["value"]["method"],
            json!({"kind":"sketch_projection","flat_targets":flat})
        );
        // A sketch outside the history is handed on unresolved, never replaced by another.
        assert_eq!(
            row["value"]["tool"],
            json!({"kind":"path","value":{"kind":"unresolved"}})
        );
    }
    let (row, _) =
        projected_split(&line(native_picks("face", &["test:model:face#absent"]))).unwrap();
    assert_eq!(row["value"]["targets"], json!({"kind":"unresolved"}));
}
