#![cfg(feature = "design-port-tests")]
use dutchman_core::design_port::{read_hidden, read_retention, Fallback, ReadView, Source};
use serde_json::json;

fn document() -> serde_json::Value {
    json!({"model":{"product_definitions":[{"id":"part", "bodies":["body"]}]}, "geometry":{"bodies":[{"id":"body", "visible":false}]},
        "design":{"scopes":[{"definition":"part", "roots":["root"], "occurrences":{}}],
        "containers":[{"kind":"ordered", "value":{"id":"root", "kind":"timeline",
            "members":[{"kind":"feature","value":"feature"}], "folders":[], "rollback":{"kind":"end"}}}],
        "features":[{"id":"feature", "suppressed":{"kind":"literal","value":true}}]}})
}

#[test]
fn design_only_visibility_and_retention_keep_identities() {
    let view = ReadView::from_test_document(document());
    let hidden = read_hidden(&view, "part", |_| vec![]);
    assert_eq!(hidden.source, Source::Design, "{:?}", hidden.fallback);
    assert_eq!(hidden.rows[0].bodies, ["body".to_owned()].into());
    assert_eq!(
        hidden.rows[0].suppressed_features,
        ["feature".to_owned()].into()
    );
    let retained = read_retention(&view, "part", &[], |_| vec![]);
    assert_eq!(retained.source, Source::Design);
    assert_eq!(
        retained.rows[0].ids,
        ["part", "root", "feature", "body"]
            .map(str::to_owned)
            .into()
    );
}

#[test]
fn incomplete_scope_rolls_back_the_whole_read() {
    let mut wire = document();
    wire["design"]["features"][0]
        .as_object_mut()
        .unwrap()
        .remove("suppressed");
    let view = ReadView::from_test_document(wire);
    let hidden = read_hidden(&view, "part", |_| vec![]);
    assert_eq!(hidden.source, Source::Legacy);
    assert!(matches!(hidden.fallback, Some(Fallback::Incomplete(_))));
    assert!(hidden.rows.is_empty());
    let retained = read_retention(&view, "part", &["absent".into()], |_| vec![]);
    assert_eq!(retained.source, Source::Legacy);
    assert!(matches!(retained.fallback, Some(Fallback::Incomplete(_))));
}

#[test]
fn scope_collisions_are_not_combined() {
    let mut wire = document();
    let scope = wire["design"]["scopes"][0].clone();
    wire["design"]["scopes"].as_array_mut().unwrap().push(scope);
    let view = ReadView::from_test_document(wire);
    assert_eq!(
        read_hidden(&view, "part", |_| vec![]).fallback,
        Some(Fallback::AmbiguousScope)
    );
    assert_eq!(
        read_retention(&view, "part", &[], |_| vec![]).fallback,
        Some(Fallback::AmbiguousScope)
    );
}

#[test]
fn hidden_and_suppressed_ancestors_conceal_nested_occurrences() {
    for state in [json!({"visible":false}), json!({"suppressed":true})] {
        let mut wire = document();
        wire["model"]["occurrences"] = json!([
            {"id":"a","parent":{"kind":"root"},"visible":true},
            {"id":"b","parent":{"occurrence":"a"},"visible":true},
            {"id":"c","parent":{"occurrence":"b"},"visible":true}]);
        wire["design"]["scopes"][0]["occurrences"] = json!({"a":state});
        let result = read_hidden(&ReadView::from_test_document(wire), "part", |_| vec![]);
        assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
        assert_eq!(
            result.rows[0].concealed_occurrences,
            ["a", "b", "c"].map(str::to_owned).into()
        );
    }
}

#[test]
fn occurrence_cycles_and_missing_parents_fall_back_atomically() {
    for parent in ["a", "missing"] {
        let mut wire = document();
        wire["model"]["occurrences"] = json!([{"id":"a","parent":{"occurrence":parent}}]);
        let sentinel = dutchman_core::design_port::Hidden {
            bodies: ["legacy".to_owned()].into(),
            suppressed_features: Default::default(),
            occurrences: json!({}),
            concealed_occurrences: Default::default(),
        };
        let result = read_hidden(&ReadView::from_test_document(wire), "part", |_| {
            vec![sentinel.clone()]
        });
        assert_eq!(result.rows, vec![sentinel]);
        assert!(matches!(result.fallback, Some(Fallback::Incomplete(_))));
    }
}

#[test]
fn retention_follows_geometry_children_and_ignores_labels() {
    let mut wire = document();
    wire["geometry"]["regions"] = json!([{"id":"region","body":"body","shells":["shell"]}]);
    wire["geometry"]["shells"] = json!([{"id":"shell"}]);
    wire["geometry"]["faces"] = json!([{"id":"face","shell":"shell"}]);
    wire["design"]["features"][0]["label"] = json!("unrelated");
    wire["geometry"]["points"] = json!([{"id":"unrelated"}]);
    let result = read_retention(
        &ReadView::from_test_document(wire),
        "part",
        &["body".into()],
        |_| vec![],
    );
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(
        result.rows[0].ids,
        ["part", "root", "feature", "body", "region", "shell", "face"]
            .map(str::to_owned)
            .into()
    );
}

#[test]
fn ancestry_depth_and_unknown_state_fields_have_named_fallbacks() {
    let mut wire = document();
    wire["model"]["occurrences"] = serde_json::Value::Array((0..65).map(|n| {
        json!({"id":format!("o{n}"),"parent":if n == 0 {json!({"kind":"root"})} else {json!({"occurrence":format!("o{}",n-1)})}})
    }).collect());
    let result = read_hidden(
        &ReadView::from_test_document(wire.clone()),
        "part",
        |_| vec![],
    );
    assert_eq!(
        result.fallback,
        Some(Fallback::Incomplete(
            "occurrence ancestry is cyclic or exceeds the depth limit".into()
        ))
    );
    wire["model"]["occurrences"] = json!([{"id":"a","parent":{"kind":"root"}}]);
    wire["design"]["scopes"][0]["occurrences"] = json!({"a":{"configuration":"unknown"}});
    let result = read_hidden(&ReadView::from_test_document(wire), "part", |_| vec![]);
    assert_eq!(
        result.fallback,
        Some(Fallback::Incomplete(
            "occurrence state fields are not supported yet".into()
        ))
    );
}

#[test]
fn native_container_visibility_falls_back_as_a_whole_scope() {
    let mut wire = document();
    wire["native"] = json!({"fcstd":{"objects":[]}});
    let sentinel = dutchman_core::design_port::Hidden {
        bodies: ["legacy-container-body".to_owned()].into(),
        suppressed_features: Default::default(),
        occurrences: json!({}),
        concealed_occurrences: Default::default(),
    };
    let result = read_hidden(&ReadView::from_test_document(wire), "part", |_| {
        vec![sentinel.clone()]
    });
    assert_eq!(result.rows, vec![sentinel]);
    assert_eq!(
        result.fallback,
        Some(Fallback::Incomplete(
            "native container visibility is not supported yet".into()
        ))
    );
}

#[test]
fn missing_retention_roots_return_only_the_legacy_scope() {
    let mut wire = document();
    wire["design"]["scopes"][0]["roots"] = json!(["root", "absent"]);
    let sentinel = dutchman_core::design_port::Retained {
        ids: ["legacy".to_owned()].into(),
    };
    let result = read_retention(&ReadView::from_test_document(wire), "part", &[], |_| {
        vec![sentinel.clone()]
    });
    assert_eq!(result.rows, vec![sentinel]);
    assert_eq!(
        result.fallback,
        Some(Fallback::Incomplete(
            "a retention scope root is missing".into()
        ))
    );
}
