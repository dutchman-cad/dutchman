//! Extrudes without a usable sketch, on synthetic boxes built in code.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use crate::design_history::stored_profile::tests::{block, state, stored};
use crate::design_history::tests::{
    blind, cut, design_only, extrude, feature, feature_id, new_body, sketch_id, square_sketch,
};
use crate::design_history::{project, CODE_OUTLINE_FROM_SHAPE};
use crate::Report;

const LOST: &str = "couldn't be found in the file, and its outline can't be taken";

/// `tool` made one body with `part`. Each pair of `joined` names a face of the tool that is no
/// longer there and the face of the part its boundary now opens. A tool that was cut away leaves
/// its own faces turned around.
fn merged(part: &Value, tool: &Value, joined: &[(&str, &str)], cut_away: bool) -> Value {
    let (mut part, mut tool) = (part.clone(), tool.clone());
    let turn = |value: &mut Value| {
        *value = json!(if *value == "forward" {
            "reversed"
        } else {
            "forward"
        });
    };
    if cut_away {
        for arena in ["faces", "coedges"] {
            for row in tool[arena].as_array_mut().unwrap() {
                turn(&mut row["sense"]);
            }
        }
        for row in tool["loops"].as_array_mut().unwrap() {
            row["boundary"]["coedges"].as_array_mut().unwrap().reverse();
        }
    }
    for (gone, onto) in joined {
        let ring = json!(format!("synthetic:tool:loop#{gone}"));
        let face = json!(format!("synthetic:part:face#{onto}"));
        for (arena, id) in [("faces", "face"), ("surfaces", "surface")] {
            let id = format!("synthetic:tool:{id}#{gone}");
            tool[arena]
                .as_array_mut()
                .unwrap()
                .retain(|row| row["id"] != id.as_str());
        }
        for row in tool["loops"].as_array_mut().unwrap() {
            if row["id"] == ring {
                row["face"] = face.clone();
            }
        }
        for row in part["faces"].as_array_mut().unwrap() {
            if row["id"] == face {
                let stated = &row["loops"];
                let mut rings: Vec<Value> = stated["loops"]
                    .as_array()
                    .cloned()
                    .unwrap_or_else(|| vec![stated["outer"].clone()]);
                rings.push(ring.clone());
                row["loops"] = json!({"kind": "unspecified", "loops": rings});
            }
        }
    }
    for row in tool["faces"].as_array_mut().unwrap() {
        row["shell"] = part["shells"][0]["id"].clone();
    }
    for arena in ["bodies", "regions", "shells"] {
        tool[arena] = json!([]);
    }
    for (arena, rows) in part.as_object_mut().unwrap() {
        let more = tool[arena.as_str()].as_array().unwrap().clone();
        rows.as_array_mut().unwrap().extend(more);
    }
    part
}

/// An extrude whose profile keeps only the source's own record number.
fn sketchless(span: Value, boolean: Value) -> Value {
    let mut operation = extrude(1, Some(span), boolean);
    operation["value"]["profile"]["picks"]["value"] = json!([{"target": {"kind": "native",
        "value": {}}, "native": {"codec": "f3d", "value": {"kind": "integers", "value": [7]}}}]);
    operation
}

fn join() -> Value {
    json!({"kind": "apply", "op": {"kind": "join"}})
}

fn part() -> Value {
    block("part", [0.; 3], [10., 10., 5.])
}

/// One step that makes `after`.
fn first(operation: Value, after: Option<&[Value]>) -> CadIr {
    let ir = design_only(vec![feature(1, "Lost", operation)], vec![], None);
    stored(&ir, after.map(|bodies| state(1, 1, bodies)).into_iter())
}

/// A step that changes `before`, which an ordinary extrude made, into `after`.
fn second(
    operation: Value,
    sketch: Option<(Value, Vec<Value>)>,
    before: &[Value],
    after: &[Value],
) -> CadIr {
    let ir = design_only(
        vec![
            feature(1, "Base", extrude(2, Some(blind(5.)), new_body())),
            feature(2, "Lost", operation),
        ],
        std::iter::once(square_sketch(2, 1)).chain(sketch).collect(),
        None,
    );
    stored(&ir, [state(1, 1, before), state(2, 2, after)].into_iter())
}

/// What the last step was given.
#[derive(Debug)]
struct Given {
    row: Value,
    said: String,
    /// The new sketch, and the start of each of its lines in the model.
    sketch: Value,
    corners: Vec<[f64; 3]>,
}

/// The outline the last step was given, or everything said about it.
fn given(ir: &CadIr) -> Result<Given, String> {
    let mut report = Report::default();
    let (model, _) = project(ir, &mut report).ok_or("nothing projected")?;
    let said = report
        .losses()
        .iter()
        .map(|loss| format!("{:?}: {}", loss.code, loss.detail))
        .collect::<Vec<_>>()
        .join("\n");
    let last = u32::try_from(ir.design.features.len()).unwrap();
    let find = |arena: &str, wanted: &dyn Fn(&Value) -> bool| {
        model[arena]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| wanted(row))
            .cloned()
    };
    let row = find("features", &|row| row["id"] == feature_id(last)).unwrap();
    if row
        .pointer("/source_properties/outline_from_shape")
        .is_none()
    {
        assert!(!said.contains(CODE_OUTLINE_FROM_SHAPE), "{said}");
        return Err(said);
    }
    assert!(said.contains(CODE_OUTLINE_FROM_SHAPE), "{said}");
    let sketch = find("sketches", &|row| {
        row["name"]
            .as_str()
            .is_some_and(|name| name.ends_with("(from the finished shape)"))
    })
    .unwrap();
    let frame = &sketch["placement"]["frame"];
    let vector = |value: &Value| ["x", "y", "z"].map(|key| value[key].as_f64().unwrap());
    let (origin, u, n) = (
        vector(&frame["origin"]),
        vector(&frame["u_axis"]),
        vector(&frame["normal"]),
    );
    let v = super::cross(n, u);
    let mut corners: Vec<[f64; 3]> = model["sketch_entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entity| entity["sketch"] == sketch["id"])
        .map(|entity| {
            assert_eq!(entity["geometry"]["kind"], "line");
            let start = &entity["geometry"]["start"];
            let p = super::along(origin, u, start["u"].as_f64().unwrap());
            super::along(p, v, start["v"].as_f64().unwrap())
        })
        .collect();
    corners.sort_by(|a, b| a.partial_cmp(b).unwrap());
    Ok(Given {
        row,
        said,
        sketch,
        corners,
    })
}

fn rectangle(x: [f64; 2], y: [f64; 2], z: f64) -> Vec<[f64; 3]> {
    vec![
        [x[0], y[0], z],
        [x[0], y[1], z],
        [x[1], y[0], z],
        [x[1], y[1], z],
    ]
}

fn profile(given: &Given) -> &Value {
    given
        .row
        .pointer("/definition/value/value/profile/value")
        .unwrap()
}

#[test]
fn a_new_body_gives_the_outline_between_its_two_ends() {
    let after = [block("part", [0.; 3], [10., 6., 4.])];
    let found = given(&first(sketchless(blind(4.), new_body()), Some(&after))).unwrap();
    assert_eq!(found.corners, rectangle([0., 10.], [0., 6.], 0.));
    assert_eq!(
        found.row["source_properties"]["outline_from_shape"],
        "sketch"
    );
    assert_eq!(
        found.sketch["name"],
        "Lost outline (from the finished shape)"
    );
    assert!(
        found.said.contains("couldn't be found in the design"),
        "{}",
        found.said
    );
    assert_eq!(profile(&found)["kind"], "sketch_profiles");
    // Against the stated direction, the sketch lies at the other end of the same body.
    let mut against = sketchless(blind(4.), new_body());
    against["value"]["direction"]["reversed"] = json!({"kind": "literal", "value": true});
    let found = given(&first(against, Some(&after))).unwrap();
    assert_eq!(found.corners, rectangle([0., 10.], [0., 6.], 4.));
}

#[test]
fn both_sides_and_a_symmetric_distance_need_both_ends() {
    let after = [block("part", [0.; 3], [10., 6., 4.])];
    let amount =
        |value: f64| json!({"kind": "amount", "value": {"kind": "literal", "value": value}});
    let sides = json!({"kind": "between", "start": amount(1.), "end": amount(3.)});
    let found = given(&first(sketchless(sides, new_body()), Some(&after))).unwrap();
    assert_eq!(found.corners, rectangle([0., 10.], [0., 6.], 1.));
    let half = json!({"kind": "symmetric", "measure": "per_side",
        "amount": {"kind": "literal", "value": 2.0}});
    let found = given(&first(sketchless(half, new_body()), Some(&after))).unwrap();
    assert_eq!(found.corners, rectangle([0., 10.], [0., 6.], 2.));
}

#[test]
fn a_hole_through_a_new_body_is_a_hole_of_the_outline() {
    let outer = block("part", [0.; 3], [10., 6., 4.]);
    let hole = block("tool", [3., 2., 0.], [7., 5., 4.]);
    let after = [merged(
        &outer,
        &hole,
        &[("bottom", "bottom"), ("top", "top")],
        true,
    )];
    let found = given(&first(sketchless(blind(4.), new_body()), Some(&after))).unwrap();
    assert_eq!(found.corners.len(), 8);
    let regions = profile(&found)["value"]["regions"].as_array().unwrap();
    assert_eq!(regions.len(), 1, "{regions:?}");
    assert_eq!(
        regions[0]["holes"].as_array().unwrap().len(),
        1,
        "{regions:?}"
    );
    assert!(regions[0]["outer"].is_u64(), "{regions:?}");
}

#[test]
fn a_boss_gives_the_outline_at_the_face_it_stands_on() {
    let boss = block("tool", [3., 2., 5.], [7., 8., 9.]);
    let after = [merged(&part(), &boss, &[("bottom", "top")], false)];
    let made = |length: f64| second(sketchless(blind(length), join()), None, &[part()], &after);
    let found = given(&made(4.)).unwrap();
    assert_eq!(found.corners, rectangle([3., 7.], [2., 8.], 5.));
    // The boss is 4 mm high, so a step of 3 mm did something else.
    let said = given(&made(3.)).unwrap_err();
    assert!(
        said.contains(LOST) && said.contains("no flat end face"),
        "{said}"
    );
}

#[test]
fn a_face_already_at_the_end_height_may_hide_a_part_of_the_outline() {
    let boss = block("tool", [3., 2., 5.], [7., 8., 9.]);
    let tower = block("tower", [20., 0., 0.], [30., 10., 9.]);
    let after = [
        merged(&part(), &boss, &[("bottom", "top")], false),
        tower.clone(),
    ];
    let said = given(&second(
        sketchless(blind(4.), join()),
        None,
        &[part(), tower],
        &after,
    ))
    .unwrap_err();
    assert!(said.contains(LOST), "{said}");
}

fn pocketed() -> Value {
    let pocket = block("tool", [3., 2., 3.], [7., 8., 5.]);
    merged(&part(), &pocket, &[("top", "top")], true)
}

#[test]
fn a_pocket_gives_the_outline_of_its_floor() {
    let made = |span: Value| second(sketchless(span, cut()), None, &[part()], &[pocketed()]);
    let found = given(&made(blind(2.))).unwrap();
    assert_eq!(found.corners, rectangle([3., 7.], [2., 8.], 3.));
    let through = json!({"kind": "between", "start": {"kind": "at_origin"},
        "end": {"kind": "through_all"}});
    let said = given(&made(through)).unwrap_err();
    assert!(
        said.contains(LOST) && said.contains("states no plain distance"),
        "{said}"
    );
}

#[test]
fn a_cut_through_the_body_leaves_no_floor() {
    let hole = block("tool", [3., 2., 0.], [7., 8., 5.]);
    let after = [merged(
        &part(),
        &hole,
        &[("bottom", "bottom"), ("top", "top")],
        true,
    )];
    let said = given(&second(
        sketchless(blind(5.), cut()),
        None,
        &[part()],
        &after,
    ))
    .unwrap_err();
    assert!(
        said.contains(LOST) && said.contains("no flat end face"),
        "{said}"
    );
}

#[test]
fn a_draft_a_missing_shape_or_several_choices_keep_the_step_refused() {
    let box_of = |size: [f64; 3]| [block("part", [0.; 3], size)];
    let mut drafted = sketchless(blind(4.), new_body());
    drafted["value"]["draft"] = json!({"kind": "one", "value": {"kind": "literal", "value": 0.1}});
    // Any direction of a cube could be the one the step ran along.
    for (operation, after, why) in [
        (
            sketchless(blind(4.), new_body()),
            None,
            "stores no usable shape",
        ),
        (
            sketchless(blind(6.), new_body()),
            Some(box_of([6., 6., 6.])),
            "more than one outline fits",
        ),
        (
            sketchless(blind(3.), new_body()),
            Some(box_of([10., 6., 4.])),
            "no flat end face",
        ),
    ] {
        let ir = first(operation, after.as_ref().map(|bodies| bodies.as_slice()));
        let said = given(&ir).unwrap_err();
        assert!(said.contains(LOST) && said.contains(why), "{said}");
    }
    // What the reader itself can't take is refused before or after this check.
    let step = json!({"definition": {"operation": drafted}});
    assert_eq!(super::lost(&step, &Value::Null), Some(super::Lost::Sketch));
    let design = json!({});
    let sketches = super::Sketches::new(&design);
    let binder = super::Binder::new(&design);
    let read = super::read("step", &step, super::Lost::Sketch, &sketches, &binder);
    assert!(read.is_err_and(|why| why.contains("an option that this check doesn't cover")));
}

/// A cut that picks the text of a sketch in the plane at `height`.
fn lettered(height: f64, reversed: bool) -> CadIr {
    let (mut sketch, _) = square_sketch(1, 2);
    sketch["plane"]["resolved"]["origin"]["z"] = json!(height);
    let letters = json!({"id": "test:design:sketch-entity#100", "sketch": sketch_id(1),
        "definition": {"kind": "defined", "value": {"form": {"kind": "native", "value": "f3d:text"}}},
        "roles": [], "native_options": {}, "source_settings": {}});
    let mut operation = extrude(1, Some(blind(2.)), cut());
    operation["value"]["direction"]["reversed"] = json!({"kind": "literal", "value": reversed});
    operation["value"]["profile"]["picks"]["value"] = json!([{"target": {
        "kind": "sketch_entity", "value": "test:design:sketch-entity#100"}}]);
    second(
        operation,
        Some((sketch, vec![letters])),
        &[part()],
        &[pocketed()],
    )
}

#[test]
fn a_text_without_curves_takes_the_floor_of_its_pocket() {
    let found = given(&lettered(5., true)).unwrap();
    assert_eq!(found.corners, rectangle([3., 7.], [2., 8.], 5.));
    assert_eq!(found.row["source_properties"]["outline_from_shape"], "text");
    assert_eq!(
        found.sketch["name"],
        "Lost text outline (from the finished shape)"
    );
    assert!(
        found.said.contains("the letters of its sketch text"),
        "{}",
        found.said
    );
    // The pocket starts at the sketch of its text and runs the stated way, or it is another one.
    for (height, reversed) in [(4., true), (5., false)] {
        let said = given(&lettered(height, reversed)).unwrap_err();
        assert!(!said.contains(LOST), "{said}");
    }
}

#[test]
fn arcs_and_splines_keep_their_exact_shape() {
    let sheet = super::Sheet {
        origin: [0., 0., 2.],
        u: [1., 0., 0.],
        v: [0., 1., 0.],
        normal: [0., 0., 1.],
        way: [0., 0., 1.],
        at: 2.,
    };
    let xyz = |[x, y]: [f64; 2]| json!({"x": x, "y": y, "z": 2.0});
    // A quarter circle about the other axis: the sketch arc runs the other way.
    let circle = json!({"kind": "circle", "center": xyz([1., 1.]), "radius": 2.0,
        "axis": {"x": 0.0, "y": 0.0, "z": -1.0}, "ref_direction": {"x": 1.0, "y": 0.0, "z": 0.0}});
    let quarter = std::f64::consts::FRAC_PI_2;
    let arc = super::round(
        &circle,
        "ref_direction",
        [2., 2.],
        Some(([3., 1.], [1., -1.])),
        Some([0., quarter]),
        &sheet,
    )
    .unwrap();
    assert!(arc.flipped);
    let stated = &arc.geometry["value"];
    let (start, end) = (
        stated["start"].as_f64().unwrap(),
        stated["end"].as_f64().unwrap(),
    );
    assert!((start - 3. * quarter).abs() < 1e-12 && (end - 4. * quarter).abs() < 1e-12);
    // A vertex away from the circle, or a tilted circle, is no exact outline.
    for (ends, z) in [(([3.1, 1.], [1., -1.]), -1.), (([3., 1.], [1., -1.]), 0.5)] {
        let mut circle = circle.clone();
        circle["axis"] = json!({"x": 0.0, "y": 1.0 - f64::abs(z), "z": z});
        assert!(super::round(
            &circle,
            "ref_direction",
            [2., 2.],
            Some(ends),
            Some([0., quarter]),
            &sheet
        )
        .is_none());
    }
    let poles = [[0., 0.], [1., 3.], [3., 3.], [4., 0.]];
    let spline = json!({"kind": "nurbs", "degree": 3, "periodic": false,
        "knots": [0., 0., 0., 0., 1., 1., 1., 1.],
        "poles": {"kind": "polynomial", "points": poles.map(xyz)}});
    let whole = super::spline(&spline, Some((poles[0], poles[3])), Some([0., 1.]), &sheet).unwrap();
    assert_eq!(whole.points, poles);
    // The first half of it ends in the middle of the curve.
    let half = super::spline(
        &spline,
        Some((poles[0], [2., 2.25])),
        Some([0., 0.5]),
        &sheet,
    )
    .unwrap();
    assert_eq!(half.points.last(), Some(&[2., 2.25]));
    assert!(super::spline(&spline, Some((poles[0], poles[3])), Some([0., 0.5]), &sheet).is_none());
}
