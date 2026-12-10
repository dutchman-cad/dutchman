//! A document's full contents as JSON, and back.
//!
//! cadmpeg's CADIR wire states every arena, so a document is its own JSON: `to_value` and
//! `to_string` write it as the wire does, and `from_value` reads it back after putting
//! the rows of each arena in id order.
//!
//! The history mappers read model-history rows (`model.features`, `model.sketches`,
//! `model.sketch_entities`). The document keeps none: `to_value` adds them to the JSON view
//! from the design layer (`design_history::project`), and `from_value` leaves them out again.

use cadmpeg_ir::CadIr;
use serde_json::Value;

/// `ir` as a JSON document.
pub fn to_value(ir: &CadIr) -> Result<Value, serde_json::Error> {
    let mut document = serde_json::to_value(ir)?;
    if let Some((rows, _)) = crate::design_history::project(ir, &mut crate::Report::default()) {
        if let (Some(model), Value::Object(rows)) = (
            document.get_mut("model").and_then(Value::as_object_mut),
            rows,
        ) {
            model.extend(rows);
        }
    }
    onshape_history(&mut document);
    let joints = design_joints(&document);
    if let (Some(model), false) = (
        document.get_mut("model").and_then(Value::as_object_mut),
        joints.is_empty(),
    ) {
        model.insert("assembly_joints".to_owned(), Value::Array(joints));
    }
    Ok(document)
}

/// The history arenas of the Onshape bundle reader. It builds its own model-history rows from
/// the REST records, and the document keeps them in its `onshape` native namespace; the JSON
/// view states them as model rows, where the history mappers read them.
fn onshape_history(document: &mut Value) {
    let Some(namespace) = document
        .pointer("/native/onshape")
        .and_then(Value::as_object)
        .cloned()
    else {
        return;
    };
    let Some(model) = document.get_mut("model").and_then(Value::as_object_mut) else {
        return;
    };
    for name in HISTORY_ARENAS {
        if let (Some(rows), false) = (namespace.get(name), model.contains_key(name)) {
            model.insert(name.to_owned(), rows.clone());
        }
    }
}

/// The names of the model-history arenas the Onshape reader keeps in its native namespace.
pub(crate) const HISTORY_ARENAS: [&str; 7] = [
    "features",
    "sketches",
    "sketch_entities",
    "sketch_constraints",
    "parameters",
    "feature_input_topologies",
    "feature_result_topologies",
];

/// The joint rows the assembly mappers read, from each scope the design layer states completely.
/// A scope it cannot state completely contributes none.
fn design_joints(document: &Value) -> Vec<Value> {
    let scopes: Vec<String> = document
        .pointer("/design/scopes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|scope| scope.get("definition").and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    if scopes.is_empty() {
        return Vec::new();
    }
    let view = crate::ir_read::ReadView::from_document(document.clone());
    scopes
        .iter()
        .flat_map(|definition| {
            let read = crate::joints::read(&view, definition);
            if read.source == crate::ir_read::Source::Design {
                read.rows
            } else {
                Vec::new()
            }
        })
        .collect()
}

/// [`to_value`], as text.
pub fn to_string(ir: &CadIr) -> Result<String, serde_json::Error> {
    serde_json::to_string(&to_value(ir)?)
}

/// The document `value` states, read as `CadIr::from_json` reads it.
pub fn from_value(mut value: Value) -> Result<CadIr, String> {
    if let Some(model) = value.get_mut("model").and_then(Value::as_object_mut) {
        for projected in HISTORY_ARENAS.into_iter().chain([
            "assembly_joints",
            "spatial_sketches",
            "spatial_sketch_entities",
            "spatial_sketch_constraints",
        ]) {
            model.remove(projected);
        }
    }
    sort_arenas(&mut value);
    CadIr::from_json(&value.to_string()).map_err(|error| error.to_string())
}

/// CADIR states each arena in id order and the reader refuses a document that does not. A
/// document assembled by editing rows of another (appending a copy of a part, say) is put in
/// that order first; the rows themselves are not touched.
fn sort_arenas(value: &mut Value) {
    for home in ["geometry", "model", "design", "process"] {
        let Some(arenas) = value.get_mut(home).and_then(Value::as_object_mut) else {
            continue;
        };
        for rows in arenas.values_mut() {
            let Some(rows) = rows.as_array_mut() else {
                continue;
            };
            if rows
                .iter()
                .all(|row| row.get("id").is_some_and(Value::is_string))
            {
                rows.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
            }
        }
    }
    let Some(native) = value.get_mut("native").and_then(Value::as_object_mut) else {
        return;
    };
    for codec in native.values_mut().filter_map(Value::as_object_mut) {
        for rows in codec.values_mut() {
            let Some(rows) = rows.as_array_mut() else {
                continue;
            };
            if rows
                .iter()
                .all(|row| row.get("id").is_some_and(Value::is_string))
            {
                rows.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
            }
        }
    }
}

/// [`from_value`], from text.
pub fn from_str(text: &str) -> Result<CadIr, String> {
    from_value(serde_json::from_str(text).map_err(|error| error.to_string())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spatial_projection_rows_are_not_document_arenas() {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut wire = serde_json::to_value(&ir).unwrap();
        for arena in [
            "spatial_sketches",
            "spatial_sketch_entities",
            "spatial_sketch_constraints",
        ] {
            wire["model"][arena] = serde_json::json!([]);
        }
        let again = from_value(wire).unwrap();
        assert_eq!(
            serde_json::to_value(&again).unwrap(),
            serde_json::to_value(&ir).unwrap()
        );
    }

    /// The document and its text agree, and reading either gives the document back.
    #[test]
    fn a_document_survives_the_json_document() {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let again = from_value(to_value(&ir).unwrap()).unwrap();
        assert_eq!(to_value(&again).unwrap(), to_value(&ir).unwrap());
        assert_eq!(
            serde_json::from_str::<Value>(&to_string(&ir).unwrap()).unwrap(),
            to_value(&ir).unwrap()
        );
        assert_eq!(
            to_value(&from_str(&to_string(&ir).unwrap()).unwrap()).unwrap(),
            to_value(&ir).unwrap()
        );
    }
}
