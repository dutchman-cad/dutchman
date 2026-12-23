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

#[test]
fn an_incomplete_motion_names_the_missing_part() {
    let known = json!({"resolved":{"x":0.0,"y":0.0,"z":0.0}});
    let up = json!({"resolved":{"x":0.0,"y":0.0,"z":1.0}});
    for (step, missing) in [
        (
            json!({"kind":"translate","value":{"distance":{"kind":"literal","value":7}}}),
            "the direction",
        ),
        (
            json!({"kind":"translate","value":{"direction":up}}),
            "distance",
        ),
        (
            json!({"kind":"point_to_point","value":{"from":{},"to":known}}),
            "the start point",
        ),
        (
            json!({"kind":"point_to_point","value":{"from":known}}),
            "the end point",
        ),
        (
            json!({"kind":"components","value":{"delta":[]}}),
            "the frame",
        ),
        (
            json!({"kind":"rotate","value":{"angle":{"kind":"literal","value":1}}}),
            "the axis",
        ),
    ] {
        let reason = motion(&json!({"steps":[step]})).unwrap_err();
        assert!(reason.contains(missing), "{reason}");
    }
}
/// A stored placement as cadmpeg states a Fusion Move: one fixed step and the same matrix as
/// the result of the steps.
fn fixed(matrix: &Value) -> Value {
    json!({"steps":[{"kind":"fixed","value":matrix}],"resolved":matrix})
}

#[test]
fn a_fixed_translation_keeps_its_stored_coordinates() {
    let matrix = json!([
        [1.0, 0.0, 0.0, 12.300_000_000_000_001],
        [0.0, 1.0, 0.0, -4.7],
        [0.0, 0.0, 1.0, 0.0]
    ]);
    let (delta, rotation) = motion(&fixed(&matrix)).unwrap();
    assert_eq!(delta, [12.300_000_000_000_001, -4.7, 0.0]);
    assert!(rotation.is_none());
}

#[test]
fn a_fixed_turn_becomes_an_axis_an_angle_and_the_translation_after_it() {
    let (sin, cos) = 0.3_f64.sin_cos();
    let turns = [
        // A quarter turn, half turns about an axis and between two axes, and a small one.
        (
            json!([[0, -1, 0, 5], [1, 0, 0, 6], [0, 0, 1, 7]]),
            std::f64::consts::FRAC_PI_2,
        ),
        (
            json!([[1, 0, 0, 5], [0, -1, 0, 6], [0, 0, -1, 7]]),
            std::f64::consts::PI,
        ),
        (
            json!([[0, 1, 0, 5], [1, 0, 0, 6], [0, 0, -1, 7]]),
            std::f64::consts::PI,
        ),
        (
            json!([[cos, 0, sin, 5], [0, 1, 0, 6], [-sin, 0, cos, 7]]),
            0.3,
        ),
        (
            json!([[-cos, 0, sin, 5], [0, 1, 0, 6], [-sin, 0, -cos, 7]]),
            std::f64::consts::PI - 0.3,
        ),
    ];
    for (matrix, angle) in turns {
        let (delta, rotation) = motion(&fixed(&matrix)).unwrap();
        assert_eq!(delta, [5.0, 6.0, 7.0], "{matrix}");
        let rotation = rotation.unwrap();
        assert_eq!(rotation["origin"], xyz([0.0; 3]));
        assert!((rotation["angle"].as_f64().unwrap() - angle).abs() < 1e-9);
        // Axis and angle together say the same turn as the matrix, sign included.
        let written = turned(
            [0.0; 3],
            vector(&rotation["direction"]).unwrap(),
            rotation["angle"].as_f64().unwrap(),
            delta,
        )
        .unwrap();
        assert!(same_placement(&written, &placement(&matrix).unwrap()));
    }
}

#[test]
fn a_fixed_transform_that_is_no_rigid_motion_is_refused_by_name() {
    for (matrix, reason) in [
        (
            json!([[2, 0, 0, 0], [0, 2, 0, 0], [0, 0, 2, 0]]),
            "scales or shears",
        ),
        (
            json!([[1, 0.5, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0]]),
            "scales or shears",
        ),
        (
            json!([[-1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0]]),
            "mirrors",
        ),
        (json!([[1, 0, 0, 0], [0, 1, 0, 0]]), "3 by 4 matrix"),
        (json!([[1, 0, 0], [0, 1, 0], [0, 0, 1]]), "3 by 4 matrix"),
        (
            json!([[1, 0, 0, null], [0, 1, 0, 0], [0, 0, 1, 0]]),
            "3 by 4 matrix",
        ),
    ] {
        let why = motion(&fixed(&matrix)).unwrap_err();
        assert!(why.contains(reason), "{matrix}: {why}");
    }
}

#[test]
fn a_stored_transform_result_only_confirms_the_steps() {
    let matrix = json!([[1, 0, 0, 3], [0, 1, 0, 0], [0, 0, 1, 0]]);
    let mut value = fixed(&matrix);
    value["resolved"][0][3] = json!(4);
    assert!(motion(&value).unwrap_err().contains("disagree"));
    // Steps of other kinds are checked the same way.
    let mut value = json!({"steps":[{"kind":"rotate","value":{
        "axis":{"resolved":{"origin":xyz([1.0,0.0,0.0]),"direction":xyz([0.0,0.0,1.0])}},
        "angle":{"kind":"literal","value":std::f64::consts::FRAC_PI_2}}}],
        "resolved":[[0,-1,0,1],[1,0,0,-1],[0,0,1,0]]});
    assert!(motion(&value).unwrap().1.is_some());
    value["resolved"][1][3] = json!(1);
    assert!(motion(&value).unwrap_err().contains("disagree"));
}

#[test]
fn a_fixed_turn_after_another_step_is_refused() {
    let shift = json!({"kind":"fixed","value":[[1,0,0,3],[0,1,0,0],[0,0,1,0]]});
    let turn = json!({"kind":"fixed","value":[[0,-1,0,0],[1,0,0,0],[0,0,1,0]]});
    let why = motion(&json!({"steps":[shift, turn]})).unwrap_err();
    assert!(why.contains("after an earlier step"), "{why}");
    // The other way round it is one turn and one translation.
    let (delta, rotation) = motion(&json!({"steps":[turn, shift]})).unwrap();
    assert_eq!(delta, [3.0, 0.0, 0.0]);
    assert!(rotation.is_some());
}

#[test]
fn a_moved_body_binds_by_its_resolved_identity() {
    let pick = |resolved: bool| {
        let mut pick = json!({"target":{"kind":"native","value":{}},
            "native":{"codec":"f3d","value":{"kind":"integers","value":[1]}}});
        if resolved {
            pick["resolved"] = json!([{"kind":"body","value":"test:model:body#1"}]);
        }
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[pick]}})
    };
    assert_eq!(
        moved_bodies(Some(&pick(true))).unwrap(),
        ["test:model:body#1"]
    );
    assert!(moved_bodies(Some(&pick(false)))
        .unwrap_err()
        .contains("native body reference"));
}

/// A copy of what `picks` name, at its input.
fn copy_of(picks: &Value) -> Value {
    json!({"source":{"at":{"kind":"input"},"picks":{"kind":"named","value":picks}},
        "native_options":{},"source_settings":{}})
}

/// A pick the source resolves to the topology `kind` names.
fn resolved_pick(kind: &str, id: &str) -> Value {
    json!({"target":{"kind":"native","value":{}},"resolved":[{"kind":kind,"value":id}]})
}

fn empty_plan() -> Plan {
    let design = json!({"scopes":[{"definition":"part","roots":["root"]}], "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
    Plan::new(&design).unwrap()
}

#[test]
fn a_copy_of_one_body_is_a_copying_move_that_moves_nothing() {
    let value = copy_of(&json!([resolved_pick("body", "test:model:body#1")]));
    let row = extracted(&value, "consumer", &empty_plan()).unwrap();
    assert_eq!(
        row,
        json!({"kind":"move_body","value":{
            "bodies":{"kind":"bodies","value":["test:model:body#1"]},
            "copies":1,"translation":{"x":0.0,"y":0.0,"z":0.0}}})
    );
}

#[test]
fn a_copy_that_is_not_one_resolved_body_is_refused_by_name() {
    let body = resolved_pick("body", "test:model:body#1");
    let mut reversed = copy_of(&json!([body]));
    reversed["reversed"] = json!(true);
    let mut current = copy_of(&json!([body]));
    current["source"]["at"] = json!({"kind":"current"});
    for (value, reason) in [
        (
            copy_of(&json!([{"target":{"kind":"native","value":{}}}])),
            "not resolved",
        ),
        (copy_of(&json!([])), "not resolved"),
        (
            copy_of(&json!([resolved_pick("face", "test:brep:face#1")])),
            "faces into a new surface body",
        ),
        (
            copy_of(&json!([resolved_pick("edge", "test:brep:edge#1")])),
            "wire body",
        ),
        (
            copy_of(&json!([body, resolved_pick("body", "test:model:body#2")])),
            "several bodies",
        ),
        (reversed, "reversed faces"),
        (current, "at its input"),
    ] {
        let why = extracted(&value, "consumer", &empty_plan()).unwrap_err();
        assert!(why.contains(reason), "{why}");
    }
}

#[test]
fn a_boolean_into_a_new_component_keeps_its_shape_and_says_so() {
    let flag = |on: bool| json!({"kind":"bool","value":{"kind":"literal","value":on}});
    let mut op = json!({"kind":"combine","value":{"tools_after":"kept","op":{"kind":"join"},
        "native_options":{"f3d:combine_new_component":flag(true)},"source_settings":{}}});
    assert_eq!(
        normalize(&op).unwrap().pointer("/value/op"),
        Some(&json!("join"))
    );
    assert!(new_component_note(&op).unwrap().contains("new component"));

    op["value"]["native_options"]["unknown"] = json!(true);
    assert!(normalize(&op)
        .unwrap_err()
        .contains("its Boolean native_options"));
    op["value"]["native_options"] = json!({"f3d:combine_new_component":flag(false)});
    assert!(normalize(&op).is_err());
    assert!(new_component_note(&op).is_none());
    let split = json!({"kind":"split","value":{"mode":{"kind":"mutual"},
        "native_options":{"f3d:combine_new_component":flag(true)},"source_settings":{}}});
    assert!(normalize(&split)
        .unwrap_err()
        .contains("split native_options"));
}
