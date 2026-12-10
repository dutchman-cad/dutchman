//! Experimental spreadsheet reads; no converter calls this module.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::spreadsheet::Spreadsheet;
use serde_json::Value;

use crate::ir_read::{Fallback, ReadView, Scope, ScopeRead, Source};

use super::json::{kind, payload, text};
use super::parameters::Parameter;

const MAX_RECORDS: usize = 100_000;
const MAX_MERGES: usize = 256;
const MAX_TEXT: usize = 65_536;

/// Legacy sheet shape, with its cell parameters in persistence order. Parameter
/// names retain aliases; IDs retain reference identity independently of aliases.
#[derive(Debug, PartialEq)]
pub(crate) struct Sheet {
    pub(crate) sheet: Spreadsheet,
    pub(crate) parameters: Vec<Parameter>,
}

pub(crate) fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<Sheet>,
) -> ScopeRead<Sheet, String> {
    view.read_design_first(definition, legacy, |scope, record| {
        if record.get("active_configuration").is_some() {
            return Err("spreadsheet configuration overrides are not supported yet".into());
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| Vec::new());
        if timeline.source != Source::Design {
            return Err(format!(
                "spreadsheet ownership is not established: {:?}",
                timeline.fallback
            ));
        }
        let parameters = super::parameters::read(view, definition, |_| Vec::new());
        if parameters.source != Source::Design && parameters.fallback != Some(Fallback::EmptyDesign)
        {
            return Err(format!(
                "spreadsheet parameters are not complete: {:?}",
                parameters.fallback
            ));
        }
        let members: BTreeSet<_> = timeline
            .rows
            .iter()
            .flat_map(|row| &row.members)
            .map(String::as_str)
            .collect();
        complete(scope, &members, parameters.rows)
    })
}

fn complete(
    scope: Scope<'_>,
    members: &BTreeSet<&str>,
    parameters: Vec<Parameter>,
) -> Result<Vec<Sheet>, String> {
    let sheets = scope.design.rows("spreadsheets");
    let features = scope.design.rows("features");
    if sheets.len() > MAX_RECORDS || features.len() > MAX_RECORDS {
        return Err("the design has too many spreadsheet records".into());
    }
    // Index all owners once, including those outside this scope: an ambiguous
    // owner must never become unique merely by selecting one scope.
    let mut owners = BTreeMap::new();
    for feature in features {
        let operation = feature.get("definition").and_then(|v| v.get("operation"));
        if let Some(operation) = operation.filter(|v| kind(v) == Some("spreadsheet")) {
            let sheet = payload(operation)
                .as_str()
                .ok_or("a spreadsheet operation has no sheet id")?;
            let id = text(feature, "id").ok_or("a spreadsheet feature has no id")?;
            if owners.insert(sheet, id).is_some() {
                return Err(format!("the spreadsheet owner for {sheet} is ambiguous"));
            }
        }
    }
    let mut parameters: BTreeMap<_, _> =
        parameters.into_iter().map(|p| (p.id.clone(), p)).collect();
    let mut ids = BTreeSet::new();
    let mut cells_seen = BTreeSet::new();
    let mut out = Vec::new();
    for sheet in sheets {
        let id = text(sheet, "id").ok_or("a spreadsheet has no id")?;
        if !ids.insert(id) {
            return Err(format!("the spreadsheet id {id} is repeated"));
        }
        let owner = owners
            .get(id)
            .ok_or_else(|| format!("the spreadsheet {id} has no owner"))?;
        if !members.contains(owner) {
            continue;
        }
        // Bound arrays before deserialization and the layout validator's pairwise
        // merge checks. The design record has no feature field; add only the
        // ownership established above to obtain the legacy shape.
        for key in ["cells", "column_widths", "row_heights", "merged_ranges"] {
            let rows = sheet
                .get(key)
                .and_then(Value::as_array)
                .ok_or_else(|| format!("the spreadsheet's {key} list is not stated"))?;
            let limit = if key == "merged_ranges" {
                MAX_MERGES
            } else {
                MAX_RECORDS
            };
            if rows.len() > limit {
                return Err(format!("the spreadsheet has too many {key} records"));
            }
        }
        if sheet
            .get("native_ref")
            .and_then(Value::as_str)
            .is_some_and(|s| s.len() > MAX_TEXT)
        {
            return Err("the spreadsheet native reference is too long".into());
        }
        let mut wire = sheet.clone();
        wire.as_object_mut()
            .ok_or("a spreadsheet is not a record")?
            .insert("feature".into(), Value::String((*owner).into()));
        let sheet: Spreadsheet = serde_json::from_value(wire)
            .map_err(|e| format!("the spreadsheet cannot be read completely: {e}"))?;
        let mut values = Vec::new();
        let mut aliases = BTreeSet::new();
        for cell in sheet.cells() {
            let id = cell.parameter.as_str();
            if !cells_seen.insert(id.to_owned()) {
                return Err("a cell parameter belongs to more than one sheet".into());
            }
            let parameter = parameters
                .remove(id)
                .ok_or_else(|| format!("the cell parameter {id} is missing from the scope"))?;
            if parameter.owner.as_deref() != Some(*owner) {
                return Err(format!("the cell parameter {id} has a different owner"));
            }
            if !aliases.insert(parameter.entry.name.clone()) {
                return Err("spreadsheet aliases are ambiguous".into());
            }
            values.push(parameter);
        }
        out.push(Sheet {
            sheet,
            parameters: values,
        });
    }
    for (sheet, owner) in owners {
        if members.contains(owner) && !ids.contains(sheet) {
            return Err(format!("the spreadsheet {sheet} is missing"));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
