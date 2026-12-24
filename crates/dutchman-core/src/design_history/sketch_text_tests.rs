#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::super::super::tests::{
    blind, design_only, extrude, feature, new_body, sketch_id, square_sketch, whole_sketch,
};
use super::*;
use crate::{Report, Severity};

const TEXT: &str = "test:design:sketch-entity#text";

fn literal(value: impl Into<Value>) -> Value {
    json!({"kind": "literal", "value": value.into()})
}

fn entity(id: &str, definition: Value) -> Value {
    json!({"id": id, "sketch": sketch_id(1), "definition": definition, "roles": [],
        "construction": false, "native_options": {}, "source_settings": {}})
}

fn full() -> Value {
    json!({"content": "Ab", "font": "Any", "height": literal(4.0), "angle": literal(0.5)})
}

/// A text of the first sketch and the point that anchors it.
fn stated(content: Value) -> Vec<Value> {
    let form = json!({"kind": "text", "value": {"text": content}});
    let mut anchor = entity(
        "test:design:sketch-entity#anchor",
        json!({"kind": "free", "value": {"kind": "point", "value": {"u": 1.0, "v": 2.0}}}),
    );
    anchor["construction"] = json!(true);
    anchor["roles"] = json!([{"of": TEXT, "role": {"kind": "anchor"}}]);
    vec![
        entity(TEXT, json!({"kind": "defined", "value": {"form": form}})),
        anchor,
    ]
}

fn design(entities: Vec<Value>) -> Value {
    let (sketch, _) = square_sketch(1, 1);
    json!({"sketches": [sketch], "sketch_entities": entities})
}

fn text_rows(design: &Value) -> Vec<Value> {
    let (_, rows, _) = Sketches::new(design).build(&sketch_id(1)).unwrap();
    rows.into_iter()
        .filter(|row| row["geometry"]["kind"] == "text")
        .collect()
}

fn left_out(design: &Value) -> String {
    assert!(text_rows(design).is_empty());
    let sketches = Sketches::new(design);
    let mut texts = sketches.texts(&sketch_id(1));
    assert_eq!(texts.len(), 1);
    let Fate::LeftOut(reason) = texts.pop().unwrap().1 else {
        panic!("the text is written")
    };
    // A step that takes the letters is refused for the same reason.
    let refusal = whole(design).unwrap_err();
    assert!(
        refusal.contains(TEXT) && refusal.contains(&reason),
        "{refusal}"
    );
    reason
}

fn whole(design: &Value) -> Result<Value, String> {
    Sketches::new(design).profile_selection(&whole_sketch(1), &sketch_id(1))
}

#[test]
fn a_text_with_every_field_becomes_the_row_the_writer_reads() {
    let mut content = full();
    content["width_factor"] = literal(0.8);
    content["horizontal"] = json!({"kind": "center"});
    content["vertical"] = json!({"kind": "end"});
    let mut entities = stated(content);
    entities[0]["native_options"] =
        json!({"test:font_weight": {"kind": "integer", "value": literal(700)}});
    let rows = text_rows(&design(entities));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], TEXT);
    assert_eq!(rows[0]["construction"], false);
    assert_eq!(
        rows[0]["geometry"],
        json!({"kind": "text", "text": "Ab", "font_family": "Any", "font_weight": 700.0,
            "height": 4.0, "width_factor": 0.8,
            "placement": {"anchor": {"u": 1.0, "v": 2.0}, "rotation": 0.5},
            "horizontal_alignment": {"kind": "center"}, "vertical_alignment": {"kind": "top"}})
    );
    // A text that states no angle or alignment runs along the sketch's x axis.
    let mut plain = full();
    plain.as_object_mut().unwrap().remove("angle");
    let rows = text_rows(&design(stated(plain)));
    assert_eq!(rows[0]["geometry"]["placement"]["rotation"], 0.0);
    assert!(rows[0]["geometry"].get("vertical_alignment").is_none());
}

#[test]
fn a_missing_field_is_named_and_nothing_is_guessed() {
    for (key, reason) in [
        ("content", "states no content"),
        ("font", "states no font"),
        ("height", "states no height"),
    ] {
        let mut content = full();
        content.as_object_mut().unwrap().remove(key);
        assert_eq!(left_out(&design(stated(content))), reason);
    }
    let mut entities = stated(full());
    let anchor = entities.pop().unwrap();
    assert_eq!(left_out(&design(entities.clone())), "states no position");
    // Two positions leave none.
    let mut other = anchor.clone();
    other["id"] = json!("test:design:sketch-entity#other");
    entities.extend([anchor, other]);
    assert_eq!(left_out(&design(entities)), "states no position");
    let mut blank = full();
    blank["font"] = json!(" ");
    assert_eq!(left_out(&design(stated(blank))), "states no font");
}

#[test]
fn a_native_text_names_what_it_does_not_state() {
    let native = |options: Value| {
        let mut entity = entity(
            TEXT,
            json!({"kind": "defined", "value": {"form": {"kind": "native", "value": "sldprt:text"}}}),
        );
        entity["native_options"] = options;
        design(vec![entity])
    };
    let content = json!({"sldprt:text_content": {"kind": "text", "value": literal("Ab")}});
    assert_eq!(left_out(&native(content)), "states no position");
    let blank = json!({"sldprt:text_content": {"kind": "blank", "value": " "}});
    assert_eq!(left_out(&native(blank)), "states no content");
}

#[test]
fn a_height_bound_to_a_parameter_uses_its_one_stored_number() {
    let mut content = full();
    content["height"] = json!({"kind": "parameter", "value": "p"});
    let mut design = design(stated(content));
    assert_eq!(left_out(&design), "states no height");
    let parameter = json!({"id": "p", "value": {"kind": "number", "value": 3.0}});
    design["parameters"] = json!([parameter]);
    assert_eq!(text_rows(&design)[0]["geometry"]["height"], 3.0);
    design["parameters"] = json!([parameter, parameter]);
    assert_eq!(left_out(&design), "states no height");
}

#[test]
fn a_nominal_height_is_written_with_a_note_but_no_step_takes_it() {
    let mut content = full();
    content.as_object_mut().unwrap().remove("height");
    let mut entities = stated(content);
    entities[0]["native_options"] =
        json!({"test:text_height": {"kind": "length", "value": literal(4.0)}});
    let design = design(entities);
    assert_eq!(text_rows(&design)[0]["geometry"]["height"], 4.0);
    assert!(whole(&design).unwrap_err().contains("nominal height"));
}

#[test]
fn a_step_takes_letters_only_when_they_are_all_its_sketch_draws() {
    let only = design(stated(full()));
    let picked = whole_sketch(1);
    assert_eq!(whole(&only).unwrap(), picked);
    // Picking the text itself is the same step.
    let text_pick = json!({"at": {"kind": "input"}, "picks": {"kind": "named",
        "value": [{"target": {"kind": "sketch_entity", "value": TEXT}}]}});
    let select =
        |design: &Value| Sketches::new(design).profile_selection(&text_pick, &sketch_id(1));
    assert_eq!(select(&only).unwrap(), picked);

    let (_, mut entities) = square_sketch(1, 1);
    entities.extend(stated(full()));
    let mixed = design(entities);
    assert!(whole(&mixed)
        .unwrap_err()
        .contains("together with other curves"));
    assert!(select(&mixed).unwrap_err().contains("not everything"));

    for (key, value, why) in [
        ("width_factor", literal(0.8), "width scaling"),
        ("tracking", literal(0.1), "letter spacing"),
        ("oblique", literal(0.1), "slant"),
        ("filled", literal(false), "without an inside"),
    ] {
        let mut content = full();
        content[key] = value;
        assert!(whole(&design(stated(content))).unwrap_err().contains(why));
    }
}

#[test]
fn a_region_picked_beside_a_text_is_unchanged() {
    let (_, square) = square_sketch(1, 1);
    let boundary: Vec<Value> = square
        .iter()
        .map(|edge| json!({"entity": edge["id"], "reversed": false}))
        .collect();
    let pick = json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [{"target":
        {"kind": "sketch_region", "value": {"sketch": sketch_id(1),
            "region": {"outer": boundary, "holes": []}}}}]}});
    let select = |entities: Vec<Value>| {
        let mut design = design(entities);
        design["features"] = json!([{"definition": {"operation":
            {"kind": "extrude", "value": {"profile": pick}}}}]);
        let sketches = Sketches::new(&design);
        let selection = sketches.profile_selection(&pick, &sketch_id(1)).unwrap();
        sketches.selected(&selection, &sketch_id(1))
    };
    let mut beside = square.clone();
    beside.extend(stated(full()));
    let picked = select(beside);
    assert_eq!(picked["value"]["regions"][0]["outer"], 0);
    assert_eq!(picked, select(square));
}

#[test]
fn a_block_instance_stays_refused() {
    let block = entity(
        "test:design:sketch-entity#block",
        json!({"kind": "defined", "value": {"form": {"kind": "block_instance",
            "value": {"block": sketch_id(9)}}}}),
    );
    let design = design(vec![block]);
    let reason = Sketches::new(&design).build(&sketch_id(1)).unwrap_err();
    assert!(reason.contains("block definition is missing"), "{reason}");
}

#[test]
fn a_native_pick_beside_an_unwritten_text_is_refused() {
    let pick = json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [{"target":
        {"kind": "native", "value": {"value": {"kind": "text", "value": "region"}}}}]}});
    let selected = |content: Value| {
        let (_, mut entities) = square_sketch(1, 1);
        entities.extend(stated(content));
        Sketches::new(&design(entities)).selected(&pick, &sketch_id(1))
    };
    // A written text is refused by the writer, which sees it in the sketch.
    assert_eq!(selected(full())["kind"], "sketch_selection");
    let mut content = full();
    content.as_object_mut().unwrap().remove("font");
    let region = &selected(content)["value"]["regions"][0];
    assert_eq!(region["kind"], "unresolved");
    assert!(region["reason"]
        .as_str()
        .unwrap()
        .contains("could be the letters"));
}

/// Two loops of straight curves, as a source draws the letters of one text.
fn drawn() -> Vec<Value> {
    let mut entities = stated(full());
    for (ring, (low, high)) in [(0.0, 9.0), (3.0, 6.0)].into_iter().enumerate() {
        let corners = [[low, low], [high, low], [high, high], [low, high]];
        for step in 0..4 {
            let (a, b): ([f64; 2], [f64; 2]) = (corners[step], corners[(step + 1) % 4]);
            let mut row = entity(
                &format!("test:design:sketch-entity#{ring}-{step}"),
                json!({"kind": "defined", "value": {
                    "form": {"kind": "native", "value": "test:text_outline"},
                    "solved": {"kind": "line", "value": {"start": {"u": a[0], "v": a[1]},
                        "end": {"u": b[0], "v": b[1]}}}}}),
            );
            row["roles"] = json!([{"of": TEXT, "role": {"kind": "native",
                "value": format!("test:text_outline:{ring}:{step}")}}]);
            entities.push(row);
        }
    }
    entities
}

#[test]
fn letters_the_source_draws_replace_the_text_loop_by_loop() {
    let complete = design(drawn());
    assert!(text_rows(&complete).is_empty());
    assert!(matches!(
        Sketches::new(&complete).texts(&sketch_id(1))[0].1,
        Fate::Drawn
    ));
    assert_eq!(whole(&complete).unwrap(), whole_sketch(1));
    let (row, rows, _) = Sketches::new(&complete).build(&sketch_id(1)).unwrap();
    assert_eq!(rows.len(), 9);
    assert_eq!(row["letter_loops"], true);
    let loops = row["profiles"].as_array().unwrap();
    assert_eq!(loops.len(), 2);
    assert_eq!(loops[1][3]["entity"], "test:design:sketch-entity#1-3");

    // A curve that is missing in the middle of a loop, or another curve beside the letters.
    let mut gap = drawn();
    gap.remove(4);
    let mut beside = drawn();
    beside.extend(square_sketch(1, 1).1);
    for entities in [gap, beside] {
        let design = design(entities);
        assert!(whole(&design).unwrap_err().contains("drawn letters"));
        let (row, _, _) = Sketches::new(&design).build(&sketch_id(1)).unwrap();
        assert!(row.get("letter_loops").is_none());
    }
}

/// The history of one extrude of the first sketch, holding `entities`.
fn history(entities: Vec<Value>) -> (usize, Value, Report) {
    let (sketch, _) = square_sketch(1, 1);
    let ir = design_only(
        vec![feature(
            1,
            "Raised",
            extrude(1, Some(blind(2.0)), new_body()),
        )],
        vec![(sketch, entities)],
        None,
    );
    let mut report = Report::default();
    let (_, written) = super::super::super::project(&ir, &mut report).unwrap();
    let wire = crate::ir_wire::to_value(&ir).unwrap();
    (written.unprojected, wire["model"].clone(), report)
}

#[test]
fn a_history_keeps_an_extruded_text_and_stops_at_one_without_a_font() {
    let (unprojected, model, report) = history(stated(full()));
    assert_eq!(unprojected, 0, "{:?}", report.losses());
    let texts = model["sketch_entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["geometry"]["kind"] == "text")
        .count();
    assert_eq!(texts, 1);

    let mut content = full();
    content.as_object_mut().unwrap().remove("font");
    let (unprojected, _, report) = history(stated(content));
    assert_eq!(unprojected, 1);
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.severity == Severity::Degraded
            && loss
                .detail
                .contains("states no font, so its letters are left out")));

    // A sketch without a text says nothing about one.
    let (unprojected, _, report) = history(square_sketch(1, 1).1);
    assert_eq!(unprojected, 0);
    assert!(report
        .losses()
        .iter()
        .all(|loss| !loss.detail.contains("text")));
}

/// A text the reader names only in its own form.
fn unread(form: &str) -> Value {
    entity(
        TEXT,
        json!({"kind": "defined", "value": {"form": {"kind": "native", "value": form}}}),
    )
}

/// The curves of the square and `extra`.
fn beside_square(extra: Vec<Value>) -> Vec<Value> {
    let (_, mut entities) = square_sketch(1, 1);
    entities.extend(extra);
    entities
}

fn helper(mut entity: Value) -> Value {
    entity["construction"] = json!(true);
    entity
}

/// What one pick of the first sketch's square outline names.
fn square_region() -> Value {
    let boundary: Vec<Value> = square_sketch(1, 1)
        .1
        .iter()
        .map(|edge| json!({"entity": edge["id"], "reversed": false}))
        .collect();
    json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [{"target":
        {"kind": "sketch_region", "value": {"sketch": sketch_id(1),
            "region": {"outer": boundary, "holes": []}}}}]}})
}

const UNREAD: [&str; 3] = [
    "f3d:text",
    "onshape:Onshape the sketch text is blank",
    "onshape:Onshape the sketch font is blank",
];

#[test]
fn a_text_in_a_readers_own_form_is_the_reason_with_or_without_other_curves() {
    for form in UNREAD {
        for entities in [vec![unread(form)], beside_square(vec![unread(form)])] {
            let design = design(entities.clone());
            assert_eq!(left_out(&design), "is not read completely", "{form}");
            let (unprojected, _, report) = history(entities);
            assert_eq!(unprojected, 1, "{form}");
            assert!(
                report
                    .losses()
                    .iter()
                    .all(|loss| !loss.detail.contains("no solved geometry")),
                "{form}: {:?}",
                report.losses()
            );
        }
    }
    // Another form of the same reader is no text.
    assert!(!is_text(&unread(
        "onshape:Onshape the sketch entity is blank"
    )));
    assert!(!is_text(&unread("f3d:text_outline")));
}

#[test]
fn a_construction_text_or_a_region_beside_a_text_stops_nothing() {
    for form in UNREAD {
        let guide = design(beside_square(vec![helper(unread(form))]));
        assert_eq!(
            whole(&guide).unwrap(),
            whole(&design(beside_square(vec![]))).unwrap(),
            "{form}"
        );
        let (unprojected, _, report) = history(beside_square(vec![helper(unread(form))]));
        assert_eq!(unprojected, 0, "{form}: {:?}", report.losses());

        let beside = design(beside_square(vec![unread(form)]));
        let pick = square_region();
        assert!(
            Sketches::new(&beside)
                .profile_selection(&pick, &sketch_id(1))
                .is_ok(),
            "{form}"
        );
    }
}

#[test]
fn a_coil_names_the_text_outside_its_picked_loop() {
    let loops =
        [square_region()["picks"]["value"][0]["target"]["value"]["region"]["outer"].clone()];
    for text in [unread("f3d:text"), stated(full()).remove(0)] {
        let design = design(beside_square(vec![text]));
        let reason = Sketches::new(&design)
            .require_no_other_curve(&sketch_id(1), &loops)
            .unwrap_err();
        assert!(
            reason.contains(&format!("the sketch text {TEXT}")),
            "{reason}"
        );
    }
}

#[test]
fn a_native_pick_names_the_text_that_it_could_mean() {
    let sketches_of = |form: &str| design(beside_square(vec![unread(form)]));
    for form in UNREAD {
        let design = sketches_of(form);
        let sketches = Sketches::new(&design);
        let reason = sketches.beside_letters(&sketch_id(1), "it picks a part");
        assert!(reason.starts_with("it picks a part; "), "{reason}");
        assert!(reason.contains(TEXT), "{reason}");
    }
    let plain = design(beside_square(vec![]));
    assert_eq!(
        Sketches::new(&plain).beside_letters(&sketch_id(1), "it picks a part"),
        "it picks a part"
    );
}

#[test]
fn a_history_says_that_a_kept_sweep_leaves_the_text_out() {
    let step = |n: u32, name: &str, operation: Value| {
        let mut row = feature(n, name, operation);
        row["suppressed"] = literal(false);
        row
    };
    let sketch = |n: u32| json!({"kind": "sketch", "value": sketch_id(n)});
    // The path is one line beside a text the reader did not read.
    let mut path = square_sketch(1, 4);
    path.1.truncate(1);
    path.1.push(unread("f3d:text"));
    let sweep = json!({"kind": "sweep", "value": {"section": section(2), "path": whole_sketch(1),
        "controls": {}, "guides": [], "limits": {}, "output": solid(),
        "native_options": {}, "source_settings": {}}});
    let ir = design_only(
        vec![
            step(3, "Section", sketch(2)),
            step(4, "Path", sketch(1)),
            step(2, "Swept", sweep),
        ],
        vec![square_sketch(2, 3), path],
        None,
    );
    let mut report = Report::default();
    let (_, written) = super::super::super::project(&ir, &mut report).unwrap();
    assert_eq!(written.unprojected, 0, "{:?}", report.losses());
    let expected = format!("the sketch text {TEXT} is left out of this step");
    assert!(
        report
            .losses()
            .iter()
            .any(|loss| loss.severity == Severity::Degraded && loss.detail.contains(&expected)),
        "{:?}",
        report.losses()
    );
}

/// A step after three sketches: the first holds `curves`, the others are plain squares.
fn steps(kind: &str, curves: Vec<Value>) -> Value {
    use super::super::super::tests::feature_id;
    let (first, _) = square_sketch(1, 1);
    let (second, mut entities) = square_sketch(2, 2);
    let (third, more) = square_sketch(3, 3);
    entities.extend(more);
    entities.extend(curves);
    let members: Vec<Value> = (1..=4)
        .map(|n| json!({"kind": "feature", "value": feature_id(n)}))
        .collect();
    let sketch_step = |n: u32| {
        json!({"id": feature_id(n), "definition": {"operation":
            {"kind": "sketch", "value": sketch_id(n)}}})
    };
    json!({"scopes": [{"definition": "part", "roots": ["root"]}],
        "containers": [{"kind": "ordered", "value": {"id": "root", "kind": "timeline",
            "members": members}}],
        "features": [sketch_step(1), sketch_step(2), sketch_step(3),
            {"id": feature_id(4), "definition": {"operation": {"kind": kind, "value": {}}}}],
        "sketches": [first, second, third], "sketch_entities": entities})
}

fn section(n: u32) -> Value {
    let mut section = whole_sketch(n);
    section["kind"] = json!("profile");
    section
}

fn solid() -> Value {
    json!({"body": {"kind": "solid"}, "boolean": {"kind": "new_body"}})
}

/// What a step that uses the whole first sketch becomes, with `curves` in that sketch, and what
/// it says it left out.
fn used_with(step: &str, curves: Vec<Value>) -> Result<(Value, Vec<String>), String> {
    use super::super::super::{helix, loft, parameters::Binder, sweep, tests::feature_id, Plan};
    let design = steps(step, curves);
    let plan = Plan::new(&design).unwrap();
    let sketches = Sketches::new(&design);
    let binder = Binder::new(&design);
    let id = feature_id(4);
    let projected = match step {
        "loft" | "loft_guide" => {
            let (first, guides) = if step == "loft" {
                (1, json!([]))
            } else {
                (3, json!([{"path": whole_sketch(1)}]))
            };
            let operation = json!({"sections": [{"form": section(2)}, {"form": section(first)}],
                "cross": [], "guides": guides, "shape": {}, "output": solid(),
                "native_options": {}, "source_settings": {}});
            loft::project(&operation, &id, &plan, &sketches, &binder)
        }
        "sweep" | "sweep_guide" => {
            let (path, guides) = if step == "sweep" {
                (1, json!([]))
            } else {
                (3, json!([{"path": whole_sketch(1)}]))
            };
            let operation = json!({"section": section(2), "path": whole_sketch(path),
                "controls": {}, "guides": guides, "limits": {}, "output": solid(),
                "native_options": {}, "source_settings": {}});
            sweep::project(&operation, &id, &plan, &sketches, &binder)
        }
        _ => {
            let operation = json!({"section": section(1),
                "helix": {"placement": {"inputs": [], "after": [], "resolved_in": {},
                    "resolved": {"origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                        "x_axis": {"x": 1.0, "y": 0.0, "z": 0.0},
                        "y_axis": {"x": 0.0, "y": 1.0, "z": 0.0},
                        "z_axis": {"x": 0.0, "y": 0.0, "z": 1.0}}},
                    "shape": {"kind": "helix", "value": {"law": {"kind": "pitch_height",
                        "value": {"pitch": literal(5.0), "height": literal(20.0)}}}},
                    "hand": literal("right")},
                "output": solid(), "native_options": {}, "source_settings": {}});
            helix::project(&operation, &id, &plan, &sketches, &binder)
        }
    };
    let notes = sketches.take_text_notes().into_iter().collect();
    projected.map(|(row, _)| (row, notes))
}

fn fontless() -> Vec<Value> {
    let mut content = full();
    content.as_object_mut().unwrap().remove("font");
    stated(content)
}

/// The texts that are not written, each with why.
fn unwritten() -> [(Vec<Value>, &'static str); 2] {
    [
        (vec![unread("f3d:text")], "is not read completely"),
        (fontless(), "states no font"),
    ]
}

/// The first `count` sides of the square, and `text`.
fn sides(count: usize, text: Vec<Value>) -> Vec<Value> {
    let mut curves = square_sketch(1, 1).1;
    curves.truncate(count);
    curves.extend(text);
    curves
}

#[test]
fn a_loft_and_a_sweep_stop_where_the_other_curves_are_not_one_path() {
    for step in ["loft", "sweep", "sweep_guide", "loft_guide"] {
        // The sections of a loft are profiles. A path or a rail takes one curve, not four.
        let plain = used_with(step, sides(4, vec![]));
        for (text, why) in unwritten() {
            let reason = used_with(step, sides(4, text)).unwrap_err();
            assert!(
                reason.contains(TEXT) && reason.contains(why),
                "{step}: {reason}"
            );
        }
        let reason = used_with(step, sides(4, stated(full()))).unwrap_err();
        assert!(reason.contains("text"), "{step}: {reason}");
        // Construction text is not used, so nothing changes.
        let helped = used_with(step, sides(4, vec![helper(unread("f3d:text"))]));
        assert_eq!(helped, plain, "{step}");
    }
}

#[test]
fn a_path_or_a_guide_keeps_its_one_curve_beside_a_text() {
    let line = "test:design:sketch-entity#10";
    for (step, at) in [
        ("sweep", "/value/path"),
        ("sweep_guide", "/value/guide_rail/path"),
        ("loft_guide", "/value/guidance/value/0"),
    ] {
        let (plain, notes) = used_with(step, sides(1, vec![])).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        for (text, _) in unwritten() {
            let (row, notes) = used_with(step, sides(1, text)).unwrap();
            assert_eq!(row, plain, "{step}");
            assert!(notes.len() == 1 && notes[0].contains(TEXT), "{notes:?}");
        }
        // A written text has a row in the sketch, so the step names its curve.
        let (row, notes) = used_with(step, sides(1, stated(full()))).unwrap();
        assert_eq!(
            row.pointer(at).unwrap(),
            &json!({"kind": "sketch_curves", "value": {"sketch": sketch_id(1), "curves": [line]}}),
            "{step}"
        );
        assert!(notes.len() == 1 && notes[0].contains(TEXT), "{notes:?}");
        // Two lines do not say their order.
        let reason = used_with(step, sides(2, vec![unread("f3d:text")])).unwrap_err();
        assert!(reason.contains(TEXT), "{step}: {reason}");
        // A curve that is not solved could be part of the path.
        let mut lost = unread("test:curve");
        lost["id"] = json!("test:design:sketch-entity#lost");
        let reason = used_with(step, sides(1, vec![unread("f3d:text"), lost])).unwrap_err();
        assert!(reason.contains(TEXT), "{step}: {reason}");
    }
}

#[test]
fn a_helical_sweep_never_uses_the_loop_without_the_text() {
    // Its sketch is a cross-section, so letters inside the loop could be holes in it.
    let (plain, _) = used_with("helical_sweep", sides(4, vec![])).unwrap();
    for (text, why) in unwritten() {
        let reason = used_with("helical_sweep", sides(4, text)).unwrap_err();
        assert!(reason.contains(TEXT) && reason.contains(why), "{reason}");
    }
    let reason = used_with("helical_sweep", sides(4, stated(full()))).unwrap_err();
    assert!(reason.contains("text"), "{reason}");
    // Construction text is not used, so nothing changes.
    let helped = used_with("helical_sweep", sides(4, vec![helper(unread("f3d:text"))]));
    assert_eq!(helped.unwrap(), (plain, Vec::new()));
}

#[test]
fn two_unsettled_picks_beside_a_left_out_text_are_refused() {
    use super::super::super::{ops, parameters::Binder, tests::feature_id, Plan};
    // Two squares apart from each other, and two picks that the file names only by its own ids.
    let mut far = square_sketch(1, 1).1;
    for (k, edge) in far.iter_mut().enumerate() {
        edge["id"] = json!(format!("test:design:sketch-entity#far{k}"));
        for end in ["start", "end"] {
            let u = &mut edge["definition"]["value"]["value"][end]["u"];
            *u = json!(u.as_f64().unwrap() + 20.0);
        }
    }
    let pick = |name: &str| {
        let native = json!({"codec": "test", "value": {"kind": "text", "value": name}});
        json!({"target": {"kind": "native", "value":
            {"within": {"kind": "sketch", "value": sketch_id(1)}}}, "native": native})
    };
    let run = |text: Vec<Value>| {
        let mut curves = sides(4, text);
        curves.extend(far.clone());
        let design = steps("extrude", curves);
        let mut operation = extrude(1, Some(blind(2.0)), new_body());
        operation["value"]["profile"] = json!({"at": {"kind": "input"},
            "picks": {"kind": "named", "value": [pick("a"), pick("b")]}});
        ops::project(
            &operation,
            &feature_id(4),
            &Plan::new(&design).unwrap(),
            &Sketches::new(&design),
            &Binder::new(&design),
        )
    };
    let reason = run(vec![unread("f3d:text")]).unwrap_err();
    assert!(
        reason.contains(TEXT) && reason.contains("could be the letters"),
        "{reason}"
    );
    if let Err(reason) = run(vec![helper(unread("f3d:text"))]) {
        assert!(!reason.contains("could be the letters"), "{reason}");
    }
}
