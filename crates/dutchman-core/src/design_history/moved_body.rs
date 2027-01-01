//! A step that brings in a body of another component of the same design: the body was moved or
//! copied there. The design layer states both, and a copy of another file's body too, as stored
//! geometry with a link to its source.

use std::collections::BTreeSet;

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::json::{kind, payload, text};
use crate::placement::{Placement3x4, IDENTITY};
use crate::Report;

/// A body came from another component of the same design without the steps that built it.
pub const CODE_WITHOUT_STEPS: &str = "design-history/moved-body-without-steps";

/// What the report says of such a body, before the reason.
pub(super) const WITHOUT_STEPS: &str = "it is a body that was moved or copied from elsewhere in this same design; it comes over as a solid without its earlier steps";

/// The setting of a move whose bodies the part builds itself, in the steps before it.
const SETTING: &str = "dutchman:moved_bodies";

/// The setting that says why the bodies of a move come over as the solid the source stores.
const KEPT: &str = "dutchman:moved_body_kept";

/// The bodies a move took to another component.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Moved {
    /// The ids the states before the move hold them under.
    pub from: BTreeSet<String>,
    /// Their ids after it.
    pub to: BTreeSet<String>,
    /// Every id the states hold them under, and the bodies used up in building them.
    pub all: BTreeSet<String>,
    /// What takes the coordinates of the component they came from into those of the one that holds
    /// them now: the identity itself where both stand at one place.
    pub by: Placement3x4,
}

impl Moved {
    /// Whether the move changed the bodies' coordinates.
    #[must_use]
    pub fn elsewhere(&self) -> bool {
        self.by != IDENTITY
    }
}

/// The bodies the move `feature` took along, when the part holds the steps that built them.
/// `None` for every other step.
#[must_use]
pub fn moved(feature: &Feature) -> Option<Moved> {
    if !matches!(
        &feature.definition.operation,
        FeatureOperation::Stored { bodies: Some(bodies), .. } if bodies.is_empty()
    ) {
        return None;
    }
    let row = serde_json::to_value(&feature.definition).ok()?;
    in_operation(row.get("operation")?)
}

/// Takes back what the history of the whole design said of the moves that the part `part` builds
/// the bodies of itself: that they come over without their steps. `settled` holds the moves this
/// was done for already.
pub fn withdraw_followed(part: &CadIr, settled: &mut BTreeSet<String>, report: &mut Report) {
    for feature in &part.design.features {
        let id = feature.id.as_str();
        if moved(feature).is_some() && settled.insert(id.to_owned()) {
            report.withdraw(feature.name.as_deref().unwrap_or(id), WITHOUT_STEPS);
        }
    }
}

/// [`moved`], for the operation of a design row.
pub(super) fn in_operation(operation: &Value) -> Option<Moved> {
    serde_json::from_str(setting(operation, SETTING)?).ok()
}

/// The ids before and after a followed move of one body, when the move gave it a new one. For
/// several bodies the source doesn't say which became which.
pub(super) fn renamed(operation: &Value) -> Option<(String, String)> {
    let moved = in_operation(operation)?;
    let mut from = moved.from.into_iter();
    let mut to = moved.to.into_iter();
    let (Some(from), None, Some(to), None) = (from.next(), from.next(), to.next(), to.next())
    else {
        return None;
    };
    (from != to).then_some((from, to))
}

fn setting<'a>(operation: &'a Value, name: &str) -> Option<&'a str> {
    payload(operation)
        .get("source_settings")?
        .get(name)?
        .pointer("/value/value")?
        .as_str()
}

/// Why the bodies of the move `operation` stay the solid the source stores, when that was looked
/// at.
pub(super) fn kept_solid(operation: &Value) -> Option<&str> {
    setting(operation, KEPT)
}

/// Notes on the move `feature` why its bodies stay the solid the source stores.
pub(crate) fn keep_solid(feature: &mut Feature, why: &str) -> Result<(), String> {
    let mut row = serde_json::to_value(&feature.definition).map_err(|err| err.to_string())?;
    let value = row
        .pointer_mut("/operation/value")
        .ok_or("the move of a body is malformed")?;
    set(value, KEPT, why)?;
    feature.definition = serde_json::from_value(row).map_err(|err| err.to_string())?;
    Ok(())
}

fn set(value: &mut Value, name: &str, text: &str) -> Result<(), String> {
    value
        .as_object_mut()
        .ok_or("the move of a body is malformed")?
        .entry("source_settings")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("the move of a body is malformed")?
        .insert(
            name.to_owned(),
            json!({"kind": "text", "value": {"kind": "literal", "value": text}}),
        );
    Ok(())
}

/// Makes the move `feature` hold no body of its own, because the part builds `moved` in the steps
/// before it.
pub(crate) fn hold_nothing(feature: &mut Feature, moved: &Moved) -> Result<(), String> {
    let mut row = serde_json::to_value(&feature.definition).map_err(|err| err.to_string())?;
    let value = row
        .pointer_mut("/operation/value")
        .ok_or("the move of a body is malformed")?;
    let stated = serde_json::to_string(moved).map_err(|err| err.to_string())?;
    set(value, SETTING, &stated)?;
    if let Some(fields) = value.as_object_mut() {
        fields.insert("bodies".to_owned(), json!([]));
    }
    feature.definition = serde_json::from_value(row).map_err(|err| err.to_string())?;
    Ok(())
}

/// The picks that name the source of a linked body, `None` when they are not read or not listed.
pub(crate) fn source_picks(operation: &Value) -> Option<&Vec<Value>> {
    let picks = payload(operation).pointer("/origin/source/picks")?;
    (kind(picks) == Some("named"))
        .then(|| payload(picks).as_array())
        .flatten()
}

/// The one body `pick` resolves to.
pub(crate) fn picked_body(pick: &Value) -> Option<&str> {
    let [entity] = pick.get("resolved")?.as_array()?.as_slice() else {
        return None;
    };
    (kind(entity) == Some("body"))
        .then(|| payload(entity).as_str())
        .flatten()
}

/// Whether the linked body that the step `id` brings in comes from this same document. `false`
/// too when the source doesn't say.
pub(crate) fn within_design(ir: &CadIr, id: &str, operation: &Value) -> bool {
    if kind(operation) != Some("stored")
        || payload(operation).get("origin").and_then(kind) != Some("linked")
    {
        return false;
    }
    // Written only where the whole design showed it. A part cut out of the design no longer holds
    // the other component.
    if setting(operation, KEPT).is_some() || setting(operation, SETTING).is_some() {
        return true;
    }
    let picks = source_picks(operation).map_or(&[][..], Vec::as_slice);
    let mut named: Vec<&str> = payload(operation)
        .pointer("/origin/document/definition")
        .and_then(Value::as_str)
        .into_iter()
        .collect();
    named.extend(picks.iter().filter_map(|pick| {
        let context = pick.get("context")?;
        (kind(context) == Some("definition"))
            .then(|| text(payload(context), "definition"))
            .flatten()
    }));
    let mut known = 0_usize;
    for definition in &ir.model.product_definitions {
        if !named.contains(&definition.id.as_str()) {
            continue;
        }
        known = known.saturating_add(1);
        if matches!(
            definition.storage,
            Storage::External(_)
                | Storage::File {
                    source: Some(_),
                    ..
                }
        ) {
            return false;
        }
    }
    if known > 0 {
        return true;
    }
    // A pick resolves only to what this document holds, in some state.
    let resolved = picks.iter().any(|pick| {
        pick.get("resolved")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|entity| kind(entity) == Some("body"))
    });
    // The Fusion reader names the other design wherever a body comes from one.
    resolved
        || (named.is_empty()
            && id.starts_with("f3d:")
            && payload(operation)
                .pointer("/origin/source")
                .is_some_and(|source| !source.is_null()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::tests as design;
    use super::*;

    fn linked(source: Value) -> Value {
        json!({"kind": "stored", "value": {"bodies": ["test:model:body#b"], "tessellations": [],
            "origin": source, "native_options": {}, "source_settings": {}}})
    }

    fn resolved(bodies: &[&str]) -> Value {
        let bodies: Vec<Value> = bodies
            .iter()
            .map(|id| json!({"kind": "body", "value": id}))
            .collect();
        json!({"kind": "linked", "source": {"at": {"kind": "input"}, "picks": {"kind": "named",
            "value": [{"target": {"kind": "native", "value": {}},
                "native": {"codec": "f3d", "value": {"kind": "integers", "value": [7]}},
                "resolved": bodies}]}}})
    }

    #[test]
    fn a_pick_names_a_body_only_when_it_resolves_to_one() {
        let one = linked(resolved(&["a"]));
        assert_eq!(picked_body(&source_picks(&one).unwrap()[0]), Some("a"));
        for bodies in [&[][..], &["a", "b"][..]] {
            let other = linked(resolved(bodies));
            assert_eq!(picked_body(&source_picks(&other).unwrap()[0]), None);
        }
        assert!(source_picks(&linked(json!({"kind": "linked"}))).is_none());
    }

    #[test]
    fn a_source_in_this_document_is_told_from_one_in_another_file() {
        let mut ir = design::design_only(vec![], vec![], None);
        let mut wire = crate::ir_wire::to_value(&ir).unwrap();
        wire["model"]["product_definitions"]
            .as_array_mut()
            .unwrap()
            .extend([
                json!({"id": "test:model:definition#here"}),
                json!({"id": "test:model:definition#there",
                    "storage": {"kind": "external", "path": "other.prt"}}),
            ]);
        ir = crate::test_products::read(&wire);
        let from = |mut origin: Value, definition: Option<&str>| {
            if let Some(definition) = definition {
                origin["document"] = json!({"definition": definition});
            }
            within_design(&ir, "test:design:feature#1", &linked(origin))
        };
        let bare = json!({"kind": "linked"});
        assert!(from(resolved(&["a"]), None));
        assert!(from(bare.clone(), Some("test:model:definition#here")));
        assert!(!from(resolved(&["a"]), Some("test:model:definition#there")));
        assert!(!from(bare.clone(), None));
        assert!(!from(json!({"kind": "base"}), None));
        // The Fusion reader names the other design, so an unresolved source is in this one.
        assert!(within_design(
            &ir,
            "f3d:model:feature#1",
            &linked(resolved(&[]))
        ));
        assert!(!within_design(&ir, "f3d:model:feature#1", &linked(bare)));
    }

    #[test]
    fn a_part_without_the_other_component_still_says_the_body_is_of_this_design() {
        let ir = design::design_only(vec![], vec![], None);
        let id = design::feature_id(1);
        let origin =
            json!({"kind": "linked", "document": {"definition": "test:model:definition#gone"}});
        let mut feature: Feature =
            serde_json::from_value(design::feature(1, "Moved", linked(origin))).unwrap();
        let within = |feature: &Feature| {
            let row = serde_json::to_value(&feature.definition).unwrap();
            within_design(&ir, &id, &row["operation"])
        };
        assert!(!within(&feature));
        keep_solid(&mut feature, "the reason").unwrap();
        assert!(within(&feature));
        let row = serde_json::to_value(&feature.definition).unwrap();
        assert_eq!(kept_solid(&row["operation"]), Some("the reason"));
    }

    #[test]
    fn a_stored_body_with_a_move_setting_is_not_a_followed_move() {
        let bodies = Moved {
            from: ["before".to_owned()].into(),
            to: ["test:model:body#a".to_owned()].into(),
            all: ["before".to_owned()].into(),
            by: IDENTITY,
        };
        let mut operation = linked(resolved(&["test:model:body#a"]));
        set(
            &mut operation["value"],
            SETTING,
            &serde_json::to_string(&bodies).unwrap(),
        )
        .unwrap();
        let feature: Feature =
            serde_json::from_value(design::feature(1, "Stored", operation)).unwrap();
        assert_eq!(moved(&feature), None);
    }

    #[test]
    fn a_followed_move_holds_no_body_and_keeps_what_it_moved() {
        let mut feature: Feature = serde_json::from_value(design::feature(
            1,
            "Moved",
            linked(resolved(&["test:model:body#a"])),
        ))
        .unwrap();
        assert_eq!(moved(&feature), None);
        let bodies = Moved {
            from: BTreeSet::from(["a".to_owned()]),
            to: BTreeSet::from(["b".to_owned()]),
            all: BTreeSet::from(["a".to_owned(), "b".to_owned()]),
            by: [
                [0.0, -1.0, 0.0, 12.5],
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, -40.0],
            ],
        };
        assert!(bodies.elsewhere());
        hold_nothing(&mut feature, &bodies).unwrap();
        assert_eq!(moved(&feature), Some(bodies));
        let row = serde_json::to_value(&feature.definition).unwrap();
        assert_eq!(row["operation"]["value"]["bodies"], json!([]));
        assert_eq!(row["operation"]["value"]["origin"]["kind"], "linked");
    }
}
