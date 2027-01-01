//! A body built in one component and then moved or copied into another.
use super::*;
use crate::design_history::moved_body::{moved, withdraw_followed, CODE_WITHOUT_STEPS};
use crate::design_history::tests as design;

const BLOCK: &str = "f3d:model:component#block";
const OTHER: &str = "f3d:model:component#other";
/// The body as it is before the move.
const BEFORE: &str = "synthetic:step:body#before";
/// The body Block ends with, and the one Other ends with.
const PASTED: &str = "synthetic:cube:body#0";
const STAYS: &str = "synthetic:copy:body#copy";

/// `Other` builds a body with the steps 1 and 2, and step 3 brings it into `Block`.
#[derive(Clone, Copy)]
struct Case {
    source: &'static str,
    transform: Placement3x4,
    /// Whether the source body is still there after step 3, beside the new one.
    copied: bool,
    /// Whether the file shows which body step 3 took.
    resolved: bool,
    /// Whether step 2 changes the body that stays in Other as well.
    shared_step: bool,
}

const MOVED: Case = Case {
    source: BEFORE,
    transform: IDENTITY,
    copied: false,
    resolved: true,
    shared_step: false,
};

fn design_with(case: Case) -> Model {
    let mut pick = body_pick(case.source);
    if !case.resolved {
        pick["picks"]["value"][0]
            .as_object_mut()
            .unwrap()
            .remove("resolved");
    }
    let paste = json!({"kind": "stored", "value": {"bodies": [PASTED], "tessellations": [],
        "origin": {"kind": "linked", "transform": case.transform,
            "document": {"definition": OTHER}, "source": pick},
        "native_options": {}, "source_settings": {}}});
    let model = component_histories(
        design::scopes(
            vec![
                design::feature(
                    1,
                    "Plate",
                    design::extrude(1, Some(design::blind(5.0)), design::new_body()),
                ),
                design::feature(
                    2,
                    "Pocket",
                    design::extrude(2, Some(design::blind(2.0)), design::cut()),
                ),
                design::feature(3, "Brought in", paste),
            ],
            vec![design::square_sketch(1, 1), design::square_sketch(2, 2)],
            &[],
        ),
        "other",
        true,
        0,
    );
    let mut wire = crate::ir_wire::to_value(&model.ir).unwrap();
    for feature in wire["design"]["features"].as_array_mut().unwrap() {
        let brought = feature["id"] == design::feature_id(3);
        feature["component"] = json!(if brought { BLOCK } else { OTHER });
    }
    let bodies = wire["geometry"]["bodies"].as_array().unwrap().clone();
    let body = |id: &str| bodies.iter().find(|row| row["id"] == id).unwrap().clone();
    let named = |mut row: Value, id: &str, name: &str| {
        row["id"] = json!(id);
        row["name"] = json!(name);
        row
    };
    let scope = wire["design"]["scopes"][0]["definition"].clone();
    let state = |n: u32, base: Value, bodies: Value, removed: Value| {
        let mut records = serde_json::to_value(cadmpeg_ir::document::Topology::default()).unwrap();
        records["bodies"] = bodies;
        json!({"id": format!("test:design:evaluation#{n}"), "scope": scope, "status": "current",
            "of": {"kind": "state", "value": {"kind": "after",
                "value": {"kind": "feature", "value": design::feature_id(n)}}},
            "content": {"base": base, "delta": {"records": records, "removed": removed,
                "names": [], "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}})
    };
    let after =
        |n: u32| json!({"kind": "evaluation", "value": format!("test:design:evaluation#{n}")});
    let mut second = vec![named(body(PASTED), case.source, "With a pocket")];
    if case.shared_step {
        second.push(named(body(STAYS), STAYS, "Cut too"));
    }
    let gone = if case.copied || case.source == PASTED {
        json!([])
    } else {
        json!([{"kind": "body", "value": case.source}])
    };
    wire["design"]["evaluations"] = json!([
        state(
            1,
            json!({"kind": "empty"}),
            json!([named(body(PASTED), case.source, "Plate")]),
            json!([])
        ),
        state(2, after(1), json!(second), json!([])),
        state(3, after(2), json!([body(PASTED)]), gone),
    ]);
    let mut model = model;
    *model.ir = crate::test_products::read(&wire);
    model
}

/// The slice of the component `definition`, which holds `body`. Every step can be placed.
fn part(model: &Model, definition: &str, body: &str) -> Model {
    let (part, declined) = sliced(model, definition, body);
    assert!(declined.is_empty(), "{declined:?}");
    part
}

/// The slice of the component `definition`, which holds `body`, and the steps left out of it.
fn sliced(model: &Model, definition: &str, body: &str) -> (Model, Vec<String>) {
    let (part, steps, _) = sliced_with_notes(model, definition, body);
    (part, steps)
}

/// The same, and the notes on steps whose place isn't certain.
fn sliced_with_notes(
    model: &Model,
    definition: &str,
    body: &str,
) -> (Model, Vec<String>, Vec<String>) {
    let mut document = placed_document(model);
    for row in document["model"]["features"].as_array_mut().unwrap() {
        // A sketch that a step owns has a row of its own, with an id made from the step's.
        let id = row["id"].as_str().unwrap();
        let step = id.split("/sketch/").next().unwrap();
        let owner = model
            .ir
            .design
            .features
            .iter()
            .find(|feature| feature.id.as_str() == step)
            .and_then(|feature| feature.component.as_ref())
            .map(|component| component.as_str().to_owned());
        row["product_definition"] = json!(owner.unwrap());
    }
    let slices = slicing::Index::value(&document).unwrap();
    let part = slice(
        model,
        &slices,
        &[body],
        HistoryOwner::Definition(definition),
        "Part".to_owned(),
        true,
    )
    .unwrap();
    let declined = slices.declined.lock().unwrap();
    let steps = declined.iter().map(|(_, step, _)| step.clone()).collect();
    drop(declined);
    let unsure = slices.unsure.lock().unwrap();
    let notes = unsure.iter().map(|(_, note)| note.clone()).collect();
    drop(unsure);
    (part, steps, notes)
}

/// `model` with a step 4 of `component` after the move, drawn with the sketch of step 1. The
/// state stored after it states `changed` anew; without any, no state shows what it changes.
fn with_a_later_step(model: &Model, component: &str, changed: &[&str]) -> Model {
    let mut wire = crate::ir_wire::to_value(&model.ir).unwrap();
    let mut step = design::feature(
        4,
        "Later",
        design::extrude(1, Some(design::blind(1.0)), design::cut()),
    );
    step["component"] = json!(component);
    wire["design"]["features"]
        .as_array_mut()
        .unwrap()
        .push(step);
    wire["design"]["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind": "feature", "value": design::feature_id(4)}));
    if !changed.is_empty() {
        let template = wire["geometry"]["bodies"][0].clone();
        let bodies: Vec<Value> = changed
            .iter()
            .map(|id| {
                let mut body = template.clone();
                body["id"] = json!(id);
                body["name"] = json!("Changed later");
                body
            })
            .collect();
        let states = wire["design"]["evaluations"].as_array_mut().unwrap();
        let mut state = states[2].clone();
        state["content"]["base"] = json!({"kind": "evaluation", "value": state["id"]});
        state["id"] = json!("test:design:evaluation#4");
        state["of"]["value"]["value"]["value"] = json!(design::feature_id(4));
        state["content"]["delta"]["records"]["bodies"] = json!(bodies);
        state["content"]["delta"]["removed"] = json!([]);
        states.push(state);
    }
    let mut later = model.clone();
    *later.ir = crate::test_products::read(&wire);
    later
}

/// `model` with step 2, the pocket, in `component`.
fn pocket_of(model: &Model, component: &str) -> Model {
    let mut wire = crate::ir_wire::to_value(&model.ir).unwrap();
    for row in wire["design"]["features"].as_array_mut().unwrap() {
        if row["id"] == design::feature_id(2) {
            row["component"] = json!(component);
        }
    }
    let definitions = wire["model"]["product_definitions"].as_array_mut().unwrap();
    if !definitions.iter().any(|row| row["id"] == component) {
        definitions
            .push(json!({"id": component, "kind": "part", "bodies": [], "bom_properties": {}}));
    }
    let mut other = model.clone();
    *other.ir = crate::test_products::read(&wire);
    other
}

fn moves(model: &Model) -> crate::assembly::moved_bodies::Moves {
    stored_states::Index::new(&model.ir).unwrap().moves
}

fn refusal(case: Case) -> String {
    let model = design_with(case);
    let found = moves(&model);
    assert!(found.found.is_empty(), "{:?}", found.found);
    let why = found.refused[&design::feature_id(3)];
    // The part keeps the solid, no step joins it, and the report says why.
    let block = part(&model, BLOCK, PASTED);
    assert!(!block
        .configuration_geometry
        .contains_key(crate::WITH_VISITING_STEPS));
    let message = message(&block);
    assert!(message.contains(why), "{message}");
    // The steps stay where they were.
    let other = design_feature_ids(&part(&model, OTHER, STAYS).ir);
    for n in [1, 2] {
        assert!(other.contains(&design::feature_id(n)), "{other:?}");
    }
    why.to_owned()
}

/// What the report says of the step that brings the body in.
fn message(part: &Model) -> String {
    let mut report = Report::default();
    crate::design_history::project(&part.ir, &mut report).unwrap();
    let found: Vec<_> = report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some(CODE_WITHOUT_STEPS))
        .map(|loss| loss.detail.clone())
        .collect();
    let [only] = found.as_slice() else {
        panic!("{:?}", report.losses());
    };
    only.clone()
}

fn bodies_of(ir: &cadmpeg_ir::CadIr, step: u32) -> Value {
    let id = design::feature_id(step);
    let step = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == id)
        .unwrap();
    serde_json::to_value(&step.definition).unwrap()["operation"]["value"]["bodies"].clone()
}

#[test]
fn the_steps_before_a_move_go_with_the_body() {
    // The source can keep the body's identity or give it a new one.
    for source in [BEFORE, PASTED] {
        let model = design_with(Case { source, ..MOVED });
        let block = part(&model, BLOCK, PASTED);
        // The part's own history stays as it was: the body as it is stored.
        let own = design_feature_ids(&block.ir);
        assert!(!own.contains(&design::feature_id(1)), "{own:?}");
        assert_eq!(bodies_of(&block.ir, 3), json!([PASTED]));
        let with = block
            .configuration_geometry
            .get(crate::WITH_VISITING_STEPS)
            .unwrap();
        let wire = crate::ir_wire::to_value(with).unwrap();
        let order: Vec<&str> = wire["design"]["containers"][0]["value"]["members"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|member| member["value"].as_str())
            .collect();
        let at = |n: u32| {
            let id = design::feature_id(n);
            order.iter().position(|member| *member == id).unwrap()
        };
        assert!(at(1) < at(2) && at(2) < at(3), "{order:?}");
        for feature in &with.design.features {
            let component = feature.component.as_ref().map(|id| id.as_str());
            assert_eq!(component, Some(BLOCK), "{}", feature.id.as_str());
        }
        // The move adds no second solid.
        assert_eq!(bodies_of(with, 3), json!([]));
        let taken = with.design.features.iter().find_map(moved).unwrap();
        assert!(taken.from.contains(source) && taken.to.contains(PASTED));
        // The component the body came from doesn't build it any more, nor hold what it was drawn
        // with.
        let other = part(&model, OTHER, STAYS);
        let ids = design_feature_ids(&other.ir);
        for n in [1, 2] {
            assert!(!ids.contains(&design::feature_id(n)), "{ids:?}");
        }
        assert!(other.ir.design.sketches.is_empty());
    }
}

#[test]
fn a_followed_move_reports_no_missing_steps() {
    let model = design_with(MOVED);
    let block = part(&model, BLOCK, PASTED);
    let with = &block.configuration_geometry[crate::WITH_VISITING_STEPS];
    let mut report = Report::default();
    crate::design_history::project(with, &mut report).unwrap();
    assert!(!report.losses().iter().any(|loss| {
        matches!(
            loss.code.as_deref(),
            Some(CODE_WITHOUT_STEPS | crate::design_history::CODE_LINK_SEVERED)
        )
    }));
}

#[test]
fn a_followed_move_takes_back_what_the_whole_design_said_of_it() {
    let model = design_with(MOVED);
    let mut report = Report::default();
    crate::design_history::project(&model.ir, &mut report).unwrap();
    let said = |report: &Report| {
        let losses = report.losses().iter();
        losses
            .filter(|loss| loss.code.as_deref() == Some(CODE_WITHOUT_STEPS))
            .count()
    };
    assert_eq!(said(&report), 1);
    let block = part(&model, BLOCK, PASTED);
    let mut settled = std::collections::BTreeSet::new();
    // The part as it is without the steps holds the solid, so the note stays.
    withdraw_followed(&block.ir, &mut settled, &mut report);
    assert_eq!(said(&report), 1);
    let with = &block.configuration_geometry[crate::WITH_VISITING_STEPS];
    withdraw_followed(with, &mut settled, &mut report);
    assert_eq!(said(&report), 0);
    // A second part of the same move takes back nothing more.
    crate::design_history::project(&model.ir, &mut report).unwrap();
    withdraw_followed(with, &mut settled, &mut report);
    assert_eq!(said(&report), 1);
}

#[test]
fn the_steps_go_along_into_a_component_that_stands_elsewhere() {
    let mut shifted = IDENTITY;
    shifted[1][3] = -40.0;
    for (transform, origin, x_axis) in [
        (TURNED_FRAME, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        (shifted, [0.0, -40.0, 0.0], [1.0, 0.0, 0.0]),
    ] {
        let model = design_with(Case { transform, ..MOVED });
        let block = part(&model, BLOCK, PASTED);
        let with = &block.configuration_geometry[crate::WITH_VISITING_STEPS];
        assert_eq!(bodies_of(with, 3), json!([]));
        for n in [1, 2] {
            let plane = sketch_plane(with, n);
            for (at, key) in ["x", "y", "z"].into_iter().enumerate() {
                assert!(near_mm(&plane["origin"][key], origin[at]), "{plane}");
                assert!(near_mm(&plane["x_axis"][key], x_axis[at]), "{plane}");
            }
        }
        // Before the move the body is stored in the coordinates of the other component.
        let states: Vec<&str> = with
            .design
            .evaluations
            .iter()
            .map(|state| state.id.as_str())
            .collect();
        assert_eq!(states, ["test:design:evaluation#3"]);
    }
    // Where both stand at one place, those states are the part's too.
    let block = part(&design_with(MOVED), BLOCK, PASTED);
    let with = &block.configuration_geometry[crate::WITH_VISITING_STEPS];
    assert_eq!(with.design.evaluations.len(), 3);
}

#[test]
fn a_moved_bodys_sketch_is_certain_though_a_later_step_can_move_the_components() {
    let model = design_with(MOVED);
    let mut wire = crate::ir_wire::to_value(&model.ir).unwrap();
    let mut position = design::feature(4, "Position", design::native("f3d:Position"));
    position["component"] = json!(BLOCK);
    wire["design"]["features"]
        .as_array_mut()
        .unwrap()
        .push(position);
    wire["design"]["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind": "feature", "value": design::feature_id(4)}));
    let mut later = model.clone();
    *later.ir = crate::test_products::read(&wire);
    let (block, _, notes) = sliced_with_notes(&later, BLOCK, PASTED);
    let with = &block.configuration_geometry[crate::WITH_VISITING_STEPS];
    assert_eq!(bodies_of(with, 3), json!([]));
    // The move states where the sketches go, not the places the components have now.
    assert!(
        !notes
            .iter()
            .any(|note| note.contains("uses a sketch of another component")),
        "{notes:?}"
    );
}

#[test]
fn a_step_that_cannot_be_carried_elsewhere_keeps_the_solid() {
    const ELSEWHERE: &str = "the body was moved into a component that stands elsewhere, and a step before the move can't be carried there yet";
    let paste = design::feature_id(3);
    let turned = design_with(Case {
        transform: TURNED_FRAME,
        ..MOVED
    });
    // A step whose recipe is not read can state a place that nothing would move.
    let mut wire = crate::ir_wire::to_value(&turned.ir).unwrap();
    for row in wire["design"]["features"].as_array_mut().unwrap() {
        if row["id"] == design::feature_id(2) {
            row["definition"] = json!({"operation": design::native("test:Shape")});
        }
    }
    let mut unread = turned.clone();
    *unread.ir = crate::test_products::read(&wire);
    assert_eq!(moves(&unread).refused[&paste], ELSEWHERE);
    // The map is stated for the component the body came from, not for a further one.
    let further = pocket_of(&turned, "f3d:model:component#third");
    assert_eq!(moves(&further).refused[&paste], ELSEWHERE);
}

#[test]
fn a_mirrored_body_stays_a_solid() {
    let mirrored = Case {
        transform: crate::placement::MIRROR_X,
        ..MOVED
    };
    assert_eq!(refusal(mirrored), "the move scaled or mirrored the body");
}

/// A quarter turn about z.
const TURNED_FRAME: Placement3x4 = [
    [0.0, -1.0, 0.0, 0.0],
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

#[test]
fn a_copied_body_leaves_the_steps_with_the_original() {
    let model = design_with(Case {
        source: STAYS,
        copied: true,
        ..MOVED
    });
    let found = moves(&model);
    assert!(found.found.is_empty() && found.refused.is_empty() && found.steps.is_empty());
    let block = part(&model, BLOCK, PASTED);
    assert!(block.configuration_geometry.is_empty());
    assert_eq!(bodies_of(&block.ir, 3), json!([PASTED]));
    let other = design_feature_ids(&part(&model, OTHER, STAYS).ir);
    for n in [1, 2] {
        assert!(other.contains(&design::feature_id(n)), "{other:?}");
    }
    assert!(message(&block).contains("moved or copied"));
}

#[test]
fn a_move_that_cannot_be_followed_says_why() {
    let unresolved = Case {
        resolved: false,
        ..MOVED
    };
    assert_eq!(
        refusal(unresolved),
        "the file doesn't show which body was moved"
    );
    let shared = Case {
        shared_step: true,
        ..MOVED
    };
    assert_eq!(
        refusal(shared),
        "a step before the move also changes a body that was not moved"
    );
}

#[test]
fn a_body_moved_twice_or_held_twice_stays_a_solid() {
    let model = design_with(MOVED);
    let mut wire = crate::ir_wire::to_value(&model.ir).unwrap();
    // Another component holds the moved body too.
    for row in wire["model"]["product_definitions"].as_array_mut().unwrap() {
        if row["id"] == OTHER {
            row["bodies"] = json!([STAYS, PASTED]);
        }
    }
    let mut held_twice = model.clone();
    *held_twice.ir = crate::ir_wire::from_value(wire).unwrap();
    assert_eq!(
        moves(&held_twice).refused[&design::feature_id(3)],
        "the moved body is in several parts"
    );
    // A second step takes the same body again.
    let mut wire = crate::ir_wire::to_value(&model.ir).unwrap();
    let features = wire["design"]["features"].as_array_mut().unwrap();
    let mut again = features
        .iter()
        .find(|row| row["id"] == design::feature_id(3))
        .unwrap()
        .clone();
    again["id"] = json!(design::feature_id(4));
    again["definition"]["operation"]["value"]["bodies"] = json!([STAYS]);
    features.push(again);
    wire["design"]["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind": "feature", "value": design::feature_id(4)}));
    let mut twice = model.clone();
    *twice.ir = crate::ir_wire::from_value(wire).unwrap();
    assert_eq!(
        moves(&twice).refused[&design::feature_id(3)],
        "the body was moved or copied more than once"
    );
}

#[test]
fn a_step_that_no_part_holds_says_its_body_was_moved() {
    let mirrored = design_with(Case {
        transform: crate::placement::MIRROR_X,
        ..MOVED
    });
    for (model, why) in [
        (mirrored, "scaled or mirrored"),
        (design_with(MOVED), "could not be rebuilt there"),
    ] {
        for step in unclaimed(&model, &[1, 2]) {
            assert!(step.needed);
            assert!(step.reason.contains("moved into another component"));
            assert!(step.reason.contains(why), "{}", step.reason);
        }
    }
}

#[test]
fn a_step_of_the_new_component_before_the_move_goes_along() {
    let model = pocket_of(&design_with(MOVED), BLOCK);
    let block = part(&model, BLOCK, PASTED);
    let with = &block.configuration_geometry[crate::WITH_VISITING_STEPS];
    let ids = design_feature_ids(with);
    let at = |n: u32| {
        let id = design::feature_id(n);
        ids.iter().position(|other| *other == id).unwrap()
    };
    assert!(at(1) < at(2) && at(2) < at(3), "{ids:?}");
    assert_eq!(bodies_of(with, 3), json!([]));
}

#[test]
fn a_step_of_a_further_component_without_a_known_place_keeps_the_solid() {
    let model = pocket_of(&design_with(MOVED), "f3d:model:component#third");
    let (block, declined) = sliced(&model, BLOCK, PASTED);
    assert_eq!(declined, [design::feature_id(2)]);
    // All of the steps join the part, or none.
    assert!(block.configuration_geometry.is_empty());
    assert_eq!(bodies_of(&block.ir, 3), json!([PASTED]));
}

#[test]
fn a_later_step_keeps_the_solid_only_when_it_works_outside_the_part() {
    let paste = design::feature_id(3);
    let model = design_with(MOVED);
    let refused = |component: &str, changed: &[&str]| {
        moves(&with_a_later_step(&model, component, changed))
            .refused
            .get(&paste)
            .copied()
    };
    // The part's own later steps are its own, whether or not a state shows what they change.
    assert_eq!(refused(BLOCK, &[PASTED]), None);
    assert_eq!(refused(BLOCK, &[]), None);
    assert_eq!(
        refused(BLOCK, &[PASTED, STAYS]),
        Some("a step after the move changes the body together with a body of another part")
    );
    // Step 4 is drawn with the sketch of step 1, which would go with the body.
    assert_eq!(
        refused(OTHER, &[STAYS]),
        Some("a step that stays behind uses the body or a step that built it")
    );
    assert_eq!(
        refused(OTHER, &[]),
        Some("the stored states don't show what a step that uses the body does to it")
    );
}

#[test]
fn a_later_step_on_the_body_and_another_of_the_same_part_is_no_obstacle() {
    const BESIDE: &str = "synthetic:beside:body#0";
    let mut model = design_with(MOVED);
    let mut wire = crate::ir_wire::to_value(&model.ir).unwrap();
    let mut beside = wire["geometry"]["bodies"][0].clone();
    beside["id"] = json!(BESIDE);
    wire["geometry"]["bodies"]
        .as_array_mut()
        .unwrap()
        .push(beside);
    for row in wire["model"]["product_definitions"].as_array_mut().unwrap() {
        if row["id"] == BLOCK {
            row["bodies"] = json!([PASTED, BESIDE]);
        }
    }
    *model.ir = crate::test_products::read(&wire);
    let found = moves(&with_a_later_step(&model, BLOCK, &[PASTED, BESIDE]));
    assert!(found.refused.is_empty(), "{:?}", found.refused);
    let [only] = found.found.as_slice() else {
        panic!("{:?}", found.found);
    };
    assert_eq!(only.steps, [design::feature_id(1), design::feature_id(2)]);
    assert_eq!((only.part.as_str(), only.home.as_str()), (BLOCK, OTHER));
}
