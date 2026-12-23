//! Name unsupported FreeCAD relationships from cadmpeg records, never native bytes.
use crate::design_history::external_geometry::LINK_PROPERTY;
use crate::{Report, Severity};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::CadIr;
use serde_json::Value;
use std::collections::BTreeSet;

pub(crate) fn record(ir: &CadIr, report: &mut Report) {
    let Some(native) = ir.native.namespace("fcstd") else {
        return;
    };
    let Some(objects) = native.arenas().get("objects") else {
        return;
    };
    let stated: BTreeSet<&str> = ir
        .design
        .sketch_entities
        .iter()
        .filter_map(|entity| match entity.source_settings.get(LINK_PROPERTY)? {
            NativeOption::Text(Dimension::Literal(property)) => Some(property.as_str()),
            _ => None,
        })
        .collect();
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
            let populated = property
                .field("links")
                .is_some_and(|v| v.as_array().is_some_and(|a| !a.is_empty()))
                || property
                    .field("values")
                    .is_some_and(|v| v.as_array().is_some_and(|a| !a.is_empty()));
            if !populated {
                continue;
            }
            // The design layer states these references, so the writer says what became of each.
            if property_name.as_str() == Some("ExternalGeometry")
                && (!links_something(property) || stated.contains(property.id()))
            {
                continue;
            }
            match property_name.as_str() {
                Some("ExternalGeometry" | "CarbonCopy") => emit("freecad/sketch-reference", "associative sketch reference (external geometry or carbon copy)"),
                Some("ExpressionEngine") => emit("freecad/expression-binding", "source expression bindings that the decoder does not resolve (including named sketch constraints); resolved values and supported parameter formulas can still convert"),
                Some("AssemblyType" | "SolverId" | "AttachedBy" | "Assembly3Version") => emit("freecad/assembly-workbench", "Assembly3 or Assembly4 solver and attachment behavior; stored link placements can still convert"),
                _ => {}
            }
        }
    }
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
