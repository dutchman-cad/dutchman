use std::collections::BTreeMap;

use super::super::sketch::{Curve, Shape};
use super::*;

const SPLIT: &str = "onshape:model:feature#9";
const BLOCK: &str = "onshape:model:feature#2";

/// A sketch curve: id, start, end and kind.
type Drawn = (&'static str, [f64; 2], [f64; 2], &'static str);

fn p(v: V3) -> Value {
    json!({"x": v[0], "y": v[1], "z": v[2]})
}

fn source(outputs: &[&str]) -> Value {
    json!({"id": SPLIT, "name": "Split 1", "ordinal": 5, "outputs": outputs})
}

/// The finished design: the two pieces of a 40 mm long block cut at x = 10, each given by two
/// vertices.
fn model() -> Value {
    let mut model = json!({"features": [], "bodies": [], "regions": [], "shells": [],
        "faces": [], "loops": [], "coedges": [], "edges": [], "vertices": [], "points": []});
    for (body, from, to) in [("left", 0.0, 10.0), ("right", 10.0, 40.0)] {
        let id = |part: &str| format!("{body}-{part}");
        let mut push = |arena: &str, row: Value| model[arena].as_array_mut().unwrap().push(row);
        push(
            "bodies",
            json!({"id": body, "name": format!("Part {body}"), "kind": "solid"}),
        );
        push(
            "regions",
            json!({"id": id("region"), "body": body, "shells": [id("shell")]}),
        );
        push(
            "shells",
            json!({"id": id("shell"), "region": id("region"), "vertices": [id("v0"), id("v1")]}),
        );
        for (n, x) in [("0", from), ("1", to)] {
            let (vertex, point) = (id(&format!("v{n}")), id(&format!("p{n}")));
            push("vertices", json!({"id": vertex, "point": point}));
            push("points", json!({"id": point, "position": p([x, 5.0, 5.0])}));
        }
    }
    model
}

fn context(model: &Value) -> Context<'_> {
    let mut ctx = Context::testing(model);
    for (id, name) in [("block", "Block"), ("wall", "Wall")] {
        ctx.generated_bodies
            .push(((BLOCK.to_owned(), id.to_owned()), name.to_owned()));
    }
    ctx
}

fn body(id: &str) -> Value {
    json!({"kind": "generated", "value": {"bodies": [{"feature": BLOCK, "local_id": id}]}})
}

fn plane_at_ten() -> Value {
    json!({"kind": "frame", "value": {"origin": p([10.0, 0.0, 0.0]), "normal": p([1.0, 0.0, 0.0])}})
}

fn wall(extend: bool, curves: &[&str]) -> Value {
    json!({"kind": "sketch", "value": {"sketch": "s", "curves": curves, "extend": extend}})
}

/// Adds a sketch on the XY plane.
fn add_sketch(ctx: &mut Context, curves: &[Drawn]) {
    let mut points = Vec::new();
    let mut shapes = BTreeMap::new();
    for (index, (id, start, end, kind)) in curves.iter().enumerate() {
        let first = points.len();
        points.push((format!("p{first}"), *start));
        points.push((format!("p{}", first + 1), *end));
        shapes.insert(
            (*id).to_owned(),
            Shape::Curve(Curve {
                pieces: Vec::new(),
                index,
                id: format!("sc-{id}"),
                kind,
                start: Some(first),
                end: Some(first + 1),
                center: None,
            }),
        );
    }
    ctx.sketches.insert(
        "s".to_owned(),
        Mapped {
            feature: 7,
            normal: [0.0, 0.0, 1.0],
            origin: [0.0; 3],
            x_dir: [1.0, 0.0, 0.0],
            y_dir: [0.0, 1.0, 0.0],
            points,
            point_displacement: 0.0,
            shapes,
        },
    );
}

fn names(ctx: &Context, body: &str) -> Vec<String> {
    ctx.named_bodies
        .iter()
        .filter(|(id, _)| id == body)
        .map(|(_, name)| name.clone())
        .collect()
}

#[test]
fn a_plane_split_keeps_both_pieces_and_names_each() {
    let model = model();
    let mut ctx = context(&model);
    let definition = json!({"targets": body("block"), "tool": plane_at_ten()});
    let out = map(&source(&["left", "right"]), &definition, &mut ctx).unwrap();
    assert_eq!(out["type"], "split");
    assert_eq!(out["name"], "Split 1");
    assert_eq!(out["body"], "Block");
    assert_eq!(out["plane"]["plane"]["origin"], json!([10.0, 0.0, 0.0]));
    // The plane faces +x, so the body's name stays with the right piece.
    assert_eq!(out["body_names"], json!(["Part left"]));
    assert!(ctx.extra.is_empty());
    assert_eq!(names(&ctx, "right"), ["Block"]);
    assert_eq!(names(&ctx, "left"), ["Part left"]);
    assert!(!ctx.unnamed_bodies);
}

#[test]
fn one_kept_side_removes_the_other_piece() {
    for (toward, kept) in [(1.0, "right"), (-1.0, "left")] {
        let model = model();
        let mut ctx = context(&model);
        let definition = json!({"targets": body("block"), "tool": plane_at_ten(),
            "kept": p([toward, 0.0, 0.0])});
        let out = map(&source(&[kept]), &definition, &mut ctx).unwrap();
        let split = ctx.extra[0].clone();
        assert_eq!(split["type"], "split");
        assert_eq!(out["type"], "remove");
        assert!(split["id"].as_u64() < out["id"].as_u64());
        // The plane turns to the kept side, so the body keeps its name and the piece goes.
        let axis = |key: &str| -> V3 {
            serde_json::from_value(split["plane"]["plane"][key].clone()).unwrap()
        };
        let normal = cross(axis("x_dir"), axis("y_dir"));
        assert!((normal[0] - toward).abs() < 1e-12, "{normal:?}");
        assert_eq!(out["bodies"], split["body_names"]);
        assert_eq!(out["name"], "Split 1 remove");
        assert_eq!(names(&ctx, kept), ["Block"]);
    }
}

#[test]
fn a_stored_result_on_the_other_side_refuses_the_kept_side() {
    let model = model();
    let mut ctx = context(&model);
    let definition = json!({"targets": body("block"), "tool": plane_at_ten(),
        "kept": p([1.0, 0.0, 0.0])});
    let why = map(&source(&["left"]), &definition, &mut ctx).unwrap_err();
    assert!(why.contains("not certain"), "{why}");
}

#[test]
fn a_surface_split_uses_the_sketch_line_and_keeps_the_right_side() {
    // The line runs along +y on XY: direction × normal is +x, where the name stays.
    for (toward, kept, removes_target) in [(1.0, "right", false), (-1.0, "left", true)] {
        let model = model();
        let mut ctx = context(&model);
        add_sketch(&mut ctx, &[("a", [10.0, 0.0], [10.0, 20.0], "line")]);
        let definition = json!({"targets": body("block"), "tool": wall(true, &["a"]),
            "kept": p([toward, 0.0, 0.0]), "consumed": body("wall")});
        let out = map(&source(&[kept]), &definition, &mut ctx).unwrap();
        let split = ctx.extra[0].clone();
        assert_eq!(split["sketch"], 7);
        assert_eq!(split["line"], "sc-a");
        assert_eq!(split["whole_curves"], true);
        assert!(split.get("curves").is_none() && split.get("extend").is_none());
        let piece = split["body_names"][0].as_str().unwrap();
        let (gone, stays) = if removes_target {
            ("Block", piece)
        } else {
            (piece, "Block")
        };
        assert_eq!(out["bodies"], json!(["Wall", gone]));
        assert_eq!(names(&ctx, kept), [stays]);
        // Neither removed body can be picked by a later step.
        assert!(!ctx.body_name_taken("Wall") && !ctx.body_name_taken(gone));
    }
}

#[test]
fn a_chain_of_curves_splits_but_has_no_one_side() {
    let model = model();
    let chain: [Drawn; 2] = [
        ("a", [10.0, 0.0], [10.0, 10.0], "line"),
        ("b", [10.0, 10.0], [20.0, 20.0], "line"),
    ];
    let mut definition = json!({"targets": body("block"), "tool": wall(false, &["a", "b"])});
    let mut ctx = context(&model);
    add_sketch(&mut ctx, &chain);
    let out = map(&source(&["left", "right"]), &definition, &mut ctx).unwrap();
    assert_eq!(out["curves"], json!(["sc-b"]));
    assert_eq!(out["extend"], false);
    // Which stored piece is which is not known, so a later step may not pick one.
    assert!(ctx.unnamed_bodies);

    definition["kept"] = p([1.0, 0.0, 0.0]);
    let mut ctx = context(&model);
    add_sketch(&mut ctx, &chain);
    let why = map(&source(&["right"]), &definition, &mut ctx).unwrap_err();
    assert!(why.contains("several curves"), "{why}");
}

#[test]
fn curves_that_do_not_part_the_body_in_two_are_refused() {
    let two_lines: &[Drawn] = &[
        ("a", [0.0, 0.0], [0.0, 5.0], "line"),
        ("b", [9.0, 0.0], [9.0, 5.0], "line"),
    ];
    let triangle: &[Drawn] = &[
        ("a", [0.0, 0.0], [5.0, 0.0], "line"),
        ("b", [5.0, 0.0], [0.0, 5.0], "line"),
        ("c", [0.0, 5.0], [0.0, 0.0], "line"),
    ];
    let extended_arc: &[Drawn] = &[("a", [0.0, 0.0], [5.0, 0.0], "arc")];
    for (curves, reason) in [
        (two_lines, "one open line"),
        (triangle, "one open line"),
        (extended_arc, "past an arc"),
    ] {
        let model = model();
        let mut ctx = context(&model);
        add_sketch(&mut ctx, curves);
        let ids: Vec<&str> = curves.iter().map(|curve| curve.0).collect();
        let definition = json!({"targets": body("block"), "tool": wall(true, &ids)});
        let why = map(&source(&[]), &definition, &mut ctx).unwrap_err();
        assert!(why.contains(reason), "{why}");
    }
}

#[test]
fn an_older_target_names_the_release_it_needs() {
    let model = model();
    let mut ctx = context(&model);
    ctx.target_version = crate::SolidCraftVersion::V0_54_0;
    let definition = json!({"targets": body("block"), "tool": plane_at_ten()});
    let why = map(&source(&[]), &definition, &mut ctx).unwrap_err();
    assert!(why.contains("0.60.0"), "{why}");
}
