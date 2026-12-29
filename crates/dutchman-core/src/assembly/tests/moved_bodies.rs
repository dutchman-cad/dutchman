//! A body built in one component and then moved or copied into another.
use super::*;
use crate::design_history::moved_body::{moved, CODE_WITHOUT_STEPS};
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
        let mut records = serde_json::to_value(cadmpeg_ir::brep::Topology::default()).unwrap();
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

/// The slice of the component `definition`, which holds `body`.
fn part(model: &Model, definition: &str, body: &str) -> Model {
    let mut document = placed_document(model);
    for row in document["model"]["features"].as_array_mut().unwrap() {
        let brought = row["id"] == design::feature_id(3);
        row["product_definition"] = json!(if brought { BLOCK } else { OTHER });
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
    assert!(declined.is_empty(), "{declined:?}");
    drop(declined);
    part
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
fn a_body_moved_into_a_component_that_stands_elsewhere_stays_a_solid() {
    let mut shifted = IDENTITY;
    shifted[1][3] = -40.0;
    for transform in [TURNED_FRAME, shifted] {
        let why = refusal(Case { transform, ..MOVED });
        assert_eq!(
            why,
            "the body was moved into a component that stands elsewhere"
        );
    }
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
    let turned = design_with(Case {
        transform: TURNED_FRAME,
        ..MOVED
    });
    for (model, why) in [
        (turned, "stands elsewhere"),
        (design_with(MOVED), "could not be rebuilt there"),
    ] {
        for step in unclaimed(&model, &[1, 2]) {
            assert!(step.needed);
            assert!(step.reason.contains("moved into another component"));
            assert!(step.reason.contains(why), "{}", step.reason);
        }
    }
}
