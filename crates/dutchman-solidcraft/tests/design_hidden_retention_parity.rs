#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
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
        // The legacy graph receives the equivalent projected suppression state.
        let mut legacy = wire["model"].clone();
        legacy["occurrences"][0]["visible"] = json!(false);
        let expected = dutchman_core::design_port::Hidden::legacy_concealed(&legacy);
        let result = read_hidden(&ReadView::from_test_document(wire), "part", |_| vec![]);
        assert_eq!(result.rows[0].concealed_occurrences, expected);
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
fn retained_identities_equal_the_legacy_reproduction_subset() {
    use dutchman_core::{ir_wire, Model};
    use serde_json::Value;
    use std::collections::BTreeSet;
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let model = Model {
        ir,
        fidelity: None,
        name: "Synthetic retention".into(),
        source_file: None,
        assembly: None,
        source_step: None,
        merge_bodies: false,
        openscad: None,
        configuration_geometry: Default::default(),
    };
    let legacy = dutchman_core::repro::subset(&model, "product_definitions", 0).unwrap();
    let mut wire = ir_wire::to_value(&model.ir).unwrap();
    let definition = wire["model"]["product_definitions"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    wire["design"] = json!({"scopes":[{"definition":definition,"roots":[],"occurrences":{}}]});
    let result = read_retention(
        &ReadView::from_test_document(wire),
        &definition,
        &[],
        |_| vec![],
    );
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    let selected = ir_wire::to_value(&legacy.ir).unwrap();
    let expected: BTreeSet<String> = ["model", "geometry"]
        .into_iter()
        .flat_map(|home| selected[home].as_object().unwrap().values())
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|row| row.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let typed = dutchman_core::design_port::legacy_retained_ids(&model.ir, &expected).unwrap();
    assert_eq!(result.rows[0].ids, typed);
    assert_eq!(result.rows[0].ids, expected);
}

#[test]
fn nested_hidden_bodies_and_shared_instances_match_legacy() {
    for shared in [false, true] {
        let mut wire = document();
        wire["geometry"]["bodies"][0]["visible"] = json!(true);
        wire["model"]["occurrences"] = json!([
            {"id":"a","parent":{"kind":"root"},"visible":false},
            {"id":"b","parent":{"occurrence":"a"},"visible":true,"prototype":{"definition":"part"}}
        ]);
        if shared {
            wire["model"]["occurrences"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id":"c","parent":{"kind":"root"},"prototype":{"definition":"part"}}));
        }
        let expected = dutchman_core::design_port::Hidden::legacy_bodies(&wire);
        let result = read_hidden(&ReadView::from_test_document(wire), "part", |_| vec![]);
        assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
        assert_eq!(result.rows[0].bodies, expected);
    }
}

#[test]
fn hidden_bodies_and_suppressed_features_equal_legacy_sets() {
    for suppressed in [false, true] {
        let mut wire = document();
        wire["design"]["features"][0]["suppressed"]["value"] = json!(suppressed);
        wire["model"]["features"] = json!([{"id":"feature","suppressed":suppressed}]);
        let expected_features: std::collections::BTreeSet<String> = wire["model"]["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["suppressed"] == true)
            .map(|row| row["id"].as_str().unwrap().to_owned())
            .collect();
        let expected_bodies = dutchman_core::design_port::Hidden::legacy_bodies(&wire);
        let result = read_hidden(&ReadView::from_test_document(wire), "part", |_| vec![]);
        assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
        assert_eq!(result.rows[0].suppressed_features, expected_features);
        assert_eq!(result.rows[0].bodies, expected_bodies);
    }
}
