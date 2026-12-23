use super::super::super::{ops, parameters::Binder, sketch::Sketches, Plan};
use super::super::{combine_selection, input_bodies, input_body_list, project};
use serde_json::{json, Value};

const B1: &str = "test:model:body#1";
const B2: &str = "test:model:body#2";

fn body(id: &str) -> Value {
    json!({"kind":"body","value":id})
}
fn face(id: u8) -> Value {
    json!({"kind":"face","value":format!("test:model:face#{id}")})
}
fn edge(id: u8) -> Value {
    json!({"kind":"edge","value":format!("test:model:edge#{id}")})
}
fn picks(resolved: &[Value]) -> Value {
    let picks: Vec<_> = resolved
        .iter()
        .enumerate()
        .map(|(at, entries)| {
            json!({"target":{"kind":"native","value":{}},
                "native":{"codec":"synthetic","value":{"kind":"integers","value":[at]}},
                "resolved":entries})
        })
        .collect();
    json!({"at":{"kind":"input"},"picks":{"kind":"named","value":picks}})
}
fn design() -> Value {
    json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]})
}
/// Two bodies: faces 1 and 2 with edge 1 on the first, face 3 on the second, and edge 2
/// between faces of both.
fn plan() -> Plan<'static> {
    // The plan borrows the design; a test can leave this one allocated.
    let mut plan = Plan::new(Box::leak(Box::new(design()))).unwrap();
    let id = |entity: Value| entity["value"].clone();
    plan.input_topologies = vec![json!({"id":"input","input_of":"consumer","bodies":[B1,B2],
        "faces":[id(face(1)),id(face(2)),id(face(3))],
        "face_owners":[{"face":id(face(1)),"body":B1},{"face":id(face(2)),"body":B1},
            {"face":id(face(3)),"body":B2}],
        "edges":[id(edge(1)),id(edge(2))],
        "edge_geometry":[{"edge":id(edge(1)),"faces":[id(face(1)),id(face(2))]},
            {"edge":id(edge(2)),"faces":[id(face(2)),id(face(3))]}]})];
    plan
}

#[test]
fn entries_that_lead_to_one_body_are_that_body() {
    let plan = plan();
    for entries in [
        json!([body(B1), body(B1)]),
        json!([body(B1), face(1), face(2)]),
        json!([face(2), face(1)]),
        json!([edge(1), body(B1)]),
    ] {
        let selection = picks(&[entries]);
        for read in [input_bodies, input_body_list] {
            assert_eq!(read(&selection, "consumer", &plan).unwrap(), [B1]);
        }
    }
}

#[test]
fn several_bodies_need_an_operand_that_takes_a_list() {
    let plan = plan();
    let selection = picks(&[json!([body(B2), face(1), body(B1), face(3)])]);
    // The stated order is kept, and a body named twice by one pick is used once.
    assert_eq!(
        input_body_list(&selection, "consumer", &plan).unwrap(),
        [B2, B1]
    );
    let refused = input_bodies(&selection, "consumer", &plan).unwrap_err();
    assert!(refused.contains("2 different bodies"), "{refused}");
    // Two picks of the same body count once, as they do with one entry each.
    let repeated = picks(&[json!([body(B2), body(B1)]), json!([body(B1)])]);
    assert_eq!(
        input_body_list(&repeated, "consumer", &plan).unwrap(),
        [B2, B1]
    );
}

#[test]
fn every_entry_must_lead_to_an_input_body() {
    let plan = plan();
    for (entries, reason) in [
        // The same body as another state names it: nothing in this state says so.
        (
            json!([body(B1), body("test:model:body#later")]),
            "one is a body that the stored state before this feature does not hold",
        ),
        (
            json!([body(B1), face(9)]),
            "one is a face that does not lead",
        ),
        (
            json!([body(B1), edge(2)]),
            "one is an edge that does not lead",
        ),
        (
            json!([body(B1), {"kind":"vertex","value":"test:model:vertex#1"}]),
            "one (vertex) is not a body, face, or edge",
        ),
        (json!([]), "resolves to no body"),
    ] {
        for read in [input_bodies, input_body_list] {
            let refused =
                read(&picks(std::slice::from_ref(&entries)), "consumer", &plan).unwrap_err();
            assert!(refused.contains(reason), "{refused}");
        }
    }
}

#[test]
fn a_witness_never_replaces_an_entry_the_input_does_not_hold() {
    let mut plan = plan();
    let surface = json!({"kind":"plane","origin":{"x":0,"y":0,"z":7},"normal":{"x":0,"y":0,"z":1}});
    plan.input_topologies[0]["face_geometry"] =
        json!([{"face":face(1)["value"],"surface":surface,"reversed":false}]);
    let mut selection = picks(&[json!([body("test:model:body#later")])]);
    selection["picks"]["value"][0]["witness"] = json!({"surface":surface});
    selection["picks"]["value"][0]["resolved"]
        .as_array_mut()
        .unwrap()
        .push(face(1));
    let refused = input_bodies(&selection, "consumer", &plan).unwrap_err();
    assert!(refused.contains("does not hold"), "{refused}");
}

#[test]
fn a_combine_takes_several_tools_from_one_pick_but_one_target() {
    let mut plan = plan();
    let third = "test:model:body#3";
    plan.input_topologies[0]["bodies"] = json!([B1, B2, third]);
    let (design, target) = (design(), picks(&[json!([body(B1), face(1)])]));
    let (sketches, binder) = (Sketches::new(&design), Binder::new(&design));
    let combine = |target: &Value, tools: &Value| {
        let operation = json!({"kind":"combine","value":{"target":target,"tools":tools,
            "op":{"kind":"join"},"tools_after":"consumed","native_options":{},"source_settings":{}}});
        project(&operation, "consumer", &plan, &sketches, &binder)
    };
    let tools = picks(&[json!([body(third), body(B2)])]);
    let (row, _) = combine(&target, &tools).unwrap();
    assert_eq!(
        row["value"]["operands"],
        json!({"target":{"kind":"historical","value":{"state":"input","bodies":[B1]}},
            "tools":{"kind":"historical","value":{"state":"input","bodies":[third,B2]}}})
    );
    let refused = combine(&tools, &target).unwrap_err();
    assert!(refused.contains("2 different bodies"), "{refused}");
    // The reason survives the fallback to earlier results, which reads one entry per pick.
    let unheld = picks(&[json!([body(B1), body("test:model:body#later")])]);
    let refused = combine_selection(Some(&unheld), "consumer", &plan, input_body_list).unwrap_err();
    assert!(refused.contains("does not hold"), "{refused}");
}

#[test]
fn boolean_targets_count_every_body_of_a_pick() {
    let mut plan = plan();
    let targets = picks(&[json!([body(B2), face(1)])]);
    ops::all_input_bodies(&targets, "consumer", &plan).unwrap();
    plan.input_topologies[0]["bodies"] = json!([B1, B2, "test:model:body#3"]);
    let refused = ops::all_input_bodies(&targets, "consumer", &plan).unwrap_err();
    assert!(refused.contains("only some input bodies"), "{refused}");
    let listed = picks(&[json!([body(B2), body(B1)])]);
    assert_eq!(
        ops::input_subset(&listed, "consumer", &plan).unwrap(),
        Some(json!({"kind":"historical","value":{"state":"input","bodies":[B2,B1]}}))
    );
}
