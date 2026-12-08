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
    assert_eq!(hidden.rows[0].suppressed_features, ["feature".to_owned()].into());
    let retained = read_retention(&view, "part", &[], |_| vec![]);
    assert_eq!(retained.source, Source::Design);
    assert_eq!(retained.rows[0].ids, ["part", "root", "feature"].map(str::to_owned).into());
}

#[test]
fn incomplete_scope_rolls_back_the_whole_read() {
    let mut wire = document();
    wire["design"]["features"][0].as_object_mut().unwrap().remove("suppressed");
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
    assert_eq!(read_hidden(&view, "part", |_| vec![]).fallback, Some(Fallback::AmbiguousScope));
    assert_eq!(read_retention(&view, "part", &[], |_| vec![]).fallback, Some(Fallback::AmbiguousScope));
}
