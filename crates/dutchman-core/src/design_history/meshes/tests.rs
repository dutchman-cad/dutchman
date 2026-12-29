use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::super::states::{Converted, Doubts, StateIndex};
use super::super::stored_profile::tests::{block, together};
use super::super::tests::{
    blind, cut, design_only, extrude, feature, feature_id, native, new_body, square_sketch,
};
use super::super::{project, CODE_MESH_STEP};
use super::refused_in_part;
use crate::{Report, Severity};

const SCOPE: &str = "test:design:product-definition#1";
const SOLID: &str = "synthetic:solid:body#0";

/// The id of step `n`, as the reader of a Fusion design writes it.
fn step(n: u32) -> String {
    feature_id(n).replace("test:", "f3d:")
}

fn picked(record: u32) -> Value {
    json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [
        {"target": {"kind": "native", "value": {}},
         "native": {"codec": "f3d", "value": {"kind": "integers", "value": [record]}}}]}})
}

fn inserted() -> Value {
    native("f3d:Base Mesh Feature")
}

fn on_mesh(kind: &Value) -> Value {
    json!({"kind": "mesh", "value": {"source": picked(7), "kind": kind,
        "native_options": {}, "source_settings": {}}})
}

fn face_groups() -> Value {
    on_mesh(&json!({"kind": "native", "value": "f3d:GenerateFaceGroups"}))
}

fn converted() -> Value {
    on_mesh(&json!({"kind": "convert", "value": {"method": {"kind": "faceted"}}}))
}

/// A move of 3 mm along X whose one pick only the source can read.
fn moved() -> Value {
    let by = json!([
        [1.0, 0.0, 0.0, 3.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0]
    ]);
    json!({"kind": "transform_bodies", "value": {"bodies": picked(9), "mode": {"kind": "move"},
        "transformation": {"steps": [{"kind": "fixed", "value": by}], "resolved": by},
        "native_options": {}, "source_settings": {}}})
}

fn solid() -> Value {
    block("solid", [0.0; 3], [10.0; 3])
}

fn other(x: f64) -> Value {
    block("other", [x, 0.0, 0.0], [x + 10.0, 10.0, 10.0])
}

/// A Fusion design of `operations`, which ends with the bodies `last`. `states` lists the
/// bodies stored after a step.
fn design(operations: Vec<Value>, last: &[Value], states: &[(u32, Vec<Value>)]) -> Value {
    // The one sketch belongs to the extrusion that uses it.
    let drawn = operations.iter().position(|step| step["kind"] == "extrude");
    let sketches = drawn
        .and_then(|at| u32::try_from(at + 1).ok())
        .map(|owner| square_sketch(1, owner))
        .into_iter()
        .collect();
    let features = (1..)
        .zip(operations)
        .map(|(n, operation)| feature(n, &format!("Step {n}"), operation))
        .collect();
    let ir = design_only(features, sketches, None);
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    wire["geometry"] = together(last);
    let bodies: Vec<Value> = last.iter().map(|b| b["bodies"][0]["id"].clone()).collect();
    for row in wire["model"]["product_definitions"].as_array_mut().unwrap() {
        row["bodies"] = json!([]);
        if row["id"] == SCOPE {
            row["bodies"] = json!(bodies);
        }
    }
    wire["design"]["evaluations"] = states
        .iter()
        .map(|(n, bodies)| {
            json!({"id": format!("test:design:evaluation#{n}"), "scope": SCOPE,
                "status": "current", "of": {"kind": "state", "value": {"kind": "after",
                    "value": {"kind": "feature", "value": feature_id(*n)}}},
                "content": {"base": {"kind": "empty"}, "delta": {"records": together(bodies),
                    "removed": [], "names": [], "owners": {}, "members": {},
                    "instance_bodies": [], "poses": []}}})
        })
        .collect();
    let text = wire
        .to_string()
        .replace("test:design:feature#", "f3d:design:feature#");
    serde_json::from_str(&text).unwrap()
}

/// What the reader says of the steps `steps`: that it carried on the state before each.
fn carried(steps: &[u32]) -> Report {
    let steps: Vec<String> = steps.iter().map(|n| step(*n)).collect();
    doubted(
        "f3d/history.state-held",
        &format!(
            "features {} store no history state: the state after each is taken to be the state that each history holds at it",
            steps.join(", ")
        ),
    )
}

fn doubted(code: &str, text: &str) -> Report {
    let mut report = Report::default();
    report.push_coded(
        Severity::Degraded,
        "history",
        code,
        format!("scope {SCOPE}: {text}"),
    );
    report
}

/// The rows of `wire` by step, and the report.
fn rows(wire: &Value, mut report: Report) -> (Vec<Value>, Report) {
    let ir: CadIr = crate::ir_wire::from_str(&wire.to_string()).unwrap();
    let (rows, _) = project(&ir, &mut report).unwrap();
    let mut rows: Vec<Value> = rows["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| !row["id"].as_str().unwrap().contains("/sketch/"))
        .cloned()
        .collect();
    rows.sort_by_key(|row| row["ordinal"].as_u64());
    (rows, report)
}

fn operation(row: &Value) -> &Value {
    &row["definition"]["value"]
}

fn left_out(row: &Value) -> Option<&str> {
    row["source_properties"]["mesh_step"].as_str()
}

fn refusal(row: &Value) -> &str {
    operation(row)["value"]["projection_reason"]
        .as_str()
        .unwrap_or_default()
}

/// A mesh inserted, moved, grouped and converted, then a cut of its solid.
fn whole() -> Value {
    let after = block("solid", [0.0; 3], [10.0, 10.0, 8.0]);
    let mut cutting = extrude(1, Some(blind(2.0)), cut());
    cutting["value"]["output"]["boolean"]["targets"] = json!({"kind": "selected",
        "at": {"kind": "input"}, "picks": {"kind": "named", "value": [
            {"target": {"kind": "native", "value": {}},
             "native": {"codec": "f3d", "value": {"kind": "integers", "value": [5]}},
             "resolved": [{"kind": "body", "value": SOLID}]}]}});
    design(
        vec![inserted(), moved(), face_groups(), converted(), cutting],
        std::slice::from_ref(&after),
        &[
            (1, vec![]),
            (2, vec![]),
            (3, vec![]),
            (4, vec![solid()]),
            (5, vec![after.clone()]),
        ],
    )
}

#[test]
fn a_converted_mesh_is_its_stored_solid_and_the_steps_on_the_mesh_are_left_out() {
    let (rows, report) = rows(&whole(), carried(&[1, 2, 3]));
    assert_eq!(rows.len(), 5, "{rows:?}");
    for row in &rows[..3] {
        let why = left_out(row).unwrap();
        assert!(why.contains("changed no solid"), "{why}");
        assert!(why.contains("the mesh isn't in the converted design"));
    }
    assert_eq!(operation(&rows[3])["kind"], "base_feature", "{}", rows[3]);
    let value = &operation(&rows[3])["value"];
    assert_eq!(value["bodies"]["value"]["bodies"], json!([SOLID]));
    assert_eq!(value["converted_mesh"], true);
    assert_eq!(rows[3]["outputs"], json!([SOLID]));
    // The step after it works on the solid.
    assert_eq!(operation(&rows[4])["kind"], "extrude", "{}", rows[4]);
    let noted = |loss: &&crate::Loss| loss.code.as_deref() == Some(CODE_MESH_STEP);
    assert_eq!(report.losses().iter().filter(noted).count(), 3);
}

#[test]
fn without_stored_states_the_first_step_on_the_mesh_stops_as_before() {
    let mut wire = whole();
    wire["design"]["evaluations"] = json!([]);
    let (rows, _) = rows(&wire, Report::default());
    assert!(rows.iter().all(|row| left_out(row).is_none()));
    assert!(refusal(&rows[0]).contains("the source states only its own kind"));
    assert_eq!(operation(&rows[3])["kind"], "native");
}

#[test]
fn a_design_without_a_conversion_keeps_its_answers() {
    let wire = design(
        vec![inserted(), moved()],
        &[other(0.0)],
        &[(1, vec![]), (2, vec![])],
    );
    let (rows, _) = rows(&wire, carried(&[1, 2]));
    assert!(rows.iter().all(|row| left_out(row).is_none()));
    assert!(refusal(&rows[0]).contains("the source states only its own kind"));
}

/// A mesh inserted and converted, with the bodies before and after the conversion.
fn conversion(before: Vec<Value>, after: Vec<Value>) -> Value {
    design(
        vec![inserted(), converted()],
        &after.clone(),
        &[(1, before), (2, after)],
    )
}

fn assert_stops(wire: &Value, report: Report, expected: &str) {
    let (rows, _) = rows(wire, report);
    assert_eq!(operation(&rows[1])["kind"], "native", "{}", rows[1]);
    let why = refusal(&rows[1]);
    assert!(why.contains(expected), "{why:?} without {expected:?}");
    // No step on the mesh is left out for a conversion that doesn't come over.
    assert_eq!(left_out(&rows[0]), None);
}

#[test]
fn a_conversion_is_refused_unless_the_states_show_only_its_own_solids_added() {
    let accepted = conversion(vec![other(20.0)], vec![other(20.0), solid()]);
    let (found, _) = rows(&accepted, Report::default());
    let value = &operation(&found[1])["value"];
    assert_eq!(value["bodies"]["value"]["bodies"], json!([SOLID]));

    let stops = |before, after, expected| {
        assert_stops(&conversion(before, after), Report::default(), expected);
    };
    stops(vec![other(20.0)], vec![other(20.0)], "no new body");
    let changing = "changing or removing another body";
    stops(vec![other(20.0)], vec![other(21.0), solid()], changing);
    stops(vec![other(20.0)], vec![solid()], changing);

    let mut surface = solid();
    surface["bodies"][0]["kind"] = json!("sheet");
    stops(vec![], vec![surface], "a surface after it");

    // A cavity whose faces are not stored.
    let mut hollow = solid();
    let mut inner = hollow["shells"][0].clone();
    inner["id"] = json!("synthetic:solid:shell#inner");
    inner["members"] = json!([]);
    hollow["shells"].as_array_mut().unwrap().push(inner);
    hollow["regions"][0]["shells"]
        .as_array_mut()
        .unwrap()
        .push(json!("synthetic:solid:shell#inner"));
    stops(vec![], vec![hollow], "is not complete");

    // One face less, with all that belongs to it.
    let mut open = solid();
    let face = open["faces"][0]["id"].clone();
    let ring = open["loops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["face"] == face)
        .unwrap()["id"]
        .clone();
    for (arena, key, gone) in [
        ("coedges", "owner_loop", &ring),
        ("loops", "id", &ring),
        ("faces", "id", &face),
    ] {
        open[arena]
            .as_array_mut()
            .unwrap()
            .retain(|row| row[key] != *gone);
    }
    let left: Vec<Value> = open["coedges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].clone())
        .collect();
    for row in open["coedges"].as_array_mut().unwrap() {
        if !left.contains(&row["radial_next"]) {
            row["radial_next"] = row["id"].clone();
        }
    }
    let mut wire = conversion(vec![], vec![open]);
    wire["geometry"] = together(&[solid()]);
    assert_stops(&wire, Report::default(), "is not complete");
}

#[test]
fn a_conversion_is_refused_on_a_state_the_reader_doubts() {
    let wire = conversion(vec![], vec![solid()]);
    let (found, _) = rows(&wire, carried(&[1]));
    assert_eq!(operation(&found[1])["kind"], "base_feature");

    assert_stops(&wire, carried(&[2]), "stores no state for it");
    let inferred = |n: u32| {
        doubted(
            "f3d/history.state-inferred",
            &format!(
                "the state after feature {} is taken to be state 4 of BREP.x",
                step(n)
            ),
        )
    };
    assert_stops(&wire, inferred(2), "only assumed");
    // The bodies before it are then not certain either.
    assert_stops(&wire, inferred(1), "only assumed");
    // A loss of this kind that says nothing known can be about any step.
    let unknown = doubted("f3d/history.state-inferred", "something new");
    assert_stops(&wire, unknown, "only assumed");
    let owner = doubted(
        "f3d/history.state-owner-assumed",
        &format!(
            "the states after its timeline items give the bodies {SOLID} of BREP.x the owner {SCOPE}"
        ),
    );
    assert_stops(&wire, owner, "belongs to the component");

    let mut stale = wire;
    stale["design"]["evaluations"][1]["status"] = json!("stale");
    assert_stops(&stale, Report::default(), "not current");
}

#[test]
fn a_conversion_belongs_to_the_component_that_owns_its_solid() {
    const PART: &str = "test:design:product-definition#part";
    let mut wire = conversion(vec![], vec![solid()]);
    let part = json!({"id": PART, "storage": {"kind": "embedded"}, "bom_properties": {},
        "bodies": [], "occurrences": [], "instance_bodies": []});
    wire["model"]["product_definitions"]
        .as_array_mut()
        .unwrap()
        .push(part);
    // The solid is another component's.
    wire["design"]["evaluations"][1]["content"]["delta"]["owners"] = json!({SOLID: PART});
    assert_stops(&wire, Report::default(), "belongs to the component");
    // Both steps are of that component.
    for feature in wire["design"]["features"].as_array_mut().unwrap() {
        feature["component"] = json!(PART);
    }
    let (rows, _) = rows(&wire, Report::default());
    assert!(left_out(&rows[0]).is_some(), "{}", rows[0]);
    assert_eq!(operation(&rows[1])["kind"], "base_feature", "{}", rows[1]);
    assert_eq!(rows[1]["product_definition"], PART);
}

#[test]
fn a_part_takes_no_conversion_that_the_whole_design_refused() {
    let row = |kind: &str| json!({"definition": {"kind": "operation", "value": {"kind": kind}}});
    assert_eq!(refused_in_part(&row("base_feature")), None);
    assert!(refused_in_part(&row("native")).is_some());
    let mut off = row("native");
    off["suppressed"] = json!(true);
    assert_eq!(refused_in_part(&off), None);
}

#[test]
fn each_of_several_conversions_takes_only_its_own_solids() {
    let wire = design(
        vec![inserted(), inserted(), converted(), converted()],
        &[solid(), other(20.0)],
        &[
            (1, vec![]),
            (2, vec![]),
            (3, vec![solid()]),
            (4, vec![solid(), other(20.0)]),
        ],
    );
    let (rows, _) = rows(&wire, carried(&[1, 2]));
    assert!(left_out(&rows[0]).is_some() && left_out(&rows[1]).is_some());
    for (row, body) in [(2, SOLID), (3, "synthetic:other:body#0")] {
        let value = &operation(&rows[row])["value"];
        assert_eq!(value["bodies"]["value"]["bodies"], json!([body]));
    }
}

#[test]
fn a_mesh_inserted_after_the_last_conversion_still_stops() {
    let wire = design(
        vec![inserted(), converted(), inserted()],
        &[solid()],
        &[(1, vec![]), (2, vec![solid()]), (3, vec![solid()])],
    );
    let (rows, _) = rows(&wire, carried(&[1, 3]));
    assert!(left_out(&rows[0]).is_some());
    assert_eq!(operation(&rows[1])["kind"], "base_feature");
    assert_eq!(left_out(&rows[2]), None);
    assert!(refusal(&rows[2]).contains("the source states only its own kind"));
}

#[test]
fn a_move_that_may_be_one_of_a_solid_is_left_out_only_when_every_solid_stays() {
    let with = |after: f64| {
        design(
            vec![
                extrude(1, Some(blind(10.0)), new_body()),
                inserted(),
                moved(),
                converted(),
            ],
            &[other(after), solid()],
            &[
                (1, vec![other(20.0)]),
                (2, vec![other(20.0)]),
                (3, vec![other(after)]),
                (4, vec![other(after), solid()]),
            ],
        )
    };
    let (still, _) = rows(&with(20.0), carried(&[2]));
    assert!(left_out(&still[1]).is_some(), "{}", still[1]);
    assert!(left_out(&still[2]).is_some(), "{}", still[2]);
    assert_eq!(operation(&still[3])["kind"], "base_feature", "{}", still[3]);

    // Nothing but the reader's own reading says that the solid stayed.
    let (unstored, _) = rows(&with(20.0), carried(&[2, 3]));
    assert_eq!(left_out(&unstored[2]), None);
    let why = refusal(&unstored[2]);
    assert!(why.contains("may move a solid or a mesh"), "{why}");
    // The insertion can't have moved it.
    assert!(left_out(&unstored[1]).is_some(), "{}", unstored[1]);

    let (shifted, _) = rows(&with(23.0), carried(&[2]));
    assert_eq!(left_out(&shifted[2]), None);
    assert!(!refusal(&shifted[2]).contains("may move a solid or a mesh"));
}

#[test]
fn an_operation_on_meshes_that_is_not_read_needs_a_state_of_its_own() {
    let unread = json!({"kind": "unresolved", "value": {"family": "mesh",
        "native_options": {}, "source_settings": {}}});
    let wire = design(
        vec![inserted(), unread, converted()],
        &[solid()],
        &[(1, vec![]), (2, vec![]), (3, vec![solid()])],
    );
    let (stored, _) = rows(&wire, carried(&[1]));
    assert!(left_out(&stored[1]).is_some());
    let (unstored, _) = rows(&wire, carried(&[1, 2]));
    let why = refusal(&unstored[1]);
    assert!(why.contains("a way that isn't read"), "{why}");
}

#[test]
fn a_mesh_that_lasts_stays_an_import_beside_a_conversion() {
    let lasting = json!({"kind": "stored", "value": {"bodies": [],
        "tessellations": ["test:model:tessellation#1"], "origin": {"kind": "base"},
        "native_options": {}, "source_settings": {}}});
    let wire = design(
        vec![
            lasting.clone(),
            inserted(),
            moved(),
            face_groups(),
            converted(),
        ],
        &[solid()],
        &[
            (1, vec![]),
            (2, vec![]),
            (3, vec![]),
            (4, vec![]),
            (5, vec![solid()]),
        ],
    );
    let (found, _) = rows(&wire, carried(&[1, 2, 3, 4]));
    let import = operation(&found[0]);
    assert_eq!(import["kind"], "mesh_import", "{import}");
    assert_eq!(
        import["value"]["tessellations"]["value"],
        json!(["test:model:tessellation#1"])
    );
    assert!(left_out(&found[1])
        .unwrap()
        .contains("the mesh isn't in the converted design"));
    let why = refusal(&found[2]);
    assert!(why.contains("a mesh that the design ends with"), "{why}");
    assert!(left_out(&found[3])
        .unwrap()
        .contains("a mesh the design ends with comes over in its final shape"));
    assert_eq!(operation(&found[4])["kind"], "base_feature");

    let alone = design(vec![lasting], &[solid()], &[(1, vec![solid()])]);
    let (found, _) = rows(&alone, Report::default());
    assert_eq!(operation(&found[0])["kind"], "mesh_import");
}

#[test]
fn a_suppressed_conversion_makes_nothing_and_leaves_nothing_out() {
    let mut wire = conversion(vec![], vec![solid()]);
    wire["design"]["features"][1]["suppressed"] = json!({"kind": "literal", "value": true});
    let (rows, _) = rows(&wire, carried(&[1]));
    assert_eq!(left_out(&rows[0]), None);
    assert_eq!(rows[1]["suppressed"], true);
    assert_eq!(operation(&rows[1])["kind"], "native");
}

#[test]
fn a_conversion_the_design_ends_with_takes_the_current_solid() {
    let mut wire = conversion(vec![], vec![solid()]);
    // The last step has no state of its own: the current model is that state.
    wire["design"]["evaluations"].as_array_mut().unwrap().pop();
    wire["design"]["scopes"][0]["current"] = json!([{
        "at": {"kind": "after", "value": {"kind": "feature", "value": step(2)}},
        "bodies": [SOLID], "poses": [], "status": "current"}]);
    let (rows, _) = rows(&wire, carried(&[1]));
    let value = &operation(&rows[1])["value"];
    assert_eq!(value["bodies"]["value"]["bodies"], json!([SOLID]));
}

/// Reads the conversion of `wire`, step `n`, at most `most` records of either kind of solid.
fn within(wire: &Value, n: u32, most: usize) -> Result<Converted, String> {
    let ir: CadIr = crate::ir_wire::from_str(&wire.to_string()).unwrap();
    let mut index = StateIndex::new(&ir);
    index.doubt(Doubts::read(carried(&[1]).losses(), &ir));
    index.converted_within(&step(n), Some(SCOPE), most)
}

#[test]
fn only_the_solid_that_is_too_large_is_blamed() {
    let alone = conversion(vec![], vec![solid()]);
    let found = within(&alone, 2, 1_000).unwrap();
    assert_eq!(found.bodies, [SOLID]);
    let why = within(&alone, 2, 10).unwrap_err();
    assert!(why.contains("make the mesh coarser"), "{why}");

    // Another solid is no reason to change the mesh.
    let beside = conversion(vec![other(20.0)], vec![other(20.0), solid()]);
    assert!(within(&beside, 2, 1_000).is_ok());
    let why = within(&beside, 2, 10).unwrap_err();
    assert!(why.contains("the bodies beside it"), "{why}");
    assert!(!why.contains("coarser"), "{why}");

    // A large solid beside it doesn't count for the converted one.
    let mut large = other(20.0);
    let edge = large["edges"][0].clone();
    for n in 0..500 {
        let mut more = edge.clone();
        more["id"] = json!(format!("synthetic:other:edge#more{n}"));
        large["edges"].as_array_mut().unwrap().push(more);
    }
    let beside = conversion(vec![large.clone()], vec![large, solid()]);
    assert!(within(&beside, 2, 650).is_ok());
}

#[test]
fn a_conversion_says_whether_the_design_ends_with_its_solid() {
    let ends = conversion(vec![], vec![solid()]);
    assert!(within(&ends, 2, 1_000).unwrap().as_it_ends);
    assert!(!within(&whole(), 4, 1_000).unwrap().as_it_ends);
    let (rows, _) = rows(&ends, Report::default());
    assert_eq!(operation(&rows[1])["value"]["as_it_ends"], true);
}

#[test]
fn a_face_added_to_another_body_is_a_change_of_it() {
    // Every record of the other body stays, and one more face names its shell.
    let mut grown = other(20.0);
    let mut face = grown["faces"][0].clone();
    face["id"] = json!("synthetic:other:face#more");
    grown["faces"].as_array_mut().unwrap().push(face);
    let wire = conversion(vec![other(20.0)], vec![grown, solid()]);
    assert_stops(
        &wire,
        Report::default(),
        "changing or removing another body",
    );
}

#[test]
fn the_solids_after_a_conversion_are_read_as_they_stood() {
    let wire = whole();
    let ir: CadIr = crate::ir_wire::from_str(&wire.to_string()).unwrap();
    let index = StateIndex::new(&ir);
    let stood = index.standing_after(&step(4), &[SOLID]).unwrap();
    assert_eq!(stood.len(), 1);
    // The cut changed it later.
    assert_eq!(stood[0].state_of.as_deref(), Some(SOLID));
    assert!(!index.stands_as_final(&step(4), &[SOLID]));
    assert!(index.standing_after(&step(1), &[SOLID]).is_none());
}
