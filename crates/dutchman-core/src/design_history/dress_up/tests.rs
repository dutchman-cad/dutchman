use super::*;

fn pick() -> Value {
    json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"face","value":"face"}}]}})
}
fn state() -> Value {
    json!({"id":"f:design-input","input_of":"f","faces":["face"],"bodies":["body"],"face_geometry":[{"face":"face","surface":{"kind":"plane","normal":{"x":0.0,"y":0.0,"z":1.0}},"reversed":false}]})
}
fn operands(family: &str) -> Value {
    match family {
        "shell" => {
            json!({"removed":pick(),"thickness":{"kind":"one_side","value":{"value":{"kind":"literal","value":2.0},"side":{"kind":"inside"}}},"faces":[]})
        }
        "offset" => {
            json!({"sets":[{"faces":pick(),"distance":{"kind":"literal","value":2.0}}],"result":{"kind":"move"}})
        }
        _ => {
            json!({"sets":[{"faces":pick(),"angle":{"kind":"one","value":{"kind":"literal","value":0.1}}}],"neutral":{"inputs":[{"reference":{"kind":"picks","value":pick()}}],"resolved":{"normal":{"x":0.0,"y":0.0,"z":1.0}}},"pull":{"resolved":{"x":0.0,"y":0.0,"z":1.0}}})
        }
    }
}
#[test]
fn shell_keeps_removed_faces_and_wall_side() {
    let design = json!({});
    let binder = Binder::new(&design);
    let (row, _) = project("shell", &operands("shell"), "f", &[state()], None, &binder).unwrap();
    assert_eq!(row["value"]["thickness"], 2.0);
    assert_eq!(row["value"]["outward"], false);
    assert_eq!(
        row["value"]["removed_faces"]["value"]["state"],
        "f:design-input"
    );
}
#[test]
fn offset_keeps_signed_distance_in_move_face_row() {
    let design = json!({});
    let binder = Binder::new(&design);
    let (row, _) = project(
        "offset",
        &operands("offset"),
        "f",
        &[state()],
        None,
        &binder,
    )
    .unwrap();
    assert_eq!(row["kind"], "move_face");
    assert_eq!(
        row["value"]["motion"],
        json!({"kind":"offset","distance":2.0})
    );
}
#[test]
fn draft_keeps_neutral_face_and_angle() {
    let design = json!({});
    let binder = Binder::new(&design);
    let (row, _) = project("draft", &operands("draft"), "f", &[state()], None, &binder).unwrap();
    assert_eq!(row["value"]["angle"], 0.1);
    assert_eq!(
        row["value"]["anchor"]["plane"]["value"]["faces"],
        json!(["face"])
    );
}
#[test]
fn missing_or_ambiguous_input_never_uses_final_geometry() {
    let design = json!({});
    let binder = Binder::new(&design);
    for family in ["shell", "draft", "offset"] {
        assert!(project(family, &operands(family), "f", &[], None, &binder).is_err());
        assert!(project(
            family,
            &operands(family),
            "f",
            &[state(), state()],
            None,
            &binder
        )
        .is_err());
        let mut missing = state();
        missing["faces"] = json!([]);
        assert!(project(family, &operands(family), "f", &[missing], None, &binder).is_err());
    }
}
#[test]
fn selections_reject_wrong_states_instances_duplicates_and_missing_members() {
    for selection in [
        json!({"at":{"kind":"result"},"picks":pick()["picks"]}),
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"face","value":"missing"}}]}}),
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"face","value":"face"},"instance":"other"}]}}),
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[pick()["picks"]["value"][0],pick()["picks"]["value"][0]]}}),
    ] {
        assert!(selection_ids(&selection, "face", &state(), "f").is_err());
    }
}
#[test]
fn unsupported_laws_remain_refusals() {
    let design = json!({});
    let binder = Binder::new(&design);
    for (family, key, value) in [
        ("shell", "face_meeting", json!("all")),
        ("shell", "faces", json!([{"faces":pick()}])),
        ("offset", "result", json!({"kind":"copy"})),
        ("offset", "sets", json!([])),
        (
            "draft",
            "sets",
            json!([{"faces":pick(),"angle":{"kind":"symmetric","value":{"kind":"literal","value":0.1}}}]),
        ),
        (
            "draft",
            "pull",
            json!({"resolved":{"x":1.0,"y":0.0,"z":0.0}}),
        ),
        ("draft", "neutral", json!({"inputs":[]})),
    ] {
        let mut op = operands(family);
        op[key] = value;
        assert!(
            project(family, &op, "f", &[state()], None, &binder).is_err(),
            "{family}/{key}"
        );
    }
}

#[test]
fn thin_curve_profile_uses_the_existing_extrusion_projection() {
    use crate::design_history::tests::{
        blind, design_only, extrude, feature, feature_id, new_body, square_sketch,
    };
    let mut operation = extrude(1, Some(blind(5.0)), new_body());
    operation["value"]["output"]["body"] = json!({"kind":"thin","thickness":{"kind":"symmetric","value":{"kind":"literal","value":1.0}}});
    operation["value"]["profile"] = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch_entity","value":"test:design:sketch-entity#10"}}]}});
    let ir = design_only(
        vec![feature(1, "Thin", operation.clone())],
        vec![square_sketch(1, 1)],
        None,
    );
    let design = serde_json::to_value(&ir.design).unwrap();
    let plan = super::super::Plan::new(&design).unwrap();
    let sketches = super::super::sketch::Sketches::new(&design);
    let binder = Binder::new(&design);
    let (row, _) =
        super::super::ops::project(&operation, &feature_id(1), &plan, &sketches, &binder).unwrap();
    assert_eq!(row["value"]["profile"]["value"]["kind"], "sketch_entities");
    operation["value"]["profile"]["picks"]["value"][0]["target"]["value"] = json!("missing");
    assert!(
        super::super::ops::project(&operation, &feature_id(1), &plan, &sketches, &binder).is_err()
    );
}

#[test]
fn independently_stated_pull_is_not_an_implicit_neutral_normal() {
    let mut op = operands("draft");
    op["pull"] =
        json!({"inputs":[],"after":[],"resolved_in":{},"resolved":{"x":0.0,"y":0.0,"z":1.0}});
    assert!(project(
        "draft",
        &op,
        "f",
        &[state()],
        None,
        &Binder::new(&json!({}))
    )
    .unwrap_err()
    .contains("a pull direction of its own"));
}

#[test]
fn resolved_draft_faces_keep_input_membership_checks() {
    let mut op = operands("draft");
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"feature_result","value":"test:design:feature#1"},
        "resolved":[{"kind":"face","value":"face"}]}]}});
    op["sets"][0]["faces"] = selection.clone();
    op["neutral"]["inputs"][0]["reference"]["value"] = selection;
    assert!(project(
        "draft",
        &op,
        "f",
        &[state()],
        None,
        &Binder::new(&json!({}))
    )
    .is_ok());
    let mut state = state();
    state["faces"] = json!([]);
    assert!(project("draft", &op, "f", &[state], None, &Binder::new(&json!({}))).is_err());
}

#[test]
fn symmetric_shell_keeps_the_whole_thickness_on_both_sides() {
    let design = json!({});
    let binder = Binder::new(&design);
    let mut op = operands("shell");
    op["thickness"] = json!({"kind":"symmetric","value":{"kind":"literal","value":2.0}});
    let (row, _) = project("shell", &op, "f", &[state()], None, &binder).unwrap();
    assert_eq!(row["value"]["mode"], "both_sides");
    assert_eq!(row["value"]["thickness"], 2.0);
    assert!(row["value"].get("outward").is_none());
}

/// A shell of a face that only its producing extrude and its surface name.
fn produced(change: impl FnOnce(&mut Value)) -> Result<(Value, Vec<String>), String> {
    let mut op = operands("shell");
    op["removed"] = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"entity","value":{"kind":"generated","value":{"kind":"face","feature":"block"}}},
        "native":{"codec":"test","value":{"kind":"integers","value":[7]}},
        "witness":{"surface":{"kind":"plane","origin":{"x":0.0,"y":0.0,"z":4.0},
            "normal":{"x":0.0,"y":0.0,"z":1.0}}}}]}});
    change(&mut op);
    let design = json!({});
    let block = Producer {
        id: "block",
        trim: Some((0.0, false)),
    };
    project("shell", &op, "f", &[], Some(&block), &Binder::new(&design))
}

#[test]
fn a_face_named_by_its_extrude_keeps_its_stated_surface() {
    let (row, dependencies) = produced(|_| {}).unwrap();
    let faces = &row["value"]["removed_faces"];
    assert_eq!(faces["kind"], "produced");
    assert_eq!(faces["value"]["feature"], "block");
    assert_eq!(faces["value"]["surfaces"][0]["origin"]["z"], 4.0);
    assert_eq!(dependencies, ["block"]);
}

#[test]
fn a_face_that_its_name_and_surface_do_not_settle_is_refused() {
    let name = "/removed/picks/value/0/target/value/value";
    for (pointer, value) in [
        (format!("{name}/feature"), json!("other")),
        (format!("{name}/kind"), json!("edge")),
        ("/removed/at/kind".into(), json!("current")),
        ("/removed/picks/kind".into(), json!("unread")),
        ("/removed/picks/value/0/witness".into(), json!({})),
        ("/thickness/value/side".into(), Value::Null),
        ("/thickness/value/value".into(), Value::Null),
    ] {
        let result = produced(|op| *op.pointer_mut(&pointer).unwrap() = value.clone());
        assert!(result.is_err(), "{pointer}");
    }
    let indexed = produced(|op| op.pointer_mut(name).unwrap()["index"] = json!(0));
    assert!(indexed.is_err());
    assert_eq!(
        project(
            "shell",
            &operands("shell"),
            "f",
            &[],
            None,
            &Binder::new(&json!({}))
        )
        .unwrap_err(),
        "shell requires faces from its own input topology"
    );
}

#[test]
fn a_named_face_is_refused_when_a_blend_before_the_shell_has_an_unread_size() {
    let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
        "target":{"kind":"entity","value":{"kind":"generated","value":{"kind":"face","feature":"block"}}},
        "witness":{"surface":{"kind":"plane","origin":{"x":0.0,"y":0.0,"z":4.0},
            "normal":{"x":0.0,"y":0.0,"z":1.0}}}}]}});
    let mut op = operands("shell");
    op["removed"] = selection;
    let block = Producer {
        id: "block",
        trim: None,
    };
    let why = project(
        "shell",
        &op,
        "f",
        &[],
        Some(&block),
        &Binder::new(&json!({})),
    )
    .unwrap_err();
    assert!(why.contains("a size that is not read"), "{why}");
}
