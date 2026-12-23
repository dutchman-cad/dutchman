//! Name unsupported FreeCAD relationships from cadmpeg records, never native bytes.
use crate::design_history::external_geometry::{self, LINK_PROPERTY};
use crate::design_history::sketch_copy::Copies;
use crate::{Report, Severity};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::CadIr;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn record(ir: &CadIr, report: &mut Report) {
    let Some(native) = ir.native.namespace("fcstd") else {
        return;
    };
    let Some(objects) = native.arenas().get("objects") else {
        return;
    };
    // The references the design layer states, by the property that holds them.
    let mut stated: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for entity in &ir.design.sketch_entities {
        let Some(NativeOption::Text(Dimension::Literal(property))) =
            entity.source_settings.get(LINK_PROPERTY)
        else {
            continue;
        };
        if let Ok(entity) = serde_json::to_value(entity) {
            stated
                .entry(property.as_str())
                .or_default()
                .extend(external_geometry::picks(&entity).map(Value::to_string));
        }
    }
    let copies = Copies::read(ir);
    for object in objects {
        let name = object
            .field("name")
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| object.id().to_owned());
        let kind = object.field("type_name").unwrap_or(Value::Null);
        let properties: Vec<_> = native
            .arenas()
            .get("properties")
            .into_iter()
            .flatten()
            .filter(|p| p.field("owner").as_ref().and_then(Value::as_str) == Some(object.id()))
            .collect();
        let mut emit = |code: &str, detail: &str| {
            report.push_coded(
                Severity::Dropped,
                &name,
                code,
                format!("{name}: {detail} left out; not supported yet"),
            )
        };
        if kind.as_str() == Some("Spreadsheet::Sheet") {
            emit(
                "freecad/spreadsheet-layout",
                "spreadsheet grid, formatting, and text cells",
            );
        }
        for property in properties {
            let property_name = property.field("name").unwrap_or(Value::Null);
            // Empty default properties do not imply an omitted relationship.
            // Neither does a list that states no entries.
            let values = property.field("values").unwrap_or(Value::Null);
            let populated = property
                .field("links")
                .is_some_and(|v| v.as_array().is_some_and(|a| !a.is_empty()))
                || values.as_array().is_some_and(|values| {
                    values.iter().any(|value| {
                        value.pointer("/attributes/count").and_then(Value::as_str) != Some("0")
                    })
                });
            if !populated {
                continue;
            }
            // The design layer states these references, so the writer says what became of each.
            if property_name.as_str() == Some("ExternalGeometry") {
                if !links_something(property) {
                    continue;
                }
                if let Some(picks) = stated.get(property.id()) {
                    let links = property.field("links").unwrap_or(Value::Null);
                    let unread = unread(&links, picks.len());
                    if unread > 0 {
                        let noun = if unread == 1 {
                            "reference"
                        } else {
                            "references"
                        };
                        emit(
                            "freecad/sketch-reference",
                            &format!("{unread} external geometry {noun}"),
                        );
                    }
                    continue;
                }
            }
            match property_name.as_str() {
                Some("ExternalGeometry" | "CarbonCopy") => emit("freecad/sketch-reference", "associative sketch reference (external geometry or carbon copy)"),
                // A sketch whose dimensions all follow the parameters they name loses no binding.
                Some("ExpressionEngine")
                    if kind.as_str() == Some("Sketcher::SketchObject")
                        && copies.reads(&name, expression_paths(&values)) => {}
                Some("ExpressionEngine") => emit("freecad/expression-binding", "source expression bindings that the decoder does not resolve (including named sketch constraints); resolved values and supported parameter formulas can still convert"),
                Some("AssemblyType" | "SolverId" | "AttachedBy" | "Assembly3Version") => emit("freecad/assembly-workbench", "Assembly3 or Assembly4 solver and attachment behavior; stored link placements can still convert"),
                _ => {}
            }
        }
    }
    for ((sketch, source), count) in copies.unlinked {
        let detail = if count == 1 {
            format!(
                "1 dimension copied from {source} keeps its saved value and no longer follows \
                 {source}; change it in both sketches"
            )
        } else {
            format!(
                "{count} dimensions copied from {source} keep their saved values and no longer \
                 follow {source}; change them in both sketches"
            )
        };
        report.push_coded(
            Severity::Degraded,
            &sketch,
            "freecad/sketch-copy",
            format!("{sketch}: {detail}"),
        );
    }
}

/// The property path each expression of an expression list binds.
fn expression_paths(values: &Value) -> impl Iterator<Item = &str> {
    values
        .as_array()
        .into_iter()
        .flatten()
        .filter(|value| value.get("tag").and_then(Value::as_str) == Some("Expression"))
        .map(|value| {
            value
                .pointer("/attributes/path")
                .and_then(Value::as_str)
                .unwrap_or_default()
        })
}

/// How many of the elements `links` names are beyond the `stated` ones the design layer read.
fn unread(links: &Value, stated: usize) -> usize {
    let mut named: BTreeSet<(&str, &str)> = BTreeSet::new();
    for link in links.as_array().into_iter().flatten() {
        let object = link.get("object").and_then(Value::as_str).unwrap_or("");
        let elements = link.get("subelements").and_then(Value::as_array);
        let mut any = false;
        for element in elements
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|element| !element.is_empty())
        {
            any = true;
            named.insert((object, element));
        }
        if !any && !object.is_empty() {
            named.insert((object, ""));
        }
    }
    named.len().saturating_sub(stated)
}

/// Whether a link list property holds a link; an empty list is saved with its own tag.
fn links_something(property: &cadmpeg_ir::native::NativeRecord) -> bool {
    property.field("values").is_none_or(|values| {
        values.as_array().is_some_and(|values| {
            values
                .iter()
                .any(|value| value.get("tag").and_then(Value::as_str) == Some("Link"))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_reference_without_an_entity_is_counted() {
        let links = json!([
            {"object": "Pad", "subelements": ["Edge7"]},
            {"object": "Pad", "subelements": ["Edge10", ""]},
            {"object": "DatumLine", "subelements": []},
            null,
        ]);
        assert_eq!(unread(&links, 3), 0);
        assert_eq!(unread(&links, 1), 2);
        assert_eq!(unread(&Value::Null, 1), 0);
    }
}
