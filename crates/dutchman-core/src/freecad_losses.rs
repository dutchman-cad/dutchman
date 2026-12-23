//! Name unsupported FreeCAD relationships from cadmpeg records, never native bytes.
use crate::{Report, Severity};
use cadmpeg_ir::CadIr;
use serde_json::Value;

mod bindings;

/// Whether a FreeCAD document sets any property by an expression.
pub fn has_expressions(ir: &CadIr) -> bool {
    ir.native
        .namespace("fcstd")
        .and_then(|native| native.arenas().get("properties"))
        .into_iter()
        .flatten()
        .filter(|property| {
            property.field("name").as_ref().and_then(Value::as_str) == Some("ExpressionEngine")
        })
        .filter_map(|property| property.field("values"))
        .any(|values| bindings::has_expressions(&values))
}

pub(crate) fn record(ir: &CadIr, report: &mut Report) {
    let Some(native) = ir.native.namespace("fcstd") else {
        return;
    };
    let Some(objects) = native.arenas().get("objects") else {
        return;
    };
    // Read the design's parameters once, and only for a document that has expressions.
    let mut links = None;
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
            match property_name.as_str() {
                Some("ExternalGeometry" | "CarbonCopy") => emit("freecad/sketch-reference", "associative sketch reference (external geometry or carbon copy)"),
                // A variable set's expressions convert with it, or the writer names them.
                Some("ExpressionEngine") if kind.as_str() == Some("App::VarSet") => {}
                Some("ExpressionEngine") => {
                    let Some(values) = property
                        .field("values")
                        .filter(bindings::has_expressions)
                    else {
                        continue;
                    };
                    let kept = links
                        .get_or_insert_with(|| bindings::Bindings::new(ir))
                        .left_out(object.id(), &values);
                    // Not `emit`: the saved values convert, so nothing is left out.
                    let message = |paths: &[String]| {
                        format!(
                            "{name}: keeping the expressions that set {} is not supported \
                             yet, so their saved values convert",
                            bindings::listed(paths)
                        )
                    };
                    let kept = (!kept.is_empty()).then(|| message(&kept));
                    report.push_expressions(
                        &name,
                        &message(&bindings::paths(&values)),
                        kept.as_deref(),
                    );
                }
                Some("AssemblyType" | "SolverId" | "AttachedBy" | "Assembly3Version") => emit("freecad/assembly-workbench", "Assembly3 or Assembly4 solver and attachment behavior; stored link placements can still convert"),
                _ => {}
            }
        }
    }
}
