#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

fn step(container: &str) -> Value {
    json!({"id": "fcstd:design:feature#1", "source_properties": {"body_container": container}})
}

fn confined(container: &str, built: Value, ctx: &mut Context) -> Result<Value, String> {
    match confine(&step(container), Mapped::Feature(built), ctx)? {
        Mapped::Feature(built) => Ok(built),
        _ => panic!("a feature stays a feature"),
    }
}

/// A context in which the Bodies `#Tool` and `#Body` each built one body.
fn two_bodies(ctx: &mut Context) {
    ctx.target_version = crate::SolidCraftVersion::V0_60_0;
    let tool = json!({"type": "extrude", "operation": "new_body", "body_names": ["Body 1"]});
    confined("c#Tool", tool, ctx).unwrap();
    let base = json!({"type": "extrude", "operation": "new_body"});
    let base = confined("c#Body", base, ctx).unwrap();
    assert_eq!(base["body_names"], json!(["Body"]));
}

#[test]
fn a_step_beside_a_second_body_changes_only_its_own() {
    let model = json!({});
    let mut ctx = Context::testing(&model);
    two_bodies(&mut ctx);
    for (kind, field) in [
        ("extrude", "targets"),
        ("revolve", "participants"),
        ("coil", "participants"),
    ] {
        ctx.extra = vec![
            json!({"type": "sketch"}),
            json!({"type": kind, "operation": "cut"}),
        ];
        let built = json!({"type": kind, "operation": "cut"});
        let built = confined("c#Tool", built, &mut ctx).unwrap();
        assert_eq!(built[field], json!(["Body 1"]));
        let extra = std::mem::take(&mut ctx.extra);
        assert_eq!(extra[0], json!({"type": "sketch"}));
        assert_eq!(extra[1][field], json!(["Body 1"]));
    }
    let hole = confined("c#Body", json!({"type": "hole"}), &mut ctx).unwrap();
    assert_eq!(hole["participants"], json!(["Body"]));
    let pattern = confined("c#Body", json!({"type": "pattern"}), &mut ctx);
    assert!(pattern.unwrap_err().contains("not supported yet"));
}

#[test]
fn an_older_target_keeps_the_steps_that_reach_one_body() {
    let model = json!({});
    let mut ctx = Context::testing(&model);
    ctx.target_version = crate::SolidCraftVersion::V0_52_0;
    let base = json!({"type": "extrude", "operation": "new_body"});
    assert_eq!(confined("c#Body", base.clone(), &mut ctx).unwrap(), base);
    let cut = json!({"type": "extrude", "operation": "cut"});
    assert_eq!(confined("c#Body", cut.clone(), &mut ctx).unwrap(), cut);
    // A second Body may start, but nothing that could reach both bodies follows it.
    assert_eq!(confined("c#Tool", base.clone(), &mut ctx).unwrap(), base);
    for step in [cut, json!({"type": "hole"}), json!({"type": "combine"})] {
        let why = confined("c#Body", step, &mut ctx).unwrap_err();
        assert!(why.contains("0.60 or newer"), "{why}");
    }
}

#[test]
fn boolean_operands_name_what_each_body_built() {
    let model = json!({});
    let mut ctx = Context::testing(&model);
    two_bodies(&mut ctx);
    let of = |id: &str| json!({"kind": "containers", "value": [id]});
    let named = names(&of("c#Tool"), &ctx).unwrap();
    assert_eq!(named, [(None, "Body 1".to_owned())]);
    assert!(names(&of("c#Other"), &ctx).is_err());
}

#[test]
fn steps_of_other_designs_are_left_alone() {
    let model = json!({});
    let mut ctx = Context::testing(&model);
    two_bodies(&mut ctx);
    let cut = json!({"type": "extrude", "operation": "cut"});
    let feature = json!({"id": "test:design:feature#1", "source_properties": {}});
    let Ok(Mapped::Feature(built)) = confine(&feature, Mapped::Feature(cut.clone()), &mut ctx)
    else {
        panic!("a feature stays a feature")
    };
    assert_eq!(built, cut);
}
