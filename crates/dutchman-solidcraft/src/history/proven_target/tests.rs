use super::super::{map_feature, sketch, spatial, Mapped};
use super::*;
use crate::SolidCraftVersion;

const FRAME: ([f64; 3], [f64; 3], [f64; 3]) = ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);

/// The sides of a square of 4 mm, 5 mm beside the axes.
fn square(sketch: &str) -> Vec<Value> {
    let corners = [[5.0, 0.0], [9.0, 0.0], [9.0, 4.0], [5.0, 4.0]];
    (0..4)
        .map(|side| {
            let ([u, v], [x, y]) = (corners[side], corners[(side + 1) % 4]);
            json!({"id": format!("{sketch}{side}"), "sketch": sketch, "construction": false,
                "geometry": {"kind": "line", "start": {"u": u, "v": v},
                    "end": {"u": x, "v": y}}})
        })
        .collect()
}

/// Two steps that made the bodies "a" and "b", before the step `consumer`, whose stored input
/// state holds only `held`.
fn model(held: &str) -> Value {
    let row = |id: &str| {
        json!({"id": id, "profiles": [], "placement": {"kind": "resolved", "frame": {
            "origin": {"x": 0.0, "y": 0.0, "z": 0.0}, "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0},
            "normal": {"x": 0.0, "y": 0.0, "z": 1.0}}}})
    };
    let made = |id: &str, ordinal: u64, body: &str| {
        json!({"id": id, "ordinal": ordinal, "name": id, "outputs": [body],
            "definition": {"kind": "operation", "value": {"kind": "extrude",
                "value": {"op": "new_body"}}}})
    };
    json!({"sketches": [row("s"), row("t")],
        "sketch_entities": ([square("s"), square("t")].concat()),
        "spatial_sketches": [{"id": "path"}],
        "spatial_sketch_entities": [{"id": "rail", "sketch": "path", "construction": false}],
        "features": [made("first", 1, "a"), made("second", 2, "b")],
        "feature_input_topologies": [
            {"id": "input", "input_of": "consumer", "bodies": [held]}]})
}

/// The state of a history that made each of `bodies`.
fn context<'a>(model: &'a Value, bodies: &[(&str, &str)]) -> Context<'a> {
    let mut ctx = Context::testing(model);
    ctx.target_version = SolidCraftVersion::V0_69_0;
    ctx.builds = !bodies.is_empty();
    for (id, name) in bodies {
        ctx.named_bodies.push(((*id).into(), (*name).into()));
    }
    for (step, name) in [("first", "First"), ("second", "Second")] {
        ctx.feature_names.insert(step.into(), name.into());
    }
    for (id, name) in [(1, "s"), (2, "t")] {
        let (_, mapped) = sketch::synthesized(id, name, FRAME, &square(name)).unwrap();
        ctx.sketches.insert(name.into(), mapped);
    }
    ctx.spatial.insert(
        "path".into(),
        spatial::Mapped {
            feature: 3,
            wires: BTreeMap::from([("rail".to_owned(), vec!["w1".to_owned()])]),
        },
    );
    ctx
}

const BOTH: [(&str, &str); 2] = [("a", "Body A"), ("b", "Body B")];

/// An operation of each kind that can carry a proven target, with the field its list is written
/// to.
fn operations(op: &str) -> Vec<(Value, &'static str)> {
    let origin = json!({"x": 0.0, "y": 0.0, "z": 0.0});
    let up = json!({"x": 0.0, "y": 0.0, "z": 1.0});
    let whole = |id: &str| json!({"kind": "sketch", "value": id});
    let placement = json!([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0]
    ]);
    let turn = std::f64::consts::TAU;
    vec![
        (extrude("s", op), "targets"),
        (
            json!({"kind": "revolve", "value": {"op": op, "construction": {"kind": "resolved",
                "value": {"solid": true, "profile": whole("s"),
                    "axis": {"origin": origin, "direction": {"x": 0.0, "y": 1.0, "z": 0.0}},
                    "extent": {"kind": "one_sided",
                        "termination": {"kind": "angle", "angle": turn}}}}}}),
            "targets",
        ),
        (
            json!({"kind": "sweep", "value": {
                "shape": {"kind": "solid", "op": op,
                    "section": {"kind": "profile", "value": whole("s")}},
                "path": {"kind": "spatial_sketch_curves",
                    "value": {"sketch": "path", "curves": ["rail"]}}}}),
            "targets",
        ),
        (
            json!({"kind": "loft", "value": {"op": op,
                "sections": [{"value": whole("s")}, {"value": whole("t")}]}}),
            "targets",
        ),
        (
            json!({"kind": "sphere", "value": {"center": origin, "radius": 2.0, "op": op}}),
            "participants",
        ),
        (
            json!({"kind": "torus", "value": {"center": origin, "axis": up,
                "major_radius": 5.0, "minor_radius": 1.0, "op": op}}),
            "participants",
        ),
        (
            json!({"kind": "block", "value": {"dimensions": [1.0, 2.0, 3.0],
                "placement": placement, "op": op}}),
            "participants",
        ),
        (
            json!({"kind": "primitive", "value": {"solid": {"kind": "cylinder", "height": 4.0,
                "angle": turn, "radius": 1.0}, "placement": placement, "op": op}}),
            "participants",
        ),
        (
            json!({"kind": "coil", "value": {"construction": {
                "placement": {"kind": "explicit", "origin": origin, "axis": up,
                    "radial": {"x": 1.0, "y": 0.0, "z": 0.0}},
                "diameter": 20.0,
                "extent": {"kind": "revolutions_pitch", "revolutions": 2.0, "pitch": 5.0},
                "section": {"kind": "circular", "diameter": 2.0},
                "section_placement": "center", "clockwise": true, "taper": 0.0},
                "result": {"kind": "boolean", "operation": op}}}),
            "targets",
        ),
    ]
}

fn extrude(sketch: &str, op: &str) -> Value {
    json!({"kind": "extrude", "value": {
        "profile": {"kind": "planar", "value": {"kind": "sketch", "value": sketch}},
        "op": op, "solid": true, "start": {"kind": "profile_plane"},
        "direction": {"kind": "profile_normal"},
        "extent": {"kind": "one_sided",
            "side": {"termination": {"kind": "blind", "length": 4.0}}}}})
}

fn consumer(operation: &Value) -> Value {
    json!({"id": "consumer", "ordinal": 9, "name": "Consumer",
        "definition": {"kind": "operation", "value": operation}})
}

/// `operation` with `body` as its proven target.
fn proven(operation: &Value, body: &str) -> Value {
    let mut operation = operation.clone();
    operation["value"][FIELD] = json!(body);
    operation
}

fn run(operation: &Value, ctx: &mut Context, preceding: &[Value]) -> Result<Value, String> {
    match map_feature(
        &consumer(operation),
        ctx,
        &mut dutchman_core::Report::default(),
        &mut preceding.to_vec(),
    )? {
        Mapped::Feature(row) => Ok(row),
        _ => Err("it wrote no feature".into()),
    }
}

#[test]
fn a_step_on_the_only_body_is_written_as_before() {
    let model = model("a");
    for op in ["cut", "join", "intersect"] {
        for (operation, field) in operations(op) {
            for version in [SolidCraftVersion::V0_52_0, SolidCraftVersion::V0_69_0] {
                let written = |operation: &Value| {
                    let mut ctx = context(&model, &BOTH[..1]);
                    ctx.target_version = version;
                    run(operation, &mut ctx, &[]).unwrap()
                };
                let row = written(&proven(&operation, "a"));
                assert_eq!(row, written(&operation));
                assert_eq!(row["operation"], op);
                assert!(row.get(field).is_none(), "{row}");
            }
        }
    }
}

#[test]
fn a_step_beside_another_body_changes_only_its_own() {
    for (held, name) in BOTH {
        let model = model(held);
        for op in ["cut", "join", "intersect"] {
            for (operation, field) in operations(op) {
                let row = run(&proven(&operation, held), &mut context(&model, &BOTH), &[]).unwrap();
                assert_eq!(row["operation"], op);
                assert_eq!(row[field], json!([name]), "{row}");
                // A step that carries no proven target stays without a list.
                let row = run(&operation, &mut context(&model, &BOTH), &[]).unwrap();
                assert!(row.get(field).is_none(), "{row}");
            }
        }
    }
}

#[test]
fn a_body_that_cannot_be_told_apart_refuses_the_step() {
    let model = model("other");
    for op in ["cut", "join", "intersect"] {
        for (operation, _) in operations(op) {
            let mut ctx = context(&model, &BOTH);
            let reason = run(&proven(&operation, "other"), &mut ctx, &[]).unwrap_err();
            assert!(reason.contains("holds more than one body"), "{reason}");
            assert!(
                reason.contains("can't tell which of them it is"),
                "{reason}"
            );
            assert!(ctx.extra.is_empty());
        }
    }
}

#[test]
fn an_older_target_says_what_it_says_of_a_named_list() {
    let model = model("a");
    for (operation, _) in operations("cut") {
        let mut listed = operation.clone();
        listed["value"]["targets"] =
            json!({"kind": "historical", "value": {"state": "input", "bodies": ["a"]}});
        let refused = |operation: &Value| {
            let mut ctx = context(&model, &BOTH);
            ctx.target_version = SolidCraftVersion::V0_52_0;
            run(operation, &mut ctx, &[]).unwrap_err()
        };
        let reason = refused(&proven(&operation, "a"));
        assert_eq!(reason, refused(&listed));
        assert!(reason.contains("newer target"), "{reason}");
    }
}

#[test]
fn a_join_before_any_body_makes_the_first_one_as_before() {
    let model = model("a");
    for (operation, field) in operations("join") {
        let row = run(&proven(&operation, "a"), &mut context(&model, &[]), &[]).unwrap();
        assert_eq!(
            row,
            run(&operation, &mut context(&model, &[]), &[]).unwrap()
        );
        assert!(row.get(field).is_none(), "{row}");
    }
}

#[test]
fn every_sweep_of_several_sketches_gets_the_list() {
    let model = model("a");
    let mut operation = proven(&extrude("s", "cut"), "a");
    operation["value"]["additional_sweeps"] = json!([proven(&extrude("t", "cut"), "a")]);
    let mut ctx = context(&model, &BOTH);
    let last = run(&operation, &mut ctx, &[]).unwrap();
    assert_eq!(last["targets"], json!(["Body A"]));
    let first: Vec<&Value> = ctx
        .extra
        .iter()
        .filter(|row| row["type"] == "extrude")
        .collect();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["targets"], json!(["Body A"]));
}

#[test]
fn a_post_processed_step_gets_the_list_too() {
    let feature = json!({"id": "consumer", "definition": {"kind": "post_process",
        "value": {"operation": proven(&extrude("s", "cut"), "a")}}});
    let list = json!({"kind": "bodies", "value": ["a"]});
    let settled = with_list(&feature, Some(&list));
    let definition = &settled["definition"]["value"]["operation"]["value"];
    assert_eq!(definition["targets"], list);
    assert!(definition.get(FIELD).is_none());
}

/// A body that the state holds by an identity of its own is found by the step that made it.
#[test]
fn a_body_held_by_another_identity_is_found_by_its_maker() {
    let mut model = model("state:x");
    model["feature_result_topologies"] = json!([{"id": "after first", "output_of": "first",
        "members": [{"kind": "body", "id": "state:x"}]}]);
    let operation = proven(&extrude("s", "cut"), "state:x");
    let row = run(&operation, &mut context(&model, &BOTH), &[]).unwrap();
    assert_eq!(row["targets"], json!(["Body A"]));

    // Two bodies that one step made can't be told apart, and the reason says so.
    model["feature_result_topologies"][0]["members"] =
        json!([{"kind": "body", "id": "state:x"}, {"kind": "body", "id": "state:y"}]);
    let reason = run(&operation, &mut context(&model, &BOTH), &[]).unwrap_err();
    assert!(
        reason.contains("one of the 2 bodies First made together"),
        "{reason}"
    );
}

/// A join onto a pattern's copy can be written without its list. A proven target never is.
#[test]
fn a_join_onto_a_pattern_copy_is_refused() {
    let mut model = model("copy");
    model["features"][1]["definition"]["value"]["kind"] = json!("pattern");
    model["feature_result_topologies"] = json!([{"id": "after second", "output_of": "second",
        "members": [{"kind": "body", "id": "copy"}]}]);
    // An older target gives the reason that a named list gets there.
    for (version, expected) in [
        (SolidCraftVersion::V0_52_0, "choose a newer target"),
        (SolidCraftVersion::V0_69_0, UNNAMED),
    ] {
        let mut ctx = context(&model, &BOTH[..1]);
        ctx.unnamed_bodies = true;
        ctx.target_version = version;
        let operation = proven(&extrude("s", "join"), "copy");
        let reason = run(&operation, &mut ctx, &[]).unwrap_err();
        assert!(reason.contains(expected), "{reason}");
        assert!(!ctx.unlisted_target);
    }
}

/// The bodies "a" and "b", then a step whose stored states hold `before` and `after` it, then
/// the consumer on the body `held`.
fn after_a_step(op: &str, before: &[&str], after: &[&str], held: &str) -> Value {
    let mut model = model(held);
    let rows = model["features"].as_array_mut().unwrap();
    rows.push(
        json!({"id": "between", "ordinal": 3, "name": "Between", "outputs": [],
        "definition": {"kind": "operation", "value": {"kind": "extrude", "value": {"op": op}}}}),
    );
    rows.push(json!({"id": "consumer", "ordinal": 9, "name": "Consumer", "outputs": []}));
    model["feature_input_topologies"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "between input", "input_of": "between", "bodies": before}));
    model["feature_result_topologies"] = json!([{"id": "after between", "output_of": "between",
        "members": [], "bodies": after}]);
    model
}

#[test]
fn bodies_that_an_earlier_join_made_one_count_once() {
    let one = |model: &Value, body: &str| {
        one_live_body(
            &consumer(&extrude("s", "cut")),
            body,
            &context(model, &BOTH),
            &[],
        )
    };
    assert!(one(&after_a_step("join", &["a", "b"], &["a"], "a"), "a"));
    assert!(one(&after_a_step("join", &["a", "b"], &["c"], "c"), "c"));
    // The join left both, or the step was no join, or a state leaves bodies out.
    for (op, after) in [
        ("join", &["a", "b"][..]),
        ("cut", &["a"][..]),
        ("join", &["a", LEFT_OUT][..]),
    ] {
        let model = after_a_step(op, &["a", "b"], after, "a");
        assert!(!one(&model, "a"), "{op} {after:?}");
    }
    // A join that lists its bodies made one of those alone.
    let mut listed = after_a_step("join", &["a", "b"], &["a"], "a");
    listed["features"][2]["definition"]["value"]["value"]["targets"] =
        json!({"kind": "historical", "value": {"state": "between input", "bodies": ["a"]}});
    assert!(!one(&listed, "a"));
}

#[test]
fn a_changed_body_with_a_new_identity_is_still_one_body() {
    let mut model = after_a_step("cut", &["a"], &["c"], "d");
    // The step before the consumer joins the changed body to the other one.
    let rows = model["features"].as_array_mut().unwrap();
    rows.push(
        json!({"id": "bridge", "ordinal": 4, "name": "Bridge", "outputs": [],
        "definition": {"kind": "operation",
            "value": {"kind": "extrude", "value": {"op": "join"}}}}),
    );
    model["feature_input_topologies"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "bridge input", "input_of": "bridge", "bodies": ["b", "c"]}));
    let step = consumer(&extrude("s", "cut"));
    assert!(one_live_body(&step, "d", &context(&model, &BOTH), &[]));
}

#[test]
fn a_sheet_is_no_second_body_for_a_solid() {
    let mut model = model("a");
    model["bodies"] = json!([{"id": "a", "kind": "solid"}, {"id": "b", "kind": "sheet"}]);
    let step = consumer(&extrude("s", "cut"));
    assert!(one_live_body(&step, "a", &context(&model, &BOTH), &[]));
    model["bodies"][1]["kind"] = json!("solid");
    assert!(!one_live_body(&step, "a", &context(&model, &BOTH), &[]));
}

#[test]
fn one_body_without_a_name_is_still_the_only_one() {
    let model = model("a");
    let row =
        |kind: &str, operation: &str| json!({"type": kind, "name": kind, "operation": operation});
    let sketch = json!({"type": "sketch", "name": "Sketch"});
    let shell = json!({"type": "shell", "name": "Shell"});
    let operation = proven(&extrude("s", "cut"), "a");
    let written = |preceding: &[Value]| {
        let mut ctx = context(&model, &[]);
        ctx.builds = true;
        ctx.unnamed_bodies = true;
        run(&operation, &mut ctx, preceding)
    };
    for seed in ["extrude", "loft", "sweep", "box"] {
        let steps = [
            sketch.clone(),
            row(seed, "new_body"),
            shell.clone(),
            row("cylinder", "join"),
        ];
        assert!(written(&steps).unwrap().get("targets").is_none(), "{seed}");
        let two = [row(seed, "new_body"), row("extrude", "new_body")];
        assert!(written(&two).unwrap_err().starts_with(UNNAMED), "{seed}");
    }
    // A step of a kind not known here may have made another body.
    let unknown = [row("extrude", "new_body"), json!({"name": "Other"})];
    assert!(written(&unknown).unwrap_err().starts_with(UNNAMED));
}

/// A contour flange and some imports make a body without a name, and only their rows show it.
#[test]
fn a_body_that_only_a_written_row_shows_counts_too() {
    let model = model("other");
    let operation = proven(&extrude("s", "cut"), "other");
    let contour = json!({"type": "sheet_contour", "name": "Flange"});
    let import = |bodies: &[&str]| json!({"type": "import", "name": "Stored", "_bodies": bodies});
    let written = |named: &[(&str, &str)], preceding: &[Value]| {
        let mut ctx = context(&model, named);
        ctx.builds = true;
        run(&operation, &mut ctx, preceding)
    };
    for alone in [&contour, &import(&["x"])] {
        let row = written(&[], std::slice::from_ref(alone)).unwrap();
        assert!(row.get("targets").is_none(), "{row}");
        let reason = written(&BOTH[..1], std::slice::from_ref(alone)).unwrap_err();
        assert!(reason.starts_with(UNNAMED), "{alone}: {reason}");
    }
    let reason = written(&[], &[import(&["x", "y"])]).unwrap_err();
    assert!(reason.starts_with(UNNAMED), "{reason}");
}

#[test]
fn a_surface_beside_one_unnamed_body_is_no_second_body() {
    let row = |kind: &str| json!({"type": kind, "name": kind});
    let mut seed = row("extrude");
    seed["operation"] = json!("new_body");
    for kind in [
        "surface_extrude",
        "surface_revolve",
        "surface_sweep",
        "surface_loft",
        "surface_offset",
    ] {
        assert!(one_unnamed_body(&[row(kind), seed.clone()]), "{kind}");
        assert!(!one_unnamed_body(&[row(kind)]), "{kind}");
    }
}

#[test]
fn both_sides_of_a_split_extrude_get_the_list() {
    let model = model("a");
    let mut operation = proven(&extrude("s", "cut"), "a");
    let through = json!({"termination": {"kind": "through_all"}});
    operation["value"]["extent"] =
        json!({"kind": "two_sided", "first": through, "second": through});
    let mut ctx = context(&model, &BOTH);
    let second = run(&operation, &mut ctx, &[]).unwrap();
    assert_eq!(second["targets"], json!(["Body A"]));
    let first: Vec<&Value> = ctx
        .extra
        .iter()
        .filter(|row| row["type"] == "extrude")
        .collect();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["targets"], json!(["Body A"]));
}

#[test]
fn every_piece_of_a_ruled_loft_gets_the_list() {
    let model = model("b");
    let whole = |id: &str| json!({"value": {"kind": "sketch", "value": id}});
    let operation = json!({"kind": "loft", "value": {"op": "cut", "ruled": true,
        "sections": [whole("s"), whole("t"), whole("s")]}});
    let mut preceding = Vec::new();
    let mapped = map_feature(
        &consumer(&proven(&operation, "b")),
        &mut context(&model, &BOTH),
        &mut dutchman_core::Report::default(),
        &mut preceding,
    )
    .unwrap();
    let Mapped::Feature(last) = mapped else {
        panic!("it wrote no feature");
    };
    assert_eq!(last["targets"], json!(["Body B"]));
    assert_eq!(preceding.len(), 1);
    assert_eq!(preceding[0]["targets"], json!(["Body B"]));
}
