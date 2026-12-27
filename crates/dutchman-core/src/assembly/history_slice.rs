//! The design-layer history a component's slice keeps.
//!
//! A slice keeps the design records of the rows it keeps, by identity. Scopes and containers
//! share no identity with a model row, so the slice states its own history here: one scope and
//! one timeline holding the kept features in the order the source states them. A sketch feature
//! another component builds that this one uses comes first, owned by this component, with its
//! sketch's plane moved from that component's coordinates into this one's.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::document::Design;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use crate::placement::Placement3x4;

/// Keep the parameters of the slice's features, and parameter bindings from the design itself
/// even when the projected parameter table declines a scope. Parameter IDs are opaque: stream
/// paths and member qualifiers remain part of the identity. Follow parameter expressions too,
/// without copying unrelated parameters.
///
/// A Fusion parameter goes with the feature that owns it. A slice that holds no component of its
/// own starts with every parameter, and one whose owner stayed in another component would make
/// the parameter table decline the whole scope, so it is dropped here unless the slice names it.
/// One that the slice names becomes a parameter of the scope. One of the slice's own that
/// nothing names is added only where the parameter table can still be read with it.
pub(super) fn parameters(slice: &mut Design, source: &Design) -> Result<(), String> {
    if source.parameters.len() > 100_000 {
        return Err("the design has too many parameter records".into());
    }
    let features: BTreeSet<String> = slice
        .features
        .iter()
        .map(|feature| feature.id.as_str().to_owned())
        .collect();
    // Whether the feature that owns a Fusion parameter is in the slice, when one owns it.
    let held = |parameter: &DesignParameter| match &parameter.owner {
        Some(ParameterOwner::Feature(owner)) if parameter.id.as_str().starts_with("f3d:") => {
            Some(features.contains(owner.as_str()))
        }
        _ => None,
    };
    slice
        .parameters
        .retain(|parameter| held(parameter).is_none());
    let parameters: BTreeMap<_, _> = source
        .parameters
        .iter()
        .map(|parameter| (parameter.id.as_str(), parameter))
        .collect();
    let mut kept: BTreeSet<String> = slice
        .parameters
        .iter()
        .map(|parameter| parameter.id.as_str().to_owned())
        .collect();
    let mut pending = vec![serde_json::to_value(&*slice).map_err(|err| err.to_string())?];
    while let Some(value) = pending.pop() {
        match value {
            Value::String(id) => {
                if let Some(parameter) = parameters.get(id.as_str()) {
                    if kept.insert(id) {
                        pending
                            .push(serde_json::to_value(parameter).map_err(|err| err.to_string())?);
                    }
                }
            }
            Value::Array(values) => pending.extend(values),
            Value::Object(values) => pending.extend(values.into_values()),
            _ => {}
        }
    }
    add_unnamed_owned(&mut kept, source, &parameters, &held)?;
    slice.parameters = source
        .parameters
        .iter()
        .filter(|parameter| kept.contains(parameter.id.as_str()))
        .cloned()
        .map(|mut parameter| {
            if held(&parameter) == Some(false) {
                parameter.owner = None;
                // Its place among its owner's parameters says nothing among the scope's.
                parameter.position = None;
            }
            parameter
        })
        .collect();
    Ok(())
}

/// Adds to `kept` the parameters that the slice's features own and nothing in it names, each
/// with what it names, where the complete read of the table still succeeds: every row added is
/// one it can take, owned by a feature in a timeline, at a place no other row has.
fn add_unnamed_owned(
    kept: &mut BTreeSet<String>,
    source: &Design,
    parameters: &BTreeMap<&str, &DesignParameter>,
    held: &dyn Fn(&DesignParameter) -> Option<bool>,
) -> Result<(), String> {
    let timed: BTreeSet<String> = crate::design_history::histories(source)
        .into_iter()
        .flatten()
        .flat_map(|history| history.members)
        .collect();
    // The place of a row among its owner's. A row whose owner stayed outside loses its place.
    let place = |parameter: &DesignParameter| {
        let position = parameter
            .position
            .filter(|_| held(parameter) != Some(false))?;
        Some((
            format!("{:?} {:?}", parameter.scope, parameter.owner),
            position,
        ))
    };
    let mut places: BTreeSet<_> = kept
        .iter()
        .filter_map(|id| place(parameters.get(id.as_str()).copied()?))
        .collect();
    for candidate in &source.parameters {
        if held(candidate) != Some(true) {
            continue;
        }
        let mut pending = vec![candidate.id.as_str().to_owned()];
        let mut added = BTreeSet::new();
        let mut added_places = BTreeSet::new();
        let mut reads = true;
        while let Some(id) = pending.pop() {
            if kept.contains(&id) || added.contains(&id) {
                continue;
            }
            let Some(&parameter) = parameters.get(id.as_str()) else {
                reads = false;
                break;
            };
            let row = serde_json::to_value(parameter).map_err(|err| err.to_string())?;
            let Some(named) = crate::design_history::readable_parameter(&row) else {
                reads = false;
                break;
            };
            let untimed = held(parameter) == Some(true)
                && !matches!(&parameter.owner,
                    Some(ParameterOwner::Feature(owner)) if timed.contains(owner.as_str()));
            let taken =
                place(parameter).is_some_and(|at| places.contains(&at) || !added_places.insert(at));
            if untimed || taken {
                reads = false;
                break;
            }
            pending.extend(named);
            added.insert(id);
        }
        if reads {
            kept.extend(added);
            places.extend(added_places);
        }
    }
    Ok(())
}

/// Replaces the recipe of each step in `refused` with a refusal that states why. The step keeps
/// its identity, name and position, and names nothing the slice may not hold.
pub(super) fn refuse(
    slice: &mut Design,
    refused: &BTreeMap<String, impl AsRef<str>>,
) -> Result<(), String> {
    for feature in &mut slice.features {
        let Some(reason) = refused.get(feature.id.as_str()) else {
            continue;
        };
        feature.definition =
            serde_json::from_value(json!({"operation": {"kind": "native", "value": {
            "kind": "dutchman:validation-refused", "native_options": {},
            "source_settings": {"dutchman:validation_reason": {"kind": "text",
                "value": {"kind": "literal", "value": reason.as_ref()}}}}}}))
            .map_err(|err| err.to_string())?;
        feature.placement = None;
        feature.driven_by = None;
    }
    Ok(())
}

/// Why a step past the end of its body is refused where no bar can leave it out.
const PAST_END: &str =
    "the source ends this body before this step, and a later step of the same part builds on";

/// The step the bar of a slice goes before, `None` for the end of its timeline. A part can be made
/// of a root that ends early beside the main one: its bar goes before the first step past that
/// end. The steps of `aside` build nothing in a body, so one of them may come after the bar; an
/// earlier step that reads it still gets it. `Err` names the steps past the end that a bar can't
/// leave out, because a step that builds comes after them.
fn bar<'a>(
    members: &[&'a str],
    history: &crate::design_history::ScopeHistory,
    aside: &BTreeSet<String>,
) -> Result<Option<&'a str>, Vec<&'a str>> {
    if let Some(id) = members.iter().find(|id| history.rolled_back.contains(**id)) {
        return Ok(Some(*id));
    }
    let mut past = members
        .iter()
        .copied()
        .skip_while(|id| !history.ended.contains(*id));
    let first = past.next();
    if past.any(|id| !history.ended.contains(id) && !aside.contains(id)) {
        return Err(members
            .iter()
            .copied()
            .filter(|id| history.ended.contains(*id) && !aside.contains(*id))
            .collect());
    }
    Ok(first)
}

/// The identity of the timeline a slice writes.
const TIMELINE: &str = "dutchman:slice:container#timeline";

/// Writes the history of the kept features of `design` into `slice`, whose design records were
/// picked by identity from `design`. `carried` maps the sketches carried in from another
/// component to the movement of their plane, and `carried_features` are the features that build
/// them, which become `definition`'s own.
pub(super) fn retain(
    slice: &mut CadIr,
    source: &CadIr,
    slices: &super::slicing::Index<'_>,
    carried: &BTreeMap<String, Placement3x4>,
    carried_features: &BTreeSet<String>,
    definition: Option<&str>,
) -> Result<(), String> {
    let design = &source.design;
    let bodies = &slice.geometry;
    let slice = &mut slice.design;
    if slice.features.is_empty() {
        return Ok(());
    }
    // A sketch a feature of another component owns, carried in, is built by a sketch feature of
    // this component's own: the source states none, so one is written. It takes the id the
    // source's rows give the feature that carries the sketch.
    let mut written: Vec<String> = Vec::new();
    for sketch in &mut slice.sketches {
        if !carried.contains_key(sketch.id.as_str()) {
            continue;
        }
        let id = crate::design_history::synthetic(sketch.owner.as_str(), sketch.id.as_str());
        if !carried_features.contains(&id) || slice.features.iter().any(|f| f.id.as_str() == id) {
            continue;
        }
        let carrier = json!({"id": id, "name": sketch.name.clone().unwrap_or_else(|| id.clone()),
            "definition": {"operation": {"kind": "sketch", "value": sketch.id.as_str()}}});
        slice
            .features
            .push(serde_json::from_value(carrier).map_err(|err| err.to_string())?);
        sketch.owner = serde_json::from_value(json!(id)).map_err(|err| err.to_string())?;
        written.push(id);
    }
    let kept: BTreeSet<&str> = slice.features.iter().map(|f| f.id.as_str()).collect();
    // The history the source states. A source history the design layer does not state completely
    // leaves the slice without one, as before.
    let Some(histories) = crate::design_history::histories(design) else {
        return if carried.is_empty() {
            Ok(())
        } else {
            Err("the history a carried sketch comes from is not stated completely".to_owned())
        };
    };
    let own = |history: &crate::design_history::ScopeHistory| {
        history.members.iter().any(|id| kept.contains(id.as_str()))
    };
    let primary = histories
        .iter()
        .filter(|history| own(history))
        .max_by_key(|history| {
            let named = definition == Some(history.definition.as_str());
            let count = history
                .members
                .iter()
                .filter(|id| kept.contains(id.as_str()))
                .count();
            (named, count, std::cmp::Reverse(history.definition.clone()))
        });
    let Some(primary) = primary else {
        return if carried.is_empty() {
            Ok(())
        } else {
            Err("the history a carried sketch comes from is not stated completely".to_owned())
        };
    };
    // Features of other components come first, as every projected history orders them.
    let others = histories
        .iter()
        .filter(|history| history.definition != primary.definition);
    let mut past_end = BTreeMap::new();
    let members: Vec<&str> = written
        .iter()
        .map(String::as_str)
        .chain(
            others
                .chain(std::iter::once(primary))
                .flat_map(|history| history.members.iter())
                .map(String::as_str)
                .filter(|id| kept.contains(id)),
        )
        .collect();
    let aside: BTreeSet<String> = slice
        .features
        .iter()
        .filter(|feature| crate::design_history::builds_no_body(feature))
        .map(|feature| feature.id.as_str().to_owned())
        .collect();
    let bar = bar(&members, primary, &aside).unwrap_or_else(|running| {
        past_end.extend(running.into_iter().map(|id| (id.to_owned(), PAST_END)));
        None
    });
    let rollback = bar.map_or_else(
        || json!({"kind": "end"}),
        |id| json!({"kind": "before", "value": {"kind": "feature", "value": id}}),
    );
    let timeline = json!({"kind": "ordered", "value": {
        "id": TIMELINE, "kind": "timeline",
        "members": members.iter().map(|id| json!({"kind": "feature", "value": id})).collect::<Vec<_>>(),
        "folders": [], "rollback": rollback}});
    refuse(slice, &past_end)?;
    let container = serde_json::from_value(timeline).map_err(|err| err.to_string())?;
    let root = serde_json::from_value(json!(TIMELINE)).map_err(|err| err.to_string())?;
    let mut scope: DesignScope = design
        .scopes
        .iter()
        .find(|scope| scope.definition.as_str() == primary.definition)
        .cloned()
        .ok_or("the history's scope is not stated")?;
    let configuration = scope.active_configuration.clone();
    scope.roots = vec![root];
    if scope.active_configuration.as_ref().is_some_and(|active| {
        !slice
            .configurations
            .iter()
            .any(|configuration| &configuration.id == active)
    }) {
        scope.active_configuration = None;
    }
    // An extrude's start or end face can be pinned to the state after a step of another component.
    // The slice holds that state after its own last step before it, when nothing of its bodies
    // changed in between, so the pin goes there with it.
    let own: BTreeSet<&str> = members.iter().copied().collect();
    let mut pinned = Vec::new();
    for (at, feature) in slice.features.iter().enumerate() {
        if matches!(feature.definition.operation, FeatureOperation::Extrude(_)) {
            let row = serde_json::to_value(feature).map_err(|err| err.to_string())?;
            let pins = crate::design_history::extrude_face_pins(&row);
            if pins.iter().any(|pin| !own.contains(pin.as_str())) {
                pinned.push((at, row, pins));
            }
        }
    }
    let pins: BTreeSet<String> = pinned
        .iter()
        .flat_map(|(_, _, pins)| pins)
        .filter(|pin| !own.contains(pin.as_str()))
        .cloned()
        .collect();
    let retained = super::stored_states::retain(
        slice,
        bodies,
        source,
        slices.states(source)?,
        &super::stored_states::Timeline {
            scope: &scope,
            configuration: configuration.as_ref(),
            members: &primary.members,
            container: scope.roots.first().ok_or("the slice has no timeline")?,
            pins: &pins,
        },
    )?;
    slice.evaluations = retained.evaluations;
    for (at, mut row, _) in pinned {
        if let Some(feature) = slice.features.get_mut(at) {
            // An extrude can't end on a face as it was after itself, so such a pin stays.
            let mut same = retained.same.clone();
            same.retain(|_, step| step.as_str() != feature.id.as_str());
            crate::design_history::repin_extrude_faces(&mut row, &same);
            *feature = serde_json::from_value(row).map_err(|err| err.to_string())?;
        }
    }
    refuse(slice, &retained.refused)?;
    slice.scopes = vec![scope];
    slice.containers = vec![container];
    let owner = match definition {
        Some(id) => Some(ProductDefinitionId::mint(id).map_err(|err| err.to_string())?),
        None => None,
    };
    for feature in &mut slice.features {
        if carried_features.contains(feature.id.as_str()) {
            feature.component.clone_from(&owner);
        }
    }
    for sketch in &mut slice.sketches {
        let Some(by) = carried.get(sketch.id.as_str()) else {
            continue;
        };
        let mut row = serde_json::to_value(&*sketch).map_err(|err| err.to_string())?;
        move_plane(&mut row, by).ok_or("a carried sketch's plane is malformed")?;
        *sketch = serde_json::from_value(row)
            .map_err(|_| "a carried sketch's plane is malformed".to_owned())?;
    }
    Ok(())
}

/// The resolved frame of a placed sketch moved by `by`: its origin carried over, its axes
/// turned. `None` for a plane that is not placed with a resolved frame.
fn move_plane(sketch: &mut Value, by: &Placement3x4) -> Option<()> {
    let plane = sketch.get_mut("plane")?;
    if plane.get("kind")?.as_str()? != "placed" {
        return None;
    }
    let frame = plane.get_mut("resolved")?;
    let point = |value: &Value| -> Option<[f64; 3]> {
        Some([
            value.get("x")?.as_f64()?,
            value.get("y")?.as_f64()?,
            value.get("z")?.as_f64()?,
        ])
    };
    let apply = |[x, y, z]: [f64; 3], translate: bool| {
        let at = |[a, b, c, t]: [f64; 4]| a * x + b * y + c * z + if translate { t } else { 0.0 };
        let [first, second, third] = *by;
        json!({"x": at(first), "y": at(second), "z": at(third)})
    };
    let origin = apply(point(frame.get("origin")?)?, true);
    let axes = ["x_axis", "y_axis", "z_axis"]
        .into_iter()
        .map(|key| Some((key, apply(point(frame.get(key)?)?, false))))
        .collect::<Option<Vec<_>>>()?;
    let object = frame.as_object_mut()?;
    object.insert("origin".to_owned(), origin);
    for (key, value) in axes {
        object.insert(key.to_owned(), value);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Isolate timeline retention from body replay. A kept Base Feature stays where the
    /// source timeline puts it; a pin to it must not be moved merely because it is later.
    #[test]
    #[allow(clippy::unwrap_used, clippy::indexing_slicing)]
    fn a_kept_base_feature_keeps_its_order_and_face_pin() {
        use crate::design_history::tests as design;

        for later in [false, true] {
            let base = design::feature(
                1,
                "Base",
                json!({"kind": "stored", "value": {
                    "bodies": ["synthetic:cube:body#0"], "tessellations": [],
                    "origin": {"kind": "base"}, "native_options": {}, "source_settings": {}}}),
            );
            let target = json!({"at": {"kind": "pinned", "value": {"kind": "after",
                "value": {"kind": "feature", "value": design::feature_id(1)}}},
                "picks": {"kind": "named", "value": [{
                    "target": {"kind": "native", "value": {}},
                    "resolved": [{"kind": "face", "value": "synthetic:cube:face#top"}]}]}});
            let consumer = design::feature(
                3,
                "To face",
                design::extrude(
                    1,
                    Some(json!({"kind": "between", "start": {"kind": "at_origin"},
                        "end": {"kind": "to_geometry", "value": {"target": target}}})),
                    design::new_body(),
                ),
            );
            let features = if later {
                vec![consumer, base]
            } else {
                vec![base, consumer]
            };
            let source = design::scopes(features, vec![design::square_sketch(1, 3)], &[]);
            let definition = source.design.scopes[0].definition.as_str();
            let document = json!({"model": {}, "geometry": {}});
            let slices = super::super::slicing::Index::value(&document).unwrap();
            let mut slice = source.clone();
            retain(
                &mut slice,
                &source,
                &slices,
                &BTreeMap::new(),
                &BTreeSet::new(),
                Some(definition),
            )
            .unwrap();
            let histories = crate::design_history::histories(&slice.design).unwrap();
            let members = &histories[0].members;
            let base_at = members.iter().position(|id| *id == design::feature_id(1));
            let consumer_at = members.iter().position(|id| *id == design::feature_id(3));
            assert!(base_at.is_some() && consumer_at.is_some(), "{members:?}");
            assert_eq!(base_at > consumer_at, later, "{members:?}");
            let consumer = slice
                .design
                .features
                .iter()
                .find(|feature| feature.id.as_str() == design::feature_id(3))
                .unwrap();
            assert_eq!(
                crate::design_history::extrude_face_pins(&serde_json::to_value(consumer).unwrap()),
                vec![design::feature_id(1)]
            );
        }
    }

    #[test]
    fn the_bar_goes_before_the_first_step_past_the_end() {
        let set = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect();
        let history = |ended: &[&str], rolled_back: &[&str]| crate::design_history::ScopeHistory {
            definition: "part".to_owned(),
            members: Vec::new(),
            rolled_back: set(rolled_back),
            ended: set(ended),
        };
        let aside: BTreeSet<String> = set(&["Past sketch", "Outside"]);
        let early = history(&["Past sketch", "Past pad"], &[]);
        assert_eq!(bar(&["Pad"], &early, &aside), Ok(None));
        let ends = ["Pad", "Past sketch", "Past pad"];
        assert_eq!(bar(&ends, &early, &aside), Ok(Some("Past sketch")));
        // A sketch outside every body is listed last and builds nothing.
        let outside = ["Pad", "Past sketch", "Past pad", "Outside"];
        assert_eq!(bar(&outside, &early, &aside), Ok(Some("Past sketch")));
        // A step that builds can't be behind the bar, so the ended step may not run either.
        let live = ["Pad", "Past sketch", "Past pad", "Live pad"];
        assert_eq!(bar(&live, &early, &aside), Err(vec!["Past pad"]));
        let main = history(&[], &["Past sketch", "Past pad"]);
        assert_eq!(bar(&ends, &main, &aside), Ok(Some("Past sketch")));
    }
}
