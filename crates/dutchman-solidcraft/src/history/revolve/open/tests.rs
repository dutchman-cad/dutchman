use std::f64::consts::{PI, TAU};

use serde_json::{json, Value};

use super::super::map;
use super::*;

/// A cylinder of radius 10 from `t = 0` to `t = 20` on the x axis, in the xy sketch plane.
const RADIUS: f64 = 10.0;
const LENGTH: f64 = 20.0;
const AXIS: Line = Line {
    origin: [0.0; 3],
    direction: [1.0, 0.0, 0.0],
};
const FRAME: (V, V, V) = ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);

fn line(id: usize, a: P, b: P) -> Value {
    json!({"id":format!("p{id}"),"sketch":"profile","geometry":{"kind":"line",
        "start":{"u":a[0],"v":a[1]},"end":{"u":b[0],"v":b[1]}}})
}

fn lines(points: &[P]) -> Vec<Value> {
    points
        .iter()
        .zip(points.iter().skip(1))
        .enumerate()
        .map(|(i, (a, b))| line(i, *a, *b))
        .collect()
}

fn region(entities: &[Value], side: &str) -> Result<Vec<Value>, String> {
    let meridian = Meridian::holding(FRAME, AXIS, entities)?;
    let size = Size {
        low: -5.0,
        high: 25.0,
        radius: 15.0,
    };
    let body = Size {
        low: 0.0,
        high: LENGTH,
        radius: RADIUS,
    };
    enclose(
        &off_axis(entities, &meridian),
        &meridian,
        size,
        Some(body),
        Some(side),
    )
    .map(|closed| closed.rows)
}

/// The closed boundary of `rows` as one polygon, arcs finely divided.
fn polygon(rows: &[Value]) -> Vec<P> {
    let mut pieces: Vec<Vec<P>> = rows
        .iter()
        .map(|row| {
            let g = &row["geometry"];
            if g["kind"] == "ellipse" {
                // The tests draw their ellipses along the sketch axes.
                let [u, v] = p2(g.get("center")).unwrap();
                let major = number(g.get("major_radius")).unwrap();
                let minor = number(g.get("minor_radius")).unwrap();
                let start = number(g["bounds"].get(0)).unwrap();
                let end = number(g["bounds"].get(1)).unwrap();
                (0..=4000)
                    .map(|i| {
                        let t = start + (end - start) * f64::from(i) / 4000.0;
                        [u + major * t.cos(), v + minor * t.sin()]
                    })
                    .collect()
            } else if g["kind"] == "line" {
                vec![p2(g.get("start")).unwrap(), p2(g.get("end")).unwrap()]
            } else {
                let [u, v] = p2(g.get("center")).unwrap();
                let radius = number(g.get("radius")).unwrap();
                let start = number(g.get("start_angle")).unwrap();
                let end = number(g.get("end_angle")).unwrap();
                (0..=4000)
                    .map(|i| {
                        let t = start + (end - start) * f64::from(i) / 4000.0;
                        [u + radius * t.cos(), v + radius * t.sin()]
                    })
                    .collect()
            }
        })
        .collect();
    let near = |a: P, b: P| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6;
    let mut ring = pieces.remove(0);
    while !pieces.is_empty() {
        let end = *ring.last().unwrap();
        let at = pieces
            .iter()
            .position(|p| near(p[0], end) || near(*p.last().unwrap(), end))
            .expect("the rows close");
        let mut piece = pieces.remove(at);
        if !near(piece[0], end) {
            piece.reverse();
        }
        ring.extend(piece.into_iter().skip(1));
    }
    assert!(near(ring[0], *ring.last().unwrap()));
    ring.pop();
    ring
}

/// The volume that `rows` sweep in a full turn about the x axis, between the radii `inner`
/// and `outer` and within the cylinder's length: Pappus on the clipped polygon.
fn volume(rows: &[Value], inner: f64, outer: f64) -> f64 {
    let mut ring = polygon(rows);
    for (axis, limit, sign) in [
        (0, 0.0, 1.0),
        (0, LENGTH, -1.0),
        (1, inner, 1.0),
        (1, outer, -1.0),
    ] {
        let depth = |p: P| (p[axis] - limit) * sign;
        let mut kept = Vec::new();
        for (i, &a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            let (da, db) = (depth(a), depth(b));
            if da >= 0.0 {
                kept.push(a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                let s = da / (da - db);
                kept.push([a[0] + (b[0] - a[0]) * s, a[1] + (b[1] - a[1]) * s]);
            }
        }
        ring = kept;
    }
    let moment: f64 = ring
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let b = ring[(i + 1) % ring.len()];
            (a[1] + b[1]) * (a[0] * b[1] - b[0] * a[1]) / 6.0
        })
        .sum();
    TAU * moment.abs()
}

fn removed(entities: &[Value], side: &str) -> f64 {
    volume(&region(entities, side).unwrap(), 0.0, RADIUS)
}

fn close_to(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-2, "{actual} {expected}");
}

#[test]
fn a_line_across_the_cylinder_removes_the_stated_end() {
    let across = lines(&[[5.0, 8.0], [5.0, 12.0]]);
    close_to(removed(&across, "left"), PI * 100.0 * 5.0);
    close_to(removed(&across, "right"), PI * 100.0 * 15.0);
}

#[test]
fn a_line_along_the_cylinder_removes_the_ring_or_the_core() {
    let along = lines(&[[4.0, 8.0], [10.0, 8.0]]);
    close_to(removed(&along, "left"), PI * (100.0 - 64.0) * LENGTH);
    close_to(removed(&along, "right"), PI * 64.0 * LENGTH);
}

#[test]
fn an_arc_profile_cuts_a_round_groove() {
    let arc = vec![json!({"id":"arc","geometry":{"kind":"arc",
        "center":{"u":10.0,"v":10.0},"radius":2.0,"start_angle":PI,"end_angle":TAU}})];
    // Half a disc of radius 2, its centroid 8 / 3 pi below the surface.
    close_to(removed(&arc, "left"), 40.0 * PI * PI - 32.0 * PI / 3.0);
}

fn cylinder() -> crate::verify::Placed {
    crate::verify::Placed {
        center: Some([10.0, 0.0, 0.0]),
        lengths: Some([LENGTH, 2.0 * RADIUS, 2.0 * RADIUS]),
        size: None,
        volume: None,
        faces: None,
    }
}

fn arc(center: P, radius: f64, start: f64, end: f64) -> Value {
    json!({"id":"arc","sketch":"profile","geometry":{"kind":"arc",
        "center":{"u":center[0],"v":center[1]},"radius":radius,
        "start_angle":start,"end_angle":end}})
}

/// The region of the mapped cut after the cylinder before it was measured.
fn measured(cut: &Value) -> Result<Value, String> {
    let bounds = &cut[extrude::OUTSIDE_BOUNDS];
    let entities = bounds["entities"].as_array().unwrap();
    rebuilt(1, FRAME, entities, bounds, &[cylinder()])
}

/// A groove 2 deep that ends in an arc of radius 3. The arc stops inside the cylinder and its
/// circle leaves it, but not the corners of the cylinder's box.
#[test]
fn a_groove_with_a_rounded_end_is_cut_on_the_measured_body() {
    let groove = vec![
        line(0, [-1.0, 8.0], [10.0, 8.0]),
        arc([10.0, 11.0], 3.0, -PI / 2.0, -(2.0_f64 / 3.0).asin()),
    ];
    // The ring over the line, and the rest under the arc from u = 10 to where it leaves.
    let end = 8.0_f64.sqrt();
    let under = 0.5 * (end + 9.0 * (end / 3.0).asin());
    let rounded = PI * (22.0 * under - 21.0 * end - (9.0 * end - end.powi(3) / 3.0));
    close_to(removed(&groove, "left"), PI * 36.0 * 10.0 + rounded);

    let (result, _) = revolve(&groove, "cut", "left", TAU, true);
    let cut = result.unwrap();
    assert!(extrude::is_unmeasured(&cut));
    let region = measured(&cut).unwrap();
    assert!(!extrude::is_unmeasured(&region));
    // Only a round body leaves the corners of its box empty.
    assert!(needs_result(&region));
    // A cut without an arc at its ends needs no second look.
    let across = lines(&[[5.0, 8.0], [5.0, 12.0]]);
    let (result, _) = revolve(&across, "cut", "left", TAU, true);
    let cut = result.unwrap();
    assert!(!extrude::is_unmeasured(&cut) && !needs_result(&measured(&cut).unwrap()));
}

#[test]
fn an_arc_whose_circle_stays_inside_cuts_no_ring() {
    let buried = vec![arc([10.0, 5.0], 2.0, 0.0, PI)];
    let (result, _) = revolve(&buried, "cut", "left", TAU, true);
    let cut = result.unwrap();
    assert!(extrude::is_unmeasured(&cut));
    assert_eq!(
        measured(&cut).unwrap_err(),
        crate::verify::CIRCLE_INSIDE.to_owned()
    );
}

#[test]
fn an_arc_stops_at_the_axis() {
    let over = vec![arc([10.0, 1.0], 3.0, PI / 4.0, 3.0 * PI / 4.0)];
    let rows = region(&over, "left").unwrap();
    let ends: Vec<P> = polygon(&rows);
    assert!(ends.iter().all(|p| p[1] > -1e-9));
    for u in [10.0 - 8.0_f64.sqrt(), 10.0 + 8.0_f64.sqrt()] {
        assert!(
            ends.iter().any(|p| (p[0] - u).hypot(p[1]) < 1e-9),
            "{u} {rows:?}"
        );
    }
    // Everything of the circle on the profile's side of the axis, and nothing else.
    let highest = ends.iter().map(|p| p[1]).fold(0.0, f64::max);
    assert!((highest - 4.0).abs() < 1e-5);
}

#[test]
fn a_profile_with_an_end_on_the_axis_closes_along_it() {
    let step = lines(&[[5.0, 0.0], [5.0, 6.0], [8.0, 6.0]]);
    close_to(removed(&step, "right"), PI * 36.0 * 15.0);
    // An axis line in the sketch is not a second chain.
    let mut with_axis = step;
    with_axis.push(line(7, [0.0, 0.0], [3.0, 0.0]));
    close_to(removed(&with_axis, "right"), PI * 36.0 * 15.0);
}

#[test]
fn extensions_that_cross_and_profiles_across_the_axis_are_refused() {
    let crossing = lines(&[[8.0, 9.0], [6.0, 5.0], [12.0, 5.0], [10.0, 9.0]]);
    assert!(region(&crossing, "left").unwrap_err().contains("cross"));
    let across = lines(&[[5.0, -2.0], [5.0, 12.0]]);
    assert!(region(&across, "left")
        .unwrap_err()
        .contains("both sides of the axis"));
}

fn model(entities: &[Value]) -> Value {
    let frame = |normal: V, u: V| {
        json!({"origin":{"x":0.0,"y":0.0,"z":0.0},
            "normal":{"x":normal[0],"y":normal[1],"z":normal[2]},
            "u_axis":{"x":u[0],"y":u[1],"z":u[2]}})
    };
    let mut entities = entities.to_vec();
    entities.push(
        json!({"id":"disc","sketch":"disc","geometry":{"kind":"circle",
        "center":{"u":0.0,"v":0.0},"radius":RADIUS}}),
    );
    let base = json!({"id":"base","ordinal":0,"definition":{"kind":"operation","value":{
        "kind":"extrude","value":{"profile":{"kind":"sketch","value":"disc"},"op":"new_body",
        "direction":{"kind":"profile_normal"},"extent":{"kind":"one_sided",
        "side":{"termination":{"kind":"blind","length":LENGTH},"draft":0.0}}}}}});
    json!({"sketch_entities":entities,"features":[base],"sketches":[
        {"id":"profile","placement":{"kind":"resolved",
            "frame":frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0])}},
        {"id":"disc","placement":{"kind":"resolved",
            "frame":frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0])}}
    ]})
}

fn revolve(
    entities: &[Value],
    op: &str,
    side: &str,
    angle: f64,
    body: bool,
) -> (Result<Value, String>, usize) {
    let model = model(entities);
    let mut ctx = Context::testing(&model);
    let (_, sketch) = synthesized(1, "Profile", FRAME, entities).unwrap();
    ctx.sketches.insert("profile".into(), sketch);
    ctx.builds = body;
    ctx.feature_ids.insert("base".into(), 50);
    let definition = json!({"op":op,"open_side":side,"construction":{"kind":"resolved","value":{
        "profile":{"kind":"sketch","value":"profile"},"solid":true,
        "axis":{"origin":{"x":0.0,"y":0.0,"z":0.0},"direction":{"x":1.0,"y":0.0,"z":0.0}},
        "extent":{"kind":"one_sided","termination":{"kind":"angle","angle":angle}}}}});
    let result = map(&json!({"id":"turn","ordinal":5}), &definition, &mut ctx);
    (result, ctx.extra.len())
}

#[test]
fn a_full_and_a_partial_turn_map_with_a_region_sketch() {
    let above = lines(&[[5.0, 8.0], [5.0, 12.0]]);
    let below = lines(&[[5.0, -8.0], [5.0, -12.0]]);
    for (entities, angle, stated) in [
        (&above, TAU, "360 deg"),
        (&above, PI / 2.0, "90 deg"),
        (&below, PI / 2.0, "-90 deg"),
    ] {
        let (result, sketches) = revolve(entities, "cut", "left", angle, true);
        let mapped = result.unwrap();
        assert_eq!(mapped["angle"], stated);
        assert_eq!(mapped["operation"], "cut");
        assert_eq!(sketches, 1);
        assert!(is_region(&mapped));
    }
}

#[test]
fn an_open_cut_takes_every_piece_only_where_the_source_states_or_proves_one_body() {
    let entities = lines(&[[5.0, 8.0], [5.0, 12.0]]);
    let mark = crate::verify::ONE_SOURCE_BODY;
    let all = json!({"kind":"all"});
    let unread = json!({"kind":"selected","at":{"kind":"input"},"picks":{"kind":"unread"}});
    let seed = json!({"type":"extrude","operation":"new_body","name":"Seed"});
    let copies = json!({"type":"mirror","features":["Seed"]});
    let one = [seed.clone(), copies];
    let two = [seed.clone(), seed];
    for (targets, bodies, preceding, version, marked) in [
        // Stated: how the bodies came to be does not matter.
        (&all, 2, &two, "0.69.0", true),
        (&all, 2, &two, "0.68.0", false),
        // Not stated: one final body, and every step before works on the first one.
        (&unread, 1, &one, "0.69.0", true),
        (&unread, 1, &one, "0.68.0", false),
        (&unread, 1, &two, "0.69.0", false),
        (&unread, 2, &one, "0.69.0", false),
    ] {
        let id = "solidedge:model:feature#2";
        let mut model = model(&entities);
        model["bodies"] = (0..bodies)
            .map(|n| json!({"id":format!("body{n}")}))
            .collect();
        let design = json!({"features":[{"id":id,"definition":{"operation":{
            "kind":"revolve","value":{"output":{"boolean":{"kind":"apply",
                "op":{"kind":"cut"},"targets":targets}}}}}}]});
        let mut ctx = Context::testing(&model);
        ctx.design = &design;
        ctx.target_version = version.parse().unwrap();
        let (_, sketch) = synthesized(1, "Profile", FRAME, &entities).unwrap();
        ctx.sketches.insert("profile".into(), sketch);
        ctx.builds = true;
        let definition = json!({"op":"cut","open_side":"left","construction":{
            "kind":"resolved","value":{"profile":{"kind":"sketch","value":"profile"},
            "solid":true,"axis":{"origin":{"x":0.0,"y":0.0,"z":0.0},
                "direction":{"x":1.0,"y":0.0,"z":0.0}},
            "extent":{"kind":"one_sided","termination":{"kind":"angle","angle":TAU}}}}});
        let feature = json!({"id":id,"ordinal":5});
        let mut cut = map(&feature, &definition, &mut ctx).unwrap();
        extrude::mark_one_source_body(&feature, &mut cut, &ctx, preceding);
        let bounds = &cut[extrude::OUTSIDE_BOUNDS];
        let case = format!("{targets} {bodies} {version}");
        assert_eq!(bounds.get(mark).is_some(), marked, "{case}");
        let piece = |x: f64| crate::verify::Placed {
            center: Some([x, 0.0, 0.0]),
            lengths: Some([2.0, 2.0 * RADIUS, 2.0 * RADIUS]),
            size: None,
            volume: None,
            faces: None,
        };
        let pieces = [piece(4.0), piece(12.0)];
        let proof = crate::verify::outside_contained(bounds, None, Some(&pieces), None);
        assert_eq!(proof.is_ok(), marked, "{case}: {proof:?}");
    }
}

#[test]
fn the_helper_region_holds_the_measured_body() {
    let (result, _) = revolve(&lines(&[[5.0, 8.0], [5.0, 12.0]]), "cut", "left", TAU, true);
    let axis = result.unwrap()[extrude::OUTSIDE_BOUNDS]["axis"].clone();
    let body = |radius: f64| crate::verify::Placed {
        center: Some([10.0, 0.0, 0.0]),
        lengths: Some([LENGTH, 2.0 * radius, 2.0 * radius]),
        size: None,
        volume: None,
        faces: None,
    };
    assert_eq!(contains(&axis, &[body(RADIUS)]), Some(true));
    assert_eq!(contains(&axis, &[body(1000.0)]), Some(false));
}

#[test]
fn an_open_revolve_without_a_body_is_refused() {
    let across = lines(&[[5.0, 8.0], [5.0, 12.0]]);
    let (result, _) = revolve(&across, "cut", "left", TAU, false);
    assert!(result.unwrap_err().contains("needs a body"));
}

#[test]
fn an_elliptical_arc_profile_cuts_its_half_ellipse() {
    let arc = vec![
        json!({"id":"e","sketch":"profile","geometry":{"kind":"ellipse",
        "center":{"u":10.0,"v":10.0},"major_angle":0.0,"major_radius":3.0,"minor_radius":2.0,
        "bounds":[PI, TAU]}}),
    ];
    // Half an ellipse of area 3 pi, its centroid 8 / 3 pi below the surface.
    close_to(removed(&arc, "left"), 60.0 * PI * PI - 16.0 * PI);
    let (result, _) = revolve(&arc, "cut", "left", TAU, true);
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn a_join_closes_inside_the_cylinder_and_adds_a_collar() {
    let collar = lines(&[[5.0, 8.0], [5.0, 12.0], [8.0, 12.0], [8.0, 8.0]]);
    let meridian = Meridian::holding(FRAME, AXIS, &collar).unwrap();
    let model = model(&collar);
    let mut ctx = Context::testing(&model);
    ctx.feature_ids.insert("base".into(), 50);
    let feature = json!({"id":"turn","ordinal":5});
    let (rows, removed) = join_rows(
        &feature,
        AXIS,
        &meridian,
        &collar,
        Some("right"),
        None,
        &ctx,
    )
    .unwrap();
    assert!(!removed);
    close_to(volume(&rows, RADIUS, 100.0), PI * (144.0 - 100.0) * 3.0);
    ctx.feature_ids.clear();
    assert!(join_rows(
        &feature,
        AXIS,
        &meridian,
        &collar,
        Some("right"),
        None,
        &ctx
    )
    .is_err());
}

/// The collar joined on the cylinder, and with `narrow` also on a cylinder of radius 7, whose
/// surface closes it lower. The stored box holds a body of radius `held`.
fn boxed_collar(narrow: bool, held: f64) -> Result<Vec<Value>, String> {
    let collar = lines(&[[5.0, 8.0], [5.0, 12.0], [8.0, 12.0], [8.0, 8.0]]);
    let meridian = Meridian::holding(FRAME, AXIS, &collar).unwrap();
    let mut model = model(&collar);
    if narrow {
        let mut step = model["features"][0].clone();
        step["id"] = json!("narrow");
        step["ordinal"] = json!(1);
        step["definition"]["value"]["value"]["profile"]["value"] = json!("small");
        let mut sketch = model["sketches"][1].clone();
        sketch["id"] = json!("small");
        model["features"].as_array_mut().unwrap().push(step);
        model["sketches"].as_array_mut().unwrap().push(sketch);
        model["sketch_entities"].as_array_mut().unwrap().push(
            json!({"id":"small","sketch":"small","geometry":{"kind":"circle",
            "center":{"u":0.0,"v":0.0},"radius":7.0}}),
        );
    }
    let mut ctx = Context::testing(&model);
    ctx.feature_ids.insert("base".into(), 50);
    ctx.feature_ids.insert("narrow".into(), 51);
    let turned = Turn {
        origin: AXIS.origin,
        direction: AXIS.direction,
        angle: TAU,
        symmetric: false,
    };
    let stored = [FRAME.0, FRAME.1, FRAME.2, [0.0, 0.0, 1.0]];
    let corners = ([0.0, -held, -held], [LENGTH, held, held]);
    let holds = move |p| open_evidence::revolved(stored, turned, corners, p);
    let feature = json!({"id":"turn","ordinal":5});
    join_rows(
        &feature,
        AXIS,
        &meridian,
        &collar,
        Some("right"),
        Some(&holds),
        &ctx,
    )
    .map(|(rows, _)| rows)
}

#[test]
fn a_boxed_revolve_join_needs_one_closing_inside_the_box() {
    close_to(
        volume(&boxed_collar(false, 12.0).unwrap(), RADIUS, 100.0),
        PI * (144.0 - 100.0) * 3.0,
    );
    assert_eq!(
        boxed_collar(false, 11.0).unwrap_err(),
        open_evidence::OUTSIDE_BOX
    );
    assert_eq!(
        boxed_collar(true, 12.0).unwrap_err(),
        open_evidence::TWO_CLOSINGS
    );
}
