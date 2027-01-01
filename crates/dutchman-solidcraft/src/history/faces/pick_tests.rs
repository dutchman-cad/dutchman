//! Synthetic trimmed faces for feature-pick regressions; all dimensions are invented here.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

pub(in super::super) fn model() -> Value {
    json!({"bodies":[],"regions":[],"faces":[],"surfaces":[],"loops":[],
        "coedges":[],"edges":[],"curves":[],"points":[],"vertices":[]})
}

fn push(model: &mut Value, arena: &str, row: Value) {
    model[arena].as_array_mut().unwrap().push(row);
}

fn body(model: &mut Value, id: &str, geometry: Value, loops: &[String]) {
    push(model, "bodies", json!({"id":id}));
    push(
        model,
        "regions",
        json!({"id":format!("{id}:region"),"body":id,"shells":[id]}),
    );
    push(
        model,
        "surfaces",
        json!({"id":id,"geometry":{"kind":"solved","value":geometry}}),
    );
    push(
        model,
        "faces",
        json!({"id":id,"shell":id,"surface":id,"sense":"forward",
        "loops":{"kind":"unclassified","loops":loops}}),
    );
}

pub(in super::super) fn plate(model: &mut Value, id: &str, rings: &[[f64; 4]]) {
    let mut loops = Vec::new();
    for (n, [x0, y0, x1, y1]) in rings.iter().copied().enumerate() {
        let lp = format!("{id}:{n}");
        loops.push(lp.clone());
        let corners = [[x0, y0, 5.0], [x1, y0, 5.0], [x1, y1, 5.0], [x0, y1, 5.0]];
        let mut coedges = Vec::new();
        for (k, p) in corners.iter().enumerate() {
            let edge = format!("{lp}:{k}");
            let next = format!("{lp}:{}", (k + 1) % 4);
            coedges.push(edge.clone());
            let q = corners[(k + 1) % 4];
            let d = [q[0] - p[0], q[1] - p[1], 0.0];
            let length = d[0].hypot(d[1]);
            push(
                model,
                "points",
                json!({"id":edge,"position":{"x":p[0],"y":p[1],"z":p[2]}}),
            );
            push(model, "vertices", json!({"id":edge,"point":edge}));
            push(
                model,
                "edges",
                json!({"id":edge,"ends":{"start":edge,"end":next},
                "carrier":{"curve":edge,"param_range":[0,length]}}),
            );
            push(
                model,
                "curves",
                json!({"id":edge,"geometry":{"kind":"solved","value":{
                "kind":"line","origin":{"x":p[0],"y":p[1],"z":p[2]},
                "direction":{"x":d[0]/length,"y":d[1]/length,"z":0}}}}),
            );
            push(
                model,
                "coedges",
                json!({"id":edge,"edge":edge,"sense":"forward"}),
            );
        }
        push(
            model,
            "loops",
            json!({"id":lp,"boundary":{"coedges":coedges}}),
        );
    }
    body(
        model,
        id,
        json!({"kind":"plane","origin":{"x":0,"y":0,"z":5},
        "normal":{"x":0,"y":0,"z":1},"u_axis":{"x":1,"y":0,"z":0}}),
        &loops,
    );
}

pub(in super::super) fn cylinder(model: &mut Value, id: &str, low: f64, high: f64) {
    let mut loops = Vec::new();
    for (n, z) in [low, high].into_iter().enumerate() {
        let edge = format!("{id}:{n}");
        loops.push(edge.clone());
        push(
            model,
            "points",
            json!({"id":edge,"position":{"x":1.5,"y":0,"z":z}}),
        );
        push(model, "vertices", json!({"id":edge,"point":edge}));
        push(
            model,
            "edges",
            json!({"id":edge,"ends":{"start":edge,"end":edge},
            "carrier":{"curve":edge,"param_range":[0,std::f64::consts::TAU]}}),
        );
        push(
            model,
            "curves",
            json!({"id":edge,"geometry":{"kind":"solved","value":{
            "kind":"circle","center":{"x":0,"y":0,"z":z},"axis":{"x":0,"y":0,"z":1},
            "ref_direction":{"x":1,"y":0,"z":0},"radius":1.5}}}),
        );
        push(
            model,
            "coedges",
            json!({"id":edge,"edge":edge,"sense":if n==0 {"forward"} else {"reversed"}}),
        );
        push(
            model,
            "loops",
            json!({"id":edge,"boundary":{"coedges":[edge]}}),
        );
    }
    body(
        model,
        id,
        json!({"kind":"cylinder","origin":{"x":0,"y":0,"z":0},
        "axis":{"x":0,"y":0,"z":1},"ref_direction":{"x":1,"y":0,"z":0},"radius":1.5}),
        &loops,
    );
}

#[cfg(test)]
pub(in super::super) fn known(model: &Value) -> Context<'_> {
    let mut ctx = Context::testing(model);
    ctx.target_version = crate::SolidCraftVersion::V0_52_0;
    ctx.named_bodies = model["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            let id = b["id"].as_str().unwrap().to_owned();
            (id.clone(), id)
        })
        .collect();
    ctx
}

#[test]
fn own_face_point_stays_unchanged_when_unique_or_fully_overlapped() {
    for other in [[30.0, 30.0, 40.0, 40.0], [0.0, 0.0, 20.0, 20.0]] {
        let mut m = model();
        plate(&mut m, "own", &[[0.0, 0.0, 20.0, 20.0]]);
        plate(&mut m, "other", &[other]);
        let ctx = known(&m);
        let face = &m["faces"][0];
        let today = point_on(&ctx, face).unwrap();
        let selection = json!({"kind":"faces","value":["own"]});
        assert_eq!(
            pick(&ctx, &json!({}), Some(&selection), [0.0, 0.0, 1.0], true)
                .unwrap()
                .0,
            today
        );
        assert_eq!(
            end_pick(&ctx, &json!({}), Some(&selection), [0.0, 0.0, 1.0], true)
                .unwrap()
                .0,
            today
        );
    }
}

#[test]
fn own_face_point_search_respects_holes() {
    let mut m = model();
    plate(
        &mut m,
        "own",
        &[[0.0, 0.0, 20.0, 20.0], [5.0, 5.0, 15.0, 15.0]],
    );
    plate(&mut m, "other", &[[0.0, 0.0, 20.0, 4.0]]);
    let ctx = known(&m);
    let today = [10.0, 2.0, 5.0];
    let p = unique_point(&ctx, &m["bodies"][0], &m["faces"][0], today);
    assert_ne!(p, today);
    assert!(
        p[0] > 0.0 && p[0] < 20.0 && p[1] > 4.0 && p[1] < 20.0,
        "{p:?}"
    );
    assert!(
        !(p[0] > 5.0 && p[0] < 15.0 && p[1] > 5.0 && p[1] < 15.0),
        "{p:?}"
    );
}

#[test]
fn own_face_point_compares_placed_faces_and_ignores_future_bodies() {
    let mut m = model();
    plate(&mut m, "own", &[[0.0, 0.0, 20.0, 20.0]]);
    plate(&mut m, "other", &[[-10.0, -10.0, 0.0, 0.0]]);
    plate(&mut m, "future", &[[0.0, 0.0, 20.0, 20.0]]);
    // Rotate the own plate about Z and translate both parts into contact. Their
    // local coordinates do not overlap at today's point; their model coordinates do.
    m["bodies"][0]["transform"] = json!([[0, -1, 0, 100], [1, 0, 0, 50], [0, 0, 1, 20]]);
    m["bodies"][1]["transform"] = json!([[1, 0, 0, 95], [0, 1, 0, 65], [0, 0, 1, 20]]);
    let mut ctx = known(&m);
    ctx.named_bodies.truncate(2);
    let today = point_on(&ctx, &m["faces"][0]).unwrap();
    let p = unique_point(&ctx, &m["bodies"][0], &m["faces"][0], today);
    assert_ne!(p, today);
    let world = placed(&m["bodies"][0], p).unwrap();
    assert!(!uv::holds(
        &ctx,
        &m["faces"][1],
        &m["surfaces"][1]["geometry"],
        local(&m["bodies"][1], world).unwrap()
    ));
    let selection = json!({"kind":"faces","value":["own"]});
    assert_eq!(
        pick(&ctx, &json!({}), Some(&selection), [0.0, 0.0, 1.0], true)
            .unwrap()
            .0,
        world
    );
    // A removed competing body no longer changes today's point.
    ctx.removed_bodies.insert("other".into());
    assert_eq!(
        unique_point(&ctx, &m["bodies"][0], &m["faces"][0], today),
        today
    );
}

#[test]
fn own_face_point_checks_other_faces_of_its_body_and_unread_competitors() {
    let mut m = model();
    plate(&mut m, "own", &[[0.0, 0.0, 20.0, 20.0]]);
    plate(&mut m, "other", &[[5.0, 5.0, 15.0, 15.0]]);
    m["faces"][1]["shell"] = json!("own");
    let mut ctx = known(&m);
    ctx.named_bodies.truncate(1);
    let today = point_on(&ctx, &m["faces"][0]).unwrap();
    assert_ne!(
        unique_point(&ctx, &m["bodies"][0], &m["faces"][0], today),
        today
    );
    m["faces"][1]["surface"] = json!("missing");
    let mut ctx = known(&m);
    ctx.named_bodies.truncate(1);
    assert_eq!(
        unique_point(&ctx, &m["bodies"][0], &m["faces"][0], today),
        today
    );
}
