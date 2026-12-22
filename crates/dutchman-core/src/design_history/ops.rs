//! The operations projected: extrusions and revolutions of whole sketches, blends, and (in `hole`) holes and threads.

use serde_json::{json, Map, Value};

use super::json::{kind, literal, payload, text, vector, xyz};
use super::parameters::Binder;
use super::sketch::Sketches;
use super::{extent, Plan};

type Projection = Result<(Value, Vec<String>), String>;

/// The model-history operation of a design operation, with the ids of the feature rows it
/// reads. An operation outside the projected kinds, or one stating an operand not projected
/// yet, is an `Err` naming what stops it.
/// Whether a `stored` operation holds geometry from outside the recorded history.
pub(super) fn is_imported_solid(stored: &Value) -> bool {
    matches!(
        stored.get("origin").and_then(kind),
        Some("imported" | "snapshot")
    )
}

pub(super) fn project(
    operation: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Projection {
    // Repeated options are compared as the source states them: proving picks drops names.
    let checked;
    let operation = if kind(operation) == Some("sheet_metal") {
        checked = json!({"kind":"sheet_metal",
            "value":super::sheet::checked_attachment_options(payload(operation))?});
        &checked
    } else {
        operation
    };
    let normalized = super::native_picks::normalize(operation, feature, &plan.input_topologies);
    let operation = &normalized;
    if kind(operation) == Some("native")
        && text(payload(operation), "kind") == Some("dutchman:validation-refused")
    {
        return Err(operation
            .pointer("/value/source_settings/dutchman:validation_reason/value/value")
            .and_then(Value::as_str)
            .unwrap_or("this feature failed the source model's checks")
            .to_owned());
    }
    match kind(operation) {
        Some("curve") => Err(curve_refusal(payload(operation))),
        Some("sweep") => super::sweep::project(payload(operation), feature, plan, sketches, binder),
        Some("loft") => super::loft::project(payload(operation), feature, plan, sketches, binder),
        Some("helical_sweep") => {
            super::helix::project(payload(operation), feature, plan, sketches, binder)
        }
        Some("extrude")
            if operation
                .pointer("/value/output/body/kind")
                .and_then(Value::as_str)
                == Some("thin") =>
        {
            let (operands, profile) =
                super::dress_up::thin_operands(payload(operation), feature, plan, sketches)?;
            let (mut row, dependencies) = extrude(&operands, feature, plan, sketches, binder)?;
            if let Some(profile) = profile {
                if let Some(fields) = row.get_mut("value").and_then(Value::as_object_mut) {
                    fields.insert("profile".into(), profile);
                }
            }
            Ok((row, dependencies))
        }
        Some("extrude") => extrude(payload(operation), feature, plan, sketches, binder),
        Some("revolve") => revolve(payload(operation), feature, plan, sketches, binder),
        Some(kind @ ("fillet" | "chamfer")) => blend(
            kind,
            payload(operation),
            feature,
            &plan.input_topologies,
            plan.unevaluated_blends.contains(feature),
            binder,
        ),
        Some("hole") => {
            let operation = payload(operation);
            let datum = operation
                .get("start")
                .filter(|start| {
                    start.pointer("/at/kind").and_then(Value::as_str) == Some("input")
                        && start.get("native").is_none()
                        && start.pointer("/picks/kind").and_then(Value::as_str) == Some("named")
                })
                .and_then(|start| start.pointer("/picks/value"))
                .and_then(Value::as_array)
                .filter(|picks| picks.len() == 1)
                .and_then(|picks| picks.first())
                .filter(|pick| pick.as_object().is_some_and(|fields| fields.len() == 1))
                .and_then(|pick| pick.get("target"))
                .filter(|target| kind(target) == Some("datum"));
            if let Some(datum) = datum {
                let source = datum
                    .pointer("/value/feature")
                    .and_then(Value::as_str)
                    .ok_or("its hole start datum has no feature identity")?;
                if !plan
                    .positions
                    .get(source)
                    .zip(plan.positions.get(feature))
                    .is_some_and(|(before, current)| before < current)
                {
                    return Err("its hole start datum is not an earlier resolved plane".into());
                }
                let mut operands = operation.clone();
                if let Some(fields) = operands.as_object_mut() {
                    fields.remove("start");
                }
                let (mut row, mut dependencies) =
                    super::hole::project(&operands, feature, plan, sketches, binder)?;
                if let Some(fields) = row.get_mut("value").and_then(Value::as_object_mut) {
                    fields.insert("start".into(), datum.clone());
                }
                dependencies.push(source.to_owned());
                Ok((row, dependencies))
            } else {
                super::hole::project(operation, feature, plan, sketches, binder)
            }
        }
        Some("thread") => super::hole::thread(payload(operation), feature),
        Some("pattern") => {
            super::pattern::project(payload(operation), feature, plan, sketches, binder)
        }
        Some(family @ ("shell" | "draft" | "offset")) => super::dress_up::project(
            family,
            payload(operation),
            feature,
            &plan.input_topologies,
            binder,
        ),
        Some("sheet_metal") => {
            super::sheet::project(payload(operation), feature, plan, sketches, binder)
        }
        Some("stored") => {
            let value = payload(operation);
            refuse_stated(
                value,
                &[
                    "bodies",
                    "tessellations",
                    "origin",
                    "native_options",
                    "source_settings",
                ],
                &[],
            )?;
            if value.get("origin").and_then(kind) == Some("base")
                && value.get("bodies").and_then(Value::as_array).is_some_and(Vec::is_empty)
                && value.get("tessellations").and_then(Value::as_array).is_some_and(|ids| !ids.is_empty())
            {
                return Ok((json!({"kind":"mesh_import","value":{"tessellations":{
                    "kind":"tessellations","value":value.get("tessellations")}}}), Vec::new()));
            }
            if value
                .get("tessellations")
                .and_then(Value::as_array)
                .is_none_or(|v| !v.is_empty())
            {
                return Err("stored tessellations are not supported yet".into());
            }
            // An imported or copied solid has no construction step to bring over; a base
            // feature is the source's own step and keeps its body selection.
            if is_imported_solid(value) {
                return Ok((json!({"kind":"stored_geometry","value":{}}), Vec::new()));
            }
            if let Some(helper) = super::shape_binder::project(value, feature, &plan.features) {
                return Ok(helper);
            }
            let bodies = match value.get("bodies") {
                Some(bodies) => {
                    json!({"kind":"resolved","value":{"bodies":bodies,"native":"design stored bodies"}})
                }
                None => json!({"kind":"unresolved"}),
            };
            Ok((
                json!({"kind":"base_feature","value":{"bodies":bodies}}),
                Vec::new(),
            ))
        }
        Some("primitive") => {
            let value = payload(operation);
            let (row, mut dependencies) = super::primitive::project(value, binder)?;
            // A primitive attached to a datum carries the resolved frame; the edge says the
            // datum is used.
            if let Some(placement) = value.get("placement") {
                dependencies.extend(datum_references(placement, &plan.features));
            }
            Ok((row, dependencies))
        }
        Some(
            "move_faces" | "delete_faces" | "replace_faces" | "transform_bodies" | "split"
            | "combine",
        ) => super::body::project(operation, feature, plan, sketches, binder),
        Some("unresolved") if text(payload(operation), "family") == Some("thread") => Err("threads whose construction is unresolved are not supported yet: the source's thread record was not decoded, so its designation, size, faces, and whether it is cosmetic or modeled are unknown".into()),
        Some("unresolved") => Err(super::json::kind_reason(
            "the source states only its family",
            text(payload(operation), "family"),
        )),
        // Spreadsheet cells are read by the scope parameter binder. The timeline
        // row itself changes no geometry.
        Some("spreadsheet") => {
            Ok((json!({"kind": "tree_node", "value": {}}), Vec::new()))
        }
        // Readers retain tree structure as a native operation in design. It has no
        // geometry recipe; parameters are read independently from the design arena.
        Some("native")
            if text(payload(operation), "kind").and_then(|kind| kind.rsplit(':').next())
                == Some("tree_node") =>
        {
            Ok((json!({"kind": "tree_node", "value": {}}), Vec::new()))
        }
        Some("native")
            if text(payload(operation), "kind").and_then(|kind| kind.rsplit(':').next())
                == Some("mirror_shape") =>
        {
            Err("replacing a source shape with its mirror is not supported yet; SolidCraft mirrors keep the original body".into())
        }
        Some("native")
            if matches!(
                text(payload(operation), "kind").and_then(|kind| kind.rsplit(':').next()),
                Some("JointOrigin" | "As-built" | "As-built Joint")
            ) =>
        {
            // These records carry assembly intent rather than a body recipe. Keep
            // their source identity so the mapper can classify them as helpers.
            let source_kind = text(payload(operation), "kind")
                .and_then(|kind| kind.rsplit(':').next())
                .ok_or("the source operation kind is not stated")?;
            Ok((json!({"kind":"native","value":{"kind":source_kind,"parameters":{}}}), Vec::new()))
        }
        Some("native") if matches!(text(payload(operation), "kind"),
            Some("onshape:derived" | "onshape:importDerived")) =>
        {
            Err("this Derived insert is not supported yet: the design reader did not supply its referenced Part Studio as a design, so no companion can be written; the final geometry is kept. Export the referenced Part Studio as STEP and convert it separately".into())
        }
        Some("native") if text(payload(operation), "kind")
            .and_then(|name| name.strip_prefix("inventor:class_"))
            .is_some_and(|class| class.len() == 8 && class.bytes().all(|byte| byte.is_ascii_hexdigit())) =>
        {
            let class = text(payload(operation), "kind")
                .and_then(|name| name.strip_prefix("inventor:class_"))
                .ok_or("its native record class is missing")?;
            Err(format!("InventorClass:{class} is not supported yet: cadmpeg retained its native construction; keep the original geometry and report this record class with the feature ID"))
        }
        // Report the typed kind, never the editable feature name.
        Some("native") => Err(super::json::kind_reason(
            "the source states only its own kind",
            text(payload(operation), "kind"),
        )),
        // Placing an occurrence moves no body: its pose lives in the assembly, so the step
        // stands as the same component marker the source's own component record gives.
        Some("place") => {
            let value = payload(operation);
            refuse_stated(
                value,
                &[
                    "occurrence",
                    "placement",
                    "base",
                    "native_options",
                    "source_settings",
                ],
                PLACEMENT_REFUSALS,
            )?;
            if text(value, "occurrence").is_none() {
                return Err("the occurrence it places is not resolved".into());
            }
            fixed_placement(value)?;
            known_options(value, PLACE_OPTIONS)?;
            Ok((json!({"kind": "insert_component", "value": {}}), Vec::new()))
        }
        Some("place_set") => {
            let value = payload(operation);
            refuse_stated(
                value,
                &["occurrences", "native_options", "source_settings"],
                PLACEMENT_REFUSALS,
            )?;
            if !value
                .get("occurrences")
                .and_then(Value::as_array)
                .is_some_and(|ids| !ids.is_empty() && ids.iter().all(|id| id.is_string()))
            {
                return Err("the occurrences it places are not resolved".into());
            }
            known_options(value, PLACE_SET_OPTIONS)?;
            Ok((json!({"kind": "insert_component", "value": {}}), Vec::new()))
        }
        Some("component_pattern") => {
            Err("repeating components along a layout is not supported yet".into())
        }
        Some("mirror_components") => {
            Err("mirroring components across a plane is not supported yet".into())
        }
        Some(other) => Err(format!("a {other} is not projected yet")),
        None => Err("its operation is malformed".to_owned()),
    }
}

/// What a placement states beyond the occurrence it names, each refused by name.
const PLACEMENT_REFUSALS: &[(&str, &str)] = &[
    ("scale", "a scale of its own"),
    ("constraints", "constraints of its own"),
    ("packaged", "whether the occurrence is free to move"),
];

/// The source options a placement states as facts about the move it records: who owned the
/// occurrence before and after, and the stored matrices. They move no body.
const PLACE_OPTIONS: &[&str] = &[
    "f3d:source_owner",
    "f3d:target_owner",
    "f3d:source_world_transform_cm",
    "f3d:target_transform_cm",
    "f3d:target_owner_collection",
];

/// The records of an insert that join no occurrence: the occurrences it does name are placed,
/// and the decoder reports the others as unread.
const PLACE_SET_OPTIONS: &[&str] = &["f3d:insert_members"];

/// A placement that states its own pose is read only as a stored matrix in the parent's
/// frame: the occurrence's pose lives in the assembly and the step moves no body. A
/// placement built from inputs or from steps other than a stored matrix, a base other than
/// the parent, or a base with no placement is refused by name.
fn fixed_placement(value: &Value) -> Result<(), String> {
    let base = value.get("base").filter(|base| stated(base));
    let Some(placement) = value.get("placement").filter(|placement| stated(placement)) else {
        return match base {
            None => Ok(()),
            Some(_) => Err(
                "it states what its placement is relative to, which is not projected yet".into(),
            ),
        };
    };
    if base.and_then(Value::as_str) != Some("parent") {
        return Err(
            "it states a placement of its own that is not relative to the parent, which is not projected yet"
                .into(),
        );
    }
    let fixed = placement.get("inputs").is_none_or(|inputs| !stated(inputs))
        && ["solution", "mode", "resolved", "resolved_in"]
            .iter()
            .all(|key| placement.get(*key).is_none_or(|v| !stated(v)))
        && placement
            .get("after")
            .and_then(Value::as_array)
            .is_some_and(|steps| {
                !steps.is_empty()
                    && steps
                        .iter()
                        .all(|step| step.get("kind").and_then(Value::as_str) == Some("fixed"))
            });
    if fixed {
        Ok(())
    } else {
        Err(
            "it states a placement of its own that is not a stored matrix, which is not projected yet"
                .into(),
        )
    }
}

/// Refuses any stated source option outside `known`, naming it.
fn known_options(value: &Value, known: &[&str]) -> Result<(), String> {
    let Some(options) = value.get("native_options").and_then(Value::as_object) else {
        return Ok(());
    };
    match options.keys().find(|key| !known.contains(&key.as_str())) {
        None => Ok(()),
        Some(key) => Err(format!(
            "it states the source option {key}, which is not established, so it is not projected yet"
        )),
    }
}

/// The datum features `value` names, each once.
fn datum_references(
    value: &Value,
    features: &std::collections::BTreeMap<String, Value>,
) -> std::collections::BTreeSet<String> {
    let mut references = Vec::new();
    crate::assembly::strings(value, &mut references);
    references
        .into_iter()
        .filter(|reference| {
            features
                .get(*reference)
                .and_then(|feature| feature.pointer("/definition/operation"))
                .is_some_and(|operation| kind(operation) == Some("datum"))
        })
        .map(str::to_owned)
        .collect()
}

/// Name the typed recipe without assigning semantics to a native label.
fn curve_refusal(curve: &Value) -> String {
    let definition = curve.get("definition").unwrap_or(&Value::Null);
    let family = kind(definition).unwrap_or("unstated");
    if family == "native" {
        let name = payload(definition).as_str().unwrap_or("unstated");
        return format!(
            "a native {name} curve is not supported yet: its typed definition does not establish its construction or whether it changes body topology"
        );
    }
    format!("a {family} curve operation is not projected yet; keep the original geometry")
}

/// The whole sketch a profile names, and the feature row that carries it.
pub(super) fn profile<'a>(
    selection: Option<&'a Value>,
    feature: &str,
    plan: &'a Plan,
    sketches: &Sketches<'_>,
) -> Result<(&'a str, &'a str), String> {
    let selection = selection.ok_or("it states no profile")?;
    // Native annotations are informative; named picks still need input-state membership.
    if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input") {
        return Err("its profile is read in a state other than its input".to_owned());
    }
    if selection.get("native").is_some() {
        return Err("its profile has a native selection, which is not projected yet".to_owned());
    }
    let picks = selection.get("picks").unwrap_or(&Value::Null);
    if kind(picks) != Some("named") {
        return Err("its profile is not a named pick".to_owned());
    }
    let named = payload(picks).as_array().map_or(&[][..], Vec::as_slice);
    let pick = named.first().ok_or("its profile names no sketch")?;
    let target = pick.get("target").unwrap_or(&Value::Null);
    if kind(target) == Some("native")
        && target.pointer("/value/kind").and_then(Value::as_str) == Some("sketch")
        && target.pointer("/value/value").is_none_or(Value::is_null)
    {
        return Err(
            "its profile names a sketch without saying which one; this is not supported yet".into(),
        );
    }
    let sketch = match kind(target) {
        Some("sketch") => payload(target).as_str().and_then(|id| sketches.resolve(id)),
        Some("sketch_region" | "sketch_loop_region") => {
            text(payload(target), "sketch").and_then(|id| sketches.resolve(id))
        }
        Some("sketch_entity") => payload(target)
            .as_str()
            .and_then(|id| sketches.sketch_of(id)),
        Some(other) => {
            return Err(format!(
                "its profile target kind {other} is not supported yet as a sketch profile"
            ))
        }
        None => return Err("its profile target does not state its kind".into()),
    }
    .ok_or("reading this profile sketch reference is not supported yet")?;
    let entity_profile = named
        .iter()
        .any(|pick| pick.pointer("/target/kind").and_then(Value::as_str) == Some("sketch_entity"));
    for pick in named {
        let target = pick.get("target").unwrap_or(&Value::Null);
        if entity_profile && kind(target) != Some("sketch_entity") {
            return Err("mixed curve and region profile picks are not supported yet".into());
        }
        let same = match kind(target) {
            Some("sketch") => {
                payload(target).as_str().and_then(|id| sketches.resolve(id)) == Some(sketch)
            }
            Some("sketch_region" | "sketch_loop_region") => {
                text(payload(target), "sketch").and_then(|id| sketches.resolve(id)) == Some(sketch)
            }
            Some("sketch_entity") => {
                payload(target)
                    .as_str()
                    .and_then(|id| sketches.sketch_of(id))
                    == Some(sketch)
            }
            Some("native") => {
                super::json::native_pick_text(pick).is_some()
                    && named
                        .first()
                        .and_then(|p| p.pointer("/target/kind"))
                        .and_then(Value::as_str)
                        == Some("sketch")
            }
            _ => false,
        };
        // A pick's own native name and witnessed geometry do not change the entity it names.
        if !same || !super::pick::states_only(pick, super::pick::NAME_AND_WITNESS) {
            return Err("its profile picks are not boundaries of one sketch".to_owned());
        }
    }
    sketches.profile_selection(selection, sketch)?;
    let carrier = carrier(sketch, feature, plan, sketches)?;
    let (sketch, _) = plan
        .sketch_features
        .get_key_value(sketch)
        .ok_or("carrying this profile sketch from outside the history is not supported yet")?;
    Ok((sketch.as_str(), carrier))
}

/// The feature row that carries `sketch`, once it is proven available before `feature`.
pub(super) fn carrier<'a>(
    sketch: &str,
    feature: &str,
    plan: &'a Plan,
    sketches: &Sketches<'_>,
) -> Result<&'a str, String> {
    let carrier = plan.sketch_features.get(sketch).ok_or_else(|| {
        "carrying this profile sketch from outside the history is not supported yet".to_owned()
    })?;
    // An input selection can only see a preceding sketch, including a sketch
    // synthesized immediately before its owner. Never turn a forward reference
    // into an apparently editable feature with different evaluation semantics.
    let consumer = plan
        .positions
        .get(feature)
        .ok_or("its feature is not in the timeline")?;
    let producer = plan
        .positions
        .get(carrier)
        .or_else(|| {
            plan.owned.iter().find_map(|(owner, owned)| {
                owned
                    .iter()
                    .any(|id| id == sketch)
                    .then(|| plan.positions.get(owner))
                    .flatten()
            })
        })
        .ok_or("its profile sketch has no timeline position")?;
    if producer > consumer || (producer == consumer && carrier == feature) {
        return Err(
            "its input profile names a sketch that is not available before this feature".to_owned(),
        );
    }
    sketches
        .build(sketch)
        .map_err(|reason| format!("reading this profile sketch is not supported yet: {reason}"))?;
    Ok(carrier)
}

/// The Boolean of a feature's output: `Some` when the design states one.
fn operation_of(output: &Value) -> Result<Option<&'static str>, String> {
    let Some(boolean) = output.get("boolean") else {
        return Ok(None);
    };
    match kind(boolean) {
        Some("new_body") => Ok(Some("new_body")),
        Some("apply") => {
            // With no target list SolidCraft applies this Boolean to every body
            // in the part at this step, exactly the meaning of design "all".
            // This does not depend on final-body identities or topology caches.
            if boolean
                .get("targets")
                .is_some_and(|targets| kind(targets) != Some("all"))
            {
                return Err(
                    "its named Boolean targets are not supported yet for this operation".to_owned(),
                );
            }
            let op = boolean.get("op").and_then(kind);
            match op {
                Some("join") => Ok(Some("join")),
                Some("cut") => Ok(Some("cut")),
                Some("intersect") => Ok(Some("intersect")),
                Some(other) => Err(format!("a {other} combination is not projected yet")),
                None => Err("its combination is malformed".to_owned()),
            }
        }
        _ => Err("its combination is malformed".to_owned()),
    }
}

/// The Boolean of an output. A combination the design does not state is written as the model
/// row's own unresolved state, which the mapper refuses with its own reason.
pub(super) fn required_op(output: &Value) -> Result<&'static str, String> {
    Ok(operation_of(output)?.unwrap_or("unresolved"))
}

/// A mapper that cuts every input body may omit an explicit target list only
/// after proving that the list names exactly the complete input-body set.
pub(super) fn all_input_bodies(targets: &Value, feature: &str, plan: &Plan) -> Result<(), String> {
    // A repeated historical member cannot prove a complete unique target set.
    // Diagnose that state before typed pick decoding obscures it with a different
    // selection-schema error. Ambiguous states still use the normal checks below.
    let mut inputs = plan
        .input_topologies
        .iter()
        .filter(|state| super::implicit_input_of(state, feature));
    if let (Some(input), None) = (inputs.next(), inputs.next()) {
        if let Some(bodies) = input
            .get("bodies")
            .and_then(Value::as_array)
            .filter(|bodies| bodies.len() <= 10_000)
        {
            let mut seen = std::collections::BTreeSet::new();
            if bodies
                .iter()
                .filter_map(Value::as_str)
                .any(|id| !seen.insert(id))
            {
                return Err("its input body set repeats an identity; selecting only some input bodies is not supported yet".into());
            }
        }
    }

    let mut selection = targets.clone();
    if let Some(fields) = selection.as_object_mut() {
        if fields.get("kind").and_then(Value::as_str) == Some("selected") {
            fields.remove("kind");
        }
    }
    let selected = match super::body::input_bodies(&selection, feature, plan) {
        Ok(selected) => selected,
        Err(reason) => {
            return super::body::every_body_by_producer(&selection, feature, plan)
                .unwrap_or(Err(reason))
        }
    };
    let mut states = plan
        .input_topologies
        .iter()
        .filter(|state| super::implicit_input_of(state, feature));
    let state = states
        .next()
        .ok_or("its Boolean input topology is missing")?;
    if states.next().is_some() {
        return Err("its Boolean input topology is ambiguous".into());
    }
    let held = state
        .get("bodies")
        .and_then(Value::as_array)
        .ok_or("its Boolean input bodies are missing")?;
    // The mapper applies to every input body. This is equivalent only when
    // the explicit selection names exactly that set, never a subset.
    if held.len() != selected.len()
        || !selected
            .iter()
            .all(|id| held.iter().any(|body| body.as_str() == Some(id.as_str())))
        || !held.iter().all(|body| {
            body.as_str()
                .is_some_and(|id| selected.iter().any(|s| s == id))
        })
    {
        return Err("a Boolean targeting only some input bodies is not supported yet".into());
    }
    Ok(())
}

/// Keep a strict subset tied to the feature's own input evaluation.
fn boolean_subset(output: &Value, feature: &str, plan: &Plan) -> Result<Option<Value>, String> {
    let Some(targets) = output.pointer("/boolean/targets") else {
        return Ok(None);
    };
    if targets.pointer("/picks/kind").and_then(Value::as_str) != Some("named") {
        return Ok(None);
    }
    let Err(whole) = all_input_bodies(targets, feature, plan) else {
        return Ok(None);
    };
    let mut selection = targets.clone();
    if let Some(fields) = selection.as_object_mut() {
        fields.remove("kind");
    }
    // A list that is neither proven refuses with the reason the whole-input proof gave.
    let bodies = super::body::input_bodies(&selection, feature, plan).map_err(|_| whole)?;
    let mut states = plan
        .input_topologies
        .iter()
        .filter(|s| super::implicit_input_of(s, feature));
    let state = states
        .next()
        .ok_or("its Boolean input topology is missing")?;
    if states.next().is_some() {
        return Err("its Boolean input topology is ambiguous".into());
    }
    let held = state
        .get("bodies")
        .and_then(Value::as_array)
        .ok_or("its Boolean input bodies are missing")?;
    let unique: std::collections::BTreeSet<_> = held.iter().filter_map(Value::as_str).collect();
    if held.len() > 10_000 || unique.len() != held.len() {
        return Err("its input body set repeats an identity; selecting only some input bodies is not supported yet".into());
    }
    Ok(Some(
        json!({"kind":"historical","value":{"state":state.get("id"),"bodies":bodies}}),
    ))
}

/// `output` without its target list, when every pick names a body only by the feature that made
/// it and the stored states neither prove the list nor speak against it. The writer resolves
/// those from the design record or refuses the extrude; it never applies them to every body.
fn without_writer_targets(output: &Value, feature: &str, plan: &Plan) -> Option<Value> {
    let targets = output.pointer("/boolean/targets")?;
    let picks = targets.pointer("/picks/value")?.as_array()?;
    let by_producer = |pick: &Value| {
        super::pick::states_only(pick, super::pick::NAME_AND_WITNESS)
            && pick
                .get("target")
                .is_some_and(|target| super::body::topology_target(target, "body"))
    };
    if kind(targets) != Some("selected")
        || targets.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
        || picks.is_empty()
        || !picks.iter().all(by_producer)
        || boolean_subset(output, feature, plan).is_ok()
        || super::body::producer_picks_refuted(picks, feature, plan)
    {
        return None;
    }
    let mut output = output.clone();
    output
        .get_mut("boolean")?
        .as_object_mut()?
        .remove("targets");
    Some(output)
}

// Keep proof collection and its sole reader on the same exact output contract.
pub(super) fn reads_join_proof(output: &Value) -> bool {
    output
        == &json!({"body":{"kind":"solid"},"boolean":{"kind":"apply",
        "op":{"kind":"join"},"targets":{"kind":"selected","at":{"kind":"input"},
        "picks":{"kind":"unread"}}}})
}

fn named_boolean_op(output: &Value, feature: &str, plan: &Plan) -> Result<&'static str, String> {
    let boolean = output.get("boolean").unwrap_or(&Value::Null);
    if kind(boolean) == Some("apply")
        && boolean
            .pointer("/targets/picks/kind")
            .and_then(Value::as_str)
            == Some("named")
    {
        boolean_subset(output, feature, plan)?;
        let mut unscoped = output.clone();
        if let Some(fields) = unscoped.get_mut("boolean").and_then(Value::as_object_mut) {
            fields.remove("targets");
        }
        return required_op(&unscoped);
    }
    required_op(output)
}

/// A join into the input state whose target picks the source does not state.
pub(super) fn unread_join_output(output: &Value) -> bool {
    output.get("boolean").is_some_and(|boolean| {
        kind(boolean) == Some("apply")
            && boolean.get("op").and_then(kind) == Some("join")
            && boolean
                .pointer("/targets/picks/kind")
                .and_then(Value::as_str)
                == Some("unread")
    })
}

/// The operation of a helical sweep. A join with unread targets follows the extrusion rule:
/// it joins the one body a stored input state holds, and it makes a new body only when the
/// timeline has no earlier possible body producer and no stored input state holds a body. A source
/// without stored states has no empty state to show.
pub(super) fn scoped_op(
    output: &Value,
    feature: &str,
    plan: &Plan,
) -> Result<&'static str, String> {
    let boolean = output.get("boolean").unwrap_or(&Value::Null);
    if boolean.get("targets").is_none() {
        return required_op(output);
    }
    if boolean.get("op").and_then(kind) != Some("join") {
        return Err("its helix target bodies are not supported yet for cut or intersect".into());
    }
    coil_op(output, feature, plan)
}

/// The extrusion rule for a coil, which finds its input states through the plan's index.
pub(super) fn coil_op(output: &Value, feature: &str, plan: &Plan) -> Result<&'static str, String> {
    // A coil or helical sweep row has no target list, so a named list must be the whole input.
    if let Some(targets) = output
        .pointer("/boolean/targets")
        .filter(|targets| targets.pointer("/picks/kind").and_then(Value::as_str) == Some("named"))
    {
        all_input_bodies(targets, feature, plan)?;
    }
    target_op(output, feature, plan, || {
        plan.input_states(feature)
            .filter(move |state| super::implicit_input_of(state, feature))
    })
}

/// An unread join is unambiguous only before any possible body-producing feature.
/// Unknown earlier operations count as possible bodies; never infer emptiness from
/// a failed projection or from missing topology caches.
pub(super) fn extrude_op(
    output: &Value,
    feature: &str,
    plan: &Plan,
) -> Result<&'static str, String> {
    target_op(output, feature, plan, || {
        plan.input_topologies
            .iter()
            .filter(move |state| super::implicit_input_of(state, feature))
    })
}

/// `states` yields every stored input state of `feature`.
fn target_op<'a, I: Iterator<Item = &'a Value>>(
    output: &Value,
    feature: &str,
    plan: &Plan,
    states: impl Fn() -> I,
) -> Result<&'static str, String> {
    let Some(boolean) = output.get("boolean") else {
        return required_op(output);
    };
    if kind(boolean) == Some("apply")
        && boolean
            .pointer("/targets/picks/kind")
            .and_then(Value::as_str)
            == Some("named")
    {
        boolean_subset(output, feature, plan)?;
        let mut unscoped = output.clone();
        if let Some(fields) = unscoped.get_mut("boolean").and_then(Value::as_object_mut) {
            fields.remove("targets");
        }
        return required_op(&unscoped);
    }
    if kind(boolean) == Some("apply") {
        if let Some(op @ ("join" | "cut" | "intersect")) = boolean.get("op").and_then(kind) {
            if boolean.get("targets")
                == Some(&json!({"kind":"selected","at":{"kind":"input"},"picks":{"kind":"unread"}}))
            {
                let mut inputs = states();
                if let (Some(input), None) = (inputs.next(), inputs.next()) {
                    if input
                        .get("bodies")
                        .and_then(Value::as_array)
                        .is_some_and(|bodies| {
                            bodies.len() == 1 && bodies.first().is_some_and(Value::is_string)
                        })
                    {
                        return Ok(match op {
                            "join" => "join",
                            "cut" => "cut",
                            _ => "intersect",
                        });
                    }
                }
            }
        }
    }
    if !unread_join_output(output) {
        return required_op(output);
    }
    if reads_join_proof(output) && plan.proven_joins.contains_key(feature) {
        return Ok("join");
    }
    let refusal = "unread join targets are not supported yet when an earlier body may exist";
    let cached_body = plan.input_states(feature).any(|state| {
        state
            .get("bodies")
            .and_then(Value::as_array)
            .is_some_and(|b| !b.is_empty())
    });
    if !plan.positions.contains_key(feature)
        || plan.after_possible_body.contains(feature)
        || plan.stored_inputs.contains(feature)
        || cached_body
    {
        return Err(refusal.into());
    }
    if output.get("body") != Some(&json!({"kind":"solid"}))
        || boolean
            != &json!({"kind":"apply", "op":{"kind":"join"},
            "targets":{"kind":"selected","at":{"kind":"input"},"picks":{"kind":"unread"}}})
    {
        return Err("unread join targets with these output settings are not supported yet".into());
    }
    Ok("new_body")
}

/// Normalize only a proven first solid; all other operands retain their reader's refusal.
pub(super) fn first_body_output(output: &Value, feature: &str, plan: &Plan) -> Value {
    if reads_join_proof(output) && extrude_op(output, feature, plan) == Ok("new_body") {
        json!({"body":{"kind":"solid"},"boolean":{"kind":"new_body"}})
    } else {
        output.clone()
    }
}

/// Whether the output is a solid. A form the design leaves unstated is left unstated.
fn solid(output: &Value) -> Result<Option<bool>, String> {
    match output.get("body").and_then(kind) {
        None => Ok(None),
        Some("solid") => Ok(Some(true)),
        Some("sheet") => Ok(Some(false)),
        Some(other) => Err(format!("a {other} result is not projected yet")),
    }
}

/// Whether the design states a value: present, and not null or empty.
pub(super) fn stated(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
        _ => true,
    }
}

/// Refuses every stated operand outside `known`, the operand keys the projection understands
/// for the operation. A key in `named` is refused with its own description; any other stated
/// key is refused by name, so an operand added to the design later is refused, not ignored.
pub(super) fn refuse_stated(
    operation: &Value,
    known: &[&str],
    named: &[(&str, &str)],
) -> Result<(), String> {
    let Some(fields) = operation.as_object() else {
        return Err("its operation is malformed".to_owned());
    };
    if operation
        .pointer("/resolution/reason")
        .and_then(Value::as_str)
        == Some("conflicting_identities")
    {
        return Err(super::native_picks::DISAGREEMENT.to_owned());
    }
    for (key, what) in named {
        if fields.get(*key).is_some_and(stated) {
            return Err(format!("it states {what}, which is not projected yet"));
        }
    }
    for (key, value) in fields {
        if !known.contains(&key.as_str()) && stated(value) {
            return Err(format!("it states {key}, which is not projected yet"));
        }
    }
    Ok(())
}

/// The operand keys of an extrusion that the projection reads or ignores by design.
pub(super) const EXTRUDE_KEYS: &[&str] = &[
    "profile",
    "direction",
    "origin",
    "span",
    "draft",
    "output",
    "native_options",
    "source_settings",
    "outside",
    "native",
];

/// The operand keys of a revolution that the projection reads or ignores by design.
pub(super) const REVOLVE_KEYS: &[&str] = &[
    "profile",
    "axis",
    "span",
    "output",
    "native_options",
    "source_settings",
    "native",
];

/// Face profiles retain their input membership proof; sketch profiles retain their carrier.
// Preserve an explicitly native profile as a refusal operand, rather than losing
// the entire extrude and the stored-body fallback diagnostics with it.
fn native_profile(selection: &Value) -> Option<Value> {
    if selection.pointer("/at/kind")?.as_str()? != "input" || selection.get("native").is_some() {
        return None;
    }
    let picks = selection.get("picks")?;
    if kind(picks) != Some("named") {
        return None;
    }
    let picks = payload(picks).as_array()?;
    if picks.len() != 1 {
        return None;
    }
    let pick = picks.first()?;
    // Only the target and the source's name for it: resolved identities, contexts and
    // domains are other operands, which a bare native profile would lose.
    if pick
        .as_object()?
        .keys()
        .any(|key| !matches!(key.as_str(), "target" | "native"))
    {
        return None;
    }
    let text = super::json::native_pick_text(pick)?;
    // Some readers retain the complete historical operand in a native pick.
    // Keep its stored state and fallback names rather than substituting input topology.
    if text.len() <= 100_000 {
        if let Ok(value) = serde_json::from_str::<Value>(text) {
            if kind(&value) == Some("historical_faces")
                && value.pointer("/value/state").is_some_and(Value::is_string)
                && value
                    .pointer("/value/faces")
                    .and_then(Value::as_array)
                    .is_some_and(|faces| {
                        !faces.is_empty()
                            && faces.len() <= 10_000
                            && faces.iter().all(Value::is_string)
                    })
                && value
                    .pointer("/value/native")
                    .and_then(Value::as_array)
                    .is_some_and(|names| {
                        names.len() <= 10_000 && names.iter().all(Value::is_string)
                    })
            {
                return Some(value);
            }
        }
    }
    Some(json!({"kind":"native","value":text}))
}

// A bare feature-result pick names its producer, not a sketch inferred from it.
// Preserve that identity so the mapper checks its earlier active planar mapping.
fn feature_profile(selection: &Value) -> Option<&str> {
    if selection.as_object()?.len() != 2
        || selection.pointer("/at/kind")?.as_str()? != "input"
        || selection.pointer("/picks/kind")?.as_str()? != "named"
    {
        return None;
    }
    let [pick] = selection.pointer("/picks/value")?.as_array()?.as_slice() else {
        return None;
    };
    if !super::pick::states_only(pick, super::pick::NAME_AND_WITNESS) {
        return None;
    }
    let target = pick.get("target")?;
    (kind(target) == Some("feature_result"))
        .then(|| payload(target).as_str())
        .flatten()
}

/// Whether the first pick states only the sketch it lies in, and no pick states a resolution.
fn states_only_a_sketch(selection: &Value) -> bool {
    let Some(picks) = selection.pointer("/picks/value").and_then(Value::as_array) else {
        return false;
    };
    picks.first().is_some_and(|p| {
        p.pointer("/target/value/within/kind")
            .and_then(Value::as_str)
            == Some("sketch")
            && p.pointer("/target/kind").and_then(Value::as_str) == Some("native")
    }) && picks
        .iter()
        .all(|p| p.get("resolved").is_none_or(Value::is_null))
}

/// A surface is swept from curves, which a pick of the sketch alone does not name.
fn refuse_surface_of_unnamed_curves(
    selection: Option<&Value>,
    output: &Value,
) -> Result<(), String> {
    if matches!(solid(output), Ok(Some(false))) && selection.is_some_and(states_only_a_sketch) {
        return Err(
            "its surface profile does not state which sketch curves it uses; this is not supported yet"
                .into(),
        );
    }
    Ok(())
}

// A native token is opaque. Only an explicit within-sketch identity can use
// complete sketch geometry, and the normal carrier proof still applies.
pub(super) fn native_sketch_profile(
    selection: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
) -> Result<Option<Value>, String> {
    // Existing whole-sketch picks can carry trailing native annotations, and stated
    // resolutions and stored historical faces have their own proofs.
    if !states_only_a_sketch(selection)
        || native_profile(selection).is_some_and(|v| kind(&v) == Some("historical_faces"))
    {
        return Ok(None);
    }
    let picks = selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .ok_or("its profile is not a named pick")?;
    if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input") {
        return Err("its profile is read in a state other than its input".into());
    }
    let refusal = "its native sketch profile has an unsupported selection context";
    if picks.len() > 256 {
        return Err(
            "its native sketch profile has more than 256 picks, which is not supported yet".into(),
        );
    }
    if selection != &json!({"at":{"kind":"input"},"picks":{"kind":"named","value":picks}}) {
        return Err(refusal.into());
    }
    let mut normalized = Vec::new();
    for pick in picks {
        if pick.as_object().is_none_or(|p| {
            p.keys()
                .any(|k| !["target", "native", "witness"].contains(&k.as_str()))
        }) {
            return Err(refusal.into());
        }
        let target = pick.get("target").ok_or(refusal)?;
        if target.as_object().is_none_or(|t| t.len() != 2) {
            return Err(refusal.into());
        }
        if kind(target) != Some("native") {
            return Err(refusal.into());
        }
        let value = payload(target);
        if value
            .as_object()
            .is_none_or(|v| v.len() != 1 || !v.contains_key("within"))
        {
            return Err(refusal.into());
        }
        let within = value.get("within").ok_or(refusal)?;
        if kind(within) != Some("sketch") || within.as_object().is_none_or(|w| w.len() != 2) {
            return Err(refusal.into());
        }
        let sketch = payload(within)
            .as_str()
            .and_then(|id| sketches.resolve(id))
            .ok_or("reading this profile sketch reference is not supported yet")?;
        carrier(sketch, feature, plan, sketches)?;
        let region = sketches.native_region(sketch, pick.get("witness"))?;
        let row =
            json!({"target":{"kind":"sketch_region","value":{"sketch":sketch,"region":region}}});
        // Several source names can lie in one region; state it once.
        if !normalized.contains(&row) {
            normalized.push(row);
        }
    }
    Ok(Some(
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":normalized}}),
    ))
}

/// An indirectly named sketch profile restated as ordinary sketch picks.
fn restated_profile(
    selection: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
) -> Result<Option<Value>, String> {
    if let Some(restated) = native_sketch_profile(selection, feature, plan, sketches)? {
        return Ok(Some(restated));
    }
    let resolves_to_a_sketch =
        super::json::rows(selection.get("picks").unwrap_or(&Value::Null), "value").any(|p| {
            super::json::rows(p, "resolved")
                .any(|r| matches!(kind(r), Some("sketch" | "sketch_region" | "sketch_entity")))
        });
    if !resolves_to_a_sketch {
        return Ok(None);
    }
    if super::json::rows(selection.get("picks").unwrap_or(&Value::Null), "value")
        .any(|pick| resolves_outside_its_sketch(pick, sketches))
    {
        return Err(
            "its resolved profile is not in the sketch its pick names; this is not supported yet"
                .into(),
        );
    }
    let Some(super::profile_reference::Resolved::Sketch(mut restated)) =
        super::profile_reference::resolve(selection)?
    else {
        return Ok(None);
    };
    for pick in restated
        .pointer_mut("/picks/value")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let sketch = pick
            .pointer("/target/value/sketch")
            .and_then(Value::as_str)
            .and_then(|id| sketches.resolve(id));
        if let (Some(sketch), Some(region)) = (sketch, pick.pointer_mut("/target/value/region")) {
            *region = sketches.bounded_region(sketch, region)?;
        }
    }
    Ok(Some(restated))
}

/// Whether a pick names one sketch and its stated resolution lies in another.
fn resolves_outside_its_sketch(pick: &Value, sketches: &Sketches<'_>) -> bool {
    let Some(within) = pick
        .pointer("/target/value/within")
        .filter(|w| kind(w) == Some("sketch"))
    else {
        return false;
    };
    let Some(named) = payload(within).as_str().and_then(|id| sketches.resolve(id)) else {
        return false;
    };
    super::json::rows(pick, "resolved").any(|row| {
        let sketch = match kind(row) {
            Some("sketch") => payload(row).as_str().and_then(|id| sketches.resolve(id)),
            Some("sketch_region") => {
                text(payload(row), "sketch").and_then(|id| sketches.resolve(id))
            }
            Some("sketch_entity") => payload(row).as_str().and_then(|id| sketches.sketch_of(id)),
            _ => None,
        };
        sketch.is_some_and(|sketch| sketch != named)
    })
}

pub(super) fn swept_profile(
    selection: Option<&Value>,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
) -> Result<(Value, Vec<String>), String> {
    if let Some(selected) = plan.spatial_profiles.selection(feature, plan) {
        return selected;
    }
    if let Some(producer) = selection.and_then(feature_profile) {
        return Ok((
            json!({"kind":"feature","value":producer}),
            vec![producer.to_owned()],
        ));
    }
    if let Some(restated) = selection
        .map(|s| restated_profile(s, feature, plan, sketches))
        .transpose()?
        .flatten()
    {
        return swept_profile(Some(&restated), feature, plan, sketches);
    }
    if let Some(native) = selection.and_then(native_profile) {
        return Ok((native, Vec::new()));
    }
    if selection
        .and_then(|v| v.pointer("/picks/value"))
        .and_then(Value::as_array)
        .is_some_and(|picks| picks.iter().any(|pick| pick.get("resolved").is_some()))
    {
        return Ok((
            super::body::historical(selection, feature, plan)?,
            Vec::new(),
        ));
    }
    let (sketch, carrier) = profile(selection, feature, plan, sketches)?;
    let selection = sketches.profile_selection(selection.unwrap_or(&Value::Null), sketch)?;
    let mut selected = sketches.selected(&selection, sketch);
    // A failed boundary proof is not an editable sweep operand. Retain its
    // specific refusal instead of counting the feature as successfully projected.
    if let Some(region) = selected
        .pointer("/value/regions")
        .and_then(Value::as_array)
        .and_then(|regions| {
            regions
                .iter()
                .find(|region| kind(region) == Some("unresolved"))
        })
    {
        return Err(region
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("its selected region boundary is not resolved")
            .to_owned());
    }

    // Complete, hole-free boundaries use the legacy profile mapper's nesting proof,
    // regardless of the curve kinds. Trimmed regions retain their boundary proof.
    selected = super::sketch::whole_loops_as_profiles(selected);
    Ok((selected, vec![carrier.to_owned()]))
}

/// One selected region that states no hole, or one selected whole loop, has no
/// inner loop to taper. Other profiles still need a stated hole policy.
fn draft_profile_has_no_holes(profile: &Value) -> bool {
    let profile = if kind(profile) == Some("planar") {
        payload(profile)
    } else {
        profile
    };
    match kind(profile) {
        Some("sketch_profiles") => profile
            .pointer("/value/profiles")
            .and_then(Value::as_array)
            .is_some_and(|profiles| {
                profiles.len() == 1 && profiles.first().and_then(Value::as_u64).is_some()
            }),
        // Several regions can nest into a ring, so only one is proven.
        Some("sketch_regions") => profile
            .pointer("/value/regions")
            .and_then(Value::as_array)
            .is_some_and(|regions| {
                let [region] = regions.as_slice() else {
                    return false;
                };
                let holes = match kind(region) {
                    Some("loops") => region.get("holes"),
                    Some("trimmed") => region.get("hole_boundaries"),
                    _ => None,
                };
                holes.and_then(Value::as_array).is_some_and(Vec::is_empty)
            }),
        _ => false,
    }
}

/// Restates an extrude's taper on the sides of its projected extent.
fn extrude_draft(
    draft: &Value,
    span: Option<&Value>,
    row: &mut Map<String, Value>,
    binder: &Binder<'_>,
) -> Result<(), String> {
    const UNSUPPORTED: &str =
        "this taper's neutral plane, inner loops, or span is not supported yet";
    let _: cadmpeg_ir::design::ops::swept::ExtrudeDraft = serde_json::from_value(draft.clone())
        .map_err(|error| format!("its taper is not completely readable: {error}"))?;
    if draft.get("neutral").and_then(Value::as_str) != Some("origin") {
        return Err(UNSUPPORTED.into());
    }
    match draft.pointer("/holes/kind").and_then(Value::as_str) {
        Some("with_region") => {}
        Some("with_outer") => {
            row.insert("inner_wire_taper".into(), json!("same_as_outer"));
        }
        None if row.get("profile").is_some_and(draft_profile_has_no_holes) => {}
        _ => return Err(UNSUPPORTED.into()),
    }
    // CADIR's positive draft narrows material; the writer's positive taper grows it
    // outward. Convert the convention once for each travel side.
    let angle = |key: &str| {
        draft
            .get(key)
            .map(|value| binder.number(value).map(|angle| 0.0 - angle))
            .transpose()
    };
    let (to_end, to_start) = (angle("end")?, angle("start")?);
    let span = span.ok_or(UNSUPPORTED)?;
    let from_start = span.pointer("/end/kind").and_then(Value::as_str) == Some("at_origin");
    let extent = row
        .get_mut("extent")
        .and_then(Value::as_object_mut)
        .ok_or(UNSUPPORTED)?;
    let drafted = |side: Option<Value>, angle: f64| -> Result<Value, String> {
        let mut side = side.ok_or(UNSUPPORTED)?;
        side.as_object_mut()
            .ok_or(UNSUPPORTED)?
            .insert("draft".into(), json!(angle));
        Ok(side)
    };
    match extent.get("kind").and_then(Value::as_str) {
        Some("one_sided") => {
            if !from_start
                && span.pointer("/end/kind").and_then(Value::as_str) == Some("amount")
                && binder.number(span.pointer("/end/value").ok_or(UNSUPPORTED)?)? <= 0.0
            {
                return Err("a taper against the profile normal is not supported yet".into());
            }
            let angle = if from_start { to_start } else { to_end };
            let side = drafted(
                extent.remove("side"),
                angle.ok_or("its taper angle is not resolved")?,
            )?;
            extent.insert("side".into(), side);
        }
        Some("symmetric") => {
            let angle = to_end.ok_or("its taper angle is not resolved")?;
            let side = extent.remove("side");
            // Two unbounded ends that each state a taper stay independent sides.
            match to_start {
                Some(other) if span.get("kind").and_then(Value::as_str) == Some("between") => {
                    extent.insert("kind".into(), json!("two_sided"));
                    extent.insert("first".into(), drafted(side.clone(), angle)?);
                    extent.insert("second".into(), drafted(side, other)?);
                }
                _ => {
                    extent.insert("side".into(), drafted(side, angle)?);
                }
            }
        }
        Some("two_sided") => {
            let first = drafted(extent.remove("first"), to_end.unwrap_or(0.0))?;
            let second = drafted(extent.remove("second"), to_start.unwrap_or(0.0))?;
            extent.insert("first".into(), first);
            extent.insert("second".into(), second);
        }
        _ => return Err(UNSUPPORTED.into()),
    }
    Ok(())
}

/// Name the unsupported wire variant and schema fields, without operand values.
pub(super) fn extrusion_direction_refusal(direction: &Value) -> String {
    let fields = |value: &Value| {
        let mut names = value
            .as_object()
            .map(|fields| fields.keys().map(String::as_str).collect::<Vec<_>>())
            .unwrap_or_default();
        names.sort_unstable();
        names.join(", ")
    };
    format!(
        "its extrusion direction kind {} is not supported yet (fields: [{}]; payload fields: [{}])",
        kind(direction).unwrap_or("unstated"),
        fields(direction),
        fields(payload(direction)),
    )
}

/// Normalize without overflowing or underflowing the source vector's length.
fn extrusion_unit(v: [f64; 3]) -> Result<[f64; 3], String> {
    if !v.iter().all(|part| part.is_finite()) {
        return Err("its extrusion vector or profile normal is not supported yet".into());
    }
    let scale = v
        .iter()
        .fold(0.0_f64, |largest, part| largest.max(part.abs()));
    if scale == 0.0 {
        return Err("its extrusion vector or profile normal is not supported yet".into());
    }
    let scaled = v.map(|part| part / scale);
    let [x, y, z] = scaled;
    let length = x.hypot(y).hypot(z);
    Ok(scaled.map(|part| part / length))
}

fn extrude(
    operation: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Projection {
    // The mapper nests closed sketch loops alternately, matching this explicit rule.
    let mut operation = operation.clone();
    if operation.get("loops").and_then(Value::as_str) == Some("alternate") {
        if let Some(fields) = operation.as_object_mut() {
            fields.remove("loops");
        }
    }
    let operation = &operation;
    if let Some(mode) = operation.get("mode").filter(|v| !v.is_null()) {
        let name = mode.as_str().or_else(|| kind(mode)).unwrap_or("unresolved");
        return Err(format!(
            "its extrusion mode {name:.80} is not supported yet; its equivalence to a SolidCraft extrusion is not established"
        ));
    }
    refuse_stated(
        operation,
        EXTRUDE_KEYS,
        &[
            ("loops", "a loop nesting"),
            ("fit", "a profile fit"),
            ("sheet_cut", "a sheet cut"),
        ],
    )?;
    let output = operation.get("output").unwrap_or(&Value::Null);
    refuse_surface_of_unnamed_curves(operation.get("profile"), output)?;
    // A profile the source did not read is an unresolved profile, as for a revolve: the
    // mapper names it, and may stand in the stored result when the source proves the sketch
    // absent from its design.
    let (selected, dependencies) = match operation.get("profile") {
        Some(profile)
            if profile.pointer("/picks/kind").and_then(Value::as_str) == Some("unread") =>
        {
            (json!({"kind": "unresolved"}), Vec::new())
        }
        profile => swept_profile(profile, feature, plan, sketches)?,
    };
    let mut row = Map::new();
    if let Some(outside) = operation.get("outside") {
        row.insert("outside".to_owned(), outside.clone());
    }
    row.insert(
        "profile".to_owned(),
        // Spatial sections must reach the writer's source-body confirmation
        // path as spatial operands. A planar wrapper hides that requirement
        // from history admission even though the extrude mapper unwraps it.
        if kind(&selected) == Some("spatial_sketch_profiles") {
            selected
        } else {
            json!({"kind": "planar", "value": selected})
        },
    );
    // The model row cannot leave a direction or a start out; what the design does not state
    // is written as the row's own unresolved state, which the mapper refuses by name.
    row.insert("start".to_owned(), json!({"kind": "unresolved"}));
    let mut reversed = match operation.get("direction") {
        None => None,
        Some(direction) if kind(direction) == Some("profile_normal") => {
            match direction.get("reversed").map(literal) {
                None => Some(false),
                Some(Some(Value::Bool(state))) => Some(*state),
                Some(_) => {
                    return Err(
                        "its direction is bound to a parameter, which is not projected yet"
                            .to_owned(),
                    )
                }
            }
        }
        Some(direction) if kind(direction) == Some("along") => {
            // Resolve by sketch identity using the same frame as the profile mapper.
            let stated = operation.get("profile");
            let restated = stated
                .map(|s| restated_profile(s, feature, plan, sketches))
                .transpose()?
                .flatten();
            let (sketch, _) = profile(restated.as_ref().or(stated), feature, plan, sketches)?;
            let normal = sketches
                .normal(sketch)
                .ok_or("its profile normal is not resolved")?;
            let travel = direction
                .pointer("/direction/resolved")
                .and_then(vector)
                .ok_or("its extrusion vector is not resolved")?;
            let normal = extrusion_unit(normal)?;
            let travel = extrusion_unit(travel)?;
            let dot: f64 = normal.iter().zip(travel).map(|(a, b)| a * b).sum();
            // The design projector has no shared angular tolerance. Permit only
            // roundoff near parallel unit vectors, with a dot-product error of 1e-12.
            if dot.abs() >= 1.0 - 1e-12 {
                Some(dot < 0.0)
            } else {
                let angle = dot.clamp(-1.0, 1.0).acos().to_degrees();
                return Err(format!(
                    "its extrusion direction kind along is {angle:.9} degrees from the profile normal; oblique extrusion is not supported yet"
                ));
            }
        }
        Some(direction) => return Err(extrusion_direction_refusal(direction)),
    };
    match operation.get("origin") {
        None => {}
        Some(origin) if kind(origin) == Some("profile_plane") => {
            row.insert("start".to_owned(), json!({"kind": "profile_plane"}));
        }
        Some(origin) if kind(origin) == Some("faces") => {
            let origin = payload(origin);
            refuse_stated(origin, &["faces", "offset"], &[])?;
            let face = extent::faces(origin.get("faces"), feature, plan)?;
            let offset = origin
                .get("offset")
                .map(|v| binder.number(v))
                .transpose()?
                .unwrap_or(0.0);
            row.insert(
                "start".to_owned(),
                json!({"kind":"from_face","face":face,"offset":offset}),
            );
        }
        Some(origin) if kind(origin) == Some("plane") => {
            row.insert(
                "start".to_owned(),
                json!({"kind":"from_plane","plane":extent::plane(payload(origin))?}),
            );
        }
        Some(origin) if kind(origin) == Some("offset") => {
            let offset = binder.number(payload(origin))?;
            // CADIR measures the origin along the stated direction; the model view
            // measures it along the sketch normal. Do this before a span against
            // the direction reverses travel: that does not move the origin.
            let offset = match reversed {
                Some(true) => -offset,
                Some(false) => offset,
                // Preserve the existing unresolved-direction refusal in the mapper.
                None => offset,
            };
            row.insert(
                "start".to_owned(),
                json!({"kind": "offset_profile_plane", "offset": offset}),
            );
        }
        Some(_) => {
            return Err(
                "its origin is not the profile plane, which is all that is projected yet"
                    .to_owned(),
            )
        }
    }
    if let Some(span) = operation.get("span") {
        let (extent, against) = extent::extrude_selected(span, binder, |selection| {
            extent::faces(Some(selection), feature, plan)
        })?;
        row.insert("extent".to_owned(), extent);
        if against {
            let Some(state) = reversed else {
                return Err(
                    "its direction is not stated, so a span against it cannot be placed".to_owned(),
                );
            };
            reversed = Some(!state);
        }
    }
    if let Some(draft) = operation.get("draft") {
        extrude_draft(draft, operation.get("span"), &mut row, binder)?;
    }
    match reversed {
        Some(true) => {
            row.insert(
                "direction".to_owned(),
                json!({"kind": "reversed_profile_normal"}),
            );
        }
        Some(false) => {
            row.insert("direction".to_owned(), json!({"kind": "profile_normal"}));
        }
        None => {
            row.insert("direction".to_owned(), json!({"kind": "unresolved"}));
        }
    }
    let by_writer = without_writer_targets(output, feature, plan);
    let output = by_writer.as_ref().unwrap_or(output);
    row.insert("op".to_owned(), json!(extrude_op(output, feature, plan)?));
    match boolean_subset(output, feature, plan)? {
        Some(targets) => {
            row.insert("targets".into(), targets);
        }
        // Tells the writer that a named list was proven to be the whole input, so it does
        // not read the list again from the design record.
        None if output
            .pointer("/boolean/targets/picks/kind")
            .and_then(Value::as_str)
            == Some("named") =>
        {
            row.insert("every_input_body".into(), json!(true));
        }
        None => {}
    }
    if let Some(solid) = solid(output)? {
        row.insert("solid".to_owned(), json!(solid));
    }
    if !row.contains_key("extent") {
        return Err("it states no extent".to_owned());
    }
    Ok((json!({"kind": "extrude", "value": row}), dependencies))
}

fn revolve(
    operation: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Projection {
    // The mapper nests closed sketch loops alternately, matching this explicit rule.
    let mut operation = operation.clone();
    if operation.get("loops").and_then(Value::as_str) == Some("alternate") {
        if let Some(fields) = operation.as_object_mut() {
            fields.remove("loops");
        }
    }
    let operation = &operation;
    refuse_stated(
        operation,
        REVOLVE_KEYS,
        &[("loops", "a loop nesting"), ("fit", "a profile fit")],
    )?;
    refuse_surface_of_unnamed_curves(
        operation.get("profile"),
        operation.get("output").unwrap_or(&Value::Null),
    )?;
    let (selected, mut dependencies) = match operation.get("profile") {
        Some(profile)
            if profile.pointer("/picks/kind").and_then(Value::as_str) != Some("unread") =>
        {
            swept_profile(Some(profile), feature, plan, sketches)?
        }
        _ => (json!({"kind":"unresolved"}), Vec::new()),
    };
    let output = operation.get("output").unwrap_or(&Value::Null);
    let mut construction = Map::new();
    if let Some(settings) = operation.get("source_settings").and_then(Value::as_object) {
        for key in [
            "face_maker_class",
            "fuse_order",
            "allow_multi_profile_faces",
        ] {
            if let Some(setting) = settings.get(&format!("freecad:{key}")) {
                let value = setting
                    .get("value")
                    .and_then(literal)
                    .ok_or("its revolve construction option is not resolved")?;
                construction.insert(key.to_owned(), value.clone());
            }
        }
    }
    // A revolve names its profile without the planar wrapper an extrude puts around it.
    construction.insert("profile".to_owned(), selected);
    if let Some(axis) = operation.get("axis") {
        // The design states a construction; only what it resolved to is read.
        let resolved = axis.get("resolved");
        let origin = resolved
            .and_then(|axis| axis.get("origin"))
            .and_then(vector);
        let direction = resolved
            .and_then(|axis| axis.get("direction"))
            .and_then(vector);
        if let (Some(origin), Some(direction)) = (origin, direction) {
            let mut projected = json!({"origin": xyz(origin), "direction": xyz(direction)});
            if let Some(inputs) = axis.get("inputs").and_then(Value::as_array) {
                if let [input] = inputs.as_slice() {
                    if input.pointer("/role/subject").and_then(Value::as_str) == Some("whole")
                        && input.pointer("/role/relation/kind").and_then(Value::as_str)
                            == Some("coincident")
                        && input.pointer("/reference/kind").and_then(Value::as_str) == Some("picks")
                        && input
                            .pointer("/reference/value/picks/value")
                            .and_then(Value::as_array)
                            .is_some_and(|picks| {
                                !picks.is_empty()
                                    && picks.iter().all(|pick| {
                                        pick.pointer("/target/kind").and_then(Value::as_str)
                                            == Some("sketch_entity")
                                    })
                            })
                    {
                        let selection = input
                            .pointer("/reference/value")
                            .ok_or("its axis selection is missing")?;
                        let (sketch, carrier) = profile(Some(selection), feature, plan, sketches)
                            .map_err(|reason| {
                            format!("its revolve axis sketch reference is not projected: {reason}")
                        })?;
                        if !dependencies.iter().any(|id| id == carrier) {
                            dependencies.push(carrier.to_owned());
                        }
                        let picks = selection
                            .pointer("/picks/value")
                            .and_then(Value::as_array)
                            .ok_or("its axis curves are missing")?;
                        let curves: Result<Vec<_>, _> = picks
                            .iter()
                            .map(|pick| {
                                if pick.pointer("/target/kind").and_then(Value::as_str)
                                    != Some("sketch_entity")
                                {
                                    return Err("its axis does not name sketch curves");
                                }
                                pick.pointer("/target/value")
                                    .cloned()
                                    .ok_or("its axis curve is missing")
                            })
                            .collect();
                        let curves = curves?;
                        if let Some(object) = projected.as_object_mut() {
                            object.insert(
                                "reference".to_owned(),
                                json!({"kind":"sketch_curves","value":{"sketch":sketch,"curves":curves}}),
                            );
                        }
                    }
                }
            }
            construction.insert("axis".to_owned(), projected);
        }
    }
    if let Some(span) = operation.get("span") {
        construction.insert("extent".to_owned(), extent::revolve(span, binder)?);
    }
    if let Some(solid) = solid(output)? {
        construction.insert("solid".to_owned(), json!(solid));
    }
    if let Some(missing) = ["profile", "axis", "extent"].into_iter().find(|key| {
        construction
            .get(*key)
            .is_none_or(|v| kind(v) == Some("unresolved"))
    }) {
        construction.insert("kind".into(), json!(missing));
    }
    let mut row = Map::new();
    row.insert(
        "construction".to_owned(),
        json!({"kind": if construction.get("profile").is_some_and(|p| kind(p) != Some("unresolved")) && construction.contains_key("axis") && construction.contains_key("extent") {"resolved"} else {"unresolved"}, "value": construction}),
    );
    let output = first_body_output(output, feature, plan);
    row.insert(
        "op".to_owned(),
        json!(named_boolean_op(&output, feature, plan)?),
    );
    if let Some(targets) = boolean_subset(&output, feature, plan)? {
        row.insert("targets".into(), targets);
    }
    Ok((json!({"kind": "revolve", "value": row}), dependencies))
}

/// Every blend container uses the same corner semantics, including controls, sets,
/// sections and legacy groups. Validate before admitting the field through its gate.
fn refuse_blend_stated(
    kind: &str,
    operation: &Value,
    known: &[&str],
    named: &[(&str, &str)],
) -> Result<(), String> {
    if let Some(style) = operation.get("corner_style").filter(|v| !v.is_null()) {
        // SolidCraft's ordinary fillet already uses rolling-ball corners.
        // Keep other corner treatments explicit rather than silently dropping them.
        match (kind, super::json::kind(style)) {
            ("fillet", Some("rolling_ball")) => {}
            ("fillet", Some("setback")) => {
                return Err("setback fillet corners are not supported yet".into());
            }
            _ => return Err("its corner style is not supported yet".into()),
        }
    }
    let mut known = known.to_vec();
    known.push("corner_style");
    refuse_stated(operation, &known, named)
}

/// Whether a reference selection identifies no face at all: its picks are unread, or each
/// is the source's own record, with no face target, resolved face or witness.
fn unidentified(reference: &Value) -> bool {
    match reference.get("picks").and_then(super::json::kind) {
        Some("unread") => true,
        Some("named") => reference
            .pointer("/picks/value")
            .and_then(Value::as_array)
            .filter(|picks| !picks.is_empty() && picks.len() <= 10_000)
            .is_some_and(|picks| {
                picks.iter().all(|pick| {
                    pick.get("target").and_then(super::json::kind) == Some("native")
                        && ["resolved", "witness"]
                            .iter()
                            .all(|key| pick.get(*key).is_none_or(Value::is_null))
                })
            }),
        _ => false,
    }
}

/// Preserve resolved blend groups; never infer historical picks from the final body.
fn blend(
    kind: &str,
    operation: &Value,
    feature: &str,
    topologies: &[Value],
    unevaluated: bool,
    binder: &Binder<'_>,
) -> Projection {
    if let Some(propagation) = operation.pointer("/source_settings/dutchman:tangent_propagation") {
        if !matches!(
            propagation.pointer("/value/value").and_then(Value::as_str),
            Some("off" | "resolved")
        ) {
            return Err("its tangent propagation is not a resolved complete edge list yet".into());
        }
    }
    // Current cadmpeg writes typed sets; normalize only the operands this reader
    // can represent, then use the same topology and dimension checks below.
    if let Some(sets) = operation.get("sets").and_then(Value::as_array) {
        refuse_blend_stated(
            kind,
            operation,
            &[
                "sets",
                "controls",
                "corner_style",
                "native_options",
                "source_settings",
            ],
            &[],
        )?;
        if let Some(controls) = operation.get("controls") {
            let mut known = vec!["corners", "limits", "transitions"];
            // The source's default edge overflow is what SolidCraft's ordinary fillet does.
            if controls.get("overflow").and_then(super::json::kind) == Some("default") {
                known.push("overflow");
            }
            refuse_blend_stated(kind, controls, &known, &[])?;
            for field in ["corners", "limits", "transitions"] {
                if controls
                    .get(field)
                    .and_then(Value::as_array)
                    .is_some_and(|v| !v.is_empty())
                {
                    return Err(format!("its blend {field} are not supported yet"));
                }
            }
        }
        let mut groups = Vec::new();
        let mut flip = None;
        for set in sets {
            if kind == "fillet" {
                match super::json::kind(set) {
                    Some("faces") => return Err("face fillets are not supported yet".into()),
                    Some("full_round") => {
                        return Err("full-round fillets are not supported yet".into());
                    }
                    _ => {}
                }
            }
            let mut row =
                json!({"edges": set.get("edges").ok_or("its input edges are not given")?});
            let size = if kind == "fillet" {
                refuse_blend_stated(kind, set, &["kind", "edges", "section", "hold"], &[])?;
                if super::json::kind(set) != Some("edges") {
                    return Err("face blends are not supported yet".into());
                }
                if set
                    .get("hold")
                    .and_then(Value::as_array)
                    .is_some_and(|v| v.iter().any(|v| !v.is_null()))
                {
                    return Err("held blends are not supported yet".into());
                }
                let section = set.get("section").ok_or("its blend section is missing")?;
                refuse_blend_stated(kind, section, &["size", "weight", "profile"], &[])?;
                if section
                    .get("profile")
                    .is_some_and(|v| super::json::kind(v) != Some("circular"))
                {
                    return Err("its blend profile is not supported yet".into());
                }
                if let Some(weight) = section.get("weight") {
                    if let Some(map) = row.as_object_mut() {
                        map.insert("tangency_weight".to_owned(), weight.clone());
                    }
                }
                section.get("size").ok_or("its blend size is missing")?
            } else {
                refuse_blend_stated(kind, set, &["edges", "size", "flip", "reference"], &[])?;
                if let Some(reference) = set.get("reference") {
                    // The first distance lies on the reference face, or on the other face of
                    // each edge when the set flips. Keep the faces the input topology proves;
                    // the writer decides whether SolidCraft's faces and the source's body agree.
                    const UNPROVEN: &str = "its chamfer reference face is not supported yet: SolidCraft has no reference-face selector for distance2 or angle; flip only switches the face facing most upward and the other face";
                    if unidentified(reference) {
                        // Nothing to hold the source's body against: the writer takes only
                        // the order that body shows.
                        refuse_stated(reference, &["at", "picks", "native"], &[])
                            .map_err(|why| format!("{UNPROVEN}; here, {why}"))?;
                        if let Some(map) = row.as_object_mut() {
                            map.insert("reference".to_owned(), json!({"kind":"unread"}));
                        }
                    } else {
                        let faces =
                            extent::input_faces(reference, feature, topologies).map_err(|why| {
                                let why = why
                                    .replace("extent face", "reference face")
                                    .replace("its extent", "its reference face");
                                format!("{UNPROVEN}; here, {why}")
                            })?;
                        let flip = match set.get("flip") {
                            None => false,
                            Some(value) => {
                                literal(value).and_then(Value::as_bool).ok_or_else(|| {
                                    format!("{UNPROVEN}; here, its flip is bound to a parameter")
                                })?
                            }
                        };
                        if let Some(map) = row.as_object_mut() {
                            map.insert("reference".to_owned(), faces);
                            map.insert("reference_flip".to_owned(), json!(flip));
                        }
                    }
                } else if let Some(value) = set.get("flip") {
                    if flip.as_ref().is_some_and(|previous| previous != value) {
                        return Err("different chamfer directions are not supported yet".into());
                    }
                    flip = Some(value.clone());
                }
                set.get("size").ok_or("its blend size is missing")?
            };
            let dimension = match super::json::kind(size) {
                Some("radius") => json!({"kind":"constant","radius":payload(size)}),
                Some("chord") => json!({"kind":"chordal","chord_length":payload(size)}),
                Some("distance") => json!({"kind":"distance","distance":payload(size)}),
                Some("distances") => {
                    json!({"kind":"two_distances","first":payload(size).get("first"),"second":payload(size).get("second")})
                }
                Some("distance_angle") => {
                    json!({"kind":"distance_angle","distance":payload(size).get("distance"),"angle":payload(size).get("angle")})
                }
                Some("native") if kind == "fillet" => {
                    return Err(super::json::kind_reason(
                        "fillets other than constant-radius or chord-length are not supported yet",
                        payload(size).as_str(),
                    ))
                }
                Some("offsets") if kind == "fillet" => {
                    if section_weight(set, binder)? != Some(1.0) {
                        return Err("two-offset fillets without a tangency weight of 1 are not supported yet".into());
                    }
                    json!({"kind":"asymmetric","offset_one":payload(size).get("first"),"offset_two":payload(size).get("second")})
                }
                Some("variable") if kind == "fillet" => {
                    // Keep the typed stations, including their source start selection
                    // and interpolation, for the second pass below to evaluate.
                    json!({"kind":"variable", "stations":payload(size)})
                }
                _ => return Err("its blend dimension law is not supported yet".into()),
            };
            if let Some(map) = row.as_object_mut() {
                map.insert(
                    (if kind == "fillet" { "radius" } else { "spec" }).to_owned(),
                    dimension,
                );
            }
            groups.push(row);
        }
        let mut normalized = json!({"groups":groups});
        if let Some(flip) = flip {
            if let Some(map) = normalized.as_object_mut() {
                map.insert("flip_direction".to_owned(), flip);
            }
        }
        return blend(kind, &normalized, feature, topologies, unevaluated, binder);
    }
    refuse_blend_stated(
        kind,
        operation,
        &[
            "groups",
            "corner_style",
            "flip_direction",
            "native_options",
            "source_settings",
        ],
        &[("setbacks", "vertex setbacks, which are not supported yet")],
    )?;
    let groups = operation
        .get("groups")
        .and_then(Value::as_array)
        .filter(|groups| !groups.is_empty() && groups.len() <= 256)
        .ok_or("its edge groups are missing or exceed the blend limit")?;
    let mut rows = Vec::new();
    for group in groups {
        refuse_blend_stated(
            kind,
            group,
            &[
                "edges",
                "radius",
                "spec",
                "tangency_weight",
                "reference",
                "reference_flip",
            ],
            &[("setbacks", "vertex setbacks, which are not supported yet")],
        )?;
        let edges = group.get("edges").ok_or("its input edges are not given")?;
        let mut row = group
            .as_object()
            .ok_or("its edge group is malformed")?
            .clone();
        // The accepted corner default is already represented by SolidCraft's fillet.
        row.remove("corner_style");
        let carried = unevaluated
            .then(|| carrier_edges(edges))
            .flatten()
            .transpose()?;
        let edges = match carried {
            Some(edges) => edges,
            None => super::unresolved_topology(
                blend_edges(edges, feature, topologies),
                Some(edges),
                "edges",
            )?,
        };
        row.insert("edges".to_owned(), edges);
        let key = if kind == "fillet" { "radius" } else { "spec" };
        let dimension = group
            .get(key)
            .ok_or_else(|| format!("its {key} is not given"))?;
        let fields: &[&str] = match super::json::kind(dimension) {
            Some("constant") if kind == "fillet" => &["radius"],
            Some("chordal") if kind == "fillet" => &["chord_length"],
            Some("distance") if kind == "chamfer" => &["distance"],
            Some("two_distances") if kind == "chamfer" => &["first", "second"],
            Some("distance_angle") if kind == "chamfer" => &["distance", "angle"],
            Some("asymmetric") if kind == "fillet" => &["offset_one", "offset_two"],
            Some("variable") if kind == "fillet" => &[],
            _ => return Err("its blend dimension law is not supported yet".to_owned()),
        };
        let mut converted = dimension
            .as_object()
            .ok_or("its blend dimension is malformed")?
            .clone();
        for field in fields {
            let value = dimension
                .get(*field)
                .ok_or("its blend dimension is missing")?;
            converted.insert((*field).to_owned(), json!(binder.number(value)?));
        }
        if super::json::kind(dimension) == Some("variable") {
            let stations = dimension
                .get("stations")
                .ok_or("its variable radius stations are missing")?;
            converted.insert(
                "stations".to_owned(),
                variable_stations(stations, group.get("edges"), binder)?,
            );
        }
        row.insert(key.to_owned(), Value::Object(converted));
        if let Some(weight) = group.get("tangency_weight").filter(|v| !v.is_null()) {
            row.insert("tangency_weight".to_owned(), json!(binder.number(weight)?));
        }
        rows.push(row);
    }
    let mut result = Map::new();
    result.insert("groups".to_owned(), json!(rows));
    if let Some(flip) = operation.get("flip_direction") {
        result.insert(
            "flip_direction".to_owned(),
            literal(flip)
                .filter(|v| v.is_boolean())
                .ok_or("its chamfer direction is bound to a parameter, which is not projected yet")?
                .clone(),
        );
    } else if kind == "chamfer" {
        // The history row always states the chamfer side; an unstated one is not reversed.
        result.insert("flip_direction".to_owned(), json!(false));
    }
    Ok((json!({"kind": kind, "value": result}), Vec::new()))
}

fn section_weight(set: &Value, binder: &Binder<'_>) -> Result<Option<f64>, String> {
    set.pointer("/section/weight")
        .map(|weight| binder.number(weight))
        .transpose()
}

/// A variable radius law with its station fractions and radii evaluated and its stated start
/// named by vertex. The stations keep their source order and placement form.
fn variable_stations(
    stations: &Value,
    edges: Option<&Value>,
    binder: &Binder<'_>,
) -> Result<Value, String> {
    let mut out = stations
        .as_object()
        .ok_or("its variable radius stations are malformed")?
        .clone();
    if let Some(points) = out.get_mut("points").and_then(Value::as_array_mut) {
        if points.len() > 256 {
            return Err("its variable radius stations exceed the blend limit".into());
        }
        for point in points {
            if let Some(fraction) = point
                .pointer_mut("/at/value/fraction")
                .filter(|v| !v.is_null())
            {
                let number = binder.number(fraction)?;
                *fraction = json!(number);
            }
            if let Some(value) = point.get_mut("value").filter(|v| !v.is_null()) {
                let number = binder.number(value)?;
                *value = json!(number);
            }
        }
    }
    if let Some(start) = out.get_mut("chain_start").filter(|v| !v.is_null()) {
        // An unresolved start stays stated, so the writer can tell it from a missing one.
        let vertex = stated_vertex(start, edges);
        *start = match vertex {
            Some(vertex) => json!({"vertex": vertex}),
            None => json!({}),
        };
    }
    Ok(Value::Object(out))
}

/// The one vertex a chain start picks, in the same state as the set's edges.
fn stated_vertex(start: &Value, edges: Option<&Value>) -> Option<String> {
    if start.get("at")? != edges?.get("at")? {
        return None;
    }
    let picks = start
        .pointer(match start.pointer("/picks/kind")?.as_str()? {
            "named" => "/picks/value",
            "rule" => "/picks/value/resolved",
            _ => return None,
        })?
        .as_array()?;
    let [pick] = picks.as_slice() else {
        return None;
    };
    if ["context", "domain"]
        .iter()
        .any(|key| pick.get(*key).is_some_and(|v| !v.is_null()))
    {
        return None;
    }
    if let Some(rows) = pick.get("resolved").and_then(Value::as_array) {
        let mut vertices = rows.iter().filter(|row| kind(row) == Some("vertex"));
        if let Some(row) = vertices.next() {
            return match vertices.next() {
                Some(_) => None,
                None => payload(row).as_str().map(str::to_owned),
            };
        }
    }
    let target = pick.get("target")?;
    (kind(target) == Some("vertex"))
        .then(|| payload(target).as_str().map(str::to_owned))
        .flatten()
}

/// The picks a blend selection states, in source order. A rule's cached result is used when
/// it is stated. Without one, only seeds of an explicit rule with propagation off are the
/// edges themselves; a rule whose result the source does not state is refused by name. A pick
/// that is an alias of another in the same selection adds no edge; one that did not resolve
/// is refused.
fn blend_picks(selection: &Value) -> Result<Vec<&Value>, String> {
    const EMPTY: &str = "its input edge selection is empty or exceeds the blend limit";
    let value = selection.pointer("/picks/value");
    let listed = if selection.pointer("/picks/kind").and_then(Value::as_str) == Some("rule") {
        let stated = value
            .and_then(|rule| rule.get("resolved"))
            .and_then(Value::as_array)
            .filter(|picks| !picks.is_empty());
        match stated {
            Some(picks) => picks.iter().collect(),
            None => rule_seeds(value)?,
        }
    } else {
        value
            .and_then(Value::as_array)
            .ok_or(EMPTY)?
            .iter()
            .collect()
    };
    if listed.is_empty() || listed.len() > 256 {
        return Err(EMPTY.to_owned());
    }
    let mut picks = Vec::new();
    for pick in listed {
        match pick.pointer("/resolution/kind").and_then(Value::as_str) {
            None => picks.push(pick),
            Some("alias") => {}
            Some("unresolved") => {
                if pick.pointer("/resolution/reason").and_then(Value::as_str)
                    == Some("different_evaluation")
                {
                    return Err("its resolved historical input topology is missing".to_owned());
                }
                if pick.pointer("/resolution/reason").and_then(Value::as_str)
                    == Some("conflicting_identities")
                {
                    return Err(super::native_picks::DISAGREEMENT.to_owned());
                }
                return Err("one of its edge picks did not resolve to a single edge in its input state, which is not supported yet".to_owned());
            }
            Some(_) => {
                return Err(
                    "one of its edge picks has a resolution that is not supported yet".to_owned(),
                )
            }
        }
    }
    if picks.is_empty() {
        return Err(EMPTY.to_owned());
    }
    Ok(picks)
}

/// The seeds of a rule that states no result, where they are the whole selection.
fn rule_seeds(rule: Option<&Value>) -> Result<Vec<&Value>, String> {
    let terms = rule
        .and_then(|rule| rule.get("terms"))
        .and_then(Value::as_array)
        .filter(|terms| !terms.is_empty() && terms.len() <= 256)
        .ok_or("its input edge selection is empty or exceeds the blend limit")?;
    if rule
        .and_then(|rule| rule.get("excluded"))
        .and_then(Value::as_array)
        .is_some_and(|excluded| !excluded.is_empty())
    {
        return Err("its edge selection removes edges by a rule whose result is not stated, which is not supported yet".to_owned());
    }
    let mut seeds = Vec::new();
    for term in terms {
        if term.pointer("/rule/kind").and_then(Value::as_str) != Some("explicit") {
            return Err("its edge selection is a rule (edges of faces, loops, or other) whose result is not stated, which is not supported yet".to_owned());
        }
        match term.pointer("/propagation/kind").and_then(Value::as_str) {
            Some("off") => {}
            // SolidCraft's fillet and chamfer run on along tangent edges from the edges they
            // are given, as the source's blend does, so the seeds are the picks.
            Some("connected") => connected_by_tangency(term.pointer("/propagation/value"))?,
            Some("minimal") => {
                return Err("its edge selection continues past its picks only where it cannot end otherwise, which is not supported yet".to_owned())
            }
            _ => {
                return Err("its edge selection does not state whether it extends past its picks, which is not supported yet".to_owned())
            }
        }
        seeds.extend(
            term.get("seeds")
                .and_then(Value::as_array)
                .ok_or("its input edge selection is empty or exceeds the blend limit")?,
        );
    }
    Ok(seeds)
}

/// Whether a connected propagation is the tangent chain SolidCraft runs a blend on along: one
/// that asks for tangent (G1) continuity or states none, with no angle or gap tolerance of its
/// own. A stricter or looser continuity, a tolerance, or a continuity the source names without
/// a meaning is refused by name.
fn connected_by_tangency(propagation: Option<&Value>) -> Result<(), String> {
    let stated = |key: &str| {
        propagation
            .and_then(|value| value.get(key))
            .is_some_and(|value| !value.is_null())
    };
    if stated("angle") || stated("gap") {
        return Err("its edge selection extends its picks along a tangent chain with its own angle or gap tolerance, which is not supported yet".to_owned());
    }
    if stated("continuity")
        && propagation
            .and_then(|value| value.pointer("/continuity/kind"))
            .and_then(Value::as_str)
            != Some("g1")
    {
        return Err("its edge selection extends its picks along a chain of a continuity other than tangent, which is not supported yet".to_owned());
    }
    Ok(())
}

fn blend_edges(selection: &Value, feature: &str, topologies: &[Value]) -> Result<Value, String> {
    // An explicitly unread operand is a known blend with an unresolved pick.
    // Keep its dimensions and kind so the writer can explain the refusal.
    if selection == &json!({"at":{"kind":"input"},"picks":{"kind":"unread"}}) {
        return Ok(json!({"kind":"unresolved"}));
    }
    if kind(selection) == Some("historical") {
        return Ok(selection.clone());
    }
    if !matches!(
        selection.pointer("/at/kind").and_then(Value::as_str),
        Some("input" | "pinned")
    ) || !matches!(
        selection.pointer("/picks/kind").and_then(Value::as_str),
        Some("named" | "rule")
    ) {
        return Err("its blend selection has no resolved historical input topology; unnamed or final-body edge picks are not projected yet".to_owned());
    }
    let picks = blend_picks(selection)?;
    if selection.pointer("/at/kind").and_then(Value::as_str) == Some("input") {
        if let Some(edges) = super::native_picks::generated_edges(&picks) {
            return Ok(json!({"kind":"generated","value":{"edges":edges}}));
        }
    }
    let matches_input = |state: &&Value| {
        text(state, "input_of") == Some(feature)
            && if selection.pointer("/at/kind").and_then(Value::as_str) == Some("pinned") {
                state.get("selection_at") == selection.get("at")
            } else {
                state.get("selection_at").is_none()
            }
    };
    if topologies.len() > 10_000 {
        return Err("its input topology exceeds the blend resolution limit".to_owned());
    }
    let mut inputs = topologies.iter().filter(matches_input);
    let input = inputs.next();
    if inputs.next().is_some() {
        return Err("its historical input topology is ambiguous".to_owned());
    }
    // Evaluation deltas can retain input membership and symbolic names without
    // legacy edge samples. Preserve bounded face picks for proof on the rebuilt
    // body before this blend, rather than demanding absent legacy geometry.
    if input.is_none_or(|state| {
        state
            .get("edge_geometry")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
    }) && selection.pointer("/at/kind").and_then(Value::as_str) == Some("input")
    {
        let bounded: Option<Vec<&Value>> = picks
            .iter()
            .map(|pick| {
                let entity = pick.pointer("/target/value")?;
                (pick.pointer("/target/kind")?.as_str()? == "entity"
                    && kind(entity) == Some("bounded")
                    && pick.get("context").is_none_or(Value::is_null)
                    && pick.get("domain").is_none_or(Value::is_null))
                .then(|| payload(entity))
            })
            .collect();
        if let Some(edges) = bounded {
            return Ok(json!({"kind":"faces_edge","value":{"edges":edges}}));
        }
    }
    if input.is_none() && selection.pointer("/at/kind").and_then(Value::as_str) == Some("pinned") {
        return Err("its selected input topology does not uniquely belong to this feature".into());
    }
    let state = input.ok_or("its resolved historical input topology is missing")?;
    let members = state
        .get("edges")
        .and_then(Value::as_array)
        .filter(|members| members.len() <= 10_000)
        .ok_or("its input edges are missing")?;
    for key in ["entity_names", "edge_geometry"] {
        if state
            .get(key)
            .and_then(Value::as_array)
            .is_some_and(|rows| rows.len() > 10_000)
        {
            return Err("its input topology exceeds the blend resolution limit".into());
        }
    }
    let mut edges = Vec::new();
    for pick in picks {
        if let Some(resolved) =
            super::native_picks::resolve_members(pick, state, Some("edge"), true)
        {
            for identity in resolved {
                edges.push(
                    payload(&identity)
                        .as_str()
                        .ok_or("its input edge name is missing")?
                        .to_owned(),
                );
            }
        } else {
            edges.push(resolve_blend_edge(pick, state, members)?.to_owned());
        }
    }
    let mut seen = std::collections::HashSet::new();
    edges.retain(|id| seen.insert(id.clone()));
    Ok(
        json!({"kind": "historical", "value": {"state": state.get("id").ok_or("its input topology has no id")?, "edges": edges, "native": "design input edges"}}),
    )
}

/// With no stored input state, a picked id names an edge of the final body only, so it cannot
/// be joined to the body before the blend. Keep each pick's witness carrier, for the writer to
/// find on the body it rebuilds. `None` unless every pick is a whole edge with a carrier.
fn carrier_edges(selection: &Value) -> Option<Result<Value, String>> {
    if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input") {
        return None;
    }
    let picks = selection
        .pointer(match selection.pointer("/picks/kind")?.as_str()? {
            "named" => "/picks/value",
            "rule" => "/picks/value/resolved",
            _ => return None,
        })?
        .as_array()
        .filter(|picks| !picks.is_empty() && picks.len() <= 256)?;
    let mut edges = Vec::new();
    for pick in picks {
        if ["context", "domain"]
            .iter()
            .any(|key| pick.get(*key).is_some_and(|v| !v.is_null()))
        {
            return None;
        }
        let target = pick.get("target")?;
        let producer = match kind(target)? {
            "native" => None,
            "entity" => {
                let name = payload(target);
                if kind(name) != Some("generated") || kind(payload(name)) != Some("edge") {
                    return None;
                }
                Some(payload(name).get("feature")?.as_str()?)
            }
            _ => return None,
        };
        let curves = pick
            .pointer("/witness/curves")?
            .as_array()
            .filter(|curves| !curves.is_empty())?;
        let curve = match curves.as_slice() {
            [curve] if matches!(kind(curve), Some("line" | "circle")) => curve,
            _ => return Some(Err(
                "its edge witness is not a single line or circle carrier, which is not supported yet"
                    .to_owned(),
            )),
        };
        let mut edge = json!({ "curve": curve });
        if let (Some(row), Some(producer)) = (edge.as_object_mut(), producer) {
            row.insert("feature".to_owned(), json!(producer));
        }
        edges.push(edge);
    }
    Some(Ok(json!({"kind":"carrier_edge","value":{"edges":edges}})))
}

// Resolve only whole edges in the consumer's stored input state. A native name is
// provenance, never an edge id; geometry must identify exactly one member.
pub(super) fn resolve_blend_edge<'a>(
    pick: &Value,
    state: &'a Value,
    members: &'a [Value],
) -> Result<&'a str, String> {
    let refusal =
        "its blend selection is not a whole named edge, which is all that is projected yet";
    if ["context", "domain"]
        .iter()
        .any(|key| pick.get(*key).is_some_and(|v| !v.is_null()))
    {
        return Err(refusal.into());
    }
    let target = pick.get("target").ok_or(refusal)?;
    let resolved = pick.get("resolved").and_then(Value::as_array);
    if let Some(rows) = resolved {
        if rows.len() > 256 {
            return Err("its resolved edge list exceeds the blend limit".into());
        }
        let ids: Vec<_> = rows
            .iter()
            .filter(|row| kind(row) == Some("edge"))
            .filter_map(|row| payload(row).as_str())
            .collect();
        if let [id] = ids.as_slice() {
            if let Some(member) = members
                .iter()
                .filter_map(Value::as_str)
                .find(|member| member == id)
            {
                return Ok(member);
            }
        } else if !ids.is_empty() {
            return Err("its whole-edge pick resolves to multiple edges".into());
        }
    }
    let names = state.get("entity_names").and_then(Value::as_array);
    let named = |id: &str, name: &Value| {
        names.is_some_and(|rows| {
            rows.iter().any(|row| {
                row.pointer("/entity/value").and_then(Value::as_str) == Some(id)
                    && row.get("name") == Some(name)
            })
        })
    };
    if matches!(kind(target), Some("edge" | "entity")) {
        let exact: Vec<_> = members
            .iter()
            .filter_map(Value::as_str)
            .filter(|id| {
                if kind(target) == Some("edge") {
                    payload(target).as_str() == Some(*id)
                } else {
                    named(id, payload(target))
                }
            })
            .collect();
        match exact.as_slice() {
            [id] => return Ok(*id),
            [] => {}
            _ => return Err("its historical input topology is ambiguous".into()),
        }
    }
    // Exact stored native names take precedence over geometric witnesses.
    if kind(target) == Some("native") {
        if let Some(native) = pick.get("native").filter(|name| !name.is_null()) {
            let matches: Vec<_> = members
                .iter()
                .filter_map(Value::as_str)
                .filter(|id| {
                    names.is_some_and(|rows| {
                        rows.iter().any(|row| {
                            row.pointer("/entity/kind").and_then(Value::as_str) == Some("edge")
                                && row.pointer("/entity/value").and_then(Value::as_str) == Some(*id)
                                && row.get("native") == Some(native)
                        })
                    })
                })
                .collect();
            match matches.as_slice() {
                [id] => return Ok(*id),
                [] => {}
                _ => return Err("its historical input topology is ambiguous".into()),
            }
        }
    }
    if members.is_empty() {
        return Err("its selected edges are not in its historical input topology".into());
    }
    let mut candidates = Vec::new();
    for id in members.iter().filter_map(Value::as_str) {
        let matches = match kind(target) {
            Some("edge") => payload(target).as_str() == Some(id),
            Some("entity") => {
                let name = payload(target);
                match kind(name) {
                    Some("bounded") => {
                        let faces = payload(name).get("faces").and_then(Value::as_array);
                        // End-face constraints and discriminators require a stored exact name.
                        named(id, name)
                            || (payload(name).get("index").is_none()
                                && payload(name)
                                    .get("ends")
                                    .and_then(Value::as_array)
                                    .is_some_and(Vec::is_empty)
                                && faces.is_some_and(|faces| {
                                    !faces.is_empty()
                                        && faces.len() <= 64
                                        && state
                                            .get("edge_geometry")
                                            .and_then(Value::as_array)
                                            .is_some_and(|samples| {
                                                samples.iter().any(|sample| {
                                                    sample.get("edge").and_then(Value::as_str)
                                                        == Some(id)
                                                        && sample
                                                            .get("faces")
                                                            .and_then(Value::as_array)
                                                            .is_some_and(|beside| {
                                                                beside.len() == faces.len()
                                                                    && faces.iter().all(|face| {
                                                                        beside
                                                                            .iter()
                                                                            .filter_map(
                                                                                Value::as_str,
                                                                            )
                                                                            .any(|id| {
                                                                                named(id, face)
                                                                            })
                                                                    })
                                                            })
                                                })
                                            })
                                }))
                    }
                    Some("generated" | "blend" | "instance") => {
                        named(id, name)
                            || resolved.is_some_and(|rows| {
                                rows.len() == 1
                                    && rows.first().is_some_and(|row| {
                                        kind(row) == Some("edge")
                                            && payload(row).as_str() == Some(id)
                                    })
                            })
                    }
                    _ => false,
                }
            }
            Some("native") => state
                .get("edge_geometry")
                .and_then(Value::as_array)
                .is_some_and(|samples| {
                    samples.iter().any(|sample| {
                        sample.get("edge").and_then(Value::as_str) == Some(id)
                            && pick
                                .get("witness")
                                .is_some_and(|witness| blend_witness_matches(witness, sample))
                    })
                }),
            _ => false,
        };
        if matches {
            candidates.push(id);
        }
    }
    if candidates.is_empty()
        && kind(target) == Some("native")
        && pick.get("witness").is_none_or(Value::is_null)
    {
        return Err("its native or generated edge identity has no resolved source geometry, which is not supported yet; its edge pick has no resolved input edge or witness".into());
    }
    match candidates.as_slice() {
        [id] => Ok(*id),
        [] if kind(target) == Some("native") => Err("its witness differs from the input edge endpoints, point, direction, or curve kind (or that geometry is missing)".into()),
        [] => Err("its selected edges are not in its historical input topology".into()),
        _ => Err("its historical input topology is ambiguous".into()),
    }
}

/// Whether an edge witness describes the sampled edge, or `None` when either side lacks the
/// geometry to compare.
pub(super) fn blend_witness_compares(witness: &Value, sample: &Value) -> Option<bool> {
    let stated = |row: &Value, key: &str| row.get(key).is_some_and(|v| !v.is_null());
    let ends = witness.get("endpoints").and_then(Value::as_array);
    let curves = witness.get("curves").and_then(Value::as_array);
    (ends.is_some_and(|ends| ends.len() == 2)
        && stated(witness, "point")
        && curves.is_none_or(|curves| curves.len() <= 1)
        && ["start", "end", "interior"]
            .iter()
            .all(|key| stated(sample, key)))
    .then(|| blend_witness_matches(witness, sample))
}

fn blend_witness_matches(witness: &Value, sample: &Value) -> bool {
    let close = |a: &Value, b: &Value| {
        ["x", "y", "z"].iter().all(|axis| {
            a.get(*axis)
                .and_then(Value::as_f64)
                .zip(b.get(*axis).and_then(Value::as_f64))
                .is_some_and(|(a, b)| a.is_finite() && b.is_finite() && (a - b).abs() <= 1e-8)
        })
    };
    // Endpoints alone cannot distinguish different arcs with the same ends. Require
    // the cached interior point as well; unsupported witnesses remain named refusals.
    let Some(ends) = witness
        .get("endpoints")
        .and_then(Value::as_array)
        .filter(|v| v.len() == 2)
    else {
        return false;
    };
    let (Some(a), Some(b), Some(start), Some(end), Some(point), Some(interior)) = (
        ends.first(),
        ends.get(1),
        sample.get("start"),
        sample.get("end"),
        witness.get("point"),
        sample.get("interior"),
    ) else {
        return false;
    };
    let direction_matches = witness
        .get("direction")
        .filter(|v| !v.is_null())
        .is_none_or(|direction| {
            sample.get("tangent").is_some_and(|tangent| {
            close(direction, tangent) || {
                let opposite = json!({"x": -tangent.get("x").and_then(Value::as_f64).unwrap_or(0.0),
                    "y": -tangent.get("y").and_then(Value::as_f64).unwrap_or(0.0),
                    "z": -tangent.get("z").and_then(Value::as_f64).unwrap_or(0.0)});
                close(direction, &opposite)
            }
        })
        });
    let curves_match = witness
        .get("curves")
        .and_then(Value::as_array)
        .is_none_or(|curves| {
            curves.len() <= 1
                && curves.iter().all(|curve| {
                    let mut curve = curve;
                    for _ in 0..64 {
                        if kind(curve) != Some("transformed") {
                            break;
                        }
                        let Some(basis) = curve.pointer("/value/basis") else {
                            return false;
                        };
                        curve = basis;
                    }
                    kind(curve).is_some_and(|kind| {
                        sample.get("curve_kind").and_then(Value::as_str) == Some(kind)
                    })
                })
        });
    direction_matches
        && curves_match
        && close(point, interior)
        && ((close(a, start) && close(b, end)) || (close(a, end) && close(b, start)))
}

/// Remove only typed operands whose documented meaning leaves the profile unchanged.
/// Native maps have no universal default: never infer one from a false or zero value.
pub(super) fn without_no_effect_options(operation: &Value) -> (Value, Vec<&'static str>) {
    let mut result = operation.clone();
    let mut ignored = Vec::new();
    let name = kind(operation);
    if !matches!(name, Some("extrude" | "revolve")) {
        return (result, ignored);
    }
    let Some(data) = result.get_mut("value").and_then(Value::as_object_mut) else {
        return (result, ignored);
    };
    if name == Some("extrude") && data.get("outside").and_then(literal) == Some(&Value::Bool(false))
    {
        data.remove("outside");
        ignored.push("outside=false");
    }
    if data
        .get("fit")
        .and_then(Value::as_object)
        .is_some_and(|fit| {
            ["outer", "inner"]
                .iter()
                .all(|key| fit.get(*key).and_then(literal).and_then(Value::as_f64) == Some(0.0))
                && fit.iter().all(|(key, value)| match key.as_str() {
                    "outer" | "inner" => literal(value).and_then(Value::as_f64) == Some(0.0),
                    // Join laws have no corners to join when neither loop is offset.
                    "outer_join" | "inner_join" => true,
                    _ => false,
                })
        })
    {
        data.remove("fit");
        ignored.push("zero profile fit");
    }
    if name == Some("extrude")
        && data
            .get("draft")
            .and_then(Value::as_object)
            .is_some_and(|draft| {
                ["start", "end"].iter().all(|key| {
                    draft.get(*key).and_then(literal).and_then(Value::as_f64) == Some(0.0)
                }) && draft.iter().all(|(key, value)| match key.as_str() {
                    "start" | "end" => literal(value).and_then(Value::as_f64) == Some(0.0),
                    "neutral" => matches!(value.as_str(), Some("origin" | "start")),
                    "holes" => matches!(kind(value), Some("with_region" | "with_outer")),
                    _ => false,
                })
            })
    {
        data.remove("draft");
        ignored.push("zero draft");
    }
    (result, ignored)
}

#[cfg(test)]
mod blend_tests {
    use super::*;

    #[test]
    fn a_proven_native_edge_list_retains_every_input_member() {
        let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"native","value":{}},"native":{"codec":"synthetic","value":{"kind":"integers","value":[7]}},
            "resolved":[{"kind":"edge","value":"a"},{"kind":"edge","value":"b"}]}]}});
        let state = json!({"id":"input","input_of":"blend","edges":["a","b"]});
        assert_eq!(
            blend_edges(&selection, "blend", &[state]).unwrap()["value"]["edges"],
            json!(["a", "b"])
        );
    }

    #[test]
    fn inventor_scoped_generated_names_keep_the_released_edge_proof() {
        let pick = json!({"target":{"kind":"native","value":{"within":{"kind":"feature","value":"producer"}}},
            "native":{"codec":"inventor","value":{"kind":"text","value":
                "inventor:nmx:synthetic:sketch-entity:point:role:18"}}});
        let selection =
            |pick: Value| json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[pick]}});
        let mapped = blend_edges(&selection(pick.clone()), "blend", &[]).unwrap();
        assert_eq!(mapped["kind"], "generated");
        assert_eq!(mapped["value"]["edges"][0]["feature"], "producer");
        for (pointer, value) in [
            ("/native/codec", json!("other")),
            ("/target/value/within/kind", json!("sketch")),
            ("/native/value/value", json!("opaque")),
            (
                "/native/value/value",
                json!("inventor:nmx:synthetic:sketch-entity:point:role:99"),
            ),
        ] {
            let mut bad = pick.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            assert!(blend_edges(&selection(bad), "blend", &[]).is_err());
        }
        for field in ["context", "domain", "witness", "resolved"] {
            let mut bad = pick.clone();
            bad[field] = json!({});
            assert!(blend_edges(&selection(bad), "blend", &[]).is_err());
        }
        let mixed = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[pick,{"target":{"kind":"native"}}]}});
        assert!(blend_edges(&mixed, "blend", &[]).is_err());
    }

    #[test]
    fn unknown_or_bound_tangent_propagation_is_not_a_complete_list() {
        for setting in [
            json!({"kind":"text","value":{"kind":"literal","value":"on"}}),
            json!({"kind":"text","value":{"kind":"parameter","value":"p"}}),
        ] {
            let operation = json!({"source_settings":{"dutchman:tangent_propagation":setting}});
            let refusal = blend(
                "fillet",
                &operation,
                "f",
                &[],
                false,
                &Binder::new(&Value::Null),
            )
            .unwrap_err();
            assert!(
                refusal.contains("not a resolved complete edge list"),
                "{refusal}"
            );
        }
    }

    #[test]
    fn unread_input_edges_keep_the_chamfer_and_its_dimensions() {
        let operation = json!({"sets":[{
            "edges":{"at":{"kind":"input"},"picks":{"kind":"unread"}},
            "size":{"kind":"distances","value":{
                "first":{"kind":"literal","value":0.4},
                "second":{"kind":"literal","value":0.8}}},
            "flip":{"kind":"literal","value":false}
        }],"controls":{"corners":[],"limits":[],"transitions":[]},
            "native_options":{},"source_settings":{}});
        let (row, _) = blend(
            "chamfer",
            &operation,
            "f",
            &[],
            false,
            &Binder::new(&Value::Null),
        )
        .unwrap();
        assert_eq!(row["kind"], "chamfer");
        assert_eq!(row["value"]["groups"][0]["edges"]["kind"], "unresolved");
        assert_eq!(
            row["value"]["groups"][0]["spec"],
            json!({"kind":"two_distances","first":0.4,"second":0.8})
        );
        let mut native = operation["sets"][0]["edges"].clone();
        native["native"] = json!(["unresolved source selection"]);
        assert!(blend_edges(&native, "f", &[]).is_err());
        let current = json!({"at":{"kind":"current"},"picks":{"kind":"unread"}});
        assert!(blend_edges(&current, "f", &[]).is_err());
    }

    #[test]
    fn exact_blend_names_do_not_bypass_recorded_resolution() {
        let native = json!({"codec":"synthetic","value":{"kind":"text","value":"edge"}});
        let state = json!({"edges":["synthetic:design:edge#a","synthetic:design:edge#b"],
            "entity_names":[{"entity":{"kind":"edge","value":"synthetic:design:edge#a"},"native":native}]});
        for target in [
            json!({"kind":"native","value":{}}),
            json!({"kind":"entity","value":{"kind":"generated","value":{"kind":"edge","feature":"synthetic:design:feature#1"}}}),
        ] {
            let mut pick = json!({"target":target,"native":native,"resolved":[
                {"kind":"edge","value":"synthetic:design:edge#a"},
                {"kind":"edge","value":"synthetic:design:edge#b"}]});
            let _: cadmpeg_ir::design::selection::Picked =
                serde_json::from_value(pick.clone()).unwrap();
            assert!(
                resolve_blend_edge(&pick, &state, state["edges"].as_array().unwrap())
                    .unwrap_err()
                    .contains("multiple edges")
            );
            pick["resolved"] = json!([{"kind":"edge","value":"synthetic:design:edge#b"}]);
            assert_eq!(
                resolve_blend_edge(&pick, &state, state["edges"].as_array().unwrap()).unwrap(),
                "synthetic:design:edge#b"
            );
        }
    }

    #[test]
    fn native_blend_names_resolve_only_one_input_edge() {
        // Synthetic CADIR input-state names; no native CAD bytes are read.
        let native = json!({"codec":"synthetic","value":{"kind":"text","value":"edge pick"}});
        let pick = json!({"target":{"kind":"native","value":{}},"native":native});
        for count in 0..=2 {
            let rows: Vec<_> = ["a", "b"]
                .into_iter()
                .take(count)
                .map(|id| json!({"entity":{"kind":"edge","value":id},"native":native}))
                .collect();
            let state = json!({"edges":["a","b"],"entity_names":rows});
            let result = resolve_blend_edge(&pick, &state, state["edges"].as_array().unwrap());
            match count {
                1 => assert_eq!(result.unwrap(), "a"),
                2 => assert!(result.unwrap_err().contains("ambiguous")),
                _ => assert!(result.unwrap_err().contains("no resolved source geometry")),
            }
            let mut other_codec = pick.clone();
            other_codec["native"]["codec"] = json!("other");
            assert!(
                resolve_blend_edge(&other_codec, &state, state["edges"].as_array().unwrap())
                    .is_err()
            );
            assert!(resolve_blend_edge(&pick, &state, &[]).is_err());
        }
    }

    #[test]
    fn exact_native_name_precedes_ambiguous_geometric_witnesses() {
        let native = json!({"codec":"synthetic","value":{"kind":"text","value":"edge"}});
        let sample = |id| json!({"edge":id,"start":{"x":0.,"y":0.,"z":0.},"end":{"x":2.,"y":0.,"z":0.},"interior":{"x":1.,"y":0.,"z":0.}});
        let a = sample("a");
        let state = json!({"edges":["a","b"],"edge_geometry":[a,sample("b")],"entity_names":[{"entity":{"kind":"edge","value":"a"},"native":native}]});
        let pick = json!({"target":{"kind":"native"},"native":native,"witness":{"endpoints":[a["start"],a["end"]],"point":a["interior"],"curves":[]}});
        assert_eq!(
            resolve_blend_edge(&pick, &state, state["edges"].as_array().unwrap()).unwrap(),
            "a"
        );
        let mut unnamed = state.clone();
        unnamed["entity_names"] = json!([]);
        assert!(
            resolve_blend_edge(&pick, &unnamed, unnamed["edges"].as_array().unwrap())
                .unwrap_err()
                .contains("ambiguous")
        );
    }

    #[test]
    fn current_blend_targets_resolve_only_unique_input_edges() {
        let face = json!({"kind":"generated","value":{"kind":"face","feature":"f","index":0}});
        let bounded = json!({"kind":"bounded","value":{"faces":[face],"ends":[]}});
        let sample = json!({"edge":"e","faces":["a"],"start":{"x":0.,"y":0.,"z":0.},"end":{"x":2.,"y":0.,"z":0.},"interior":{"x":1.,"y":0.,"z":0.}});
        let witness = json!({"point":sample["interior"],"endpoints":[sample["start"],sample["end"]],"curves":[]});
        let base = json!({"edges":["e"],"entity_names":[{"entity":{"kind":"face","value":"a"},"name":face}],"edge_geometry":[sample]});
        let mut picks = vec![
            json!({"target":{"kind":"edge","value":"e"}}),
            json!({"target":{"kind":"entity","value":bounded}}),
            json!({"target":{"kind":"native"},"witness":witness}),
        ];
        for name in [
            json!({"kind":"generated","value":{"kind":"edge","feature":"f","index":0}}),
            json!({"kind":"blend","value":{"feature":"f","between":[]}}),
            json!({"kind":"instance","value":{"feature":"f","instance":[1],"of":bounded}}),
        ] {
            let mut state = base.clone();
            state["entity_names"]
                .as_array_mut()
                .unwrap()
                .push(json!({"entity":{"kind":"edge","value":"e"},"name":name}));
            let pick = json!({"target":{"kind":"entity","value":name}});
            assert_eq!(
                resolve_blend_edge(&pick, &state, state["edges"].as_array().unwrap()).unwrap(),
                "e"
            );
            assert!(resolve_blend_edge(&pick, &base, base["edges"].as_array().unwrap()).is_err());
            picks.push(json!({"target":{"kind":"entity","value":name},"resolved":[{"kind":"edge","value":"e"}]}));
        }
        for pick in picks {
            assert_eq!(
                resolve_blend_edge(&pick, &base, base["edges"].as_array().unwrap()).unwrap(),
                "e"
            );
            assert!(resolve_blend_edge(&pick, &base, &[])
                .unwrap_err()
                .contains("not in"));
        }
        for pick in [
            json!({"target":{"kind":"entity","value":bounded}}),
            json!({"target":{"kind":"native"},"witness":witness}),
        ] {
            let mut state = base.clone();
            state["edges"] = json!(["e", "other"]);
            let mut other = sample.clone();
            other["edge"] = json!("other");
            state["edge_geometry"].as_array_mut().unwrap().push(other);
            assert!(
                resolve_blend_edge(&pick, &state, state["edges"].as_array().unwrap())
                    .unwrap_err()
                    .contains("ambiguous")
            );
        }
        for field in ["context", "domain"] {
            let mut pick = json!({"target":{"kind":"edge","value":"e"}});
            pick[field] = json!({});
            assert!(resolve_blend_edge(&pick, &base, base["edges"].as_array().unwrap()).is_err());
        }
        assert!(!blend_witness_matches(
            &json!({"endpoints":witness["endpoints"]}),
            &sample
        ));
    }

    #[test]
    fn bounded_blend_picks_survive_input_states_without_legacy_geometry() {
        let face = |role| {
            json!({"kind":"generated","value":{
            "kind":"face","feature":"boss","role":{"kind":role}}})
        };
        let bounded = json!({"kind":"bounded","value":{
            "faces":[face("start"),face("side")],"ends":[]}});
        let pick = json!({"target":{"kind":"entity","value":bounded}});
        let selection = json!({"at":{"kind":"input"},
            "picks":{"kind":"named","value":[pick]}});
        let mut state = json!({"id":"before","input_of":"blend","edges":["e"]});
        for geometry in [Value::Null, json!([])] {
            state["edge_geometry"] = geometry;
            let projected = blend_edges(&selection, "blend", &[state.clone()]).unwrap();
            assert_eq!(projected["kind"], "faces_edge");
            assert_eq!(projected["value"]["edges"], json!([bounded["value"]]));
        }
        assert!(
            blend_edges(&selection, "blend", &[state.clone(), state.clone()])
                .unwrap_err()
                .contains("ambiguous")
        );
        // Stored samples remain authoritative when available.
        state["edge_geometry"] = json!([{"edge":"e"}]);
        assert!(blend_edges(&selection, "blend", &[state]).is_err());
        let mut pinned = selection.clone();
        pinned["at"] = json!({"kind":"pinned","value":"earlier"});
        assert!(blend_edges(&pinned, "blend", &[]).is_err());
        let mut scoped = selection;
        scoped["picks"]["value"][0]["domain"] = json!({});
        assert!(blend_edges(&scoped, "blend", &[]).is_err());
    }

    #[test]
    fn blend_rules_without_a_stated_result_read_only_what_they_state() {
        let sample = |id: &str, x: f64| json!({"edge":id,"start":{"x":x,"y":0.,"z":0.},"end":{"x":x+1.,"y":0.,"z":0.},"interior":{"x":x+0.5,"y":0.,"z":0.},"tangent":{"x":1.,"y":0.,"z":0.},"curve_kind":"line"});
        let state = json!({"id":"before","input_of":"blend","edges":["e1","e2"],"edge_geometry":[sample("e1",0.),sample("e2",5.)]});
        let seed = |id: &str| json!({"target":{"kind":"edge","value":id}});
        let rule = |term: Value, excluded: Value| json!({"at":{"kind":"input"},"picks":{"kind":"rule","value":{"terms":[term],"excluded":excluded}}});
        let term = |kind: Value, propagation: Option<Value>| {
            let mut term = json!({"rule":kind,"seeds":[seed("e1"),seed("e2")]});
            if let Some(propagation) = propagation {
                term["propagation"] = propagation;
            }
            term
        };
        let read =
            |selection: &Value| blend_edges(selection, "blend", std::slice::from_ref(&state));
        // Accepted: explicit seeds with propagation off are the edges.
        let off = rule(
            term(json!({"kind":"explicit"}), Some(json!({"kind":"off"}))),
            json!([]),
        );
        assert_eq!(read(&off).unwrap()["value"]["edges"], json!(["e1", "e2"]));
        // Accepted: an empty cached result falls back to the same seeds.
        let mut empty = off.clone();
        empty["picks"]["value"]["resolved"] = json!([]);
        assert_eq!(read(&empty).unwrap()["value"]["edges"], json!(["e1", "e2"]));
        // Accepted: an alias adds no edge of its own.
        let mut alias = off.clone();
        alias["picks"]["value"]["terms"][0]["seeds"][1] =
            json!({"target":{"kind":"edge","value":"e1"},"resolution":{"kind":"alias"}});
        assert_eq!(read(&alias).unwrap()["value"]["edges"], json!(["e1"]));
        // A stated chain result is still used.
        let mut chained = rule(
            term(
                json!({"kind":"explicit"}),
                Some(json!({"kind":"connected","value":{}})),
            ),
            json!([]),
        );
        chained["picks"]["value"]["resolved"] = json!([seed("e1"), seed("e2")]);
        assert_eq!(
            read(&chained).unwrap()["value"]["edges"],
            json!(["e1", "e2"])
        );
        // Accepted: seeds on a tangent chain, with no stated result, are the edges SolidCraft
        // runs the blend on along from.
        for value in [
            json!({}),
            json!({"continuity":{"kind":"g1"}}),
            json!({"continuity":{"kind":"g1"},"angle":null,"gap":null}),
        ] {
            let chain = rule(
                term(
                    json!({"kind":"explicit"}),
                    Some(json!({"kind":"connected","value":value})),
                ),
                json!([]),
            );
            assert_eq!(read(&chain).unwrap()["value"]["edges"], json!(["e1", "e2"]));
        }
        // Refused by name: the chain, the rule, the removal and the unresolved pick.
        let refused = |selection: Value, needle: &str| {
            let message = read(&selection).unwrap_err();
            assert!(message.contains(needle), "{message}");
        };
        for (value, needle) in [
            (json!({"continuity":{"kind":"g2"}}), "other than tangent"),
            (
                json!({"continuity":{"kind":"native","value":"x"}}),
                "other than tangent",
            ),
            (json!({"continuity":{}}), "other than tangent"),
            (json!({"angle":{"kind":"literal","value":0.1}}), "tolerance"),
            (json!({"gap":{"kind":"literal","value":0.1}}), "tolerance"),
        ] {
            refused(
                rule(
                    term(
                        json!({"kind":"explicit"}),
                        Some(json!({"kind":"connected","value":value})),
                    ),
                    json!([]),
                ),
                needle,
            );
        }
        refused(
            rule(
                term(json!({"kind":"explicit"}), Some(json!({"kind":"minimal"}))),
                json!([]),
            ),
            "only where it cannot end",
        );
        refused(
            rule(term(json!({"kind":"explicit"}), None), json!([])),
            "whether it extends",
        );
        refused(
            rule(
                term(
                    json!({"kind":"of","value":{"kind":"edge"}}),
                    Some(json!({"kind":"off"})),
                ),
                json!([]),
            ),
            "rule",
        );
        refused(
            rule(
                term(json!({"kind":"explicit"}), Some(json!({"kind":"off"}))),
                json!([term(json!({"kind":"explicit"}), None)]),
            ),
            "removes edges",
        );
        let mut unresolved = off;
        unresolved["picks"]["value"]["terms"][0]["seeds"][0]["resolution"] =
            json!({"kind":"unresolved","reason":"not_found"});
        refused(unresolved, "did not resolve");
        refused(
            json!({"at":{"kind":"input"},"picks":{"kind":"rule","value":{"terms":[],"excluded":[]}}}),
            "empty",
        );
    }

    #[test]
    fn native_blend_picks_prove_input_edges_and_rule_results() {
        let sample = json!({"edge":"input-edge","start":{"x":0.,"y":0.,"z":0.},"end":{"x":2.,"y":0.,"z":0.},"interior":{"x":1.,"y":0.,"z":0.},"tangent":{"x":1.,"y":0.,"z":0.},"curve_kind":"line"});
        let witness = json!({"point":sample["interior"],"endpoints":[sample["start"],sample["end"]],"direction":sample["tangent"],"curves":[{"kind":"line","value":{}}]});
        let state = json!({"id":"before","input_of":"blend","edges":["input-edge"],"edge_geometry":[sample]});
        let mut pick = json!({"target":{"kind":"native"},"resolved":[{"kind":"edge","value":"input-edge"}],"witness":witness});
        let selection =
            |pick: &Value| json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[pick]}});
        let check =
            |pick: &Value| blend_edges(&selection(pick), "blend", std::slice::from_ref(&state));
        assert_eq!(
            check(&pick).unwrap()["value"]["edges"],
            json!(["input-edge"])
        );
        pick["resolved"][0]["value"] = json!("final-only");
        assert_eq!(
            check(&pick).unwrap()["value"]["edges"],
            json!(["input-edge"])
        );
        let rule = json!({"at":{"kind":"input"},"picks":{"kind":"rule","value":{"terms":[{"seeds":[{"target":{"kind":"native"}}]}],"excluded":[],"resolved":[pick]}}});
        assert_eq!(
            blend_edges(&rule, "blend", std::slice::from_ref(&state)).unwrap()["value"]["edges"],
            json!(["input-edge"])
        );
        for field in ["point", "direction", "endpoints", "curves"] {
            let mut bad = pick.clone();
            bad["witness"][field] = match field {
                "endpoints" => json!([sample["start"], sample["start"]]),
                "curves" => json!([{"kind":"circle"}]),
                _ => json!({"x":0.,"y":1.,"z":0.}),
            };
            assert!(check(&bad).unwrap_err().contains("differs"), "{field}");
        }
        assert!(check(&json!({"target":{"kind":"native"}}))
            .unwrap_err()
            .contains("no resolved input edge or witness"));
    }

    #[test]
    fn face_fillet_forms_report_the_stated_form_before_reading_edges() {
        let design = json!({});
        let binder = Binder::new(&design);
        for (form, reason) in [
            ("faces", "face fillets are not supported yet"),
            ("full_round", "full-round fillets are not supported yet"),
        ] {
            let operation = json!({"sets":[{"kind":form}]});
            assert_eq!(
                blend("fillet", &operation, "blend", &[], false, &binder).unwrap_err(),
                reason
            );
        }
    }

    #[test]
    fn variable_fillet_projection_evaluates_stations_and_names_the_start() {
        let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"edge","value":"edge"}}]}});
        let state = json!({"id":"input","input_of":"blend","edges":["edge"]});
        for start in [None, Some("first"), Some("last"), Some("off_chain")] {
            let mut stations = json!({"points":[
                {"at":{"kind":"parameter","value":{"along":{"kind":"chain"},"fraction":{"kind":"literal","value":0.0}}},"value":{"kind":"literal","value":2.0}},
                {"at":{"kind":"parameter","value":{"along":{"kind":"chain"},"fraction":{"kind":"literal","value":1.0}}},"value":{"kind":"literal","value":5.0}}
            ],"law":{"kind":"linear"}});
            if let Some(start) = start {
                stations["chain_start"] = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"vertex","value":start}}]}});
            }
            let operation = json!({"sets":[{"kind":"edges","edges":selection,"section":{"size":{"kind":"variable","value":stations}}}],"native_options":{},"source_settings":{}});
            let (mapped, _) = blend(
                "fillet",
                &operation,
                "blend",
                std::slice::from_ref(&state),
                false,
                &Binder::new(&Value::Null),
            )
            .unwrap();
            let mut expected = stations.clone();
            for (index, (fraction, radius)) in [(0.0, 2.0), (1.0, 5.0)].into_iter().enumerate() {
                expected["points"][index]["at"]["value"]["fraction"] = json!(fraction);
                expected["points"][index]["value"] = json!(radius);
            }
            if let Some(start) = start {
                expected["chain_start"] = json!({"vertex": start});
            }
            assert_eq!(
                mapped["value"]["groups"][0]["radius"],
                json!({"kind":"variable","stations":expected})
            );
        }
    }

    #[test]
    fn typed_fillet_sets_keep_their_input_edges_and_radius() {
        let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"edge","value":"edge"}}]}});
        let mut operation = json!({"sets":[{"kind":"edges","edges":selection,"section":{"size":{"kind":"radius","value":{"kind":"literal","value":2.0}}},"hold":[null,null]}],"controls":{"corners":[],"limits":[],"transitions":[]},"native_options":{},"source_settings":{}});
        let state = json!({"id":"input","input_of":"blend","edges":["edge"]});
        let (row, _) = blend(
            "fillet",
            &operation,
            "blend",
            std::slice::from_ref(&state),
            false,
            &Binder::new(&Value::Null),
        )
        .unwrap();
        for style in [Value::Null, json!({"kind":"rolling_ball"})] {
            operation["corner_style"] = style;
            let (mapped, _) = blend(
                "fillet",
                &operation,
                "blend",
                std::slice::from_ref(&state),
                false,
                &Binder::new(&Value::Null),
            )
            .unwrap();
            assert_eq!(mapped, row);
        }
        // Legacy groups have a separate stated-field gate from typed sets.
        let mut legacy = json!({"groups":[{
            "edges":operation["sets"][0]["edges"],
            "radius":{"kind":"constant","radius":{"kind":"literal","value":2.0}}
        }]});
        for style in [Value::Null, json!({"kind":"rolling_ball"})] {
            legacy["corner_style"] = style;
            let (mapped, _) = blend(
                "fillet",
                &legacy,
                "blend",
                std::slice::from_ref(&state),
                false,
                &Binder::new(&Value::Null),
            )
            .unwrap();
            assert_eq!(mapped, row);
        }
        for location in ["/controls", "/sets/0", "/sets/0/section"] {
            let mut nested = operation.clone();
            nested.as_object_mut().unwrap().remove("corner_style");
            nested.pointer_mut(location).unwrap()["corner_style"] = json!({"kind":"rolling_ball"});
            let (mapped, _) = blend(
                "fillet",
                &nested,
                "blend",
                std::slice::from_ref(&state),
                false,
                &Binder::new(&Value::Null),
            )
            .unwrap();
            assert_eq!(mapped, row);
        }
        legacy["groups"][0]["corner_style"] = json!({"kind":"rolling_ball"});
        let (mapped, _) = blend(
            "fillet",
            &legacy,
            "blend",
            std::slice::from_ref(&state),
            false,
            &Binder::new(&Value::Null),
        )
        .unwrap();
        assert_eq!(mapped, row);
        for (style, reason) in [
            (
                json!({"kind":"setback"}),
                "setback fillet corners are not supported yet",
            ),
            (
                json!({"kind":"native","value":"synthetic"}),
                "its corner style is not supported yet",
            ),
        ] {
            operation["corner_style"] = style;
            assert_eq!(
                blend(
                    "fillet",
                    &operation,
                    "blend",
                    std::slice::from_ref(&state),
                    false,
                    &Binder::new(&Value::Null),
                )
                .unwrap_err(),
                reason
            );
        }
        assert_eq!(
            row["value"]["groups"][0]["radius"],
            json!({"kind":"constant","radius":2.0})
        );
        assert_eq!(
            row["value"]["groups"][0]["edges"]["value"]["state"],
            "input"
        );
    }

    #[test]
    fn named_blend_edges_resolve_even_with_informative_native_text() {
        let state = json!({"id":"input","input_of":"blend","edges":["edge"]});
        let mut selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"edge","value":"edge"}}]}});
        let expected = blend_edges(&selection, "blend", std::slice::from_ref(&state)).unwrap();
        selection["native"] = json!("synthetic source annotation");
        assert_eq!(
            blend_edges(&selection, "blend", std::slice::from_ref(&state)).unwrap(),
            expected
        );
        selection["picks"]["value"][0]["target"]["value"] = json!("missing");
        assert!(blend_edges(&selection, "blend", &[state])
            .unwrap_err()
            .contains("not in"));
    }

    #[test]
    fn named_blend_edges_use_only_the_features_own_input_state() {
        let selection = json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [{"target": {"kind": "edge", "value": "edge"}}]}});
        let state = json!({"id": "input", "input_of": "blend", "edges": ["edge"]});
        let mapped = blend_edges(&selection, "blend", std::slice::from_ref(&state)).unwrap();
        assert_eq!(mapped["value"]["state"], "input");
        assert_eq!(mapped["value"]["edges"], json!(["edge"]));
        assert!(
            blend_edges(&selection, "other", std::slice::from_ref(&state))
                .unwrap_err()
                .contains("missing")
        );
        assert!(blend_edges(&selection, "blend", &[state.clone(), state])
            .unwrap_err()
            .contains("ambiguous"));
        assert!(blend_edges(
            &selection,
            "blend",
            &[json!({"id": "input", "input_of": "blend", "edges": []})]
        )
        .unwrap_err()
        .contains("not in"));
    }

    #[test]
    fn blends_resolve_parameter_dimensions_without_evaluating_expressions() {
        for (kind, key, field, law) in [
            ("fillet", "radius", "radius", "constant"),
            ("chamfer", "spec", "distance", "distance"),
        ] {
            for binding in ["literal", "parameter", "negated"] {
                for resolved in [true, false] {
                    let mut design = json!({"parameters":[{
                        "id":"size", "name":"Blend size",
                        "kind":{"kind":"quantity","value":{"length":1,"mass":0,"angle":0,"time":0}},
                        "unit":[{"symbol":"mm","power":1}],
                        "definition":{"kind":"driven"},
                        "value": if resolved { json!({"kind":"number","value":2.0}) } else { Value::Null }
                    }]});
                    if !resolved {
                        design["parameters"][0]
                            .as_object_mut()
                            .unwrap()
                            .remove("value");
                    }
                    let binder = Binder::new(&design);
                    let mut dimension = json!({"kind":law});
                    dimension[field] = json!({"kind":binding,"value":
                        if binding == "literal" { json!(2.0) } else { json!("size") }});
                    let mut group = json!({"edges":{"kind":"historical","value":{"state":"input","edges":["edge"]}}});
                    group[key] = dimension;
                    let result = blend(
                        kind,
                        &json!({"groups":[group]}),
                        "blend",
                        &[],
                        false,
                        &binder,
                    );
                    if resolved || binding == "literal" {
                        let (row, _) = result.unwrap();
                        assert_eq!(
                            row["value"]["groups"][0][key][field],
                            if binding == "negated" { -2.0 } else { 2.0 }
                        );
                        assert_eq!(
                            binder.take(),
                            if binding == "literal" {
                                vec![]
                            } else {
                                vec!["Blend size"]
                            }
                        );
                    } else {
                        let reason = result.unwrap_err();
                        assert!(reason.contains("Blend size"), "{reason}");
                        assert!(reason.contains("no resolved value"), "{reason}");
                    }
                }
            }
        }
    }

    #[test]
    fn design_blends_keep_input_selections_and_literal_dimensions() {
        for (kind, key, law) in [
            (
                "fillet",
                "radius",
                json!({"kind": "constant", "radius": {"kind": "literal", "value": 2.0}}),
            ),
            (
                "chamfer",
                "spec",
                json!({"kind": "distance", "distance": {"kind": "literal", "value": 1.0}}),
            ),
        ] {
            let edges =
                json!({"kind": "historical", "value": {"state": "input", "edges": ["edge"]}});
            let mut group = json!({"edges": edges});
            group[key] = law;
            let operation = json!({"groups": [group]});
            let (mapped, _) = blend(
                kind,
                &operation,
                "blend",
                &[],
                false,
                &Binder::new(&Value::Null),
            )
            .unwrap();
            assert_eq!(mapped["value"]["groups"][0]["edges"], edges);
            assert!(mapped["value"]["groups"][0][key][if kind == "fillet" {
                "radius"
            } else {
                "distance"
            }]
            .is_number());
            let mut missing = operation.clone();
            missing["groups"][0]["edges"] = json!({"kind": "native", "value": "pick"});
            assert!(blend(
                kind,
                &missing,
                "blend",
                &[],
                false,
                &Binder::new(&Value::Null)
            )
            .unwrap_err()
            .contains("historical input topology"));
            let mut setback = operation.clone();
            setback["setbacks"] = json!([{"vertex": "corner"}]);
            assert!(blend(
                kind,
                &setback,
                "blend",
                &[],
                false,
                &Binder::new(&Value::Null)
            )
            .unwrap_err()
            .contains("vertex setbacks"));
            let mut bound = operation;
            bound["groups"][0][key][if kind == "fillet" {
                "radius"
            } else {
                "distance"
            }] = json!({"kind": "parameter", "value": "size"});
            assert!(blend(
                kind,
                &bound,
                "blend",
                &[],
                false,
                &Binder::new(&Value::Null)
            )
            .unwrap_err()
            .contains("parameter"));
        }
    }
}

#[cfg(test)]
mod face_extent_tests {
    use super::super::tests::{feature_id, sketch_id, square_sketch};
    use super::*;

    #[test]
    fn unstated_hole_draft_requires_one_proven_loop() {
        let draft = json!({"neutral":"origin","end":{"kind":"literal","value":0.125}});
        let span = json!({"kind":"between","start":{"kind":"at_origin"},
            "end":{"kind":"amount","value":{"kind":"literal","value":8.0}}});
        for (profile, admitted) in [
            (
                json!({"kind":"sketch_profiles","value":{"sketch":"s","profiles":[0]}}),
                true,
            ),
            (
                json!({"kind":"sketch_profiles","value":{"sketch":"s","profiles":[0,1]}}),
                false,
            ),
            (
                json!({"kind":"sketch_profiles","value":{"sketch":"s","profiles":[]}}),
                false,
            ),
            (
                json!({"kind":"sketch_selection","value":{"sketch":"s","selections":["opaque"]}}),
                false,
            ),
            (json!({"kind":"unresolved"}), false),
            (
                json!({"kind":"sketch_regions","value":{"sketch":"s","regions":[
                    {"kind":"trimmed","outer_boundary":[],"hole_boundaries":[]}]}}),
                true,
            ),
            (
                json!({"kind":"sketch_regions","value":{"sketch":"s","regions":[
                    {"kind":"trimmed","outer_boundary":[],"hole_boundaries":[[]]}]}}),
                false,
            ),
            (
                json!({"kind":"sketch_regions","value":{"sketch":"s","regions":[
                    {"kind":"loops","outer":0,"holes":[]},{"kind":"loops","outer":1,"holes":[]}]}}),
                false,
            ),
        ] {
            let mut row = Map::new();
            row.insert("profile".into(), json!({"kind":"planar","value":profile}));
            row.insert(
                "extent".into(),
                json!({"kind":"one_sided","side":{"kind":"blind","distance":8.0}}),
            );
            let result = extrude_draft(&draft, Some(&span), &mut row, &Binder::new(&Value::Null));
            assert_eq!(result.is_ok(), admitted);
            if admitted {
                assert_eq!(row["extent"]["side"]["draft"], json!(-0.125));
                assert!(!row.contains_key("inner_wire_taper"));
                let mut unknown_neutral = draft.clone();
                unknown_neutral.as_object_mut().unwrap().remove("neutral");
                assert!(extrude_draft(
                    &unknown_neutral,
                    Some(&span),
                    &mut row,
                    &Binder::new(&Value::Null)
                )
                .is_err());
            }
        }
    }

    #[test]
    fn stated_extrusion_modes_are_named_in_the_refusal() {
        let d = json!({"scopes":[{"definition":"part","roots":["root"]}],"containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
        let plan = Plan::new(&d).unwrap();
        let sketches = Sketches::new(&d);
        for mode in [json!("surface"), json!({"kind":"native"}), json!({})] {
            let why = extrude(
                &json!({"mode":mode}),
                "f",
                &plan,
                &sketches,
                &Binder::new(&d),
            )
            .unwrap_err();
            assert!(why.contains("extrusion mode"));
            assert!(why.contains("not supported yet"));
        }
    }

    #[test]
    fn curve_profiles_keep_selected_entities_and_their_carrier() {
        let (sketch, entities) = square_sketch(1, 1);
        let entity = entities.first().unwrap()["id"].clone();
        let d = json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[
                {"kind":"feature","value":feature_id(1)}, {"kind":"feature","value":feature_id(2)}]}}],
            "features":[{"id":feature_id(1),"definition":{"operation":{"kind":"sketch","value":sketch_id(1)}}},
                {"id":feature_id(2),"definition":{"operation":{"kind":"revolve","value":{}}}}],
            "sketches":[sketch],"sketch_entities":entities});
        let plan = Plan::new(&d).unwrap();
        let sketches = Sketches::new(&d);
        let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch_entity","value":entity}}]}});
        let (selected, dependencies) =
            swept_profile(Some(&selection), &feature_id(2), &plan, &sketches).unwrap();
        assert_eq!(selected["value"]["entities"], json!([entity]));
        assert_eq!(dependencies, [feature_id(1)]);
    }

    #[test]
    fn native_region_picks_use_the_tagged_target_text() {
        let (sketch, entities) = square_sketch(1, 1);
        let d = json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[
                {"kind":"feature","value":feature_id(1)}, {"kind":"feature","value":feature_id(2)}]}}],
            "features":[{"id":feature_id(1),"definition":{"operation":{"kind":"sketch","value":sketch_id(1)}}},
                {"id":feature_id(2),"definition":{"operation":{"kind":"revolve","value":{}}}}],
            "sketches":[sketch],"sketch_entities":entities});
        let plan = Plan::new(&d).unwrap();
        let sketches = Sketches::new(&d);
        let mut selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
            {"target":{"kind":"sketch","value":sketch_id(1)}},
            {"target":{"kind":"native","value":{"codec":"f3d","value":{"kind":"text","value":"synthetic-region"}}}}]}});
        let (selected, dependencies) =
            swept_profile(Some(&selection), &feature_id(2), &plan, &sketches).unwrap();
        assert_eq!(
            selected,
            json!({"kind":"sketch_selection","value":{"sketch":sketch_id(1),"selections":["synthetic-region"]}})
        );
        assert_eq!(dependencies, [feature_id(1)]);
        selection["picks"]["value"][1]["target"]["value"]["value"]["kind"] = json!("bytes");
        assert!(swept_profile(Some(&selection), &feature_id(2), &plan, &sketches).is_err());
    }

    #[test]
    fn missing_revolve_operands_keep_the_named_refusal() {
        let d = json!({"scopes":[{"definition":"part","roots":["root"]}],"containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
        let plan = Plan::new(&d).unwrap();
        let sketches = Sketches::new(&d);
        let binder = Binder::new(&d);
        let row = revolve(&json!({"profile":{"at":{"kind":"input"},"picks":{"kind":"unread"}},"output":{"body":{"kind":"solid"},"boolean":{"kind":"new_body"}}}), "f", &plan, &sketches, &binder).unwrap().0;
        assert_eq!(row["value"]["construction"]["kind"], "unresolved");
        assert_eq!(row["value"]["construction"]["value"]["kind"], "profile");
    }

    #[test]
    fn face_origins_and_limits_preserve_historical_operands() {
        let (sketch, entities) = square_sketch(1, 1);
        let d = json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[
                {"kind":"feature","value":feature_id(1)}, {"kind":"feature","value":feature_id(2)}]}}],
            "features":[{"id":feature_id(1),"definition":{"operation":{"kind":"sketch","value":sketch_id(1)}}},
                {"id":feature_id(2),"definition":{"operation":{"kind":"extrude","value":{}}}}],
            "sketches":[sketch],"sketch_entities":entities});
        let mut plan = Plan::new(&d).unwrap();
        plan.input_topologies =
            vec![json!({"id":"input","input_of":feature_id(2),"faces":["test:brep:face#1"]})];
        plan.input_topologies_by_feature
            .insert(feature_id(2), vec![0]);
        let faces = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"entity","value":{"kind":"generated","value":{"kind":"face","feature":feature_id(1),"index":0}}},"resolved":[{"kind":"face","value":"test:brep:face#1"}]}]}});
        let operation = json!({"profile":super::super::tests::whole_sketch(1),
            "direction":{"kind":"profile_normal"},
            "origin":{"kind":"faces","value":{"faces":faces,"offset":{"kind":"literal","value":2.0}}},
            "span":{"kind":"between","start":{"kind":"at_origin"},"end":{"kind":"to_geometry","value":{
                "target":faces,"offset":{"kind":"translated","value":{"kind":"literal","value":3.0}}}}},
            "output":{"body":{"kind":"solid"},"boolean":{"kind":"new_body"}}});
        let run = |op: &Value, plan: &Plan| {
            extrude(
                op,
                &feature_id(2),
                plan,
                &Sketches::new(&d),
                &Binder::new(&d),
            )
        };
        let (row, dependencies) = run(&operation, &plan).unwrap();
        assert_eq!(row["value"]["start"]["kind"], "from_face");
        assert_eq!(row["value"]["start"]["offset"], 2.0);
        assert_eq!(row["value"]["extent"]["side"]["termination"]["offset"], 3.0);
        assert_eq!(row["value"]["start"]["face"]["value"]["state"], "input");
        assert_eq!(dependencies, vec![feature_id(1)]);
        // Native from-face origins use the same historical witness proof as limits.
        let surface =
            json!({"kind":"plane","origin":{"x":0,"y":0,"z":7},"normal":{"x":0,"y":0,"z":1}});
        plan.input_topologies[0]["face_geometry"] =
            json!([{"face":"test:brep:face#1","surface":surface}]);
        let mut from_face = operation.clone();
        from_face["origin"]["value"]["faces"]["picks"]["value"] = json!([{
            "target":{"kind":"native"},"resolved":[{"kind":"face","value":"final-only"}],
            "witness":{"surface":surface}}]);
        let (from_row, _) = run(&from_face, &plan).unwrap();
        assert_eq!(
            from_row["value"]["start"]["face"]["value"]["faces"],
            json!(["test:brep:face#1"])
        );
        let mut face_profile = operation.clone();
        face_profile["profile"] = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"feature_result","value":feature_id(1)},
            "resolved":[{"kind":"face","value":"test:brep:face#1"}]}]}});
        let (row, dependencies) = run(&face_profile, &plan).unwrap();
        assert_eq!(row["value"]["profile"]["value"]["kind"], "historical");
        assert!(dependencies.is_empty());
        plan.input_topologies.clear();
        assert!(run(&face_profile, &plan).unwrap_err().contains("topology"));
        let (unresolved, _) = run(&operation, &plan).unwrap();
        assert_eq!(unresolved["kind"], "extrude");
        assert_eq!(unresolved["value"]["start"]["face"]["kind"], "unresolved");
        assert_eq!(
            unresolved["value"]["extent"]["side"]["termination"]["face"]["kind"],
            "unresolved"
        );
    }
}

#[cfg(test)]
mod native_profile_tests {
    use super::*;
    #[test]
    fn historical_profile_native_record_keeps_the_complete_operand() {
        let original = json!({"kind":"historical_faces","value":{
            "state":"synthetic:model:state#input",
            "faces":["synthetic:model:face#top"],"native":["synthetic cap"]}});
        let mut selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"native","value":{"codec":"synthetic","value":{
                "kind":"text","value":original.to_string()}}}}]}});
        assert_eq!(native_profile(&selection), Some(original.clone()));
        selection["at"]["kind"] = json!("output");
        assert!(native_profile(&selection).is_none());
        // The design wire states the source's name beside the target.
        let beside = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"native","value":{}},
            "native":{"codec":"synthetic","value":{"kind":"text","value":original.to_string()}}}]}});
        assert_eq!(native_profile(&beside), Some(original));
    }

    #[test]
    fn native_profiles_remain_refusal_operands_without_accepting_contexts() {
        let mut selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"native","value":{"codec":"test","value":{"kind":"text","value":"synthetic:profile#1"}}}
        }]}});
        assert_eq!(
            native_profile(&selection).unwrap(),
            json!({"kind":"native","value":"synthetic:profile#1"})
        );
        selection["picks"]["value"][0]["instance"] = json!("unresolved");
        assert!(native_profile(&selection).is_none());
    }
}

#[cfg(test)]
mod sheet_output_tests {
    #[test]
    fn typed_sheet_output_projects_as_a_surface() {
        assert_eq!(
            super::solid(&serde_json::json!({"body":{"kind":"sheet"}})),
            Ok(Some(false))
        );
    }
}

#[cfg(test)]
mod boolean_target_tests {
    use super::*;

    #[test]
    fn all_targets_apply_to_one_or_two_input_bodies() {
        let mut plan = Plan::new(&json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]})).unwrap();
        for bodies in [json!(["body-a"]), json!(["body-a", "body-b"])] {
            plan.input_topologies = vec![json!({"input_of":"consumer","bodies":bodies})];
            for op in ["join", "cut", "intersect"] {
                let output = json!({"boolean":{"kind":"apply",
                    "op":{"kind":op},"targets":{"kind":"all"}}});
                assert_eq!(extrude_op(&output, "consumer", &plan).unwrap(), op);
                assert_eq!(required_op(&output).unwrap(), op);
            }
        }
    }

    #[test]
    fn unsupported_boolean_target_form_keeps_named_refusal() {
        let output = json!({"boolean":{"kind":"apply","op":{"kind":"cut"},
            "targets":{"kind":"native","value":"synthetic"}}});
        assert_eq!(
            required_op(&output).unwrap_err(),
            "its named Boolean targets are not supported yet for this operation"
        );
    }

    #[test]
    fn unread_join_has_one_target_only_with_one_proven_input_body() {
        let mut plan = Plan::new(&json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]})).unwrap();
        let output = json!({"body":{"kind":"solid"},"boolean":{"kind":"apply",
            "op":{"kind":"join"},"targets":{"kind":"selected","at":{"kind":"input"},"picks":{"kind":"unread"}}}});
        plan.input_topologies
            .push(json!({"input_of":"consumer","bodies":["body-a"]}));
        plan.input_index.take();
        assert_eq!(extrude_op(&output, "consumer", &plan).unwrap(), "join");
        plan.input_topologies[0]["bodies"] = json!(["body-a", "body-b"]);
        plan.input_index.take();
        assert!(extrude_op(&output, "consumer", &plan).is_err());
        plan.input_topologies[0]["bodies"] = json!(["body-a"]);
        plan.input_topologies.push(plan.input_topologies[0].clone());
        plan.input_index.take();
        assert!(extrude_op(&output, "consumer", &plan).is_err());
    }

    #[test]
    fn explicit_targets_preserve_a_strict_input_body_subset() {
        let mut plan = Plan::new(&json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]})).unwrap();
        let output = json!({"body":{"kind":"solid"},"boolean":{"kind":"apply",
            "op":{"kind":"cut"},"targets":{"kind":"selected","at":{"kind":"input"},
            "picks":{"kind":"named","value":[{"target":{"kind":"feature_result","value":"test:design:feature#producer"},"resolved":[{"kind":"body","value":"test:geometry:body#1"}]}]}}}});
        assert!(extrude_op(&output, "consumer", &plan)
            .unwrap_err()
            .contains("missing"));
        plan.input_topologies
            .push(json!({"id":"input","input_of":"consumer",
            "bodies":["test:geometry:body#1"]}));
        assert_eq!(extrude_op(&output, "consumer", &plan).unwrap(), "cut");
        plan.input_topologies[0]["bodies"] =
            json!(["test:geometry:body#1", "test:geometry:body#2"]);
        assert_eq!(extrude_op(&output, "consumer", &plan).unwrap(), "cut");
        assert_eq!(
            boolean_subset(&output, "consumer", &plan).unwrap().unwrap()["value"]["bodies"],
            json!(["test:geometry:body#1"])
        );
        for op in ["join", "cut", "intersect"] {
            let mut output = output.clone();
            output["boolean"]["op"]["kind"] = json!(op);
            assert_eq!(named_boolean_op(&output, "consumer", &plan).unwrap(), op);
            assert_eq!(extrude_op(&output, "consumer", &plan).unwrap(), op);
        }
        let mut duplicate = plan.input_topologies[0].clone();
        duplicate["bodies"] = json!(["test:geometry:body#1", "test:geometry:body#1"]);
        let original = std::mem::replace(&mut plan.input_topologies[0], duplicate);
        assert!(boolean_subset(&output, "consumer", &plan)
            .unwrap_err()
            .contains("repeats"));
        plan.input_topologies[0] = original;
        plan.input_topologies[0]["bodies"] = json!(["test:geometry:body#2"]);
        assert!(extrude_op(&output, "consumer", &plan).is_err());
        plan.input_topologies[0]["bodies"] = json!(["test:geometry:body#1"]);
        plan.input_topologies.push(plan.input_topologies[0].clone());
        assert!(extrude_op(&output, "consumer", &plan)
            .unwrap_err()
            .contains("ambiguous"));
    }

    #[test]
    fn only_unproven_picks_by_producer_are_left_to_the_writer() {
        let mut plan = Plan::new(&json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]})).unwrap();
        plan.input_topologies
            .push(json!({"id":"input","input_of":"consumer",
            "bodies":["test:geometry:body#1","test:geometry:body#2"]}));
        let output = |pick: Value| {
            json!({"body":{"kind":"solid"},"boolean":{"kind":"apply",
            "op":{"kind":"cut"},"targets":{"kind":"selected","at":{"kind":"input"},
            "picks":{"kind":"named","value":[pick]}}}})
        };
        let producer = json!({"kind":"feature_result","value":"test:design:feature#producer"});
        let left =
            without_writer_targets(&output(json!({"target":producer})), "consumer", &plan).unwrap();
        assert_eq!(left["boolean"].get("targets"), None);
        assert_eq!(extrude_op(&left, "consumer", &plan).unwrap(), "cut");
        for pick in [
            json!({"target":{"kind":"native","value":{}}}),
            json!({"target":producer,"context":{}}),
            json!({"target":producer,"resolved":[{"kind":"body","value":"test:geometry:body#1"}]}),
        ] {
            assert_eq!(
                without_writer_targets(&output(pick), "consumer", &plan),
                None
            );
        }
        plan.input_topologies.clear();
        assert!(
            without_writer_targets(&output(json!({"target":producer})), "consumer", &plan)
                .is_some()
        );
    }

    #[test]
    fn a_producer_pick_the_stored_states_refute_is_not_left_to_the_writer() {
        let mut plan = Plan::new(&json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]})).unwrap();
        plan.positions = [("maker", 0), ("consumer", 1)]
            .map(|(id, at)| (id.to_owned(), at))
            .into();
        let output = json!({"body":{"kind":"solid"},"boolean":{"kind":"apply",
            "op":{"kind":"cut"},"targets":{"kind":"selected","at":{"kind":"input"},
            "picks":{"kind":"named","value":[{"target":{"kind":"feature_result","value":"maker"}}]}}}});
        let refused = |plan: &Plan, reason: &str| {
            assert_eq!(without_writer_targets(&output, "consumer", plan), None);
            let error = extrude_op(&output, "consumer", plan).unwrap_err();
            assert!(error.contains(reason), "{error}");
        };

        plan.input_topologies =
            vec![json!({"id":"input","input_of":"consumer","bodies":["other","third"]})];
        plan.target_producers
            .insert("maker".into(), vec!["body".into()]);
        refused(&plan, "consumed");

        plan.input_topologies[0]["bodies"] = json!(["body", "second", "other"]);
        let made = vec!["body".to_owned(), "second".to_owned()];
        plan.target_producers.insert("maker".into(), made.clone());
        plan.target_windows.insert(
            "maker".into(),
            crate::design_history::states::BodyWindow {
                bodies: made,
                stored_after: "maker".into(),
            },
        );
        refused(&plan, "only some input bodies");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod feature_profile_tests {
    use super::*;
    #[test]
    fn annotated_feature_profiles_keep_the_producer_and_dependency() {
        let source = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"feature_result","value":"test:design:feature#producer"},
            "native":{"codec":"f3d","integers":[17]},
            "witness":{"curve":{"kind":"line"}}}]}});
        assert_eq!(
            feature_profile(&source),
            Some("test:design:feature#producer")
        );
        let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
        let plan = Plan::new(&design).unwrap();
        let (profile, dependencies) = swept_profile(
            Some(&source),
            "test:design:feature#consumer",
            &plan,
            &Sketches::new(&design),
        )
        .unwrap();
        assert_eq!(
            profile,
            json!({"kind":"feature","value":"test:design:feature#producer"})
        );
        assert_eq!(dependencies, vec!["test:design:feature#producer"]);
        for field in ["context", "domain", "resolved", "unknown"] {
            let mut selection = source.clone();
            selection["picks"]["value"][0][field] = json!({});
            assert_eq!(feature_profile(&selection), None, "{field}");
        }
    }

    #[test]
    fn bare_feature_results_keep_identity_and_contextual_picks_do_not_collapse() {
        let source = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"feature_result","value":"test:design:feature#1"}}]}});
        assert_eq!(feature_profile(&source), Some("test:design:feature#1"));
        for case in ["state", "resolved", "instance", "native", "several"] {
            let mut pick = source.clone();
            match case {
                "state" => pick["at"] = json!({"kind":"current"}),
                "resolved" => pick["picks"]["value"][0]["resolved"] = json!([]),
                "instance" => pick["picks"]["value"][0]["instance"] = json!({}),
                "native" => pick["native"] = json!({}),
                _ => {
                    let second = pick["picks"]["value"][0].clone();
                    pick["picks"]["value"].as_array_mut().unwrap().push(second);
                }
            }
            assert_eq!(feature_profile(&pick), None, "{case}");
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod revolve_axis_boundary_tests {
    use super::super::tests::{feature_id, sketch_id, square_sketch};
    use super::*;

    #[test]
    fn closed_half_profile_keeps_axis_edge_and_separate_centerline_stays_construction() {
        for separate in [false, true] {
            let (sketch, mut entities) = square_sketch(1, 1);
            for entity in &mut entities {
                entity["construction"] = json!(false);
            }
            let boundary: Vec<_> = entities.iter().map(|e| json!({"entity":e["id"]})).collect();
            let axis_id = if separate {
                let mut axis = entities[3].clone();
                axis["id"] = json!("test:design:sketch-entity#centerline");
                axis["construction"] = json!(true);
                // A separate centerline outside the closed rectangle.
                axis["definition"]["value"]["value"]["start"]["u"] = json!(-2.0);
                axis["definition"]["value"]["value"]["end"]["u"] = json!(-2.0);
                let id = axis["id"].clone();
                entities.push(axis);
                id
            } else {
                entities[3]["id"].clone()
            };
            let profile = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
                {"target":{"kind":"sketch_region","value":{"sketch":sketch_id(1),"region":{"outer":boundary,"holes":[]}}}}]}});
            let axis_selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch_entity","value":axis_id}}]}});
            let operation = json!({"profile":profile,"axis":{"resolved":{"origin":{"x":if separate {-2.0} else {0.0},"y":0.0,"z":0.0},"direction":{"x":0.0,"y":1.0,"z":0.0}},
                "inputs":[{"role":{"subject":"whole","relation":{"kind":"coincident"}},"reference":{"kind":"picks","value":axis_selection}}]},
                "output":{"body":{"kind":"solid"},"boolean":{"kind":"new_body"}}});
            let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
                "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[
                    {"kind":"feature","value":feature_id(1)},{"kind":"feature","value":feature_id(2)}]}}],
                "features":[{"id":feature_id(1),"definition":{"operation":{"kind":"sketch","value":sketch_id(1)}}},
                    {"id":feature_id(2),"definition":{"operation":{"kind":"revolve","value":operation}}}],
                "sketches":[sketch],"sketch_entities":entities});
            let plan = Plan::new(&design).unwrap();
            let sketches = Sketches::new(&design);
            let (row, dependencies) = revolve(
                &operation,
                &feature_id(2),
                &plan,
                &sketches,
                &Binder::new(&Value::Null),
            )
            .unwrap();
            assert_eq!(dependencies, [feature_id(1)]);
            assert_eq!(
                row["value"]["construction"]["value"]["profile"]["kind"],
                "sketch_profiles"
            );
            let (sketch_row, curves, _) = sketches.build(&sketch_id(1)).unwrap();
            assert_eq!(sketch_row["profiles"][0].as_array().unwrap().len(), 4);
            assert_eq!(
                curves.iter().filter(|e| e["construction"] == true).count(),
                usize::from(separate)
            );
            if !separate {
                let mut open_operation = operation.clone();
                open_operation["profile"]["picks"]["value"][0]["target"]["value"]["region"]
                    ["outer"]
                    .as_array_mut()
                    .unwrap()
                    .pop();
                let mut open_design = design.clone();
                open_design["features"][1]["definition"]["operation"]["value"] =
                    open_operation.clone();
                let open_plan = Plan::new(&open_design).unwrap();
                let open_sketches = Sketches::new(&open_design);
                assert!(revolve(
                    &open_operation,
                    &feature_id(2),
                    &open_plan,
                    &open_sketches,
                    &Binder::new(&Value::Null)
                )
                .unwrap_err()
                .contains("is not uniquely closed"));
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod profile_endpoint_point_tests {
    use super::super::tests::{feature_id, sketch_id, square_sketch};
    use super::*;

    #[test]
    fn extrudes_and_revolves_ignore_endpoint_and_isolated_points() {
        for family in ["extrude", "revolve"] {
            for selection_kind in ["sketch", "sketch_entity", "sketch_region"] {
                let mut expected = None;
                for isolated in [false, true] {
                    let (sketch, mut entities) = square_sketch(1, 1);
                    let mut points = Vec::new();
                    for (i, entity) in entities.iter().enumerate() {
                        points.push(json!({"id":format!("test:design:sketch-entity#point{i}"),"sketch":sketch_id(1),
                            "definition":{"kind":"free","value":{"kind":"point","value":entity.pointer("/definition/value/value/start")}},
                            "roles":[],"construction":false}));
                    }
                    if isolated {
                        points.push(json!({"id":"test:design:sketch-entity#isolated","sketch":sketch_id(1),
                            "definition":{"kind":"free","value":{"kind":"point","value":{"u":31.0,"v":27.0}}},"roles":[],"construction":false}));
                    }
                    entities.extend(points);
                    let edges: Vec<_> =
                        entities.iter().map(|e| json!({"entity":e["id"]})).collect();
                    let picks = match selection_kind {
                        "sketch" => json!([{"target":{"kind":"sketch","value":sketch_id(1)}}]),
                        "sketch_entity" => json!(entities
                            .iter()
                            .rev()
                            .map(|e| json!({"target":{"kind":"sketch_entity","value":e["id"]}}))
                            .collect::<Vec<_>>()),
                        _ => {
                            json!([{"target":{"kind":"sketch_region","value":{"sketch":sketch_id(1),"region":{"outer":edges,"holes":[]}}}}])
                        }
                    };
                    let operation = json!({"profile":{"at":{"kind":"input"},"picks":{"kind":"named","value":picks}},
                        "axis":{"inputs":[],"resolved":{"origin":{"x":0.0,"y":0.0,"z":0.0},"direction":{"x":0.0,"y":1.0,"z":0.0}}},
                        "output":{"body":{"kind":"solid"},"boolean":{"kind":"new_body"}}});
                    let mut operation = operation;
                    if family == "extrude" {
                        operation.as_object_mut().unwrap().remove("axis");
                    }
                    // A sweep without a stated extent is refused, so state one.
                    operation["span"] = super::super::tests::blind(2.0);
                    let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
                        "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[
                            {"kind":"feature","value":feature_id(1)},{"kind":"feature","value":feature_id(2)}]}}],
                        "features":[{"id":feature_id(1),"definition":{"operation":{"kind":"sketch","value":sketch_id(1)}}},
                            {"id":feature_id(2),"definition":{"operation":{"kind":family,"value":operation}}}],
                        "sketches":[sketch],"sketch_entities":entities});
                    let plan = Plan::new(&design).unwrap();
                    let sketches = Sketches::new(&design);
                    let binder = Binder::new(&Value::Null);
                    let result = if family == "extrude" {
                        extrude(&operation, &feature_id(2), &plan, &sketches, &binder)
                    } else {
                        revolve(&operation, &feature_id(2), &plan, &sketches, &binder)
                    };
                    let (row, dependencies) = result.unwrap();
                    assert_eq!(dependencies, [feature_id(1)]);
                    if let Some(expected) = &expected {
                        assert_eq!(&row, expected, "{family} {selection_kind}: isolated points must leave the region unchanged");
                    } else {
                        expected = Some(row);
                    }
                    let (sketch, _, _) = sketches.build(&sketch_id(1)).unwrap();
                    assert_eq!(sketch["profiles"][0].as_array().unwrap().len(), 4);
                }
            }
        }
    }
}

#[cfg(test)]
mod chamfer_reference_tests {
    use super::*;

    #[test]
    fn explicit_chamfer_reference_faces_name_the_missing_target_selector() {
        let design = Value::Null;
        let binder = Binder::new(&design);
        for size in [
            json!({"kind":"distances","value":{"first":{"kind":"literal","value":1.0},"second":{"kind":"literal","value":2.0}}}),
            json!({"kind":"distance_angle","value":{"distance":{"kind":"literal","value":1.0},"angle":{"kind":"literal","value":0.6}}}),
        ] {
            let operation = json!({"sets":[{"edges":{},"size":size,
                "reference":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{
                    "target":{"kind":"entity","value":"test:geometry:face#1"}}]}}}]});
            let error = blend(
                "chamfer",
                &operation,
                "test:design:feature#1",
                &[],
                false,
                &binder,
            )
            .unwrap_err();
            assert!(
                error.contains("no reference-face selector for distance2 or angle"),
                "{error}"
            );
        }
    }

    fn topology() -> Value {
        let point = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
        json!({"id":"before","input_of":"f","edges":["e"],"faces":["top","front"],
            "edge_geometry":[{"edge":"e","faces":["top","front"],"start":point(0.,0.,10.),
                "end":point(10.,0.,10.),"interior":point(5.,0.,10.),"tangent":point(1.,0.,0.)}],
            "face_geometry":[
                {"face":"top","surface":{"kind":"plane","origin":point(0.,0.,10.),"normal":point(0.,0.,1.)},"reversed":false},
                {"face":"front","surface":{"kind":"plane","origin":point(0.,0.,0.),"normal":point(0.,1.,0.)},"reversed":true}]})
    }

    fn operation(reference: Value, flip: Option<bool>, size: Value) -> Value {
        let mut set = json!({"edges":{"at":{"kind":"input"},"picks":{"kind":"named","value":[
                {"target":{"kind":"edge","value":"e"},"resolved":[{"kind":"edge","value":"e"}]}]}},
            "size":size,"reference":reference});
        if let Some(flip) = flip {
            set["flip"] = json!({"kind":"literal","value":flip});
        }
        json!({"sets":[set]})
    }

    fn face(id: &str) -> Value {
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
            {"target":{"kind":"native"},"resolved":[{"kind":"face","value":id}]}]}})
    }

    #[test]
    fn a_reference_face_of_the_input_topology_travels_with_its_flip() {
        let design = Value::Null;
        let binder = Binder::new(&design);
        let distances = json!({"kind":"distances","value":{"first":{"kind":"literal","value":1.0},"second":{"kind":"literal","value":3.0}}});
        let angle = json!({"kind":"distance_angle","value":{"distance":{"kind":"literal","value":1.0},"angle":{"kind":"literal","value":0.6}}});
        let states = [topology()];
        for (size, flip) in [
            (&distances, None),
            (&distances, Some(true)),
            (&angle, Some(false)),
        ] {
            let operation = operation(face("front"), flip, size.clone());
            let (row, _) = blend("chamfer", &operation, "f", &states, false, &binder).unwrap();
            let group = &row["value"]["groups"][0];
            assert_eq!(group["reference"]["value"]["faces"], json!(["front"]));
            assert_eq!(group["reference"]["value"]["state"], "before");
            assert_eq!(group["reference_flip"], json!(flip == Some(true)));
            assert_eq!(group["edges"]["value"]["edges"], json!(["e"]));
        }
    }

    #[test]
    fn a_reference_face_that_identifies_nothing_leaves_the_order_to_the_body() {
        let design = Value::Null;
        let binder = Binder::new(&design);
        let size = json!({"kind":"distances","value":{"first":{"kind":"literal","value":1.0},"second":{"kind":"literal","value":3.0}}});
        let record = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
            {"target":{"kind":"native"},"native":{"codec":"synthetic","value":{"integers":[7]}}}]}});
        let unread = json!({"at":{"kind":"input"},"picks":{"kind":"unread"}});
        let mut text = unread.clone();
        text["native"] = json!(["a source record"]);
        for reference in [record, unread, text] {
            let operation = operation(reference, Some(true), size.clone());
            let (row, _) =
                blend("chamfer", &operation, "f", &[topology()], false, &binder).unwrap();
            let group = &row["value"]["groups"][0];
            assert_eq!(group["reference"], json!({"kind":"unread"}));
            assert!(group.get("reference_flip").is_none());
        }
    }

    #[test]
    fn a_reference_face_that_is_not_proven_keeps_the_refusal() {
        let design = Value::Null;
        let binder = Binder::new(&design);
        let size = json!({"kind":"distances","value":{"first":{"kind":"literal","value":1.0},"second":{"kind":"literal","value":3.0}}});
        let states = [topology()];
        let unknown = operation(face("missing"), None, size.clone());
        let bound = operation(face("top"), None, size.clone());
        let mut bound = bound;
        bound["sets"][0]["flip"] = json!({"kind":"parameter","value":"p"});
        let mut native = operation(face("top"), None, size.clone());
        native["sets"][0]["reference"]["native"] = json!(["a source record"]);
        for (operation, states) in [
            (&unknown, &states[..]),
            (&bound, &states[..]),
            (&native, &states[..]),
            (&operation(face("top"), None, size), &[][..]),
        ] {
            let error = blend("chamfer", operation, "f", states, false, &binder).unwrap_err();
            assert!(
                error.contains("no reference-face selector for distance2 or angle"),
                "{error}"
            );
        }
    }
}

#[cfg(test)]
mod curve_tests {
    use super::*;

    #[test]
    fn refusals_name_the_typed_recipe_and_native_label() {
        for family in [
            "spline",
            "helix",
            "projection",
            "intersection",
            "bridge",
            "text",
            "constructed",
            "corner",
            "polygon",
            "point",
            "equation",
            "combined",
            "offset",
            "smoothed",
        ] {
            let reason = curve_refusal(&json!({"definition":{"kind":family}}));
            assert!(reason.contains(family), "{reason}");
            assert!(reason.contains("not projected yet"), "{reason}");
        }
        for name in ["synthetic_composite", "synthetic_split_line"] {
            let reason = curve_refusal(&json!({"definition":{"kind":"native","value":name}}));
            assert!(reason.contains(name), "{reason}");
            assert!(reason.contains("body topology"), "{reason}");
        }
        assert!(curve_refusal(&json!({})).contains("unstated"));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod base_mesh_tests {
    use super::*;

    fn stored(value: Value) -> Projection {
        let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
        project(
            &json!({"kind":"stored","value":value}),
            "mesh",
            &Plan::new(&design).unwrap(),
            &Sketches::new(&design),
            &Binder::new(&Value::Null),
        )
    }

    fn base() -> Value {
        json!({"bodies":[],"tessellations":["test:model:tessellation#2","test:model:tessellation#1"],"origin":{"kind":"base"}})
    }

    #[test]
    fn base_mesh_projects_every_id_in_source_order() {
        let (row, dependencies) = stored(base()).unwrap();
        assert_eq!(
            row,
            json!({"kind":"mesh_import","value":{"tessellations":{
            "kind":"tessellations","value":["test:model:tessellation#2","test:model:tessellation#1"]}}})
        );
        assert!(dependencies.is_empty());
    }

    #[test]
    fn mixed_bodies_and_meshes_are_refused() {
        let mut value = base();
        value["bodies"] = json!(["test:geometry:body#1"]);
        assert!(stored(value).unwrap_err().contains("stored tessellations"));
    }

    #[test]
    fn mesh_without_stated_bodies_is_refused() {
        let mut value = base();
        value.as_object_mut().unwrap().remove("bodies");
        assert!(stored(value).unwrap_err().contains("stored tessellations"));
    }

    #[test]
    fn other_mesh_origins_are_refused() {
        for origin in ["imported", "snapshot"] {
            let mut value = base();
            value["origin"] = json!({"kind":origin});
            assert!(stored(value).unwrap_err().contains("stored tessellations"));
        }
    }
}

pub(super) fn single_body_proof(feature: &str, plan: &Plan) -> Result<bool, String> {
    let Some(position) = plan.positions.get(feature) else {
        return Ok(false);
    };
    let mut count = 0usize;
    let mut earlier: Vec<_> = plan
        .positions
        .iter()
        .filter(|(id, p)| *p < position && plan.owners.get(*id) == plan.owners.get(feature))
        .collect();
    earlier.sort_by_key(|(_, position)| **position);
    for (id, _) in earlier {
        let row = plan
            .features
            .get(id)
            .ok_or("its earlier feature is missing from the plan")?;
        let Some(operation) = plan
            .features
            .get(id)
            .and_then(|f| f.pointer("/definition/operation"))
        else {
            return Ok(false);
        };
        // Sketches and datums cannot add a body, regardless of suppression.
        if matches!(kind(operation), Some("sketch" | "datum")) {
            continue;
        }
        match super::suppressed(row)? {
            Some(false) => {},
            Some(true) => continue,
            None => {
                return Err("its one input body is not proven: an earlier feature does not state whether it is suppressed".into())
            }
        }
        match kind(operation) {
            Some("sketch" | "datum") => continue,
            Some("extrude" | "revolve") => {
                match operation.pointer("/value/output/boolean").and_then(kind) {
                    Some("new_body") if operation.pointer("/value/profile").is_some() => {
                        count = count
                            .checked_add(1)
                            .ok_or("its body count exceeds the limit")?
                    }
                    Some("apply")
                        if count == 1
                            && operation.pointer("/value/profile").is_some()
                            && matches!(
                                operation.pointer("/value/output/boolean/op").and_then(kind),
                                Some("join" | "cut" | "intersect")
                            ) => {}
                    _ => return Ok(false),
                }
            }
            Some("fillet" | "chamfer" | "hole") if count == 1 => {}
            Some("pattern" | "mirror") if count == 1 && additive_seeds(operation, id, plan) => {}
            _ => return Ok(false),
        }
    }
    Ok(count == 1)
}

fn additive_seeds(operation: &Value, feature: &str, plan: &Plan) -> bool {
    let Some(selection) = operation.pointer("/value/seeds/features") else {
        return false;
    };
    if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input")
        || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
    {
        return false;
    }
    let Some(picks) = selection.pointer("/picks/value").and_then(Value::as_array) else {
        return false;
    };
    !picks.is_empty()
        && picks.iter().all(|pick| {
            if pick.pointer("/target/kind").and_then(Value::as_str) != Some("feature_result") {
                return false;
            }
            let Some(id) = pick.pointer("/target/value").and_then(Value::as_str) else {
                return false;
            };
            plan.positions
                .get(id)
                .zip(plan.positions.get(feature))
                .is_some_and(|(a, b)| a < b)
                && plan.features.get(id).is_some_and(|row| {
                    super::suppressed(row) == Ok(Some(false))
                        && matches!(
                            row.pointer("/definition/operation/value/output/boolean/op")
                                .and_then(kind),
                            Some("join" | "cut")
                        )
                        && row
                            .pointer("/definition/operation/value/output/boolean")
                            .and_then(kind)
                            == Some("apply")
                })
        })
}

#[cfg(test)]
mod unsupported_profile_target_tests {
    use super::*;

    #[test]
    fn an_unnamed_native_sketch_explains_the_missing_identity() {
        let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
        let plan = Plan::new(&design).unwrap();
        let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"native","value":{"kind":"sketch"}}}]}});
        assert_eq!(
            profile(Some(&selection), "consumer", &plan, &Sketches::new(&design)).unwrap_err(),
            "its profile names a sketch without saying which one; this is not supported yet"
        );
    }

    #[test]
    fn refusal_names_the_target_kind_without_inferring_a_sketch() {
        let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
        let plan = Plan::new(&design).unwrap();
        let sketches = Sketches::new(&design);
        for target_kind in ["entity", "feature_result", "native", "datum", "future_kind"] {
            let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
                "target":{"kind":target_kind,"value":"synthetic-target"}}]}});
            let reason = profile(Some(&selection), "consumer", &plan, &sketches).unwrap_err();
            assert_eq!(
                reason,
                format!(
                "its profile target kind {target_kind} is not supported yet as a sketch profile")
            );
        }
        let selection =
            json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{}}]}});
        assert_eq!(
            profile(Some(&selection), "consumer", &plan, &sketches).unwrap_err(),
            "its profile target does not state its kind"
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod native_sketch_profile_tests {
    use super::super::tests::{feature_id, sketch_id, square_sketch};
    use super::*;

    fn design() -> Value {
        let (sketch, entities) = square_sketch(1, 1);
        json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[
                {"kind":"feature","value":feature_id(1)},{"kind":"feature","value":feature_id(2)}]}}],
            "features":[{"id":feature_id(1),"definition":{"operation":{"kind":"sketch","value":sketch_id(1)}}},
                {"id":feature_id(2),"definition":{"operation":{"kind":"extrude","value":{}}}}],
            "sketches":[sketch],"sketch_entities":entities})
    }
    fn selection(point: Option<[f64; 3]>) -> Value {
        let mut pick = json!({"target":{"kind":"native","value":{"within":{"kind":"sketch","value":sketch_id(1)}}},
            "native":{"codec":"test","value":{"kind":"text","value":"opaque; never interpret this"}}});
        if let Some([x, y, z]) = point {
            pick["witness"] = json!({"point":{"x":x,"y":y,"z":z}});
        }
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[pick]}})
    }
    fn run(d: &Value, s: &Value) -> Result<(Value, Vec<String>), String> {
        swept_profile(
            Some(s),
            &feature_id(2),
            &Plan::new(d).unwrap(),
            &Sketches::new(d),
        )
    }
    fn circle(id: &str, u: f64) -> Value {
        json!({"id":id,"sketch":sketch_id(1),"construction":false,
            "definition":{"kind":"free","value":{"kind":"circle","value":{"center":{"u":u,"v":0.0},"radius":2.0}}}})
    }
    #[test]
    fn existing_whole_sketch_with_native_annotation_keeps_its_path() {
        let mut s = super::super::tests::whole_sketch(1);
        let annotation = selection(None)["picks"]["value"][0].clone();
        s["picks"]["value"].as_array_mut().unwrap().push(annotation);
        let d = design();
        assert!(native_sketch_profile(
            &s,
            &feature_id(2),
            &Plan::new(&d).unwrap(),
            &Sketches::new(&d)
        )
        .unwrap()
        .is_none());
        assert_eq!(run(&d, &s).unwrap().0["kind"], "sketch_selection");
    }

    #[test]
    fn a_name_that_states_the_input_faces_keeps_them() {
        let faces =
            json!({"kind":"historical_faces","value":{"state":"s","faces":["f"],"native":[]}});
        let mut s = selection(None);
        s["picks"]["value"][0]["native"]["value"]["value"] = json!(faces.to_string());
        assert_eq!(run(&design(), &s).unwrap().0, faces);
    }

    #[test]
    fn an_oversized_sketch_is_refused_for_its_size() {
        let mut d = design();
        let mut entities = vec![circle("circle-a", 0.0)];
        for n in 0..256 {
            let mut helper = circle(&format!("helper-{n}"), 0.0);
            helper["construction"] = json!(true);
            entities.push(helper);
        }
        d["sketch_entities"] = json!(entities);
        assert!(run(&d, &selection(None))
            .unwrap_err()
            .contains("more than 256 sketch entities"));
    }

    #[test]
    fn native_polygon_uses_complete_boundary_and_normal_input_carrier() {
        for witness in [None, Some([5.0, 5.0, 0.0])] {
            let (row, dependencies) = run(&design(), &selection(witness)).unwrap();
            assert_eq!(dependencies, vec![feature_id(1)]);
            assert_eq!(row["kind"], "sketch_regions");
            assert_eq!(row["value"]["regions"][0]["kind"], "trimmed");
            assert_eq!(
                row["value"]["regions"][0]["outer_boundary"]
                    .as_array()
                    .unwrap()
                    .len(),
                4
            );
        }
        let mut d = design();
        d["containers"][0]["value"]["members"]
            .as_array_mut()
            .unwrap()
            .reverse();
        assert!(run(&d, &selection(None))
            .unwrap_err()
            .contains("not available before"));
        let mut pick = selection(None);
        pick["at"] = json!({"kind":"current"});
        assert!(run(&design(), &pick).is_err());
    }
    #[test]
    fn native_point_must_be_strictly_inside_and_in_the_sketch_plane() {
        for point in [[20.0, 5.0, 0.0], [0.0, 5.0, 0.0], [5.0, 5.0, 1.0]] {
            assert!(run(&design(), &selection(Some(point))).is_err());
        }
        let mut d = design();
        d["sketches"][0]["plane"]["resolved"]["origin"]["z"] = json!(3.0);
        assert!(run(&d, &selection(Some([5.0, 5.0, 3.0]))).is_ok());
        assert!(run(&d, &selection(Some([5.0, 5.0, 0.0]))).is_err());
    }
    #[test]
    fn a_witness_of_the_sketch_plane_alone_leaves_the_only_region() {
        let plane = |z: f64, normal: [f64; 3]| {
            let [x, y, w] = normal;
            let mut s = selection(None);
            s["picks"]["value"][0]["witness"] = json!({"curves":[],"surface":{"kind":"plane",
                "origin":{"x":40.0,"y":-3.0,"z":z},"normal":{"x":x,"y":y,"z":w}}});
            s
        };
        let whole = run(&design(), &selection(None)).unwrap();
        for normal in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
            assert_eq!(run(&design(), &plane(0.0, normal)).unwrap(), whole);
        }
        for (z, normal) in [(1.0, [0.0, 0.0, 1.0]), (0.0, [1.0, 0.0, 0.0])] {
            assert!(run(&design(), &plane(z, normal)).is_err());
        }
        // The plane does not say which of two regions is meant.
        let mut d = design();
        d["sketch_entities"] = json!([circle("circle-a", 0.0), circle("circle-b", 8.0)]);
        assert!(run(&d, &plane(0.0, [0.0, 0.0, 1.0])).is_err());
        let mut both = plane(0.0, [0.0, 0.0, 1.0]);
        both["picks"]["value"][0]["witness"]["point"] = json!({"x":5.0,"y":5.0,"z":0.0});
        assert!(run(&design(), &both).is_err());
    }
    #[test]
    fn native_circle_witness_selects_one_disjoint_region_and_requires_uniqueness_without_it() {
        let mut d = design();
        d["sketch_entities"] = json!([circle("circle-a", 0.0)]);
        assert!(run(&d, &selection(None)).is_ok());
        d["sketch_entities"] = json!([circle("circle-a", 0.0), circle("circle-b", 8.0)]);
        assert!(run(&d, &selection(None)).is_err());
        let (row, _) = run(&d, &selection(Some([8.0, 0.0, 0.0]))).unwrap();
        assert_eq!(
            row["value"]["regions"][0]["outer_boundary"][0]["entity"],
            "circle-b"
        );
        assert!(run(&d, &selection(Some([4.0, 0.0, 0.0]))).is_err());
        d["sketch_entities"] = json!([circle("circle-a", 0.0), circle("circle-b", 1.0)]);
        assert!(run(&d, &selection(Some([0.5, 0.0, 0.0]))).is_err());
    }
    #[test]
    fn native_region_rejects_self_crossings_nested_circles_and_unstated_curves() {
        let mut d = design();
        let a = json!({"u":0.0,"v":0.0});
        let b = json!({"u":10.0,"v":10.0});
        let c = json!({"u":0.0,"v":10.0});
        let e = json!({"u":10.0,"v":0.0});
        for (index, (start, end)) in [
            (a.clone(), b.clone()),
            (b, c.clone()),
            (c, e.clone()),
            (e, a),
        ]
        .into_iter()
        .enumerate()
        {
            d["sketch_entities"][index]["definition"]["value"]["value"] =
                json!({"start":start,"end":end});
        }
        assert!(run(&d, &selection(None)).is_err());
        assert!(run(&d, &selection(Some([5.0, 5.0, 0.0]))).is_err());
        d["sketch_entities"] = json!([circle("outer", 0.0), circle("inner", 0.0)]);
        d["sketch_entities"][1]["definition"]["value"]["value"]["radius"] = json!(1.0);
        assert!(run(&d, &selection(Some([0.0, 0.0, 0.0]))).is_err());
        let mut d = design();
        d["sketch_entities"][0]["definition"] =
            json!({"kind":"defined","value":{"form":{"kind":"line"}}});
        assert!(run(&d, &selection(None)).is_err());
    }

    fn extrude_of(d: &Value, operation: &Value) -> Projection {
        extrude(
            operation,
            &feature_id(2),
            &Plan::new(d).unwrap(),
            &Sketches::new(d),
            &Binder::new(d),
        )
    }
    fn blind(profile: &Value, body: &str, direction: &Value) -> Value {
        json!({"profile":profile,"direction":direction,
            "span":{"kind":"between","start":{"kind":"at_origin"},
                "end":{"kind":"amount","value":{"kind":"literal","value":2.0}}},
            "output":{"body":{"kind":body},"boolean":{"kind":"new_body"}}})
    }

    #[test]
    fn a_surface_of_a_pick_that_states_only_its_sketch_is_refused() {
        let normal = json!({"kind":"profile_normal"});
        let operation = blind(&selection(None), "sheet", &normal);
        assert!(extrude_of(&design(), &operation)
            .unwrap_err()
            .contains("which sketch curves"));
    }

    #[test]
    fn an_extrusion_along_a_stated_vector_reads_the_same_indirect_pick() {
        let along = json!({"kind":"along","direction":{"resolved":{"x":0.0,"y":0.0,"z":1.0}}});
        let (row, dependencies) =
            extrude_of(&design(), &blind(&selection(None), "solid", &along)).unwrap();
        assert_eq!(row["value"]["direction"]["kind"], "profile_normal");
        assert_eq!(dependencies, vec![feature_id(1)]);
    }

    #[test]
    fn a_stated_resolution_beside_the_sketch_is_read_as_one() {
        let mut s = selection(None);
        s["picks"]["value"][0]["resolved"] = json!([{"kind":"sketch","value":sketch_id(1)}]);
        assert_eq!(run(&design(), &s).unwrap().1, vec![feature_id(1)]);
    }

    #[test]
    fn a_resolution_in_a_sketch_the_pick_does_not_name_is_refused() {
        let mut d = design();
        let (other, entities) = square_sketch(2, 3);
        d["sketches"].as_array_mut().unwrap().push(other);
        d["sketch_entities"]
            .as_array_mut()
            .unwrap()
            .extend(entities.clone());
        d["features"].as_array_mut().unwrap().push(
            json!({"id":feature_id(3),"definition":{"operation":{"kind":"sketch","value":sketch_id(2)}}}),
        );
        d["containers"][0]["value"]["members"]
            .as_array_mut()
            .unwrap()
            .insert(1, json!({"kind":"feature","value":feature_id(3)}));
        let outer: Vec<Value> = entities.iter().map(|e| json!({"entity":e["id"]})).collect();
        for resolved in [
            json!({"kind":"sketch","value":sketch_id(2)}),
            json!({"kind":"sketch_region","value":{"sketch":sketch_id(2),
                "region":{"outer":outer,"holes":[]}}}),
            json!({"kind":"sketch_entity","value":entities[0]["id"]}),
        ] {
            let mut s = selection(None);
            s["picks"]["value"][0]["resolved"] = json!([resolved]);
            assert!(run(&d, &s)
                .unwrap_err()
                .contains("not in the sketch its pick names"));
        }
    }

    #[test]
    fn a_pick_read_outside_the_input_state_says_so() {
        let mut s = selection(None);
        s["at"] = json!({"kind":"current"});
        assert_eq!(
            run(&design(), &s).unwrap_err(),
            "its profile is read in a state other than its input"
        );
    }

    #[test]
    fn several_names_of_one_region_state_it_once_through_an_encoded_sketch_id() {
        let mut s = selection(None);
        s["picks"]["value"][0]["target"]["value"]["within"]["value"] =
            json!(sketch_id(1).replace(':', "%3A"));
        let mut second = s["picks"]["value"][0].clone();
        second["native"]["value"]["value"] = json!("another name");
        s["picks"]["value"].as_array_mut().unwrap().push(second);
        let (row, _) = run(&design(), &s).unwrap();
        assert_eq!(row["value"]["sketch"], sketch_id(1));
        assert_eq!(row["value"]["regions"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_witness_that_states_nothing_is_no_witness() {
        let mut s = selection(None);
        s["picks"]["value"][0]["witness"] = json!({"curves":[]});
        assert_eq!(
            run(&design(), &s).unwrap(),
            run(&design(), &selection(None)).unwrap()
        );
    }

    #[test]
    fn a_pick_of_a_sketch_outside_the_history_carries_it() {
        let mut d = design();
        d["containers"][0]["value"]["members"] = json!([{"kind":"feature","value":feature_id(2)}]);
        d["features"].as_array_mut().unwrap().remove(0);
        d["features"][0]["definition"]["operation"]["value"]["profile"] = selection(None);
        let plan = Plan::new(&d).unwrap();
        let (row, dependencies) = swept_profile(
            Some(&selection(None)),
            &feature_id(2),
            &plan,
            &Sketches::new(&d),
        )
        .unwrap();
        assert_eq!(row["kind"], "sketch_regions");
        assert_eq!(dependencies.len(), 1);
        assert!(plan.borrowed.contains(&sketch_id(1)));
    }

    #[test]
    fn native_profile_refuses_open_unknown_and_contextual_geometry() {
        let mut d = design();
        d["sketch_entities"].as_array_mut().unwrap().pop();
        assert!(run(&d, &selection(None)).is_err());
        let mut s = selection(None);
        s["picks"]["value"][0]["instance"] = json!({"path":[]});
        assert!(run(&design(), &s).is_err());
        // A pick that states no sketch stays the source's opaque operand, which the
        // mapper refuses.
        let mut s = selection(None);
        s["picks"]["value"][0]["target"] = json!({"kind":"native"});
        let (row, dependencies) = run(&design(), &s).unwrap();
        assert_eq!(
            row,
            json!({"kind":"native","value":"opaque; never interpret this"})
        );
        assert!(dependencies.is_empty());
        let mut s = selection(Some([5.0, 5.0, 0.0]));
        s["picks"]["value"][0]["witness"]["surface"] = json!({"kind":"plane"});
        assert!(run(&design(), &s).is_err());
        let mut d = design();
        d["sketch_entities"]
            .as_array_mut()
            .unwrap()
            .push(circle("unused-closed", 20.0));
        assert!(run(&d, &selection(None)).is_err());
    }
}
