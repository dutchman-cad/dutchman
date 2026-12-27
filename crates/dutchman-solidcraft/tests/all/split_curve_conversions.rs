//! Synthetic Split Body conversions, evaluated by the real SolidCraft CLI.
//! The source solids are hand-built prisms, with exact rational curved walls where needed.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::f64::consts::{FRAC_PI_2, PI};

use super::*;

const RECTANGLE: [[f64; 2]; 4] = [[0., 0.], [20., 0.], [20., 10.], [0., 10.]];
const TRIANGLE: [[f64; 2]; 3] = [[4., 2.], [8., 2.], [4., 5.]];
const ELLIPSE: [[f64; 2]; 4] = [[13., 5.], [10., 7.], [7., 5.], [10., 3.]];

/// A complete prism topology using the existing synthetic prism builder.
fn prism(template: &Value, k: usize, ring: &[[f64; 2]], body: &str, name: &str) -> Value {
    let mut records = template.clone();
    for rows in records.as_object_mut().unwrap().values_mut() {
        *rows = json!([]);
    }
    let shell = json!(format!("synthetic:prism{k}:shell#0"));
    let region = format!("synthetic:prism{k}:region#0");
    records["bodies"] = json!([{"id":body,"name":name,"kind":"solid"}]);
    records["regions"] = json!([{"id":region,"body":body,"shells":[shell]}]);
    records["shells"] = json!([{"id":shell,"region":region,"members":[]}]);
    for (arena, rows) in prism_rows(
        &Prism {
            ring,
            z0: 0.,
            z1: 5.,
            place: |p| p,
        },
        k,
        &shell,
    ) {
        records[arena] = json!(rows);
    }
    records
}

fn row<'a>(records: &'a mut Value, arena: &str, id: &str) -> &'a mut Value {
    records[arena]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["id"] == id)
        .unwrap()
}

/// Replace a prism wall by the extrusion of an exact rational quadratic curve. `poles` are
/// ordinary control points, with the middle weight `weight` (the endpoint weights are one).
fn curved_wall(records: &mut Value, k: usize, wall: usize, poles: [[f64; 2]; 3], weight: f64) {
    let weighted = |p: [f64; 2], z: f64, weight: f64| json!({"point":{"x":p[0],"y":p[1],"z":z},"weight":weight});
    let weights = [1., weight, 1.];
    let knots = [0., 0., 0., 1., 1., 1.];
    for (key, z) in [("b", 0.), ("t", 5.)] {
        row(
            records,
            "edges",
            &format!("synthetic:prism{k}:edge#{key}{wall}"),
        )["carrier"]["param_range"] = json!([0., 1.]);
        row(
            records,
            "curves",
            &format!("synthetic:prism{k}:curve#{key}{wall}"),
        )["geometry"] = json!({
            "kind":"solved","value":{"kind":"nurbs","degree":2,"knots":knots,"periodic":false,
            "poles":{"kind":"rational","points":poles.iter().zip(weights).map(|(p,w)| weighted(*p,z,w)).collect::<Vec<_>>()}}});
    }
    row(
        records,
        "surfaces",
        &format!("synthetic:prism{k}:surface#side{wall}"),
    )["geometry"] = json!({
        "kind":"solved","value":{"kind":"nurbs","u_degree":2,"v_degree":1,
        "u_knots":knots,"v_knots":[0.,0.,1.,1.],"u_periodic":false,"v_periodic":false,"normal_reversed":false,
        "poles":{"kind":"rational","rows":poles.iter().zip(weights).map(|(p,w)| [weighted(*p,0.,w), weighted(*p,5.,w)]).collect::<Vec<_>>()}}});
}

fn ellipse_walls(records: &mut Value) {
    for (wall, middle) in [[13., 7.], [7., 7.], [7., 3.], [13., 3.]]
        .into_iter()
        .enumerate()
    {
        curved_wall(
            records,
            0,
            wall,
            [ELLIPSE[wall], middle, ELLIPSE[(wall + 1) % 4]],
            std::f64::consts::FRAC_1_SQRT_2,
        );
    }
}

/// The rectangle prism with the core's side walls as a hole through both caps. Reverse every
/// hole use and side face, so each resulting solid has an outward oriented closed boundary.
fn rest(template: &Value, core: &Value) -> Value {
    let mut rest = prism(template, 1, &RECTANGLE, "synthetic:rest:body#0", "Rest");
    let text = core
        .to_string()
        .replace("synthetic:prism0:", "synthetic:hole:");
    let mut hole: Value = serde_json::from_str(&text).unwrap();
    for coedge in hole["coedges"].as_array_mut().unwrap() {
        coedge["sense"] = json!(if coedge["sense"] == "forward" {
            "reversed"
        } else {
            "forward"
        });
    }
    for ring in hole["loops"].as_array_mut().unwrap() {
        ring["boundary"]["coedges"]
            .as_array_mut()
            .unwrap()
            .reverse();
        for cap in ["bottom", "top"] {
            if ring["face"] == format!("synthetic:hole:face#{cap}") {
                ring["face"] = json!(format!("synthetic:prism1:face#{cap}"));
            }
        }
    }
    hole["faces"].as_array_mut().unwrap().retain(|f| {
        f["id"] != "synthetic:hole:face#bottom" && f["id"] != "synthetic:hole:face#top"
    });
    for face in hole["faces"].as_array_mut().unwrap() {
        face["shell"] = json!("synthetic:prism1:shell#0");
        face["sense"] = json!("reversed");
    }
    for cap in ["bottom", "top"] {
        let face = row(&mut rest, "faces", &format!("synthetic:prism1:face#{cap}"));
        face["loops"] = json!({"kind":"classified","outer":format!("synthetic:prism1:loop#{cap}"),
            "inner":[format!("synthetic:hole:loop#{cap}")]});
    }
    for arena in [
        "points", "vertices", "curves", "edges", "coedges", "loops", "surfaces", "faces",
    ] {
        rest[arena]
            .as_array_mut()
            .unwrap()
            .extend(hole[arena].as_array().unwrap().clone());
    }
    rest
}

fn together(mut a: Value, b: &Value) -> Value {
    for (arena, rows) in b.as_object().unwrap() {
        a[arena]
            .as_array_mut()
            .unwrap()
            .extend(rows.as_array().unwrap().clone());
    }
    a
}

/// The design's split step.
fn split_step(wire: &mut Value) -> &mut Value {
    wire["design"]["features"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|f| f["id"] == "f3d:model:feature#4")
        .unwrap()
}

/// A 20 × 10 × 5 block, a tool sketch, and its saved, exact two-body result.
fn model(curves: Vec<Value>, core_ring: &[[f64; 2]], ellipse: bool, hook: bool) -> Model {
    let base = cube_split_in_one_step(true, false, [-1., 11.], "off");
    let mut wire = unshared_value(&base.ir).unwrap();
    // The view that the sketch and the extrusion are edited at does not carry a split.
    let mut operation = split_step(&mut wire)["definition"]["operation"].clone();
    let m = &mut wire["model"];
    m["sketch_constraints"] = json!([]);
    m["sketch_entities"] = json!(RECTANGLE
        .iter()
        .zip(RECTANGLE.iter().cycle().skip(1))
        .enumerate()
        .map(|(n, (a, b))| line(n as u32 + 1, *a, *b))
        .chain(curves.clone())
        .collect::<Vec<_>>());
    let extrude = m["features"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|f| f["id"] == "f3d:model:feature#2")
        .unwrap();
    extrude["definition"]["value"]["value"]["extent"] =
        json!({"kind":"one_sided","side":{"termination":{"kind":"blind","length":5.}}});
    m["parameters"] = json!([]);
    let edited = common::legacy::from_str(&wire.to_string()).unwrap();
    let mut wire = unshared_value(&edited).unwrap();
    let before = prism(
        &wire["geometry"],
        2,
        &RECTANGLE,
        "synthetic:cube:body#0",
        if ellipse { "Rest" } else { "Core" },
    );
    let mut core = prism(&before, 0, core_ring, "synthetic:cube:body#0", "Core");
    let mut other = if ellipse {
        ellipse_walls(&mut core);
        rest(&before, &core)
    } else if hook {
        // The circle meets x=0 and y=0 at 2 + sqrt(21). The middle control point
        // is the intersection of its endpoint tangents, with weight cos(half the sweep).
        let cut = 2. + 21.0_f64.sqrt();
        let end_angle = (cut - 2.).atan2(-2.);
        let start_angle = (-2.0_f64).atan2(cut - 2.);
        let weight = ((end_angle - start_angle) / 2.).cos();
        let middle_angle = (start_angle + end_angle) / 2.;
        let middle = [
            2. + 5. * middle_angle.cos() / weight,
            2. + 5. * middle_angle.sin() / weight,
        ];
        curved_wall(&mut core, 0, 1, [[cut, 0.], middle, [0., cut]], weight);
        let mut other = prism(
            &before,
            1,
            &[[cut, 0.], [20., 0.], [20., 10.], [0., 10.], [0., cut]],
            "synthetic:rest:body#0",
            "Rest",
        );
        curved_wall(&mut other, 1, 4, [[0., cut], middle, [cut, 0.]], weight);
        // Reversing the circular arc reverses its swept surface's outward normal as well.
        other
    } else {
        rest(&before, &core)
    };
    if ellipse {
        // The ellipse is stored as four exact rational spans. Keep the original identity on
        // the rest; unlike the triangle test, this case does not claim a one-seam core.
        core["bodies"][0]["id"] = json!("synthetic:core:body#0");
        core["regions"][0]["body"] = json!("synthetic:core:body#0");
        other["bodies"][0]["id"] = json!("synthetic:cube:body#0");
        other["regions"][0]["body"] = json!("synthetic:cube:body#0");
    }
    let after = together(core, &other);
    let scope = wire["design"]["scopes"][0]["definition"].clone();
    let state = |n, feature, records: &Value| {
        json!({"id":format!("synthetic:curve:evaluation#{n}"),"scope":scope,"status":"current",
        "of":{"kind":"state","value":{"kind":"after","value":{"kind":"feature","value":feature}}},
        "content":{"base":{"kind":"empty"},"delta":{"records":records,"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}})
    };
    wire["design"]["evaluations"] = json!([
        state(1, "f3d:model:feature#2", &before),
        state(2, "f3d:model:feature#4", &after)
    ]);
    let picks: Vec<Value> = curves
        .iter()
        .map(|c| json!({"target":{"kind":"sketch_entity","value":c["id"]}}))
        .collect();
    operation["value"]["mode"]["tools"]["tools"]["picks"]["value"] = json!(picks);
    split_step(&mut wire)["definition"]["operation"] = operation;
    wire["geometry"] = after;
    Model {
        ir: dutchman_core::ir_wire::from_value(wire).unwrap().into(),
        ..base
    }
}

fn assert_conversion(model: &Model, core_volume: f64) {
    let Some(cli) = cut_solidcraft() else { return };
    let (bytes, report) = written_with(
        model,
        &cut_writer().verification(Verification::With(cli.clone())),
    );
    let document: Value = serde_json::from_reader(
        ZipArchive::new(Cursor::new(&bytes))
            .unwrap()
            .by_name("document.json")
            .unwrap(),
    )
    .unwrap();
    let splits: Vec<_> = document["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["type"] == "split")
        .collect();
    assert_eq!(splits.len(), 1, "{report:?}");
    assert_eq!(splits[0]["suppressed"], false, "{report:?}");
    assert!(
        !document["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["type"] == "import" && f["suppressed"] == false),
        "{report:?}"
    );
    let bodies = named_bodies(&cli, &bytes);
    assert_eq!(bodies.len(), 2, "{bodies:?}: {report:?}");
    for (name, volume) in [("Core", core_volume), ("Rest", 1000. - core_volume)] {
        assert!(bodies.contains_key(name), "missing {name}: {bodies:?}");
        let found = bodies.get(name).unwrap();
        assert!(
            (found.0 - volume).abs() < 1e-3,
            "{name}: {found:?}, expected {volume}"
        );
    }
}

#[test]
fn solidcraft_converts_an_ellipse_tool_to_core_and_rest() {
    let _integration_test = crate::parallel_test();
    let curves = vec![tool_curve(
        91,
        json!({"kind":"ellipse","center":{"u":10.,"v":5.},"major_radius":3.,"minor_radius":2.,"major_angle":0.}),
    )];
    // pi * a * b * height = 30 pi; the original block is 1000 mm³.
    assert_conversion(&model(curves, &ELLIPSE, true, false), 30. * PI);
}

#[test]
fn solidcraft_converts_an_unextended_arc_that_turns_back() {
    let _integration_test = crate::parallel_test();
    let curves = vec![tool_curve(
        91,
        json!({"kind":"arc","center":{"u":2.,"v":2.},"radius":5.,"start_angle":-FRAC_PI_2,"end_angle":PI}),
    )];
    let cut = 2. + 21.0_f64.sqrt();
    // Area in the positive quadrant of the circle about (2,2): the central square,
    // two rectangles, and the integral of sqrt(25-x²), bounded by the axes.
    let area = 4. + 2. * 21.0_f64.sqrt() + 25. * (PI / 4. + (2.0_f64 / 5.).asin());
    assert_conversion(
        &model(curves, &[[0., 0.], [cut, 0.], [0., cut]], false, true),
        5. * area,
    );
}

#[test]
fn solidcraft_converts_a_closed_triangle_with_its_name_on_the_core() {
    let _integration_test = crate::parallel_test();
    let curves = TRIANGLE
        .iter()
        .zip(TRIANGLE.iter().cycle().skip(1))
        .enumerate()
        .map(|(n, (a, b))| tool_line(91 + n as u32, *a, *b))
        .collect();
    // 1/2 * base 4 * altitude 3 * height 5 = 30 mm³; the rest is 970 mm³.
    assert_conversion(&model(curves, &TRIANGLE, false, false), 30.);
}
