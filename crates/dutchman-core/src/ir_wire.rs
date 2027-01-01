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
use serde::ser::Error as _;
use serde_json::Value;

/// `ir` as a JSON document.
pub fn to_value(ir: &CadIr) -> Result<Value, serde_json::Error> {
    to_value_with_report(ir, &mut crate::Report::default())
}

/// `ir` as JSON, recording projection diagnostics in conversion order.
///
/// # Errors
/// Returns an error if the document cannot be serialized.
pub fn to_value_with_report(
    ir: &CadIr,
    report: &mut crate::Report,
) -> Result<Value, serde_json::Error> {
    let rows = crate::design_history::project(ir, report).map(|(rows, _)| rows);
    with_rows(ir, rows)
}

/// [`to_value`] for a model: it uses the history rows kept with the document, when there are.
///
/// # Errors
/// Returns an error if the document cannot be serialized.
pub fn model_to_value(ir: &crate::ModelIr) -> Result<Value, serde_json::Error> {
    with_rows(ir, history_rows(ir))
}

fn history_rows(ir: &crate::ModelIr) -> Option<Value> {
    match std::sync::Arc::try_unwrap(ir.history()) {
        Ok(own) => own.into_rows(),
        Err(shared) => shared.rows().cloned(),
    }
}

pub(crate) use crate::assembly::slicing::BodyRows;

/// The rows of [`shapes_to_value`], to look up which of them some bodies are made of. The rows
/// of surfaces, curves and attributes keep only what names something: they are followed by the
/// names in them, and the part is built from the typed document.
///
/// # Errors
/// Returns an error if the document cannot be serialized.
pub(crate) fn body_rows(ir: &CadIr) -> Result<BodyRows, serde_json::Error> {
    let mut model = serde_json::to_value(&ir.model)?;
    if let Some(Value::Array(rows)) = model.get_mut("attributes") {
        rows.retain_mut(crate::ir_retain::keep_names);
    }
    // Values are moved in: `json!` would copy each of them.
    let mut document = serde_json::Map::new();
    document.insert(
        "geometry".to_owned(),
        crate::ir_retain::references(&ir.geometry)?,
    );
    document.insert("model".to_owned(), model);
    Ok(BodyRows::new(Value::Object(document)))
}

/// The geometry and the model rows of `ir` as [`to_value`] states them, without the history rows
/// it projects from the design layer: for a reader of bodies, faces and their appearances only.
///
/// # Errors
/// Returns an error if the document cannot be serialized.
pub fn shapes_to_value(ir: &CadIr) -> Result<Value, serde_json::Error> {
    // Not with `json!`, which copies each value it is given: these are most of the document.
    let mut document = serde_json::Map::new();
    document.insert("geometry".to_owned(), serde_json::to_value(&ir.geometry)?);
    document.insert("model".to_owned(), serde_json::to_value(&ir.model)?);
    Ok(Value::Object(document))
}

/// `ir` as JSON with `rows` as its projected history: those `design_history::project` gives for
/// this document. With `None` the history arenas are left out of the view.
///
/// # Errors
/// Returns an error if the document cannot be serialized.
pub fn with_rows(ir: &CadIr, rows: Option<Value>) -> Result<Value, serde_json::Error> {
    finished(ir, serde_json::to_value(ir)?, rows)
}

/// [`with_rows`] without the records of the stored states: an evaluation is there for what it
/// evaluates only. The readers of a history take those records from `ir` itself; as JSON they can
/// take more memory than all the rest of a conversion.
///
/// # Errors
/// Returns an error if the document cannot be serialized.
pub fn without_states(ir: &CadIr, rows: Option<Value>) -> Result<Value, serde_json::Error> {
    with_geometry(ir, rows, serde_json::to_value(&ir.geometry)?)
}

/// [`without_states`] for the split of an assembly into parts, which follows the references
/// between the records and takes the shapes from `ir` itself. The rows of surfaces and curves
/// keep only what names something: as JSON their poles take more memory than all the rest.
///
/// # Errors
/// Returns an error if the document cannot be serialized.
pub(crate) fn for_parts(ir: &CadIr) -> Result<Value, serde_json::Error> {
    with_geometry(ir, None, crate::ir_retain::references(&ir.geometry)?)
}

fn with_geometry(
    ir: &CadIr,
    rows: Option<Value>,
    geometry: Value,
) -> Result<Value, serde_json::Error> {
    // cadmpeg writes the fields and the order of the arenas; the shapes, the largest part, are
    // added from the document itself instead of from a copy.
    let mut document = {
        let mut rest = CadIr::empty();
        rest.fragment = ir.fragment;
        rest.set_scope(ir.scope());
        rest.omitted_mut().clone_from(ir.omitted());
        rest.source.clone_from(&ir.source);
        rest.tolerances = ir.tolerances;
        rest.up_axis = ir.up_axis;
        rest.design = crate::design_history::design_without_states(ir);
        rest.process = ir.process.clone();
        rest.native = ir.native.clone();
        serde_json::to_value(&rest)?
    };
    let evaluated = crate::design_history::evaluated(ir)?;
    if let Some(fields) = document.as_object_mut() {
        fields.insert("geometry".to_owned(), geometry);
        fields.insert("model".to_owned(), serde_json::to_value(&ir.model)?);
    }
    if let Some(design) = document.get_mut("design").and_then(Value::as_object_mut) {
        design.insert("evaluations".to_owned(), Value::Array(evaluated));
    }
    finished(ir, document, rows)
}

/// `document`, the JSON of `ir`, with the rows its readers expect beside the document's own.
fn finished(
    ir: &CadIr,
    mut document: Value,
    rows: Option<Value>,
) -> Result<Value, serde_json::Error> {
    if let (Some(model), Some(Value::Object(rows))) = (
        document.get_mut("model").and_then(Value::as_object_mut),
        rows,
    ) {
        model.extend(rows);
    }
    parameter_history(ir, &mut document)?;
    onshape_history(&mut document);
    let joints = design_joints(&mut document)?;
    if let (Some(model), false) = (
        document.get_mut("model").and_then(Value::as_object_mut),
        joints.is_empty(),
    ) {
        model.insert("assembly_joints".to_owned(), Value::Array(joints));
    }
    Ok(document)
}

/// Parameter rows use the same complete scope read as the parameter list and binder.
/// Angles in the model-history view are radians; the public list uses degrees.
fn parameter_history(ir: &CadIr, document: &mut Value) -> Result<(), serde_json::Error> {
    if ir.design.parameters.is_empty() {
        return Ok(());
    }
    // Read from the document built so far: ReadView::new would serialize it again. The view
    // borrows nothing, so the document is lent to it instead of copied.
    let view = crate::ir_read::ReadView::from_document(std::mem::take(document));
    let rows = parameter_rows(ir, &view).map_err(serde_json::Error::custom)?;
    *document = view.into_document().map_err(serde_json::Error::custom)?;
    if let Some(model) = document.get_mut("model").and_then(Value::as_object_mut) {
        model.insert("parameters".to_owned(), Value::Array(rows));
    }
    Ok(())
}

/// The parameter rows the JSON view of `ir` states, or `None` when it states none.
pub(crate) fn parameters(ir: &CadIr) -> Result<Option<Vec<Value>>, serde_json::Error> {
    if ir.design.parameters.is_empty() {
        return Ok(None);
    }
    // The parameter reader reads the design layer only, and none of its stored states.
    let view = crate::ir_read::ReadView::new(ir)?;
    Ok(Some(
        parameter_rows(ir, &view).map_err(serde_json::Error::custom)?,
    ))
}

fn parameter_rows(ir: &CadIr, view: &crate::ir_read::ReadView) -> Result<Vec<Value>, String> {
    use crate::contents::ParameterAmount;
    use serde_json::json;

    let positions: std::collections::BTreeMap<String, u64> = ir
        .design
        .parameters
        .iter()
        .filter_map(|parameter| {
            let row = serde_json::to_value(parameter).ok()?;
            Some((
                row.get("id")?.as_str()?.to_owned(),
                row.get("position").and_then(Value::as_u64).unwrap_or(0),
            ))
        })
        .collect();
    let mut parameters = crate::design_history::parameters_in(view)?;
    parameters.sort_by_key(|parameter| positions.get(&parameter.id).copied().unwrap_or(0));
    let mut ordinals = std::collections::BTreeMap::new();
    Ok(parameters
        .into_iter()
        .map(|parameter| {
            let next = ordinals.entry(parameter.owner.clone()).or_insert(0_u64);
            let ordinal = *next;
            *next = next.saturating_add(1);
            let (kind, value) = match parameter.entry.value {
                Some(ParameterAmount::Number(value)) => match parameter.entry.unit {
                    Some("mm") => ("length", json!(value)),
                    Some("deg") => ("angle", json!(value.to_radians())),
                    _ => ("real", json!(value)),
                },
                Some(ParameterAmount::Integer(value)) => ("integer", json!(value)),
                Some(ParameterAmount::Boolean(value)) => ("boolean", json!(value)),
                Some(ParameterAmount::Text(value)) => ("text", json!(value)),
                None => ("unresolved", Value::Null),
            };
            let mut row = json!({
                "id": parameter.id, "ordinal": ordinal,
                "name": parameter.entry.name, "expression": parameter.entry.expression,
                "value": {"kind": kind, "value": value},
                "dependencies": parameter.dependencies, "properties": {},
            });
            if let (Some(owner), Some(object)) = (parameter.owner, row.as_object_mut()) {
                object.insert("owner".to_owned(), json!(owner));
            }
            row
        })
        .collect())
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
        if let Some(rows) = namespace.get(name) {
            let mut rows = rows.clone();
            for row in rows.as_array_mut().into_iter().flatten() {
                if let Some(fields) = row.as_object_mut() {
                    if let Some(id) = fields.remove("dutchman_history_id") {
                        fields.insert("id".into(), id);
                    }
                }
            }
            // Storage identities have a suffix; their ordering need not match the
            // logical IDs (a whole curve must still precede its named arcs).
            if let Some(rows) = rows.as_array_mut() {
                rows.sort_by(|a, b| {
                    a.get("id")
                        .and_then(Value::as_str)
                        .cmp(&b.get("id").and_then(Value::as_str))
                });
            }
            model.insert(name.to_owned(), rows);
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

/// The joint rows the assembly mappers read, from each scope of the design layer. A joint that
/// can't be read is a row that says why, so the report names every joint that isn't written.
fn design_joints(document: &mut Value) -> Result<Vec<Value>, serde_json::Error> {
    let scopes: Vec<String> = document
        .pointer("/design/scopes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|scope| scope.get("definition").and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    if scopes.is_empty() {
        return Ok(Vec::new());
    }
    // Each definition is read once: a reading already covers all of its scopes.
    let mut read_already = std::collections::BTreeSet::new();
    use crate::ir_read::Fallback;
    // The document is lent to the view, not copied.
    let view = crate::ir_read::ReadView::from_document(std::mem::take(document));
    let whole = view.document().map_err(serde_json::Error::custom)?;
    let rows = scopes
        .iter()
        .filter(|definition| read_already.insert(definition.as_str()))
        .flat_map(|definition| {
            let read = crate::joints::read_for_export(&view, definition);
            let reason = match read.fallback {
                None => return read.rows,
                Some(Fallback::MissingScope | Fallback::EmptyDesign) => return Vec::new(),
                Some(Fallback::AmbiguousScope) => {
                    "the design states this component's steps more than once".to_owned()
                }
                Some(Fallback::Incomplete(reason)) => reason,
            };
            crate::joints::unread(whole, definition, &reason)
        })
        .collect();
    *document = view.into_document().map_err(serde_json::Error::custom)?;
    Ok(rows)
}

/// [`to_value`], as text.
pub fn to_string(ir: &CadIr) -> Result<String, serde_json::Error> {
    serde_json::to_string(&to_value(ir)?)
}

/// The document `value` states, read as `CadIr::from_json` reads it.
pub fn from_value(mut value: Value) -> Result<CadIr, String> {
    // Preserve recovery annotations edited through the history view in the design record.
    let recovery: Vec<_> = value
        .pointer("/model/features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| {
            Some((
                row.get("id")?.as_str()?.to_owned(),
                row.get("source_properties")?.clone(),
            ))
        })
        .collect();
    if let Some(features) = value
        .pointer_mut("/design/features")
        .and_then(Value::as_array_mut)
    {
        for feature in features {
            let Some((_, properties)) = recovery
                .iter()
                .find(|(id, _)| feature.get("id").and_then(Value::as_str) == Some(id.as_str()))
            else {
                continue;
            };
            let Some(settings) = feature
                .pointer_mut("/definition/operation/value/source_settings")
                .and_then(Value::as_object_mut)
            else {
                continue;
            };
            for key in ["historical_face_sketch", "historical_face_profiles"] {
                if let Some(text) = properties
                    .get(key)
                    .and_then(Value::as_str)
                    .filter(|text| !text.trim().is_empty() && text.len() <= 100_000)
                {
                    settings.insert(
                        format!("dutchman:{key}"),
                        serde_json::json!({"kind":"text","value":{"kind":"literal","value":text}}),
                    );
                }
            }
        }
    }
    if let Some(model) = value.get_mut("model").and_then(Value::as_object_mut) {
        for projected in HISTORY_ARENAS.into_iter().chain([
            crate::state_parts::ARENA,
            "assembly_joints",
            "spatial_sketches",
            "spatial_sketch_entities",
            "spatial_sketch_constraints",
        ]) {
            model.remove(projected);
        }
    }
    // Older documents omit empty design collections. Keep that input compatible
    // with the current wire, which explicitly states these collections.
    if let Some(design) = value.get_mut("design").and_then(Value::as_object_mut) {
        design
            .entry("sketches")
            .or_insert_with(|| serde_json::json!([]));
        if let Some(containers) = design.get_mut("containers").and_then(Value::as_array_mut) {
            for container in containers {
                if container.get("kind").and_then(Value::as_str) == Some("ordered") {
                    if let Some(fields) = container.get_mut("value").and_then(Value::as_object_mut)
                    {
                        fields
                            .entry("folders")
                            .or_insert_with(|| serde_json::json!([]));
                    }
                }
            }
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
        for (arena, rows) in arenas.iter_mut() {
            let key = if home == "design" && arena == "containers" {
                "/value/id"
            } else if home == "design" && arena == "scopes" {
                "/definition"
            } else {
                "/id"
            };
            let Some(rows) = rows.as_array_mut() else {
                continue;
            };
            if rows
                .iter()
                .all(|row| row.pointer(key).is_some_and(Value::is_string))
            {
                rows.sort_by(|a, b| {
                    a.pointer(key)
                        .and_then(Value::as_str)
                        .cmp(&b.pointer(key).and_then(Value::as_str))
                });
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
                rows.sort_by(|a, b| {
                    a.get("id")
                        .and_then(Value::as_str)
                        .cmp(&b.get("id").and_then(Value::as_str))
                });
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
    use std::collections::BTreeSet;

    /// The rows of every arena that state an identity, with it.
    fn records(arenas: &Value) -> Vec<(&str, &Value)> {
        arenas
            .as_object()
            .unwrap()
            .values()
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(|row| Some((row["id"].as_str()?, row)))
            .collect()
    }

    fn ids(arenas: &Value) -> BTreeSet<&str> {
        records(arenas).into_iter().map(|(id, _)| id).collect()
    }

    /// Which two records are linked, whichever of them names the other.
    fn links(arenas: &Value) -> BTreeSet<(&str, &str)> {
        let ids = ids(arenas);
        let mut links = BTreeSet::new();
        for (id, row) in records(arenas) {
            let mut pending = vec![row];
            while let Some(value) = pending.pop() {
                match value {
                    Value::String(text) if text != id && ids.contains(text.as_str()) => {
                        links.insert((id.min(text.as_str()), id.max(text.as_str())));
                    }
                    Value::Array(values) => pending.extend(values),
                    Value::Object(fields) => pending.extend(fields.values()),
                    _ => {}
                }
            }
        }
        links
    }

    #[test]
    fn the_shapes_alone_are_stated_as_in_the_whole_document() {
        let cube = cadmpeg_ir::examples::unit_cube().unwrap();
        let whole = to_value(&cube).unwrap();
        let shapes = shapes_to_value(&cube).unwrap();
        assert_eq!(shapes["geometry"], whole["geometry"]);
        let rows = shapes["model"].as_object().unwrap();
        assert!(rows.contains_key("appearances") && rows.contains_key("appearance_bindings"));
        for (arena, rows) in rows {
            assert_eq!(rows, &whole["model"][arena], "{arena}");
        }
    }

    #[test]
    fn onshape_rest_history_takes_precedence_over_step_snapshot_rows() {
        let mut document = serde_json::json!({
            "model": {"features": [{"id": "step-snapshot"}], "sketches": [], "feature_input_topologies": [{"id":"projected-input"}]},
            "native": {"onshape": {
                "features": [{"id": "studio-sketch", "ordinal": 0}],
                "sketches": [{"id": "studio-profile"}],
                "feature_input_topologies": []
            }}
        });
        onshape_history(&mut document);
        assert_eq!(
            document["model"]["feature_input_topologies"],
            serde_json::json!([])
        );
        assert_eq!(
            document["model"]["features"],
            document["native"]["onshape"]["features"]
        );
        assert_eq!(
            document["model"]["sketches"],
            document["native"]["onshape"]["sketches"]
        );
    }

    /// The rows without the history, the native records and the stored states cut the same part,
    /// and are those of the whole document, for a file of each kind of reader.
    #[test]
    fn body_rows_cut_the_same_part_as_the_whole_document() {
        let mut with_native = 0_usize;
        for name in [
            "design_copy_paste.f3d",
            "extrude_two_sided_signs.f3d",
            "joint_revolute_limits.f3d",
            "design_history.FCStd",
            "product_assembly.FCStd",
            "body_history.sldprt",
            "inventor_parameter_expressions.ipt",
            "synthetic_cube.ipt",
            "onshape-hole.onshape-bundle",
            "placed_cubes.sldasm",
            "synthetic_cube.eprt",
            "synthetic_assembly.easm",
            "openscad/cube_with_hole.scad",
        ] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(name);
            let format = crate::Format::from_path(&path).unwrap();
            // Some readers are optional features of this crate.
            if !format.can_convert() {
                continue;
            }
            let model = crate::read(format, &path, &mut crate::Report::default()).unwrap();
            let mut whole = model_to_value(&model.ir).unwrap();
            let reduced = body_rows(&model.ir).unwrap();
            let rows = reduced.document();
            // The same records with the same links. The whole document states a construction
            // with the curve or surface it makes, the rows state a curve with its construction.
            assert_eq!(ids(&rows["geometry"]), ids(&whole["geometry"]), "{name}");
            assert_eq!(
                links(&rows["geometry"]),
                links(&whole["geometry"]),
                "{name}"
            );
            assert!(rows.get("native").is_none() && rows.get("design").is_none());
            if let Some(rows) = whole["model"].get_mut("attributes") {
                crate::ir_retain::keep_names(rows);
            }
            // The history rows of the whole document are not among them.
            for (arena, rows) in rows["model"].as_object().unwrap() {
                assert_eq!(rows, &whole["model"][arena], "{name}: {arena}");
            }
            if whole["native"]
                .as_object()
                .is_some_and(|native| !native.is_empty())
            {
                with_native += 1;
            }

            for body in &model.ir.geometry.bodies {
                let ids = [body.id.as_str()];
                let whole = model_to_value(&model.ir).unwrap();
                let before =
                    crate::assembly::geometry_only_full(&model, &whole, &ids, "Body".into());
                let after = crate::with_bodies(&model, &ids, "Body".into());
                match (before, after) {
                    (Ok(before), Ok(after)) => assert_eq!(*before.ir, *after.ir, "{name}"),
                    (before, after) => assert_eq!(before.err(), after.err(), "{name}"),
                }
            }
        }
        assert!(
            with_native > 3,
            "the samples have native records to leave out"
        );
    }

    #[test]
    fn native_storage_order_does_not_reorder_logical_history() {
        for arena in HISTORY_ARENAS {
            let mut document = serde_json::json!({"model": {}, "native":{"onshape":{}}});
            document["native"]["onshape"][arena] = serde_json::json!([
                {"id":"curve-arc-native-history", "dutchman_history_id":"curve-arc"},
                {"id":"curve-native-history", "dutchman_history_id":"curve"}
            ]);
            onshape_history(&mut document);
            assert_eq!(document["model"][arena][0]["id"], "curve");
            assert_eq!(document["model"][arena][1]["id"], "curve-arc");
        }
    }

    #[test]
    fn scopes_sort_by_definition_without_reordering_timeline_members() {
        let mut wire = serde_json::json!({"design": {
            "scopes": [{"definition": "z"}, {"definition": "a"}],
            "containers": [{"id": "timeline", "members": ["z", "a"]}]
        }});
        sort_arenas(&mut wire);
        assert_eq!(
            wire["design"]["scopes"],
            serde_json::json!([
                {"definition": "a"}, {"definition": "z"}
            ])
        );
        assert_eq!(
            wire["design"]["containers"][0]["members"],
            serde_json::json!(["z", "a"])
        );
    }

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

    #[test]
    fn containers_sort_by_their_payload_identity() {
        let mut wire = serde_json::json!({"design": {"containers": [
            {"kind": "ordered", "value": {"id": "test:design:container#z"}},
            {"kind": "unordered", "value": {"id": "test:design:container#a"}}
        ]}});
        sort_arenas(&mut wire);
        assert_eq!(
            wire["design"]["containers"][0]["value"]["id"],
            "test:design:container#a"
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
