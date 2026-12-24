use serde_json::{json, Value};

use super::super::map as map_extrude;
use super::*;

const SKETCH: &str = "square";

fn model() -> Value {
    let corners = [[3.0, 3.0], [7.0, 3.0], [7.0, 7.0], [3.0, 7.0]];
    let entities: Vec<Value> = (0..4)
        .map(|k| {
            let ([u, v], [x, y]) = (corners[k], corners[(k + 1) % 4]);
            json!({"id":format!("line-{k}"),"sketch":SKETCH,"construction":false,
                "geometry":{"kind":"line","start":{"u":u,"v":v},"end":{"u":x,"v":y}}})
        })
        .collect();
    json!({"sketches":[{"id":SKETCH,"profiles":[],"placement":{"kind":"resolved","frame":{
            "origin":{"x":0.0,"y":0.0,"z":0.0},"u_axis":{"x":1.0,"y":0.0,"z":0.0},
            "normal":{"x":0.0,"y":0.0,"z":1.0}}}}],
        "sketch_entities":entities,"features":[],
        "bodies":[{"id":"block","name":"Block"},{"id":"other","name":"Other"}]})
}

/// The state after steps that made and named the bodies `names`.
fn context<'a>(model: &'a Value, names: &[(&str, &str)]) -> Context<'a> {
    let mut ctx = Context::testing(model);
    ctx.target_version = "0.69.0".parse().unwrap();
    let frame = ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let entities = model["sketch_entities"].as_array().unwrap();
    let (_, mapped) = super::super::super::sketch::synthesized(1, SKETCH, frame, entities).unwrap();
    ctx.sketches.insert(SKETCH.into(), mapped);
    ctx.builds = !names.is_empty();
    ctx.named_bodies = names
        .iter()
        .map(|(id, name)| ((*id).to_owned(), (*name).to_owned()))
        .collect();
    ctx
}

fn step() -> Value {
    json!({"id":"meet","name":"Meet","ordinal":3,"outputs":["block"]})
}

fn through_all() -> Value {
    json!({"termination":{"kind":"through_all"}})
}

fn meet(first: &Value, second: &Value) -> Value {
    json!({"profile":{"kind":"planar","value":{"kind":"sketch","value":SKETCH}},
        "op":"intersect","solid":true,"start":{"kind":"profile_plane"},
        "direction":{"kind":"profile_normal"},
        "extent":{"kind":"two_sided","first":first,"second":second}})
}

fn picked(mut definition: Value, bodies: &[&str]) -> Value {
    definition["targets"] = json!({"kind":"bodies","value":bodies});
    definition
}

#[test]
fn both_sweeps_make_one_tool_that_the_last_step_uses_up() {
    let model = model();
    let mut ctx = context(&model, &[("block", "Block")]);
    ctx.sole_builder = true;
    let mut definition = meet(&through_all(), &through_all());
    definition["extent"]["first"]["draft"] = json!(0.02);
    definition["extent"]["second"]["draft"] = json!(0.04);
    let last = map_extrude(&step(), &definition, &mut ctx, &[]).unwrap();
    let [a, b] = &ctx.extra[..] else {
        panic!("two sweeps: {:?}", ctx.extra);
    };
    assert_eq!(a["name"], "Meet (first side)");
    assert_eq!(a["operation"], "new_body");
    assert_eq!(a["body_names"], json!(["Meet tool"]));
    assert_eq!(a["extent"]["direction"], "positive");
    assert_eq!(b["name"], "Meet (second side)");
    assert_eq!(b["operation"], "join");
    assert_eq!(b["targets"], json!(["Meet tool"]));
    assert_eq!(b["extent"]["direction"], "negative");
    assert_eq!(a["sketch"], b["sketch"]);
    assert_ne!(a["extent"]["taper"], b["extent"]["taper"]);
    assert_eq!(last["name"], "Meet");
    assert_eq!(last["type"], "combine");
    assert_eq!(last["operation"], "intersect");
    assert_eq!(last["target"], "Block");
    assert_eq!(last["tools"], json!(["Meet tool"]));
    assert_eq!(last["keep_tools"], false);
    // The tool is no body of the source, so nothing later can take it for one.
    assert_eq!(ctx.named_bodies, [("block".to_owned(), "Block".to_owned())]);
    assert!(ctx.generated_bodies.is_empty() && !ctx.unnamed_bodies);
    assert!(ctx.looks.is_empty() && ctx.swept.is_empty());
    assert!(ctx.sole_builder && ctx.profile_unverified);
}

#[test]
fn each_target_is_intersected_and_only_the_last_step_uses_the_tool_up() {
    let model = model();
    let names = [("block", "Block"), ("other", "Other"), ("third", "Third")];
    let mut ctx = context(&model, &names);
    let definition = picked(meet(&through_all(), &through_all()), &["block", "third"]);
    let last = map_extrude(&step(), &definition, &mut ctx, &[]).unwrap();
    assert_eq!(ctx.extra.len(), 3);
    let first = &ctx.extra[2];
    assert_eq!(first["name"], "Meet (body 1)");
    assert_eq!((&first["target"], &first["keep_tools"]), (&json!("Block"), &json!(true)));
    assert_eq!((&last["target"], &last["keep_tools"]), (&json!("Third"), &json!(false)));
    assert_eq!(first["tools"], last["tools"]);
}

#[test]
fn the_tool_takes_no_name_that_a_body_has() {
    let mut model = model();
    model["bodies"][1]["name"] = json!("Meet tool");
    let mut ctx = context(&model, &[("block", "Block"), ("more", "Meet tool 2")]);
    let definition = picked(meet(&through_all(), &through_all()), &["block"]);
    let last = map_extrude(&step(), &definition, &mut ctx, &[]).unwrap();
    assert_eq!(last["tools"], json!(["Meet tool 3"]));
}

#[test]
fn a_plane_end_and_an_open_end_keep_their_own_sides() {
    let model = model();
    for reversed in [false, true] {
        let mut ctx = context(&model, &[("block", "Block")]);
        let z = if reversed { -6.0 } else { 6.0 };
        let plane = json!({"termination":{"kind":"to_plane","plane":{
            "origin":{"x":1.0,"y":1.0,"z":z},"normal":{"x":0.0,"y":0.0,"z":1.0}}}});
        let mut definition = meet(&plane, &through_all());
        if reversed {
            definition["direction"] = json!({"kind":"reversed_profile_normal"});
        }
        map_extrude(&step(), &definition, &mut ctx, &[]).unwrap();
        let (a, b) = (&ctx.extra[0]["extent"], &ctx.extra[1]["extent"]);
        assert_eq!(a["distance"], "6 mm", "{a}");
        assert_eq!(b["through_all"], true, "{b}");
        assert_ne!(a["direction"], b["direction"]);
    }
}

#[test]
fn a_drafted_side_from_a_moved_start_keeps_its_own_sketch() {
    let point = json!({"x":3.0,"y":3.0,"z":2.0});
    let mut model = model();
    model["feature_result_topologies"] = json!([{"output_of":"meet","edge_geometry":[
        {"start":point,"interior":point,"end":point}]}]);
    let mut ctx = context(&model, &[("block", "Block")]);
    let blind = json!({"termination":{"kind":"blind","length":4.0},"draft":0.02});
    let mut definition = meet(&blind, &through_all());
    definition["start"] = json!({"kind":"offset_profile_plane","offset":2.0});
    let source = json!({"id":1,"name":"Square","type":"sketch","sketch":{
        "points":[],"curves":[],"constraints":[]}});
    let last = map_extrude(&step(), &definition, &mut ctx, &[source]).unwrap();
    let sweeps: Vec<&Value> = ctx
        .extra
        .iter()
        .filter(|row| row["type"] == "extrude")
        .collect();
    let [a, b] = sweeps[..] else {
        panic!("two sweeps: {sweeps:?}");
    };
    assert!(a["extent"].get("start_offset").is_none(), "{a}");
    assert_eq!(b["extent"]["start_offset"], "2 mm", "{b}");
    assert_ne!(a["sketch"], b["sketch"]);
    // The source stores the result of the whole feature, so its last step is held against it.
    assert!(a.get(RESULT_SAMPLES).is_none() && last.get(RESULT_SAMPLES).is_some());
}

#[test]
fn unproven_targets_are_refused() {
    let model = model();
    let definition = meet(&through_all(), &through_all());
    let two = [("block", "Block"), ("other", "Other")];
    for (names, definition, unnamed) in [
        // Two bodies, and nothing says which.
        (&two[..], definition.clone(), false),
        // One known body beside one that has no name.
        (&two[..1], definition.clone(), true),
        // A stated body that no step has named.
        (&two[..1], picked(definition.clone(), &["gone"]), false),
    ] {
        let mut ctx = context(&model, names);
        ctx.unnamed_bodies = unnamed;
        let why = map_extrude(&step(), &definition, &mut ctx, &[]).unwrap_err();
        assert!(why.starts_with(UNPROVEN), "{why}");
        assert!(ctx.extra.is_empty());
    }
}

#[test]
fn a_statement_of_every_body_takes_each_of_them() {
    let model = model();
    let mut ctx = context(&model, &[("block", "Block"), ("other", "Other")]);
    let mut definition = meet(&through_all(), &through_all());
    definition["every_input_body"] = json!(true);
    let last = map_extrude(&step(), &definition, &mut ctx, &[]).unwrap();
    assert_eq!(ctx.extra[2]["target"], "Block");
    assert_eq!(last["target"], "Other");
}

#[test]
fn forms_without_a_proof_of_their_own_say_so() {
    let model = model();
    let next = json!({"termination":{"kind":"through_next"}});
    let mut face = meet(&through_all(), &through_all());
    face["profile"] = json!({"kind":"historical_faces","value":{}});
    let mut open = meet(&through_all(), &through_all());
    open["open_side"] = json!("left");
    for (definition, reason) in [
        (meet(&next, &through_all()), "ends at the next face"),
        (face, "of a body face"),
        (open, "with an open profile"),
    ] {
        let mut ctx = context(&model, &[("block", "Block")]);
        let why = super::map(&step(), &definition, &mut ctx, &[]).unwrap_err();
        assert!(why.contains(reason), "{why}");
    }
    let definition = meet(&through_all(), &through_all());
    let mut ctx = context(&model, &[]);
    let why = map_extrude(&step(), &definition, &mut ctx, &[]).unwrap_err();
    assert_eq!(why, NOTHING_BEFORE);
    let mut ctx = context(&model, &[("block", "Block")]);
    ctx.target_version = "0.68.0".parse().unwrap();
    let why = map_extrude(&step(), &definition, &mut ctx, &[]).unwrap_err();
    assert_eq!(why, NEWER);
}

#[test]
fn a_reduced_end_is_checked_on_the_last_step() {
    let model = model();
    let mut ctx = context(&model, &[("block", "Block")]);
    let mut a = json!({(SHAPE_RESULT):true});
    let mut b = json!({(BASE_FACE_LENGTH):4.0});
    let mut marks = Marks::default();
    marks.take(&mut a);
    marks.take(&mut b);
    assert_eq!((a, b), (json!({}), json!({})));
    let mut last = json!({});
    marks.put(&mut last, &mut ctx);
    assert_eq!(last, json!({(SHAPE_RESULT):true, (SPLIT_RESULT):true}));
    assert!(ctx.blends.len() == 1 && ctx.blends[0].result_only());
}

#[test]
fn a_pattern_of_it_is_refused() {
    let mut model = model();
    model["features"] = json!([{"id":"meet","name":"Meet",
        "definition":{"kind":"operation","value":{"kind":"extrude","value":{}}}}]);
    let mut ctx = context(&model, &[("block", "Block")]);
    ctx.feature_names.insert("meet".into(), "Meet".into());
    let mut written = vec![json!({"id":9,"name":"Meet","type":"combine"})];
    let why = super::super::super::pattern::map(
        &json!({"id":"copies","name":"Copies"}),
        &json!({"seeds":[{"kind":"feature","value":"meet"}],"pattern":{"kind":"linear",
            "direction":{"x":1.0,"y":0.0,"z":0.0},"spacing":4.0,"count":3}}),
        &mut ctx,
        &mut written,
    )
    .unwrap_err();
    assert!(why.contains("an intersection to both sides"), "{why}");
}
