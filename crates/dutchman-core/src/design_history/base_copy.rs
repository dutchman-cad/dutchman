//! `FreeCAD`'s base feature (`PartDesign::FeatureBase`): the first step of a Body that copies
//! another object's shape. The design layer states it as a copy of its source, and the
//! document stores the copy's own shape, placement applied, as the state after the step. The
//! step comes over as that solid, so the Body's later steps rebuild on it. The source is not
//! rebuilt for it: a copy of a copy, and several copies of one source, each take their own
//! stored shape.

use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::json::{kind, payload, rows, text};

/// Whether a design feature is a `FreeCAD` base feature. The reader states a refinement and a
/// reversal as copies too, and marks each; a base feature has neither mark.
pub(super) fn is_base_copy(feature: &Value) -> bool {
    text(feature, "id").is_some_and(|id| id.starts_with("fcstd:"))
        && feature
            .pointer("/definition/operation")
            .is_some_and(|operation| {
                kind(operation) == Some("extract") && payload(operation).get("reversed").is_none()
            })
        && feature
            .pointer("/definition/refine")
            .and_then(Value::as_bool)
            != Some(true)
}

/// The row of the base feature `feature`, and what the report says about it; why the file does
/// not state the solid it starts from, else. `stored` counts the solids of the state the file
/// keeps after it.
pub(super) fn project(
    ir: &CadIr,
    design: &Value,
    feature: &Value,
    stored: usize,
) -> Result<(Value, String), String> {
    let id = text(feature, "id").ok_or("its base copy has no identity")?;
    let (container, members) = ir
        .design
        .containers
        .iter()
        .find_map(|container| match container {
            Container::Ordered {
                id: container,
                members,
                ..
            } if members
                .iter()
                .any(|member| matches!(member, Member::Feature(held) if held.as_str() == id)) =>
            {
                Some((container, members))
            }
            _ => None,
        })
        .ok_or("its base copy belongs to no Body")?;
    let current = ir
        .design
        .scopes
        .iter()
        .flat_map(|scope| &scope.current)
        .find(|current| match &current.at {
            Position::Start(start) => start == container,
            Position::After(Member::Container(after)) => after == container,
            Position::After(member) => members.contains(member),
        });
    let bodies: Vec<&str> = current
        .into_iter()
        .flat_map(|current| &current.bodies)
        .map(BodyId::as_str)
        .filter(|body| {
            ir.geometry
                .bodies
                .iter()
                .any(|held| held.id.as_str() == *body)
        })
        .collect();
    let is_tip = current.is_some_and(|current| {
        matches!(&current.at, Position::After(Member::Feature(tip)) if tip.as_str() == id)
    });
    let selection = selection(is_tip, stored, &bodies)?;
    let source = source_name(design, feature)
        .map_or_else(|| "another object".to_owned(), |name| format!("\"{name}\""));
    Ok((
        json!({"kind": "base_feature", "value": {"bodies": selection}}),
        format!(
            "came over as a solid: the shape this file stores for its copy of {source}, with its \
             placement; it does not follow later changes to {source}"
        ),
    ))
}

/// The body selection of a base feature's row. `is_tip` says the Body ends at the base
/// feature, `stored` counts the solids of the state the file keeps after it, and `current` are
/// the Body's own bodies.
fn selection(is_tip: bool, stored: usize, current: &[&str]) -> Result<Value, String> {
    let resolved = |bodies: &[&str]| {
        json!({"kind": "resolved",
        "value": {"bodies": bodies, "native": "design stored bodies"}})
    };
    if is_tip {
        // The Body's shape is the base feature's own.
        return if current.is_empty() {
            Err("the file keeps no shape for its base copy".to_owned())
        } else {
            Ok(resolved(current))
        };
    }
    match (stored, current) {
        // The Body's one solid is what the later steps make of the stored one.
        (1, [_]) => Ok(resolved(current)),
        (1, _) => Ok(json!({"kind": "unresolved"})),
        (0, _) => Err(
            "the file keeps no shape for its base copy as it was before the later steps".to_owned(),
        ),
        _ => Err(format!(
            "its base copy holds {stored} solids and later steps follow, which is not supported yet"
        )),
    }
}

/// The name of the object a base feature copies: the feature or Body its source picks.
fn source_name<'a>(design: &'a Value, feature: &Value) -> Option<&'a str> {
    let source = feature
        .pointer("/definition/operation/value/source/picks/value/0/target/value")
        .and_then(Value::as_str)?;
    rows(design, "features")
        .chain(rows(design, "containers").map(payload))
        .find(|row| text(row, "id") == Some(source))
        .and_then(|row| text(row, "name"))
        .filter(|name| !name.is_empty())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;
