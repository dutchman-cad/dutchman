//! The last step of a design that the source proves to change nothing: the state stored before
//! it is the finished design, with no face, edge or point of its own.

use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::evaluation::{EvaluationStatus, StateBase};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::CadIr;
use dutchman_core::design_history::omitted::OmittedBodies;
use serde_json::{json, Value};

/// The fields of a body that say how it is shown, not what shape it has. A stored state leaves
/// them out.
const SHOWN: [&str; 3] = ["name", "color", "visible"];

/// Marks the extrude or revolve that could not be projected, builds the last bodies of its
/// design, and changes none of them, so that it can be left out.
pub(super) fn prove(model: &mut Value, ir: &CadIr) {
    let Some(features) = model.get_mut("features").and_then(Value::as_array_mut) else {
        return;
    };
    for feature in features {
        if super::kind(feature) != "native" {
            continue;
        }
        let proven = feature
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| changes_nothing(id, ir).is_some());
        if !proven {
            continue;
        }
        if let Some(properties) = feature
            .get_mut("source_properties")
            .and_then(Value::as_object_mut)
        {
            properties.insert("transition_geometry".to_owned(), json!("unchanged"));
        } else if let Some(fields) = feature.as_object_mut() {
            fields.insert(
                "source_properties".to_owned(),
                json!({"transition_geometry": "unchanged"}),
            );
        }
    }
}

/// The operation kind of the feature `id`.
fn operation(id: &str, ir: &CadIr) -> Option<String> {
    let source = ir
        .design
        .features
        .iter()
        .find(|source| source.id.as_str() == id)?;
    let operation = serde_json::to_value(&source.definition.operation).ok()?;
    Some(operation.get("kind")?.as_str()?.to_owned())
}

fn changes_nothing(id: &str, ir: &CadIr) -> Option<()> {
    if !matches!(operation(id, ir)?.as_str(), "extrude" | "revolve") {
        return None;
    }
    let lists: Vec<&Vec<Member>> = ir
        .design
        .containers
        .iter()
        .filter_map(|container| match container {
            Container::Ordered { members, .. } => Some(members),
            _ => None,
        })
        .filter(|members| members.iter().any(|member| is_feature(member, id)))
        .collect();
    let [members] = lists.as_slice() else {
        return None;
    };
    let at = members.iter().position(|member| is_feature(member, id))?;
    // Sketches and datums build no body, so the state before the step is the one stored after
    // the last member that is neither.
    let before = members
        .get(..at)?
        .iter()
        .rev()
        .find(|member| match member {
            Member::Feature(feature) => !matches!(
                operation(feature.as_str(), ir).as_deref(),
                Some("sketch" | "datum")
            ),
            _ => true,
        })?;
    let position = Evaluated::State(Position::After(before.clone()));
    let mut inputs = ir
        .design
        .evaluations
        .iter()
        .filter(|evaluation| evaluation.of == position);
    let input = inputs.next()?;
    if inputs.next().is_some() || !matches!(&input.status, EvaluationStatus::Current) {
        return None;
    }
    let mut scopes = ir
        .design
        .scopes
        .iter()
        .filter(|scope| scope.definition == input.scope);
    let scope = scopes.next()?;
    if scopes.next().is_some() || scope.active_configuration != input.configuration {
        return None;
    }
    let content = input.content.as_ref()?;
    // The base has to be the finished design, and the finished design the state after the step.
    let StateBase::Current(Position::After(end)) = &content.base else {
        return None;
    };
    if !is_feature(end, id) {
        return None;
    }
    let delta = serde_json::to_value(&content.delta).ok()?;
    let nothing = |value: &Value| match value {
        Value::Array(rows) => rows.is_empty(),
        Value::Object(rows) => rows.is_empty(),
        Value::Null => true,
        _ => false,
    };
    let delta = delta.as_object()?;
    if !delta
        .iter()
        .all(|(field, value)| field == "records" || nothing(value))
    {
        return None;
    }
    let records = delta.get("records")?.as_object()?;
    if !records
        .iter()
        .all(|(arena, rows)| arena == "bodies" || nothing(rows))
    {
        return None;
    }
    let shape = |body: &cadmpeg_ir::topology::Body| {
        let mut row = serde_json::to_value(body).ok()?;
        let fields = row.as_object_mut()?;
        for field in SHOWN {
            fields.remove(field);
        }
        Some(row)
    };
    let finished = &ir.geometry.bodies;
    let same = content.delta.records.bodies.iter().all(|body| {
        finished
            .iter()
            .find(|end| end.id == body.id)
            .is_some_and(|end| shape(end).is_some() && shape(end) == shape(body))
    });
    // A state that leaves bodies out doesn't say the step had only these to change.
    let limits = cadmpeg_core::decode::ResourceLimits::default();
    let held = ir.evaluation_resolver().resolve(&input.id, &limits).ok()?;
    (same
        && !finished.is_empty()
        && !OmittedBodies::of(ir).hides(scope.definition.as_str(), held.records()))
    .then_some(())
}

fn is_feature(member: &Member, id: &str) -> bool {
    matches!(member, Member::Feature(feature) if feature.as_str() == id)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    const SCOPE: &str = "test:design:product-definition#1";

    fn after(n: usize) -> Value {
        json!({"kind": "after", "value": {"kind": "feature",
            "value": format!("f3d:design:feature#{n}")}})
    }

    /// Two extrudes. The state stored after the first is the finished cube but for `records`.
    fn design(records: impl Fn(&Value) -> Value) -> CadIr {
        let cube = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut wire = dutchman_core::ir_wire::to_value(&cube).unwrap();
        let bodies = json!([wire["geometry"]["bodies"][0]["id"]]);
        // A stored state holds every list, the ones without a change empty.
        let mut held = serde_json::to_value(&CadIr::empty().geometry).unwrap();
        for (arena, rows) in records(&wire["geometry"]).as_object().unwrap() {
            held[arena] = rows.clone();
        }
        let definitions = wire["model"]["product_definitions"].as_array_mut().unwrap();
        for definition in definitions.iter_mut() {
            definition["bodies"] = json!([]);
        }
        definitions.push(
            json!({"id": SCOPE, "storage": {"kind": "embedded"}, "bom_properties": {},
            "bodies": bodies, "occurrences": [], "instance_bodies": []}),
        );
        let extrude = |n: usize, boolean: Value| {
            json!({"id": format!("f3d:design:feature#{n}"), "name": format!("Extrude{n}"),
                "definition": {"operation": {"kind": "extrude", "value": {
                    "profile": {"at": {"kind": "input"}, "picks": {"kind": "unread"}},
                    "direction": {"kind": "profile_normal"}, "origin": {"kind": "profile_plane"},
                    "span": {"kind": "between", "start": {"kind": "at_origin"},
                        "end": {"kind": "through_all"}},
                    "output": {"body": {"kind": "solid"}, "boolean": boolean},
                    "native_options": {}, "source_settings": {}}}}})
        };
        let design = &mut wire["design"];
        design["features"] = json!([
            extrude(1, json!({"kind": "new_body"})),
            extrude(2, json!({"kind": "apply", "op": {"kind": "join"}})),
        ]);
        design["containers"] = json!([{"kind": "ordered", "value": {"id": "test:design:timeline#1",
            "kind": "timeline", "folders": [], "rollback": {"kind": "end"},
            "members": [{"kind": "feature", "value": "f3d:design:feature#1"},
                {"kind": "feature", "value": "f3d:design:feature#2"}]}}]);
        design["scopes"] = json!([{"definition": SCOPE, "roots": ["test:design:timeline#1"],
            "active_arrangements": [], "occurrences": {}, "unproduced": [],
            "current": [{"at": after(2), "bodies": bodies, "poses": [], "status": "current"}]}]);
        design["evaluations"] = json!([{"id": "test:design:evaluation#1", "scope": SCOPE,
            "status": "current", "of": {"kind": "state", "value": after(1)},
            "content": {"base": {"kind": "current", "value": after(2)},
                "delta": {"records": held, "removed": [], "names": [], "owners": {},
                    "members": {}, "instance_bodies": [], "poses": []}}}]);
        dutchman_core::ir_wire::from_value(wire).unwrap()
    }

    /// The finished body as a stored state holds it: without its name, color and visibility.
    fn body(geometry: &Value) -> Value {
        let mut body = geometry["bodies"][0].clone();
        for field in SHOWN {
            body.as_object_mut().unwrap().remove(field);
        }
        body
    }

    fn proven(ir: &CadIr, kind: &str) -> Vec<bool> {
        let rows: Vec<Value> = [1, 2]
            .into_iter()
            .map(|n| {
                json!({"id": format!("f3d:design:feature#{n}"), "source_properties": {},
                    "definition": {"kind": "operation", "value": {"kind": kind, "value": {}}}})
            })
            .collect();
        let mut model = json!({"features": rows});
        prove(&mut model, ir);
        [0, 1]
            .map(|at| {
                model["features"][at]["source_properties"]["transition_geometry"] == "unchanged"
            })
            .to_vec()
    }

    #[test]
    fn a_last_step_the_stored_state_shows_to_change_nothing_is_proven() {
        let ir = design(|geometry| json!({"bodies": [body(geometry)]}));
        assert_eq!(proven(&ir, "native"), [false, true]);
        // A step that is projected is built, whatever it changes.
        assert_eq!(proven(&ir, "extrude"), [false, false]);
    }

    #[test]
    fn a_last_step_that_changes_one_face_edge_or_point_is_not_proven() {
        for arena in ["faces", "edges", "points"] {
            let ir =
                design(|geometry| json!({"bodies": [body(geometry)], arena: [geometry[arena][0]]}));
            assert_eq!(proven(&ir, "native"), [false, false], "{arena}");
        }
    }

    #[test]
    fn a_last_step_that_moves_a_body_is_not_proven() {
        let ir = design(|geometry| {
            let mut moved = body(geometry);
            moved["transform"] = json!([
                [1.0, 0.0, 0.0, 5.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0]
            ]);
            json!({"bodies": [moved]})
        });
        assert_eq!(proven(&ir, "native"), [false, false]);
    }
}
